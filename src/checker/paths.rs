use super::*;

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
        Ty::Named(_) | Ty::Choice(_) | Ty::Slice(_) | Ty::Array(_, _) | Ty::Task(_)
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
        ExprKind::Await(inner) => collect_accesses(inner, accesses),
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
        ExprKind::Await(inner) => collect_direct_reads(inner, read_params, reads),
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
