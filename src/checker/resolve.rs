use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Pass 2: signatures
    // ------------------------------------------------------------------
    pub(crate) fn resolve_interfaces(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Interface(decl) = item else {
                continue;
            };
            if !self.is_canonical_interface(&decl.name, decl.span) {
                continue;
            }

            let mut fields = Vec::new();
            let mut field_index = HashMap::new();
            for field in &decl.fields {
                let ty = self.resolve_type(&field.ty);
                if field_index.contains_key(&field.name) {
                    self.error(
                        field.span,
                        format!("duplicate field '{}' in shape '{}'", field.name, decl.name),
                    );
                    continue;
                }

                field_index.insert(field.name.clone(), fields.len());
                fields.push(FieldInfo {
                    name: field.name.clone(),
                    ty,
                    has_default: field.default.is_some(),
                    span: field.span,
                });
            }

            self.interfaces.insert(
                decl.name.clone(),
                InterfaceInfo {
                    span: decl.span,
                    fields,
                    field_index,
                },
            );
        }
    }

    /// Resolve the variants of every `mark` and `choice` declaration. Names are
    /// registered in `collect_names` so shape fields may already refer to them;
    /// this pass fills in the variant tables and validates choice payloads.
    pub(crate) fn resolve_marks_and_choices(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Mark(decl) = item else {
                continue;
            };
            let Some(mut info) = self.marks.get(&decl.name).cloned() else {
                continue;
            };
            for variant in &decl.variants {
                if info.variants.contains_key(&variant.name) {
                    self.error(
                        variant.span,
                        format!(
                            "duplicate variant '{}' in mark '{}'",
                            variant.name, decl.name
                        ),
                    );
                } else {
                    info.variants.insert(variant.name.clone(), variant.span);
                }
            }
            self.marks.insert(decl.name.clone(), info);
        }

        for item in &program.items {
            let Item::Choice(decl) = item else {
                continue;
            };
            let Some(mut info) = self.choices.get(&decl.name).cloned() else {
                continue;
            };
            // TODO(generics): stage 1 only parses and monomorphizes generic
            // choices; the checker still rejects them and unit variants.
            // Report explicitly until then so the declaration cannot be
            // treated as a concrete choice by mistake.
            if !decl.type_params.is_empty() {
                self.error(
                    decl.span,
                    format!(
                        "generic choice '{}' is not supported yet; monomorphization is not implemented",
                        decl.name
                    ),
                );
            }
            for variant in &decl.variants {
                let Some(variant_ty) = &variant.ty else {
                    self.error(
                        variant.span,
                        format!(
                            "payload-free choice variant '{}.{}' is not supported yet",
                            decl.name, variant.name
                        ),
                    );
                    let ty = Ty::Error;
                    if !info.variants.contains_key(&variant.name) {
                        info.variants
                            .insert(variant.name.clone(), ChoiceVariantInfo { ty });
                    }
                    continue;
                };
                let ty = self.resolve_type(variant_ty);
                if !ty.is_error() && !self.valid_choice_payload(&ty) {
                    self.error(
                        variant_ty.span(),
                        format!(
                            "choice '{}' variant '{}' cannot hold {ty}; payloads must be scalars, marks or slice-free shapes",
                            decl.name, variant.name
                        ),
                    );
                }
                if info.variants.contains_key(&variant.name) {
                    self.error(
                        variant.span,
                        format!(
                            "duplicate variant '{}' in choice '{}'",
                            variant.name, decl.name
                        ),
                    );
                } else {
                    info.variants
                        .insert(variant.name.clone(), ChoiceVariantInfo { ty });
                }
            }
            self.choices.insert(decl.name.clone(), info);
        }
    }

    /// Whether `ty` may be stored in a choice payload. Slices and nested
    /// choices would add ownership and layout complexity to the C union, so
    /// they are rejected until a dedicated design exists.
    pub(crate) fn valid_choice_payload(&self, ty: &Ty) -> bool {
        match ty {
            Ty::I8
            | Ty::I16
            | Ty::I32
            | Ty::I64
            | Ty::U8
            | Ty::U16
            | Ty::U32
            | Ty::U64
            | Ty::F32
            | Ty::F64
            | Ty::Bool
            | Ty::Mark(_) => true,
            Ty::Named(name) => self.interfaces.contains_key(name) && !self.type_contains_slice(ty),
            _ => false,
        }
    }

    /// Detect interfaces that contain themselves by value through a chain of
    /// field types. A cycle like `A { b: B }` / `B { a: A }` cannot be laid out
    /// as a C struct, so it is a compile error. Slice fields (`[]B`) do not
    /// create a value dependency because they store a pointer.
    pub(crate) fn check_interface_value_cycles(&mut self, program: &Program) {
        let mut graph: HashMap<String, Vec<String>> = HashMap::new();
        for item in &program.items {
            let Item::Interface(decl) = item else {
                continue;
            };
            if !self.is_canonical_interface(&decl.name, decl.span) {
                continue;
            }
            let mut deps = Vec::new();
            for field in &decl.fields {
                if let Type::Named(name, _) = &field.ty
                    && self.interfaces.contains_key(name)
                {
                    deps.push(name.clone());
                }
            }
            graph.insert(decl.name.clone(), deps);
        }

        let mut color: HashMap<String, u8> = HashMap::new(); // 0 white, 1 gray, 2 black
        let mut path: Vec<String> = Vec::new();
        for start in graph.keys() {
            if color.get(start).copied().unwrap_or(0) == 0 {
                self.visit_interface_value_cycle(start, &graph, &mut color, &mut path);
            }
        }
    }

    pub(crate) fn visit_interface_value_cycle(
        &mut self,
        name: &str,
        graph: &HashMap<String, Vec<String>>,
        color: &mut HashMap<String, u8>,
        path: &mut Vec<String>,
    ) {
        color.insert(name.to_string(), 1);
        path.push(name.to_string());
        for dep in graph.get(name).iter().flat_map(|deps| deps.iter()) {
            match color.get(dep).copied().unwrap_or(0) {
                0 => {
                    self.visit_interface_value_cycle(dep, graph, color, path);
                }
                1 => {
                    let cycle_start = path
                        .iter()
                        .position(|n| n == dep)
                        .expect("gray node is on the path");
                    let cycle: Vec<&str> = path[cycle_start..].iter().map(|n| n.as_str()).collect();
                    let cycle_str = cycle.join(" -> ");
                    let info = self.interfaces.get(dep).expect("interface exists");
                    self.error(
                        info.span,
                        format!(
                            "shape '{dep}' contains itself by value through a cycle: {cycle_str} -> {dep}",
                        ),
                    );
                }
                _ => {}
            }
        }
        path.pop();
        color.insert(name.to_string(), 2);
    }

    pub(crate) fn resolve_functions(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Function(decl) = item else {
                continue;
            };
            if !self.is_canonical_function(&decl.name, decl.span) {
                continue;
            }

            let mut params = Vec::new();
            let mut seen = HashSet::new();
            let variadic_count = decl.params.iter().filter(|param| param.variadic).count();
            let variadic_index = decl.params.iter().position(|param| param.variadic);
            if variadic_count > 1 {
                self.error(
                    decl.span,
                    format!(
                        "function '{}' has more than one variadic parameter",
                        decl.name
                    ),
                );
            }
            if let Some(index) = variadic_index
                && index + 1 != decl.params.len()
            {
                self.error(
                    decl.params[index].span,
                    format!(
                        "variadic parameter '{}' must be the last parameter",
                        decl.params[index].name
                    ),
                );
            }
            for param in &decl.params {
                let ty = self.resolve_type(&param.ty);
                if matches!(ty, Ty::Callback(_)) && param.direction != Direction::In {
                    self.error(
                        param.span,
                        format!(
                            "callback parameter '{}' must use '<-'; callbacks are input-only",
                            param.name
                        ),
                    );
                }
                if param.variadic {
                    if param.direction != Direction::In {
                        self.error(
                            param.span,
                            format!(
                                "variadic parameter '{}' must use '...', not a direction",
                                param.name
                            ),
                        );
                    }
                    if decl.external {
                        self.error(
                            param.span,
                            format!(
                                "extern flow '{}' cannot have a variadic parameter",
                                decl.name
                            ),
                        );
                    }
                    let scalar = ty.is_numeric()
                        || matches!(ty, Ty::Bool | Ty::CStr | Ty::Opaque(_) | Ty::Error);
                    if !scalar {
                        self.error(
                            param.span,
                            format!(
                                "variadic parameter '{}' must have a scalar or cstr element type, found {ty}",
                                param.name
                            ),
                        );
                    }
                }
                if !seen.insert(param.name.clone()) {
                    self.error(
                        param.span,
                        format!(
                            "duplicate parameter '{}' in function '{}'",
                            param.name, decl.name
                        ),
                    );
                    continue;
                }
                // Validate `c_pass: "data"`: only on extern flow slice params.
                if let Some(ref mode) = param.c_pass {
                    if mode != "data" {
                        self.error(
                            param.span,
                            format!("unknown c_pass value '{mode}'; expected 'data'"),
                        );
                    } else if !decl.external {
                        self.error(
                            param.span,
                            "'c_pass: \"data\"' is only valid on extern flow parameters",
                        );
                    } else if !matches!(ty, Ty::Slice(_)) {
                        self.error(
                            param.span,
                            "'c_pass: \"data\"' is only valid on slice parameters",
                        );
                    }
                }
                params.push(ParamSig {
                    name: param.name.clone(),
                    direction: param.direction,
                    ty: if param.variadic {
                        Ty::Slice(Box::new(ty))
                    } else {
                        ty
                    },
                    variadic: param.variadic,
                    c_pass: param.c_pass.clone(),
                });
            }

            let return_type = match &decl.return_type {
                Some(ty) => self.resolve_type(ty),
                None => Ty::Void,
            };
            if decl.external && matches!(return_type, Ty::Callback(_)) {
                self.error(
                    decl.return_type
                        .as_ref()
                        .map(|ty| ty.span())
                        .unwrap_or(decl.span),
                    format!(
                        "extern flow '{}' cannot return callback; callbacks are input-only",
                        decl.name
                    ),
                );
            }

            self.functions.insert(
                decl.name.clone(),
                FunctionSig {
                    span: decl.span,
                    params,
                    return_type,
                    external: decl.external,
                    io: decl.io,
                    allocates: decl.allocates,
                    protect: decl.protect,
                    unsafe_: decl.unsafe_,
                    comptime_protect: decl.comptime_protect,
                },
            );
        }
    }

    /// Validate `with { ... }` attributes on a declaration.
    ///
    /// Known attributes:
    /// - `align: N` — minimum alignment in bytes (shape, choice, global).
    ///   `N` must be a power of two.
    /// - `packed: true/false` — remove inter-field padding (shape).
    /// - `inline: true/false` — inline hint (flow).
    pub(crate) fn check_with_attrs(&mut self, attrs: &WithBlock, decl_kind: &str, _span: Span) {
        let mut seen = std::collections::HashSet::new();
        for attr in &attrs.attrs {
            if !seen.insert(attr.key.as_str()) {
                self.error(
                    attr.span,
                    format!("duplicate attribute '{}' on {decl_kind}", attr.key),
                );
                continue;
            }

            match attr.key.as_str() {
                "align" => {
                    let WithValue::Integer(n) = &attr.value else {
                        self.error(
                            attr.span,
                            format!("'align' expects an integer, found {}", attr.value),
                        );
                        continue;
                    };
                    if *n == 0 || (n & (n - 1)) != 0 {
                        self.error(
                            attr.span,
                            format!("'align' must be a power of two, found {n}"),
                        );
                    }
                    if !matches!(decl_kind, "shape" | "global") {
                        self.error(
                            attr.span,
                            format!(
                                "'align' is only valid on shapes and globals, not on {decl_kind}"
                            ),
                        );
                    }
                }
                "packed" => {
                    let WithValue::Bool(_) = &attr.value else {
                        self.error(
                            attr.span,
                            format!("'packed' expects a boolean, found {}", attr.value),
                        );
                        continue;
                    };
                    if !matches!(decl_kind, "shape") {
                        self.error(
                            attr.span,
                            format!("'packed' is only valid on shapes, not on {decl_kind}"),
                        );
                    }
                }
                "inline" => {
                    let WithValue::Bool(_) = &attr.value else {
                        self.error(
                            attr.span,
                            format!("'inline' expects a boolean, found {}", attr.value),
                        );
                        continue;
                    };
                    if !matches!(decl_kind, "flow") {
                        self.error(
                            attr.span,
                            format!("'inline' is only valid on flows, not on {decl_kind}"),
                        );
                    }
                }
                other => {
                    let known = match decl_kind {
                        "shape" => Some("one of: align, packed"),
                        "global" => Some("one of: align"),
                        "flow" => Some("one of: inline"),
                        _ => None,
                    };
                    self.error_with_suggestion(
                        attr.span,
                        format!("unknown attribute '{other}' on {decl_kind}"),
                        known.unwrap_or("removing the with block"),
                    );
                }
            }
        }
    }

    pub(crate) fn is_canonical_interface(&self, name: &str, span: Span) -> bool {
        self.interfaces.get(name).map(|info| info.span) == Some(span)
    }

    pub(crate) fn is_canonical_function(&self, name: &str, span: Span) -> bool {
        self.functions.get(name).map(|sig| sig.span) == Some(span)
    }

    /// Resolve and type-check top-level `let`/`var` declarations.
    ///
    /// Globals live in the base scope, so every function body sees them. Their
    /// initializers must be compile-time constants: the C backend emits them as
    /// static initializers.
    pub(crate) fn declare_globals(&mut self, program: &Program) {
        self.current_return = Ty::Void;
        let mut evaluator = crate::const_eval::ConstEvaluator::new(program);
        for item in &program.items {
            let Item::Global(decl) = item else {
                continue;
            };

            let declared = decl.ty.as_ref().map(|ty| self.resolve_type(ty));
            let declared_span = decl
                .ty
                .as_ref()
                .map(|ty| ty.span())
                .unwrap_or(decl.value.span);
            let value_ty = self.check_expr(&decl.value);

            if let Err(error) = evaluator.eval_global(decl) {
                let message = if error.message.contains("overflow") {
                    format!(
                        "initializer for global '{}' is invalid: {}",
                        decl.name, error.message
                    )
                } else {
                    format!(
                        "initializer for global '{}' must be a compile-time constant: {}",
                        decl.name, error.message
                    )
                };
                if error.message.contains("comptime call depth exceeded") {
                    // A depth-limit failure describes the whole initializer.
                    // The recursive call is already the primary location of
                    // the first diagnostic, so keep it secondary here and
                    // show where the affected global is declared.
                    self.diagnostics.push(
                        Diagnostic::from_error(message, decl.span)
                            .with_label("non-constant global initializer")
                            .with_secondary(error.span, "recursive comptime call"),
                    );
                } else {
                    self.error(error.span, message);
                }
            }

            let resolved = match (declared, value_ty) {
                (Some(declared), value_ty) => {
                    if !self.assignable_expr(&declared, &value_ty, &decl.value) {
                        self.error(
                            declared_span,
                            format!(
                                "cannot initialize '{}' of type {} with {}",
                                decl.name, declared, value_ty
                            ),
                        );
                    }
                    self.check_literal_range(&decl.value, &declared);
                    declared
                }
                (None, value_ty) => value_ty.concretize(),
            };

            self.scopes[0].insert(
                decl.name.clone(),
                VarInfo {
                    ty: resolved,
                    mutable: decl.mutable,
                    initialized: true,
                    direction: None,
                    span: decl.span,
                    moved: HashMap::new(),
                    home_region: None,
                    taints: Vec::new(),
                    views: Vec::new(),
                    is_global: true,
                },
            );
        }
    }

    pub(crate) fn resolve_callback_sig(
        &mut self,
        params: &[Type],
        result: Option<&Type>,
    ) -> CallbackSig {
        let mut resolved = Vec::new();
        for param in params {
            if is_callback_void(param) {
                self.error(
                    param.span(),
                    "callback parameter type cannot be void; omit the parameter instead",
                );
                resolved.push(Ty::Error);
            } else {
                resolved.push(self.resolve_type(param));
            }
        }
        let result = match result {
            None => Ty::Void,
            Some(ty) => self.resolve_type(ty),
        };
        CallbackSig {
            params: resolved,
            result: Box::new(result),
        }
    }

    /// Resolve a syntactic type to a semantic type, reporting type diagnostics
    /// on the span of the type itself rather than the enclosing declaration.
    pub(crate) fn resolve_type(&mut self, ty: &Type) -> Ty {
        let span = ty.span();
        match ty {
            Type::Named(name, _) => {
                if let Some(primitive) = Ty::from_name(name) {
                    primitive
                } else if name == "cstr" {
                    Ty::CStr
                } else if name == "callback" {
                    Ty::Callback(CallbackSig::fixed())
                } else if name == "void" {
                    self.error(span, "'void' is only allowed as a callback result");
                    Ty::Error
                } else if self.interfaces.contains_key(name) {
                    Ty::Named(name.clone())
                } else if self.marks.contains_key(name) {
                    Ty::Mark(name.clone())
                } else if self.choices.contains_key(name) {
                    Ty::Choice(name.clone())
                } else if self.opaques.contains(name) {
                    Ty::Opaque(name.clone())
                } else {
                    self.error_unknown(
                        span,
                        format!("unknown type '{name}'"),
                        name,
                        NameSpace::Type,
                    );
                    Ty::Error
                }
            }
            Type::Slice(element, _) => Ty::Slice(Box::new(self.resolve_type(element))),
            Type::Array(array) => {
                let element = self.resolve_type(&array.element);
                let size = const_int(&array.size)
                    .ok_or_else(|| {
                        self.error(array.size.span, "array size must be a compile-time integer")
                    })
                    .unwrap_or(0);
                if size <= 0 {
                    self.error(array.size.span, "array size must be positive");
                    Ty::Error
                } else {
                    Ty::Array(Box::new(element), size as u64)
                }
            }
            Type::Callback { params, result, .. } => {
                Ty::Callback(self.resolve_callback_sig(params, result.as_deref()))
            }
            Type::Never(_) => Ty::Never,
            Type::Generic(name, args, _) if name == "ptr" => {
                if args.len() != 1 {
                    self.error(span, "'ptr' requires exactly one type argument");
                    return Ty::Error;
                }
                let inner = self.resolve_type(&args[0]);
                self.check_pointer_target(&inner, span);
                Ty::Ptr(Box::new(inner))
            }
            Type::Generic(name, _, _) => {
                self.error(
                    span,
                    format!("generic type '{name}' must be instantiated before checking"),
                );
                Ty::Error
            }
        }
    }

    /// A raw pointer may point at any value with a stable C layout. Callbacks
    /// are already addresses (a function-pointer typedef), and `Code`, `void`
    /// and `!` have no runtime representation to point at.
    pub(crate) fn check_pointer_target(&mut self, inner: &Ty, span: Span) {
        if matches!(
            inner,
            Ty::Void | Ty::Never | Ty::Code | Ty::Callback(_) | Ty::IntLiteral | Ty::FloatLiteral
        ) {
            self.error(span, format!("cannot form a pointer to type {inner}"));
        }
    }

    /// Side-effect-free type resolution for the effect prepass and region
    /// tracking. Unknown names become `Ty::Error`; diagnostics are produced by
    /// the real body check, so this helper must never emit any.
    pub(crate) fn resolve_type_pure(&self, ty: &Type) -> Ty {
        match ty {
            Type::Named(name, _) => {
                if let Some(primitive) = Ty::from_name(name) {
                    primitive
                } else if name == "cstr" {
                    Ty::CStr
                } else if name == "callback" {
                    Ty::Callback(CallbackSig::fixed())
                } else if name == "void" {
                    Ty::Void
                } else if self.interfaces.contains_key(name) {
                    Ty::Named(name.clone())
                } else if self.marks.contains_key(name) {
                    Ty::Mark(name.clone())
                } else if self.choices.contains_key(name) {
                    Ty::Choice(name.clone())
                } else if self.opaques.contains(name) {
                    Ty::Opaque(name.clone())
                } else {
                    Ty::Error
                }
            }
            Type::Slice(element, _) => Ty::Slice(Box::new(self.resolve_type_pure(element))),
            Type::Array(array) => {
                let element = self.resolve_type_pure(&array.element);
                let size = const_int(&array.size).unwrap_or(0);
                if size <= 0 {
                    Ty::Error
                } else {
                    Ty::Array(Box::new(element), size as u64)
                }
            }
            Type::Callback { params, result, .. } => {
                let params = params
                    .iter()
                    .map(|param| self.resolve_type_pure(param))
                    .collect();
                let result = match result.as_deref() {
                    None => Ty::Void,
                    Some(ty) => self.resolve_type_pure(ty),
                };
                Ty::Callback(CallbackSig {
                    params,
                    result: Box::new(result),
                })
            }
            Type::Never(_) => Ty::Never,
            Type::Generic(name, args, _) if name == "ptr" => {
                let inner = args
                    .first()
                    .map(|arg| self.resolve_type_pure(arg))
                    .unwrap_or(Ty::Error);
                Ty::Ptr(Box::new(inner))
            }
            Type::Generic(name, _, _) => {
                let _ = name;
                Ty::Error
            }
        }
    }

    /// Like [`types::assignable`], with the single literal coercion the FFI
    /// boundary needs: a string literal may initialize a `cstr`. Arbitrary
    /// `[u8]` values are not NUL-terminated, so they are rejected.
    pub(crate) fn assignable_expr(&self, expected: &Ty, actual: &Ty, expr: &Expr) -> bool {
        if matches!(expected, Ty::CStr) {
            return match actual {
                Ty::CStr => true,
                Ty::Slice(element) => {
                    **element == Ty::U8 && matches!(&expr.kind, ExprKind::String(_))
                }
                _ => false,
            };
        }
        if matches!(expected, Ty::Array(_, _)) {
            return types::array_assignable(expected, actual);
        }
        types::assignable(expected, actual)
    }
}
