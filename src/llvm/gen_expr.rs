use super::*;

impl<'a> Emitter<'a> {
    pub(crate) fn gen_expr(&mut self, expr: &Expr, expected: Option<&Ty>) -> Result<String, String> {
        match &expr.kind {
            ExprKind::GenericType { .. } => {
                Err("generic choice variant references are not supported yet".to_string())
            }
            ExprKind::Int(text) => {
                let ty = expected
                    .filter(|ty| ty.is_numeric())
                    .cloned()
                    .unwrap_or(Ty::I32)
                    .concretize();
                if ty.is_float() {
                    Ok(float_literal(text, &ty))
                } else {
                    Ok(int_literal(text, &ty)?)
                }
            }
            ExprKind::Float(text) => {
                let ty = expected
                    .filter(|ty| ty.is_float())
                    .cloned()
                    .unwrap_or(Ty::F64);
                Ok(float_literal(text, &ty))
            }
            ExprKind::Bool(value) => Ok(if *value { "true" } else { "false" }.to_string()),
            ExprKind::Char(value) => {
                let ty = expected
                    .filter(|ty| ty.is_numeric())
                    .cloned()
                    .unwrap_or(Ty::U8)
                    .concretize();
                int_literal(&value.to_string(), &ty)
            }
            ExprKind::String(text) => {
                let name = self.string_constant(text);
                let literal_len = text.len() + 1;
                if expected == Some(&Ty::CStr) {
                    let ptr = self.fresh("%cstr");
                    self.current.line(format!(
                        "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                    ));
                    return Ok(ptr);
                }
                let ptr = self.fresh("%str");
                self.current.line(format!(
                    "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                ));
                let slice = self.fresh("%str.slice");
                self.current.line(format!(
                    "{slice} = insertvalue %LoiSlice undef, ptr {ptr}, 0"
                ));
                let result = self.fresh("%str.slice.len");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{result} = insertvalue %LoiSlice {slice}, {sz} {len}, 1",
                        len = text.len()
                    ));
                }
                Ok(result)
            }
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup(name) {
                    return Ok(self.load_binding(&binding));
                }
                if self.globals.contains_key(name) {
                    let ty = self.global_type(name)?;
                    return Ok(self.load_raw(&format!("@loi_g_{name}"), &ty));
                }
                Err(format!("LLVM backend could not resolve binding '{name}'"))
            }
            ExprKind::Unary { op, operand } => {
                let ty = self.infer(operand, expected)?.concretize();
                // Fold `-<literal>` into a constant of the expected width. The
                // positive magnitude of i64::MIN does not fit in i64, so
                // emitting it raw would wrap instead of producing the minimum.
                if *op == UnaryOp::Neg
                    && is_signed(&ty)
                    && let ExprKind::Int(text) = &operand.kind
                    && let Some(literal) = negative_int_literal(text, &ty)
                {
                    return Ok(literal);
                }
                let value = self.gen_expr(operand, Some(&ty))?;
                let llvm = self.llvm_type(&ty)?;
                if self.checked_arithmetic && *op == UnaryOp::Neg && is_signed(&ty) {
                    let minimum = signed_min(&ty)
                        .ok_or_else(|| format!("LLVM backend cannot check negation of '{ty}'"))?;
                    let is_min = self.fresh("%neg_overflow");
                    self.current
                        .line(format!("{is_min} = icmp eq {llvm} {value}, {minimum}"));
                    self.checked_fail(&is_min, "integer overflow", expr.span);
                }
                let result = self.fresh("%un");
                let code = match op {
                    UnaryOp::Neg if ty.is_float() => format!("{result} = fneg {llvm} {value}"),
                    UnaryOp::Neg => format!("{result} = sub {llvm} 0, {value}"),
                    UnaryOp::Not => format!("{result} = icmp eq {llvm} {value}, false"),
                    UnaryOp::BitNot => format!("{result} = xor {llvm} {value}, -1"),
                };
                self.current.line(code);
                Ok(result)
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Is {
                    return self.gen_is_expr(left, right);
                }
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    return self.gen_logical(*op, left, right);
                }
                // Concatenação de slices: [T] + [T] => [T].
                if *op == BinaryOp::Add {
                    let left_ty = self.infer(left, None)?;
                    let right_ty = self.infer(right, None)?;
                    if let (Ty::Slice(a_elem), Ty::Slice(b_elem)) = (&left_ty, &right_ty)
                        && **a_elem == **b_elem
                    {
                        return self.gen_slice_concat(left, right, *(*a_elem).clone(), expr.span);
                    }
                }
                let left_ty = self.infer_binary_operand(left, expected)?;
                let right_ty = self.infer_binary_operand(right, Some(&left_ty))?;
                // Repetição de slices: [T] * n => [T] e n * [T] => [T].
                if *op == BinaryOp::Mul {
                    if let (Ty::Slice(elem), _) = (&left_ty, &right_ty) {
                        return self.gen_slice_repeat(left, right, (**elem).clone(), expr.span);
                    }
                    if let (_, Ty::Slice(elem)) = (&left_ty, &right_ty) {
                        return self.gen_slice_repeat(right, left, (**elem).clone(), expr.span);
                    }
                }
                let common = types::common_numeric(&left_ty, &right_ty)
                    .unwrap_or_else(|| left_ty.concretize())
                    .concretize();
                let left_literal = Self::is_numeric_literal(left);
                let right_literal = Self::is_numeric_literal(right);
                let left = self.gen_expr(left, Some(&common))?;
                let right = self.gen_expr(right, Some(&common))?;
                // LLVM literals are untyped constants; their text is emitted
                // with `common` as the expected width, so no cast is needed.
                let left = if left_literal {
                    left
                } else {
                    self.coerce(&left, &left_ty, &common)?
                };
                let right = if right_literal {
                    right
                } else {
                    self.coerce(&right, &right_ty, &common)?
                };
                self.binary_code(*op, &left, &right, &common, expr.span)
            }
            ExprKind::Cast { expr, ty } => {
                let target = self.ast_type(ty)?;
                let source = self.infer(expr, None)?;
                let value = self.gen_expr(expr, Some(&source))?;
                self.coerce(&value, &source, &target)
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
                if let Some((choice, variant, value)) = self.choice_constructor(expr) {
                    return self.gen_choice_constructor(choice, variant, value);
                }
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err(
                        "LLVM backend does not support indirect calls or function values"
                            .to_string(),
                    );
                };
                if SUPPORTED_INTRINSICS.contains(&name.as_str()) {
                    self.gen_intrinsic(name, type_args, args, &expr.span)
                } else {
                    let decl = *self.functions.get(name).ok_or_else(|| {
                        format!("LLVM backend could not resolve function '{name}'")
                    })?;
                    if decl.external {
                        return self.gen_extern_call(decl, args);
                    }
                    let mut values = Vec::new();
                    let variadic_index = decl.params.iter().position(|param| param.variadic);
                    let fixed_params = variadic_index.unwrap_or(decl.params.len());
                    for (arg, param) in args.iter().zip(decl.params.iter().take(fixed_params)) {
                        if param.direction == Direction::In {
                            let expected = self.ast_type(&param.ty)?;
                            let inferred = self.infer(&arg.value, Some(&expected))?;
                            let code = self.gen_expr(&arg.value, Some(&expected))?;
                            let code = self.coerce(&code, &inferred, &expected)?;
                            values.push(format!(
                                "{} {code}",
                                self.llvm_type(&expected).unwrap_or_default()
                            ));
                        } else {
                            // Match the C11 ABI: output and inout parameters
                            // receive the address of the caller's place, so
                            // reassignment and field writes stay observable.
                            let (address, _) = self.gen_place(&arg.value)?;
                            values.push(format!("ptr {address}"));
                        }
                    }
                    if let Some(index) = variadic_index {
                        let element = self.ast_type(&decl.params[index].ty)?;
                        let slice =
                            self.gen_variadic_slice(&args[index.min(args.len())..], &element)?;
                        values.push(format!("%LoiSlice {slice}"));
                    }
                    let rendered = values.join(", ");
                    let result = self.fresh("%call");
                    let ret = self.declared_return(decl);
                    if ret == Ty::Void || ret == Ty::Never {
                        self.current.line(format!(
                            "call void @{}({rendered})",
                            self.function_name(decl)
                        ));
                        Ok("void".to_string())
                    } else {
                        self.current.line(format!(
                            "{result} = call {} @{}({rendered})",
                            self.llvm_type(&ret)?,
                            self.function_name(decl)
                        ));
                        Ok(result)
                    }
                }
            }
            ExprKind::Move(inner) => self.gen_expr(inner, expected),
            ExprKind::Copy(inner) => {
                let ty = self.infer(inner, expected)?.concretize();
                if !self.ty_contains_slice(&ty) {
                    return self.gen_expr(inner, expected);
                }
                self.ensure_clone_helper(&ty)?;
                let value = self.gen_expr(inner, Some(&ty))?;
                let helper = self.clone_helper_name(&ty);
                let result = self.fresh("%clone");
                if matches!(ty, Ty::Slice(_)) {
                    {
                        let sz = self.size_llvm();
                        self.current.line(format!(
                            "{result} = call %LoiSlice @{helper}(%LoiSlice {value}, {sz} {}, {sz} {})",
                            expr.span.line, expr.span.column
                        ));
                    }
                } else {
                    let source = self.fresh("%clone.src");
                    let llvm = self.llvm_type(&ty)?;
                    self.current.line(format!("{source} = alloca {llvm}"));
                    self.current
                        .line(format!("store {llvm} {value}, ptr {source}"));
                    {
                        let sz = self.size_llvm();
                        self.current.line(format!(
                            "{result} = call {llvm} @{helper}(ptr {source}, {sz} {}, {sz} {})",
                            expr.span.line, expr.span.column
                        ));
                    }
                }
                Ok(result)
            }
            ExprKind::SliceLiteral { elements, .. } => {
                let ty = self.infer(expr, expected)?;
                let Ty::Slice(element) = ty else {
                    return Err("LLVM backend expected a slice literal type".to_string());
                };
                let llvm_element = self.llvm_type(&element)?;
                let element_size = self.element_size(&element)?;
                let count = elements.len() as i64;
                if count == 0 {
                    return Ok(format!("{{ ptr null, {} 0 }}", self.size_llvm()));
                }
                let slice = self.fresh("%slice.literal");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{slice} = call %LoiSlice @loi_alloc_slice({sz} {count}, {sz} {element_size}, i64 {}, i64 {})",
                        expr.span.line, expr.span.column
                    ));
                }
                let data = self.fresh("%slice.data");
                self.current
                    .line(format!("{data} = extractvalue %LoiSlice {slice}, 0"));
                for (index, value) in elements.iter().enumerate() {
                    let inferred = self.infer(value, Some(&element))?;
                    let code = self.gen_expr(value, Some(&element))?;
                    let code = self.coerce(&code, &inferred, &element)?;
                    let pointer = self.fresh("%slice.elem");
                    self.current.line(format!(
                        "{pointer} = getelementptr {llvm_element}, ptr {data}, i64 {index}"
                    ));
                    self.current
                        .line(format!("store {llvm_element} {code}, ptr {pointer}"));
                }
                Ok(slice)
            }
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                let shape_ty = Ty::Named(name.clone());
                let llvm = self.llvm_type(&shape_ty)?;
                let declared = self
                    .shapes
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                let defaults = self.shape_defaults.get(name).cloned().unwrap_or_default();
                let mut value = "undef".to_string();
                for (index, (field_name, field_type)) in declared.iter().enumerate() {
                    let ty = self.ast_type(field_type)?;
                    let init = fields
                        .iter()
                        .find(|init| &init.name == field_name)
                        .map(|init| init.value.clone())
                        .or_else(|| defaults.get(field_name).cloned());
                    let (inferred, code) = match init {
                        Some(expr) => (
                            self.infer(&expr, Some(&ty))?,
                            self.gen_expr(&expr, Some(&ty))?,
                        ),
                        None => (ty.clone(), self.zero_value(&ty)?),
                    };
                    let code = self.coerce(&code, &inferred, &ty)?;
                    let next = self.fresh("%shape");
                    self.current.line(format!(
                        "{next} = insertvalue {llvm} {value}, {} {code}, {index}",
                        self.llvm_type(&ty)?
                    ));
                    value = next;
                }
                Ok(value)
            }
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                let ExprKind::Ident(name) = &target.kind else {
                    return Err("LLVM backend: 'alloc' requires a binding".to_string());
                };
                let binding = self
                    .lookup(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve binding '{name}'"))?;
                let element = self.ast_type(element_type)?;
                let element_size = self.element_size(&element)?;
                let inferred = self.infer(count, Some(&self.size_ty()))?;
                let count_code = self.gen_expr(count, Some(&self.size_ty()))?;
                let count_code = self.coerce(&count_code, &inferred, &self.size_ty())?;
                let slice = self.fresh("%alloc.slice");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{slice} = call %LoiSlice @loi_alloc_slice({sz} {count_code}, {sz} {element_size}, i64 {}, i64 {})",
                        expr.span.line, expr.span.column
                    ));
                }
                self.current
                    .line(format!("store %LoiSlice {slice}, ptr {}", binding.value));
                Ok("void".to_string())
            }
            ExprKind::Member { base, field } => {
                if let ExprKind::Ident(name) = &base.kind
                    && let Some(variants) = self.marks.get(name)
                    && let Some((_, index)) = variants.iter().find(|(variant, _)| variant == field)
                {
                    return Ok(index.to_string());
                }
                if self.choice_variant_reference(expr).is_some() {
                    return Err(format!(
                        "LLVM backend: choice variant '{field}' is only valid in an 'is' test"
                    ));
                }
                let base_ty = self.infer(base, None)?.concretize();
                if matches!(base_ty, Ty::Choice(_)) {
                    return self.gen_choice_payload(base, field, expr.span);
                }
                if field == "len" && matches!(base_ty, Ty::Slice(_)) {
                    let base_code = self.gen_expr(base, Some(&base_ty))?;
                    let length = self.fresh("%len");
                    self.current
                        .line(format!("{length} = extractvalue %LoiSlice {base_code}, 1"));
                    return Ok(self.widen_size_to_u64(&length));
                }
                if field == "len"
                    && let Ty::Array(_, size) = base_ty
                {
                    return Ok(size.to_string());
                }
                let Ty::Named(name) = &base_ty else {
                    return Err("LLVM backend does not support field access".to_string());
                };
                let (index, _) = self.shape_field(name, field)?;
                let base_code = self.gen_expr(base, Some(&base_ty))?;
                let result = self.fresh("%field");
                self.current.line(format!(
                    "{result} = extractvalue {} {base_code}, {index}",
                    llvm_type_name(name)
                ));
                Ok(result)
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.infer(base, None)?;
                match &base_ty {
                    Ty::Slice(element) => {
                        let base_code = self.gen_expr(base, Some(&base_ty))?;
                        let inferred = self.infer(index, Some(&self.size_ty()))?;
                        let index_code = self.gen_expr(index, Some(&self.size_ty()))?;
                        let index_code = self.coerce(&index_code, &inferred, &self.size_ty())?;
                        let element_size = self.element_size(element)?;
                        let pointer = self.fresh("%index.ptr");
                        {
                            let sz = self.size_llvm();
                            self.current.line(format!(
                                "{pointer} = call ptr @loi_index(%LoiSlice {base_code}, {sz} {index_code}, {sz} {element_size}, i64 {}, i64 {})",
                                expr.span.line, expr.span.column
                            ));
                        }
                        let llvm_element = self.llvm_type(element)?;
                        let result = self.fresh("%index.load");
                        self.current
                            .line(format!("{result} = load {llvm_element}, ptr {pointer}"));
                        Ok(result)
                    }
                    Ty::Array(element, size) => {
                        let base_code = self.gen_expr(base, Some(&base_ty))?;
                        let llvm = self.llvm_type(&base_ty)?;
                        let array_ptr = self.fresh("%array.ptr");
                        self.current.line(format!("{array_ptr} = alloca {llvm}"));
                        self.current
                            .line(format!("store {llvm} {base_code}, ptr {array_ptr}"));
                        let inferred = self.infer(index, Some(&self.size_ty()))?;
                        let index_code = self.gen_expr(index, Some(&self.size_ty()))?;
                        let index_code = self.coerce(&index_code, &inferred, &self.size_ty())?;
                        let sz = self.size_llvm();
                        let out_of_bounds = self.fresh("%array.oob");
                        self.current.line(format!(
                            "{out_of_bounds} = icmp uge {sz} {index_code}, {size}"
                        ));
                        self.checked_fail(&out_of_bounds, "array index out of bounds", expr.span);
                        let pointer = self.fresh("%index.ptr");
                        self.current.line(format!(
                            "{pointer} = getelementptr {llvm}, ptr {array_ptr}, i64 0, {sz} {index_code}"
                        ));
                        let llvm_element = self.llvm_type(element)?;
                        let result = self.fresh("%index.load");
                        self.current
                            .line(format!("{result} = load {llvm_element}, ptr {pointer}"));
                        Ok(result)
                    }
                    other => Err(format!(
                        "LLVM backend: indexing requires a slice or array, found '{other}'"
                    )),
                }
            }
            ExprKind::Comptime(inner) => {
                let value = self.const_expr_value(inner)?;
                self.const_value_code(&value, expr.span)
            }
            ExprKind::ArrayLiteral { kind, .. } => {
                let ty = self.infer(expr, expected)?.concretize();
                let Ty::Array(element, size) = &ty else {
                    return Err(format!(
                        "LLVM backend expected an array literal type, found '{ty}'"
                    ));
                };
                let llvm = self.llvm_type(&ty)?;
                let element_ty = (**element).clone();
                let element_llvm = self.llvm_type(&element_ty)?;
                let mut value = "undef".to_string();
                match kind {
                    ArrayLiteralKind::Repeated(expr_value, _) => {
                        let inferred = self.infer(expr_value, Some(&element_ty))?;
                        let code = self.gen_expr(expr_value, Some(&element_ty))?;
                        let code = self.coerce(&code, &inferred, &element_ty)?;
                        for index in 0..*size {
                            let next = self.fresh("%array");
                            self.current.line(format!(
                                "{next} = insertvalue {llvm} {value}, {element_llvm} {code}, {index}"
                            ));
                            value = next;
                        }
                    }
                    ArrayLiteralKind::Explicit(elements) => {
                        for (index, item) in elements.iter().enumerate() {
                            let inferred = self.infer(item, Some(&element_ty))?;
                            let code = self.gen_expr(item, Some(&element_ty))?;
                            let code = self.coerce(&code, &inferred, &element_ty)?;
                            let next = self.fresh("%array");
                            self.current.line(format!(
                                "{next} = insertvalue {llvm} {value}, {element_llvm} {code}, {index}"
                            ));
                            value = next;
                        }
                    }
                }
                Ok(value)
            }
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                Err("quote/unquote must be expanded before LLVM generation".to_string())
            }
        }
    }

}

