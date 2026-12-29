use super::*;

impl<'a> Emitter<'a> {
    pub(crate) fn string_constant(&mut self, text: &str) -> String {
        if let Some(name) = self.string_index.get(text) {
            return name.clone();
        }
        let name = format!("@.str{}", self.strings.len());
        let literal = format!("[{} x i8] c\"{}\"", text.len() + 1, escape(text));
        self.strings.push((name.clone(), literal));
        self.string_index.insert(text.to_string(), name.clone());
        name
    }

    pub(crate) fn gep_string(&mut self, text: &str) -> String {
        self.string_constant(text);
        let length = text.len() + 1;
        let name = self
            .string_index
            .get(text)
            .expect("string was just interned")
            .clone();
        let ptr = self.fresh("%fmt");
        self.current.line(format!(
            "{ptr} = getelementptr inbounds [{length} x i8], ptr {name}, i64 0, i64 0"
        ));
        ptr
    }

    pub(crate) fn bind(&mut self, name: &str, value: String, ty: Ty) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), Binding { value, ty });
        }
    }

    pub(crate) fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    /// Address of an assignable place. Slices are passed as `{ ptr, i64 }`
    /// values, so an index assignment needs a checked element pointer first.
    pub(crate) fn gen_place(&mut self, expr: &Expr) -> Result<(String, Ty), String> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup(name) {
                    return Ok((binding.value, binding.ty));
                }
                if self.globals.contains_key(name) {
                    let ty = self.global_type(name)?;
                    return Ok((format!("@loi_g_{name}"), ty));
                }
                Err(format!("LLVM backend could not resolve binding '{name}'"))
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
                        let pointer = self.fresh("%place.ptr");
                        {
                            let sz = self.size_llvm();
                            self.current.line(format!(
                                "{pointer} = call ptr @loi_index(%LoiSlice {base_code}, {sz} {index_code}, {sz} {element_size}, i64 {}, i64 {})",
                                expr.span.line, expr.span.column
                            ));
                        }
                        Ok((pointer, element.as_ref().clone()))
                    }
                    Ty::Array(element, size) => {
                        let (base_ptr, _) = self.gen_place(base)?;
                        let inferred = self.infer(index, Some(&self.size_ty()))?;
                        let index_code = self.gen_expr(index, Some(&self.size_ty()))?;
                        let index_code = self.coerce(&index_code, &inferred, &self.size_ty())?;
                        let sz = self.size_llvm();
                        let out_of_bounds = self.fresh("%array.oob");
                        self.current.line(format!(
                            "{out_of_bounds} = icmp uge {sz} {index_code}, {size}"
                        ));
                        self.checked_fail(&out_of_bounds, "array index out of bounds", expr.span);
                        let pointer = self.fresh("%place.ptr");
                        let llvm = self.llvm_type(&base_ty)?;
                        self.current.line(format!(
                            "{pointer} = getelementptr {llvm}, ptr {base_ptr}, i64 0, {sz} {index_code}"
                        ));
                        Ok((pointer, element.as_ref().clone()))
                    }
                    other => Err(format!(
                        "LLVM backend: indexing requires a slice or array, found '{other}'"
                    )),
                }
            }
            ExprKind::Member { base, field } => {
                let base_ty = self.infer(base, None)?.concretize();
                let Ty::Named(name) = &base_ty else {
                    return Err("LLVM backend: field assignment requires a shape".to_string());
                };
                let (index, ty) = self.shape_field(name, field)?;
                // Any assignable place works here: a binding is an alloca,
                // while an indexed slice element already resolves to a checked
                // element pointer. Chained fields only need another GEP.
                let (base_pointer, _) = self.gen_place(base)?;
                let pointer = self.fresh("%field.ptr");
                self.current.line(format!(
                    "{pointer} = getelementptr {}, ptr {base_pointer}, i32 0, i32 {index}",
                    llvm_type_name(name)
                ));
                Ok((pointer, ty))
            }
            ExprKind::Call { callee, args, .. } if matches!(&callee.kind, ExprKind::Ident(name) if name == "deref") =>
            {
                let [arg] = args.as_slice() else {
                    return Err("LLVM backend: 'deref' requires exactly one argument".to_string());
                };
                let pointer_ty = self.infer(&arg.value, None)?;
                let Ty::Ptr(inner) = pointer_ty else {
                    return Err(format!(
                        "LLVM backend: 'deref' expects a pointer, found {pointer_ty}"
                    ));
                };
                let pointer = self.gen_expr(&arg.value, Some(&Ty::Ptr(inner.clone())))?;
                Ok((pointer, *inner))
            }
            _ => Err(
                "LLVM backend only supports assignment to a binding, slice element or shape field"
                    .to_string(),
            ),
        }
    }

    pub(crate) fn load_binding(&mut self, binding: &Binding) -> String {
        let pointer = binding.value.clone();
        self.load_raw(&pointer, &binding.ty)
    }

    /// Call the conventional `<shape>_release` flow through the same inout ABI
    /// used by explicit calls, so a guard observes writes to its resource.
    pub(crate) fn emit_guard_release(&mut self, cleanup: &GuardCleanup) -> Result<(), String> {
        if !self.functions.contains_key(&cleanup.release) {
            return Err(format!(
                "LLVM backend could not resolve guard release flow '{}'",
                cleanup.release
            ));
        }
        let call = Expr::new(
            ExprKind::Call {
                callee: Box::new(Expr::new(
                    ExprKind::Ident(cleanup.release.clone()),
                    cleanup.span,
                )),
                type_args: Vec::new(),
                args: vec![CallArg {
                    direction: Direction::Inout,
                    value: Expr::new(ExprKind::Ident(cleanup.name.clone()), cleanup.span),
                }],
            },
            cleanup.span,
        );
        self.gen_expr(&call, None)?;
        Ok(())
    }

    /// Unwind active guards in LIFO order. Returns release every guard; loops
    /// pass the guard depth at loop entry so `break`/`continue` only unwind
    /// guards opened inside that loop.
    pub(crate) fn emit_guard_releases(&mut self, from: usize) -> Result<(), String> {
        let active = self.guards[from..].to_vec();
        for cleanup in active.iter().rev() {
            self.emit_guard_release(cleanup)?;
        }
        Ok(())
    }

    /// Resolve a standard `FILE*` stream through `@loi_stream` (globals on
    /// POSIX, `__acrt_iob_func` on Windows).
    pub(crate) fn load_stream(&mut self, global: &str) -> String {
        let index = match global {
            "@stdin" => 0,
            "@stdout" => 1,
            "@stderr" => 2,
            other => return other.to_string(),
        };
        let stream = self.fresh("%stream");
        self.current
            .line(format!("{stream} = call ptr @loi_stream(i32 {index})"));
        stream
    }

    pub(crate) fn load_raw(&mut self, pointer: &str, ty: &Ty) -> String {
        let result = self.fresh("%load");
        let value = self.llvm_type(ty).unwrap_or_else(|_| "i32".to_string());
        self.current
            .line(format!("{result} = load {value}, ptr {pointer}"));
        result
    }

    /// Slice lengths are pointer-sized in the IR, while the Loi surface type of
    /// `len(x)` / `x.len` is `u64`. Widen on 32-bit targets.
    pub(crate) fn widen_size_to_u64(&mut self, value: &str) -> String {
        if self.size_llvm() == "i32" {
            let widened = self.fresh("%len64");
            self.current
                .line(format!("{widened} = zext i32 {value} to i64"));
            widened
        } else {
            value.to_string()
        }
    }

    pub(crate) fn push_block(&mut self, label: String) {
        let finished = std::mem::replace(&mut self.current, BasicBlock::new(label));
        self.finished.push(finished);
    }

    /// Branch to a trap block when `condition` holds, then continue in a fresh
    /// block. The trap uses the same diagnostic text and source position as the
    /// C11 runtime so both backends report arithmetic failures identically.
    pub(crate) fn checked_fail(&mut self, condition: &str, message: &str, span: Span) {
        let fail_label = self.fresh_label("arith.fail");
        let cont_label = self.fresh_label("arith.cont");
        self.current.terminate(format!(
            "br i1 {condition}, label %{fail_label}, label %{cont_label}"
        ));
        self.push_block(fail_label);
        let text = self.gep_string(message);
        self.current.line(format!(
            "call void @loi_runtime_fail(ptr {text}, i64 {}, i64 {})",
            span.line, span.column
        ));
        self.current.terminate("unreachable".to_string());
        self.push_block(cont_label);
    }

    pub(crate) fn fresh(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{}{}", prefix, self.counter)
    }

    pub(crate) fn fresh_local(&mut self, name: &str) -> String {
        self.counter += 1;
        format!("%{}.{}", sanitize(name), self.counter)
    }

    pub(crate) fn fresh_label(&mut self, name: &str) -> String {
        self.counter += 1;
        format!("{}.{}", name, self.counter)
    }

}
