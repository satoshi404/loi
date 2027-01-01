use super::*;
impl<'a> Emitter<'a> {
    // --------------------------------------------------------------
    // Collection and validation
    // --------------------------------------------------------------
    pub(crate) fn collect_names(&mut self) {
        for item in &self.program.items {
            match item {
                Item::Function(decl) => {
                    self.functions.insert(decl.name.clone(), decl);
                }
                Item::Interface(decl) => {
                    self.shapes.insert(
                        decl.name.clone(),
                        decl.fields
                            .iter()
                            .map(|field| (field.name.clone(), field.ty.clone()))
                            .collect(),
                    );
                    let defaults = decl
                        .fields
                        .iter()
                        .filter_map(|field| {
                            field
                                .default
                                .clone()
                                .map(|default| (field.name.clone(), default))
                        })
                        .collect();
                    self.shape_defaults.insert(decl.name.clone(), defaults);
                }
                Item::Global(decl) => {
                    self.globals.insert(decl.name.clone(), decl);
                    self.global_order.push(decl.name.clone());
                }
                Item::Mark(decl) => {
                    self.marks.insert(
                        decl.name.clone(),
                        decl.variants
                            .iter()
                            .enumerate()
                            .map(|(index, variant)| (variant.name.clone(), index))
                            .collect(),
                    );
                }
                Item::Choice(decl) => {
                    let variants = decl
                        .variants
                        .iter()
                        .enumerate()
                        .map(|(index, variant)| ChoiceVariantInfo {
                            name: variant.name.clone(),
                            ty: variant.ty.clone(),
                            index,
                        })
                        .collect();
                    self.choice_order.push(decl.name.clone());
                    self.choices
                        .insert(decl.name.clone(), ChoiceInfo { variants });
                }
                Item::Opaque(decl) => {
                    self.opaques.insert(decl.name.clone());
                }
                _ => {}
            }
        }
    }
    pub(crate) fn validate(&self) -> Result<(), String> {
        if self.uses_async() && (self.target.is_windows() || self.target.is_wasm32()) {
            return Err(
                "LLVM backend: async/await requires pthread and is not supported on this target yet"
                    .to_string(),
            );
        }
        for item in &self.program.items {
            match item {
                Item::Import(_) => {}
                Item::Interface(decl) => {
                    for field in &decl.fields {
                        self.validate_type(&field.ty)?;
                    }
                }
                Item::Mark(_) => {}
                Item::Choice(decl) => {
                    self.validate_choice(&decl.name)?;
                }
                Item::Opaque(_) => {}
                Item::Global(decl) => {
                    if let Some(ty) = &decl.ty {
                        self.validate_type(ty)?;
                    }
                }
                Item::Function(decl) => {
                    for param in &decl.params {
                        self.validate_type(&param.ty)?;
                    }
                    if let Some(ty) = &decl.return_type {
                        self.validate_type(ty)?;
                    }
                    if !decl.external {
                        self.validate_block(&decl.body)?;
                    }
                }
            }
        }
        Ok(())
    }
    pub(crate) fn validate_type(&self, ty: &Type) -> Result<(), String> {
        match ty {
            Type::Never(_) => Ok(()),
            Type::Array(array) => {
                self.validate_type(&array.element)?;
                Ok(())
            }
            Type::Named(name, _) => {
                if name == "void" || name == "cstr" || Ty::from_name(name).is_some() {
                    Ok(())
                } else if name == "callback" {
                    self.validate_callback_signature(&CallbackSig::fixed())
                } else if self.shapes.contains_key(name)
                    || self.marks.contains_key(name)
                    || self.choices.contains_key(name)
                    || self.opaques.contains(name)
                {
                    Ok(())
                } else {
                    Err("LLVM backend does not support shape types".to_string())
                }
            }
            Type::Slice(element, _) => {
                self.validate_slice_element(element)?;
                Ok(())
            }
            Type::Generic(name, args, _) if name == "ptr" => {
                if args.len() != 1 {
                    return Err(
                        "LLVM backend: 'ptr' requires exactly one type argument".to_string()
                    );
                }
                self.validate_type(&args[0])
            }
            Type::Generic(_, _, _) => {
                Err("LLVM backend does not support unresolved generic declarations".to_string())
            }
            Type::Callback { params, result, .. } => {
                let sig = self.callback_sig(params, result.as_deref())?;
                self.validate_callback_signature(&sig)
            }
        }
    }
    /// A choice payload must have a fixed byte layout, matching the checker's
    /// restriction to scalars, marks and slice-free shapes. The value is stored
    /// in an integer backing array, so every payload also needs an LLVM type.
    pub(crate) fn validate_choice(&self, name: &str) -> Result<(), String> {
        let info = self
            .choices
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{name}'"))?;
        for variant in &info.variants {
            let Some(payload) = &variant.ty else {
                continue;
            };
            let ty = self.ast_type(payload)?;
            self.llvm_type(&ty)?;
            self.value_layout(&ty, &mut Vec::new())?;
        }
        Ok(())
    }
    /// Callback values use the opaque-pointer ABI, and their signature must be
    /// expressible with an LLVM type. Slices use the C `LoiSlice` layout;
    /// composite and nested callback values follow the same ABI as their flows.
    pub(crate) fn validate_callback_signature(&self, sig: &CallbackSig) -> Result<(), String> {
        for ty in &sig.params {
            if ty == &Ty::Void || !self.is_llvm_callback_type(ty) {
                return Err(format!(
                    "LLVM backend does not support callback signature '{}': parameter type '{}'",
                    sig.display(),
                    ty
                ));
            }
        }
        if *sig.result != Ty::Void && !self.is_llvm_callback_type(&sig.result) {
            return Err(format!(
                "LLVM backend does not support callback signature '{}': result type '{}'",
                sig.display(),
                sig.result
            ));
        }
        Ok(())
    }
    /// Whether a type can be carried in a callback signature. This is broader
    /// than the scalar subset: slices, `cstr`, opaque handles, marks, choices,
    /// shapes and nested callbacks all have an LLVM representation and follow
    /// the same C ABI as the corresponding Loi flow.
    pub(crate) fn is_llvm_callback_type(&self, ty: &Ty) -> bool {
        !matches!(ty, Ty::Void | Ty::Never | Ty::Error) && self.llvm_type(ty).is_ok()
    }
    pub(crate) fn is_scalar_llvm_type(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::I8
                | Ty::U8
                | Ty::I16
                | Ty::U16
                | Ty::I32
                | Ty::U32
                | Ty::I64
                | Ty::U64
                | Ty::Bool
                | Ty::F32
                | Ty::F64
                | Ty::IntLiteral
                | Ty::FloatLiteral
                | Ty::Mark(_)
                | Ty::Opaque(_)
                | Ty::Ptr(_)
        )
    }
    /// Convert a syntactic callback signature into its semantic type.
    pub(crate) fn callback_sig(&self, params: &[Type], result: Option<&Type>) -> Result<CallbackSig, String> {
        let params = params
            .iter()
            .map(|param| self.ast_type(param))
            .collect::<Result<Vec<_>, _>>()?;
        let result = match result {
            Some(ty) => self.ast_type(ty)?,
            None => Ty::Void,
        };
        Ok(CallbackSig {
            params,
            result: Box::new(result),
        })
    }
    /// Resolve `callback(flow)` to the flow's C-compatible signature. The flow
    /// itself must be a local flow with input-only parameters; the C11 backend
    /// passes its symbol directly, and the LLVM backend does the same.
    pub(crate) fn callback_target(&self, args: &[CallArg]) -> Result<(&'a FunctionDecl, CallbackSig), String> {
        let [arg] = args else {
            return Err("LLVM backend: 'callback' requires exactly one flow argument".to_string());
        };
        let ExprKind::Ident(flow) = &arg.value.kind else {
            return Err("LLVM backend: 'callback' requires a named flow".to_string());
        };
        let decl = *self
            .functions
            .get(flow)
            .ok_or_else(|| format!("LLVM backend could not resolve flow '{flow}'"))?;
        if decl.external {
            return Err("LLVM backend: 'callback' requires a non-extern flow".to_string());
        }
        if decl
            .params
            .iter()
            .any(|param| param.direction != Direction::In)
        {
            return Err(
                "LLVM backend: 'callback' requires a flow with input parameters only".to_string(),
            );
        }
        let param_types = decl
            .params
            .iter()
            .map(|param| param.ty.clone())
            .collect::<Vec<_>>();
        let sig = self.callback_sig(&param_types, decl.return_type.as_ref())?;
        self.validate_callback_signature(&sig)?;
        Ok((decl, sig))
    }
    /// Slice elements need a fixed byte size and a value-copy or clone helper.
    /// Scalars, callbacks, slices, arrays, choices and shapes with clone
    /// support satisfy both; layouts mirror C11.
    pub(crate) fn validate_slice_element(&self, element: &Type) -> Result<(), String> {
        match element {
            Type::Never(_) => Err("LLVM backend does not support never slice elements".to_string()),
            Type::Named(name, _) if name == "void" => {
                Err("LLVM backend does not support void slice elements".to_string())
            }
            Type::Named(name, _) if name == "callback" => {
                self.validate_callback_signature(&CallbackSig::fixed())
            }
            Type::Named(name, _) if Ty::from_name(name).is_some() => Ok(()),
            Type::Named(name, _) if self.shapes.contains_key(name) => {
                self.validate_copy_shape(name, &mut Vec::new())
            }
            Type::Named(name, _) if self.choices.contains_key(name) => self.validate_choice(name),
            Type::Named(_, _) => self.validate_type(element),
            Type::Slice(_, _) => self.validate_type(element),
            Type::Array(array) => self.validate_type(&array.element),
            Type::Generic(name, _, _) if name == "ptr" => self.validate_type(element),
            Type::Generic(_, _, _) => {
                Err("LLVM backend does not support unresolved generic declarations".to_string())
            }
            Type::Callback { params, result, .. } => {
                let sig = self.callback_sig(params, result.as_deref())?;
                self.validate_callback_signature(&sig)
            }
        }
    }
    /// Shapes with fixed-layout scalar, slice, array, callback, cstr, choice or
    /// nested-shape fields can be stored in an LLVM slice. Slices are deep-copied
    /// by the generated clone helper; arrays and pointers are copied by value
    /// with the same layout as C11. Recursive shapes stay on the C11 path.
    pub(crate) fn validate_copy_shape(&self, name: &str, seen: &mut Vec<String>) -> Result<(), String> {
        if seen.iter().any(|entry| entry == name) {
            return Err(format!(
                "LLVM backend cannot size recursive shape '{name}' for a slice"
            ));
        }
        seen.push(name.to_string());
        let fields = self
            .shapes
            .get(name)
            .cloned()
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        for (field, field_type) in fields {
            let ty = self.ast_type(&field_type)?;
            if Self::is_scalar_llvm_type(&ty)
                || matches!(ty, Ty::Slice(_) | Ty::Array(_, _) | Ty::Callback(_) | Ty::CStr)
            {
                continue;
            }
            if let Ty::Named(nested) = &ty
                && self.shapes.contains_key(nested)
            {
                self.validate_copy_shape(nested, seen)?;
                continue;
            }
            if let Ty::Choice(choice) = &ty
                && self.choices.contains_key(choice)
            {
                self.validate_choice(choice)?;
                continue;
            }
            seen.clear();
            return Err(format!(
                "LLVM backend does not support shape slice elements with field '{field}' of type '{ty}'"
            ));
        }
        seen.pop();
        Ok(())
    }
    pub(crate) fn validate_block(&self, block: &ast::Block) -> Result<(), String> {
        for statement in &block.statements {
            self.validate_stmt(statement)?;
        }
        Ok(())
    }
    pub(crate) fn validate_stmt(&self, statement: &Stmt) -> Result<(), String> {
        match &statement.kind {
            StmtKind::Let { ty, value, .. } => {
                if let Some(ty) = ty {
                    self.validate_type(ty)?;
                }
                match value {
                    Some(value) => self.validate_expr(value)?,
                    None => {
                        if ty.is_none() {
                            return Err(
                                "LLVM backend requires a type for every uninitialized binding"
                                    .to_string(),
                            );
                        }
                    }
                }
            }
            StmtKind::Assign { target, value, .. } => {
                self.validate_expr(target)?;
                self.validate_expr(value)?;
                let is_deref = matches!(
                    &target.kind,
                    ExprKind::Call { callee, .. }
                        if matches!(&callee.kind, ExprKind::Ident(name) if name == "deref")
                );
                if !is_deref
                    && !matches!(
                        target.kind,
                        ExprKind::Ident(_) | ExprKind::Index { .. } | ExprKind::Member { .. }
                    )
                {
                    return Err(
                        "LLVM backend only supports assignment to a binding, slice element or shape field"
                            .to_string(),
                    );
                }
            }
            StmtKind::Expr(expr) | StmtKind::Return(Some(expr)) => self.validate_expr(expr)?,
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                self.validate_expr(condition)?;
                self.validate_block(then_block)?;
                match else_branch {
                    Some(ElseBranch::Block(block)) => self.validate_block(block)?,
                    Some(ElseBranch::If(statement)) => self.validate_stmt(statement)?,
                    None => {}
                }
            }
            StmtKind::While { condition, body } => {
                self.validate_expr(condition)?;
                self.validate_block(body)?;
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                self.validate_expr(start)?;
                self.validate_expr(end)?;
                self.validate_block(body)?;
            }
            StmtKind::Protect(block) => self.validate_block(block)?,
            StmtKind::Region(block) => self.validate_block(block)?,
            StmtKind::Unsafe(block) => self.validate_block(block)?,
            StmtKind::Guard {
                ty, value, body, ..
            } => {
                if let Some(ty) = ty {
                    self.validate_type(ty)?;
                }
                self.validate_expr(value)?;
                self.validate_block(body)?;
            }
            StmtKind::ForEach { iterable, body, .. } => {
                self.validate_expr(iterable)?;
                self.validate_block(body)?;
            }
            StmtKind::Return(None) | StmtKind::Continue | StmtKind::Break => {}
            StmtKind::Splice(_) => {
                return Err("splice must be expanded before LLVM validation".to_string());
            }
        }
        Ok(())
    }
    /// Recognize `Choice.Variant(value)` before the ordinary call rules: its
    /// callee is a member expression, not an identifier naming a flow.
    pub(crate) fn choice_constructor<'expr>(
        &self,
        expr: &'expr Expr,
    ) -> Option<(&'expr str, &'expr str, Option<&'expr Expr>)> {
        let ExprKind::Call { callee, args, .. } = &expr.kind else {
            return None;
        };
        if args.len() > 1 {
            return None;
        }
        let ExprKind::Member { base, field } = &callee.kind else {
            return None;
        };
        let ExprKind::Ident(name) = &base.kind else {
            return None;
        };
        let info = self.choices.get(name)?;
        if info.variants.iter().any(|variant| variant.name == *field) {
            Some((name, field, args.first().map(|arg| &arg.value)))
        } else {
            None
        }
    }
    pub(crate) fn choice_variant_reference<'expr>(
        &self,
        expr: &'expr Expr,
    ) -> Option<(&'expr str, &'expr str, usize)> {
        let ExprKind::Member { base, field } = &expr.kind else {
            return None;
        };
        let ExprKind::Ident(name) = &base.kind else {
            return None;
        };
        let info = self.choices.get(name)?;
        info.variants
            .iter()
            .find(|variant| variant.name == *field)
            .map(|variant| (name.as_str(), field.as_str(), variant.index))
    }
    pub(crate) fn validate_expr(&self, expr: &Expr) -> Result<(), String> {
        match &expr.kind {
            ExprKind::GenericType { .. } => {}
            ExprKind::String(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::Ident(_) => {}
            ExprKind::Unary { operand, .. } => self.validate_expr(operand)?,
            ExprKind::Binary { left, right, .. } => {
                self.validate_expr(left)?;
                self.validate_expr(right)?;
            }
            ExprKind::Cast { expr, ty } => {
                self.validate_expr(expr)?;
                self.validate_type(ty)?;
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
                ..
            } => {
                let type_arg_intrinsic = matches!(
                    &callee.kind,
                    ExprKind::Ident(name) if name == "ptr_null" || name == "zeroed"
                );
                if !type_args.is_empty() && !type_arg_intrinsic {
                    return Err(
                        "LLVM backend does not support unresolved generic declarations".to_string(),
                    );
                }
                if type_arg_intrinsic {
                    if type_args.len() != 1 {
                        return Err(
                            "LLVM backend: type-argument intrinsic requires exactly one type argument"
                                .to_string(),
                        );
                    }
                    self.validate_type(&type_args[0])?;
                }
                if let Some((_, _, value)) = self.choice_constructor(expr) {
                    if let Some(value) = value { self.validate_expr(value)?; }
                    return Ok(());
                }
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err(
                        "LLVM backend does not support indirect calls or function values"
                            .to_string(),
                    );
                };
                if name == "callback" {
                    self.callback_target(args)?;
                } else if !SUPPORTED_INTRINSICS.contains(&name.as_str())
                    && !self.functions.contains_key(name)
                {
                    return Err(format!("LLVM backend does not support intrinsic '{name}'"));
                }
                for arg in args {
                    self.validate_expr(&arg.value)?;
                }
            }
            ExprKind::Move(inner) | ExprKind::Copy(inner) | ExprKind::Await(inner) => self.validate_expr(inner)?,
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                if let Some(element_type) = element_type {
                    self.validate_slice_element(element_type)?;
                }
                for element in elements {
                    self.validate_expr(element)?;
                }
            }
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                let shape_fields = self
                    .shapes
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                for init in fields {
                    if !shape_fields.iter().any(|(field, _)| field == &init.name) {
                        return Err(format!(
                            "LLVM backend: shape '{name}' has no field '{}'",
                            init.name
                        ));
                    }
                    self.validate_expr(&init.value)?;
                }
            }
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                if !matches!(target.kind, ExprKind::Ident(_)) {
                    return Err("LLVM backend: 'alloc' requires a binding".to_string());
                }
                self.validate_slice_element(element_type)?;
                self.validate_expr(count)?;
            }
            ExprKind::Member { base, .. } => {
                // `Mark.Variant` and `Choice.Variant` are constants, not field
                // accesses. The latter is only valid as the right side of `is`.
                if let ExprKind::Ident(name) = &base.kind
                    && (self.marks.contains_key(name) || self.choices.contains_key(name))
                {
                    return Ok(());
                }
                // Field existence is checked during emission, where bindings
                // and their resolved shape types are in scope.
                self.validate_expr(base)?;
            }
            ExprKind::Index { base, index } => {
                self.validate_expr(base)?;
                self.validate_expr(index)?;
            }
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => self.validate_expr(value)?,
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.validate_expr(element)?;
                    }
                }
            },
            ExprKind::Comptime(inner) => self.validate_expr(inner)?,
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                return Err("quote/unquote must be expanded before LLVM validation".to_string());
            }
        }
        Ok(())
    }
}
