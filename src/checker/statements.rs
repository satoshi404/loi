use super::*;

impl Checker {
    pub(crate) fn check_block(&mut self, block: &Block) -> bool {
        let outer = self.reachable;
        self.reachable = true;
        self.scopes.push(HashMap::new());
        let region = self.begin_region(RegionKind::Block, None);
        self.check_statements(&block.statements);
        let reachable = self.reachable;
        self.end_region(region);
        self.scopes.pop();
        self.reachable = outer;
        reachable
    }

    pub(crate) fn check_statements(&mut self, statements: &[Stmt]) {
        for statement in statements {
            self.check_statement(statement);
        }
    }

    pub(crate) fn check_statement(&mut self, statement: &Stmt) {
        match &statement.kind {
            StmtKind::Let { .. } => self.check_let_statement(statement),
            StmtKind::Assign { .. } => self.check_assign_statement(statement),
            StmtKind::Expr(_) => self.check_expr_statement(statement),
            StmtKind::If { .. } => self.check_if_statement(statement),
            StmtKind::While { .. } => self.check_while_statement(statement),
            StmtKind::ForRange { .. } => self.check_for_range_statement(statement),
            StmtKind::ForEach { .. } => self.check_for_each_statement(statement),
            StmtKind::Protect { .. } => self.check_protect_statement(statement),
            StmtKind::Region { .. } => self.check_region_statement(statement),
            StmtKind::Unsafe { .. } => self.check_unsafe_statement(statement),
            StmtKind::Guard { .. } => self.check_guard_statement(statement),
            StmtKind::Return { .. } => self.check_return_statement(statement),
            StmtKind::Continue => self.check_continue_statement(statement),
            StmtKind::Break => self.check_break_statement(statement),
            StmtKind::Splice(_) => self.check_splice_statement(statement),
        }
    }


    pub(crate) fn check_let_statement(&mut self, statement: &Stmt) {
    let StmtKind::Let { mutable, name, ty, value } = &statement.kind else { return; };
                let declared = ty.as_ref().map(|ty| self.resolve_type(ty));
                let value_ty = value.as_ref().map(|value| self.check_expr(value));
                let value_regions = value
                    .as_ref()
                    .map(|value| self.value_regions(value))
                    .unwrap_or_default();

                if let (Some(value), Some(value_ty)) = (value.as_ref(), value_ty.as_ref()) {
                    self.reject_implicit_copy(value, value_ty);
                }

                let (resolved, initialized) = match (declared, value_ty) {
                    (Some(declared), Some(value_ty)) => {
                        let actual_expr = value.as_ref().expect("value type");
                        if !self.assignable_expr(&declared, &value_ty, actual_expr) {
                            self.error(
                                ty.as_ref().expect("declared type").span(),
                                format!(
                                    "cannot initialize '{}' of type {} with {}",
                                    name, declared, value_ty
                                ),
                            );
                        }
                        if let Some(value) = value.as_ref() {
                            self.check_literal_range(value, &declared);
                        }
                        (declared, true)
                    }
                    (Some(declared), None) => (declared, false),
                    (None, Some(value_ty)) => {
                        let inferred = value_ty.concretize();
                        if let Some(value) = value.as_ref() {
                            self.check_literal_range(value, &inferred);
                        }
                        (inferred, true)
                    }
                    (None, None) => (Ty::Error, false),
                };

                let carries_storage = self.type_contains_slice(&resolved);
                if carries_storage {
                    self.check_region_escape(
                        self.current_region(),
                        &value_regions,
                        value
                            .as_ref()
                            .map(|value| value.span)
                            .unwrap_or(statement.span),
                    );
                }
                self.declare_variable(
                    name,
                    VarInfo {
                        ty: resolved,
                        mutable: *mutable,
                        initialized,
                        direction: None,
                        span: statement.span,
                        moved: HashMap::new(),
                        home_region: self.current_region(),
                        taints: Vec::new(),
                        views: Vec::new(),
                        is_global: false,
                    },
                );
                if carries_storage {
                    self.set_variable_regions(name, &value_regions);
                }
                if let Some(value) = value.as_ref() {
                    let loans = self.value_views(value);
                    if !loans.is_empty() {
                        self.set_variable_views(name, &loans);
                    }
                }
    }

    pub(crate) fn check_assign_statement(&mut self, statement: &Stmt) {
    let StmtKind::Assign { target, op, value } = &statement.kind else { return; };
                self.check_assignment(target, *op, value);
    }

    pub(crate) fn check_expr_statement(&mut self, statement: &Stmt) {
    let StmtKind::Expr(expr) = &statement.kind else { return; };
                self.check_expr(expr);
    }

    pub(crate) fn check_if_statement(&mut self, statement: &Stmt) {
    let StmtKind::If { condition, then_block, else_branch } = &statement.kind else { return; };
                self.check_condition(condition);
                let entry_reachable = self.reachable;
                let before = self.snapshot();
                let then_reachable = self.check_block(then_block);
                let then_state = self.snapshot();
                self.restore(&before);
                let else_reachable = match else_branch {
                    Some(ElseBranch::Block(block)) => self.check_block(block),
                    Some(ElseBranch::If(inner)) => {
                        self.check_statement(inner);
                        self.reachable
                    }
                    None => true,
                };
                let else_state = self.snapshot();
                match (then_reachable, else_reachable) {
                    (true, true) => {
                        self.merge_states(&then_state, &else_state);
                        self.reachable = entry_reachable;
                    }
                    (true, false) => {
                        self.restore(&then_state);
                        self.reachable = entry_reachable;
                    }
                    (false, true) => {
                        self.reachable = entry_reachable;
                    }
                    (false, false) => {
                        self.restore(&before);
                        self.reachable = false;
                    }
                }
    }

    pub(crate) fn check_while_statement(&mut self, statement: &Stmt) {
    let StmtKind::While { condition, body } = &statement.kind else { return; };
                self.check_condition(condition);
                let entry_reachable = self.reachable;
                let exit_start = self.loop_exit_states.len();
                self.loop_depth += 1;
                let before = self.snapshot();
                let body_reachable = self.check_block(body);
                self.loop_depth -= 1;
                self.join_loop_exits(exit_start);
                let after = self.snapshot();
                self.restore(&before);

                // A `while true` loop always executes at least once. If every
                // path through the body ends in `return` (or another
                // terminating statement), control cannot fall past the loop.
                let condition_is_true = matches!(&condition.kind, ExprKind::Bool(true));
                if condition_is_true && !body_reachable {
                    self.reachable = false;
                } else {
                    self.merge_states(&before, &after);
                    self.reachable = entry_reachable;
                }
    }

    pub(crate) fn check_for_range_statement(&mut self, statement: &Stmt) {
    let StmtKind::ForRange { variable, start, end, body } = &statement.kind else { return; };
                let start_ty = self.check_expr(start);
                let end_ty = self.check_expr(end);
                let variable_ty = self.check_range_bounds(&start_ty, &end_ty, start, end);

                let entry_reachable = self.reachable;
                let exit_start = self.loop_exit_states.len();
                self.loop_depth += 1;
                let before = self.snapshot();
                self.scopes.push(HashMap::new());
                let body_region = self.begin_region(RegionKind::Block, Some(statement.span));
                if variable != "_" {
                    self.declare_variable(
                        variable,
                        VarInfo {
                            ty: variable_ty,
                            mutable: false,
                            initialized: true,
                            direction: None,
                            span: statement.span,
                            moved: HashMap::new(),
                            home_region: self.current_region(),
                            taints: Vec::new(),
                            views: Vec::new(),
                            is_global: false,
                        },
                    );
                }
                self.check_statements(&body.statements);
                self.end_region(body_region);
                self.scopes.pop();
                self.loop_depth -= 1;
                self.join_loop_exits(exit_start);
                let after = self.snapshot();
                self.restore(&before);
                self.merge_states(&before, &after);
                self.reachable = entry_reachable;
    }

    pub(crate) fn check_for_each_statement(&mut self, statement: &Stmt) {
    let StmtKind::ForEach { index, direction, variable, iterable, body } = &statement.kind else { return; };
                let iterable_ty = if *direction == Direction::Inout {
                    let info = self.lvalue_info(iterable);
                    self.check_mutable_access(&info, iterable.span);
                    info.ty
                } else {
                    self.check_expr(iterable)
                };
                let element_ty = match &iterable_ty {
                    Ty::Slice(element) => (**element).clone(),
                    Ty::Error => Ty::Error,
                    other => {
                        self.error_use_instead(
                            iterable.span,
                            format!("cannot iterate over type {other}, expected a slice"),
                            "a slice like [1, 2, 3]",
                        );
                        Ty::Error
                    }
                };

                let entry_reachable = self.reachable;
                let exit_start = self.loop_exit_states.len();
                self.loop_depth += 1;
                let before = self.snapshot();
                self.scopes.push(HashMap::new());
                let body_region = self.begin_region(RegionKind::Block, Some(statement.span));
                if let Some(index) = index {
                    if index != "_" {
                        self.declare_variable(
                            index,
                            VarInfo {
                                ty: Ty::U64,
                                mutable: false,
                                initialized: true,
                                direction: None,
                                span: statement.span,
                                moved: HashMap::new(),
                                home_region: self.current_region(),
                                taints: Vec::new(),
                                views: Vec::new(),
                                is_global: false,
                            },
                        );
                    }
                }
                if variable != "_" {
                    self.declare_variable(
                        variable,
                        VarInfo {
                            ty: element_ty,
                            mutable: *direction == Direction::Inout,
                            initialized: true,
                            direction: Some(*direction),
                            span: statement.span,
                            moved: HashMap::new(),
                            home_region: self.current_region(),
                            taints: Vec::new(),
                            views: Vec::new(),
                            is_global: false,
                        },
                    );
                }
                self.check_statements(&body.statements);
                self.end_region(body_region);
                self.scopes.pop();
                self.loop_depth -= 1;
                self.join_loop_exits(exit_start);
                let after = self.snapshot();
                self.restore(&before);
                self.merge_states(&before, &after);
                self.reachable = entry_reachable;
    }

    pub(crate) fn check_protect_statement(&mut self, statement: &Stmt) {
    let StmtKind::Protect(block) = &statement.kind else { return; };
                let entry_reachable = self.reachable;
                let region = self.enter_protect(statement.span);
                let prev_unsafe = self.unsafe_depth;
                self.unsafe_depth += 1;
                let block_reachable = self.check_block(block);
                self.unsafe_depth = prev_unsafe;
                self.leave_protect(region);
                self.reachable = entry_reachable && block_reachable;
    }

    pub(crate) fn check_region_statement(&mut self, statement: &Stmt) {
    let StmtKind::Region(block) = &statement.kind else { return; };
                let entry_reachable = self.reachable;
                let region = self.begin_region(RegionKind::Region, Some(statement.span));
                let prev_unsafe = self.unsafe_depth;
                self.unsafe_depth += 1;
                let block_reachable = self.check_block(block);
                self.unsafe_depth = prev_unsafe;
                self.end_region(region);
                self.reachable = entry_reachable && block_reachable;
    }

    pub(crate) fn check_unsafe_statement(&mut self, statement: &Stmt) {
    let StmtKind::Unsafe(block) = &statement.kind else { return; };
                let entry_reachable = self.reachable;
                let prev_unsafe = self.unsafe_depth;
                let prev_unsafe_block = self.unsafe_block_depth;
                self.unsafe_depth += 1;
                self.unsafe_block_depth += 1;
                let without_protect = self.current_protect_region().is_none();
                if without_protect {
                    self.unsafe_without_protect += 1;
                }
                let block_reachable = self.check_block(block);
                if without_protect {
                    self.unsafe_without_protect -= 1;
                }
                self.unsafe_depth = prev_unsafe;
                self.unsafe_block_depth = prev_unsafe_block;
                self.reachable = entry_reachable && block_reachable;
    }

    pub(crate) fn check_guard_statement(&mut self, statement: &Stmt) {
    let StmtKind::Guard { name, ty, value, body } = &statement.kind else { return; };
                let entry_reachable = self.reachable;
                let value_ty = self.check_expr(value);
                let value_regions = self.value_regions(value);
                let resolved = match ty.as_ref() {
                    Some(ty) => {
                        let declared = self.resolve_type(ty);
                        if !self.assignable_expr(&declared, &value_ty, value) {
                            self.error(
                                ty.span(),
                                format!(
                                    "cannot initialize guarded resource '{}' of type {} with {}",
                                    name, declared, value_ty
                                ),
                            );
                        }
                        declared
                    }
                    None => value_ty.concretize(),
                };
                let release = self.checked_release_flow(&resolved, statement.span);

                // The binding lives in its own scope so it disappears when the
                // guard ends; `check_block` adds a nested scope for the body.
                self.scopes.push(HashMap::new());
                self.declare_variable(
                    name,
                    VarInfo {
                        ty: resolved.clone(),
                        mutable: false,
                        initialized: true,
                        direction: None,
                        span: statement.span,
                        moved: HashMap::new(),
                        home_region: self.current_region(),
                        taints: Vec::new(),
                        views: Vec::new(),
                        is_global: false,
                    },
                );
                if self.type_contains_slice(&resolved) {
                    self.set_variable_regions(name, &value_regions);
                }
                let loans = self.value_views(value);
                if !loans.is_empty() {
                    self.set_variable_views(name, &loans);
                }
                if let Some(release) = release.clone() {
                    self.guards.push(GuardCleanup {
                        name: name.clone(),
                        release,
                    });
                }
                let block_reachable = self.check_block(body);
                if release.is_some() {
                    self.guards.pop();
                }
                self.scopes.pop();
                self.reachable = entry_reachable && block_reachable;
    }

    pub(crate) fn check_return_statement(&mut self, statement: &Stmt) {
    let StmtKind::Return(value) = &statement.kind else { return; };
                self.check_return(value, statement.span);
                self.reachable = false;
    }

    pub(crate) fn check_continue_statement(&mut self, statement: &Stmt) {
                if self.loop_depth == 0 {
                    self.error(statement.span, "'continue' is only allowed inside a loop");
                } else {
                    self.loop_exit_states.push(self.snapshot());
                }
                self.reachable = false;
    }

    pub(crate) fn check_break_statement(&mut self, statement: &Stmt) {
                if self.loop_depth == 0 {
                    self.error(statement.span, "'break' is only allowed inside a loop");
                } else {
                    self.loop_exit_states.push(self.snapshot());
                }
                self.reachable = false;
    }

    pub(crate) fn check_splice_statement(&mut self, statement: &Stmt) {
                self.error(
                    statement.span,
                    "'splice' expects a comptime expression of type 'Code'",
                );
    }

    pub(crate) fn check_range_bounds(
        &mut self,
        start_ty: &Ty,
        end_ty: &Ty,
        start: &Expr,
        end: &Expr,
    ) -> Ty {
        let mut valid = true;
        if !start_ty.is_integer() && !start_ty.is_error() {
            self.error_use_instead(
                start.span,
                format!("range start must be an integer, found {start_ty}"),
                "an integer like 0 or 1",
            );
            valid = false;
        }
        if !end_ty.is_integer() && !end_ty.is_error() {
            self.error_use_instead(
                end.span,
                format!("range end must be an integer, found {end_ty}"),
                "an integer like 10",
            );
            valid = false;
        }
        if !valid || start_ty.is_error() || end_ty.is_error() {
            return Ty::Error;
        }

        match types::common_numeric(start_ty, end_ty) {
            Some(common) if common.is_integer() => {
                let common = common.concretize();
                self.check_literal_range(start, &common);
                self.check_literal_range(end, &common);
                common
            }
            _ => {
                self.error_with_suggestion(
                    start.span,
                    format!("range bounds have incompatible types {start_ty} and {end_ty}"),
                    "make both bounds the same type",
                );
                Ty::Error
            }
        }
    }

    /// Reject an integer constant that cannot be represented by the expected
    /// integer type. Non-constant expressions are handled by `assignable`.
    pub(crate) fn check_literal_range(&mut self, expr: &Expr, expected: &Ty) {
        let value = match const_int(expr) {
            Some(value) => value,
            // An integer literal that cannot be parsed as i128 (for example
            // because it overflows) is out of range of every supported type.
            None if matches!(expr.kind, ExprKind::Int(_)) => i128::MAX,
            None => return,
        };
        let (min, max) = match expected {
            Ty::I8 => (i8::MIN as i128, i8::MAX as i128),
            Ty::I16 => (i16::MIN as i128, i16::MAX as i128),
            Ty::I32 => (i32::MIN as i128, i32::MAX as i128),
            Ty::I64 => (i64::MIN as i128, i64::MAX as i128),
            Ty::U8 => (0, u8::MAX as i128),
            Ty::U16 => (0, u16::MAX as i128),
            Ty::U32 => (0, u32::MAX as i128),
            Ty::U64 => (0, u64::MAX as i128),
            _ => return,
        };

        if value < min || value > max {
            self.error(
                expr.span,
                format!("integer constant is out of range for {expected}"),
            );
        }
    }

    pub(crate) fn check_condition(&mut self, condition: &Expr) {
        let ty = self.check_expr(condition);
        if !matches!(ty, Ty::Bool | Ty::Error) {
            let suggestion = match &ty {
                Ty::I8 | Ty::U8 | Ty::I16 | Ty::U16 | Ty::I32 | Ty::U32 | Ty::I64 | Ty::U64 => {
                    "x != 0"
                }
                Ty::F32 | Ty::F64 => "x != 0.0",
                Ty::Slice(_) => "len(xs) != 0",
                Ty::CStr => "cstr != 0",
                Ty::Opaque(_) => "handle != 0",
                _ => "a comparison like x != 0",
            };
            self.error_use_instead(
                condition.span,
                format!("condition must be bool, found {ty}"),
                suggestion,
            );
        }
    }

    pub(crate) fn check_return(&mut self, value: &Option<Expr>, span: Span) {
        let expected = self.current_return.clone();
        match (value, &expected) {
            (Some(value), Ty::Void) => {
                self.error(
                    value.span,
                    format!(
                        "function '{}' does not return a value",
                        self.current_function
                    ),
                );
                self.check_expr(value);
            }
            (None, Ty::Void) | (None, Ty::Error) => {}
            (None, _) => {
                self.error(
                    span,
                    format!(
                        "function '{}' must return a value of type {}",
                        self.current_function, expected
                    ),
                );
            }
            (Some(_), Ty::Error) => {
                self.check_expr(value.as_ref().expect("return value"));
            }
            (Some(value), _) => {
                let actual = self.check_expr(value);
                if !self.assignable_expr(&expected, &actual, value) {
                    let diagnostic = Diagnostic::from_error(
                        format!(
                            "function '{}' returns {}, expected {}",
                            self.current_function, actual, expected
                        ),
                        value.span,
                    )
                    .with_label("returned value")
                    .with_help(format!("expected {}", expected));
                    self.diagnostics.push(diagnostic);
                }
                self.check_literal_range(value, &expected);
                if self.type_contains_slice(&actual) {
                    let regions = self.value_regions(value);
                    let has_block_storage = regions
                        .iter()
                        .any(|region| self.region_kinds.get(*region) == Some(&RegionKind::Block));
                    if has_block_storage {
                        self.error(
                            value.span,
                            "cannot return a slice literal: its storage ends with the current block; bind it to a local slice first",
                        );
                    } else {
                        self.check_region_escape(None, &regions, value.span);
                    }
                }
                if is_composite(&actual)
                    && self.is_value_place(value)
                    && let (Some(root), Some(path)) = (place_root(value), place_path(value))
                {
                    let from_in = self
                        .lookup(&root)
                        .map(|var| var.direction == Some(Direction::In))
                        .unwrap_or(false);
                    if self.is_active_guard(&root) {
                        self.error(
                            value.span,
                            format!("cannot return guarded resource '{root}'"),
                        );
                    } else if from_in && matches!(actual, Ty::Slice(_)) {
                        // A slice is a view over its storage. Returning one that
                        // points into a `<-` parameter keeps the caller's storage
                        // alive for the result's lexical lifetime; the caller
                        // inherits the loan at the call site.
                        self.add_loan(&root, &path, value.span);
                    } else if from_in {
                        self.error(
                            value.span,
                            format!(
                                "cannot return a value borrowed from '<-' parameter '{root}'; use clone(...)"
                            ),
                        );
                    } else {
                        // Returning a composite transfers ownership to the caller.
                        self.record_move(&root, &path, value.span);
                    }
                }
            }
        }
    }

    pub(crate) fn check_assignment(&mut self, target: &Expr, op: AssignOp, value: &Expr) {
        if self.is_choice_payload_place(target) {
            self.error(
                target.span,
                "cannot assign to a choice payload; construct a new value with Name.Variant(value)",
            );
            self.check_expr(value);
            return;
        }
        let info = self.lvalue_info(target);
        let value_ty = self.check_expr(value);

        match op {
            AssignOp::Assign => self.check_simple_assignment(target, &info, value, value_ty),
            _ => self.check_compound_assignment(target, &info, value, value_ty, op),
        }
    }

    pub(crate) fn check_simple_assignment(
        &mut self,
        target: &Expr,
        info: &LvalueInfo,
        value: &Expr,
        value_ty: Ty,
    ) {
        self.reject_implicit_copy(value, &value_ty);
        let value_regions = self.value_regions(value);
        self.check_write(info, true, target.span);
        if !self.assignable_expr(&info.ty, &value_ty, value) {
            let suggestion = if self.type_contains_slice(&value_ty)
                && self.type_contains_slice(&info.ty)
            {
                Some("clone() to duplicate".to_string())
            } else if matches!(value_ty, Ty::Slice(_)) && matches!(info.ty, Ty::Slice(_)) {
                Some("view() for a borrowed slice".to_string())
            } else if value_ty.is_numeric() && info.ty.is_numeric() && value_ty != info.ty {
                Some(format!("as {}", info.ty))
            } else if value_ty.is_cstr() && matches!(info.ty, Ty::Slice(_)) {
                Some("as [u8]".to_string())
            } else if matches!(value_ty, Ty::Slice(_)) && info.ty.is_cstr() {
                Some("as cstr".to_string())
            } else {
                None
            };
            if let Some(sugg) = suggestion {
                self.error_use_instead(
                    value.span,
                    format!("cannot assign {} to {}", value_ty, info.ty),
                    sugg,
                );
            } else {
                self.error(
                    value.span,
                    format!("cannot assign {} to {}", value_ty, info.ty),
                );
            }
        }
        self.check_literal_range(value, &info.ty);
        if self.type_contains_slice(&info.ty) {
            let destination = self.home_region_of(info);
            self.check_region_escape(destination, &value_regions, value.span);
            self.set_place_regions(info, &value_regions);
        }
        let loans = self.value_views(value);
        self.set_place_views(info, &loans);
    }

    pub(crate) fn check_compound_assignment(
        &mut self,
        target: &Expr,
        info: &LvalueInfo,
        value: &Expr,
        value_ty: Ty,
        op: AssignOp,
    ) {
        self.check_mutable_access(info, target.span);
        let integer_only = matches!(
            op,
            AssignOp::Mod
                | AssignOp::BitAnd
                | AssignOp::BitOr
                | AssignOp::BitXor
                | AssignOp::Shl
                | AssignOp::Shr
        );
        if integer_only {
            if !info.ty.is_integer() && !info.ty.is_error() {
                self.error_cast_to(
                    target.span,
                    format!(
                        "compound assignment requires an integer target, found {}",
                        info.ty
                    ),
                    "as i32",
                );
                return;
            }
            if !value_ty.is_integer() && !value_ty.is_error() {
                self.error_cast_to(
                    value.span,
                    format!(
                        "compound assignment requires an integer value, found {value_ty}"
                    ),
                    "as i32",
                );
                return;
            }
        } else {
            if !info.ty.is_numeric() && !info.ty.is_error() {
                self.error_cast_to(
                    target.span,
                    format!(
                        "compound assignment requires a numeric target, found {}",
                        info.ty
                    ),
                    "as i32",
                );
                return;
            }
            if !value_ty.is_numeric() && !value_ty.is_error() {
                self.error_cast_to(
                    value.span,
                    format!(
                        "compound assignment requires a numeric value, found {value_ty}"
                    ),
                    "as i32",
                );
                return;
            }
        }
        if !info.ty.is_error() && !value_ty.is_error() {
            match types::common_numeric(&info.ty, &value_ty) {
                Some(common) => {
                    if !types::assignable(&info.ty, &common) {
                        self.error(
                            value.span,
                            format!("cannot assign {} to {}", common, info.ty),
                        );
                    }
                    self.check_literal_range(value, &info.ty);
                    if matches!(op, AssignOp::Shl | AssignOp::Shr) {
                        self.check_shift_count(value, &info.ty);
                    }
                }
                None => self.error_with_suggestion(
                    value.span,
                    format!(
                        "compound assignment has incompatible types {} and {}",
                        info.ty, value_ty
                    ),
                    "convert the right-hand side to the target type",
                ),
            }
        }
    }
}
