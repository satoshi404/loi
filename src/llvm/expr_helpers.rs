use super::*;
impl<'a> Emitter<'a> {
    pub(crate) fn coerce(&mut self, value: &str, from: &Ty, to: &Ty) -> Result<String, String> {
        let from = from.concretize();
        let to = to.concretize();
        if from == to || to == Ty::Error || from == Ty::Error {
            return Ok(value.to_string());
        }
        // cstr <-> [u8] conversions need runtime helpers.
        if from.is_cstr() && to.is_slice_of_u8() {
            let result = self.fresh("%cstr.to.slice");
            let slice_data = self.fresh("%cstr.to.slice.data");
            let len = self.fresh("%cstr.len");
            {
                let sz = self.size_llvm();
                self.current
                    .line(format!("{len} = call {sz} @strlen(ptr {value})"));
            }
            self.current.line(format!(
                "{slice_data} = insertvalue %LoiSlice undef, ptr {value}, 0"
            ));
            {
                let sz = self.size_llvm();
                self.current.line(format!(
                    "{result} = insertvalue %LoiSlice {slice_data}, {sz} {len}, 1"
                ));
            }
            return Ok(result);
        }
        if from.is_slice_of_u8() && to.is_cstr() {
            // Extract data and len from the slice.
            let data_ptr = self.fresh("%slice.data");
            let len_val = self.fresh("%slice.len");
            self.current
                .line(format!("{data_ptr} = extractvalue %LoiSlice {value}, 0"));
            self.current
                .line(format!("{len_val} = extractvalue %LoiSlice {value}, 1"));
            let result = self.fresh("%slice.to.cstr");
            self.current.line(format!(
                "{result} = call ptr @loi_slice_to_cstr(ptr {data_ptr}, i64 {len_val}, i64 0, i64 0)"
            ));
            return Ok(result);
        }
        // opaque <-> numeric conversions use ptrtoint / inttoptr.
        if from.is_opaque() && to.is_numeric() {
            let result = self.fresh("%ptr.to.int");
            let to_llvm = self.llvm_type(&to)?;
            self.current
                .line(format!("{result} = ptrtoint ptr {value} to {to_llvm}"));
            return Ok(result);
        }
        // Raw pointers follow the same address/integer conversions.
        if from.is_ptr() && to.is_numeric() {
            let result = self.fresh("%ptr.to.int");
            let to_llvm = self.llvm_type(&to)?;
            self.current
                .line(format!("{result} = ptrtoint ptr {value} to {to_llvm}"));
            return Ok(result);
        }
        if from.is_numeric() && (to.is_opaque() || to.is_ptr()) {
            let result = self.fresh("%int.to.ptr");
            let from_llvm = self.llvm_type(&from)?;
            self.current
                .line(format!("{result} = inttoptr {from_llvm} {value} to ptr"));
            return Ok(result);
        }
        // choice -> numeric: extract the tag field (element 0 of the choice aggregate).
        if from.is_choice() && to.is_numeric() {
            let result = self.fresh("%choice.to.int");
            let from_llvm = self.llvm_type(&from)?;
            self.current
                .line(format!("{result} = extractvalue {from_llvm} {value}, 0"));
            // Truncate/extend to the target width if needed.
            let to_llvm = self.llvm_type(&to)?;
            if from_llvm != to_llvm {
                let final_result = self.fresh("%choice.to.int.conv");
                let is_signed_to = matches!(&to, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64);
                let conv = if is_signed_to { "sext" } else { "zext" };
                self.current
                    .line(format!("{final_result} = {conv} i32 {result} to {to_llvm}"));
                return Ok(final_result);
            }
            return Ok(result);
        }
        // mark <-> numeric: marks are i32 in the LLVM ABI.
        if from.is_mark() && to.is_integer() {
            let result = self.fresh("%mark.to.int");
            let to_llvm = self.llvm_type(&to)?;
            self.current
                .line(format!("{result} = trunc i32 {value} to {to_llvm}"));
            return Ok(result);
        }
        if from.is_integer() && to.is_mark() {
            let result = self.fresh("%int.to.mark");
            let from_llvm = self.llvm_type(&from)?;
            self.current
                .line(format!("{result} = trunc {from_llvm} {value} to i32"));
            return Ok(result);
        }
        // Callback values all lower to opaque `ptr`; keep signature mismatches
        // as a backend error instead of silently erasing them in the IR.
        if let (Ty::Callback(from_sig), Ty::Callback(to_sig)) = (&from, &to) {
            return Err(format!(
                "LLVM backend cannot convert callback '{}' to '{}'",
                from_sig.display(),
                to_sig.display()
            ));
        }
        let result = self.fresh("%cast");
        let from_llvm = self.llvm_type(&from)?;
        let to_llvm = self.llvm_type(&to)?;
        // Signedness is a source-level distinction only: two integer types
        // with the same LLVM representation need no instruction at all.
        if from_llvm == to_llvm {
            return Ok(value.to_string());
        }
        let instruction = match (&from, &to) {
            (Ty::Bool, _) if to.is_integer() => {
                format!("{result} = zext {from_llvm} {value} to {to_llvm}")
            }
            (Ty::Bool, _) if to.is_float() => {
                format!("{result} = sitofp {from_llvm} {value} to {to_llvm}")
            }
            (_, Ty::Bool) if from.is_integer() => {
                format!("{result} = icmp ne {from_llvm} {value}, 0")
            }
            _ if from.is_integer() && to.is_integer() => {
                let width = |ty: &Ty| -> u32 {
                    match ty {
                        Ty::I8 | Ty::U8 => 8,
                        Ty::I16 | Ty::U16 => 16,
                        Ty::I32 | Ty::U32 => 32,
                        Ty::I64 | Ty::U64 => 64,
                        _ => 32,
                    }
                };
                if width(&from) > width(&to) {
                    format!("{result} = trunc {from_llvm} {value} to {to_llvm}")
                } else if is_signed(&from) {
                    format!("{result} = sext {from_llvm} {value} to {to_llvm}")
                } else {
                    format!("{result} = zext {from_llvm} {value} to {to_llvm}")
                }
            }
            _ if from.is_integer() && to.is_float() => {
                if is_signed(&from) {
                    format!("{result} = sitofp {from_llvm} {value} to {to_llvm}")
                } else {
                    format!("{result} = uitofp {from_llvm} {value} to {to_llvm}")
                }
            }
            _ if from.is_float() && to.is_integer() => {
                if is_signed(&to) {
                    format!("{result} = fptosi {from_llvm} {value} to {to_llvm}")
                } else {
                    format!("{result} = fptoui {from_llvm} {value} to {to_llvm}")
                }
            }
            _ if from.is_float() && to.is_float() => {
                let float_bits = |ty: &Ty| match ty {
                    Ty::F32 => 32,
                    Ty::F64 | Ty::FloatLiteral => 64,
                    _ => 64,
                };
                let opcode = if float_bits(&from) > float_bits(&to) {
                    "fptrunc"
                } else {
                    "fpext"
                };
                format!("{result} = {opcode} {from_llvm} {value} to {to_llvm}")
            }
            _ => {
                return Err(format!("LLVM backend cannot convert '{from}' to '{to}'"));
            }
        };
        self.current.line(instruction);
        Ok(result)
    }
    /// Pack trailing call arguments into the `%LoiSlice` a variadic parameter
    /// receives. The values live in a stack array for the duration of the call,
    /// matching the C11 compound literal and its `LoiSlice` ABI.
    pub(crate) fn gen_variadic_slice(&mut self, args: &[CallArg], element: &Ty) -> Result<String, String> {
        let element_ty = self.llvm_type(element)?;
        let len = args.len();
        let slice_data = self.fresh("%varargs.slice.data");
        let slice = self.fresh("%varargs.slice");
        if len == 0 {
            let sz = self.size_llvm();
            self.current.line(format!(
                "{slice_data} = insertvalue %LoiSlice undef, ptr null, 0"
            ));
            self.current.line(format!(
                "{slice} = insertvalue %LoiSlice {slice_data}, {sz} 0, 1"
            ));
            return Ok(slice);
        }
        let array = self.fresh("%varargs.array");
        self.current
            .line(format!("{array} = alloca [{len} x {element_ty}]"));
        for (index, arg) in args.iter().enumerate() {
            let inferred = self.infer(&arg.value, Some(element))?;
            let code = self.gen_expr(&arg.value, Some(element))?;
            let code = self.coerce(&code, &inferred, element)?;
            let slot = self.fresh("%varargs.slot");
            self.current.line(format!(
                "{slot} = getelementptr inbounds [{len} x {element_ty}], ptr {array}, i64 0, i64 {index}"
            ));
            self.current
                .line(format!("store {element_ty} {code}, ptr {slot}"));
        }
        self.current.line(format!(
            "{slice_data} = insertvalue %LoiSlice undef, ptr {array}, 0"
        ));
        let sz = self.size_llvm();
        self.current.line(format!(
            "{slice} = insertvalue %LoiSlice {slice_data}, {sz} {len}, 1"
        ));
        Ok(slice)
    }
    pub(crate) fn gen_slice_concat(
        &mut self,
        left: &Expr,
        right: &Expr,
        elem_ty: Ty,
        span: Span,
    ) -> Result<String, String> {
        let left = self.gen_expr(left, None)?;
        let right = self.gen_expr(right, None)?;
        let element_size = self.element_size_of(&elem_ty)? as i64;
        let sz = self.size_llvm();
        let result = self.fresh("%slice.concat");
        self.current.line(format!(
            "{result} = call %LoiSlice @loi_slice_concat(%LoiSlice {left}, %LoiSlice {right}, {sz} {element_size}, i64 {}, i64 {})",
            span.line, span.column
        ));
        Ok(result)
    }
    pub(crate) fn gen_slice_repeat(
        &mut self,
        slice: &Expr,
        count: &Expr,
        elem_ty: Ty,
        span: Span,
    ) -> Result<String, String> {
        let slice = self.gen_expr(slice, None)?;
        let count_ty = self.infer(count, Some(&self.size_ty()))?;
        let count_code = self.gen_expr(count, Some(&self.size_ty()))?;
        let count_code = self.coerce(&count_code, &count_ty, &self.size_ty())?;
        let element_size = self.element_size_of(&elem_ty)? as i64;
        let sz = self.size_llvm();
        let result = self.fresh("%slice.repeat");
        self.current.line(format!(
            "{result} = call %LoiSlice @loi_slice_repeat(%LoiSlice {slice}, {sz} {count_code}, {sz} {element_size}, i64 {}, i64 {})",
            span.line, span.column
        ));
        Ok(result)
    }
    /// Tamanho em bytes de um elemento de slice, para passar ao helper de concatenação.
    pub(crate) fn element_size_of(&self, ty: &Ty) -> Result<u32, String> {
        Ok(match ty.concretize() {
            Ty::U8 | Ty::I8 => 1,
            Ty::U16 | Ty::I16 => 2,
            Ty::U32 | Ty::I32 => 4,
            Ty::U64 | Ty::I64 => 8,
            Ty::F32 => 4,
            Ty::F64 => 8,
            Ty::Bool => 1,
            _ => {
                return Err(format!(
                    "LLVM backend: slice concatenation not supported for element type '{ty}'"
                ));
            }
        })
    }
    pub(crate) fn is_numeric_literal(expr: &Expr) -> bool {
        matches!(
            expr.kind,
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Char(_)
        )
    }
    /// Keep unsuffixed literals unsuffixed until the other operand supplies a
    /// width. This mirrors `types::common_numeric`, which lets `0xc0 | u64`
    /// lower to `i64` instead of defaulting the literal to `i32` first.
    pub(crate) fn infer_binary_operand(&self, expr: &Expr, expected: Option<&Ty>) -> Result<Ty, String> {
        match &expr.kind {
            ExprKind::Int(_) if expected.is_none() || expected == Some(&Ty::IntLiteral) => {
                Ok(Ty::IntLiteral)
            }
            ExprKind::Char(_) if expected.is_none() || expected == Some(&Ty::IntLiteral) => {
                Ok(Ty::U8)
            }
            ExprKind::Float(_) if expected.is_none() || expected == Some(&Ty::FloatLiteral) => {
                Ok(Ty::FloatLiteral)
            }
            _ => self.infer(expr, expected).map(|ty| ty.concretize()),
        }
    }
    fn infer_member(&self, base: &Expr, field: &str, expr: &Expr) -> Result<Ty, String> {
        if let ExprKind::Ident(name) = &base.kind
            && let Some(variants) = self.marks.get(name)
            && variants.iter().any(|(variant, _)| variant == field)
        {
            return Ok(Ty::Mark(name.clone()));
        }
        if let Some((name, _, _)) = self.choice_variant_reference(expr) {
            return Ok(Ty::Choice(name.to_string()));
        }
        let base_ty = self.infer(base, None)?.concretize();
        if field == "len" && matches!(base_ty, Ty::Slice(_) | Ty::Array(_, _)) {
            return Ok(Ty::U64);
        }
        if let Ty::Choice(choice) = &base_ty {
            let info = self
                .choices
                .get(choice)
                .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
            let entry = info
                .variants
                .iter()
                .find(|variant| variant.name == *field)
                .ok_or_else(|| {
                    format!("LLVM backend: choice '{choice}' has no variant '{field}'")
                })?;
            let Some(payload) = &entry.ty else {
                return Err(format!(
                    "LLVM backend: choice variant '{choice}.{field}' has no payload"
                ));
            };
            return self.ast_type(payload);
        }
        let Ty::Named(name) = base_ty else {
            return Err("LLVM backend does not support field access".to_string());
        };
        Ok(self.shape_field(&name, field)?.1)
    }
    pub(crate) fn infer(&self, expr: &Expr, expected: Option<&Ty>) -> Result<Ty, String> {
        match &expr.kind {
            ExprKind::GenericType { .. } => {
                Err("generic choice variant references are not supported yet".to_string())
            }
            ExprKind::Await(inner) => match self.infer(inner, None)? {
                Ty::Task(result) => Ok(*result),
                other => Err(format!(
                    "LLVM backend: await expects a Task, found '{other}'"
                )),
            },
            ExprKind::Int(_) => Ok(expected
                .filter(|ty| ty.is_numeric())
                .cloned()
                .unwrap_or(Ty::I32)
                .concretize()),
            ExprKind::Char(_) => Ok(expected
                .filter(|ty| ty.is_numeric())
                .cloned()
                .unwrap_or(Ty::U8)
                .concretize()),
            ExprKind::Float(_) => Ok(expected
                .filter(|ty| ty.is_float())
                .cloned()
                .unwrap_or(Ty::F64)),
            ExprKind::Bool(_) => Ok(Ty::Bool),
            ExprKind::String(_) => Ok(match expected {
                Some(Ty::CStr) => Ty::CStr,
                _ => Ty::Slice(Box::new(Ty::U8)),
            }),
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup(name) {
                    return Ok(binding.ty);
                }
                if self.globals.contains_key(name) {
                    return self.global_type(name);
                }
                Err(format!("LLVM backend could not resolve binding '{name}'"))
            }
            ExprKind::Unary { operand, .. } => self.infer(operand, expected),
            ExprKind::Binary { op, left, right } => {
                if matches!(
                    op,
                    BinaryOp::Eq
                        | BinaryOp::Neq
                        | BinaryOp::Lt
                        | BinaryOp::Lte
                        | BinaryOp::Gt
                        | BinaryOp::Gte
                        | BinaryOp::And
                        | BinaryOp::Or
                        | BinaryOp::Is
                ) {
                    return Ok(Ty::Bool);
                }
                let left = self.infer_binary_operand(left, expected)?;
                let right = self.infer_binary_operand(right, Some(&left))?;
                Ok(types::common_numeric(&left, &right)
                    .unwrap_or_else(|| left.concretize())
                    .concretize())
            }
            ExprKind::Cast { ty, .. } => self.ast_type(ty),
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                if let Some((choice, _, _)) = self.choice_constructor(expr) {
                    return Ok(Ty::Choice(choice.to_string()));
                }
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err("LLVM backend cannot infer an indirect call".to_string());
                };
                if name == "addr_of" {
                    let arg = args
                        .first()
                        .ok_or_else(|| "LLVM backend: 'addr_of' requires one place".to_string())?;
                    return Ok(Ty::Ptr(Box::new(
                        self.infer(&arg.value, None)?.concretize(),
                    )));
                }
                if name == "ptr_of" || name == "slice_ptr" {
                    let arg = args.first().ok_or_else(|| {
                        "LLVM backend: 'ptr_of/slice_ptr' requires one argument".to_string()
                    })?;
                    let ty = self.infer(&arg.value, None)?;
                    return match ty {
                        Ty::Slice(element) => Ok(Ty::Ptr(element)),
                        other => Err(format!(
                            "LLVM backend: 'ptr_of/slice_ptr' expects a slice, found {other}"
                        )),
                    };
                }
                if name == "deref" {
                    let arg = args
                        .first()
                        .ok_or_else(|| "LLVM backend: 'deref' requires a pointer".to_string())?;
                    let pointer = self.infer(&arg.value, None)?;
                    return match pointer {
                        Ty::Ptr(inner) => Ok(*inner),
                        other => Err(format!(
                            "LLVM backend: 'deref' expects a pointer, found {other}"
                        )),
                    };
                }
                if name == "ptr_offset" {
                    let arg = args.first().ok_or_else(|| {
                        "LLVM backend: 'ptr_offset' requires a pointer".to_string()
                    })?;
                    let pointer = self.infer(&arg.value, None)?;
                    return match pointer {
                        Ty::Ptr(_) => Ok(pointer),
                        other => Err(format!(
                            "LLVM backend: 'ptr_offset' expects a pointer, found {other}"
                        )),
                    };
                }
                if name == "ptr_is_null" {
                    return Ok(Ty::Bool);
                }
                if name == "ptr_null" {
                    let ty = type_args.first().ok_or_else(|| {
                        "LLVM backend: 'ptr_null' requires one type argument".to_string()
                    })?;
                    return Ok(Ty::Ptr(Box::new(self.ast_type(ty)?)));
                }
                if name == "zeroed" {
                    let ty = type_args.first().ok_or_else(|| {
                        "LLVM backend: 'zeroed' requires one type argument".to_string()
                    })?;
                    return self.ast_type(ty);
                }
                if name == "callback" {
                    return Ok(Ty::Callback(self.callback_target(args)?.1));
                }
                if SUPPORTED_INTRINSICS.contains(&name.as_str()) {
                    Ok(match name.as_str() {
                        "sqrt" | "floor" | "ceil" | "fabs" | "pow" | "fmod" => Ty::F64,
                        "len" => Ty::U64,
                        "read_line" | "read_stdin" | "read_file" | "format" | "fmt::" => {
                            Ty::Slice(Box::new(Ty::U8))
                        }
                        "write_file" => Ty::Bool,
                        "clock_time" => Ty::I64,
                        "view" => {
                            let source = args.first().ok_or_else(|| {
                                "LLVM backend: 'view' requires three arguments".to_string()
                            })?;
                            match self.infer(&source.value, None)? {
                                Ty::Slice(element) => Ty::Slice(element),
                                _ => {
                                    return Err("LLVM backend: 'view' requires a slice".to_string());
                                }
                            }
                        }
                        _ => Ty::Void,
                    })
                } else {
                    self.functions
                        .get(name)
                        .map(|decl| {
                            let result = self.declared_return(decl);
                            if decl.async_ {
                                Ty::Task(Box::new(result))
                            } else {
                                result
                            }
                        })
                        .ok_or_else(|| format!("LLVM backend could not resolve function '{name}'"))
                }
            }
            ExprKind::Move(inner) | ExprKind::Copy(inner) => self.infer(inner, expected),
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                let element = match element_type {
                    Some(ty) => self.ast_type(ty)?,
                    None => match elements.first() {
                        Some(first) => self.infer(first, None)?.concretize(),
                        None => Ty::I32,
                    },
                };
                Ok(Ty::Slice(Box::new(element)))
            }
            ExprKind::InterfaceLiteral { name, .. } => {
                if !self.shapes.contains_key(name) {
                    return Err(format!("LLVM backend could not resolve shape '{name}'"));
                }
                Ok(Ty::Named(name.clone()))
            }
            ExprKind::Alloc { .. } => Ok(Ty::Void),
            ExprKind::Member { base, field } => self.infer_member(base, field, expr),
            ExprKind::Index { base, .. } => match self.infer(base, None)? {
                Ty::Slice(element) | Ty::Array(element, _) => Ok(*element),
                _ => Err("LLVM backend: indexing requires a slice or array".to_string()),
            },
            ExprKind::Comptime(inner) => Ok(self.infer(inner, None)?.concretize()),
            ExprKind::ArrayLiteral { element_type, kind } => match kind {
                ArrayLiteralKind::Repeated(value, size) => {
                    let element = match expected {
                        Some(Ty::Array(element, _)) => (**element).clone(),
                        _ => self.infer(value, expected)?.concretize(),
                    };
                    let size = Self::const_int(size).unwrap_or(0) as u64;
                    Ok(Ty::Array(Box::new(element), size))
                }
                ArrayLiteralKind::Explicit(elements) => match element_type {
                    Some(ty) => self.ast_type(ty),
                    None => {
                        let element = match elements.first() {
                            Some(first) => self.infer(first, expected)?.concretize(),
                            None => Ty::I32,
                        };
                        Ok(Ty::Array(Box::new(element), elements.len() as u64))
                    }
                },
            },
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                Err("quote/unquote must be expanded before LLVM inference".to_string())
            }
        }
    }
}
