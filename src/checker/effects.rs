use super::*;

pub(crate) struct FlowScanCtx<'a> {
    /// `<-` parameter name to its declaration index.
    pub(crate) params: &'a HashMap<String, usize>,
    /// Names of this function's `->` parameters.
    pub(crate) out_params: &'a HashSet<String>,
    /// Current fixpoint approximation of every function's durable summary.
    pub(crate) summaries: &'a HashMap<String, FlowSummary>,
}

impl FlowScanCtx<'_> {
    /// Sources carried by a name in the current scan iteration.
    fn sources(&self, name: &str, views: &ViewScanState) -> BTreeSet<ViewSource> {
        let mut borrowed = views.locals.get(name).cloned().unwrap_or_default();
        if let Some(loans) = views.out.get(name) {
            borrowed.extend(loans.iter().map(|loan| loan.source.clone()));
        }
        if let Some(index) = self.params.get(name) {
            borrowed.insert(ViewSource::whole(*index));
        }
        borrowed
    }

    /// Record that writing `target` may publish `sources` as views. The
    /// holder-relative slot is kept so a summary can name `out.a` instead of
    /// only the holder root.
    fn record_target(
        &self,
        target: &Expr,
        sources: BTreeSet<ViewSource>,
        state: &mut ViewScanState,
    ) {
        if sources.is_empty() {
            return;
        }
        let Some(root) = place_root(target) else {
            return;
        };
        let slot = place_path(target)
            .map(|path| relative_data_path(&path))
            .unwrap_or_default();
        if self.out_params.contains(&root) {
            let published = state.out.entry(root).or_default();
            for source in sources {
                published.insert(ViewOutLoan {
                    slot: slot.clone(),
                    source,
                });
            }
        } else if !self.params.contains_key(&root) {
            state.locals.entry(root).or_default().extend(sources);
        }
    }

    /// View sources published by one call, after its arguments were scanned.
    ///
    /// `arg_sources` is computed by the same expression visitor that records
    /// ownership, allocation and read effects, so no expression is traversed
    /// twice. Each source carries the path borrowed by the callee, composed
    /// with the path borrowed at this call site.
    fn call_sources(
        &self,
        name: &str,
        args: &[CallArg],
        arg_sources: &[BTreeSet<ViewSource>],
        state: &mut ViewScanState,
    ) -> BTreeSet<ViewSource> {
        if name == "view" {
            return arg_sources.first().cloned().unwrap_or_default();
        }
        let Some(summary) = self.summaries.get(name) else {
            return BTreeSet::new();
        };
        let mut borrowed = BTreeSet::new();
        for (index, path) in summary.view_returns_data_paths() {
            if let Some(sources) = arg_sources.get(index) {
                borrowed.extend(sources.iter().map(|source| source.extended_by(&path)));
            }
        }
        for (out_index, sources_by_path) in summary.view_out_data_paths() {
            let mut mapped = BTreeSet::new();
            for (index, path) in sources_by_path {
                if let Some(sources) = arg_sources.get(index) {
                    mapped.extend(sources.iter().map(|source| source.extended_by(&path)));
                }
            }
            if let Some(arg) = args.get(out_index) {
                self.record_target(&arg.value, mapped, state);
            }
        }
        borrowed
    }
}

/// Names owned by the compiler. They are the closed intrinsic set from
/// Intrinsics from `SINTAXE.md`; user code may not redeclare them.
pub fn intrinsic_names() -> &'static [&'static str] {
    &[
        "print",
        "eprint",
        "panic",
        "sqrt",
        "floor",
        "ceil",
        "fabs",
        "pow",
        "fmod",
        "len",
        "view",
        "callback",
        "read_file",
        "write_file",
        "read_stdin",
        "read_line",
        "print_int",
        "print_float",
        "printf",
        "format",
        "fmt::",
        "clock_time",
        "sleep_ms",
        "assert_eq",
        "addr_of",
        "deref",
        "ptr_offset",
        "ptr_is_null",
        "ptr_null",
        "ptr_cast",
        "sizeof",
        "alignof",
        "zeroed",
    ]
}

pub(crate) fn is_intrinsic_name(name: &str) -> bool {
    intrinsic_names().contains(&name)
}

pub(crate) fn direction_name(direction: Direction) -> &'static str {
    match direction {
        Direction::In => "<-",
        Direction::Out => "->",
        Direction::Inout => "<->",
    }
}

/// Scan a function body for allocation, ownership, read and view effects.
///
/// This is the single body visitor behind `FlowSummary`. `depth` counts
/// enclosing lexical `protect` blocks; allocations and calls at depth zero are
/// effects that a caller must cover with a `protect`. It returns the view
/// sources that may reach a `=>` result in this block.
pub(crate) fn scan_block_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    block: &Block,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    let mut returned = BTreeSet::new();
    for statement in &block.statements {
        returned.extend(scan_statement_effects(
            checker, ctx, statement, depth, scan, locals,
        ));
    }
    returned
}

pub(crate) fn scan_if_statement_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    condition: &Expr,
    then_block: &Block,
    else_branch: &Option<ElseBranch>,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    scan.record_reads(condition);
    scan_expr_effects(checker, ctx, condition, depth, scan, locals);
    let mut returned = scan_block_effects(checker, ctx, then_block, depth, scan, locals);
    match else_branch {
        Some(ElseBranch::Block(block)) => {
            returned.extend(scan_block_effects(checker, ctx, block, depth, scan, locals))
        }
        Some(ElseBranch::If(inner)) => returned.extend(scan_statement_effects(
            checker, ctx, inner, depth, scan, locals,
        )),
        None => {}
    }
    returned
}

pub(crate) fn scan_guard_statement_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    name: &str,
    ty: &Option<Type>,
    value: &Expr,
    body: &Block,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    scan.record_reads(value);
    scan_expr_effects(checker, ctx, value, depth, scan, locals);
    let inferred = ty
        .as_ref()
        .map(|ty| checker.resolve_type_pure(ty))
        .unwrap_or_else(|| checker.scan_expr_ty(value, locals));
    locals.insert(name.to_string(), inferred);
    // A guard scopes a resource, not a memory region: the body keeps
    // the current `protect` depth.
    scan_block_effects(checker, ctx, body, depth, scan, locals)
}

pub(crate) fn scan_return_statement_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    value: &Option<Expr>,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    if let Some(value) = value {
        scan.produces_result = true;
        scan.produced_places
            .insert(("result".to_string(), DataPath::default()));
        if scan.returns_composite
            && let (Some(root), Some(path)) = (place_root(value), place_path(value))
        {
            scan.moved_places.insert((root, relative_data_path(&path)));
        }
        scan.record_reads(value);
        scan_expr_effects(checker, ctx, value, depth, scan, locals)
    } else {
        BTreeSet::new()
    }
}

pub(crate) fn scan_let_statement_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    name: &str,
    ty: &Option<Type>,
    value: &Option<Expr>,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    let borrowed = value
        .as_ref()
        .map(|value| {
            scan.record_reads(value);
            scan_expr_effects(checker, ctx, value, depth, scan, locals)
        })
        .unwrap_or_default();
    scan.views.locals.insert(name.to_string(), borrowed);
    let inferred = ty
        .as_ref()
        .map(|ty| checker.resolve_type_pure(ty))
        .or_else(|| {
            value
                .as_ref()
                .map(|value| checker.scan_expr_ty(value, locals))
        });
    if let Some(ty) = inferred {
        locals.insert(name.to_string(), ty);
    }
    BTreeSet::new()
}

pub(crate) fn scan_for_each_statement_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    index: &Option<String>,
    variable: &str,
    iterable: &Expr,
    body: &Block,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    scan.record_reads(iterable);
    scan_expr_effects(checker, ctx, iterable, depth, scan, locals);
    let element = match checker.scan_expr_ty(iterable, locals) {
        Ty::Slice(element) => *element,
        _ => Ty::Error,
    };
    if let Some(index) = index {
        if index != "_" {
            locals.insert(index.clone(), Ty::U64);
        }
    }
    locals.insert(variable.to_string(), element);
    scan_block_effects(checker, ctx, body, depth, scan, locals)
}

pub(crate) fn scan_statement_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    statement: &Stmt,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    match &statement.kind {
        StmtKind::Let {
            name, ty, value, ..
        } => {
            scan_let_statement_effects(checker, ctx, name, ty, value, depth, scan, locals)
        }
        StmtKind::Assign { target, value, .. } => {
            scan.record_reads(target);
            scan.record_reads(value);
            if let (Some(root), Some(path)) = (place_root(target), place_path(target)) {
                let path = relative_data_path(&path);
                scan.written_places.insert((root.clone(), path.clone()));
                if ctx.out_params.contains(&root) {
                    scan.produces_result = true;
                    scan.produced_places.insert((root, path));
                }
            }
            scan_expr_effects(checker, ctx, target, depth, scan, locals);
            let borrowed = scan_expr_effects(checker, ctx, value, depth, scan, locals);
            ctx.record_target(target, borrowed, &mut scan.views);
            BTreeSet::new()
        }
        StmtKind::Expr(expr) => {
            scan.record_reads(expr);
            scan_expr_effects(checker, ctx, expr, depth, scan, locals);
            BTreeSet::new()
        }
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            scan_if_statement_effects(checker, ctx, condition, then_block, else_branch, depth, scan, locals)
        }
        StmtKind::While { condition, body } => {
            scan.record_reads(condition);
            scan_expr_effects(checker, ctx, condition, depth, scan, locals);
            scan_block_effects(checker, ctx, body, depth, scan, locals)
        }
        StmtKind::ForRange {
            variable,
            start,
            end,
            body,
        } => {
            scan.record_reads(start);
            scan.record_reads(end);
            scan_expr_effects(checker, ctx, start, depth, scan, locals);
            scan_expr_effects(checker, ctx, end, depth, scan, locals);
            locals.insert(variable.clone(), Ty::U64);
            scan_block_effects(checker, ctx, body, depth, scan, locals)
        }
        StmtKind::ForEach {
            index,
            variable,
            iterable,
            body,
            ..
        } => {
            scan_for_each_statement_effects(checker, ctx, index, variable, iterable, body, depth, scan, locals)
        }
        StmtKind::Protect(block) => {
            scan_block_effects(checker, ctx, block, depth + 1, scan, locals)
        }
        StmtKind::Region(block) => scan_block_effects(checker, ctx, block, depth + 1, scan, locals),
        StmtKind::Unsafe(block) => scan_block_effects(checker, ctx, block, depth + 1, scan, locals),
        StmtKind::Guard {
            name,
            ty,
            value,
            body,
        } => {
            scan_guard_statement_effects(checker, ctx, name, ty, value, body, depth, scan, locals)
        }
        StmtKind::Return(value) => {
            scan_return_statement_effects(checker, ctx, value, depth, scan, locals)
        }
        StmtKind::Continue | StmtKind::Break => BTreeSet::new(),
        StmtKind::Splice(expr) => {
            scan_expr_effects(checker, ctx, expr, depth, scan, locals);
            BTreeSet::new()
        }
    }
}

pub(crate) fn scan_call_expr_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    callee: &Expr,
    args: &[CallArg],
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    let callee_name = if let ExprKind::Ident(name) = &callee.kind
        && !locals.contains_key(name)
        && checker.lookup(name).is_none()
    {
        Some(name.clone())
    } else {
        scan_expr_effects(checker, ctx, callee, depth, scan, locals);
        None
    };
    if let Some(name) = &callee_name {
        scan.calls.insert(name.clone());
        if depth == 0 {
            scan.unguarded_deps.push(name.clone());
            if matches!(
                name.as_str(),
                "read_file" | "read_stdin" | "read_line" | "format"
            ) {
                scan.direct_alloc = true;
            }
        }
        scan.call_args.push(CallSiteScan {
            callee: name.clone(),
            args: args
                .iter()
                .map(|arg| {
                    let place = place_root(&arg.value).zip(place_path(&arg.value));
                    (
                        arg.direction,
                        place.map(|(root, path)| (root, relative_data_path(&path))),
                    )
                })
                .collect(),
        });
    }
    let mut arg_sources = Vec::with_capacity(args.len());
    for arg in args {
        arg_sources.push(scan_expr_effects(
            checker, ctx, &arg.value, depth, scan, locals,
        ));
    }
    callee_name
        .map(|name| ctx.call_sources(&name, args, &arg_sources, &mut scan.views))
        .unwrap_or_default()
}

pub(crate) fn scan_alloc_expr_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    target: &Expr,
    count: &Expr,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    if depth == 0 {
        scan.direct_alloc = true;
    }
    if let (Some(root), Some(path)) = (place_root(target), place_path(target)) {
        let path = relative_data_path(&path);
        scan.initialized_places.insert((root.clone(), path.clone()));
        if ctx.out_params.contains(&root) {
            scan.produces_result = true;
            scan.produced_places.insert((root, path));
        }
    }
    scan_expr_effects(checker, ctx, target, depth, scan, locals);
    scan_expr_effects(checker, ctx, count, depth, scan, locals);
    BTreeSet::new()
}

pub(crate) fn scan_member_expr_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    base: &Expr,
    field: &str,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    let relative = DataPath::new("").field(field);
    scan_expr_effects(checker, ctx, base, depth, scan, locals)
        .into_iter()
        .map(|source| source.extended_by(&relative))
        .collect()
}

pub(crate) fn scan_index_expr_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    base: &Expr,
    index: &Expr,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    let mut borrowed: BTreeSet<ViewSource> =
        scan_expr_effects(checker, ctx, base, depth, scan, locals)
            .into_iter()
            .map(|source| source.extended_by(&index_data_path(index)))
            .collect();
    borrowed.extend(scan_expr_effects(checker, ctx, index, depth, scan, locals));
    borrowed
}

pub(crate) fn scan_expr_effects(
    checker: &Checker,
    ctx: &FlowScanCtx<'_>,
    expr: &Expr,
    depth: usize,
    scan: &mut FunctionScan,
    locals: &mut HashMap<String, Ty>,
) -> BTreeSet<ViewSource> {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::String(_) => BTreeSet::new(),
        ExprKind::GenericType { .. } => BTreeSet::new(),
        ExprKind::Await(inner) => scan_expr_effects(checker, ctx, inner, depth, scan, locals),
        ExprKind::Ident(name) => ctx.sources(name, &scan.views),
        ExprKind::SliceLiteral { elements, .. } => {
            let mut borrowed = BTreeSet::new();
            for element in elements {
                borrowed.extend(scan_expr_effects(
                    checker, ctx, element, depth, scan, locals,
                ));
            }
            borrowed
        }
        ExprKind::InterfaceLiteral { fields, .. } => {
            let mut borrowed = BTreeSet::new();
            for field in fields {
                borrowed.extend(scan_expr_effects(
                    checker,
                    ctx,
                    &field.value,
                    depth,
                    scan,
                    locals,
                ));
            }
            borrowed
        }
        ExprKind::ArrayLiteral { kind, .. } => {
            let mut borrowed = BTreeSet::new();
            match kind {
                ArrayLiteralKind::Repeated(value, _) => {
                    borrowed.extend(scan_expr_effects(checker, ctx, value, depth, scan, locals));
                }
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        borrowed.extend(scan_expr_effects(
                            checker, ctx, element, depth, scan, locals,
                        ));
                    }
                }
            }
            borrowed
        }
        ExprKind::Unary { operand, .. } => {
            scan_expr_effects(checker, ctx, operand, depth, scan, locals)
        }
        ExprKind::Binary { left, right, .. } => {
            let mut borrowed = scan_expr_effects(checker, ctx, left, depth, scan, locals);
            borrowed.extend(scan_expr_effects(checker, ctx, right, depth, scan, locals));
            borrowed
        }
        ExprKind::Cast { expr, .. } => scan_expr_effects(checker, ctx, expr, depth, scan, locals),
        ExprKind::Call { callee, args, .. } => {
            scan_call_expr_effects(checker, ctx, callee, args, depth, scan, locals)
        }
        ExprKind::Alloc { target, count, .. } => {
            scan_alloc_expr_effects(checker, ctx, target, count, depth, scan, locals)
        }
        ExprKind::Move(value) => {
            if let (Some(root), Some(path)) = (place_root(value), place_path(value)) {
                scan.moved_places.insert((root, relative_data_path(&path)));
            }
            scan_expr_effects(checker, ctx, value, depth, scan, locals)
        }
        ExprKind::Copy(value) => {
            let value_ty = checker.scan_expr_ty(value, locals);
            if checker.type_contains_slice(&value_ty) {
                scan.clone_direct = true;
                if depth == 0 {
                    scan.direct_alloc = true;
                }
            }
            scan_expr_effects(checker, ctx, value, depth, scan, locals);
            // A clone owns its own storage; it cannot extend a source loan.
            BTreeSet::new()
        }
        ExprKind::Member { base, field } => {
            scan_member_expr_effects(checker, ctx, base, field, depth, scan, locals)
        }
        ExprKind::Comptime(base) => scan_expr_effects(checker, ctx, base, depth, scan, locals),
        ExprKind::Index { base, index } => {
            scan_index_expr_effects(checker, ctx, base, index, depth, scan, locals)
        }
        ExprKind::Quote(_) | ExprKind::Unquote(_) => BTreeSet::new(),
    }
}
