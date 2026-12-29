use super::*;

impl<'a> Emitter<'a> {
    // --------------------------------------------------------------
    // Statements
    // --------------------------------------------------------------

    pub(crate) fn emit_block(&mut self, block: &ast::Block) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        for statement in &block.statements {
            if self.current.terminator.is_some() {
                break;
            }
            self.emit_stmt(statement)?;
        }
        self.scopes.pop();
        Ok(())
    }

    pub(crate) fn emit_stmt(&mut self, statement: &Stmt) -> Result<(), String> {
        match &statement.kind {
            StmtKind::Let {
                name, ty, value, ..
            } => {
                let expected = match ty {
                    Some(ty) => Some(self.ast_type(ty)?),
                    None => None,
                };
                let Some(value) = value else {
                    let ty = expected.ok_or_else(|| {
                        "LLVM backend requires a type for every uninitialized binding".to_string()
                    })?;
                    let llvm = self.llvm_type(&ty)?;
                    let variable = self.fresh_local(name);
                    self.current.line(format!("{variable} = alloca {llvm}"));
                    self.current.line(format!(
                        "store {llvm} {}, ptr {variable}",
                        self.zero_value(&ty)?
                    ));
                    self.bind(name, variable, ty);
                    return Ok(());
                };
                let inferred = self.infer(value, expected.as_ref())?;
                let final_ty = expected.unwrap_or_else(|| inferred.clone());
                let code = self.gen_expr(value, Some(&final_ty))?;
                let code = self.coerce(&code, &inferred, &final_ty)?;
                let variable = self.fresh_local(name);
                let llvm = self.llvm_type(&final_ty)?;
                self.current.line(format!("{variable} = alloca {llvm}"));
                self.current
                    .line(format!("store {llvm} {code}, ptr {variable}"));
                self.bind(name, variable, final_ty);
            }
            StmtKind::Assign { target, op, value } => {
                // Writes to a slice `len` go through a runtime capacity check.
                // Keep the slice pointer so the checked setter can inspect its
                // internal `cap`; ordinary places still store directly.
                let slice_len_base = match &target.kind {
                    ExprKind::Member { base, field } if field == "len" => Some(base.as_ref()),
                    _ => None,
                };
                let is_slice_len = match slice_len_base {
                    Some(base) => matches!(self.infer(base, None)?, Ty::Slice(_)),
                    None => false,
                };
                let mut checked_slice_pointer = None;
                let (pointer, ty) = if is_slice_len {
                    let base = slice_len_base.expect("slice len has a base");
                    let (slice_pointer, _) = self.gen_place(base)?;
                    checked_slice_pointer = Some(slice_pointer.clone());
                    let len_pointer = self.fresh("%slice.len.ptr");
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{len_pointer} = getelementptr inbounds %LoiSlice, ptr {slice_pointer}, {sz} 0, i32 1"
                    ));
                    (len_pointer, self.size_ty())
                } else {
                    self.gen_place(target)?
                };
                let inferred = self.infer(value, Some(&ty))?;
                let mut code = self.gen_expr(value, Some(&ty))?;
                code = self.coerce(&code, &inferred, &ty)?;
                if *op != AssignOp::Assign {
                    let previous = self.load_raw(&pointer, &ty);
                    code =
                        self.binary_code(op_to_binary(*op), &previous, &code, &ty, statement.span)?;
                }
                if is_slice_len {
                    let slice_pointer = checked_slice_pointer.expect("slice len has a pointer");
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "call {sz} @loi_set_len(ptr {slice_pointer}, {sz} {code}, i64 {}, i64 {})",
                        statement.span.line, statement.span.column
                    ));
                } else {
                    self.current.line(format!(
                        "store {} {code}, ptr {}",
                        self.llvm_type(&ty)?,
                        pointer
                    ));
                }
            }
            StmtKind::Expr(expr) => {
                self.gen_expr(expr, None)?;
            }
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                let condition = self.gen_expr(condition, Some(&Ty::Bool))?;
                let then_label = self.fresh_label("then");
                let else_label = self.fresh_label("else");
                let end_label = self.fresh_label("end");
                self.current.terminate(format!(
                    "br i1 {condition}, label %{then_label}, label %{else_label}"
                ));
                self.push_block(then_label);
                self.emit_block(then_block)?;
                if self.current.terminator.is_none() {
                    self.current.terminate(format!("br label %{end_label}"));
                }

                self.push_block(else_label.clone());
                match else_branch {
                    Some(ElseBranch::Block(block)) => self.emit_block(block)?,
                    Some(ElseBranch::If(statement)) => self.emit_stmt(statement)?,
                    None => {}
                }
                if self.current.terminator.is_none() {
                    self.current.terminate(format!("br label %{end_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::While { condition, body } => {
                let cond_label = self.fresh_label("while.cond");
                let body_label = self.fresh_label("while.body");
                let end_label = self.fresh_label("while.end");
                self.current.terminate(format!("br label %{cond_label}"));
                self.push_block(cond_label.clone());
                let condition = self.gen_expr(condition, Some(&Ty::Bool))?;
                self.current.terminate(format!(
                    "br i1 {condition}, label %{body_label}, label %{end_label}"
                ));
                self.loops.push((cond_label.clone(), end_label.clone()));
                self.loop_guard_bases.push(self.guards.len());
                self.push_block(body_label);
                self.emit_block(body)?;
                self.loops.pop();
                self.loop_guard_bases.pop();
                if self.current.terminator.is_none() {
                    self.current.terminate(format!("br label %{cond_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::ForRange {
                variable,
                start,
                end,
                body,
            } => {
                let start_ty = self.infer(start, Some(&Ty::I32))?;
                let start_code = self.gen_expr(start, Some(&start_ty))?;
                let end_ty = self.infer(end, Some(&start_ty))?;
                let end_code = self.gen_expr(end, Some(&end_ty))?;
                let end_code = self.coerce(&end_code, &end_ty, &start_ty)?;
                let iterator = self.fresh_local(variable);
                let limit = self.fresh_local("limit");
                let llvm = self.llvm_type(&start_ty)?;
                self.current.line(format!("{iterator} = alloca {llvm}"));
                self.current.line(format!("{limit} = alloca {llvm}"));
                self.current
                    .line(format!("store {llvm} {start_code}, ptr {iterator}"));
                self.current
                    .line(format!("store {llvm} {end_code}, ptr {limit}"));
                let cond_label = self.fresh_label("for.cond");
                let body_label = self.fresh_label("for.body");
                let end_label = self.fresh_label("for.end");
                self.current.terminate(format!("br label %{cond_label}"));
                self.push_block(cond_label.clone());
                let index = self.load_raw(&iterator, &start_ty);
                let bound = self.load_raw(&limit, &start_ty);
                let comparison = self.fresh("%cmp");
                self.current
                    .line(format!("{comparison} = icmp slt {llvm} {index}, {bound}"));
                self.current.terminate(format!(
                    "br i1 {comparison}, label %{body_label}, label %{end_label}"
                ));
                self.loops.push((cond_label.clone(), end_label.clone()));
                self.loop_guard_bases.push(self.guards.len());
                self.push_block(body_label);
                self.scopes.push(HashMap::new());
                self.bind(variable, iterator.clone(), start_ty.clone());
                self.emit_block_contents(body)?;
                self.scopes.pop();
                self.loops.pop();
                self.loop_guard_bases.pop();
                if self.current.terminator.is_none() {
                    let next = self.fresh("%next");
                    self.current.line(format!("{next} = add {llvm} {index}, 1"));
                    self.current
                        .line(format!("store {llvm} {next}, ptr {iterator}"));
                    self.current.terminate(format!("br label %{cond_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::Return(value) => match value {
                Some(expr) => {
                    let return_ty = self.current_return.clone();
                    let inferred = self.infer(expr, Some(&return_ty))?;
                    let code = self.gen_expr(expr, Some(&return_ty))?;
                    let code = self.coerce(&code, &inferred, &return_ty)?;
                    self.emit_guard_releases(0)?;
                    self.current
                        .terminate(format!("ret {} {code}", self.llvm_type(&return_ty)?));
                }
                None => {
                    if self.current_return != Ty::Void {
                        return Err("LLVM backend requires a value in this return".to_string());
                    }
                    self.emit_guard_releases(0)?;
                    self.current.terminate("ret void".to_string());
                }
            },
            StmtKind::Continue => {
                let cond = self
                    .loops
                    .last()
                    .map(|(cond, _)| cond.clone())
                    .ok_or_else(|| "LLVM backend found 'continue' outside a loop".to_string())?;
                let base = self.loop_guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(base)?;
                self.current.terminate(format!("br label %{cond}"));
            }
            StmtKind::Break => {
                let end = self
                    .loops
                    .last()
                    .map(|(_, end)| end.clone())
                    .ok_or_else(|| "LLVM backend found 'break' outside a loop".to_string())?;
                let base = self.loop_guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(base)?;
                self.current.terminate(format!("br label %{end}"));
            }
            StmtKind::Unsafe(block) => {
                self.emit_block(block)?;
            }
            StmtKind::Region(block) => {
                self.emit_block(block)?;
            }
            StmtKind::Protect(block) => {
                let save = self.fresh("%arena.save");
                let cap_save = self.fresh("%cap.save");
                self.current
                    .line(format!("{save} = load ptr, ptr @loi_arena_ptr"));
                self.current.line({
                    let sz = self.size_llvm();
                    format!("{cap_save} = load {sz}, ptr @loi_cap_count")
                });
                self.emit_block(block)?;
                self.current
                    .line(format!("store ptr {save}, ptr @loi_arena_ptr"));
                self.current.line({
                    let sz = self.size_llvm();
                    format!("call void @loi_cap_restore({sz} {cap_save})")
                });
            }
            StmtKind::Guard {
                name,
                ty,
                value,
                body,
            } => {
                let expected = ty.as_ref().map(|ty| self.ast_type(ty)).transpose()?;
                let inferred = self.infer(value, expected.as_ref())?.concretize();
                let resolved = expected.unwrap_or_else(|| inferred.clone());
                let release = types::release_flow_name(&resolved).ok_or_else(|| {
                    format!("LLVM backend: type '{resolved}' has no guard release flow")
                })?;
                if !self.functions.contains_key(&release) {
                    return Err(format!(
                        "LLVM backend could not resolve guard release flow '{release}'"
                    ));
                }
                let code = self.gen_expr(value, Some(&resolved))?;
                let code = self.coerce(&code, &inferred, &resolved)?;
                let llvm = self.llvm_type(&resolved)?;
                let local = self.fresh_local(name);
                self.current.line(format!("{local} = alloca {llvm}"));
                self.current
                    .line(format!("store {llvm} {code}, ptr {local}"));
                self.scopes.push(HashMap::new());
                self.bind(name, local, resolved);
                self.guards.push(GuardCleanup {
                    name: name.clone(),
                    release,
                    span: statement.span,
                });
                self.emit_block_contents(body)?;
                let cleanup = self.guards.pop().expect("a guard pushes one cleanup");
                if self.current.terminator.is_none() {
                    self.emit_guard_release(&cleanup)?;
                }
                self.scopes.pop();
            }
            StmtKind::ForEach {
                index: index_binding,
                direction,
                variable,
                iterable,
                body,
            } => {
                let iterable_ty = self.infer(iterable, None)?.concretize();
                let Ty::Slice(element) = &iterable_ty else {
                    return Err("LLVM backend: 'for' over a non-slice requires a range".to_string());
                };
                let element = element.as_ref().clone();
                let iterable_code = self.gen_expr(iterable, Some(&iterable_ty))?;
                let slice = self.fresh_local("foreach.slice");
                let index = self.fresh_local("foreach.index");
                let length = self.fresh_local("foreach.len");
                let index_value = match index_binding {
                    Some(name) if name != "_" => Some(self.fresh_local("foreach.index_value")),
                    _ => None,
                };
                let slice_llvm = self.llvm_type(&iterable_ty)?;
                let element_llvm = self.llvm_type(&element)?;
                let element_size = self.element_size(&element)?;
                let index_llvm = self.llvm_type(&self.size_ty())?;
                self.current.line(format!("{slice} = alloca {slice_llvm}"));
                self.current.line(format!("{index} = alloca {index_llvm}"));
                self.current.line(format!("{length} = alloca {index_llvm}"));
                if let Some(value) = &index_value {
                    let value_llvm = self.llvm_type(&Ty::U64)?;
                    self.current.line(format!("{value} = alloca {value_llvm}"));
                }
                self.current
                    .line(format!("store {slice_llvm} {iterable_code}, ptr {slice}"));
                self.current
                    .line(format!("store {index_llvm} 0, ptr {index}"));
                let slice_value = self.load_raw(&slice, &iterable_ty);
                let bound = self.fresh("%foreach.bound");
                self.current
                    .line(format!("{bound} = extractvalue %LoiSlice {slice_value}, 1"));
                self.current
                    .line(format!("store {index_llvm} {bound}, ptr {length}"));

                let cond_label = self.fresh_label("foreach.cond");
                let body_label = self.fresh_label("foreach.body");
                let end_label = self.fresh_label("foreach.end");
                self.current.terminate(format!("br label %{cond_label}"));
                self.push_block(cond_label.clone());
                let at = self.load_raw(&index, &self.size_ty());
                let limit = self.load_raw(&length, &self.size_ty());
                let more = self.fresh("%foreach.more");
                self.current
                    .line(format!("{more} = icmp ult {index_llvm} {at}, {limit}"));
                self.current.terminate(format!(
                    "br i1 {more}, label %{body_label}, label %{end_label}"
                ));

                self.loops.push((cond_label.clone(), end_label.clone()));
                self.loop_guard_bases.push(self.guards.len());
                self.push_block(body_label);
                self.scopes.push(HashMap::new());
                if let Some(name) = &index_binding {
                    if name != "_" {
                        let local = index_value.as_ref().expect("a named index has an alloca");
                        let widened = self.coerce(&at, &self.size_ty(), &Ty::U64)?;
                        self.current
                            .line(format!("store i64 {widened}, ptr {local}"));
                        self.bind(name, local.clone(), Ty::U64);
                    }
                }
                if variable != "_" {
                    let pointer = self.fresh("%foreach.elem");
                    {
                        let sz = self.size_llvm();
                        self.current.line(format!(
                            "{pointer} = call ptr @loi_index(%LoiSlice {slice_value}, {sz} {at}, {sz} {element_size}, i64 {}, i64 {})",
                            statement.span.line,
                            statement.span.column
                        ));
                    }
                    if *direction == Direction::Inout {
                        self.bind(variable, pointer, element);
                    } else {
                        let value = self.fresh("%foreach.value");
                        let local = self.fresh_local(variable);
                        self.current
                            .line(format!("{value} = load {element_llvm}, ptr {pointer}"));
                        self.current
                            .line(format!("{local} = alloca {element_llvm}"));
                        self.current
                            .line(format!("store {element_llvm} {value}, ptr {local}"));
                        self.bind(variable, local, element);
                    }
                }
                self.emit_block_contents(body)?;
                self.scopes.pop();
                self.loops.pop();
                self.loop_guard_bases.pop();
                if self.current.terminator.is_none() {
                    let next = self.fresh("%foreach.next");
                    let next_index = self.load_raw(&index, &self.size_ty());
                    self.current
                        .line(format!("{next} = add {index_llvm} {next_index}, 1"));
                    self.current
                        .line(format!("store {index_llvm} {next}, ptr {index}"));
                    self.current.terminate(format!("br label %{cond_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::Splice(_) => {
                return Err("splice must be expanded before LLVM emission".to_string());
            }
        }
        Ok(())
    }

    /// Emit the statements of an already-scoped block.
    pub(crate) fn emit_block_contents(&mut self, block: &ast::Block) -> Result<(), String> {
        for statement in &block.statements {
            if self.current.terminator.is_some() {
                break;
            }
            self.emit_stmt(statement)?;
        }
        Ok(())
    }

}
