use super::*;
impl<'a> Emitter<'a> {
    pub(crate) fn cmp_helper_name(&self, ty: &Ty, ord: bool) -> String {
        format!(
            "loi_{}_{}",
            if ord { "ord" } else { "eq" },
            self.clone_suffix(ty)
        )
    }
    pub(crate) fn native_eq(ty: &Ty) -> bool {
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
                | Ty::Mark(_)
                | Ty::Opaque(_)
                | Ty::Ptr(_)
                | Ty::IntLiteral
                | Ty::FloatLiteral
        )
    }
    pub(crate) fn native_ord(ty: &Ty) -> bool {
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
                | Ty::Mark(_)
                | Ty::IntLiteral
                | Ty::FloatLiteral
        )
    }
    pub(crate) fn native_cmp(&self, ty: &Ty, ord: bool) -> bool {
        if ord {
            Self::native_ord(ty)
        } else {
            Self::native_eq(ty)
        }
    }
    pub(crate) fn cmp_fresh(counter: &mut usize, prefix: &str) -> String {
        *counter += 1;
        format!("{prefix}{}", *counter)
    }
    pub(crate) fn cmp_label(counter: &mut usize, prefix: &str) -> String {
        *counter += 1;
        format!("{prefix}{}", *counter)
    }
    /// Collect composite types that need a structural comparison helper. The
    /// root is emitted first, followed by its dependencies, so the textual IR
    /// always contains a declaration before a helper is called.
    pub(crate) fn collect_cmp_types(&self, ty: &Ty, ord: bool, out: &mut Vec<Ty>) {
        if self.native_cmp(ty, ord) || out.contains(ty) {
            return;
        }
        out.push(ty.clone());
        match ty {
            Ty::Slice(element) => self.collect_cmp_types(element, ord, out),
            Ty::Array(element, _) => self.collect_cmp_types(element, ord, out),
            Ty::Named(name) => {
                if let Some(fields) = self.shapes.get(name) {
                    for (_, field) in fields {
                        let field_ty = self.ast_type(field).unwrap_or(Ty::Error);
                        self.collect_cmp_types(&field_ty, ord, out);
                    }
                }
            }
            Ty::Choice(name) => {
                if let Some(info) = self.choices.get(name) {
                    for variant in &info.variants {
                        let Some(payload_ast) = &variant.ty else {
                            continue;
                        };
                        let payload = self.ast_type(payload_ast).unwrap_or(Ty::Error);
                        self.collect_cmp_types(&payload, ord, out);
                    }
                }
            }
            _ => {}
        }
    }
    pub(crate) fn ensure_cmp_helpers(&mut self, ty: &Ty, ord: bool) -> Result<(), String> {
        let mut types = Vec::new();
        self.collect_cmp_types(ty, ord, &mut types);
        for item in types {
            if self.native_cmp(&item, ord) {
                continue;
            }
            let key = format!("{}:{}", ord, self.clone_suffix(&item));
            if !self.cmp_helpers_emitted.insert(key) {
                continue;
            }
            let name = self.cmp_helper_name(&item, ord);
            if matches!(item, Ty::CStr) && !self.cmp_declarations.contains("@strcmp(") {
                self.cmp_declarations
                    .push_str("declare i32 @strcmp(ptr, ptr)\n");
            }
            let definition = self.cmp_definition(&item, ord, &name)?;
            self.cmp_definitions.push_str(&definition);
            self.cmp_definitions.push('\n');
        }
        Ok(())
    }
    /// Append instructions comparing two SSA values of `ty`. Composite values
    /// call generated helpers mirroring the C11 contract: equality is
    /// field-wise, ordering returns -1/0/1.
    pub(crate) fn cmp_value(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        ty: &Ty,
        ord: bool,
        left: &str,
        right: &str,
    ) -> Result<String, String> {
        if self.native_cmp(ty, ord) {
            return self.native_cmp_value(out, counter, ty, ord, left, right);
        }
        let helper = self.cmp_helper_name(ty, ord);
        let result = Self::cmp_fresh(counter, "%cmp.call");
        let llvm = self.llvm_type(ty)?;
        let result_ty = if ord { "i32" } else { "i1" };
        out.push(format!(
            "{result} = call {result_ty} @{helper}({llvm} {left}, {llvm} {right})"
        ));
        Ok(result)
    }
    pub(crate) fn native_cmp_value(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        ty: &Ty,
        ord: bool,
        left: &str,
        right: &str,
    ) -> Result<String, String> {
        let llvm = self.llvm_type(ty)?;
        let result = Self::cmp_fresh(counter, "%cmp");
        let float = ty.is_float();
        if !ord {
            let opcode = if float { "fcmp oeq" } else { "icmp eq" };
            out.push(format!("{result} = {opcode} {llvm} {left}, {right}"));
            return Ok(result);
        }
        let less = Self::cmp_fresh(counter, "%cmp.lt");
        let greater = Self::cmp_fresh(counter, "%cmp.gt");
        let less_i = Self::cmp_fresh(counter, "%cmp.lt.i");
        let greater_i = Self::cmp_fresh(counter, "%cmp.gt.i");
        let (lt_op, gt_op) = if float {
            ("fcmp olt", "fcmp ogt")
        } else if is_signed(ty) {
            ("icmp slt", "icmp sgt")
        } else {
            ("icmp ult", "icmp ugt")
        };
        out.push(format!("{less} = {lt_op} {llvm} {left}, {right}"));
        out.push(format!("{greater} = {gt_op} {llvm} {left}, {right}"));
        out.push(format!("{less_i} = zext i1 {less} to i32"));
        out.push(format!("{greater_i} = zext i1 {greater} to i32"));
        out.push(format!("{result} = sub i32 {greater_i}, {less_i}"));
        Ok(result)
    }
    pub(crate) fn cmp_choice_payload_values(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        llvm: &str,
        left_ptr: &str,
        right_ptr: &str,
        payload_ty: &Ty,
    ) -> Result<(String, String), String> {
        let payload_llvm = self.llvm_type(payload_ty)?;
        let left_backing = Self::cmp_fresh(counter, "%cmp.choice.a.payload");
        let right_backing = Self::cmp_fresh(counter, "%cmp.choice.b.payload");
        let left_value = Self::cmp_fresh(counter, "%cmp.choice.a.value");
        let right_value = Self::cmp_fresh(counter, "%cmp.choice.b.value");
        out.push(format!(
            "{left_backing} = getelementptr {llvm}, ptr {left_ptr}, i32 0, i32 1"
        ));
        out.push(format!(
            "{right_backing} = getelementptr {llvm}, ptr {right_ptr}, i32 0, i32 1"
        ));
        let left_typed = if payload_llvm == "ptr" {
            left_backing
        } else {
            let typed = Self::cmp_fresh(counter, "%cmp.choice.a.typed");
            out.push(format!(
                "{typed} = bitcast ptr {left_backing} to {payload_llvm}*"
            ));
            typed
        };
        let right_typed = if payload_llvm == "ptr" {
            right_backing
        } else {
            let typed = Self::cmp_fresh(counter, "%cmp.choice.b.typed");
            out.push(format!(
                "{typed} = bitcast ptr {right_backing} to {payload_llvm}*"
            ));
            typed
        };
        out.push(format!(
            "{left_value} = load {payload_llvm}, ptr {left_typed}"
        ));
        out.push(format!(
            "{right_value} = load {payload_llvm}, ptr {right_typed}"
        ));
        Ok((left_value, right_value))
    }
    pub(crate) fn cmp_definition(&self, ty: &Ty, ord: bool, name: &str) -> Result<String, String> {
        let llvm = self.llvm_type(ty)?;
        let result_ty = if ord { "i32" } else { "i1" };
        let mut out = vec![
            format!("define {result_ty} @{name}({llvm} %loi_a, {llvm} %loi_b) {{"),
            "entry:".to_string(),
        ];
        let mut counter = 0usize;
        let result = match ty {
            Ty::CStr => {
                let call = Self::cmp_fresh(&mut counter, "%strcmp");
                out.push(format!("{call} = call i32 @strcmp(ptr %loi_a, ptr %loi_b)"));
                if ord {
                    self.native_cmp_value(&mut out, &mut counter, &Ty::I32, true, &call, "0")?
                } else {
                    let equal = Self::cmp_fresh(&mut counter, "%cstr.eq");
                    out.push(format!("{equal} = icmp eq i32 {call}, 0"));
                    equal
                }
            }
            Ty::Slice(element) => {
                self.cmp_slice_definition(&mut out, &mut counter, element, ord)?
            }
            Ty::Array(element, size) => {
                self.cmp_array_definition(&mut out, &mut counter, &llvm, element, *size, ord)?
            }
            Ty::Named(shape) => {
                let fields = self
                    .shapes
                    .get(shape)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{shape}'"))?;
                if ord {
                    for (index, (_, field_type)) in fields.iter().enumerate() {
                        let field = self.ast_type(field_type)?;
                        let left = Self::cmp_fresh(&mut counter, "%cmp.a");
                        let right = Self::cmp_fresh(&mut counter, "%cmp.b");
                        out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                        out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                        let value =
                            self.cmp_value(&mut out, &mut counter, &field, true, &left, &right)?;
                        let different = Self::cmp_fresh(&mut counter, "%cmp.different");
                        let return_label = Self::cmp_label(&mut counter, "cmp.shape.return");
                        let next_label = Self::cmp_label(&mut counter, "cmp.shape.next");
                        out.push(format!("{different} = icmp ne i32 {value}, 0"));
                        out.push(format!(
                            "br i1 {different}, label %{return_label}, label %{next_label}"
                        ));
                        out.push(format!("{return_label}:"));
                        out.push(format!("ret i32 {value}"));
                        out.push(format!("{next_label}:"));
                    }
                    "0".to_string()
                } else {
                    let mut accumulated: Option<String> = None;
                    for (index, (_, field_type)) in fields.iter().enumerate() {
                        let field = self.ast_type(field_type)?;
                        let left = Self::cmp_fresh(&mut counter, "%cmp.a");
                        let right = Self::cmp_fresh(&mut counter, "%cmp.b");
                        out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                        out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                        let equal =
                            self.cmp_value(&mut out, &mut counter, &field, false, &left, &right)?;
                        accumulated = Some(match accumulated {
                            None => equal,
                            Some(previous) => {
                                let combined = Self::cmp_fresh(&mut counter, "%cmp.and");
                                out.push(format!("{combined} = and i1 {previous}, {equal}"));
                                combined
                            }
                        });
                    }
                    accumulated.unwrap_or_else(|| "true".to_string())
                }
            }
            Ty::Choice(choice) => {
                self.cmp_choice_definition(&mut out, &mut counter, choice, ord)?
            }
            other => {
                return Err(format!(
                    "LLVM backend cannot build a comparison helper for '{other}'"
                ));
            }
        };
        out.push(format!("ret {result_ty} {result}"));
        out.push("}".to_string());
        Ok(out.join("\n"))
    }
    pub(crate) fn cmp_array_definition(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        llvm: &str,
        element: &Ty,
        size: u64,
        ord: bool,
    ) -> Result<String, String> {
        if ord {
            for index in 0..size {
                let left = Self::cmp_fresh(counter, "%cmp.a");
                let right = Self::cmp_fresh(counter, "%cmp.b");
                out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                let value = self.cmp_value(out, counter, element, true, &left, &right)?;
                let different = Self::cmp_fresh(counter, "%cmp.different");
                let return_label = Self::cmp_label(counter, "cmp.array.return");
                let next_label = Self::cmp_label(counter, "cmp.array.next");
                out.push(format!("{different} = icmp ne i32 {value}, 0"));
                out.push(format!(
                    "br i1 {different}, label %{return_label}, label %{next_label}"
                ));
                out.push(format!("{return_label}:"));
                out.push(format!("ret i32 {value}"));
                out.push(format!("{next_label}:"));
            }
            Ok("0".to_string())
        } else {
            let mut accumulated: Option<String> = None;
            for index in 0..size {
                let left = Self::cmp_fresh(counter, "%cmp.a");
                let right = Self::cmp_fresh(counter, "%cmp.b");
                out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                let equal = self.cmp_value(out, counter, element, false, &left, &right)?;
                accumulated = Some(match accumulated {
                    None => equal,
                    Some(previous) => {
                        let combined = Self::cmp_fresh(counter, "%cmp.and");
                        out.push(format!("{combined} = and i1 {previous}, {equal}"));
                        combined
                    }
                });
            }
            Ok(accumulated.unwrap_or_else(|| "true".to_string()))
        }
    }
    pub(crate) fn cmp_slice_definition(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        element: &Ty,
        ord: bool,
    ) -> Result<String, String> {
        let element_llvm = self.llvm_type(element)?;
        let sz = self.size_llvm();
        let left_data = Self::cmp_fresh(counter, "%cmp.left.data");
        let right_data = Self::cmp_fresh(counter, "%cmp.right.data");
        let left_len = Self::cmp_fresh(counter, "%cmp.left.len");
        let right_len = Self::cmp_fresh(counter, "%cmp.right.len");
        out.push(format!("{left_len} = extractvalue %LoiSlice %loi_a, 1"));
        out.push(format!("{right_len} = extractvalue %LoiSlice %loi_b, 1"));
        out.push(format!("{left_data} = extractvalue %LoiSlice %loi_a, 0"));
        out.push(format!("{right_data} = extractvalue %LoiSlice %loi_b, 0"));
        let false_label = Self::cmp_label(counter, "cmp.slice.false");
        let count = if ord {
            let less = Self::cmp_fresh(counter, "%cmp.shorter");
            out.push(format!("{less} = icmp ult {sz} {left_len}, {right_len}"));
            let select = Self::cmp_fresh(counter, "%cmp.count");
            out.push(format!(
                "{select} = select i1 {less}, {sz} {left_len}, {sz} {right_len}"
            ));
            select
        } else {
            let same = Self::cmp_fresh(counter, "%cmp.same.len");
            out.push(format!("{same} = icmp eq {sz} {left_len}, {right_len}"));
            let loop_label = Self::cmp_label(counter, "cmp.slice.loop");
            out.push(format!(
                "br i1 {same}, label %{loop_label}, label %{false_label}"
            ));
            out.push(format!("{false_label}:"));
            out.push("ret i1 false".to_string());
            out.push(format!("{loop_label}:"));
            left_len.clone()
        };
        let index_ptr = Self::cmp_fresh(counter, "%cmp.index");
        out.push(format!("{index_ptr} = alloca {sz}"));
        out.push(format!("store {sz} 0, ptr {index_ptr}"));
        let cond_label = Self::cmp_label(counter, "cmp.slice.cond");
        out.push(format!("br label %{cond_label}"));
        out.push(format!("{cond_label}:"));
        let at = Self::cmp_fresh(counter, "%cmp.at");
        let more = Self::cmp_fresh(counter, "%cmp.more");
        let body_label = Self::cmp_label(counter, "cmp.slice.body");
        let done_label = Self::cmp_label(counter, "cmp.slice.done");
        out.push(format!("{at} = load {sz}, ptr {index_ptr}"));
        out.push(format!("{more} = icmp ult {sz} {at}, {count}"));
        out.push(format!(
            "br i1 {more}, label %{body_label}, label %{done_label}"
        ));
        out.push(format!("{body_label}:"));
        let left_element_ptr = Self::cmp_fresh(counter, "%cmp.left.elem");
        let right_element_ptr = Self::cmp_fresh(counter, "%cmp.right.elem");
        let left_element = Self::cmp_fresh(counter, "%cmp.left.value");
        let right_element = Self::cmp_fresh(counter, "%cmp.right.value");
        out.push(format!(
            "{left_element_ptr} = getelementptr {element_llvm}, ptr {left_data}, {sz} {at}"
        ));
        out.push(format!(
            "{right_element_ptr} = getelementptr {element_llvm}, ptr {right_data}, {sz} {at}"
        ));
        out.push(format!(
            "{left_element} = load {element_llvm}, ptr {left_element_ptr}"
        ));
        out.push(format!(
            "{right_element} = load {element_llvm}, ptr {right_element_ptr}"
        ));
        let value = self.cmp_value(out, counter, element, ord, &left_element, &right_element)?;
        let next_label = Self::cmp_label(counter, "cmp.slice.next");
        if ord {
            let different = Self::cmp_fresh(counter, "%cmp.different");
            out.push(format!("{different} = icmp ne i32 {value}, 0"));
            out.push(format!(
                "br i1 {different}, label %{done_label}, label %{next_label}"
            ));
        } else {
            out.push(format!(
                "br i1 {value}, label %{next_label}, label %{false_label}"
            ));
        }
        out.push(format!("{next_label}:"));
        let next = Self::cmp_fresh(counter, "%cmp.next");
        out.push(format!("{next} = add {sz} {at}, 1"));
        out.push(format!("store {sz} {next}, ptr {index_ptr}"));
        out.push(format!("br label %{cond_label}"));
        out.push(format!("{done_label}:"));
        if ord {
            if sz == "i64" {
                self.native_cmp_value(out, counter, &Ty::U64, true, &left_len, &right_len)
            } else {
                let left64 = Self::cmp_fresh(counter, "%cmp.left.len64");
                let right64 = Self::cmp_fresh(counter, "%cmp.right.len64");
                out.push(format!("{left64} = zext {sz} {left_len} to i64"));
                out.push(format!("{right64} = zext {sz} {right_len} to i64"));
                self.native_cmp_value(out, counter, &Ty::U64, true, &left64, &right64)
            }
        } else {
            Ok("true".to_string())
        }
    }
    pub(crate) fn cmp_choice_definition(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        choice: &str,
        ord: bool,
    ) -> Result<String, String> {
        let info = self
            .choices
            .get(choice)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
        let llvm = llvm_type_name(choice);
        let left_ptr = Self::cmp_fresh(counter, "%cmp.choice.a");
        let right_ptr = Self::cmp_fresh(counter, "%cmp.choice.b");
        out.push(format!("{left_ptr} = alloca {llvm}"));
        out.push(format!("{right_ptr} = alloca {llvm}"));
        out.push(format!("store {llvm} %loi_a, ptr {left_ptr}"));
        out.push(format!("store {llvm} %loi_b, ptr {right_ptr}"));
        let left_tag_ptr = Self::cmp_fresh(counter, "%cmp.choice.a.tag");
        let right_tag_ptr = Self::cmp_fresh(counter, "%cmp.choice.b.tag");
        let left_tag = Self::cmp_fresh(counter, "%cmp.choice.a.tag.value");
        let right_tag = Self::cmp_fresh(counter, "%cmp.choice.b.tag.value");
        out.push(format!(
            "{left_tag_ptr} = getelementptr {llvm}, ptr {left_ptr}, i32 0, i32 0"
        ));
        out.push(format!(
            "{right_tag_ptr} = getelementptr {llvm}, ptr {right_ptr}, i32 0, i32 0"
        ));
        out.push(format!("{left_tag} = load i32, ptr {left_tag_ptr}"));
        out.push(format!("{right_tag} = load i32, ptr {right_tag_ptr}"));
        let default_label = Self::cmp_label(counter, "cmp.choice.default");
        let switch_label = Self::cmp_label(counter, "cmp.choice.switch");
        if ord {
            let tags =
                self.native_cmp_value(out, counter, &Ty::I32, true, &left_tag, &right_tag)?;
            let different = Self::cmp_fresh(counter, "%cmp.choice.different");
            let different_label = Self::cmp_label(counter, "cmp.choice.different");
            out.push(format!("{different} = icmp ne i32 {tags}, 0"));
            out.push(format!(
                "br i1 {different}, label %{different_label}, label %{switch_label}"
            ));
            out.push(format!("{different_label}:"));
            out.push(format!("ret i32 {tags}"));
        } else {
            let same = Self::cmp_fresh(counter, "%cmp.choice.same");
            out.push(format!("{same} = icmp eq i32 {left_tag}, {right_tag}"));
            out.push(format!(
                "br i1 {same}, label %{switch_label}, label %{default_label}"
            ));
        }
        out.push(format!("{switch_label}:"));
        let cases: Vec<(usize, String)> = info
            .variants
            .iter()
            .map(|variant| {
                (
                    variant.index,
                    Self::cmp_label(counter, &format!("cmp.choice.case{}", variant.index)),
                )
            })
            .collect();
        let switch_cases: Vec<String> = cases
            .iter()
            .map(|(index, label)| format!("i32 {index}, label %{label}"))
            .collect();
        let default_value = if ord { "0" } else { "false" };
        out.push(format!(
            "switch i32 {left_tag}, label %{default_label} [ {} ]",
            switch_cases.join(" ")
        ));
        out.push(format!("{default_label}:"));
        out.push(format!(
            "ret {} {default_value}",
            if ord { "i32" } else { "i1" }
        ));
        let ret_ty = if ord { "i32" } else { "i1" };
        for (variant, (_, label)) in info.variants.iter().zip(cases) {
            out.push(format!("{label}:"));
            let Some(payload_ast) = &variant.ty else {
                // Two values of the same unit variant are always equal.
                out.push(format!("ret {} {}", ret_ty, if ord { "0" } else { "true" }));
                continue;
            };
            let payload_ty = self.ast_type(payload_ast)?;
            let (left_value, right_value) = self.cmp_choice_payload_values(
                out,
                counter,
                &llvm,
                &left_ptr,
                &right_ptr,
                &payload_ty,
            )?;
            let value =
                self.cmp_value(out, counter, &payload_ty, ord, &left_value, &right_value)?;
            out.push(format!("ret {ret_ty} {value}"));
        }
        Ok(if ord {
            "0".to_string()
        } else {
            "true".to_string()
        })
    }
    pub(crate) fn binary_code(
        &mut self,
        op: BinaryOp,
        left: &str,
        right: &str,
        ty: &Ty,
        span: Span,
    ) -> Result<String, String> {
        if matches!(ty, Ty::Callback(_)) {
            return Err("LLVM backend does not support operations on callback values".to_string());
        }
        let comparison = match op {
            BinaryOp::Eq | BinaryOp::Neq => Some(false),
            BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => Some(true),
            _ => None,
        };
        if let Some(ord) = comparison
            && !self.native_cmp(ty, ord)
        {
            self.ensure_cmp_helpers(ty, ord)?;
            let llvm = self.llvm_type(ty)?;
            let helper = self.cmp_helper_name(ty, ord);
            let value = self.fresh("%cmp.result");
            let result_ty = if ord { "i32" } else { "i1" };
            self.current.line(format!(
                "{value} = call {result_ty} @{helper}({llvm} {left}, {llvm} {right})"
            ));
            return match op {
                BinaryOp::Eq => Ok(value),
                BinaryOp::Neq => {
                    let result = self.fresh("%cmp.neq");
                    self.current
                        .line(format!("{result} = xor i1 {value}, true"));
                    Ok(result)
                }
                BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => {
                    let predicate = match op {
                        BinaryOp::Lt => "slt",
                        BinaryOp::Lte => "sle",
                        BinaryOp::Gt => "sgt",
                        _ => "sge",
                    };
                    let result = self.fresh("%cmp.order");
                    self.current
                        .line(format!("{result} = icmp {predicate} i32 {value}, 0"));
                    Ok(result)
                }
                _ => unreachable!(),
            };
        }
        if matches!(ty, Ty::Slice(_)) {
            return Err(format!(
                "LLVM backend cannot lower operator '{op:?}' on slices"
            ));
        }
        let llvm = self.llvm_type(ty)?;
        let result = self.fresh("%bin");
        let signed = is_signed(ty);
        // Signed +, - and * trap on overflow, exactly like the C11 helpers,
        // unless unchecked arithmetic is enabled for this build.
        if self.checked_arithmetic
            && signed
            && let Some(intrinsic) = match op {
                BinaryOp::Add => Some("sadd"),
                BinaryOp::Sub => Some("ssub"),
                BinaryOp::Mul => Some("smul"),
                _ => None,
            }
        {
            let pair = self.fresh("%overflow");
            let overflowed = self.fresh("%overflowed");
            let value = self.fresh("%checked");
            self.current.line(format!(
                "{pair} = call {{{llvm}, i1}} @llvm.{intrinsic}.with.overflow.{llvm}({llvm} {left}, {llvm} {right})"
            ));
            self.current
                .line(format!("{value} = extractvalue {{{llvm}, i1}} {pair}, 0"));
            self.current.line(format!(
                "{overflowed} = extractvalue {{{llvm}, i1}} {pair}, 1"
            ));
            self.checked_fail(&overflowed, "integer overflow", span);
            return Ok(value);
        }
        // Divisions and remainders trap on a zero divisor. Signed division also
        // traps on MIN / -1; signed MIN % -1 is defined to be zero in Loi.
        if int_bits(ty).is_some() && matches!(op, BinaryOp::Div | BinaryOp::Mod) {
            let divisor_is_zero = self.fresh("%divisor_zero");
            self.current
                .line(format!("{divisor_is_zero} = icmp eq {llvm} {right}, 0"));
            let message = if op == BinaryOp::Div {
                "division by zero"
            } else {
                "remainder by zero"
            };
            self.checked_fail(&divisor_is_zero, message, span);
            if signed {
                let minimum = signed_min(ty)
                    .ok_or_else(|| format!("LLVM backend cannot check division for '{ty}'"))?;
                let left_min = self.fresh("%left_min");
                let right_minus_one = self.fresh("%right_minus_one");
                let edge = self.fresh("%div_edge");
                self.current
                    .line(format!("{left_min} = icmp eq {llvm} {left}, {minimum}"));
                self.current
                    .line(format!("{right_minus_one} = icmp eq {llvm} {right}, -1"));
                self.current
                    .line(format!("{edge} = and i1 {left_min}, {right_minus_one}"));
                if op == BinaryOp::Div {
                    self.checked_fail(&edge, "integer overflow", span);
                } else {
                    // Avoid `srem MIN, -1` altogether: substitute 1 as the
                    // divisor for that case and select the defined zero result.
                    let safe_divisor = self.fresh("%rem_divisor");
                    let raw = self.fresh("%rem_raw");
                    self.current.line(format!(
                        "{safe_divisor} = select i1 {edge}, {llvm} 1, {llvm} {right}"
                    ));
                    self.current
                        .line(format!("{raw} = srem {llvm} {left}, {safe_divisor}"));
                    self.current.line(format!(
                        "{result} = select i1 {edge}, {llvm} 0, {llvm} {raw}"
                    ));
                    return Ok(result);
                }
            }
        }
        // Shift counts must be in [0, width), as in the C11 backend.
        if matches!(op, BinaryOp::Shl | BinaryOp::Shr)
            && let Some(bits) = int_bits(ty)
        {
            let out_of_range = self.fresh("%shift_bad");
            self.current
                .line(format!("{out_of_range} = icmp uge {llvm} {right}, {bits}"));
            self.checked_fail(&out_of_range, "shift count out of range", span);
        }
        let code = match op {
            BinaryOp::Add if ty.is_float() => format!("{result} = fadd {llvm} {left}, {right}"),
            BinaryOp::Add => format!("{result} = add {llvm} {left}, {right}"),
            BinaryOp::Sub if ty.is_float() => format!("{result} = fsub {llvm} {left}, {right}"),
            BinaryOp::Sub => format!("{result} = sub {llvm} {left}, {right}"),
            BinaryOp::Mul if ty.is_float() => format!("{result} = fmul {llvm} {left}, {right}"),
            BinaryOp::Mul => format!("{result} = mul {llvm} {left}, {right}"),
            BinaryOp::Div if ty.is_float() => format!("{result} = fdiv {llvm} {left}, {right}"),
            BinaryOp::Div if signed => format!("{result} = sdiv {llvm} {left}, {right}"),
            BinaryOp::Div => format!("{result} = udiv {llvm} {left}, {right}"),
            BinaryOp::Mod if ty.is_float() => format!("{result} = frem {llvm} {left}, {right}"),
            BinaryOp::Mod if signed => format!("{result} = srem {llvm} {left}, {right}"),
            BinaryOp::Mod => format!("{result} = urem {llvm} {left}, {right}"),
            BinaryOp::BitOr => format!("{result} = or {llvm} {left}, {right}"),
            BinaryOp::BitAnd => format!("{result} = and {llvm} {left}, {right}"),
            BinaryOp::BitXor => format!("{result} = xor {llvm} {left}, {right}"),
            BinaryOp::Shl => format!("{result} = shl {llvm} {left}, {right}"),
            BinaryOp::Shr if signed => format!("{result} = ashr {llvm} {left}, {right}"),
            BinaryOp::Shr => format!("{result} = lshr {llvm} {left}, {right}"),
            BinaryOp::Eq if ty.is_float() => format!("{result} = fcmp oeq {llvm} {left}, {right}"),
            BinaryOp::Eq => format!("{result} = icmp eq {llvm} {left}, {right}"),
            BinaryOp::Neq if ty.is_float() => format!("{result} = fcmp one {llvm} {left}, {right}"),
            BinaryOp::Neq => format!("{result} = icmp ne {llvm} {left}, {right}"),
            BinaryOp::Lt if ty.is_float() => format!("{result} = fcmp olt {llvm} {left}, {right}"),
            BinaryOp::Lt if signed => format!("{result} = icmp slt {llvm} {left}, {right}"),
            BinaryOp::Lt => format!("{result} = icmp ult {llvm} {left}, {right}"),
            BinaryOp::Lte if ty.is_float() => format!("{result} = fcmp ole {llvm} {left}, {right}"),
            BinaryOp::Lte if signed => format!("{result} = icmp sle {llvm} {left}, {right}"),
            BinaryOp::Lte => format!("{result} = icmp ule {llvm} {left}, {right}"),
            BinaryOp::Gt if ty.is_float() => format!("{result} = fcmp ogt {llvm} {left}, {right}"),
            BinaryOp::Gt if signed => format!("{result} = icmp sgt {llvm} {left}, {right}"),
            BinaryOp::Gt => format!("{result} = icmp ugt {llvm} {left}, {right}"),
            BinaryOp::Gte if ty.is_float() => format!("{result} = fcmp oge {llvm} {left}, {right}"),
            BinaryOp::Gte if signed => format!("{result} = icmp sge {llvm} {left}, {right}"),
            BinaryOp::Gte => format!("{result} = icmp uge {llvm} {left}, {right}"),
            BinaryOp::And | BinaryOp::Or | BinaryOp::Is => {
                return Err(format!("LLVM backend cannot lower operator '{op:?}' here"));
            }
        };
        self.current.line(code);
        Ok(result)
    }
}
