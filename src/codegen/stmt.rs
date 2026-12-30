use super::*;

impl<'a> Generator<'a> {
    pub(crate) fn gen_stmt(&mut self, statement: &Stmt) {
        match &statement.kind {
            StmtKind::Let { name, ty, value, .. } => self.gen_let_stmt(name, ty, value),
            StmtKind::Assign { target, op, value } => self.gen_assign_stmt(statement.span, target, op, value),
            StmtKind::Expr(expr) => {
                if let ExprKind::Alloc {
                    target,
                    element_type,
                    count,
                } = &expr.kind
                {
                    self.gen_alloc(expr.span, target, element_type, count);
                } else {
                    let value = self.gen_expr(expr);
                    self.emit(format!("(void)({value});"));
                }
            }
            StmtKind::If { condition, then_block, else_branch } => self.gen_if_stmt(condition, then_block, else_branch),
            StmtKind::While { condition, body } => self.gen_while_stmt(condition, body),
            StmtKind::ForRange { variable, start, end, body } => self.gen_for_range_stmt(variable, start, end, body),
            StmtKind::ForEach { index, direction, variable, iterable, body } => self.gen_for_each_stmt(index, direction, variable, iterable, body),
            StmtKind::Guard { name, ty, value, body } => self.gen_guard_stmt(name, ty, value, body),
            StmtKind::Protect(block) => {
                self.scopes.push(HashMap::new());
                self.emit_open("");
                let arena_save = self.fresh("arena");
                let cap_save = self.fresh("cap_save");
                self.emit(format!("size_t {arena_save} = loi_arena_top;"));
                self.emit(format!("size_t {cap_save} = loi_cap_count;"));
                self.protect_saves.push(ProtectSave {
                    arena: arena_save.clone(),
                    cap: cap_save.clone(),
                });
                for statement in &block.statements {
                    self.gen_stmt(statement);
                }
                self.protect_saves.pop();
                self.emit(format!("loi_arena_top = {arena_save};"));
                self.emit(format!("loi_cap_restore({cap_save});"));
                self.emit_close();
                self.scopes.pop();
            }
            StmtKind::Region(block) => {
                // Region-based memory: allocations are not restored at the
                // closing brace; they live until the enclosing function returns.
                self.scopes.push(HashMap::new());
                self.emit_open("");
                for statement in &block.statements {
                    self.gen_stmt(statement);
                }
                self.emit_close();
                self.scopes.pop();
            }
            StmtKind::Unsafe(block) => {
                self.scopes.push(HashMap::new());
                self.emit_open("");
                for statement in &block.statements {
                    self.gen_stmt(statement);
                }
                self.emit_close();
                self.scopes.pop();
            }
            StmtKind::Return(value) => self.gen_return_stmt(value),
            StmtKind::Continue => {
                let base = self.loop_bases.last().copied().unwrap_or(0);
                let guard_base = self.guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(guard_base);
                self.restore_protects(base);
                self.emit("continue;");
            }
            StmtKind::Break => {
                let base = self.loop_bases.last().copied().unwrap_or(0);
                let guard_base = self.guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(guard_base);
                self.restore_protects(base);
                self.emit("break;");
            }
            StmtKind::Splice(_) => unreachable!("splice must be expanded before codegen"),
        }
    }

    fn gen_let_stmt(&mut self, name: &String, ty: &Option<Type>, value: &Option<Expr>) {
            let declared = ty.as_ref().map(|ty| self.resolve_type(ty));
            let value_ty = value.as_ref().map(|value| self.ty_of(value));
            let resolved = match (declared, value_ty) {
                (Some(declared), _) => declared,
                (None, Some(value_ty)) => value_ty.concretize(),
                (None, None) => Ty::Error,
            };
            let initializer = value
                .as_ref()
                .map(|value| self.gen_coerced_expr(value, &resolved));
            let c_type = self.c_type(&resolved);
            let c_name = self.c_local(name);
            match initializer {
                Some(value) => self.emit(format!("{c_type} {c_name} = {value};")),
                None => self.emit(format!("{c_type} {c_name};")),
            }
            self.declare_var(name, resolved, Repr::Value);
    }

    fn gen_assign_stmt(&mut self, span: Span, target: &Expr, op: &AssignOp, value: &Expr) {
            let target_ty = self.ty_of(target);
            // A slice's `len` is a writable field, but the raw store must
            // go through a runtime capacity check. Keep the base place so
            // the checked setter can receive its address.
            let slice_len_base = match &target.kind {
                ExprKind::Member { base, field }
                    if field == "len" && matches!(self.ty_of(base), Ty::Slice(_)) =>
                {
                    Some(base.as_ref())
                }
                _ => None,
            };
            let place_expr = slice_len_base.unwrap_or(target);
            let (target_steps, base_place) = self.gen_place(place_expr);
            let len_place = if slice_len_base.is_some() {
                format!("{base_place}.len")
            } else {
                base_place.clone()
            };
            for step in target_steps {
                self.emit(format!("{step};"));
            }
            let (value_steps, value) = self.ordered_expr(value, Some(&target_ty), false);

            // A compound assignment reads its left operand. Snapshot that
            // value before an effectful right operand can change it.
            let mut lhs_expr = len_place.clone();
            if !matches!(op, AssignOp::Assign)
                && !value_steps.is_empty()
                && !matches!(target_ty, Ty::Void | Ty::Error)
            {
                let lhs_temp = self.declare_temp(&target_ty, "lhs");
                self.emit(format!("{lhs_temp} = {len_place};"));
                lhs_expr = lhs_temp;
            }
            for step in value_steps {
                self.emit(format!("{step};"));
            }

            if matches!(op, AssignOp::Assign) {
                if slice_len_base.is_some() {
                    self.emit(format!(
                        "loi_set_len(&{base_place}, {value}, {}, {});",
                        span.line, span.column
                    ));
                } else {
                    self.emit(format!("{len_place} = {value};"));
                }
            } else {
            let result_ty = target_ty.concretize();
            let call = self.gen_compound_value(span, op, &lhs_expr, &value, result_ty.clone());
                if slice_len_base.is_some() {
                    self.emit(format!(
                        "loi_set_len(&{base_place}, {call}, {}, {});",
                        span.line, span.column
                    ));
                } else {
                    self.emit(format!("{len_place} = {call};"));
                }
            }
    }

    fn gen_for_range_stmt(&mut self, variable: &String, start: &Expr, end: &Expr, body: &Block) {
            let start_ty = self.ty_of(start);
            let end_ty = self.ty_of(end);
            let loop_ty = types::common_numeric(&start_ty, &end_ty)
                .filter(Ty::is_integer)
                .map(|ty| ty.concretize())
                .unwrap_or(Ty::I64);
            // `int64_t` covers every integer width except u64 values above
            // i64::MAX, which need an unsigned induction variable.
            let index_c = if loop_ty == Ty::U64 {
                "uint64_t"
            } else {
                "int64_t"
            };
            let open = "{";
            let close = "}";
            self.emit_open("");
            // Evaluate `start` before `end`. A pure start stays inline in
            // the loop header; only an effectful start needs a snapshot.
            let (start_steps, start_value) = self.ordered_expr(start, None, false);
            for step in start_steps {
                self.emit(format!("{step};"));
            }
            let end = self.gen_expr(end);
            let end_temp = self.fresh("end");
            self.emit(format!("{index_c} {end_temp} = ({index_c})({end});"));

            let c_var = if variable.as_str() == "_" {
                self.fresh("index")
            } else {
                self.c_local(variable)
            };
            self.emit(format!(
                "for ({index_c} {c_var} = ({index_c})({start_value}); {c_var} < {end_temp}; {c_var}++) {open}"
            ));
            self.depth += 1;
            self.scopes.push(HashMap::new());
            if variable.as_str() != "_" {
                self.declare_var(variable, loop_ty, Repr::Value);
            }
            self.loop_bases.push(self.protect_saves.len());
            self.guard_bases.push(self.guard_cleanups.len());
            for statement in &body.statements {
                self.gen_stmt(statement);
            }
            self.loop_bases.pop();
            self.guard_bases.pop();
            self.scopes.pop();
            self.depth -= 1;
            self.emit("}");
            self.emit_close();
    }

    fn gen_for_each_stmt(&mut self, index: &Option<String>, direction: &Direction, variable: &String, iterable: &Expr, body: &Block) {
            let iterable_ty = self.ty_of(iterable);
            let element_ty = match iterable_ty {
                Ty::Slice(element) => *element,
                _ => Ty::Error,
            };
            let iterable = self.gen_expr(iterable);
            let slice_temp = self.fresh("slice");
            let index_temp = match index {
                Some(name) if name != "_" => self.c_local(name),
                _ => self.fresh("index"),
            };
            let element_c = self.c_type(&element_ty);

            let open = "{";
            let close = "}";
            self.emit_open("");
            self.emit(format!("LoiSlice {slice_temp} = {iterable};"));
            self.emit(format!(
                "for (uint64_t {index_temp} = 0; {index_temp} < {slice_temp}.len; {index_temp}++) {open}"
            ));
            self.depth += 1;
            self.scopes.push(HashMap::new());
            if let Some(name) = index {
                if name != "_" {
                    self.declare_var(name, Ty::U64, Repr::Value);
                }
            }
            self.gen_for_each_var(variable, direction, element_ty.clone(), &element_c, &slice_temp, &index_temp);
            self.gen_loop_body(body, close);
    }

    fn gen_guard_stmt(&mut self, name: &String, ty: &Option<Type>, value: &Expr, body: &Block) {
            let declared = ty.as_ref().map(|ty| self.resolve_type(ty));
            let value_ty = self.ty_of(value);
            let resolved = declared.unwrap_or_else(|| value_ty.concretize());
            let release = types::release_flow_name(&resolved).unwrap_or_default();
            let initializer = self.gen_coerced_expr(value, &resolved);
            let c_type = self.c_type(&resolved);
            let c_name = self.c_local(name);

            // A nested C block scopes the guard local exactly as the source
            // guard scopes its binding.
            self.scopes.push(HashMap::new());
            self.emit_open("");
            self.emit(format!("{c_type} {c_name} = {initializer};"));
            self.declare_var(name, resolved, Repr::Value);
            self.guard_cleanups.push(GuardCleanup {
                name: name.clone(),
                release,
            });
            for statement in &body.statements {
                self.gen_stmt(statement);
            }
            let cleanup = self
                .guard_cleanups
                .pop()
                .expect("a guard pushes one cleanup");
            self.emit(format!(
                "{}(&({}));",
                self.c_func(&cleanup.release),
                self.c_local(&cleanup.name)
            ));
            self.emit_close();
            self.scopes.pop();
    }

    fn gen_return_stmt(&mut self, value: &Option<Expr>) {
            let expected = self.function_return_ty(&self.current_function);
            let value_ty = value.as_ref().map(|value| {
                if matches!(expected, Ty::CStr) {
                    expected.clone()
                } else {
                    self.ty_of(value)
                }
            });
            let value = value
                .as_ref()
                .map(|value| self.gen_coerced_expr(value, &expected));
            match value {
                Some(value) => {
                    let temp = self.fresh("ret");
                    let temp_ty = value_ty.unwrap_or(Ty::Error).concretize();
                    self.emit(format!("{} {temp} = {value};", self.c_type(&temp_ty)));
                    self.emit_guard_releases(0);
                    self.restore_protects(0);
                    self.emit(format!("return {temp};"));
                }
                None => {
                    self.emit_guard_releases(0);
                    self.restore_protects(0);
                    if self.current_function == "main" {
                        self.emit("return 0;");
                    } else {
                        self.emit("return;");
                    }
                }
            }
    }

    fn gen_if_stmt(&mut self, condition: &Expr, then_block: &Block, else_branch: &Option<ElseBranch>) {
        let condition = self.gen_expr(condition);
        self.emit(format!("if ({condition})"));
        self.gen_block(then_block);
        if let Some(else_branch) = else_branch {
            match else_branch {
                ElseBranch::Block(block) => {
                    self.emit("else");
                    self.gen_block(block);
                }
                ElseBranch::If(inner) => {
                    // A nested `if` may declare sequencing temporaries
                    // for its condition, so it needs an `else` block.
                    self.emit("else {");
                    self.depth += 1;
                    self.gen_stmt(inner);
                    self.depth -= 1;
                    self.emit("}");
                }
            }
        }
    }

    fn gen_while_stmt(&mut self, condition: &Expr, body: &Block) {
        let condition = self.gen_expr(condition);
        self.emit(format!("while ({condition})"));
        self.loop_bases.push(self.protect_saves.len());
        self.guard_bases.push(self.guard_cleanups.len());
        self.gen_block(body);
        self.loop_bases.pop();
        self.guard_bases.pop();
    }

    fn gen_compound_value(&mut self, span: Span, op: &AssignOp, lhs_expr: &str, value: &str, result_ty: Ty) -> String {
    match op {
        AssignOp::Add
        | AssignOp::Sub
        | AssignOp::Mul
        | AssignOp::Div
        | AssignOp::Mod => {
            let (helper, operator) = match op {
                AssignOp::Add => ("add", "+"),
                AssignOp::Sub => ("sub", "-"),
                AssignOp::Mul => ("mul", "*"),
                AssignOp::Div => ("div", "/"),
                AssignOp::Mod => ("rem", "%"),
                _ => unreachable!(),
            };
            match integer_suffix(&result_ty) {
                Some(suffix)
                    if matches!(op, AssignOp::Div | AssignOp::Mod)
                        || (is_signed_integer(&result_ty)
                            && self.checked_arithmetic) =>
                {
                    format!(
                        "loi_{helper}_{suffix}({lhs_expr}, {value}, {}, {})",
                        span.line, span.column
                    )
                }
                Some(_) => {
                    let c_type = self.c_type(&result_ty);
                    if is_signed_integer(&result_ty) {
                        let unsigned_type = match &result_ty {
                            Ty::I8 => "uint8_t",
                            Ty::I16 => "uint16_t",
                            Ty::I32 => "uint32_t",
                            Ty::I64 => "uint64_t",
                            _ => "uint64_t",
                        };
                        format!(
                            "(({c_type})((({unsigned_type})({lhs_expr})) {operator} (({unsigned_type})({value}))))"
                        )
                    } else {
                        format!("(({c_type})(({lhs_expr}) {operator} ({value})))")
                    }
                }
                None => format!("({lhs_expr} {operator} {value})"),
            }
        }
        AssignOp::Shl | AssignOp::Shr => {
            let helper = if matches!(op, AssignOp::Shl) {
                "shl"
            } else {
                "shr"
            };
            match integer_suffix(&result_ty) {
                Some(suffix) => format!(
                    "loi_{helper}_{suffix}({lhs_expr}, {value}, {}, {})",
                    span.line, span.column
                ),
                None => format!("({lhs_expr} {helper} {value})"),
            }
        }
        AssignOp::BitAnd | AssignOp::BitOr | AssignOp::BitXor => {
            let operator = match op {
                AssignOp::BitAnd => "&",
                AssignOp::BitOr => "|",
                AssignOp::BitXor => "^",
                _ => unreachable!(),
            };
            let c_type = self.c_type(&result_ty);
            format!("(({c_type})(({lhs_expr}) {operator} ({value})))")
        }
        AssignOp::Assign => unreachable!(),
    }
    }

    fn gen_for_each_var(&mut self, variable: &String, direction: &Direction, element_ty: Ty, element_c: &str, slice_temp: &str, index_temp: &str) {
if variable.as_str() != "_" {
    let c_var = self.c_local(variable);
    if *direction == Direction::Inout {
        self.emit(format!(
            "{element_c}* {c_var} = &((({element_c}*){slice_temp}.data)[{index_temp}]);"
        ));
        self.declare_var(variable, element_ty, Repr::Pointer);
    } else {
        self.emit(format!(
            "{element_c} {c_var} = (({element_c}*){slice_temp}.data)[{index_temp}];"
        ));
        self.declare_var(variable, element_ty, Repr::Value);
    }
}
    }

    fn gen_loop_body(&mut self, body: &Block, close: &str) {
self.loop_bases.push(self.protect_saves.len());
self.guard_bases.push(self.guard_cleanups.len());
for statement in &body.statements {
    self.gen_stmt(statement);
}
self.loop_bases.pop();
self.guard_bases.pop();
self.scopes.pop();
self.depth -= 1;
self.emit(close);
self.emit_close();
    }

}

pub(crate) fn gen_stmt(builder: &mut IrBuilder, stmt: &Stmt) -> Result<(), CodegenError> {
    match &stmt.kind {
        StmtKind::Let {
            mutable: _,
            name: _,
            ty,
            value,
        } => {
            let ty = match ty {
                Some(t) => resolve_ir_type(t)?,
                None => IrType::Int(32), // default for inferred
            };
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Alloca(reg, ty.clone()));
            if let Some(value) = value {
                let val_reg = super::expr::gen_expr(builder, value)?;
                builder.emit_inst(IrInst::Store(ty, reg, val_reg));
            }
        }
        StmtKind::Assign { target, op, value } => {
            let value_reg = super::expr::gen_expr(builder, value)?;
            match op {
                AssignOp::Assign => {
                    // Store into target - need to resolve target to a reg/ptr
                    let target_reg = super::expr::gen_expr(builder, target)?;
                    builder.emit_inst(IrInst::Store(IrType::Int(32), target_reg, value_reg));
                }
                _ => {
                    // Compound assignment - for now just store
                    let target_reg = super::expr::gen_expr(builder, target)?;
                    builder.emit_inst(IrInst::Store(IrType::Int(32), target_reg, value_reg));
                }
            }
        }
        StmtKind::Expr(expr) => {
            super::expr::gen_expr(builder, expr)?;
        }
        StmtKind::If { condition, then_block, else_branch } => gen_ir_if_stmt(builder, condition, then_block, else_branch)?,
        StmtKind::While { condition, body } => gen_ir_while_stmt(builder, condition, body)?,
        StmtKind::ForRange { variable: _, start, end, body: _ } => gen_ir_for_range_stmt(builder, start, end)?,
        StmtKind::ForEach { .. } => {
            // For-each not yet fully implemented in IR
        }
        StmtKind::Protect(block) => {
            gen_block(builder, block)?;
        }
        StmtKind::Region(block) => {
            gen_block(builder, block)?;
        }
        StmtKind::Unsafe(block) => {
            gen_block(builder, block)?;
        }
        StmtKind::Guard { body, .. } => {
            // The draft IR has no resource release instruction yet.
            gen_block(builder, body)?;
        }
        StmtKind::Return(value) => {
            if let Some(value) = value {
                let val_reg = super::expr::gen_expr(builder, value)?;
                builder.emit_inst(IrInst::Return(Some(val_reg)));
            } else {
                builder.emit_inst(IrInst::Return(None));
            }
        }
        StmtKind::Continue => {}
        StmtKind::Break => {}
        StmtKind::Splice(_) => {
            return Err(CodegenError::new(
                "splice must be expanded before IR generation".to_string(),
            ));
        }
    }
    Ok(())
}



fn gen_ir_if_stmt(builder: &mut IrBuilder, condition: &Expr, then_block: &Block, else_branch: &Option<ElseBranch>) -> Result<(), CodegenError> {
        let cond_reg = super::expr::gen_expr(builder, condition)?;
        let then_label = builder.fresh_block();
        let else_label = builder.fresh_block();
        let end_label = builder.fresh_block();
        builder.emit_inst(IrInst::CondJump(
            cond_reg,
            then_label.clone(),
            else_label.clone(),
        ));
        builder.finish_block();
        builder.start_block(&then_label);
        gen_block(builder, then_block)?;
        builder.emit_inst(IrInst::Jump(end_label.clone()));
        builder.finish_block();
        builder.start_block(&else_label);
        if let Some(else_branch) = else_branch {
            match else_branch {
                ElseBranch::Block(block) => gen_block(builder, block)?,
                ElseBranch::If(inner) => gen_stmt(builder, inner)?,
            }
        }
        builder.emit_inst(IrInst::Jump(end_label.clone()));
        builder.finish_block();
        builder.start_block(&end_label);
    Ok(())
}

fn gen_ir_while_stmt(builder: &mut IrBuilder, condition: &Expr, body: &Block) -> Result<(), CodegenError> {
        let cond_label = builder.fresh_block();
        let body_label = builder.fresh_block();
        let end_label = builder.fresh_block();
        builder.emit_inst(IrInst::Jump(cond_label.clone()));
        builder.finish_block();
        builder.start_block(&cond_label);
        let cond_reg = super::expr::gen_expr(builder, condition)?;
        builder.emit_inst(IrInst::CondJump(
            cond_reg,
            body_label.clone(),
            end_label.clone(),
        ));
        builder.finish_block();
        builder.start_block(&body_label);
        gen_block(builder, body)?;
        builder.emit_inst(IrInst::Jump(cond_label.clone()));
        builder.finish_block();
        builder.start_block(&end_label);
    Ok(())
}

fn gen_ir_for_range_stmt(builder: &mut IrBuilder, start: &Expr, end: &Expr) -> Result<(), CodegenError> {
        // Simple for-range: for i in start..end
        let start_reg = super::expr::gen_expr(builder, start)?;
        let end_reg = super::expr::gen_expr(builder, end)?;
        let i_reg = builder.fresh_reg();
        builder.emit_inst(IrInst::Alloca(i_reg, IrType::Int(32)));
        builder.emit_inst(IrInst::Store(IrType::Int(32), i_reg, start_reg));
        let cond_label = builder.fresh_block();
        let body_label = builder.fresh_block();
        let end_label = builder.fresh_block();
        builder.emit_inst(IrInst::Jump(cond_label.clone()));
        builder.finish_block();
        builder.start_block(&cond_label);
        let i_val_reg = builder.fresh_reg();
        builder.emit_inst(IrInst::Load(i_reg, IrType::Int(32), i_reg));
        let cmp_result = builder.fresh_reg();
        builder.emit_inst(IrInst::Cmp(
            CmpOp::Slt,
            IrType::Int(32),
            cmp_result,
            i_val_reg,
            end_reg,
        ));
        // For simplicity, we'll just store and continue - a full implementation
        // would need proper SSA. For now, emit a simple structure.
        let _ = cond_label;
        let _ = body_label;
        let _ = end_label;
    Ok(())
}
