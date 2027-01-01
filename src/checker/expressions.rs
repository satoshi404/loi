use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------
    pub(crate) fn check_binary_expr(&mut self, op: &BinaryOp, left: &Expr, right: &Expr, expr: &Expr) -> Ty {
if *op == BinaryOp::Is {
                    return self.check_is_expr(left, right);
                }
                let left_ty = self.check_expr(left);
                let right_ty = self.check_expr(right);
                if matches!(op, BinaryOp::Div | BinaryOp::Mod) && const_int(right) == Some(0) {
                    self.error(
                        right.span,
                        if *op == BinaryOp::Div {
                            "division by zero"
                        } else {
                            "remainder by zero"
                        },
                    );
                }
                // Lightweight compile-time overflow check for constant integer
                // operands. Runtime checked arithmetic still applies otherwise.
                if let (Some(left_value), Some(right_value)) = (const_int(left), const_int(right)) {
                    let overflow = match op {
                        BinaryOp::Add => left_value.checked_add(right_value).is_none(),
                        BinaryOp::Sub => left_value.checked_sub(right_value).is_none(),
                        BinaryOp::Mul => left_value.checked_mul(right_value).is_none(),
                        _ => false,
                    };
                    if overflow {
                        self.error(expr.span, "integer overflow in constant expression");
                    }
                }
                if is_concrete_integer(&right_ty) {
                    self.check_literal_range(left, &right_ty);
                }
                if is_concrete_integer(&left_ty) {
                    self.check_literal_range(right, &left_ty);
                }
                if matches!(op, BinaryOp::Shl | BinaryOp::Shr) {
                    self.check_shift_count(right, &left_ty);
                }
                self.check_binary(*op, &left_ty, &right_ty, expr.span)
    }

    fn cast_suggestion(source: &Ty, target: &Ty) -> Option<String> {
        match (source, target) {
(
                            Ty::I8 | Ty::U8 | Ty::I16 | Ty::U16 | Ty::I32 | Ty::U32,
                            Ty::I64 | Ty::U64,
                        ) => Some("as i64".to_string()),
                        (
                            Ty::I64 | Ty::U64,
                            Ty::I32 | Ty::U32 | Ty::I16 | Ty::U16 | Ty::I8 | Ty::U8,
                        ) => Some("as i32".to_string()),
                        (Ty::F32, Ty::F64) => Some("as f64".to_string()),
                        (Ty::F64, Ty::F32) => Some("as f32".to_string()),
                        (Ty::CStr, Ty::Slice(_)) => Some("as [u8]".to_string()),
                        (Ty::Slice(_), Ty::CStr) => Some("as cstr".to_string()),
                        // Numeric to float and float to numeric
                        (
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                            Ty::F32 | Ty::F64,
                        ) => Some("as f64".to_string()),
                        (
                            Ty::F32 | Ty::F64,
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                        ) => Some("as i32".to_string()),
                        // Numeric to cstr and cstr to numeric
                        (
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                            Ty::CStr,
                        ) => Some("as cstr".to_string()),
                        (
                            Ty::CStr,
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64,
                        ) => Some("as i32".to_string()),
                        _ => None,
        }
    }

    pub(crate) fn check_cast_expr(&mut self, inner: &Expr, ty: &Type, _expr: &Expr) -> Ty {
let target = self.resolve_type(ty);
                let source = self.check_expr(inner);
                // Forming a typed pointer from an address or an integer is a
                // memory operation; the reverse observation is safe. This must
                // run for allowed casts too, before the reject branch below.
                if target.is_ptr()
                    && (source.is_numeric() || source.is_opaque() || source.is_cstr())
                    && self.unsafe_depth == 0
                {
                    self.error(
                        ty.span(),
                        "converting to a pointer requires an 'unsafe' or 'protect' block",
                    );
                }
                if !(source.is_error()
                    || target.is_error()
                    || source.is_numeric() && target.is_numeric()
                    || (source.is_cstr() && target.is_slice_of_u8())
                    || (source.is_slice_of_u8() && target.is_cstr())
                    || (source.is_opaque() && target.is_numeric())
                    || (source.is_numeric() && target.is_opaque())
                    || (source.is_bool() && target.is_numeric())
                    || (source.is_numeric() && target.is_bool())
                    || (source.is_mark() && target.is_numeric())
                    || (source.is_numeric() && target.is_mark())
                    || (source.is_choice() && target.is_numeric())
                    || (source.is_numeric() && target.is_choice())
                    || (source.is_ptr() && target.is_ptr())
                    || (source.is_ptr() && (target.is_numeric() || target.is_opaque()))
                    || (source.is_numeric() && target.is_ptr())
                    || (source.is_opaque() && target.is_ptr())
                    || (source.is_cstr() && target.is_ptr())
                    || (source.is_ptr() && target.is_cstr()))
                {
                    let suggestion = Self::cast_suggestion(&source, &target);
                    if let Some(cast) = suggestion {
                        self.error_cast_to(
                            ty.span(),
                            format!("cannot cast {source} to {target}"),
                            cast,
                        );
                    } else {
                        self.error(ty.span(), format!("cannot cast {source} to {target}"));
                    }
                }
                target
    }

    /// Resolve `Choice.Variant` as a value reference. Returns `None` when the
    /// name is not a choice; payload variants are only valid as constructors
    /// (`Choice.Variant(value)`) or `is` operands, and payload-free variants
    /// are values.
    fn check_choice_variant_reference(
        &mut self,
        name: &str,
        field: &str,
        span: Span,
    ) -> Option<Ty> {
        let variant = self.choices.get(name)?.variants.get(field).cloned();
        Some(match variant {
            Some(variant) if variant.ty.is_none() => Ty::Choice(name.to_string()),
            Some(_) => {
                self.error(
                    span,
                    format!(
                        "choice variant '{name}.{field}' must be constructed with a value: {name}.{field}(value)"
                    ),
                );
                Ty::Error
            }
            None => {
                self.error(span, format!("choice '{name}' has no variant '{field}'"));
                Ty::Error
            }
        })
    }

    pub(crate) fn check_member_expr(&mut self, base: &Expr, field: &str, expr: &Expr) -> Ty {
        // `Name.Variant` is a variant reference, not a field access.
        // Marks use it as a value; choice variants are valid as payload-free
        // values, constructors or `is` operands.
        if let ExprKind::Ident(name) = &base.kind {
            if let Some(info) = self.marks.get(name) {
                if info.variants.contains_key(field) {
                    return Ty::Mark(name.clone());
                }
                self.error(expr.span, format!("mark '{name}' has no variant '{field}'"));
                return Ty::Error;
            }
            if let Some(info) = self.choices.get(name).cloned() {
                return match info.variants.get(field) {
                    None => {
                        self.error(
                            expr.span,
                            format!("choice '{name}' has no variant '{field}'"),
                        );
                        Ty::Error
                    }
                    Some(variant) if variant.ty.is_none() => Ty::Choice(name.clone()),
                    Some(_) => {
                        self.error(
                            expr.span,
                            format!(
                                "choice variant '{name}.{field}' must be constructed with a value: {name}.{field}(value)"
                            ),
                        );
                        Ty::Error
                    }
                };
            }
        }
                }
                self.error(expr.span, format!("mark '{name}' has no variant '{field}'"));
                return Ty::Error;
            }
            if let Some(ty) = self.check_choice_variant_reference(name, field, expr.span) {
                return ty;
            }
        }
        // A generic choice reference that reached the checker without being
        // rewritten still names a concrete instantiation when that choice
        // already exists.
        if let ExprKind::GenericType { name, type_args } = &base.kind {
            let concrete = crate::monomorphize::instantiation_name(name, type_args);
            if self.choices.contains_key(&concrete) {
                if let Some(ty) =
                    self.check_choice_variant_reference(&concrete, field, expr.span)
                {
                    return ty;
                }
            }
        }
        let base_ty = self.check_base_type(base);
        let ty = self.member_type(&base_ty, field, expr.span);
        self.check_place_state(expr, expr.span);
        ty
    }

    pub(crate) fn check_index_expr(&mut self, base: &Expr, index: &Expr, expr: &Expr) -> Ty {
if let Some(idx) = const_int(index) {
                    if let ExprKind::SliceLiteral { elements, .. } = &base.kind {
                        let len = elements.len() as i128;
                        if idx < 0 || idx >= len {
                            self.error(
                                index.span,
                                format!("slice index {idx} is out of bounds for length {len}"),
                            );
                        }
                    }
                }
                let base_ty = self.check_base_type(base);
                let index_ty = self.check_expr(index);
                let ty = self.check_index(&base_ty, index, &index_ty, expr.span);
                self.check_place_state(expr, expr.span);
                ty
    }

    pub(crate) fn check_ident_expr(&mut self, name: &str, expr: &Expr) -> Ty {
        match self.lookup(name) {
Some(var) => {
                    let ty = var.ty.clone();
                    let initialized = var.initialized;
                    let moved = path_is_moved(&var.moved, "");
                    if !initialized {
                        let init_suggestion = match &var.ty {
                            Ty::Slice(_) => "alloc(-&gt; name, T, n) or [T:]".to_string(),
                            Ty::Named(name) if self.interfaces.contains_key(name) => {
                                "Shape { fields... }".to_string()
                            }
                            Ty::Choice(_) => "Choice.Variant(value)".to_string(),
                            Ty::Mark(_) => "Mark.Variant".to_string(),
                            Ty::Bool => "true or false".to_string(),
                            Ty::I8
                            | Ty::U8
                            | Ty::I16
                            | Ty::U16
                            | Ty::I32
                            | Ty::U32
                            | Ty::I64
                            | Ty::U64 => "a numeric literal".to_string(),
                            Ty::F32 | Ty::F64 => "a float literal".to_string(),
                            Ty::CStr => "a string literal".to_string(),
                            Ty::Opaque(_) => "an opaque handle".to_string(),
                            _ => "a value".to_string(),
                        };
                        self.error_initialize_with(
                            expr.span,
                            format!("use of uninitialized variable '{name}'"),
                            init_suggestion,
                        );
                    } else if moved {
                        self.error_moved(
                            expr.span,
                            format!("use of moved value '{name}'"),
                            name,
                            "",
                        );
                    }
                    ty
                }
                None => {
                    self.error_unknown(
                        expr.span,
                        format!("unknown variable '{name}'"),
                        name,
                        NameSpace::Variable,
                    );
                    Ty::Error
                }
        }
    }

    fn check_await_expr(&mut self, inner: &Expr, span: Span) -> Ty {
        let ty = if crate::checker::paths::is_place(inner) {
            self.check_move(inner)
        } else {
            self.check_expr(inner)
        };
        match ty {
            Ty::Task(result) => *result,
            Ty::Error => Ty::Error,
            other => {
                self.error(span, format!("await expects a Task value, found {other}"));
                Ty::Error
            }
        }
    }

    pub(crate) fn check_expr(&mut self, expr: &Expr) -> Ty {
        // The immediate `fmt::(...)` directive is only legal as the root call
        // of an output argument. Any wrapper expression consumes that slot.
        if !matches!(expr.kind, ExprKind::Call { .. }) {
            self.fmt_direct_arg = false;
        }
        match &expr.kind {
            ExprKind::GenericType { name, type_args } => {
                // The monomorphizer rewrites `Name<T>.Variant` to the concrete
                // choice name. If one survives, accept it only when that
                // instantiation exists; otherwise the program was not
                // monomorphized.
                let concrete = crate::monomorphize::instantiation_name(name, type_args);
                if self.choices.contains_key(&concrete) {
                    Ty::Choice(concrete)
                } else {
                    self.error(
                        expr.span,
                        format!("generic choice '{name}' was not monomorphized"),
                    );
                    Ty::Error
                }
            }
            ExprKind::Int(_) => Ty::IntLiteral,
            ExprKind::Float(_) => Ty::FloatLiteral,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Char(_) => Ty::U8,
            ExprKind::String(_) => Ty::Slice(Box::new(Ty::U8)),
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => self.check_slice_literal(element_type.as_ref(), elements, expr.span),
            ExprKind::ArrayLiteral { element_type, kind } => {
                self.check_array_literal(element_type.as_ref(), kind, expr.span)
            }
            ExprKind::Ident(name) => self.check_ident_expr(name, expr),
            ExprKind::Unary { op, operand } => match op {
                UnaryOp::Neg => {
                    let ty = self.check_expr(operand);
                    if !ty.is_numeric() && !ty.is_error() {
                        self.error(
                            expr.span,
                            format!("unary '-' requires a numeric operand, found {ty}"),
                        );
                    }
                    ty
                }
                UnaryOp::Not => {
                    let ty = self.check_expr(operand);
                    if !matches!(ty, Ty::Bool | Ty::Error) {
                        self.error(
                            expr.span,
                            format!("'not' requires a bool operand, found {ty}"),
                        );
                    }
                    Ty::Bool
                }
                UnaryOp::BitNot => {
                    let ty = self.check_expr(operand);
                    if !ty.is_integer() && !ty.is_error() {
                        self.error(
                            expr.span,
                            format!("'~' requires an integer operand, found {ty}"),
                        );
                    }
                    ty
                }
            },
            ExprKind::Binary { op, left, right } => self.check_binary_expr(op, left, right, expr),
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                self.check_interface_literal(name, fields, expr.span)
            }
            ExprKind::Cast { expr: inner, ty } => self.check_cast_expr(inner, ty, expr),
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => self.check_call(callee, type_args, args, expr.span),
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => self.check_alloc(target, element_type, count, expr.span),
            ExprKind::Move(value) => self.check_move(value),
            ExprKind::Copy(value) => self.check_copy(value),
            ExprKind::Await(inner) => self.check_await_expr(inner, expr.span),
            ExprKind::Comptime(inner) => {
                // A comptime expression evaluates with a temporary protect arena,
                // so comptime-protect (and comptime-protect-unsafe) flows may be
                // called inside it without an enclosing runtime protect block.
                let saved_protect = self.protect_grant_depth;
                self.protect_grant_depth += 1;
                let ty = self.check_expr(inner);
                self.protect_grant_depth = saved_protect;
                ty
            }
            ExprKind::Member { base, field } => self.check_member_expr(base, field, expr),
            ExprKind::Index { base, index } => self.check_index_expr(base, index, expr),
            // Placement was validated during expansion. The nodes remain in
            // comptime flow bodies as data, so the checker only needs types.
            ExprKind::Quote(_) => Ty::Code,
            ExprKind::Unquote(inner) => self.check_expr(inner),
        }
    }

    pub(crate) fn check_shift_count(&mut self, value: &Expr, ty: &Ty) {
        let Some(count) = const_int(value) else {
            return;
        };
        let bits = integer_bits(ty).unwrap_or(32);
        if count < 0 || count as u128 >= bits {
            self.error_use_instead(
                value.span,
                format!("shift count {count} is out of range for {ty} (0..{bits})"),
                format!("a value in 0..{bits}"),
            );
        }
    }

    /// Check `value is Name.Variant`. The right operand is a variant reference,
    /// not an expression that can be evaluated on its own, so it is inspected
    /// directly instead of going through `check_expr`.
    pub(crate) fn check_is_expr(&mut self, left: &Expr, right: &Expr) -> Ty {
        let left_ty = self.check_expr(left);

        let ExprKind::Member { base, field } = &right.kind else {
            self.error(
                right.span,
                "'is' expects a choice variant on the right, such as 'Result.Ok'",
            );
            self.check_expr(right);
            return Ty::Bool;
        };
        let ExprKind::Ident(choice_name) = &base.kind else {
            self.error(
                right.span,
                "'is' expects a choice variant on the right, such as 'Result.Ok'",
            );
            self.check_expr(right);
            return Ty::Bool;
        };

        let Ty::Choice(actual) = &left_ty else {
            if !left_ty.is_error() {
                self.error(
                    left.span,
                    format!("'is' requires a choice value on the left, found {left_ty}"),
                );
            }
            return Ty::Bool;
        };
        if actual != choice_name {
            self.error(
                right.span,
                format!("variant '{choice_name}.{field}' does not belong to choice '{actual}'"),
            );
            return Ty::Bool;
        }
        let Some(info) = self.choices.get(actual) else {
            return Ty::Bool;
        };
        if !info.variants.contains_key(field) {
            self.error(
                right.span,
                format!("choice '{actual}' has no variant '{field}'"),
            );
        }
        Ty::Bool
    }

    pub(crate) fn check_equality_binary(&mut self, left: &Ty, right: &Ty, span: Span) -> Ty {
        if left.is_error() || right.is_error() {
            return Ty::Bool;
        }
        // Equality is structural: two values of the same type are
        // equal when every field, payload or element is equal. The
        // backend emits a type-directed helper for composites; only
        // scalars can use C's native `==`.
        let left_caps = types::comparison_caps(left, self);
        let right_caps = types::comparison_caps(right, self);
        let numeric_pair = left.is_numeric()
            && right.is_numeric()
            && types::common_numeric(left, right).is_some();
        let comparable = (left == right && left_caps.eq && right_caps.eq) || numeric_pair;
        if !comparable {
            self.error(
                span,
                format!(
                    "cannot compare {left} with {right}; both operands must have the same comparable type"
                ),
            );
        }
        Ty::Bool
    }

    pub(crate) fn check_ordering_binary(&mut self, left: &Ty, right: &Ty, span: Span) -> Ty {
        if left.is_error() || right.is_error() {
            return Ty::Bool;
        }
        // Ordering is total for numbers, bool, marks, cstr, shapes,
        // choices and slices. Opaque handles and callbacks are not
        // orderable; composites use a lexicographic helper.
        let left_caps = types::comparison_caps(left, self);
        let right_caps = types::comparison_caps(right, self);
        let numeric_pair = left.is_numeric()
            && right.is_numeric()
            && types::common_numeric(left, right).is_some();
        let orderable = (left == right && left_caps.ord && right_caps.ord) || numeric_pair;
        if !orderable {
            self.error(
                span,
                format!(
                    "cannot order {left} with {right}; both operands must have the same orderable type"
                ),
            );
        }
        Ty::Bool
    }

    pub(crate) fn check_arithmetic_binary(&mut self, op: BinaryOp, left: &Ty, right: &Ty, span: Span) -> Ty {
        if left.is_error() || right.is_error() {
            return Ty::Error;
        }
        // Concatenação de slices: [T] + [T] => [T].
        if let (Ty::Slice(a_elem), Ty::Slice(b_elem)) = (&left, &right)
            && **a_elem == **b_elem
        {
            return left.clone();
        }
        // Repetição de slices: [T] * n => [T] e n * [T] => [T].
        if matches!(op, BinaryOp::Mul) {
            if let (
                Ty::Slice(_elem),
                Ty::IntLiteral
                | Ty::U8
                | Ty::U16
                | Ty::U32
                | Ty::U64
                | Ty::I8
                | Ty::I16
                | Ty::I32
                | Ty::I64,
            ) = (&left, &right)
            {
                return left.clone();
            }
            if let (
                Ty::IntLiteral
                | Ty::U8
                | Ty::U16
                | Ty::U32
                | Ty::U64
                | Ty::I8
                | Ty::I16
                | Ty::I32
                | Ty::I64,
                Ty::Slice(_elem),
            ) = (&left, &right)
            {
                return left.clone();
            }
        }
        match types::common_numeric(left, right) {
            Some(common) => common,
            None => {
                self.error(
                    span,
                    format!("operator requires numeric operands, found {left} and {right}"),
                );
                Ty::Error
            }
        }
    }

    pub(crate) fn check_binary(&mut self, op: BinaryOp, left: &Ty, right: &Ty, span: Span) -> Ty {
        match op {
            // `is` is checked by `check_is_expr`, which needs the right-hand
            // expression to find the choice variant. This arm is unreachable
            // for well-formed ASTs.
            BinaryOp::Is => {
                self.error(span, "'is' expects a choice variant on the right");
                Ty::Bool
            }
            BinaryOp::Or | BinaryOp::And => {
                if !matches!(left, Ty::Bool | Ty::Error) {
                    self.error(
                        span,
                        format!("operator requires bool operands, found {left}"),
                    );
                }
                if !matches!(right, Ty::Bool | Ty::Error) {
                    self.error(
                        span,
                        format!("operator requires bool operands, found {right}"),
                    );
                }
                Ty::Bool
            }
            BinaryOp::Eq | BinaryOp::Neq => self.check_equality_binary(left, right, span),
            BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => self.check_ordering_binary(left, right, span),
            BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div => self.check_arithmetic_binary(op, left, right, span),
            BinaryOp::BitAnd | BinaryOp::BitOr | BinaryOp::BitXor => {
                if left.is_error() || right.is_error() {
                    return Ty::Error;
                }
                if !left.is_integer() || !right.is_integer() {
                    self.error(
                        span,
                        format!(
                            "bitwise operator requires integer operands, found {left} and {right}"
                        ),
                    );
                    return Ty::Error;
                }
                types::common_numeric(left, right).unwrap_or(Ty::Error)
            }
            BinaryOp::Shl | BinaryOp::Shr => {
                if left.is_error() || right.is_error() {
                    return Ty::Error;
                }
                if !left.is_integer() || !right.is_integer() {
                    self.error(
                        span,
                        format!("shift requires integer operands, found {left} and {right}"),
                    );
                    return Ty::Error;
                }
                left.clone()
            }
            BinaryOp::Mod => {
                if left.is_error() || right.is_error() {
                    return Ty::Error;
                }
                if !left.is_integer() && !left.is_float() {
                    self.error(
                        span,
                        format!("'%' requires numeric operands, found {left} and {right}"),
                    );
                    return Ty::Error;
                }
                if !right.is_integer() && !right.is_float() {
                    self.error(
                        span,
                        format!("'%' requires numeric operands, found {left} and {right}"),
                    );
                    return Ty::Error;
                }
                types::common_numeric(left, right).unwrap_or(Ty::Error)
            }
        }
    }
}
