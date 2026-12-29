use super::*;

impl Checker {
    pub(crate) fn check_printf_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        let Some(fmt) = args.first() else {
            self.error(span, "printf expects a format string argument");
            return Ty::Void;
        };
        if fmt.direction != Direction::In {
            self.error(fmt.value.span, "printf expects a '<-' format string");
        }

        let ExprKind::String(text) = &fmt.value.kind else {
            self.error(fmt.value.span, "printf format must be a string literal");
            self.check_expr(&fmt.value);
            for arg in &args[1..] {
                self.check_unmatched_arg(arg);
            }
            return Ty::Void;
        };

        let pieces = match crate::format::parse_format(text) {
            Ok(pieces) => pieces,
            Err(message) => {
                self.error(fmt.value.span, format!("invalid format string: {message}"));
                for arg in &args[1..] {
                    self.check_unmatched_arg(arg);
                }
                return Ty::Void;
            }
        };
        let specs = pieces
            .iter()
            .filter_map(|piece| match piece {
                crate::format::FormatPiece::Spec(spec) => Some(spec),
                crate::format::FormatPiece::Text(_) => None,
            })
            .collect::<Vec<_>>();

        if specs.len() != args.len() - 1 {
            self.error(
                span,
                format!(
                    "printf format expects {} argument(s), found {}",
                    specs.len(),
                    args.len() - 1
                ),
            );
        }

        for (index, arg) in args[1..].iter().enumerate() {
            let Some(spec) = specs.get(index) else {
                self.check_unmatched_arg(arg);
                continue;
            };
            if arg.direction != Direction::In {
                self.error(
                    arg.value.span,
                    format!("printf expects a '<-' argument for '{}'", spec.raw),
                );
            }
            let ty = self.check_expr(&arg.value);
            let Some(kind) = spec.kind() else {
                continue;
            };
            let is_string = matches!(kind, crate::format::FormatKind::Str)
                && matches!(arg.value.kind, ExprKind::String(_));
            if !is_string && !ty.is_error() && !crate::format::type_matches(kind, &ty) {
                let expected = match kind {
                    crate::format::FormatKind::SignedInt => "an integer",
                    crate::format::FormatKind::UnsignedInt => "an integer",
                    crate::format::FormatKind::Float => "a float",
                    crate::format::FormatKind::Str => "a string literal or cstr",
                    crate::format::FormatKind::Char => "an integer",
                };
                self.error(
                    arg.value.span,
                    format!("format '{}' expects {expected}, found {ty}", spec.raw),
                );
            }
        }

        Ty::Void
    }

    /// Check the `format` intrinsic: `format("...{}...", args...)` returns a
    /// `[]u8` allocated in the caller's `protect` region.
    pub(crate) fn check_format_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        let Some(fmt) = args.first() else {
            self.error(span, "format expects a template string argument");
            return Ty::Slice(Box::new(Ty::U8));
        };
        if fmt.direction != Direction::In {
            self.error(fmt.value.span, "format expects a '<-' template string");
        }

        let ExprKind::String(text) = &fmt.value.kind else {
            self.error(fmt.value.span, "format template must be a string literal");
            self.check_expr(&fmt.value);
            for arg in &args[1..] {
                self.check_unmatched_arg(arg);
            }
            return Ty::Slice(Box::new(Ty::U8));
        };

        let pieces = match crate::format::parse_braced_format(text) {
            Ok(pieces) => pieces,
            Err(message) => {
                self.error(fmt.value.span, format!("invalid format string: {message}"));
                for arg in &args[1..] {
                    self.check_unmatched_arg(arg);
                }
                return Ty::Slice(Box::new(Ty::U8));
            }
        };
        let placeholders = pieces
            .iter()
            .filter(|piece| matches!(piece, crate::format::BracedPiece::Placeholder))
            .count();

        if placeholders != args.len() - 1 {
            self.error(
                span,
                format!(
                    "format template expects {} argument(s), found {}",
                    placeholders,
                    args.len() - 1
                ),
            );
        }

        for arg in &args[1..] {
            if arg.direction != Direction::In {
                self.error(arg.value.span, "format expects '<-' arguments");
            }
            let ty = self.check_expr(&arg.value);
            let is_string_lit = matches!(arg.value.kind, ExprKind::String(_));
            if !ty.is_error() && !crate::format::is_braced_printable(&ty, is_string_lit) {
                self.error(
                    arg.value.span,
                    format!("format placeholder expects an integer, float, bool, string or cstr, found {ty}"),
                );
            }
        }

        Ty::Slice(Box::new(Ty::U8))
    }

    /// Whether an allocating callee may store that allocation into `index`.
    ///
    /// The flow summary records the paths written by the callee. Only writes
    /// whose type can carry a slice are considered, so a helper that allocates
    /// into one output while touching a scalar field of another `<->` argument
    /// does not taint the unrelated argument. Unknown summaries stay
    /// conservative for every slice-containing parameter.
    pub(crate) fn callee_writes_allocation_to(&self, name: &str, index: usize) -> bool {
        let Some(summary) = self.summary(name) else {
            return false;
        };
        if summary.unknown_effects {
            return true;
        }
        if !summary.unguarded_allocations {
            return false;
        }
        let Some(param) = summary.params.get(index) else {
            return false;
        };
        let param_ty = self
            .functions
            .get(name)
            .and_then(|signature| signature.params.get(index))
            .map(|param| &param.ty);
        param
            .writes
            .iter()
            .chain(param.inits.iter())
            .chain(param.moves.iter())
            .any(
                |path| match param_ty.and_then(|ty| self.type_at_path(ty, path)) {
                    Some(ty) => self.type_contains_slice(&ty),
                    None => true,
                },
            )
    }

    /// Carry protect-region taints from consumed `inout` arguments to `out`
    /// arguments of the same call.
    ///
    /// A callee that moves data out of an `inout` parameter may store it into
    /// an `out` parameter. Without knowing which output receives it, all
    /// slice-containing `out` targets are conservatively tainted. Escape is
    /// checked against each target's home region.
    pub(crate) fn propagate_call_regions(
        &mut self,
        name: &str,
        args: &[CallArg],
        signature: &FunctionSig,
        out_targets: &[(usize, LvalueInfo)],
    ) {
        if out_targets.is_empty() {
            return;
        }
        let Some(summary) = self.summary(name) else {
            return;
        };
        let consumed: Vec<crate::flow::DataPathSet> = (0..signature.params.len())
            .map(|index| summary.move_paths(index).clone())
            .collect();

        let mut transfer = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            if consumed.get(index).is_none_or(|paths| paths.is_empty()) {
                continue;
            }
            let direction = signature
                .params
                .get(index)
                .map(|param| param.direction)
                .unwrap_or(arg.direction);
            if direction == Direction::Inout {
                transfer.extend(self.value_regions(&arg.value));
            }
        }
        transfer.sort_unstable();
        transfer.dedup();
        if transfer.is_empty() {
            return;
        }

        for (index, info) in out_targets {
            if !self.type_contains_slice(&info.ty) {
                continue;
            }
            let Some(arg) = args.get(*index) else {
                continue;
            };
            let destination = self.home_region_of(info);
            self.check_region_escape(destination, &transfer, arg.value.span);
            self.add_place_regions(info, &transfer);
        }
    }

    /// Carry loaned views written to `->` parameters back to the caller's
    /// destination places, using the callee's precomputed view summary.
    pub(crate) fn propagate_call_views(
        &mut self,
        name: &str,
        args: &[CallArg],
        out_targets: &[(usize, LvalueInfo)],
    ) {
        let Some(out_effects) = self.summary(name).map(FlowSummary::view_out_data_paths) else {
            return;
        };
        for (index, info) in out_targets {
            let Some(sources) = out_effects.get(index) else {
                continue;
            };
            let mut loans = Vec::new();
            for (source, _) in sources {
                if let Some(arg) = args.get(*source) {
                    self.collect_view_source(&arg.value, &mut loans);
                }
            }
            if loans.is_empty() {
                continue;
            }
            let loans = Self::normalize_views(loans);
            self.set_place_views(info, &loans);
        }
    }

    /// Move `out`/`inout` arguments that the callee consumes.
    ///
    /// Consumption was summarized before body checking. Marking the caller's
    /// place moved keeps ownership tracked across the call, so a value moved
    /// out by the callee cannot be reused by the caller.
    pub(crate) fn apply_parameter_consumption(
        &mut self,
        name: &str,
        args: &[CallArg],
        signature: &FunctionSig,
    ) {
        let Some(summary) = self.summary(name) else {
            return;
        };
        let consumed: Vec<crate::flow::DataPathSet> = (0..signature.params.len())
            .map(|index| summary.move_paths(index).clone())
            .collect();
        for (index, arg) in args.iter().enumerate() {
            let Some(relative_paths) = consumed.get(index) else {
                continue;
            };
            if relative_paths.is_empty() {
                continue;
            }
            let direction = signature
                .params
                .get(index)
                .map(|param| param.direction)
                .unwrap_or(arg.direction);
            if !matches!(direction, Direction::Out | Direction::Inout) {
                continue;
            }
            let (Some(root), Some(path)) = (place_root(&arg.value), place_path(&arg.value)) else {
                continue;
            };
            if self.lookup(&root).is_some_and(|var| var.is_global) {
                self.error(
                    arg.value.span,
                    format!("cannot give from global '{root}'; use clone(...)"),
                );
                continue;
            }
            let base = DataPath::from_relative(&root, &path);
            for relative in relative_paths.iter() {
                let moved = base.append_relative(relative);
                self.record_move(&root, &moved.relative_string(), arg.value.span);
            }
        }
    }

    /// Enforce exclusive `out`/`inout` arguments.
    ///
    /// Passing the same variable twice as `in` is fine because both are reads.
    /// An `out` or `inout` argument must not share its root variable with any
    /// other argument in the same call.
    pub(crate) fn check_call_aliasing(
        &mut self,
        name: &str,
        args: &[CallArg],
        signature: &FunctionSig,
    ) {
        let all_accesses: Vec<Vec<(String, String)>> = args
            .iter()
            .map(|arg| {
                let mut accesses = Vec::new();
                collect_accesses(&arg.value, &mut accesses);
                accesses
            })
            .collect();

        for (index, arg) in args.iter().enumerate() {
            let direction = signature
                .params
                .get(index)
                .map(|param| param.direction)
                .unwrap_or(arg.direction);
            if !matches!(direction, Direction::Out | Direction::Inout) {
                continue;
            }
            let Some(root) = place_root(&arg.value) else {
                continue;
            };
            let Some(path) = place_path(&arg.value) else {
                continue;
            };
            let conflict = all_accesses
                .iter()
                .enumerate()
                .any(|(other_index, accesses)| {
                    other_index != index
                        && accesses.iter().any(|(other_root, other_path)| {
                            *other_root == root && paths_overlap(other_path, &path)
                        })
                });
            if conflict {
                self.error(
                    arg.value.span,
                    format!(
                        "cannot pass '{root}' as '{}' in the call to '{name}' because it is also used by another argument",
                        direction_name(direction)
                    ),
                );
            }
        }
    }

    pub(crate) fn check_unmatched_arg(&mut self, arg: &CallArg) {
        if arg.direction == Direction::In {
            self.check_expr(&arg.value);
        } else {
            let _ = self.lvalue_info(&arg.value);
        }
    }

    /// Type-check a `<-` argument. A partially consumed composite may still be
    /// passed by read-only view when the callee's read summary avoids every
    /// consumed path; the normal whole-place rule is kept otherwise.
    pub(crate) fn check_read_argument(
        &mut self,
        value: &Expr,
        callee: &str,
        param_index: usize,
    ) -> Ty {
        // `Name.Variant` is a value (a mark variant or a choice constructor
        // name), not an lvalue rooted at the type name. The checker's free
        // `is_place` cannot see the mark table, so filter it here instead of
        // misreporting "unknown variable 'Name'". The C11 backend applies the
        // equivalent guard in `codegen.rs::is_place`.
        if let ExprKind::Member { base, .. } = &value.kind
            && let ExprKind::Ident(name) = &base.kind
            && (self.marks.contains_key(name) || self.choices.contains_key(name))
        {
            return self.check_expr(value);
        }
        let info = if is_place(value) {
            Some(self.lvalue_info(value))
        } else {
            None
        };
        let Some(info) = info else {
            return self.check_expr(value);
        };
        let (Some(root), Some(path)) = (info.root.clone(), info.path.clone()) else {
            return self.check_expr(value);
        };
        let Some(var) = self.lookup(&root) else {
            return self.check_expr(value);
        };
        let Some(reads) = self
            .summary(callee)
            .map(|summary| summary.read_paths_typed(param_index).clone())
        else {
            return self.check_expr(value);
        };
        if var.moved.is_empty() || var.is_global {
            return self.check_expr(value);
        }
        if !var.initialized {
            self.error(
                value.span,
                format!("use of uninitialized variable '{root}'"),
            );
            return info.ty;
        }
        let base = DataPath::from_relative(&root, &path);
        for read in reads.iter() {
            let effective = base.append_relative(read).relative_string();
            if path_is_moved(&var.moved, &effective) {
                self.error_moved(
                    value.span,
                    format!("use of moved value '{root}'"),
                    &root,
                    &effective,
                );
                return info.ty;
            }
        }
        info.ty
    }

    pub(crate) fn check_call_arg(
        &mut self,
        arg: &CallArg,
        param: &ParamSig,
        may_allocate: bool,
        callee: &str,
        param_index: usize,
    ) -> Option<LvalueInfo> {
        if arg.direction != param.direction {
            self.error(
                arg.value.span,
                format!(
                    "argument '{}' expects direction '{}', found '{}'",
                    param.name,
                    direction_name(param.direction),
                    direction_name(arg.direction)
                ),
            );
        }

        match param.direction {
            Direction::In => {
                let actual = self.check_read_argument(&arg.value, callee, param_index);
                if !self.assignable_expr(&param.ty, &actual, &arg.value) {
                    self.error(
                        arg.value.span,
                        format!(
                            "argument '{}' has type {}, expected {}",
                            param.name, actual, param.ty
                        ),
                    );
                }
                self.check_literal_range(&arg.value, &param.ty);
                None
            }
            Direction::Out => {
                let info = self.lvalue_info(&arg.value);
                self.check_write(&info, true, arg.value.span);
                if !info.ty.is_error() && !param.ty.is_error() && info.ty != param.ty {
                    self.error(
                        arg.value.span,
                        format!(
                            "argument '{}' has type {}, expected {}",
                            param.name, info.ty, param.ty
                        ),
                    );
                }
                if may_allocate
                    && self.type_contains_slice(&info.ty)
                    && let Some(region) = self.current_protect_region()
                {
                    let destination = self.home_region_of(&info);
                    self.check_region_escape(destination, &[region], arg.value.span);
                    self.set_place_regions(&info, &[region]);
                }
                Some(info)
            }
            Direction::Inout => {
                let info = self.lvalue_info(&arg.value);
                self.check_mutable_access(&info, arg.value.span);
                if !info.ty.is_error() && !param.ty.is_error() && info.ty != param.ty {
                    self.error(
                        arg.value.span,
                        format!(
                            "argument '{}' has type {}, expected {}",
                            param.name, info.ty, param.ty
                        ),
                    );
                }
                // A callee that allocates without its own `protect` uses the
                // caller's region. When it writes that allocation into a
                // `<->` parameter, the caller's storage now points into the
                // active region; check it exactly like an `->` argument.
                if may_allocate
                    && self.type_contains_slice(&info.ty)
                    && self.callee_writes_allocation_to(callee, param_index)
                    && let Some(region) = self.current_protect_region()
                {
                    let destination = self.home_region_of(&info);
                    self.check_region_escape(destination, &[region], arg.value.span);
                    self.set_place_regions(&info, &[region]);
                }
                None
            }
        }
    }

    pub(crate) fn check_alloc(
        &mut self,
        target: &Expr,
        element_type: &Type,
        count: &Expr,
        span: Span,
    ) -> Ty {
        if self.pure_function {
            self.error(span, "pure flow cannot allocate");
        }
        if self.unsafe_depth == 0 {
            self.error(span, "alloc requires an 'unsafe' or 'protect' block");
        }
        if self.current_protect_region().is_none() && self.unsafe_without_protect > 0 {
            self.error(
                span,
                "memory operation in 'unsafe' requires an enclosing 'protect' block",
            );
        }
        let info = self.lvalue_info(target);
        self.check_write(&info, true, target.span);
        let element = self.resolve_type(element_type);

        match &info.ty {
            Ty::Slice(actual) => {
                if !actual.is_error() && !element.is_error() && **actual != element {
                    self.error(
                        span,
                        format!(
                            "alloc element type {} does not match slice element type {}",
                            element, actual
                        ),
                    );
                }
            }
            Ty::Error => {}
            other => self.error(
                target.span,
                format!("alloc target must be a slice, found {other}"),
            ),
        }

        let count_ty = self.check_expr(count);
        if !count_ty.is_integer() && !count_ty.is_error() {
            self.error(
                count.span,
                format!("alloc count must be an integer, found {count_ty}"),
            );
        }

        if self.type_contains_slice(&info.ty)
            && let Some(region) = self.current_protect_region()
        {
            let destination = self.home_region_of(&info);
            self.check_region_escape(destination, &[region], target.span);
            self.set_place_regions(&info, &[region]);
        }

        Ty::Void
    }

    pub(crate) fn check_move(&mut self, value: &Expr) -> Ty {
        if !is_place(value) {
            self.error(value.span, "move requires a variable, field or element");
            return Ty::Error;
        }

        let info = self.lvalue_info(value);
        let Some(root) = info.root.clone() else {
            return info.ty;
        };
        let Some(path) = info.path.clone() else {
            return info.ty;
        };
        let Some(var) = self.lookup(&root) else {
            return info.ty;
        };

        let direction = var.direction;
        let initialized = var.initialized;
        let moved = path_is_moved(&var.moved, &path);
        let is_global = var.is_global;

        if is_global {
            self.error(
                value.span,
                format!("cannot give from global '{root}'; use clone(...)"),
            );
        } else if direction == Some(Direction::In) {
            self.error_readonly(
                value.span,
                format!("cannot give from '<-' parameter '{root}'"),
                &root,
                "declared as a '<-' parameter here",
            );
        } else if !initialized {
            self.error(
                value.span,
                format!("cannot give from uninitialized variable '{root}'"),
            );
        } else if moved {
            self.error_moved(
                value.span,
                format!("use of moved value '{root}'"),
                &root,
                &path,
            );
        } else if path.is_empty() || is_composite(&info.ty) {
            self.record_move(&root, &path, value.span);
        }
        info.ty
    }

    /// `clone(x)` is a deep copy. The source is read (so moved/uninitialized
    /// places are still rejected by `check_expr`) and stays live. When the type
    /// contains slices, the clone allocates fresh arena storage; region escape
    /// and the unguarded-allocation effect are handled by `collect_value_regions`
    /// and the effect prepass respectively.
    pub(crate) fn check_copy(&mut self, value: &Expr) -> Ty {
        let value_ty = self.check_expr(value);
        // Deep-cloning a value that contains a slice allocates in the current
        // arena, so it requires the same `unsafe`/`protect` context as `alloc`.
        if self.type_contains_slice(&value_ty) && self.unsafe_depth == 0 {
            self.error(
                value.span,
                "clone of a slice-containing value requires an 'unsafe' or 'protect' block",
            );
        }
        value_ty
    }

}
