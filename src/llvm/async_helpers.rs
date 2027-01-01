use super::*;

impl<'a> Emitter<'a> {
    /// Whether the module declares an async flow. LLVM needs task runtime
    /// declarations and per-flow argument types only in that case.
    pub(crate) fn uses_async(&self) -> bool {
        self.functions.values().any(|decl| decl.async_)
    }

    /// pthread_t is pointer-sized on Linux and Windows (MinGW winpthreads), and
    /// a pointer on Apple platforms. wasm32 is rejected in validation.
    pub(crate) fn pthread_t_llvm_ty(&self) -> &'static str {
        let apple = self
            .target
            .triple()
            .is_some_and(|triple| triple.contains("apple") || triple.contains("darwin"))
            || (self.target.is_native() && cfg!(target_os = "macos"));
        if apple {
            "ptr"
        } else {
            self.size_llvm()
        }
    }

    pub(crate) fn async_helper_base(name: &str) -> String {
        format!("loi_async_{}", sanitize(name))
    }

    pub(crate) fn async_args_type(name: &str) -> String {
        format!("%loi_async_{}_args", sanitize(name))
    }

    fn async_param_layout(&self, decl: &FunctionDecl) -> Result<Vec<String>, String> {
        decl.params
            .iter()
            .map(|param| {
                if param.direction == Direction::In {
                    let ty = self.param_ty(param)?;
                    self.llvm_type(&ty)
                } else {
                    Ok("ptr".to_string())
                }
            })
            .collect()
    }

    pub(crate) fn emit_async_type_definitions(&self) -> Result<String, String> {
        if !self.uses_async() {
            return Ok(String::new());
        }
        let mut out = format!("%LoiTask = type {{ {}, ptr }}\n", self.pthread_t_llvm_ty());
        for item in &self.program.items {
            let Item::Function(decl) = item else {
                continue;
            };
            if !decl.async_ || decl.external {
                continue;
            }
            let mut fields = vec!["%LoiTask".to_string()];
            fields.extend(self.async_param_layout(decl)?);
            out.push_str(&format!(
                "{} = type {{ {} }}\n",
                Self::async_args_type(&decl.name),
                fields.join(", ")
            ));
        }
        out.push('\n');
        Ok(out)
    }

    pub(crate) fn emit_async_helpers(&mut self) -> Result<String, String> {
        if !self.uses_async() {
            return Ok(String::new());
        }
        let declarations = self
            .program
            .items
            .iter()
            .filter_map(|item| match item {
                Item::Function(decl) if decl.async_ && !decl.external => Some(decl.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let oom_text = "out of memory";
        let fail_text = "failed to start async flow";
        let oom = self.string_constant(oom_text);
        let start_fail = self.string_constant(fail_text);
        let messages = (
            self.string_pointer_text(&oom, oom_text, "oom.msg"),
            self.string_pointer_text(&start_fail, fail_text, "fail.msg"),
        );
        let mut out = String::new();
        for decl in &declarations {
            let param_types = self.async_param_layout(decl)?;
            out.push_str(&self.async_entry_definition(decl, &param_types, &messages.0)?);
            out.push_str(&self.async_spawn_definition(
                decl,
                &param_types,
                &messages.0,
                &messages.1,
            )?);
            out.push('\n');
        }
        Ok(out)
    }

    fn string_pointer_text(&self, name: &str, text: &str, variable: &str) -> String {
        format!(
            "%{variable} = getelementptr inbounds [{} x i8], ptr {name}, i64 0, i64 0",
            text.len() + 1
        )
    }

    fn async_entry_definition(
        &self,
        decl: &FunctionDecl,
        param_types: &[String],
        oom: &str,
    ) -> Result<String, String> {
        let base = Self::async_helper_base(&decl.name);
        let args_ty = Self::async_args_type(&decl.name);
        let sz = self.size_llvm();
        let ret_llvm = self.llvm_type(&self.declared_return(decl))?;
        let flow_fn = self.function_name(decl);
        let (ret_size, _) = self.value_layout(&self.declared_return(decl), &mut Vec::new())?;
        let mut out = format!("define internal ptr @{base}_entry(ptr %raw) {{\nentry:\n");
        let mut call_args = Vec::new();
        for (index, ty) in param_types.iter().enumerate() {
            out.push_str(&format!(
                "  %p{index} = getelementptr {args_ty}, ptr %raw, i32 0, i32 {}\n",
                index + 1
            ));
            out.push_str(&format!("  %v{index} = load {ty}, ptr %p{index}\n"));
            call_args.push(format!("{ty} %v{index}"));
        }
        out.push_str(&format!(
            "  %res = call {ret_llvm} @{flow_fn}({})\n",
            call_args.join(", ")
        ));
        out.push_str(&format!("  %slot = call ptr @calloc({sz} 1, {sz} {ret_size})\n"));
        out.push_str("  %missing = icmp eq ptr %slot, null\n");
        out.push_str("  br i1 %missing, label %oom, label %store\noom:\n");
        out.push_str(&format!("  {oom}\n"));
        out.push_str("  call void @loi_runtime_fail(ptr %oom.msg, i64 0, i64 0)\n");
        out.push_str("  unreachable\nstore:\n");
        out.push_str(&format!("  store {ret_llvm} %res, ptr %slot\n"));
        out.push_str(&format!(
            "  %result.field = getelementptr {args_ty}, ptr %raw, i32 0, i32 0, i32 1\n"
        ));
        out.push_str("  store ptr %slot, ptr %result.field\n  ret ptr null\n}\n");
        Ok(out)
    }

    fn async_spawn_definition(
        &self,
        decl: &FunctionDecl,
        param_types: &[String],
        oom: &str,
        start_fail: &str,
    ) -> Result<String, String> {
        let base = Self::async_helper_base(&decl.name);
        let args_ty = Self::async_args_type(&decl.name);
        let sz = self.size_llvm();
        let args = param_types
            .iter()
            .enumerate()
            .map(|(index, ty)| format!("{ty} %arg{index}"))
            .collect::<Vec<_>>()
            .join(", ");
        let mut out = format!("define internal ptr @{base}_spawn({args}) {{\nentry:\n");
        out.push_str(&format!(
            "  %args.size.ptr = getelementptr {args_ty}, ptr null, i32 1\n"
        ));
        out.push_str(&format!("  %args.size = ptrtoint ptr %args.size.ptr to {sz}\n"));
        out.push_str(&format!("  %args = call ptr @calloc({sz} 1, {sz} %args.size)\n"));
        out.push_str("  %missing = icmp eq ptr %args, null\n");
        out.push_str("  br i1 %missing, label %oom, label %start\noom:\n");
        out.push_str(&format!("  {oom}\n"));
        out.push_str("  call void @loi_runtime_fail(ptr %oom.msg, i64 0, i64 0)\n");
        out.push_str("  unreachable\nstart:\n");
        for (index, ty) in param_types.iter().enumerate() {
            out.push_str(&format!(
                "  %p{index} = getelementptr {args_ty}, ptr %args, i32 0, i32 {}\n",
                index + 1
            ));
            out.push_str(&format!("  store {ty} %arg{index}, ptr %p{index}\n"));
        }
        out.push_str(&format!(
            "  %status = call i32 @pthread_create(ptr %args, ptr null, ptr @{base}_entry, ptr %args)\n"
        ));
        out.push_str("  %failed = icmp ne i32 %status, 0\n");
        out.push_str("  br i1 %failed, label %fail, label %ok\nfail:\n");
        out.push_str(&format!("  {start_fail}\n"));
        out.push_str("  call void @loi_runtime_fail(ptr %fail.msg, i64 0, i64 0)\n");
        out.push_str("  unreachable\nok:\n  ret ptr %args\n}\n");
        Ok(out)
    }

    pub(crate) fn gen_await(&mut self, inner: &Expr, expr: &Expr) -> Result<String, String> {
        let inner_ty = self.infer(inner, None)?;
        let Ty::Task(result) = inner_ty else {
            return Err(format!(
                "LLVM backend: await expects a Task, found '{inner_ty}'"
            ));
        };
        let task = self.gen_expr(inner, Some(&Ty::Task(result.clone())))?;
        let pty = self.pthread_t_llvm_ty();
        let thread_ptr = self.fresh("%await.thread.ptr");
        self.current.line(format!(
            "{thread_ptr} = getelementptr %LoiTask, ptr {task}, i32 0, i32 0"
        ));
        let thread = self.fresh("%await.thread");
        self.current
            .line(format!("{thread} = load {pty}, ptr {thread_ptr}"));
        let status = self.fresh("%await.status");
        self.current.line(format!(
            "{status} = call i32 @pthread_join({pty} {thread}, ptr null)"
        ));
        let result_field = self.fresh("%await.result.ptr");
        self.current.line(format!(
            "{result_field} = getelementptr %LoiTask, ptr {task}, i32 0, i32 1"
        ));
        let result_ptr = self.fresh("%await.result");
        self.current
            .line(format!("{result_ptr} = load ptr, ptr {result_field}"));
        let missing = self.fresh("%await.missing");
        self.current
            .line(format!("{missing} = icmp eq ptr {result_ptr}, null"));
        self.checked_fail(&missing, "async task has no result", expr.span);
        let value = self.fresh("%await.value");
        let llvm_ret = self.llvm_type(&result)?;
        self.current
            .line(format!("{value} = load {llvm_ret}, ptr {result_ptr}"));
        self.current
            .line(format!("call void @free(ptr {result_ptr})"));
        self.current.line(format!("call void @free(ptr {task})"));
        Ok(value)
    }
}
