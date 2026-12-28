use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------
    pub(crate) fn check_expr(&mut self, expr: &Expr) -> Ty {
        // The immediate `fmt::(...)` directive is only legal as the root call
        // of an output argument. Any wrapper expression consumes that slot.
        if !matches!(expr.kind, ExprKind::Call { .. }) {
            self.fmt_direct_arg = false;
        }
        match &expr.kind {
            ExprKind::GenericType { .. } => {
                // TODO(generics): resolve `Name<T>.Variant` once the checker
                // accepts instantiated generic choices and unit variants.
                self.error(
                    expr.span,
                    "generic choice variant references are not supported yet",
                );
                Ty::Error
            }
            ExprKind::Int(_) => Ty::IntLiteral,
            ExprKind::Float(_) => Ty::FloatLiteral,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Char(_) => Ty::U8,
            ExprKind::String(_) => Ty::Slice(Box::new(Ty::U8)),
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => self.check_slice_literal(element_type.as_ref(), elements, expr.span),
            ExprKind::ArrayLiteral { element_type, kind } => {
                self.check_array_literal(element_type.as_ref(), kind, expr.span)
            }
            ExprKind::Ident(name) => match self.lookup(name) {
                Some(var) => {
                    let ty = var.ty.clone();
                    let initialized = var.initialized;
                    let moved = path_is_moved(&var.moved, "");
                    if !initialized {
                        let init_suggestion = match &var.ty {
                            Ty::Slice(_) => "alloc(-&gt; name, T, n) or [T:]".to_string(),
                            Ty::Named(name) if self.interfaces.contains_key(name) => {
                                "Shape { fields... }".to_string()
                            }
                            Ty::Choice(_) => "Choice.Variant(value)".to_string(),
                            Ty::Mark(_) => "Mark.Variant".to_string(),
                            Ty::Bool => "true or false".to_string(),
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64 => "a numeric literal".to_string(),
                            Ty::F32 | Ty::F64 => "a float literal".to_string(),
                            Ty::CStr => "a string literal".to_string(),
                            Ty::Opaque(_) => "an opaque handle".to_string(),
                            _ => "a value".to_string(),
                        };
                        self.error_initialize_with(
                            expr.span,
                            format!("use of uninitialized variable '{name}'"),
                            init_suggestion,
                        );
                    } else if moved {
                        self.error_moved(
                            expr.span,
                            format!("use of moved value '{name}'"),
                            name,
                            "",
                        );
                    }
                    ty
                }
                None => {
                    self.error_unknown(
                        expr.span,
                        format!("unknown variable '{name}'"),
                        name,
                        NameSpace::Variable,
                    );
                    Ty::Error
                }
            },
            ExprKind::Unary { op, operand } => match op {
                UnaryOp::Neg => {
                    let ty = self.check_expr(operand);
                    if !ty.is_numeric() && !ty.is_error() {
                        self.error(
                            expr.span,
                            format!("unary '-' requires a numeric operand, found {ty}"),
                        );
                    }
                    ty
                }
                UnaryOp::Not => {
                    let ty = self.check_expr(operand);
                    if !matches!(ty, Ty::Bool | Ty::Error) {
                        self.error(
                            expr.span,
                            format!("'not' requires a bool operand, found {ty}"),
                        );
                    }
                    Ty::Bool
                }
                UnaryOp::BitNot => {
                    let ty = self.check_expr(operand);
                    if !ty.is_integer() && !ty.is_error() {
                        self.error(
                            expr.span,
                            format!("'~' requires an integer operand, found {ty}"),
                        );
                    }
                    ty
                }
            },
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Is {
                    return self.check_is_expr(left, right);
                }
                let left_ty = self.check_expr(left);
                let right_ty = self.check_expr(right);
                if matches!(op, BinaryOp::Div | BinaryOp::Mod) && const_int(right) == Some(0) {
                    self.error(
                        right.span,
                        if *op == BinaryOp::Div {
                            "division by zero"
                        } else {
                            "remainder by zero"
                        },
                    );
                }
                // Lightweight compile-time overflow check for constant integer
                // operands. Runtime checked arithmetic still applies otherwise.
                if let (Some(left_value), Some(right_value)) = (const_int(left), const_int(right)) {
                    let overflow = match op {
                        BinaryOp::Add => left_value.checked_add(right_value).is_none(),
                        BinaryOp::Sub => left_value.checked_sub(right_value).is_none(),
                        BinaryOp::Mul => left_value.checked_mul(right_value).is_none(),
                        _ => false,
                    };
                    if overflow {
                        self.error(expr.span, "integer overflow in constant expression");
                    }
                }
                if is_concrete_integer(&right_ty) {
                    self.check_literal_range(left, &right_ty);
                }
                if is_concrete_integer(&left_ty) {
                    self.check_literal_range(right, &left_ty);
                }
                if matches!(op, BinaryOp::Shl | BinaryOp::Shr) {
                    self.check_shift_count(right, &left_ty);
                }
                self.check_binary(*op, &left_ty, &right_ty, expr.span)
            }
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                self.check_interface_literal(name, fields, expr.span)
            }
            ExprKind::Cast { expr: inner, ty } => {
                let target = self.resolve_type(ty);
                let source = self.check_expr(inner);
                // Forming a typed pointer from an address or an integer is a
                // memory operation; the reverse observation is safe. This must
                // run for allowed casts too, before the reject branch below.
                if target.is_ptr()
                    && (source.is_numeric() || source.is_opaque() || source.is_cstr())
                    && self.unsafe_depth == 0
                {
                    self.error(
                        ty.span(),
                        "converting to a pointer requires an 'unsafe' or 'protect' block",
                    );
                }
                if !(source.is_error()
                    || target.is_error()
                    || source.is_numeric() && target.is_numeric()
                    || (source.is_cstr() && target.is_slice_of_u8())
                    || (source.is_slice_of_u8() && target.is_cstr())
                    || (source.is_opaque() && target.is_numeric())
                    || (source.is_numeric() && target.is_opaque())
                    || (source.is_bool() && target.is_numeric())
                    || (source.is_numeric() && target.is_bool())
                    || (source.is_mark() && target.is_numeric())
                    || (source.is_numeric() && target.is_mark())
                    || (source.is_choice() && target.is_numeric())
                    || (source.is_numeric() && target.is_choice())
                    || (source.is_ptr() && target.is_ptr())
                    || (source.is_ptr() && (target.is_numeric() || target.is_opaque()))
                    || (source.is_numeric() && target.is_ptr())
                    || (source.is_opaque() && target.is_ptr())
                    || (source.is_cstr() && target.is_ptr())
                    || (source.is_ptr() && target.is_cstr()))
                {
                    let suggestion = match (&source, &target) {
                        (
                            Ty::I8 | Ty::U8 | Ty::I16 | Ty::U16 | Ty::I32 | Ty::U32,
                            Ty::I64 | Ty::U64,
                        ) => Some("as i64".to_string()),
                        (
                            Ty::I64 | Ty::U64,
                            Ty::I32 | Ty::U32 | Ty::I16 | Ty::U16 | Ty::I8 | Ty::U8,
                        ) => Some("as i32".to_string()),
                        (Ty::F32, Ty::F64) => Some("as f64".to_string()),
                        (Ty::F64, Ty::F32) => Some("as f32".to_string()),
                        (Ty::CStr, Ty::Slice(_)) => Some("as [u8]".to_string()),
                        (Ty::Slice(_), Ty::CStr) => Some("as cstr".to_string()),
                        // Numeric to float and float to numeric
                        (
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                            Ty::F32 | Ty::F64,
                        ) => Some("as f64".to_string()),
                        (
                            Ty::F32 | Ty::F64,
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                        ) => Some("as i32".to_string()),
                        // Numeric to cstr and cstr to numeric
                        (
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                            Ty::CStr,
                        ) => Some("as cstr".to_string()),
                        (
                            Ty::CStr,
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                        ) => Some("as i32".to_string()),
                        _ => None,
                    };
                    if let Some(cast) = suggestion {
                        self.error_cast_to(
                            ty.span(),
                            format!("cannot cast {source} to {target}"),
                            cast,
                        );
                    } else {
                        self.error(ty.span(), format!("cannot cast {source} to {target}"));
                    }
                }
                target
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => self.check_call(callee, type_args, args, expr.span),
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => self.check_alloc(target, element_type, count, expr.span),
            ExprKind::Move(value) => self.check_move(value),
            ExprKind::Copy(value) => self.check_copy(value),
            ExprKind::Comptime(inner) => {
                // A comptime expression evaluates with a temporary protect arena,
                // so comptime-protect (and comptime-protect-unsafe) flows may be
                // called inside it without an enclosing runtime protect block.
                let saved_protect = self.protect_grant_depth;
                self.protect_grant_depth += 1;
                let ty = self.check_expr(inner);
                self.protect_grant_depth = saved_protect;
                ty
            }
            ExprKind::Member { base, field } => {
                // `Name.Variant` is a variant reference, not a field access.
                // Marks use it as a value; choice variants are only valid as
                // constructors (`Name.Variant(value)`) or `is` operands.
                if let ExprKind::Ident(name) = &base.kind {
                    if let Some(info) = self.marks.get(name) {
                        if info.variants.contains_key(field) {
                            return Ty::Mark(name.clone());
                        }
                        self.error(expr.span, format!("mark '{name}' has no variant '{field}'"));
                        return Ty::Error;
                    }
                    if self.choices.contains_key(name) {
                        self.error(
                            expr.span,
                            format!(
                                "choice variant '{name}.{field}' must be constructed with a value: {name}.{field}(value)"
                            ),
                        );
                        return Ty::Error;
                    }
                }
                let base_ty = self.check_base_type(base);
                let ty = self.member_type(&base_ty, field, expr.span);
                self.check_place_state(expr, expr.span);
                ty
            }
            ExprKind::Index { base, index } => {
                if let Some(idx) = const_int(index) {
                    if let ExprKind::SliceLiteral { elements, .. } = &base.kind {
                        let len = elements.len() as i128;
                        if idx < 0 || idx >= len {
                            self.error(
                                index.span,
                                format!("slice index {idx} is out of bounds for length {len}"),
                            );
                        }
                    }
                }
                let base_ty = self.check_base_type(base);
                let index_ty = self.check_expr(index);
                let ty = self.check_index(&base_ty, index, &index_ty, expr.span);
                self.check_place_state(expr, expr.span);
                ty
            }
            // Placement was validated during expansion. The nodes remain in
            // comptime flow bodies as data, so the checker only needs types.
            ExprKind::Quote(_) => Ty::Code,
            ExprKind::Unquote(inner) => self.check_expr(inner),
        }
    }

    /// Type-check `[a, b]`, `[T: a, b]` or `[T:]`.
    pub(crate) fn check_slice_literal(
        &mut self,
        element_type: Option<&Type>,
        elements: &[Expr],
        span: Span,
    ) -> Ty {
        if let Some(element_type) = element_type {
            let element_ty = self.resolve_type(element_type);
            for element in elements {
                let actual = self.check_expr(element);
                if !self.assignable_expr(&element_ty, &actual, element) {
                    self.error(
                        element.span,
                        format!("slice literal element has type {actual}, expected {element_ty}"),
                    );
                }
                self.check_literal_range(element, &element_ty);
                self.reject_implicit_copy(element, &actual);
            }
            return Ty::Slice(Box::new(element_ty));
        }

        let mut types_in_literal: Vec<Ty> = Vec::with_capacity(elements.len());
        let mut inferred: Option<Ty> = None;
        for element in elements {
            let actual = self.check_expr(element);
            types_in_literal.push(actual.clone());
            if actual.is_error() {
                continue;
            }
            inferred = Some(match inferred {
                None => actual,
                Some(previous) => {
                    if let Some(common) = types::common_numeric(&previous, &actual) {
                        common
                    } else if previous == actual {
                        previous
                    } else {
                        self.error_with_suggestion(
                            element.span,
                            format!(
                                "slice literal elements have incompatible types {previous} and {actual}"
                            ),
                            "make all elements the same type",
                        );
                        Ty::Error
                    }
                }
            });
        }

        let element_ty = match inferred {
            Some(ty) => ty.concretize(),
            None => {
                if elements.is_empty() {
                    self.error(
                        span,
                        "cannot infer the element type of an empty slice literal; write [T:]",
                    );
                }
                Ty::Error
            }
        };

        for (element, actual) in elements.iter().zip(types_in_literal.iter()) {
            self.check_literal_range(element, &element_ty);
            self.reject_implicit_copy(element, actual);
        }

        Ty::Slice(Box::new(element_ty))
    }

    /// Type-check `[value; N]` or `[T: a, b, c]` (array literal).
    pub(crate) fn check_array_literal(
        &mut self,
        element_type: Option<&Type>,
        kind: &ArrayLiteralKind,
        span: Span,
    ) -> Ty {
        match kind {
            ArrayLiteralKind::Repeated(value, size) => {
                // `[value; N]` - repeated value
                let size_val = const_int(size)
                    .ok_or_else(|| {
                        self.error(size.span, "array size must be a compile-time integer")
                    })
                    .unwrap_or(0);
                if size_val <= 0 {
                    self.error(size.span, "array size must be positive");
                    return Ty::Error;
                }

                let actual = self.check_expr(value);
                // `[value; N]` has no element type in its surface form; infer
                // it from the value instead of typing the array as `<error>`.
                let expected = element_type
                    .as_ref()
                    .map(|ty| self.resolve_type(ty))
                    .unwrap_or_else(|| actual.clone().concretize());

                if !self.assignable_expr(&expected, &actual, value) {
                    self.error(
                        value.span,
                        format!("array element has type {actual}, expected {expected}"),
                    );
                }
                self.check_literal_range(value, &expected);
                self.reject_implicit_copy(value, &actual);

                Ty::Array(Box::new(expected), size_val as u64)
            }
            ArrayLiteralKind::Explicit(elements) => {
                // `[T; N: a, b, c]` - explicit elements
                let expected = element_type
                    .as_ref()
                    .map(|ty| self.resolve_type(ty))
                    .unwrap_or(Ty::Error);

                let Ty::Array(elem_ty, array_size) = &expected else {
                    self.error(span, "expected array type");
                    return Ty::Error;
                };

                if elements.len() != *array_size as usize {
                    self.error(
                        span,
                        format!(
                            "array literal has {} elements, but array type requires {}",
                            elements.len(),
                            array_size
                        ),
                    );
                    return Ty::Error;
                }

                for element in elements {
                    let actual = self.check_expr(element);
                    if !self.assignable_expr(elem_ty, &actual, element) {
                        self.error(
                            element.span,
                            format!("array element has type {actual}, expected {elem_ty}"),
                        );
                    }
                    self.check_literal_range(element, elem_ty);
                    self.reject_implicit_copy(element, &actual);
                }

                expected
            }
        }
    }

    /// Type of the base of a member/index access. Places are read through
    /// `lvalue_info` so the whole ownership path is considered, but the read
    /// itself is reported by [`Checker::check_place_state`].
    pub(crate) fn check_base_type(&mut self, base: &Expr) -> Ty {
        if is_place(base) {
            self.lvalue_info(base).ty
        } else {
            self.check_expr(base)
        }
    }

    pub(crate) fn check_place_state(&mut self, expr: &Expr, span: Span) {
        let (Some(root), Some(path)) = (place_root(expr), place_path(expr)) else {
            return;
        };
        let Some((initialized, moved)) = self
            .lookup(&root)
            .map(|var| (var.initialized, path_is_moved(&var.moved, &path)))
        else {
            return;
        };
        if !initialized {
            self.error(span, format!("use of uninitialized variable '{root}'"));
        } else if moved {
            self.error_moved(span, format!("use of moved value '{root}'"), &root, &path);
        }
    }

    pub(crate) fn check_interface_literal(
        &mut self,
        name: &str,
        fields: &[FieldInit],
        span: Span,
    ) -> Ty {
        if !self.interfaces.contains_key(name) {
            self.error_unknown(
                span,
                format!("unknown shape '{name}'"),
                name,
                NameSpace::Type,
            );
            for field in fields {
                self.check_expr(&field.value);
            }
            return Ty::Error;
        }

        let mut seen = HashSet::new();
        for field in fields {
            let value_ty = self.check_expr(&field.value);
            let duplicate = !seen.insert(field.name.clone());
            match self.interface_field(name, &field.name) {
                Some(info) => {
                    if !self.assignable_expr(&info.ty, &value_ty, &field.value) {
                        self.error(
                            field.value.span,
                            format!(
                                "field '{}' has type {}, expected {}",
                                field.name, value_ty, info.ty
                            ),
                        );
                    }
                    self.check_literal_range(&field.value, &info.ty);
                    self.reject_implicit_copy(&field.value, &value_ty);
                }
                None => self.error(
                    field.value.span,
                    format!("unknown field '{}' in literal '{name}'", field.name),
                ),
            }
            if duplicate {
                self.error(
                    field.value.span,
                    format!("duplicate field '{}' in literal '{name}'", field.name),
                );
            }
        }

        let info = self.interfaces.get(name).cloned().expect("known interface");
        for field in &info.fields {
            if !field.has_default && !fields.iter().any(|init| init.name == field.name) {
                self.error(
                    span,
                    format!("missing field '{}' in literal '{name}'", field.name),
                );
            }
        }

        Ty::Named(name.to_string())
    }

    pub(crate) fn check_shift_count(&mut self, value: &Expr, ty: &Ty) {
        let Some(count) = const_int(value) else {
            return;
        };
        let bits = integer_bits(ty).unwrap_or(32);
        if count < 0 || count as u128 >= bits {
            self.error_use_instead(
                value.span,
                format!("shift count {count} is out of range for {ty} (0..{bits})"),
                format!("a value in 0..{bits}"),
            );
        }
    }

    /// Check `value is Name.Variant`. The right operand is a variant reference,
    /// not an expression that can be evaluated on its own, so it is inspected
    /// directly instead of going through `check_expr`.
    pub(crate) fn check_is_expr(&mut self, left: &Expr, right: &Expr) -> Ty {
        let left_ty = self.check_expr(left);

        let ExprKind::Member { base, field } = &right.kind else {
            self.error(
                right.span,
                "'is' expects a choice variant on the right, such as 'Result.Ok'",
            );
            self.check_expr(right);
            return Ty::Bool;
        };
        let ExprKind::Ident(choice_name) = &base.kind else {
            self.error(
                right.span,
                "'is' expects a choice variant on the right, such as 'Result.Ok'",
            );
            self.check_expr(right);
            return Ty::Bool;
        };

        let Ty::Choice(actual) = &left_ty else {
            if !left_ty.is_error() {
                self.error(
                    left.span,
                    format!("'is' requires a choice value on the left, found {left_ty}"),
                );
            }
            return Ty::Bool;
        };
        if actual != choice_name {
            self.error(
                right.span,
                format!("variant '{choice_name}.{field}' does not belong to choice '{actual}'"),
            );
            return Ty::Bool;
        }
        let Some(info) = self.choices.get(actual) else {
            return Ty::Bool;
        };
        if !info.variants.contains_key(field) {
            self.error(
                right.span,
                format!("choice '{actual}' has no variant '{field}'"),
            );
        }
        Ty::Bool
    }

    pub(crate) fn check_binary(&mut self, op: BinaryOp, left: &Ty, right: &Ty, span: Span) -> Ty {
        match op {
            // `is` is checked by `check_is_expr`, which needs the right-hand
            // expression to find the choice variant. This arm is unreachable
            // for well-formed ASTs.
            BinaryOp::Is => {
                self.error(span, "'is' expects a choice variant on the right");
                Ty::Bool
            }
            BinaryOp::Or | BinaryOp::And => {
                if !matches!(left, Ty::Bool | Ty::Error) {
                    self.error(
                        span,
                        format!("operator requires bool operands, found {left}"),
                    );
                }
                if !matches!(right, Ty::Bool | Ty::Error) {
                    self.error(
                        span,
                        format!("operator requires bool operands, found {right}"),
                    );
                }
                Ty::Bool
            }
            BinaryOp::Eq | BinaryOp::Neq => {
                if left.is_error() || right.is_error() {
                    return Ty::Bool;
                }
                // Equality is structural: two values of the same type are
                // equal when every field, payload or element is equal. The
                // backend emits a type-directed helper for composites; only
                // scalars can use C's native `==`.
                let left_caps = types::comparison_caps(left, self);
                let right_caps = types::comparison_caps(right, self);
                let numeric_pair = left.is_numeric()
                    && right.is_numeric()
                    && types::common_numeric(left, right).is_some();
                let comparable = (left == right && left_caps.eq && right_caps.eq) || numeric_pair;
                if !comparable {
                    self.error(
                        span,
                        format!(
                            "cannot compare {left} with {right}; both operands must have the same comparable type"
                        ),
                    );
                }
                Ty::Bool
            }
            BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => {
                if left.is_error() || right.is_error() {
                    return Ty::Bool;
                }
                // Ordering is total for numbers, bool, marks, cstr, shapes,
                // choices and slices. Opaque handles and callbacks are not
                // orderable; composites use a lexicographic helper.
                let left_caps = types::comparison_caps(left, self);
                let right_caps = types::comparison_caps(right, self);
                let numeric_pair = left.is_numeric()
                    && right.is_numeric()
                    && types::common_numeric(left, right).is_some();
                let orderable = (left == right && left_caps.ord && right_caps.ord) || numeric_pair;
                if !orderable {
                    self.error(
                        span,
                        format!(
                            "cannot order {left} with {right}; both operands must have the same orderable type"
                        ),
                    );
                }
                Ty::Bool
            }
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => {
                if left.is_error() || right.is_error() {
                    return Ty::Error;
                }
                // Concatenação de slices: [T] + [T] => [T].
                if let (Ty::Slice(a_elem), Ty::Slice(b_elem)) = (&left, &right)
                    && **a_elem == **b_elem
                {
                    return left.clone();
                }
                // Repetição de slices: [T] * n => [T] e n * [T] => [T].
                if matches!(op, BinaryOp::Mul) {
                    if let (
                        Ty::Slice(_elem),
                        Ty::IntLiteral
                        | Ty::U8
                        | Ty::U16
                        | Ty::U32
                        | Ty::U64
                        | Ty::I8
                        | Ty::I16
                        | Ty::I32
                        | Ty::I64,
                    ) = (&left, &right)
                    {
                        return left.clone();
                    }
                    if let (
                        Ty::IntLiteral
                        | Ty::U8
                        | Ty::U16
                        | Ty::U32
                        | Ty::U64
                        | Ty::I8
                        | Ty::I16
                        | Ty::I32
                        | Ty::I64,
                        Ty::Slice(_elem),
                    ) = (&left, &right)
                    {
                        return left.clone();
                    }
                }
                match types::common_numeric(left, right) {
                    Some(common) => common,
                    None => {
                        self.error(
                            span,
                            format!("operator requires numeric operands, found {left} and {right}"),
                        );
                        Ty::Error
                    }
                }
            }
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor => {
                if left.is_error() || right.is_error() {
                    return Ty::Error;
                }
                if !left.is_integer() || !right.is_integer() {
                    self.error(
                        span,
                        format!(
                            "bitwise operator requires integer operands, found {left} and {right}"
                        ),
                    );
                    return Ty::Error;
                }
                types::common_numeric(left, right).unwrap_or(Ty::Error)
            }
            BinaryOp::Shl | BinaryOp::Shr => {
                if left.is_error() || right.is_error() {
                    return Ty::Error;
                }
                if !left.is_integer() || !right.is_integer() {
                    self.error(
                        span,
                        format!("shift requires integer operands, found {left} and {right}"),
                    );
                    return Ty::Error;
                }
                left.clone()
            }
            BinaryOp::Mod => {
                if left.is_error() || right.is_error() {
                    return Ty::Error;
                }
                if !left.is_integer() && !left.is_float() {
                    self.error(
                        span,
                        format!("'%' requires numeric operands, found {left} and {right}"),
                    );
                    return Ty::Error;
                }
                if !right.is_integer() && !right.is_float() {
                    self.error(
                        span,
                        format!("'%' requires numeric operands, found {left} and {right}"),
                    );
                    return Ty::Error;
                }
                types::common_numeric(left, right).unwrap_or(Ty::Error)
            }
        }
    }

    pub(crate) fn check_call(
        &mut self,
        callee: &Expr,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        // `Name.Variant(value)` constructs a choice value. It is not a call to
        // a named flow, so handle it before the ordinary call rules.
        if let ExprKind::Member { base, field } = &callee.kind
            && let ExprKind::Ident(choice_name) = &base.kind
            && self.choices.contains_key(choice_name)
        {
            return self.check_choice_constructor(choice_name, field, args, span);
        }

        let ExprKind::Ident(name) = &callee.kind else {
            self.error(callee.span, "only named functions can be called");
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        };
        // Only the outermost call of an output argument may be `fmt::(...)`.
        // Clear the slot before any nested call is checked.
        let direct_fmt = self.fmt_direct_arg;
        self.fmt_direct_arg = false;

        // Raw-pointer intrinsics are generic over the pointee type, so they are
        // checked here instead of being registered with a fixed signature.
        if matches!(
            name.as_str(),
            "addr_of"
                | "deref"
                | "ptr_offset"
                | "ptr_is_null"
                | "ptr_null"
                | "ptr_of"
                | "slice_ptr"
        ) {
            return self.check_pointer_call(name, type_args, args, span);
        }

        // `zeroed<T>()` is the explicit zero value of a type: the same value an
        // uninitialized typed binding starts with in the LLVM backend.
        if name == "zeroed" {
            return self.check_zeroed_call(type_args, args, span);
        }

        // `len(xs)` is a compiler intrinsic: slices carry their length, so no
        // library function is needed. The name is reserved (`SINTAXE.md`).
        if name == "len" {
            if args.len() != 1 {
                self.error(
                    span,
                    format!("len expects 1 argument, found {}", args.len()),
                );
                for arg in args {
                    self.check_unmatched_arg(arg);
                }
                return Ty::U64;
            }
            let arg = &args[0];
            let ty = self.check_expr(&arg.value);
            if !matches!(ty, Ty::Slice(_) | Ty::Array(_, _) | Ty::Error) {
                self.error(arg.value.span, format!("len expects a slice, found {ty}"));
            }
            return Ty::U64;
        }

        if name == "assert_eq" {
            if args.len() != 2 {
                self.error(
                    span,
                    format!("assert_eq expects 2 arguments, found {}", args.len()),
                );
                for arg in args {
                    self.check_unmatched_arg(arg);
                }
                return Ty::I32;
            }
            let t0 = self.check_expr(&args[0].value);
            let t1 = self.check_expr(&args[1].value);
            if !t0.is_error() && !t1.is_error() && t0 != t1 {
                self.error(
                    args[1].value.span,
                    format!("assert_eq expects equal types, found {t0} and {t1}"),
                );
            }
            return Ty::I32;
        }

        // `view(xs, start, end)` is a zero-copy subslice intrinsic. It has no
        // fixed element type, so it is checked here instead of being registered
        // with a concrete signature in `collect_names`.
        if name == "view" {
            return self.check_view_call(args, span);
        }

        // `callback(flow)` builds a C callback value from a Loi flow. The
        // signature is inferred from the flow and checked at each use site.
        if name == "callback" {
            return self.check_callback_call(args, span);
        }

        // `print_int` and `print_float` are generic over the numeric width so
        // callers do not have to cast every value to i64/f64 by hand.
        if matches!(name.as_str(), "print_int" | "print_float") {
            if args.len() != 1 {
                self.error(
                    span,
                    format!("{name} expects 1 argument, found {}", args.len()),
                );
                for arg in args {
                    self.check_unmatched_arg(arg);
                }
                return Ty::Void;
            }
            let arg = &args[0];
            if arg.direction != Direction::In {
                self.error(arg.value.span, format!("{name} expects a '<-' argument"));
            }
            let ty = self.check_expr(&arg.value);
            if name == "print_int" && !ty.is_integer() && !ty.is_error() {
                self.error(
                    arg.value.span,
                    format!("print_int expects an integer, found {ty}"),
                );
            }
            if name == "print_float" && !ty.is_float() && !ty.is_error() {
                self.error(
                    arg.value.span,
                    format!("print_float expects a float, found {ty}"),
                );
            }
            return Ty::Void;
        }

        // `printf` is variadic: the first argument is a literal format string
        // whose conversions decide how many values follow and of which kind.
        if name == "printf" {
            return self.check_printf_call(args, span);
        }
        // `fmt::(...)` is the immediate spelling of `format(...)`, allowed only
        // where the produced bytes are consumed at once by an output intrinsic.
        if name == "fmt::" {
            if !direct_fmt {
                self.error(
                    callee.span,
                    "fmt::(...) must be used directly inside print, eprint or panic",
                );
            }
            return self.check_format_call(args, span);
        }
        if name == "format" {
            return self.check_format_call(args, span);
        }

        let Some(signature) = self.functions.get(name).cloned() else {
            self.error_unknown(
                callee.span,
                format!("unknown function '{name}'"),
                name,
                NameSpace::Function,
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        };

        // Declared memory contracts are checked at the call site. The two
        // authorizations are independent: a `protect` block does not grant
        // `unsafe`, and an `unsafe` block does not provide a protected region.
        // The call also inherits the transitive requirements of its callees,
        // so a wrapper cannot hide a downstream `protect` or `unsafe flow`.
        let summary = self.flow_summaries.get(name);
        let requires_protect = signature.protect
            || signature.comptime_protect
            || summary.is_some_and(|summary| summary.requires_protect);
        let requires_comptime_protect = signature.comptime_protect
            || summary.is_some_and(|summary| summary.requires_comptime_protect);
        let requires_unsafe =
            signature.unsafe_ || summary.is_some_and(|summary| summary.requires_unsafe);
        if requires_protect
            && self.current_protect_region().is_none()
            && self.protect_grant_depth == 0
        {
            let requirement = if requires_comptime_protect {
                "a 'protect' context with a temporary comptime arena"
            } else {
                "a 'protect' context"
            };
            self.error(span, format!("flow '{name}' requires {requirement}"));
        }
        if requires_unsafe && self.unsafe_block_depth == 0 {
            self.error(
                span,
                format!("flow '{name}' requires an explicit 'unsafe' block"),
            );
        }

        // Calling a foreign function is a memory-affecting operation: it may
        // read/write arbitrary memory and is only legal in an `unsafe` or
        // `protect` context.
        if signature.external && self.unsafe_depth == 0 {
            self.error(
                span,
                format!("extern flow '{name}' requires an 'unsafe' or 'protect' block"),
            );
        }

        if self.pure_function && (signature.io || signature.allocates) {
            self.error(
                span,
                format!("pure flow cannot call io/alloc flow '{name}'"),
            );
        }
        // A guarded resource's release flow is inserted on every exit path by
        // `guard`; calling it explicitly would release the resource twice.
        if let Some(resource) = self.guarded_release_target(name, args) {
            self.error(
                span,
                format!(
                    "cannot call '{name}' on guarded resource '{resource}'; it is released automatically by 'guard'"
                ),
            );
        }

        let variadic_index = signature.params.iter().position(|param| param.variadic);
        let required = variadic_index.unwrap_or(signature.params.len());
        if variadic_index.is_some() {
            if args.len() < required {
                self.error(
                    span,
                    format!(
                        "function '{}' expects at least {} argument(s), found {}",
                        name,
                        required,
                        args.len()
                    ),
                );
            }
        } else if args.len() != signature.params.len() {
            self.error(
                span,
                format!(
                    "function '{}' expects {} argument(s), found {}",
                    name,
                    signature.params.len(),
                    args.len()
                ),
            );
        }

        let may_allocate = self
            .summary(name)
            .is_some_and(|summary| summary.unguarded_allocations);
        let mut out_targets = Vec::new();
        let output_arg = matches!(name.as_str(), "print" | "eprint" | "panic");
        // A variadic parameter is seen by the body as `[]T`, but each call-site
        // argument is checked against `T` so literals get the right range and
        // coercion diagnostics.
        let vararg_param = variadic_index.map(|index| {
            let mut param = signature.params[index].clone();
            if let Ty::Slice(element) = &param.ty {
                param.ty = (**element).clone();
            }
            param.variadic = false;
            param
        });
        for (index, arg) in args.iter().enumerate() {
            if let Some(param) = vararg_param.as_ref()
                && index >= required
            {
                self.fmt_direct_arg = output_arg;
                let info = self.check_call_arg(arg, param, may_allocate, name, index);
                self.fmt_direct_arg = false;
                if let Some(info) = info {
                    out_targets.push((index, info));
                }
                continue;
            }
            match signature.params.get(index) {
                Some(param) => {
                    self.fmt_direct_arg = output_arg;
                    let info = self.check_call_arg(arg, param, may_allocate, name, index);
                    self.fmt_direct_arg = false;
                    if let Some(info) = info {
                        out_targets.push((index, info));
                    }
                }
                None => self.check_unmatched_arg(arg),
            }
        }

        // Ownership summaries are indexed by declared parameter. Trailing
        // arguments have no declared slot, so the region passes only see the
        // fixed prefix.
        let fixed_signature = match variadic_index {
            Some(index) => FunctionSig {
                params: signature.params[..index].to_vec(),
                ..signature.clone()
            },
            None => signature.clone(),
        };
        self.check_call_aliasing(name, args, &fixed_signature);
        self.apply_parameter_consumption(name, args, &fixed_signature);
        self.propagate_call_regions(name, args, &fixed_signature, &out_targets);
        self.propagate_call_views(name, args, &out_targets);

        signature.return_type
    }

    /// Check the `view` intrinsic: `view(xs, start, end)` returns a zero-copy
    /// subslice of `xs`. The caller's storage stays borrowed for as long as the
    /// resulting value is live; no allocation or element copy takes place.
    pub(crate) fn check_view_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        if args.len() != 3 {
            self.error(
                span,
                format!("view expects 3 argument(s), found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        for arg in args {
            if arg.direction != Direction::In {
                self.error(arg.value.span, "view expects a '<-' argument");
            }
        }
        let source = self.check_expr(&args[0].value);
        let start = self.check_expr(&args[1].value);
        let end = self.check_expr(&args[2].value);
        let Ty::Slice(element) = source else {
            if !source.is_error() {
                self.error(
                    args[0].value.span,
                    format!("view expects a slice, found {source}"),
                );
            }
            return Ty::Error;
        };
        for (arg, ty) in [(&args[1], &start), (&args[2], &end)] {
            if !ty.is_integer() && !ty.is_error() {
                self.error(
                    arg.value.span,
                    format!("view expects an integer index, found {ty}"),
                );
            }
            self.check_literal_range(&arg.value, &Ty::U64);
        }
        Ty::Slice(element)
    }

    /// Check the raw-pointer intrinsics. They are generic over the pointee
    /// type, so they are handled before the ordinary call rules rather than
    /// being registered with a fixed signature.
    pub(crate) fn check_pointer_call(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        let arity = match name {
            "addr_of" | "deref" | "ptr_is_null" | "ptr_of" | "slice_ptr" => 1,
            "ptr_offset" => 2,
            "ptr_null" => 0,
            _ => unreachable!("checked by the caller"),
        };
        if args.len() != arity {
            self.error(
                span,
                format!("{name} expects {arity} argument(s), found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        // Creating, dereferencing, offsetting or null-initializing a raw
        // pointer is a memory operation. Inspecting one for null is safe.
        if name != "ptr_is_null" {
            if self.pure_function {
                self.error(
                    span,
                    format!("pure flow cannot use raw pointers ('{name}')"),
                );
            }
            if self.unsafe_depth == 0 {
                self.error(
                    span,
                    format!("{name} requires an 'unsafe' or 'protect' block"),
                );
            }
        }
        for arg in args {
            if arg.direction != Direction::In {
                self.error(arg.value.span, format!("{name} expects a '<-' argument"));
            }
        }
        match name {
            "addr_of" => {
                let value = &args[0].value;
                if !is_place(value) {
                    self.error(value.span, "addr_of expects a place expression");
                }
                let ty = self.check_expr(value).concretize();
                if ty.is_error() {
                    return Ty::Error;
                }
                if matches!(ty, Ty::Void | Ty::Never | Ty::Code | Ty::Callback(_)) {
                    self.error(value.span, format!("cannot form a pointer to type {ty}"));
                    return Ty::Error;
                }
                Ty::Ptr(Box::new(ty))
            }
            "ptr_of" | "slice_ptr" => {
                // `ptr_of(xs)` / `slice_ptr(xs)` returns a raw pointer to the
                // underlying buffer of a slice. Safe to form the pointer;
                // dereferencing requires `unsafe`/`protect`.
                let arg = &args[0].value;
                let ty = self.check_expr(arg).concretize();
                if ty.is_error() {
                    return Ty::Error;
                }
                let element = match ty {
                    Ty::Slice(element) => element,
                    other => {
                        self.error(
                            arg.span,
                            format!("ptr_of/slice_ptr expects a slice, found {other}"),
                        );
                        return Ty::Error;
                    }
                };
                Ty::Ptr(element)
            }
            "deref" => {
                let ty = self.check_expr(&args[0].value);
                match ty {
                    Ty::Ptr(inner) => *inner,
                    Ty::Error => Ty::Error,
                    other => {
                        self.error(
                            args[0].value.span,
                            format!("deref expects a pointer, found {other}"),
                        );
                        Ty::Error
                    }
                }
            }
            "ptr_offset" => {
                let pointer = self.check_expr(&args[0].value);
                let offset = self.check_expr(&args[1].value);
                if !offset.is_integer() && !offset.is_error() {
                    self.error(
                        args[1].value.span,
                        format!("ptr_offset expects an integer offset, found {offset}"),
                    );
                }
                match pointer {
                    Ty::Ptr(_) => pointer,
                    Ty::Error => Ty::Error,
                    other => {
                        self.error(
                            args[0].value.span,
                            format!("ptr_offset expects a pointer, found {other}"),
                        );
                        Ty::Error
                    }
                }
            }
            "ptr_is_null" => {
                let ty = self.check_expr(&args[0].value);
                if !matches!(ty, Ty::Ptr(_) | Ty::Error) {
                    self.error(
                        args[0].value.span,
                        format!("ptr_is_null expects a pointer, found {ty}"),
                    );
                }
                Ty::Bool
            }
            "ptr_null" => {
                if type_args.len() != 1 {
                    self.error(
                        span,
                        format!(
                            "ptr_null expects 1 type argument, found {}",
                            type_args.len()
                        ),
                    );
                    return Ty::Error;
                }
                let inner = self.resolve_type(&type_args[0]);
                self.check_pointer_target(&inner, type_args[0].span());
                Ty::Ptr(Box::new(inner))
            }
            _ => unreachable!("checked by the caller"),
        }
    }
    /// Check `zeroed<T>()`. The intrinsic takes exactly one type argument and
    /// no values; its result is the zero value of that type. The supported set
    /// matches the backend's uninitialized-binding value, so `zeroed` never
    /// invents a representation one backend cannot emit.
    pub(crate) fn check_zeroed_call(
        &mut self,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        if !args.is_empty() {
            self.error(
                span,
                format!("zeroed expects no arguments, found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        if type_args.len() != 1 {
            self.error(
                span,
                format!("zeroed expects 1 type argument, found {}", type_args.len()),
            );
            return Ty::Error;
        }
        let ty = self.resolve_type(&type_args[0]);
        if !self.is_zeroable(&ty) {
            self.error(
                type_args[0].span(),
                format!("zeroed does not support type {ty}"),
            );
            return Ty::Error;
        }
        // A zeroed raw pointer is a null pointer, so it needs the same
        // authorization as `ptr_null` even though no memory is touched. A
        // composite with a raw-pointer field also zero-initializes that field.
        if self.type_contains_pointer(&ty) {
            if self.pure_function {
                self.error(span, "pure flow cannot use raw pointers ('zeroed')");
            }
            if self.unsafe_depth == 0 {
                self.error(
                    span,
                    "zeroed of a pointer requires an 'unsafe' or 'protect' block",
                );
            }
        }
        ty
    }

    pub(crate) fn type_contains_pointer(&self, ty: &Ty) -> bool {
        self.type_contains_pointer_inner(ty, &mut HashSet::new())
    }

    pub(crate) fn type_contains_pointer_inner(
        &self,
        ty: &Ty,
        visited: &mut HashSet<String>,
    ) -> bool {
        match ty {
            Ty::Ptr(_) => true,
            Ty::Array(element, _) => self.type_contains_pointer_inner(element, visited),
            Ty::Named(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                match self.interfaces.get(name) {
                    Some(info) => info
                        .fields
                        .iter()
                        .any(|field| self.type_contains_pointer_inner(&field.ty, visited)),
                    None => false,
                }
            }
            Ty::Choice(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                match self.choices.get(name) {
                    Some(info) => info
                        .variants
                        .values()
                        .any(|variant| self.type_contains_pointer_inner(&variant.ty, visited)),
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// Types whose zero value both backends can represent. Arrays, `Code`,
    /// `void` and `!` are deliberately excluded.
    pub(crate) fn is_zeroable(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(name) => self.interfaces.contains_key(name),
            Ty::Bool
            | Ty::CStr
            | Ty::Opaque(_)
            | Ty::Ptr(_)
            | Ty::Slice(_)
            | Ty::Callback(_)
            | Ty::Mark(_)
            | Ty::Choice(_) => true,
            _ => ty.is_integer() || ty.is_float(),
        }
    }

    /// Check `callback(flow)`. The value is a C function pointer whose signature
    /// comes from the target flow. Only non-`extern` Loi flows with all `<-`
    /// parameters can be used; the flow symbol itself is passed to C, so no
    /// thunk is generated.
    pub(crate) fn check_callback_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        if args.len() != 1 {
            self.error(
                span,
                format!("callback expects 1 argument, found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        let arg = &args[0];
        if arg.direction != Direction::In {
            self.error(arg.value.span, "callback expects a '<-' argument");
        }
        let ExprKind::Ident(flow) = &arg.value.kind else {
            self.error(arg.value.span, "callback expects a flow name");
            return Ty::Error;
        };
        let Some(signature) = self.functions.get(flow).cloned() else {
            self.error(
                arg.value.span,
                format!("unknown flow '{flow}' for callback"),
            );
            return Ty::Error;
        };
        if signature.params.iter().any(|param| param.variadic) {
            self.error(
                arg.value.span,
                format!("variadic flow '{flow}' cannot be used as a callback"),
            );
            return Ty::Error;
        }
        let callback_sig = CallbackSig {
            params: signature
                .params
                .iter()
                .map(|param| param.ty.clone())
                .collect(),
            result: Box::new(signature.return_type.clone()),
        };
        let fixed_shape = signature.params.len() == 2
            && signature.params.iter().all(|param| param.ty == Ty::I32)
            && signature.return_type == Ty::I32;
        if signature.external {
            let message = if fixed_shape {
                format!(
                    "extern flow '{flow}' cannot be used as a callback; declare a Loi flow with signature flow {flow}(<- a: i32, <- b: i32) => i32"
                )
            } else {
                format!(
                    "extern flow '{flow}' cannot be used as a callback; declare a Loi flow with signature {}",
                    callback_sig.display()
                )
            };
            self.error(arg.value.span, message);
            return Ty::Error;
        }
        let all_input = signature
            .params
            .iter()
            .all(|param| param.direction == Direction::In);
        if !all_input {
            let message = if fixed_shape {
                format!(
                    "callback flow '{flow}' must have signature flow {flow}(<- a: i32, <- b: i32) => i32"
                )
            } else {
                format!(
                    "callback flow '{flow}' must have signature {}",
                    callback_sig.display()
                )
            };
            self.error(arg.value.span, message);
            return Ty::Error;
        }
        Ty::Callback(callback_sig)
    }

    /// Check `Name.Variant(value)`, the constructor of a `choice`. Exactly one
    /// `<-` argument is required and its type must match the variant payload.
    pub(crate) fn check_choice_constructor(
        &mut self,
        choice_name: &str,
        variant_name: &str,
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        let Some(info) = self.choices.get(choice_name).cloned() else {
            return Ty::Error;
        };
        let Some(variant) = info.variants.get(variant_name) else {
            self.error(
                span,
                format!("choice '{choice_name}' has no variant '{variant_name}'"),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        };

        if args.len() != 1 {
            self.error(
                span,
                format!(
                    "choice variant '{choice_name}.{variant_name}' expects 1 argument, found {}",
                    args.len()
                ),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Choice(choice_name.to_string());
        }

        let arg = &args[0];
        if arg.direction != Direction::In {
            self.error(
                arg.value.span,
                format!("choice variant '{choice_name}.{variant_name}' expects a '<-' argument"),
            );
        }
        let actual = self.check_expr(&arg.value);
        if !self.assignable_expr(&variant.ty, &actual, &arg.value) {
            self.error(
                arg.value.span,
                format!(
                    "argument of '{choice_name}.{variant_name}' has type {actual}, expected {}",
                    variant.ty
                ),
            );
        }
        self.check_literal_range(&arg.value, &variant.ty);
        Ty::Choice(choice_name.to_string())
    }

    /// Check a variadic `printf(...)` call.
    ///
    /// The format must be a string literal so the conversions are known while
    /// checking. Each conversion consumes exactly one following value; the
    /// kind of that value is validated against the conversion. Callers never
    /// need casts because the C backend casts each vararg to what the
    /// conversion reads.
    pub(crate) fn check_printf_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        let Some(fmt) = args.first() else {
            self.error(span, "printf expects a format string argument");
            return Ty::Void;
        };
        if fmt.direction != Direction::In {
            self.error(fmt.value.span, "printf expects a '<-' format string");
        }

        let ExprKind::String(text) = &fmt.value.kind else {
            self.error(fmt.value.span, "printf format must be a string literal");
            self.check_expr(&fmt.value);
            for arg in &args[1..] {
                self.check_unmatched_arg(arg);
            }
            return Ty::Void;
        };

        let pieces = match crate::format::parse_format(text) {
            Ok(pieces) => pieces,
            Err(message) => {
                self.error(fmt.value.span, format!("invalid format string: {message}"));
                for arg in &args[1..] {
                    self.check_unmatched_arg(arg);
                }
                return Ty::Void;
            }
        };
        let specs = pieces
            .iter()
            .filter_map(|piece| match piece {
                crate::format::FormatPiece::Spec(spec) => Some(spec),
                crate::format::FormatPiece::Text(_) => None,
            })
            .collect::<Vec<_>>();

        if specs.len() != args.len() - 1 {
            self.error(
                span,
                format!(
                    "printf format expects {} argument(s), found {}",
                    specs.len(),
                    args.len() - 1
                ),
            );
        }

        for (index, arg) in args[1..].iter().enumerate() {
            let Some(spec) = specs.get(index) else {
                self.check_unmatched_arg(arg);
                continue;
            };
            if arg.direction != Direction::In {
                self.error(
                    arg.value.span,
                    format!("printf expects a '<-' argument for '{}'", spec.raw),
                );
            }
            let ty = self.check_expr(&arg.value);
            let Some(kind) = spec.kind() else {
                continue;
            };
            let is_string = matches!(kind, crate::format::FormatKind::Str)
                && matches!(arg.value.kind, ExprKind::String(_));
            if !is_string && !ty.is_error() && !crate::format::type_matches(kind, &ty) {
                let expected = match kind {
                    crate::format::FormatKind::SignedInt => "an integer",
                    crate::format::FormatKind::UnsignedInt => "an integer",
                    crate::format::FormatKind::Float => "a float",
                    crate::format::FormatKind::Str => "a string literal or cstr",
                    crate::format::FormatKind::Char => "an integer",
                };
                self.error(
                    arg.value.span,
                    format!("format '{}' expects {expected}, found {ty}", spec.raw),
                );
            }
        }

        Ty::Void
    }

    /// Check the `format` intrinsic: `format("...{}...", args...)` returns a
    /// `[]u8` allocated in the caller's `protect` region.
    pub(crate) fn check_format_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        let Some(fmt) = args.first() else {
            self.error(span, "format expects a template string argument");
            return Ty::Slice(Box::new(Ty::U8));
        };
        if fmt.direction != Direction::In {
            self.error(fmt.value.span, "format expects a '<-' template string");
        }

        let ExprKind::String(text) = &fmt.value.kind else {
            self.error(fmt.value.span, "format template must be a string literal");
            self.check_expr(&fmt.value);
            for arg in &args[1..] {
                self.check_unmatched_arg(arg);
            }
            return Ty::Slice(Box::new(Ty::U8));
        };

        let pieces = match crate::format::parse_braced_format(text) {
            Ok(pieces) => pieces,
            Err(message) => {
                self.error(fmt.value.span, format!("invalid format string: {message}"));
                for arg in &args[1..] {
                    self.check_unmatched_arg(arg);
                }
                return Ty::Slice(Box::new(Ty::U8));
            }
        };
        let placeholders = pieces
            .iter()
            .filter(|piece| matches!(piece, crate::format::BracedPiece::Placeholder))
            .count();

        if placeholders != args.len() - 1 {
            self.error(
                span,
                format!(
                    "format template expects {} argument(s), found {}",
                    placeholders,
                    args.len() - 1
                ),
            );
        }

        for arg in &args[1..] {
            if arg.direction != Direction::In {
                self.error(arg.value.span, "format expects '<-' arguments");
            }
            let ty = self.check_expr(&arg.value);
            let is_string_lit = matches!(arg.value.kind, ExprKind::String(_));
            if !ty.is_error() && !crate::format::is_braced_printable(&ty, is_string_lit) {
                self.error(
                    arg.value.span,
                    format!("format placeholder expects an integer, float, bool, string or cstr, found {ty}"),
                );
            }
        }

        Ty::Slice(Box::new(Ty::U8))
    }

    /// Whether an allocating callee may store that allocation into `index`.
    ///
    /// The flow summary records the paths written by the callee. Only writes
    /// whose type can carry a slice are considered, so a helper that allocates
    /// into one output while touching a scalar field of another `<->` argument
    /// does not taint the unrelated argument. Unknown summaries stay
    /// conservative for every slice-containing parameter.
    pub(crate) fn callee_writes_allocation_to(&self, name: &str, index: usize) -> bool {
        let Some(summary) = self.summary(name) else {
            return false;
        };
        if summary.unknown_effects {
            return true;
        }
        if !summary.unguarded_allocations {
            return false;
        }
        let Some(param) = summary.params.get(index) else {
            return false;
        };
        let param_ty = self
            .functions
            .get(name)
            .and_then(|signature| signature.params.get(index))
            .map(|param| &param.ty);
        param
            .writes
            .iter()
            .chain(param.inits.iter())
            .chain(param.moves.iter())
            .any(
                |path| match param_ty.and_then(|ty| self.type_at_path(ty, path)) {
                    Some(ty) => self.type_contains_slice(&ty),
                    None => true,
                },
            )
    }

    /// Carry protect-region taints from consumed `inout` arguments to `out`
    /// arguments of the same call.
    ///
    /// A callee that moves data out of an `inout` parameter may store it into
    /// an `out` parameter. Without knowing which output receives it, all
    /// slice-containing `out` targets are conservatively tainted. Escape is
    /// checked against each target's home region.
    pub(crate) fn propagate_call_regions(
        &mut self,
        name: &str,
        args: &[CallArg],
        signature: &FunctionSig,
        out_targets: &[(usize, LvalueInfo)],
    ) {
        if out_targets.is_empty() {
            return;
        }
        let Some(summary) = self.summary(name) else {
            return;
        };
        let consumed: Vec<crate::flow::DataPathSet> = (0..signature.params.len())
            .map(|index| summary.move_paths(index).clone())
            .collect();

        let mut transfer = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            if consumed.get(index).is_none_or(|paths| paths.is_empty()) {
                continue;
            }
            let direction = signature
                .params
                .get(index)
                .map(|param| param.direction)
                .unwrap_or(arg.direction);
            if direction == Direction::Inout {
                transfer.extend(self.value_regions(&arg.value));
            }
        }
        transfer.sort_unstable();
        transfer.dedup();
        if transfer.is_empty() {
            return;
        }

        for (index, info) in out_targets {
            if !self.type_contains_slice(&info.ty) {
                continue;
            }
            let Some(arg) = args.get(*index) else {
                continue;
            };
            let destination = self.home_region_of(info);
            self.check_region_escape(destination, &transfer, arg.value.span);
            self.add_place_regions(info, &transfer);
        }
    }

    /// Carry loaned views written to `->` parameters back to the caller's
    /// destination places, using the callee's precomputed view summary.
    pub(crate) fn propagate_call_views(
        &mut self,
        name: &str,
        args: &[CallArg],
        out_targets: &[(usize, LvalueInfo)],
    ) {
        let Some(out_effects) = self.summary(name).map(FlowSummary::view_out_data_paths) else {
            return;
        };
        for (index, info) in out_targets {
            let Some(sources) = out_effects.get(index) else {
                continue;
            };
            let mut loans = Vec::new();
            for (source, _) in sources {
                if let Some(arg) = args.get(*source) {
                    self.collect_view_source(&arg.value, &mut loans);
                }
            }
            if loans.is_empty() {
                continue;
            }
            let loans = Self::normalize_views(loans);
            self.set_place_views(info, &loans);
        }
    }

    /// Move `out`/`inout` arguments that the callee consumes.
    ///
    /// Consumption was summarized before body checking. Marking the caller's
    /// place moved keeps ownership tracked across the call, so a value moved
    /// out by the callee cannot be reused by the caller.
    pub(crate) fn apply_parameter_consumption(
        &mut self,
        name: &str,
        args: &[CallArg],
        signature: &FunctionSig,
    ) {
        let Some(summary) = self.summary(name) else {
            return;
        };
        let consumed: Vec<crate::flow::DataPathSet> = (0..signature.params.len())
            .map(|index| summary.move_paths(index).clone())
            .collect();
        for (index, arg) in args.iter().enumerate() {
            let Some(relative_paths) = consumed.get(index) else {
                continue;
            };
            if relative_paths.is_empty() {
                continue;
            }
            let direction = signature
                .params
                .get(index)
                .map(|param| param.direction)
                .unwrap_or(arg.direction);
            if !matches!(direction, Direction::Out | Direction::Inout) {
                continue;
            }
            let (Some(root), Some(path)) = (place_root(&arg.value), place_path(&arg.value)) else {
                continue;
            };
            if self.lookup(&root).is_some_and(|var| var.is_global) {
                self.error(
                    arg.value.span,
                    format!("cannot give from global '{root}'; use clone(...)"),
                );
                continue;
            }
            let base = DataPath::from_relative(&root, &path);
            for relative in relative_paths.iter() {
                let moved = base.append_relative(relative);
                self.record_move(&root, &moved.relative_string(), arg.value.span);
            }
        }
    }

    /// Enforce exclusive `out`/`inout` arguments.
    ///
    /// Passing the same variable twice as `in` is fine because both are reads.
    /// An `out` or `inout` argument must not share its root variable with any
    /// other argument in the same call.
    pub(crate) fn check_call_aliasing(
        &mut self,
        name: &str,
        args: &[CallArg],
        signature: &FunctionSig,
    ) {
        let all_accesses: Vec<Vec<(String, String)>> = args
            .iter()
            .map(|arg| {
                let mut accesses = Vec::new();
                collect_accesses(&arg.value, &mut accesses);
                accesses
            })
            .collect();

        for (index, arg) in args.iter().enumerate() {
            let direction = signature
                .params
                .get(index)
                .map(|param| param.direction)
                .unwrap_or(arg.direction);
            if !matches!(direction, Direction::Out | Direction::Inout) {
                continue;
            }
            let Some(root) = place_root(&arg.value) else {
                continue;
            };
            let Some(path) = place_path(&arg.value) else {
                continue;
            };
            let conflict = all_accesses
                .iter()
                .enumerate()
                .any(|(other_index, accesses)| {
                    other_index != index
                        && accesses.iter().any(|(other_root, other_path)| {
                            *other_root == root && paths_overlap(other_path, &path)
                        })
                });
            if conflict {
                self.error(
                    arg.value.span,
                    format!(
                        "cannot pass '{root}' as '{}' in the call to '{name}' because it is also used by another argument",
                        direction_name(direction)
                    ),
                );
            }
        }
    }

    pub(crate) fn check_unmatched_arg(&mut self, arg: &CallArg) {
        if arg.direction == Direction::In {
            self.check_expr(&arg.value);
        } else {
            let _ = self.lvalue_info(&arg.value);
        }
    }

    /// Type-check a `<-` argument. A partially consumed composite may still be
    /// passed by read-only view when the callee's read summary avoids every
    /// consumed path; the normal whole-place rule is kept otherwise.
    pub(crate) fn check_read_argument(
        &mut self,
        value: &Expr,
        callee: &str,
        param_index: usize,
    ) -> Ty {
        // `Name.Variant` is a value (a mark variant or a choice constructor
        // name), not an lvalue rooted at the type name. The checker's free
        // `is_place` cannot see the mark table, so filter it here instead of
        // misreporting "unknown variable 'Name'". The C11 backend applies the
        // equivalent guard in `codegen.rs::is_place`.
        if let ExprKind::Member { base, .. } = &value.kind
            && let ExprKind::Ident(name) = &base.kind
            && (self.marks.contains_key(name) || self.choices.contains_key(name))
        {
            return self.check_expr(value);
        }
        let info = if is_place(value) {
            Some(self.lvalue_info(value))
        } else {
            None
        };
        let Some(info) = info else {
            return self.check_expr(value);
        };
        let (Some(root), Some(path)) = (info.root.clone(), info.path.clone()) else {
            return self.check_expr(value);
        };
        let Some(var) = self.lookup(&root) else {
            return self.check_expr(value);
        };
        let Some(reads) = self
            .summary(callee)
            .map(|summary| summary.read_paths_typed(param_index).clone())
        else {
            return self.check_expr(value);
        };
        if var.moved.is_empty() || var.is_global {
            return self.check_expr(value);
        }
        if !var.initialized {
            self.error(
                value.span,
                format!("use of uninitialized variable '{root}'"),
            );
            return info.ty;
        }
        let base = DataPath::from_relative(&root, &path);
        for read in reads.iter() {
            let effective = base.append_relative(read).relative_string();
            if path_is_moved(&var.moved, &effective) {
                self.error_moved(
                    value.span,
                    format!("use of moved value '{root}'"),
                    &root,
                    &effective,
                );
                return info.ty;
            }
        }
        info.ty
    }

    pub(crate) fn check_call_arg(
        &mut self,
        arg: &CallArg,
        param: &ParamSig,
        may_allocate: bool,
        callee: &str,
        param_index: usize,
    ) -> Option<LvalueInfo> {
        if arg.direction != param.direction {
            self.error(
                arg.value.span,
                format!(
                    "argument '{}' expects direction '{}', found '{}'",
                    param.name,
                    direction_name(param.direction),
                    direction_name(arg.direction)
                ),
            );
        }

        match param.direction {
            Direction::In => {
                let actual = self.check_read_argument(&arg.value, callee, param_index);
                if !self.assignable_expr(&param.ty, &actual, &arg.value) {
                    self.error(
                        arg.value.span,
                        format!(
                            "argument '{}' has type {}, expected {}",
                            param.name, actual, param.ty
                        ),
                    );
                }
                self.check_literal_range(&arg.value, &param.ty);
                None
            }
            Direction::Out => {
                let info = self.lvalue_info(&arg.value);
                self.check_write(&info, true, arg.value.span);
                if !info.ty.is_error() && !param.ty.is_error() && info.ty != param.ty {
                    self.error(
                        arg.value.span,
                        format!(
                            "argument '{}' has type {}, expected {}",
                            param.name, info.ty, param.ty
                        ),
                    );
                }
                if may_allocate
                    && self.type_contains_slice(&info.ty)
                    && let Some(region) = self.current_protect_region()
                {
                    let destination = self.home_region_of(&info);
                    self.check_region_escape(destination, &[region], arg.value.span);
                    self.set_place_regions(&info, &[region]);
                }
                Some(info)
            }
            Direction::Inout => {
                let info = self.lvalue_info(&arg.value);
                self.check_mutable_access(&info, arg.value.span);
                if !info.ty.is_error() && !param.ty.is_error() && info.ty != param.ty {
                    self.error(
                        arg.value.span,
                        format!(
                            "argument '{}' has type {}, expected {}",
                            param.name, info.ty, param.ty
                        ),
                    );
                }
                // A callee that allocates without its own `protect` uses the
                // caller's region. When it writes that allocation into a
                // `<->` parameter, the caller's storage now points into the
                // active region; check it exactly like an `->` argument.
                if may_allocate
                    && self.type_contains_slice(&info.ty)
                    && self.callee_writes_allocation_to(callee, param_index)
                    && let Some(region) = self.current_protect_region()
                {
                    let destination = self.home_region_of(&info);
                    self.check_region_escape(destination, &[region], arg.value.span);
                    self.set_place_regions(&info, &[region]);
                }
                None
            }
        }
    }

    pub(crate) fn check_alloc(
        &mut self,
        target: &Expr,
        element_type: &Type,
        count: &Expr,
        span: Span,
    ) -> Ty {
        if self.pure_function {
            self.error(span, "pure flow cannot allocate");
        }
        if self.unsafe_depth == 0 {
            self.error(span, "alloc requires an 'unsafe' or 'protect' block");
        }
        if self.current_protect_region().is_none() && self.unsafe_without_protect > 0 {
            self.error(
                span,
                "memory operation in 'unsafe' requires an enclosing 'protect' block",
            );
        }
        let info = self.lvalue_info(target);
        self.check_write(&info, true, target.span);
        let element = self.resolve_type(element_type);

        match &info.ty {
            Ty::Slice(actual) => {
                if !actual.is_error() && !element.is_error() && **actual != element {
                    self.error(
                        span,
                        format!(
                            "alloc element type {} does not match slice element type {}",
                            element, actual
                        ),
                    );
                }
            }
            Ty::Error => {}
            other => self.error(
                target.span,
                format!("alloc target must be a slice, found {other}"),
            ),
        }

        let count_ty = self.check_expr(count);
        if !count_ty.is_integer() && !count_ty.is_error() {
            self.error(
                count.span,
                format!("alloc count must be an integer, found {count_ty}"),
            );
        }

        if self.type_contains_slice(&info.ty)
            && let Some(region) = self.current_protect_region()
        {
            let destination = self.home_region_of(&info);
            self.check_region_escape(destination, &[region], target.span);
            self.set_place_regions(&info, &[region]);
        }

        Ty::Void
    }

    pub(crate) fn check_move(&mut self, value: &Expr) -> Ty {
        if !is_place(value) {
            self.error(value.span, "move requires a variable, field or element");
            return Ty::Error;
        }

        let info = self.lvalue_info(value);
        let Some(root) = info.root.clone() else {
            return info.ty;
        };
        let Some(path) = info.path.clone() else {
            return info.ty;
        };
        let Some(var) = self.lookup(&root) else {
            return info.ty;
        };

        let direction = var.direction;
        let initialized = var.initialized;
        let moved = path_is_moved(&var.moved, &path);
        let is_global = var.is_global;

        if is_global {
            self.error(
                value.span,
                format!("cannot give from global '{root}'; use clone(...)"),
            );
        } else if direction == Some(Direction::In) {
            self.error_readonly(
                value.span,
                format!("cannot give from '<-' parameter '{root}'"),
                &root,
                "declared as a '<-' parameter here",
            );
        } else if !initialized {
            self.error(
                value.span,
                format!("cannot give from uninitialized variable '{root}'"),
            );
        } else if moved {
            self.error_moved(
                value.span,
                format!("use of moved value '{root}'"),
                &root,
                &path,
            );
        } else if path.is_empty() || is_composite(&info.ty) {
            self.record_move(&root, &path, value.span);
        }
        info.ty
    }

    /// `clone(x)` is a deep copy. The source is read (so moved/uninitialized
    /// places are still rejected by `check_expr`) and stays live. When the type
    /// contains slices, the clone allocates fresh arena storage; region escape
    /// and the unguarded-allocation effect are handled by `collect_value_regions`
    /// and the effect prepass respectively.
    pub(crate) fn check_copy(&mut self, value: &Expr) -> Ty {
        let value_ty = self.check_expr(value);
        // Deep-cloning a value that contains a slice allocates in the current
        // arena, so it requires the same `unsafe`/`protect` context as `alloc`.
        if self.type_contains_slice(&value_ty) && self.unsafe_depth == 0 {
            self.error(
                value.span,
                "clone of a slice-containing value requires an 'unsafe' or 'protect' block",
            );
        }
        value_ty
    }
}
