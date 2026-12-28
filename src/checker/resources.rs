use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Linear resources and `guard` blocks
    // ------------------------------------------------------------------

    /// Resolve `ty`'s convention-named release flow and validate its signature.
    /// Emits a diagnostic and returns `None` when `ty` is not a linear resource.
    pub(crate) fn checked_release_flow(&mut self, ty: &Ty, span: Span) -> Option<String> {
        let Ty::Named(shape) = ty else {
            self.error(span, "guard requires a named shape with a release flow");
            return None;
        };
        let release = types::release_flow_name(ty).expect("named shape has a release name");
        let Some(sig) = self.functions.get(&release) else {
            self.error(
                span,
                format!("shape '{shape}' has no resource release flow '{release}'"),
            );
            return None;
        };
        let valid = sig.params.len() == 1
            && sig.params[0].direction == Direction::Inout
            && &sig.params[0].ty == ty
            && sig.return_type == Ty::Void;
        if !valid {
            self.error(
                span,
                format!(
                    "invalid resource release flow '{release}' for shape '{shape}'; expected flow {release}(<-> value: {shape}) with no return"
                ),
            );
            return None;
        }
        Some(release)
    }

    /// True when `name` is an active `guard` binding and cannot be moved out.
    pub(crate) fn is_active_guard(&self, name: &str) -> bool {
        self.guards.iter().any(|guard| guard.name == name)
    }

    /// Find a guarded resource passed to its own release flow, which would be
    /// a double release because `guard` inserts that call automatically.
    pub(crate) fn guarded_release_target(&self, callee: &str, args: &[CallArg]) -> Option<String> {
        self.guards.iter().find_map(|guard| {
            if guard.release != callee {
                return None;
            }
            args.iter()
                .find_map(|arg| place_root(&arg.value))
                .filter(|root| root == &guard.name)
        })
    }

    /// Check a block and report whether control can fall out of it.
    ///
    /// State changes to outer variables persist, but the caller's reachability
    /// is restored so that branch handlers can combine paths explicitly.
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
            StmtKind::Let {
                mutable,
                name,
                ty,
                value,
            } => {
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
            StmtKind::Assign { target, op, value } => {
                self.check_assignment(target, *op, value);
            }
            StmtKind::Expr(expr) => {
                self.check_expr(expr);
            }
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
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
            StmtKind::While { condition, body } => {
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
            StmtKind::ForRange {
                variable,
                start,
                end,
                body,
            } => {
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
            StmtKind::ForEach {
                index,
                direction,
                variable,
                iterable,
                body,
            } => {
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
            StmtKind::Protect(block) => {
                let entry_reachable = self.reachable;
                let region = self.enter_protect(statement.span);
                let prev_unsafe = self.unsafe_depth;
                self.unsafe_depth += 1;
                let block_reachable = self.check_block(block);
                self.unsafe_depth = prev_unsafe;
                self.leave_protect(region);
                self.reachable = entry_reachable && block_reachable;
            }
            StmtKind::Region(block) => {
                let entry_reachable = self.reachable;
                let region = self.begin_region(RegionKind::Region, Some(statement.span));
                let prev_unsafe = self.unsafe_depth;
                self.unsafe_depth += 1;
                let block_reachable = self.check_block(block);
                self.unsafe_depth = prev_unsafe;
                self.end_region(region);
                self.reachable = entry_reachable && block_reachable;
            }
            StmtKind::Unsafe(block) => {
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
            StmtKind::Guard {
                name,
                ty,
                value,
                body,
            } => {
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
            StmtKind::Return(value) => {
                self.check_return(value, statement.span);
                self.reachable = false;
            }
            StmtKind::Continue => {
                if self.loop_depth == 0 {
                    self.error(statement.span, "'continue' is only allowed inside a loop");
                } else {
                    self.loop_exit_states.push(self.snapshot());
                }
                self.reachable = false;
            }
            StmtKind::Break => {
                if self.loop_depth == 0 {
                    self.error(statement.span, "'break' is only allowed inside a loop");
                } else {
                    self.loop_exit_states.push(self.snapshot());
                }
                self.reachable = false;
            }
            StmtKind::Splice(_) => {
                self.error(
                    statement.span,
                    "'splice' expects a comptime expression of type 'Code'",
                );
            }
        }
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
                    && is_place(value)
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
            AssignOp::Assign => {
                self.reject_implicit_copy(value, &value_ty);
                let value_regions = self.value_regions(value);
                self.check_write(&info, true, target.span);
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
                    let destination = self.home_region_of(&info);
                    self.check_region_escape(destination, &value_regions, value.span);
                    self.set_place_regions(&info, &value_regions);
                }
                let loans = self.value_views(value);
                self.set_place_views(&info, &loans);
            }
            AssignOp::Add
            | AssignOp::Sub
            | AssignOp::Mul
            | AssignOp::Div
            | AssignOp::Mod
            | AssignOp::BitAnd
            | AssignOp::BitOr
            | AssignOp::BitXor
            | AssignOp::Shl
            | AssignOp::Shr => {
                self.check_mutable_access(&info, target.span);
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
    }
}
