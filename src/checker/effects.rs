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
            let borrowed = value
                .as_ref()
                .map(|value| {
                    scan.record_reads(value);
                    scan_expr_effects(checker, ctx, value, depth, scan, locals)
                })
                .unwrap_or_default();
            scan.views.locals.insert(name.clone(), borrowed);
            let inferred = ty
                .as_ref()
                .map(|ty| checker.resolve_type_pure(ty))
                .or_else(|| {
                    value
                        .as_ref()
                        .map(|value| checker.scan_expr_ty(value, locals))
                });
            if let Some(ty) = inferred {
                locals.insert(name.clone(), ty);
            }
            BTreeSet::new()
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
            locals.insert(variable.clone(), element);
            scan_block_effects(checker, ctx, body, depth, scan, locals)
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
            scan.record_reads(value);
            scan_expr_effects(checker, ctx, value, depth, scan, locals);
            let inferred = ty
                .as_ref()
                .map(|ty| checker.resolve_type_pure(ty))
                .unwrap_or_else(|| checker.scan_expr_ty(value, locals));
            locals.insert(name.clone(), inferred);
            // A guard scopes a resource, not a memory region: the body keeps
            // the current `protect` depth.
            scan_block_effects(checker, ctx, body, depth, scan, locals)
        }
        StmtKind::Return(value) => {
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
        StmtKind::Continue | StmtKind::Break => BTreeSet::new(),
        StmtKind::Splice(expr) => {
            scan_expr_effects(checker, ctx, expr, depth, scan, locals);
            BTreeSet::new()
        }
    }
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
            let callee_name = if let ExprKind::Ident(name) = &callee.kind {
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
        ExprKind::Alloc { target, count, .. } => {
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
            let relative = DataPath::new("").field(field);
            scan_expr_effects(checker, ctx, base, depth, scan, locals)
                .into_iter()
                .map(|source| source.extended_by(&relative))
                .collect()
        }
        ExprKind::Comptime(base) => scan_expr_effects(checker, ctx, base, depth, scan, locals),
        ExprKind::Index { base, index } => {
            let mut borrowed: BTreeSet<ViewSource> =
                scan_expr_effects(checker, ctx, base, depth, scan, locals)
                    .into_iter()
                    .map(|source| source.extended_by(&index_data_path(index)))
                    .collect();
            borrowed.extend(scan_expr_effects(checker, ctx, index, depth, scan, locals));
            borrowed
        }
        ExprKind::Quote(_) | ExprKind::Unquote(_) => BTreeSet::new(),
    }
}

/// Append one component to a root-relative ownership path.
///
/// The empty path is the whole variable. `field` adds `.field`, and components
/// that already start with `[` (element accesses) are appended verbatim.
pub(crate) fn append_path(base: &str, component: &str) -> String {
    if component.starts_with('[') {
        format!("{base}{component}")
    } else if base.is_empty() {
        component.to_string()
    } else {
        format!("{base}.{component}")
    }
}

/// Append a relative path made of whole components. The relative part has no
/// leading separator, so a field needs a dot.
pub(crate) fn append_relative_path(base: &str, relative: &str) -> String {
    if relative.is_empty() {
        base.to_string()
    } else {
        append_path(base, relative)
    }
}

/// Convert a root-relative string at a legacy boundary into a typed path.
pub(crate) fn relative_data_path(relative: &str) -> DataPath {
    DataPath::from_relative("", relative)
}

pub(crate) fn path_is_ancestor(ancestor: &str, path: &DataPath) -> bool {
    relative_data_path(ancestor).is_ancestor_of(path)
}

/// Express a loan's holder-relative slot relative to the selected sub-place.
/// Selecting below the slot makes the selected value itself the view (`""`);
/// selecting above it keeps the remaining suffix. Disjoint places return
/// `None`, so a view stored in `s.a` is not carried by `s.b`.
pub(crate) fn path_suffix(slot: &DataPath, path: &str) -> Option<DataPath> {
    let path = relative_data_path(path);
    if path.is_whole() {
        return Some(slot.clone());
    }
    if slot.is_whole() {
        return Some(DataPath::default());
    }
    if path.is_ancestor_of(slot) {
        return Some(DataPath {
            root: String::new(),
            segments: slot.segments[path.segments.len()..].to_vec(),
        });
    }
    if slot.is_ancestor_of(&path) {
        return Some(DataPath::default());
    }
    None
}

/// Add a read path to a scan set. A whole-value read subsumes every narrower
/// path, so the set collapses to a segment-free path.
pub(crate) fn insert_read_path(paths: &mut HashSet<DataPath>, path: DataPath) -> bool {
    if paths.iter().any(DataPath::is_whole) {
        return false;
    }
    if path.is_whole() {
        paths.clear();
        paths.insert(path);
        true
    } else {
        paths.insert(path)
    }
}

pub(crate) fn paths_overlap(left: &str, right: &str) -> bool {
    relative_data_path(left).may_overlap(&relative_data_path(right))
}

pub(crate) fn path_is_moved(moved: &HashMap<DataPath, Span>, path: &str) -> bool {
    let path = relative_data_path(path);
    moved.keys().any(|moved| moved.may_overlap(&path))
}

/// Evaluates an integer expression made only of literals, unary negation and
/// the arithmetic operators. Results beyond `i128` are saturated, which keeps
/// them outside the range of every supported integer type. Division or
/// remainder by a constant zero returns `None`; the checker reports that
/// separately at the operator. Any non-constant expression returns `None`.
pub(crate) fn const_int(expr: &Expr) -> Option<i128> {
    match &expr.kind {
        ExprKind::Int(text) => parse_integer_literal(text),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            operand,
        } => Some(const_int(operand)?.saturating_neg()),
        ExprKind::Binary { op, left, right } => {
            let left = const_int(left)?;
            let right = const_int(right)?;
            match op {
                BinaryOp::Add => Some(left.checked_add(right).unwrap_or(if right >= 0 {
                    i128::MAX
                } else {
                    i128::MIN
                })),
                BinaryOp::Sub => Some(left.checked_sub(right).unwrap_or(if right < 0 {
                    i128::MAX
                } else {
                    i128::MIN
                })),
                BinaryOp::Mul => Some(left.checked_mul(right).unwrap_or(
                    if (left < 0) ^ (right < 0) {
                        i128::MIN
                    } else {
                        i128::MAX
                    },
                )),
                BinaryOp::Div => {
                    if right == 0 {
                        None
                    } else {
                        Some(
                            left.checked_div(right)
                                .unwrap_or(if (left < 0) ^ (right < 0) {
                                    i128::MIN
                                } else {
                                    i128::MAX
                                }),
                        )
                    }
                }
                BinaryOp::Mod => {
                    if right == 0 {
                        None
                    } else {
                        // The only overflow is `i128::MIN % -1`, whose value is
                        // mathematically zero.
                        Some(left.checked_rem(right).unwrap_or(0))
                    }
                }
                BinaryOp::BitAnd => Some(left & right),
                BinaryOp::BitOr => Some(left | right),
                BinaryOp::BitXor => Some(left ^ right),
                BinaryOp::Shl => {
                    if !(0..128).contains(&right) {
                        None
                    } else {
                        Some(left.wrapping_shl(right as u32))
                    }
                }
                BinaryOp::Shr => {
                    if !(0..128).contains(&right) {
                        None
                    } else {
                        Some(left.wrapping_shr(right as u32))
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}

pub(crate) fn is_concrete_integer(ty: &Ty) -> bool {
    ty.is_integer() && !matches!(ty, Ty::IntLiteral | Ty::Error)
}

pub(crate) fn integer_bits(ty: &Ty) -> Option<u128> {
    match ty {
        Ty::I8 | Ty::U8 => Some(8),
        Ty::I16 | Ty::U16 => Some(16),
        Ty::I32 | Ty::U32 | Ty::IntLiteral => Some(32),
        Ty::I64 | Ty::U64 => Some(64),
        _ => None,
    }
}

pub(crate) fn is_place(expr: &Expr) -> bool {
    match &expr.kind {
        ExprKind::Ident(_) => true,
        ExprKind::Member { base, .. } => is_place(base),
        ExprKind::Index { base, .. } => is_place(base),
        ExprKind::Call { callee, args, .. } => {
            matches!(&callee.kind, ExprKind::Ident(name) if name == "deref")
                && args.len() == 1
                && matches!(args[0].direction, Direction::In)
        }
        _ => false,
    }
}

pub(crate) fn place_root(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Ident(name) => Some(name.clone()),
        ExprKind::Member { base, .. } => place_root(base),
        ExprKind::Index { base, .. } => place_root(base),
        _ => None,
    }
}

pub(crate) fn place_path(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Ident(_) => Some(String::new()),
        ExprKind::Member { base, field } => place_path(base).map(|path| append_path(&path, field)),
        ExprKind::Index { base, index } => {
            place_path(base).map(|path| append_path(&path, &index_path(index)))
        }
        _ => None,
    }
}

/// Ownership-path component for an index expression. A constant index keeps
/// its value; an unknown index is a wildcard that overlaps every element.
pub(crate) fn index_path(index: &Expr) -> String {
    match const_int(index) {
        Some(value) => format!("[{value}]"),
        None => "[]".to_string(),
    }
}

/// Typed counterpart of `index_path`, keeping dynamic indexes structural.
pub(crate) fn index_data_path(index: &Expr) -> DataPath {
    let key = match const_int(index) {
        Some(value) => IndexKey::Const(value),
        None => IndexKey::Dynamic,
    };
    DataPath::new("").index(key)
}

pub(crate) fn is_composite(ty: &Ty) -> bool {
    matches!(
        ty,
        Ty::Named(_) | Ty::Choice(_) | Ty::Slice(_) | Ty::Array(_, _)
    )
}

/// Collect the places read by an expression as `(root variable, relative path)`.
///
/// Function names in callee position are not variables, so only call arguments
/// contribute. Element indexes contribute their own reads. Used to enforce
/// exclusive `out`/`inout` arguments without rejecting disjoint fields of the
/// same variable.
pub(crate) fn collect_accesses(expr: &Expr, accesses: &mut Vec<(String, String)>) {
    match &expr.kind {
        ExprKind::GenericType { .. } => {}
        ExprKind::Ident(name) => accesses.push((name.clone(), String::new())),
        ExprKind::Unary { operand, .. } => collect_accesses(operand, accesses),
        ExprKind::Binary { left, right, .. } => {
            collect_accesses(left, accesses);
            collect_accesses(right, accesses);
        }
        ExprKind::Cast { expr, .. } => collect_accesses(expr, accesses),
        ExprKind::Call { args, .. } => {
            for arg in args {
                collect_accesses(&arg.value, accesses);
            }
        }
        ExprKind::Alloc { target, count, .. } => {
            collect_accesses(target, accesses);
            collect_accesses(count, accesses);
        }
        ExprKind::Move(value) | ExprKind::Copy(value) => collect_accesses(value, accesses),
        ExprKind::Member { .. } | ExprKind::Index { .. } => {
            if let (Some(root), Some(path)) = (place_root(expr), place_path(expr)) {
                accesses.push((root, path));
                collect_index_reads(expr, accesses);
            } else if let ExprKind::Index { base, index } = &expr.kind {
                collect_accesses(base, accesses);
                collect_accesses(index, accesses);
            } else if let ExprKind::Member { base, .. } = &expr.kind {
                collect_accesses(base, accesses);
            }
        }
        ExprKind::InterfaceLiteral { fields, .. } => {
            for field in fields {
                collect_accesses(&field.value, accesses);
            }
        }
        ExprKind::SliceLiteral { elements, .. } => {
            for element in elements {
                collect_accesses(element, accesses);
            }
        }
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => {
                collect_accesses(value, accesses);
            }
            ArrayLiteralKind::Explicit(elements) => {
                for element in elements {
                    collect_accesses(element, accesses);
                }
            }
        },
        ExprKind::Comptime(inner) => collect_accesses(inner, accesses),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::String(_) => {}
        ExprKind::Quote(_) | ExprKind::Unquote(_) => {}
    }
}

pub(crate) fn collect_index_reads(expr: &Expr, accesses: &mut Vec<(String, String)>) {
    match &expr.kind {
        ExprKind::Member { base, .. } => collect_index_reads(base, accesses),
        ExprKind::Index { base, index } => {
            collect_index_reads(base, accesses);
            collect_accesses(index, accesses);
        }
        _ => {}
    }
}

/// Collect the root-relative places an expression reads directly from `<-`
/// parameters. Unlike [`collect_accesses`], a whole-value `<-` argument is not
/// recorded: the interprocedural read-summary fixpoint refines it to the fields
/// the callee actually touches. Index expressions are still read directly.
pub(crate) fn collect_direct_reads(
    expr: &Expr,
    read_params: &HashMap<String, usize>,
    reads: &mut [HashSet<DataPath>],
) {
    match &expr.kind {
        ExprKind::GenericType { .. } => {}
        ExprKind::Ident(name) => {
            if let Some(&index) = read_params.get(name) {
                insert_read_path(&mut reads[index], DataPath::default());
            }
        }
        ExprKind::Member { .. } | ExprKind::Index { .. } => {
            if let (Some(root), Some(path)) = (place_root(expr), place_path(expr))
                && let Some(&index) = read_params.get(&root)
            {
                insert_read_path(&mut reads[index], relative_data_path(&path));
            }
            collect_direct_index_reads(expr, read_params, reads);
        }
        ExprKind::Unary { operand, .. } => collect_direct_reads(operand, read_params, reads),
        ExprKind::Binary { left, right, .. } => {
            collect_direct_reads(left, read_params, reads);
            collect_direct_reads(right, read_params, reads);
        }
        ExprKind::Cast { expr, .. } => collect_direct_reads(expr, read_params, reads),
        ExprKind::Call { args, .. } => {
            for arg in args {
                let whole_borrowed_arg = place_root(&arg.value)
                    .zip(place_path(&arg.value))
                    .is_some_and(|(root, path)| path.is_empty() && read_params.contains_key(&root));
                if !whole_borrowed_arg {
                    collect_direct_reads(&arg.value, read_params, reads);
                }
            }
        }
        ExprKind::Alloc { target, count, .. } => {
            collect_direct_index_reads(target, read_params, reads);
            collect_direct_reads(count, read_params, reads);
        }
        ExprKind::Move(value) | ExprKind::Copy(value) => {
            collect_direct_reads(value, read_params, reads)
        }
        ExprKind::SliceLiteral { elements, .. } => {
            for element in elements {
                collect_direct_reads(element, read_params, reads);
            }
        }
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => {
                collect_direct_reads(value, read_params, reads);
            }
            ArrayLiteralKind::Explicit(elements) => {
                for element in elements {
                    collect_direct_reads(element, read_params, reads);
                }
            }
        },
        ExprKind::InterfaceLiteral { fields, .. } => {
            for field in fields {
                collect_direct_reads(&field.value, read_params, reads);
            }
        }
        ExprKind::Comptime(inner) => collect_direct_reads(inner, read_params, reads),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::String(_) => {}
        ExprKind::Quote(_) | ExprKind::Unquote(_) => {}
    }
}

pub(crate) fn collect_direct_index_reads(
    expr: &Expr,
    read_params: &HashMap<String, usize>,
    reads: &mut [HashSet<DataPath>],
) {
    match &expr.kind {
        ExprKind::Member { base, .. } => collect_direct_index_reads(base, read_params, reads),
        ExprKind::Index { base, index } => {
            collect_direct_index_reads(base, read_params, reads);
            collect_direct_reads(index, read_params, reads);
        }
        _ => {}
    }
}
