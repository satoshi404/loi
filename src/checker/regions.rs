use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // protect regions and escape analysis
    // ------------------------------------------------------------------
    pub(crate) fn current_region(&self) -> Option<usize> {
        self.region_stack.last().copied()
    }

    /// Innermost active `protect` region, ignoring lexical blocks nested inside
    /// it. `alloc` outside every `protect` is not tracked as arena storage: it
    /// is either rejected by the unguarded-allocator analysis or belongs to the
    /// caller's arena.
    pub(crate) fn current_protect_region(&self) -> Option<usize> {
        self.region_stack.iter().rev().copied().find(|region| {
            matches!(
                self.region_kinds.get(*region),
                Some(RegionKind::Protect) | Some(RegionKind::Region)
            )
        })
    }

    pub(crate) fn begin_region(&mut self, kind: RegionKind, origin: Option<Span>) -> usize {
        let id = self.region_parents.len();
        self.region_parents.push(self.current_region());
        self.region_kinds.push(kind);
        self.region_origins.push(origin);
        self.region_stack.push(id);
        id
    }

    /// Close `region`, asserting that it is the innermost active region.
    ///
    /// Taints that point into this region are dropped: any value that could
    /// still be reached after the block ends was already rejected as an escape
    /// at the assignment that created it.
    pub(crate) fn end_region(&mut self, region: usize) {
        debug_assert_eq!(self.current_region(), Some(region));
        self.region_stack.pop();
        for scope in self.scopes.iter_mut().rev() {
            for info in scope.values_mut() {
                info.taints.retain(|taint| taint.region != region);
            }
        }
    }

    /// True when `home` is `ancestor` or a nested region inside it.
    ///
    /// The function scope is represented by `None` and is never inside a
    /// lexical `protect` region.
    pub(crate) fn region_within(&self, home: Option<usize>, ancestor: usize) -> bool {
        let Some(mut region) = home else {
            return false;
        };
        loop {
            if region == ancestor {
                return true;
            }
            match self.region_parents.get(region).copied().flatten() {
                Some(parent) => region = parent,
                None => return false,
            }
        }
    }

    /// Reject storing block- or `protect`-local storage outside the region
    /// that owns it.
    pub(crate) fn check_region_escape(
        &mut self,
        destination: Option<usize>,
        regions: &[usize],
        span: Span,
    ) {
        for region in regions {
            if !self.region_within(destination, *region) {
                // `region` blocks are region-based: allocations are allowed to
                // escape the block and live until the enclosing function returns.
                if self.region_kinds.get(*region) == Some(&RegionKind::Region) {
                    continue;
                }
                let (message, label) = match self.region_kinds.get(*region) {
                    Some(RegionKind::Protect) => (
                        "value allocated inside 'protect' escapes the block".to_string(),
                        "allocated in this 'protect' block",
                    ),
                    _ => (
                        "slice literal storage escapes the block that created it; keep it in a variable declared in the same block".to_string(),
                        "allocated in this block",
                    ),
                };
                let origin = self.region_origins.get(*region).copied().flatten();
                let mut diagnostic =
                    Diagnostic::from_error(message, span).with_label("escapes here");
                if let Some(origin) = origin {
                    diagnostic = diagnostic.with_secondary(origin, label);
                }
                self.diagnostics.push(diagnostic);
                return;
            }
        }
    }

    /// Allocate a fresh protect region for a `protect` body.
    pub(crate) fn enter_protect(&mut self, span: Span) -> usize {
        self.begin_region(RegionKind::Protect, Some(span))
    }

    pub(crate) fn leave_protect(&mut self, region: usize) {
        self.end_region(region);
    }

    /// Regions of protect-local allocations reachable through an expression.
    pub(crate) fn value_regions(&self, expr: &Expr) -> Vec<usize> {
        let mut regions = Vec::new();
        self.collect_value_regions(expr, &mut regions);
        regions.sort_unstable();
        regions.dedup();
        regions
    }

    pub(crate) fn collect_call_regions(&self, callee: &Expr, args: &[CallArg], regions: &mut Vec<usize>) {
        // `Choice.Variant(value)` stores the argument in the payload, so the
        // result carries whatever regions the argument carries.
        if let ExprKind::Member { base, .. } = &callee.kind
            && let ExprKind::Ident(choice) = &base.kind
            && self.choices.contains_key(choice)
        {
            for arg in args {
                self.collect_value_regions(&arg.value, regions);
            }
        }
        if let ExprKind::Ident(name) = &callee.kind
            && name == "view"
            && let Some(source) = args.first()
        {
            self.collect_value_regions(&source.value, regions);
        }
        if let ExprKind::Ident(name) = &callee.kind
            && let Some(returns) =
                self.summary(name).map(FlowSummary::view_returns_data_paths)
            && matches!(self.functions.get(name), Some(sig) if matches!(sig.return_type, Ty::Slice(_)))
        {
            for (index, _) in returns {
                if let Some(arg) = args.get(index) {
                    self.collect_value_regions(&arg.value, regions);
                }
            }
        }
        if let ExprKind::Ident(name) = &callee.kind
            && matches!(
                name.as_str(),
                "read_file" | "read_stdin" | "read_line" | "format" | "fmt::"
            )
            && let Some(region) = self.current_protect_region()
        {
            regions.push(region);
        }
        // A callee's allocations belong to the caller's protect region,
        // not to a lexical protect inside the callee. Escape through a
        // callee is diagnosed at the callee's `return`/`out`.
        //
        // Composite results may also carry data moved out of a consumed
        // `inout` argument; propagate those regions conservatively.
        // A callee that recursively clones slice-containing values
        // allocates its result in the caller's active arena, which
        // must be a `protect` region that outlives the result.
        if let ExprKind::Ident(name) = &callee.kind
            && self
                .summary(name)
                .is_some_and(|summary| summary.clone_allocations)
            && let Some(region) = self.current_protect_region()
        {
            regions.push(region);
        }
        // An allocating callee without its own `protect` allocates in
        // the caller's active region. A slice-containing result points
        // into that region even though the allocation happened across
        // the call boundary.
        if let ExprKind::Ident(name) = &callee.kind
            && self
                .summary(name)
                .is_some_and(|summary| summary.unguarded_allocations)
            && self
                .functions
                .get(name)
                .is_some_and(|signature| self.type_contains_slice(&signature.return_type))
            && let Some(region) = self.current_protect_region()
        {
            regions.push(region);
        }
        if let ExprKind::Ident(name) = &callee.kind
            && let Some(signature) = self.functions.get(name)
            && self.type_contains_slice(&signature.return_type)
            && let Some(consumed) = self.summary(name).map(|summary| {
                (0..signature.params.len())
                    .map(|index| summary.move_paths(index).clone())
                    .collect::<Vec<_>>()
            })
        {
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
                    self.collect_value_regions(&arg.value, regions);
                }
            }
        }
    }

    pub(crate) fn collect_value_regions(&self, expr: &Expr, regions: &mut Vec<usize>) {
        match &expr.kind {
            ExprKind::GenericType { .. } => {}
            ExprKind::Ident(name) => {
                if let Some(var) = self.lookup(name) {
                    regions.extend(var.taints.iter().map(|taint| taint.region));
                }
            }
            ExprKind::Member { base, .. } | ExprKind::Index { base, .. } => {
                if let (Some(root), Some(path)) = (place_root(expr), place_path(expr)) {
                    if let Some(var) = self.lookup(&root) {
                        let path = relative_data_path(&path);
                        for taint in &var.taints {
                            if taint.path.may_overlap(&path) {
                                regions.push(taint.region);
                            }
                        }
                    }
                } else {
                    self.collect_value_regions(base, regions);
                    if let ExprKind::Index { index, .. } = &expr.kind {
                        self.collect_value_regions(index, regions);
                    }
                }
            }
            ExprKind::Unary { operand, .. } | ExprKind::Cast { expr: operand, .. } => {
                self.collect_value_regions(operand, regions);
            }
            ExprKind::Binary { left, right, .. } => {
                self.collect_value_regions(left, regions);
                self.collect_value_regions(right, regions);
            }
            ExprKind::Call { callee, args, .. } => {
                self.collect_call_regions(callee, args, regions);
            }
            ExprKind::Alloc { .. } => {}
            ExprKind::Move(value) => self.collect_value_regions(value, regions),
            ExprKind::Await(value) => self.collect_value_regions(value, regions),
            ExprKind::Copy(value) => {
                // A deep clone owns fresh storage and never aliases the source,
                // so it does not inherit the source's region taints. The new
                // storage belongs to the innermost `protect` region active at
                // the clone site.
                let value_ty = self.scan_expr_ty(value, &HashMap::new());
                if self.type_contains_slice(&value_ty)
                    && let Some(region) = self.current_protect_region()
                {
                    regions.push(region);
                }
            }
            ExprKind::InterfaceLiteral { fields, .. } => {
                for field in fields {
                    self.collect_value_regions(&field.value, regions);
                }
            }
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::String(_) => {}
            ExprKind::SliceLiteral { elements, .. } => {
                // A non-empty literal's backing array has automatic storage in
                // the enclosing lexical block, so it must not escape. An empty
                // literal allocates nothing: the C backend emits `{ NULL, 0 }`,
                // which is safe to store anywhere (runtime indexing checks the
                // length before dereferencing). Only element expressions can
                // still carry regions. String literals are static and
                // deliberately do not reach this branch.
                if !elements.is_empty()
                    && let Some(region) = self.current_region()
                {
                    regions.push(region);
                }
                for element in elements {
                    self.collect_value_regions(element, regions);
                }
            }
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => {
                    let value_ty = self.scan_expr_ty(value, &HashMap::new());
                    if self.type_contains_slice(&value_ty)
                        && let Some(region) = self.current_protect_region()
                    {
                        regions.push(region);
                    }
                    self.collect_value_regions(value, regions);
                }
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.collect_value_regions(element, regions);
                    }
                }
            },
            ExprKind::Comptime(inner) => self.collect_value_regions(inner, regions),
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {}
        }
    }

    // ------------------------------------------------------------------
    // slice views and their lexical loans
    // ------------------------------------------------------------------

    /// Add a loan on the storage reached by `source` to every scope until the
    /// root variable is found. Used when a view escapes through a `return`.
    pub(crate) fn add_loan(&mut self, source: &str, path: &str, span: Span) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(source)
                && !info.views.iter().any(|loan| {
                    loan.source == source
                        && loan.path == relative_data_path(path)
                        && loan.slot.is_whole()
                        && loan.span == span
                })
            {
                info.views.push(ViewLoan {
                    source: source.to_string(),
                    path: relative_data_path(path),
                    slot: DataPath::default(),
                    span,
                });
                return;
            }
        }
    }

    pub(crate) fn normalize_views(mut loans: Vec<ViewLoan>) -> Vec<ViewLoan> {
        loans.sort_by_key(|loan| {
            (
                loan.source.clone(),
                loan.path.clone(),
                loan.slot.clone(),
                loan.span.line,
                loan.span.column,
            )
        });
        loans.dedup_by(|left, right| {
            left.source == right.source
                && left.path == right.path
                && left.slot == right.slot
                && left.span == right.span
        });
        loans
    }

    /// Loans carried by a value. A `view(...)` call borrows its first argument;
    /// a flow that returns a borrowed view borrows the matching arguments.
    pub(crate) fn value_views(&self, expr: &Expr) -> Vec<ViewLoan> {
        let mut loans = Vec::new();
        self.collect_value_views(expr, &mut loans);
        Self::normalize_views(loans)
    }

    pub(crate) fn collect_value_views(&self, expr: &Expr, loans: &mut Vec<ViewLoan>) {
        match &expr.kind {
            ExprKind::GenericType { .. } => {}
            ExprKind::Ident(name) => {
                if let Some(var) = self.lookup(name) {
                    loans.extend(var.views.iter().cloned());
                }
            }
            ExprKind::Member { .. } | ExprKind::Index { .. } => {
                if let (Some(root), Some(path)) = (place_root(expr), place_path(expr)) {
                    if let Some(var) = self.lookup(&root) {
                        for loan in &var.views {
                            // `path` selects a slot in the holder, not in the
                            // borrowed source. Normalize the slot to the value
                            // selected by this expression.
                            if let Some(slot) = path_suffix(&loan.slot, &path) {
                                let mut loan = loan.clone();
                                loan.slot = slot;
                                loans.push(loan);
                            }
                        }
                    }
                } else if let ExprKind::Member { base, .. } = &expr.kind {
                    self.collect_value_views(base, loans);
                } else if let ExprKind::Index { base, index } = &expr.kind {
                    self.collect_value_views(base, loans);
                    self.collect_value_views(index, loans);
                }
            }
            ExprKind::Call { callee, args, .. } => {
                let ExprKind::Ident(name) = &callee.kind else {
                    return;
                };
                if name == "view" {
                    if let Some(source) = args.first() {
                        self.collect_view_source(&source.value, loans);
                    }
                    return;
                }
                if let Some(returns) = self.summary(name).map(FlowSummary::view_returns_data_paths)
                {
                    for (index, _) in returns {
                        if let Some(arg) = args.get(index) {
                            self.collect_view_source(&arg.value, loans);
                        }
                    }
                }
            }
            ExprKind::Unary { operand, .. }
            | ExprKind::Cast { expr: operand, .. }
            | ExprKind::Comptime(operand) => self.collect_value_views(operand, loans),
            ExprKind::Binary { left, right, .. } => {
                self.collect_value_views(left, loans);
                self.collect_value_views(right, loans);
            }
            ExprKind::InterfaceLiteral { fields, .. } => {
                for field in fields {
                    self.collect_value_views(&field.value, loans);
                }
            }
            ExprKind::SliceLiteral { elements, .. } => {
                for element in elements {
                    self.collect_value_views(element, loans);
                }
            }
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => {
                    self.collect_value_views(value, loans);
                }
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.collect_value_views(element, loans);
                    }
                }
            },
            ExprKind::Move(value) => self.collect_value_views(value, loans),
            ExprKind::Await(value) => self.collect_value_views(value, loans),
            // A clone owns fresh storage and never aliases the source.
            ExprKind::Copy(_) => {}
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::String(_)
            | ExprKind::Alloc { .. } => {}
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {}
        }
    }

    /// Collect loans already carried by `expr` and record that its own storage
    /// is now borrowed as well.
    pub(crate) fn collect_view_source(&self, expr: &Expr, loans: &mut Vec<ViewLoan>) {
        self.collect_value_views(expr, loans);
        if let (Some(root), Some(path)) = (place_root(expr), place_path(expr))
            && self.lookup(&root).is_some()
        {
            loans.push(ViewLoan {
                source: root,
                path: relative_data_path(&path),
                slot: DataPath::default(),
                span: expr.span,
            });
        }
    }

    pub(crate) fn set_variable_views(&mut self, name: &str, loans: &[ViewLoan]) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(name) {
                info.views = loans.to_vec();
                return;
            }
        }
    }

    pub(crate) fn set_place_views(&mut self, place: &LvalueInfo, loans: &[ViewLoan]) {
        let Some(root) = place.root.as_deref() else {
            return;
        };
        let Some(path) = place.path.as_deref() else {
            return;
        };
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(root) {
                // Only loans stored in the overwritten slot are released.
                // `loan.path` describes the *source*, so it must not be used
                // here: writing `s.b` does not kill a view stored in `s.a`.
                let place = relative_data_path(path);
                info.views.retain(|loan| !loan.slot.may_overlap(&place));
                let relocated = loans.iter().map(|loan| {
                    let mut loan = loan.clone();
                    loan.slot = place.append_relative(&loan.slot);
                    loan
                });
                info.views.extend(relocated);
                return;
            }
        }
    }

    /// Reject a write, move or mutable borrow while a live view aliases the
    /// same storage. Loans live on view variables, so they disappear with the
    /// scope that declared the view.
    pub(crate) fn check_view_source(&mut self, root: &str, path: &str, span: Span) -> bool {
        let mut conflict = None;
        'outer: for scope in &self.scopes {
            for info in scope.values() {
                let place = relative_data_path(path);
                for loan in &info.views {
                    if loan.source == root && loan.path.may_overlap(&place) {
                        conflict = Some(loan.clone());
                        break 'outer;
                    }
                }
            }
        }
        let Some(loan) = conflict else {
            return false;
        };
        let place = append_relative_path(root, path);
        let mut diagnostic = Diagnostic::from_error(
            format!("cannot write to '{place}': it is borrowed by a slice view"),
            span,
        )
        .with_label("write here");
        diagnostic = diagnostic.with_secondary(loan.span, "view created here");
        self.diagnostics.push(diagnostic);
        true
    }

    /// Attach the regions of `value` to a destination place.
    pub(crate) fn set_place_regions(&mut self, place: &LvalueInfo, regions: &[usize]) {
        let Some(root) = place.root.as_deref() else {
            return;
        };
        let Some(path) = place.path.as_deref() else {
            return;
        };
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(root) {
                let path = relative_data_path(path);
                info.taints.retain(|taint| !taint.path.may_overlap(&path));
                for region in regions {
                    info.taints.push(RegionTaint {
                        path: path.clone(),
                        region: *region,
                    });
                }
                return;
            }
        }
    }

    /// Add regions to a place without discarding regions already attached.
    pub(crate) fn add_place_regions(&mut self, place: &LvalueInfo, regions: &[usize]) {
        let Some(root) = place.root.as_deref() else {
            return;
        };
        let Some(path) = place.path.as_deref() else {
            return;
        };
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(root) {
                let path = relative_data_path(path);
                for region in regions {
                    if !info
                        .taints
                        .iter()
                        .any(|taint| taint.path == path && taint.region == *region)
                    {
                        info.taints.push(RegionTaint {
                            path: path.clone(),
                            region: *region,
                        });
                    }
                }
                return;
            }
        }
    }

    pub(crate) fn set_variable_regions(&mut self, name: &str, regions: &[usize]) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(name) {
                info.taints.clear();
                for region in regions {
                    info.taints.push(RegionTaint {
                        path: DataPath::default(),
                        region: *region,
                    });
                }
                return;
            }
        }
    }

    pub(crate) fn home_region_of(&self, info: &LvalueInfo) -> Option<usize> {
        info.root
            .as_deref()
            .and_then(|root| self.lookup(root))
            .and_then(|var| var.home_region)
    }

    /// Whether giving a place transfers ownership out of its root.
    ///
    /// Giving a whole variable keeps the historical "explicit transfer" rule,
    /// even for scalars. Giving a sub-place only consumes when that sub-place
    /// owns non-copyable data; scalar fields and elements are copied implicitly.
    pub(crate) fn move_consumes_place(&self, ty: &Ty, path: &DataPath) -> bool {
        if path.is_whole() {
            return true;
        }
        match self.type_at_path(ty, path) {
            Some(actual) => is_composite(&actual),
            None => true,
        }
    }

    /// Resolve the type of a typed root-relative ownership path.
    pub(crate) fn type_at_path(&self, ty: &Ty, path: &DataPath) -> Option<Ty> {
        let mut current = ty.clone();
        for segment in &path.segments {
            current = match segment {
                PathSegment::Field(field) => match &current {
                    Ty::Slice(_) if field == "len" => Ty::U64,
                    Ty::Named(name) => {
                        let info = self.interfaces.get(name)?;
                        let index = *info.field_index.get(field)?;
                        info.fields[index].ty.clone()
                    }
                    Ty::Choice(name) => {
                        self.choices.get(name)?.variants.get(field)?.ty.clone()?
                    }
                    _ => return None,
                },
                PathSegment::Index(_) | PathSegment::UnknownTail => match current {
                    Ty::Slice(element) | Ty::Array(element, _) => *element,
                    _ => return None,
                },
            };
        }
        Some(current)
    }

    pub(crate) fn reject_implicit_copy(&mut self, value: &Expr, value_ty: &Ty) {
        // `Choice.Variant` is a constructor, not a field read of a place.
        let variant_reference = matches!(
            &value.kind,
            ExprKind::Member { base, .. }
                if matches!(&base.kind, ExprKind::Ident(name) if self.choices.contains_key(name))
        );
        if is_place(value) && !variant_reference && is_composite(value_ty) {
            let message = if matches!(value_ty, Ty::Task(_)) {
                "cannot copy a Task; await it once instead".to_string()
            } else {
                format!("cannot copy {value_ty} implicitly; use give(...) or clone(...)")
            };
            self.error(value.span, message);
        }
    }

    pub(crate) fn snapshot(&self) -> Vec<HashMap<String, ControlState>> {
        self.scopes
            .iter()
            .map(|scope| {
                scope
                    .iter()
                    .map(|(name, info)| {
                        (
                            name.clone(),
                            ControlState {
                                initialized: info.initialized,
                                moved: info.moved.clone(),
                                taints: info.taints.clone(),
                                views: info.views.clone(),
                            },
                        )
                    })
                    .collect()
            })
            .collect()
    }

    pub(crate) fn restore(&mut self, snapshot: &[HashMap<String, ControlState>]) {
        for (scope, saved) in self.scopes.iter_mut().zip(snapshot) {
            for (name, state) in saved {
                if let Some(info) = scope.get_mut(name) {
                    info.initialized = state.initialized;
                    info.moved = state.moved.clone();
                    info.taints = state.taints.clone();
                    info.views = state.views.clone();
                }
            }
        }
    }

    /// Fold the `break`/`continue` states collected since `start` into the
    /// current control state. Loop statements call this before joining the
    /// pre-loop state, so a move on an early-exit path remains visible after
    /// the loop.
    pub(crate) fn join_loop_exits(&mut self, start: usize) {
        let exits: Vec<_> = self.loop_exit_states.drain(start..).collect();
        let mut acc = self.snapshot();
        for exit in exits {
            self.restore(&acc);
            let current = self.snapshot();
            self.merge_states(&current, &exit);
            acc = self.snapshot();
        }
    }

    /// Join two control-flow paths.
    ///
    /// A variable is initialized only if it is initialized on both paths. Move
    /// state is the union of both paths, which is conservative: a value moved on
    /// either path is treated as dead afterwards.
    pub(crate) fn merge_states(
        &mut self,
        left: &[HashMap<String, ControlState>],
        right: &[HashMap<String, ControlState>],
    ) {
        for (index, scope) in self.scopes.iter_mut().enumerate() {
            for (name, info) in scope.iter_mut() {
                let Some(left_state) = left.get(index).and_then(|saved| saved.get(name)) else {
                    continue;
                };
                let Some(right_state) = right.get(index).and_then(|saved| saved.get(name)) else {
                    continue;
                };
                info.initialized = left_state.initialized && right_state.initialized;
                let mut moved = left_state.moved.clone();
                for (path, span) in &right_state.moved {
                    moved.entry(path.clone()).or_insert(*span);
                }
                info.moved = moved;
                let mut taints = left_state.taints.clone();
                for taint in &right_state.taints {
                    if !taints.iter().any(|existing| {
                        existing.path == taint.path && existing.region == taint.region
                    }) {
                        taints.push(taint.clone());
                    }
                }
                info.taints = taints;
                let mut views = left_state.views.clone();
                for loan in &right_state.views {
                    if !views.iter().any(|existing| {
                        existing.source == loan.source
                            && existing.path == loan.path
                            && existing.slot == loan.slot
                            && existing.span == loan.span
                    }) {
                        views.push(loan.clone());
                    }
                }
                info.views = views;
            }
        }
    }
}
