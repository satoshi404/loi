use super::*;

impl<'a> Emitter<'a> {
    pub(crate) fn clone_suffix(&self, ty: &Ty) -> String {
        let raw = match ty {
            Ty::Slice(element) => format!("slice_{}", self.clone_suffix(element)),
            other => other.to_string(),
        };
        raw.chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect()
    }

    pub(crate) fn clone_helper_name(&self, ty: &Ty) -> String {
        format!("loi_clone_{}", self.clone_suffix(ty))
    }

    pub(crate) fn ty_contains_slice(&self, ty: &Ty) -> bool {
        self.ty_contains_slice_seen(ty, &mut Vec::new())
    }

    pub(crate) fn ty_contains_slice_seen(&self, ty: &Ty, seen: &mut Vec<String>) -> bool {
        match ty {
            Ty::Slice(_) => true,
            Ty::Array(element, _) => self.ty_contains_slice_seen(element, seen),
            Ty::Named(name) if self.shapes.contains_key(name) && !seen.contains(name) => {
                seen.push(name.clone());
                let found = self.shapes.get(name).is_some_and(|fields| {
                    fields.iter().any(|(_, field)| {
                        self.ty_contains_slice_seen(
                            &self.ast_type(field).unwrap_or(Ty::Error),
                            seen,
                        )
                    })
                });
                seen.pop();
                found
            }
            _ => false,
        }
    }

    pub(crate) fn collect_clone_types(&self, ty: &Ty, out: &mut Vec<Ty>) {
        if !self.ty_contains_slice(ty)
            || out
                .iter()
                .any(|entry| self.clone_helper_name(entry) == self.clone_helper_name(ty))
        {
            return;
        }
        out.push(ty.clone());
        match ty {
            Ty::Slice(element) => self.collect_clone_types(element, out),
            Ty::Array(element, _) => self.collect_clone_types(element, out),
            Ty::Named(name) => {
                if let Some(fields) = self.shapes.get(name) {
                    for (_, field) in fields {
                        self.collect_clone_types(&self.ast_type(field).unwrap_or(Ty::Error), out);
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn clone_signature(&self, ty: &Ty) -> Result<(String, String), String> {
        match ty {
            Ty::Slice(_) => Ok((
                "%LoiSlice".to_string(),
                "%LoiSlice %src, i64 %line, i64 %column".to_string(),
            )),
            Ty::Named(name) if self.shapes.contains_key(name) => Ok((
                llvm_type_name(name),
                "ptr %src, i64 %line, i64 %column".to_string(),
            )),
            Ty::Array(_, _) => Ok((
                self.llvm_type(ty)?,
                "ptr %src, i64 %line, i64 %column".to_string(),
            )),
            other => Err(format!(
                "LLVM backend cannot build a clone helper for '{other}'"
            )),
        }
    }

    /// Emit deep-clone helpers for every owned slice reachable from `ty`. The
    /// declarations are emitted before function bodies and the definitions
    /// after the shared slice runtime, matching the C11 helper contract.
    pub(crate) fn ensure_clone_helper(&mut self, ty: &Ty) -> Result<(), String> {
        if !self.ty_contains_slice(ty) {
            return Ok(());
        }
        let mut types = Vec::new();
        self.collect_clone_types(ty, &mut types);
        let mut pending = Vec::new();
        for item in types {
            let name = self.clone_helper_name(&item);
            if self.clone_helpers_emitted.insert(name.clone()) {
                pending.push((item, name));
            }
        }
        for (item, name) in pending {
            let definition = self.clone_definition(&item, &name)?;
            self.clone_definitions.push_str(&definition);
            self.clone_definitions.push('\n');
        }
        Ok(())
    }

    pub(crate) fn clone_definition(&self, ty: &Ty, name: &str) -> Result<String, String> {
        let (result, params) = self.clone_signature(ty)?;
        let mut lines = vec![
            format!("define {result} @{name}({params}) {{"),
            "entry:".to_string(),
        ];
        match ty {
            Ty::Slice(element) => {
                let element_llvm = self.llvm_type(element)?;
                let element_size = self.element_size(element)?;
                let sz = self.size_llvm();
                lines.push("%len = extractvalue %LoiSlice %src, 1".to_string());
                lines.push(format!(
                    "%result = call %LoiSlice @loi_alloc_slice({sz} %len, {sz} {element_size}, i64 %line, i64 %column)"
                ));
                lines.push("%out = extractvalue %LoiSlice %result, 0".to_string());
                lines.push("%in = extractvalue %LoiSlice %src, 0".to_string());
                if self.ty_contains_slice(element) {
                    let helper = self.clone_helper_name(element);
                    lines.push(format!("%i = alloca {sz}"));
                    lines.push(format!("store {sz} 0, ptr %i"));
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.cond:".to_string());
                    lines.push(format!("%at = load {sz}, ptr %i"));
                    lines.push(format!("%more = icmp ult {sz} %at, %len"));
                    lines.push("br i1 %more, label %clone.body, label %clone.end".to_string());
                    lines.push("clone.body:".to_string());
                    lines.push(format!(
                        "%src.elem = getelementptr {element_llvm}, ptr %in, {sz} %at"
                    ));
                    lines.push(format!(
                        "%dst.elem = getelementptr {element_llvm}, ptr %out, {sz} %at"
                    ));
                    let argument = if matches!(&**element, Ty::Slice(_)) {
                        lines.push(format!("%value = load {element_llvm}, ptr %src.elem"));
                        format!("{element_llvm} %value")
                    } else {
                        "ptr %src.elem".to_string()
                    };
                    lines.push(format!(
                        "%cloned = call {element_llvm} @{helper}({argument}, i64 %line, i64 %column)"
                    ));
                    lines.push(format!("store {element_llvm} %cloned, ptr %dst.elem"));
                    lines.push(format!("%next = add {sz} %at, 1"));
                    lines.push(format!("store {sz} %next, ptr %i"));
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.end:".to_string());
                } else {
                    lines.push(format!("%bytes = mul {sz} %len, {element_size}"));
                    lines.push(format!("call ptr @memcpy(ptr %out, ptr %in, {sz} %bytes)"));
                }
                lines.push("ret %LoiSlice %result".to_string());
            }
            Ty::Array(element, size) => {
                let llvm = self.llvm_type(ty)?;
                let element_llvm = self.llvm_type(element)?;
                lines.push(format!("%result = alloca {llvm}"));
                if self.ty_contains_slice(element) {
                    let helper = self.clone_helper_name(element);
                    lines.push("%i = alloca i64".to_string());
                    lines.push("store i64 0, ptr %i".to_string());
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.cond:".to_string());
                    lines.push("%at = load i64, ptr %i".to_string());
                    lines.push(format!("%more = icmp ult i64 %at, {size}"));
                    lines.push("br i1 %more, label %clone.body, label %clone.end".to_string());
                    lines.push("clone.body:".to_string());
                    lines.push(format!(
                        "%src.elem = getelementptr {element_llvm}, ptr %src, i64 %at"
                    ));
                    lines.push(format!(
                        "%dst.elem = getelementptr {element_llvm}, ptr %result, i64 %at"
                    ));
                    let argument = if matches!(&**element, Ty::Slice(_)) {
                        lines.push(format!("%value = load {element_llvm}, ptr %src.elem"));
                        format!("{element_llvm} %value")
                    } else {
                        "ptr %src.elem".to_string()
                    };
                    lines.push(format!(
                        "%cloned = call {element_llvm} @{helper}({argument}, i64 %line, i64 %column)"
                    ));
                    lines.push(format!("store {element_llvm} %cloned, ptr %dst.elem"));
                    lines.push("%next = add i64 %at, 1".to_string());
                    lines.push("store i64 %next, ptr %i".to_string());
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.end:".to_string());
                } else {
                    lines.push(format!("%value = load {llvm}, ptr %src"));
                    lines.push(format!("store {llvm} %value, ptr %result"));
                }
                lines.push(format!("%done = load {llvm}, ptr %result"));
                lines.push(format!("ret {llvm} %done"));
            }
            Ty::Named(name) => {
                let llvm = self.llvm_type(ty)?;
                let fields = self
                    .shapes
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                lines.push(format!("%result = alloca {llvm}"));
                for (index, (_, field_type)) in fields.iter().enumerate() {
                    let field = self.ast_type(field_type)?;
                    let field_llvm = self.llvm_type(&field)?;
                    lines.push(format!(
                        "%src.field.{index} = getelementptr {llvm}, ptr %src, i32 0, i32 {index}"
                    ));
                    lines.push(format!(
                        "%dst.field.{index} = getelementptr {llvm}, ptr %result, i32 0, i32 {index}"
                    ));
                    if self.ty_contains_slice(&field) {
                        let helper = self.clone_helper_name(&field);
                        let argument = if matches!(field, Ty::Slice(_)) {
                            lines.push(format!(
                                "%value.{index} = load {field_llvm}, ptr %src.field.{index}"
                            ));
                            format!("{field_llvm} %value.{index}")
                        } else {
                            format!("ptr %src.field.{index}")
                        };
                        lines.push(format!(
                            "%cloned.{index} = call {field_llvm} @{helper}({argument}, i64 %line, i64 %column)"
                        ));
                        lines.push(format!(
                            "store {field_llvm} %cloned.{index}, ptr %dst.field.{index}"
                        ));
                    } else {
                        lines.push(format!(
                            "%value.{index} = load {field_llvm}, ptr %src.field.{index}"
                        ));
                        lines.push(format!(
                            "store {field_llvm} %value.{index}, ptr %dst.field.{index}"
                        ));
                    }
                }
                lines.push(format!("%done = load {llvm}, ptr %result"));
                lines.push(format!("ret {llvm} %done"));
            }
            other => {
                return Err(format!(
                    "LLVM backend cannot build a clone helper for '{other}'"
                ));
            }
        }
        lines.push("}".to_string());
        Ok(lines.join("\n"))
    }


}
