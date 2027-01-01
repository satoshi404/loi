use super::*;
impl<'a> Emitter<'a> {
    // --------------------------------------------------------------
    // Expressions
    // --------------------------------------------------------------
    pub(crate) fn const_value_code(
        &mut self,
        value: &crate::const_eval::ConstValue,
        span: ast::Span,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        match value {
            ConstValue::Void => Ok("0".to_string()),
            ConstValue::Int(value) => Ok(format!("{value}")),
            ConstValue::UInt(value) => Ok(format!("{value}")),
            ConstValue::Float(value) => {
                let text = value.to_string();
                Ok(normalize_float_text(text))
            }
            ConstValue::Bool(value) => Ok(if *value {
                "true".to_string()
            } else {
                "false".to_string()
            }),
            ConstValue::Char(value) => Ok(format!("{value}")),
            ConstValue::Mark { name, variant } => {
                // Marks are i32 variant indices; find the variant index in the mark declaration.
                let variants = self
                    .marks
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend: unknown mark '{name}' at {span:?}"))?;
                let index = variants
                    .iter()
                    .position(|(v_name, _)| v_name == variant)
                    .ok_or_else(|| {
                        format!(
                            "LLVM backend: mark '{name}' has no variant '{variant}' at {span:?}"
                        )
                    })?;
                Ok(format!("{index}"))
            }
            ConstValue::CStr(text) => {
                let name = self.string_constant(text);
                let literal_len = text.len() + 1;
                let ptr = self.fresh("%cstr.ptr");
                self.current.line(format!(
                    "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                ));
                Ok(ptr)
            }
            ConstValue::String(text) => {
                let name = self.string_constant(text);
                let literal_len = text.len() + 1;
                let ptr = self.fresh("%cstr.ptr");
                self.current.line(format!(
                    "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                ));
                let slice = self.fresh("%slice");
                self.current.line(format!(
                    "{slice} = insertvalue %LoiSlice undef, ptr {ptr}, 0"
                ));
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{slice} = insertvalue %LoiSlice {slice}, {sz} {lenv}, 1",
                        lenv = text.len()
                    ));
                }
                Ok(slice)
            }
            ConstValue::Array { .. } => self.const_scalar(value, &value.ty()),
            ConstValue::Slice { .. } => Err(format!(
                "LLVM backend: compile-time slice value not supported at {span:?}"
            )),
            ConstValue::Shape { .. } => Err(format!(
                "LLVM backend: compile-time shape value not supported at {span:?}"
            )),
            ConstValue::Choice { .. } => Err(format!(
                "LLVM backend: compile-time choice value not supported at {span:?}"
            )),
            ConstValue::Code(_) => Err(format!(
                "LLVM backend: compile-time Code value not supported at {span:?}"
            )),
        }
    }
    /// `value is Choice.Variant` compares the tag, matching the C11 backend's
    /// `loi_f_tag` test without narrowing or constructing a payload.
    pub(crate) fn gen_is_expr(&mut self, left: &Expr, right: &Expr) -> Result<String, String> {
        let left_ty = self.infer(left, None)?.concretize();
        let Ty::Choice(choice) = &left_ty else {
            return Err(format!(
                "LLVM backend: 'is' requires a choice on the left, found '{left_ty}'"
            ));
        };
        let Some((name, _, index)) = self.choice_variant_reference(right) else {
            return Err("LLVM backend: 'is' requires a 'Choice.Variant' on the right".to_string());
        };
        if name != choice {
            return Err(format!(
                "LLVM backend: 'is' compares '{choice}' with variant of '{name}'"
            ));
        }
        let value = self.gen_expr(left, Some(&left_ty))?;
        let llvm = self.llvm_type(&left_ty)?;
        let tag = self.fresh("%choice.tag");
        self.current
            .line(format!("{tag} = extractvalue {llvm} {value}, 0"));
        let result = self.fresh("%choice.is");
        self.current
            .line(format!("{result} = icmp eq i32 {tag}, {index}"));
        Ok(result)
    }
    /// Build a payload-free variant: only the tag, zeroed backing array.
    pub(crate) fn choice_unit_value(&self, choice: &str, index: usize) -> Result<String, String> {
        let choice_ty = Ty::Choice(choice.to_string());
        let llvm = self.llvm_type(&choice_ty)?;
        let layout = self.choice_layout(choice)?;
        Ok(format!(
            "{{ i32 {index}, {} zeroinitializer }}",
            layout.backing
        ))
    }
    /// Construct `Choice.Variant(value)` by storing the payload into the
    /// integer backing array, mirroring the C11 compound literal union store.
    pub(crate) fn gen_choice_constructor(
        &mut self,
        choice: &str,
        variant: &str,
        value: Option<&Expr>,
    ) -> Result<String, String> {
        let (index, payload_ty) = {
            let info = self
                .choices
                .get(choice)
                .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
            let entry = info
                .variants
                .iter()
                .find(|candidate| candidate.name == variant)
                .ok_or_else(|| {
                    format!("LLVM backend: choice '{choice}' has no variant '{variant}'")
                })?;
            let Some(payload) = &entry.ty else {
                if value.is_some() {
                    return Err(format!(
                        "LLVM backend: choice variant '{choice}.{variant}' takes no value"
                    ));
                }
                return self.choice_unit_value(choice, entry.index);
            };
            (entry.index, self.ast_type(payload)?)
        };
        let Some(value) = value else {
            return Err(format!(
                "LLVM backend: choice variant '{choice}.{variant}' expects a payload"
            ));
        };
        let inferred = self.infer(value, Some(&payload_ty))?;
        let code = self.gen_expr(value, Some(&payload_ty))?;
        let code = self.coerce(&code, &inferred, &payload_ty)?;
        let choice_ty = Ty::Choice(choice.to_string());
        let llvm = self.llvm_type(&choice_ty)?;
        let layout = self.choice_layout(choice)?;
        let payload_llvm = self.llvm_type(&payload_ty)?;
        let temporary = self.fresh("%choice.payload");
        self.current
            .line(format!("{temporary} = alloca {}", layout.backing));
        let pointer = if payload_llvm == "ptr" {
            temporary.clone()
        } else {
            let pointer = self.fresh("%choice.payload.ptr");
            self.current.line(format!(
                "{pointer} = bitcast ptr {temporary} to {payload_llvm}*"
            ));
            pointer
        };
        self.current
            .line(format!("store {payload_llvm} {code}, ptr {pointer}"));
        let bits = self.fresh("%choice.bits");
        self.current
            .line(format!("{bits} = load {}, ptr {temporary}", layout.backing));
        let tagged = self.fresh("%choice.tagged");
        self.current.line(format!(
            "{tagged} = insertvalue {llvm} undef, i32 {index}, 0"
        ));
        let result = self.fresh("%choice");
        self.current.line(format!(
            "{result} = insertvalue {llvm} {tagged}, {} {bits}, 1",
            layout.backing
        ));
        Ok(result)
    }
    /// Checked payload read. A wrong variant aborts with the same diagnostic
    /// text and source position as the C11 getter.
    pub(crate) fn gen_choice_payload(
        &mut self,
        base: &Expr,
        field: &str,
        span: Span,
    ) -> Result<String, String> {
        let choice_ty = self.infer(base, None)?.concretize();
        let Ty::Choice(choice) = &choice_ty else {
            return Err("LLVM backend: payload access requires a choice".to_string());
        };
        let (choice_name, index, payload_ty) = {
            let info = self
                .choices
                .get(choice)
                .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
            let entry = info
                .variants
                .iter()
                .find(|candidate| candidate.name == field)
                .ok_or_else(|| {
                    format!("LLVM backend: choice '{choice}' has no variant '{field}'")
                })?;
            let Some(payload) = &entry.ty else {
                return Err(format!(
                    "LLVM backend: payload-free choice variant '{choice}.{field}' is not supported yet"
                ));
            };
            (choice.clone(), entry.index, self.ast_type(payload)?)
        };
        let llvm = self.llvm_type(&choice_ty)?;
        let value = self.gen_expr(base, Some(&choice_ty))?;
        let temporary = self.fresh("%choice.value");
        self.current.line(format!("{temporary} = alloca {llvm}"));
        self.current
            .line(format!("store {llvm} {value}, ptr {temporary}"));
        let tag_pointer = self.fresh("%choice.tag.ptr");
        self.current.line(format!(
            "{tag_pointer} = getelementptr {llvm}, ptr {temporary}, i32 0, i32 0"
        ));
        let tag = self.fresh("%choice.tag");
        self.current
            .line(format!("{tag} = load i32, ptr {tag_pointer}"));
        let wrong = self.fresh("%choice.wrong");
        self.current
            .line(format!("{wrong} = icmp ne i32 {tag}, {index}"));
        self.checked_fail(
            &wrong,
            &format!("choice '{choice_name}' does not hold '{field}'"),
            span,
        );
        let backing_pointer = self.fresh("%choice.payload.ptr");
        self.current.line(format!(
            "{backing_pointer} = getelementptr {llvm}, ptr {temporary}, i32 0, i32 1"
        ));
        let payload_llvm = self.llvm_type(&payload_ty)?;
        let typed_pointer = if payload_llvm == "ptr" {
            backing_pointer
        } else {
            let typed_pointer = self.fresh("%choice.payload.typed");
            self.current.line(format!(
                "{typed_pointer} = bitcast ptr {backing_pointer} to {payload_llvm}*"
            ));
            typed_pointer
        };
        let result = self.fresh("%choice.payload");
        self.current.line(format!(
            "{result} = load {payload_llvm}, ptr {typed_pointer}"
        ));
        Ok(result)
    }
    pub(crate) fn gen_logical(&mut self, op: BinaryOp, left: &Expr, right: &Expr) -> Result<String, String> {
        let left = self.gen_expr(left, Some(&Ty::Bool))?;
        let rhs_label = self.fresh_label("logic.rhs");
        let end_label = self.fresh_label("logic.end");
        let result = self.fresh("%logic");
        self.current.line(format!("{result} = alloca i1"));
        self.current.line(format!("store i1 {left}, ptr {result}"));
        if op == BinaryOp::And {
            self.current.terminate(format!(
                "br i1 {left}, label %{rhs_label}, label %{end_label}"
            ));
        } else {
            self.current.terminate(format!(
                "br i1 {left}, label %{end_label}, label %{rhs_label}"
            ));
        }
        self.push_block(rhs_label);
        let right = self.gen_expr(right, Some(&Ty::Bool))?;
        self.current.line(format!("store i1 {right}, ptr {result}"));
        self.current.terminate(format!("br label %{end_label}"));
        self.push_block(end_label);
        let loaded = self.fresh("%logic.load");
        self.current
            .line(format!("{loaded} = load i1, ptr {result}"));
        Ok(loaded)
    }
    pub(crate) fn const_expr_value(&self, expr: &Expr) -> Result<crate::const_eval::ConstValue, String> {
        let mut evaluator = crate::const_eval::ConstEvaluator::new(self.program);
        for item in &self.program.items {
            if let crate::ast::Item::Global(decl) = item {
                let _ = evaluator.eval_global(decl);
            }
        }
        evaluator.eval_expr(expr, None).map_err(|e| {
            format!(
                "LLVM backend could not evaluate compile-time expression: {}",
                e.message
            )
        })
    }
}
