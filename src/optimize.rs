//! Small, conservative optimization passes that run after monomorphization.
//!
//! The passes are deliberately semantics-preserving: an expression is only
//! folded when the compile-time evaluator can prove it is a constant, and a
//! branch is only removed when its condition folds to a literal `bool`.

use crate::ast::*;
use crate::const_eval::{self, ConstEvaluator};
use crate::types::Ty;

/// Fold constants and remove dead branches throughout a monomorphized program.
pub fn optimize_program(program: &mut crate::ast::Program) {
    let original = program.clone();
    let mut evaluator = ConstEvaluator::new(&original);
    for item in &original.items {
        if let Item::Global(decl) = item {
            // Mutable globals are initialized at runtime and can change between
            // statements. Treating their initializer as a compile-time constant
            // would let dead-branch elimination fold conditions that depend on
            // mutations (e.g. `counter += 1; if counter != 1 { ... }`).
            if !decl.mutable {
                let _ = evaluator.eval_global(decl);
            }
        }
    }

    for item in &mut program.items {
        if let Item::Function(decl) = item {
            let return_ty = decl
                .return_type
                .as_ref()
                .and_then(|ty| evaluator.resolve_type(ty));
            optimize_block(&mut evaluator, &mut decl.body, return_ty.as_ref());
        }
    }
}

fn optimize_block(evaluator: &mut ConstEvaluator<'_>, block: &mut Block, return_ty: Option<&Ty>) {
    let mut statements = Vec::with_capacity(block.statements.len());
    for stmt in &mut block.statements {
        optimize_stmt(evaluator, stmt, return_ty);

        // Dead-branch elimination: a constant condition makes one arm
        // unreachable.
        if let StmtKind::If {
            condition,
            then_block,
            else_branch,
        } = &stmt.kind
        {
            if let ExprKind::Bool(cond) = condition.kind {
                if cond {
                    let mut then_block = then_block.clone();
                    optimize_block(evaluator, &mut then_block, return_ty);
                    statements.extend(then_block.statements);
                } else if let Some(branch) = else_branch {
                    match branch {
                        ElseBranch::Block(block) => {
                            let mut else_block = block.clone();
                            optimize_block(evaluator, &mut else_block, return_ty);
                            statements.extend(else_block.statements);
                        }
                        ElseBranch::If(inner) => {
                            statements.push((**inner).clone());
                        }
                    }
                }
                continue;
            }
        }

        statements.push(stmt.clone());

        // Keep the existing dead-code elimination invariant: nothing runs after
        // a terminating statement.
        if matches!(
            stmt.kind,
            StmtKind::Return(_) | StmtKind::Break | StmtKind::Continue
        ) {
            break;
        }
    }
    block.statements = statements;
}

fn optimize_stmt(evaluator: &mut ConstEvaluator<'_>, stmt: &mut Stmt, return_ty: Option<&Ty>) {
    match &mut stmt.kind {
        StmtKind::Let { ty, value, .. } => {
            let expected = ty.as_ref().and_then(|ty| evaluator.resolve_type(ty));
            if let Some(value) = value {
                optimize_expr(evaluator, value, expected.as_ref());
            }
        }
        StmtKind::Assign { target, value, .. } => {
            optimize_expr(evaluator, target, None);
            let expected = if let ExprKind::Ident(name) = &target.kind {
                evaluator.global_type(name)
            } else {
                None
            };
            optimize_expr(evaluator, value, expected.as_ref());
        }
        StmtKind::Expr(expr) => {
            optimize_expr(evaluator, expr, None);
        }
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            optimize_expr(evaluator, condition, Some(&Ty::Bool));
            optimize_block(evaluator, then_block, return_ty);
            match else_branch {
                Some(ElseBranch::Block(block)) => optimize_block(evaluator, block, return_ty),
                Some(ElseBranch::If(inner)) => optimize_stmt(evaluator, inner, return_ty),
                None => {}
            }
        }
        StmtKind::While { condition, body } => {
            optimize_expr(evaluator, condition, Some(&Ty::Bool));
            optimize_block(evaluator, body, return_ty);
        }
        StmtKind::ForRange {
            start, end, body, ..
        } => {
            optimize_expr(evaluator, start, None);
            optimize_expr(evaluator, end, None);
            optimize_block(evaluator, body, return_ty);
        }
        StmtKind::ForEach { iterable, body, .. } => {
            optimize_expr(evaluator, iterable, None);
            optimize_block(evaluator, body, return_ty);
        }
        StmtKind::Protect(body) => {
            optimize_block(evaluator, body, return_ty);
        }
        StmtKind::Region(body) => {
            optimize_block(evaluator, body, return_ty);
        }
        StmtKind::Unsafe(body) => {
            optimize_block(evaluator, body, return_ty);
        }
        StmtKind::Guard {
            ty, value, body, ..
        } => {
            let expected = ty.as_ref().and_then(|ty| evaluator.resolve_type(ty));
            optimize_expr(evaluator, value, expected.as_ref());
            optimize_block(evaluator, body, return_ty);
        }
        StmtKind::Return(value) => {
            if let Some(value) = value {
                optimize_expr(evaluator, value, return_ty);
            }
        }
        StmtKind::Continue | StmtKind::Break | StmtKind::Splice(_) => {}
    }
}

fn optimize_expr(evaluator: &mut ConstEvaluator<'_>, expr: &mut Expr, expected: Option<&Ty>) {
    match &mut expr.kind {
        ExprKind::GenericType { .. } => {}
        ExprKind::Unary { op, operand } => {
            let operand_expected = match op {
                UnaryOp::Neg | UnaryOp::BitNot => expected.cloned(),
                UnaryOp::Not => Some(Ty::Bool),
            };
            optimize_expr(evaluator, operand, operand_expected.as_ref());
            // Keep negation as a unary operator so the backends can apply
            // their signed-minimum and overflow handling.
            if !matches!(op, UnaryOp::Neg) {
                if let Ok(value) = evaluator.eval_expr(expr, expected) {
                    if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                        expr.kind = kind;
                    }
                }
            }
        }
        ExprKind::Binary { op, left, right } => {
            let (left_expected, right_expected) = binary_operand_expected(*op, expected);
            optimize_expr(evaluator, left, left_expected.as_ref());
            optimize_expr(evaluator, right, right_expected.as_ref());
            if let Ok(value) = evaluator.eval_expr(expr, expected) {
                if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                    expr.kind = kind;
                }
            }
        }
        ExprKind::Cast { expr: inner, ty } => {
            let target = evaluator.resolve_type(ty);
            optimize_expr(evaluator, inner, target.as_ref());
            if let Ok(value) = evaluator.eval_expr(expr, expected) {
                if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                    expr.kind = kind;
                }
            }
        }
        ExprKind::Call { callee, args, .. } => {
            optimize_expr(evaluator, callee, None);
            let param_types = if let ExprKind::Ident(name) = &callee.kind {
                evaluator.function(name.as_str()).map(|decl| {
                    decl.params
                        .iter()
                        .map(|param| evaluator.resolve_type(&param.ty))
                        .collect::<Vec<_>>()
                })
            } else {
                None
            };
            for (index, arg) in args.iter_mut().enumerate() {
                let arg_expected = param_types
                    .as_ref()
                    .and_then(|types| types.get(index))
                    .and_then(|ty| ty.as_ref());
                optimize_expr(evaluator, &mut arg.value, arg_expected);
            }
            if let Ok(value) = evaluator.eval_expr(expr, expected) {
                if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                    expr.kind = kind;
                }
            }
        }
        ExprKind::SliceLiteral {
            element_type,
            elements,
        } => {
            let element = element_type
                .as_ref()
                .and_then(|ty| evaluator.resolve_type(ty))
                .or_else(|| match expected {
                    Some(Ty::Slice(element)) => Some((**element).clone()),
                    _ => None,
                });
            for element_expr in elements {
                optimize_expr(evaluator, element_expr, element.as_ref());
            }
            if let Ok(value) = evaluator.eval_expr(expr, expected) {
                if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                    expr.kind = kind;
                }
            }
        }
        ExprKind::InterfaceLiteral { fields, .. } => {
            // Field types are not resolved here; leave them to the evaluator.
            for field in fields {
                optimize_expr(evaluator, &mut field.value, None);
            }
            if let Ok(value) = evaluator.eval_expr(expr, expected) {
                if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                    expr.kind = kind;
                }
            }
        }
        ExprKind::Alloc { target, count, .. } => {
            optimize_expr(evaluator, target, None);
            optimize_expr(evaluator, count, None);
        }
        ExprKind::Move(inner) | ExprKind::Copy(inner) | ExprKind::Comptime(inner) => {
            optimize_expr(evaluator, inner, expected);
            if let Ok(value) = evaluator.eval_expr(expr, expected) {
                if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                    expr.kind = kind;
                }
            }
        }
        ExprKind::Unquote(inner) => {
            optimize_expr(evaluator, inner, None);
            if let Ok(value) = evaluator.eval_expr(expr, expected) {
                if let Ok(kind) = const_eval::const_to_expr(value, expr.span) {
                    expr.kind = kind;
                }
            }
        }
        ExprKind::Member { base, .. } => {
            optimize_expr(evaluator, base, None);
        }
        ExprKind::Index { base, index } => {
            optimize_expr(evaluator, base, None);
            optimize_expr(evaluator, index, Some(&Ty::U64));
        }
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => {
                optimize_expr(evaluator, value, expected);
            }
            ArrayLiteralKind::Explicit(elements) => {
                for element in elements {
                    optimize_expr(evaluator, element, expected);
                }
            }
        },
        ExprKind::Quote(block) => {
            // Quote blocks are code values; do not fold them as runtime values.
            let _ = block;
        }
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::String(_)
        | ExprKind::Ident(_) => {}
    }
}

fn binary_operand_expected(op: BinaryOp, expected: Option<&Ty>) -> (Option<Ty>, Option<Ty>) {
    match op {
        BinaryOp::And | BinaryOp::Or => (Some(Ty::Bool), Some(Ty::Bool)),
        BinaryOp::Eq
        | BinaryOp::Neq
        | BinaryOp::Lt
        | BinaryOp::Lte
        | BinaryOp::Gt
        | BinaryOp::Gte => (None, None),
        BinaryOp::Add
        | BinaryOp::Sub
        | BinaryOp::Mul
        | BinaryOp::Div
        | BinaryOp::Mod
        | BinaryOp::BitAnd
        | BinaryOp::BitOr
        | BinaryOp::BitXor
        | BinaryOp::Shl
        | BinaryOp::Shr => (expected.cloned(), expected.cloned()),
        BinaryOp::Is => (None, None),
    }
}
