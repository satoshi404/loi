use super::*;
impl<'a> Emitter<'a> {
    // --------------------------------------------------------------
    // Module emission
    // --------------------------------------------------------------
    /// Emit shape and choice aggregate types in dependency order. LLVM requires
    /// a named struct to be declared before it appears in another definition;
    /// the C11 backend has the same ordering rule for its generated structs.
    pub(crate) fn emit_type_definitions(&self) -> Result<String, String> {
        let mut order = Vec::new();
        let mut done = HashSet::new();
        for item in &self.program.items {
            match item {
                Item::Interface(decl) => {
                    self.collect_type_order(false, &decl.name, &mut done, &mut order)?
                }
                Item::Choice(decl) => {
                    self.collect_type_order(true, &decl.name, &mut done, &mut order)?
                }
                _ => {}
            }
        }
        let mut out = String::new();
        for (is_choice, name) in order {
            if is_choice {
                let layout = self.choice_layout(&name)?;
                out.push_str(&format!(
                    "{} = type {{ i32, {} }}\n",
                    llvm_type_name(&name),
                    layout.backing
                ));
            } else {
                let decl = self
                    .program
                    .items
                    .iter()
                    .find_map(|item| match item {
                        Item::Interface(decl) if decl.name == name => Some(decl),
                        _ => None,
                    })
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                let packed = decl
                    .with_attrs
                    .as_ref()
                    .and_then(|attrs| attrs.bool_attr("packed"))
                    == Some(true);
                let mut fields = Vec::new();
                for field in &decl.fields {
                    let ty = self.ast_type(&field.ty)?;
                    fields.push(self.llvm_type(&ty)?);
                }
                // `with { align: N }` raises the type's alignment (and rounds
                // its size up) like C's `__attribute__((aligned(N)))`. LLVM
                // has no type-level alignment attribute, so a zero-length
                // strongly-aligned array plus explicit trailing padding
                // reproduces the C layout for nested values and slices.
                let (natural_size, natural_align) = self.natural_shape_layout(&name, packed)?;
                let declared_align = decl
                    .with_attrs
                    .as_ref()
                    .and_then(|attrs| attrs.int_attr("align"));
                let target_align = natural_align.max(declared_align.unwrap_or(0));
                let target_size = Self::align_up(natural_size, target_align);
                if target_align > natural_align {
                    fields.push(Self::zero_aligned_type(target_align));
                }
                if target_size > natural_size {
                    fields.push(format!("[{} x i8]", target_size - natural_size));
                }
                // `with { packed: true }` removes inter-field padding. LLVM
                // spells a packed struct with angle brackets; GEP, load and
                // store already work on the resulting layout.
                let (open, close) = if packed { ("<{ ", " }>") } else { ("{ ", " }") };
                out.push_str(&format!(
                    "{} = type {open}{}{close}\n",
                    llvm_type_name(&name),
                    fields.join(", ")
                ));
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out)
    }
    pub(crate) fn collect_type_order(
        &self,
        is_choice: bool,
        name: &str,
        done: &mut HashSet<(bool, String)>,
        order: &mut Vec<(bool, String)>,
    ) -> Result<(), String> {
        let key = (is_choice, name.to_string());
        if done.contains(&key) {
            return Ok(());
        }
        done.insert(key.clone());
        let dependencies: Vec<Type> = if is_choice {
            self.choices
                .get(name)
                .map(|info| {
                    info.variants
                        .iter()
                        .filter_map(|variant| variant.ty.clone())
                        .collect()
                })
                .unwrap_or_default()
        } else {
            self.shapes
                .get(name)
                .map(|fields| fields.iter().map(|(_, ty)| ty.clone()).collect())
                .unwrap_or_default()
        };
        for ty in dependencies {
            match ty {
                Type::Named(dependency, _) => {
                    if let Some(fields) = self.shapes.get(&dependency) {
                        let _ = fields;
                        self.collect_type_order(false, &dependency, done, order)?;
                    } else if self.choices.contains_key(&dependency) {
                        self.collect_type_order(true, &dependency, done, order)?;
                    }
                }
                Type::Slice(_, _) => {}
                _ => {}
            }
        }
        order.push(key);
        Ok(())
    }
    pub(crate) fn emit_module_header(&mut self) -> Result<String, String> {
        let mut header = String::from("; Generated by the Loi LLVM backend\n");
        if let Some(triple) = self.target.triple() {
            header.push_str(&format!("target triple = \"{triple}\"\n"));
        }
        if let Some(dl) = self.target.datalayout() {
            header.push_str(&format!("target datalayout = \"{dl}\"\n"));
        }
        header.push('\n');
        header.push_str(&format!(
            "%LoiSlice = type {{ ptr, {} }}\n\n",
            self.size_llvm()
        ));
        header.push_str(&self.emit_type_definitions()?);
        header.push_str("declare i32 @printf(ptr, ...)\n");
        header.push_str(&format!(
            "declare i32 @snprintf(ptr, {}, ptr, ...)\n",
            self.size_llvm()
        ));
        header.push_str("declare i32 @fputs(ptr, ptr)\n");
        header.push_str("declare i32 @ferror(ptr)\n");
        header.push_str(&format!(
            "declare {} @fwrite(ptr, {sz}, {sz}, ptr)\n",
            self.size_llvm(),
            sz = self.size_llvm()
        ));
        header.push_str("declare i64 @time(ptr)\n");
        header.push_str("declare void @free(ptr)\n");
        header.push_str(&format!(
            "declare ptr @memcpy(ptr, ptr, {})\n",
            self.size_llvm()
        ));
        header.push_str(&format!("declare void @llvm.memcpy.p0.p0.{sz}(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, {sz}, i1 immarg)\n", sz=self.size_llvm()));
        header.push_str("declare ptr @getenv(ptr)\n");
        header.push_str(&format!("declare {} @strlen(ptr)\n", self.size_llvm()));
        header.push_str(&format!(
            "declare {} @strtol(ptr, ptr, i32)\n",
            self.target.long_llvm_ty()
        ));
        header.push_str("declare i32 @close(i32)\n");
        // Windows CRTs (MSVC UCRT and MinGW-w64 UCRT) do not export
        // `stdin`/`stdout`/`stderr` as addressable globals; `FILE*` streams are
        // obtained through `__acrt_iob_func`. On POSIX the C standard streams
        // are globals. `@loi_stream` hides the difference from every generated
        // helper and intrinsic.
        if self.target.is_windows() {
            header.push_str("declare ptr @__acrt_iob_func(i32)\n");
            header.push_str("define internal ptr @loi_stream(i32 %idx) {\n");
            header.push_str("  %p = call ptr @__acrt_iob_func(i32 %idx)\n");
            header.push_str("  ret ptr %p\n");
            header.push_str("}\n");
        } else {
            header.push_str("@stdin = external global ptr\n");
            header.push_str("@stdout = external global ptr\n");
            header.push_str("@stderr = external global ptr\n");
            header.push_str("define internal ptr @loi_stream(i32 %idx) {\n");
            header.push_str("  switch i32 %idx, label %null [");
            header.push_str("i32 0, label %in i32 1, label %out i32 2, label %err ]\n");
            header.push_str("in:\n  %s0 = load ptr, ptr @stdin\n  ret ptr %s0\n");
            header.push_str("out:\n  %s1 = load ptr, ptr @stdout\n  ret ptr %s1\n");
            header.push_str("err:\n  %s2 = load ptr, ptr @stderr\n  ret ptr %s2\n");
            header.push_str("null:\n  ret ptr null\n}\n");
        }
        // Match the C11 backend's exact-byte stdout/stderr on Windows.
        if self.target.is_windows() {
            header.push_str("declare i32 @_setmode(i32, i32)\n");
            header.push_str("define internal void @loi_init_streams() {\n");
            header.push_str("  %out = call i32 @_setmode(i32 1, i32 32768)\n");
            header.push_str("  %err = call i32 @_setmode(i32 2, i32 32768)\n");
            header.push_str("  ret void\n");
            header.push_str("}\n");
        } else {
            header.push_str("define internal void @loi_init_streams() {\n  ret void\n}\n");
        }
        // Checked signed arithmetic needs the overflow intrinsics. Declaring
        // all widths up front keeps the emitted IR self-contained.
        for width in [8, 16, 32, 64] {
            let ty = format!("i{width}");
            for intrinsic in ["sadd", "ssub", "smul"] {
                header.push_str(&format!(
                    "declare {{{ty}, i1}} @llvm.{intrinsic}.with.overflow.{ty}({ty}, {ty})\n"
                ));
            }
        }
        // The LLVM backend supplies selected `extern flow`s directly so those
        // packages build without a C shim. The C11 path keeps using the shim as
        // its reference implementation; parity is checked in `tests/llvm.rs`.
        let group_provided = |group: &[&str]| {
            group
                .iter()
                .any(|symbol| self.provided_symbols.contains(*symbol))
        };
        let uses_stdio_helpers = !group_provided(LLVM_STDIO_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_STDIO_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_env_helpers = !group_provided(LLVM_ENV_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_ENV_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_file_helpers = !group_provided(LLVM_FILE_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_FILE_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_net_helpers = !group_provided(LLVM_NET_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_NET_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        Ok(header)
    }


    pub(crate) fn emit_module_declarations(&mut self) -> Result<String, String> {
        let group_provided = |group: &[&str]| {
            group
                .iter()
                .any(|symbol| self.provided_symbols.contains(*symbol))
        };
        let mut declarations = String::new();
        for decl in self.program.items.iter().filter_map(|item| match item {
            Item::Function(decl) => Some(decl),
            _ => None,
        }) {
            if !decl.external {
                continue;
            }
            let name = self.function_name(decl);
            let helper_group = [
                LLVM_STDIO_HELPERS,
                LLVM_ENV_HELPERS,
                LLVM_FILE_HELPERS,
                LLVM_NET_HELPERS,
            ]
            .into_iter()
            .find(|group| group.contains(&name.as_str()));
            if helper_group.is_some_and(|group| !group_provided(group))
                || LLVM_PREDECLARED_EXTERNS.contains(&name.as_str())
            {
                continue;
            }
            declarations.push_str(&self.extern_declaration_text(decl)?);
        }
        let is_multi_file = self.is_multi_file;
        // Emit external declarations for functions defined in other translation units.
        if is_multi_file {
            for decl in self.program.items.iter().filter_map(|item| match item {
                Item::Function(decl) => Some(decl),
                _ => None,
            }) {
                if decl.external {
                    continue;
                }
                if self.defined.contains(&decl.name) {
                    continue; // Defined in this unit.
                }
                let name = self.function_name(decl);
                let return_ty = self.llvm_type(&self.signature_return(decl))?;
                let params = decl
                    .params
                    .iter()
                    .map(|param| {
                        if param.direction == Direction::In {
                            self.param_ty(param).and_then(|ty| self.llvm_type(&ty))
                        } else {
                            Ok("ptr".to_string())
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let signature = params.join(", ");
                let cc_prefix = match crate::attributes::calling_convention(&decl.attributes) {
                    Some(crate::attributes::Cc::Stdcall) => {
                        let t = crate::attributes::active_cfg().target.clone();
                        if matches!(t.arch.as_str(), "x86" | "i686" | "i386") { "x86_stdcallcc " } else { "" }
                    }
                    _ => "",
                };
                declarations.push_str(&format!(
                    "declare {cc_prefix}{return_ty} @{name}({signature})\n"
                ));
            }
        }
        declarations.push('\n');
        Ok(declarations)
    }

    pub(crate) fn emit_module(&mut self) -> Result<String, String> {
        let mut header = self.emit_module_header()?;

        let group_provided = |group: &[&str]| {
            group
                .iter()
                .any(|symbol| self.provided_symbols.contains(*symbol))
        };
        let mut declarations = self.emit_module_declarations()?;
        let mut body = String::new();
        let is_multi_file = self.is_multi_file;
        for decl in self.program.items.iter().filter_map(|item| match item {
            Item::Function(decl) => Some(decl),
            _ => None,
        }) {
            if decl.external {
                continue;
            }
            if is_multi_file && !self.defined.contains(&decl.name) {
                // Function is defined in another translation unit; skip definition.
                continue;
            }
            self.emit_function(decl, &mut body)?;
        }
        // Comparison helpers are discovered while emitting bodies, so their
        // declarations are appended after that pass but before the bodies in
        // the final module text.
        declarations.push_str(&self.cmp_declarations.clone());
        let mut strings = String::new();
        for (name, literal) in &self.strings {
            // C11 emits string literals as mutable `static unsigned char[]`;
            // LLVM globals must be writable too so `s[0] = ...` has the same
            // semantics in both backends.
            strings.push_str(&format!("{name} = internal global {literal}\n"));
        }
        if !strings.is_empty() {
            strings.push('\n');
        }
        let group_provided = |group: &[&str]| {
            group
                .iter()
                .any(|symbol| self.provided_symbols.contains(*symbol))
        };
        let uses_stdio_helpers = !group_provided(LLVM_STDIO_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_STDIO_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_env_helpers = !group_provided(LLVM_ENV_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_ENV_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_file_helpers = !group_provided(LLVM_FILE_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_FILE_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_net_helpers = !group_provided(LLVM_NET_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_NET_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let mut helpers = String::new();
        if self.emit_helpers {
            if self.uses_float_helper {
                helpers.push_str(&declare_float_helper_decls());
                helpers.push_str(&loi_print_float_helper(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            for name in &self.uses_math {
                let params = if *name == "pow" {
                    "double, double"
                } else {
                    "double"
                };
                helpers.push_str(&format!("declare double @{name}({params})\n"));
            }
            if self.uses_sleep_ms {
                helpers.push_str(&loi_sleep_ms_helper(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if uses_stdio_helpers {
                helpers.push_str(&loi_stdio_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if uses_env_helpers {
                helpers.push_str(&loi_env_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                    self.target.is_windows(),
                ));
            }
            if uses_file_helpers {
                helpers.push_str(&loi_file_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                    self.target.is_windows(),
                ));
            }
            if uses_net_helpers {
                helpers.push_str(&loi_net_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if !helpers.is_empty() {
                helpers.push('\n');
            }
        }
        let globals = self.emit_globals()?;
        let mut result = String::new();
        result.push_str(&header);
        result.push_str(&globals);
        result.push_str(&strings);
        result.push_str(&helpers);
        result.push_str(&declarations);
        result.push_str(&body);
        let source_file = self.source_file.clone().unwrap_or_default();
        result.push_str(&format!(
            "@.loi_source_file = internal constant [{} x i8] c\"{}\\00\"\n",
            source_file.len() + 1,
            ir_string_escape(&source_file)
        ));
        if self.emit_helpers {
            result.push_str(&loi_slice_runtime(
                self.size_llvm(),
                self.target.long_llvm_ty(),
            ));
            result.push_str(&self.clone_definitions);
            result.push_str(&self.cmp_definitions);
            if self.uses_read_line {
                result.push_str(&loi_read_line_helper(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if self.uses_file_io {
                result.push_str(&loi_file_io_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
        }
        Ok(self.apply_type_alignments(result))
    }
    pub(crate) fn emit_function_params(&mut self, decl: &FunctionDecl) -> Result<(Vec<String>, HashMap<String, Binding>), String> {
        let mut parameters = Vec::new();
        let mut scope = HashMap::new();
        for param in &decl.params {
            let semantic = self.param_ty(param)?;
            let local = self.fresh_local(&param.name);
            if param.direction == Direction::In {
                let ty = self.llvm_type(&semantic)?;
                let variable = format!("{local}.addr");
                self.current.line(format!("{variable} = alloca {ty}"));
                self.current
                    .line(format!("store {ty} {local}, ptr {variable}"));
                scope.insert(
                    param.name.clone(),
                    Binding {
                        value: variable,
                        ty: semantic,
                    },
                );
                parameters.push(format!("{ty} {local}"));
            } else {
                // C11 passes `->` and `<->` parameters by pointer. Reuse the
                // incoming pointer as the binding's place so stores to the
                // parameter are visible to the caller.
                scope.insert(
                    param.name.clone(),
                    Binding {
                        value: local.clone(),
                        ty: semantic,
                    },
                );
                parameters.push(format!("ptr {local}"));
            }
        }
        Ok((parameters, scope))
    }

    pub(crate) fn emit_function(&mut self, decl: &FunctionDecl, out: &mut String) -> Result<(), String> {
        self.current = BasicBlock::new("entry".to_string());
        if decl.name == "main" {
            self.current.line("call void @loi_init_streams()");
        }
        self.finished.clear();
        self.scopes.clear();
        self.loops.clear();
        self.loop_guard_bases.clear();
        self.guards.clear();
        self.current_return = self.declared_return(decl);
        let signature_return = self.signature_return(decl);
        let (parameters, scope) = self.emit_function_params(decl)?;
        self.scopes.push(scope);
        self.emit_block(&decl.body)?;
        if self.current.terminator.is_none() {
            let terminator = if signature_return == Ty::Void || signature_return == Ty::Never {
                "ret void".to_string()
            } else if decl.name == "main" {
                "ret i32 0".to_string()
            } else {
                format!(
                    "ret {} {}",
                    self.llvm_type(&signature_return)?,
                    self.zero_value(&signature_return)?
                )
            };
            self.current.terminate(terminator);
        }
        let name = self.function_name(decl);
        let llvm_ret = if signature_return == Ty::Never {
            "void".to_string()
        } else {
            self.llvm_type(&signature_return)?
        };
        // `with { inline: true }` is a best-effort hint. LLVM spells it
        // `inlinehint`; it never changes the ABI and stays valid for recursive
        // flows, unlike `alwaysinline`.
        let mut fn_attrs = String::new();
        match crate::attributes::inline_kind(&decl.attributes) {
            crate::attributes::InlineKind::Inline => fn_attrs.push_str(" alwaysinline"),
            crate::attributes::InlineKind::NoInline => fn_attrs.push_str(" noinline"),
            crate::attributes::InlineKind::None => {}
        }
        if crate::attributes::is_cold(&decl.attributes) {
            fn_attrs.push_str(" cold");
        }
        if decl.name != "main"
            && decl
                .with_attrs
                .as_ref()
                .and_then(|attrs| attrs.bool_attr("inline"))
                == Some(true)
        {
            fn_attrs.push_str(" inlinehint");
        }
        let cc_prefix = match crate::attributes::calling_convention(&decl.attributes) {
            Some(crate::attributes::Cc::Stdcall) => {
                let t = crate::attributes::active_cfg().target.clone();
                if matches!(t.arch.as_str(), "x86" | "i686" | "i386") { "x86_stdcallcc " } else { "" }
            }
            _ => "",
        };
        out.push_str(&format!(
            "define {cc_prefix}{} @{name}({}){fn_attrs} nounwind {{\n",
            llvm_ret,
            parameters.join(", ")
        ));
        for block in std::mem::take(&mut self.finished) {
            block.finish(out);
        }
        let last = std::mem::replace(&mut self.current, BasicBlock::new("entry".to_string()));
        last.finish(out);
        out.push_str("}\n\n");
        Ok(())
    }
}
