use super::*;

impl<'a> Generator<'a> {
    pub(crate) fn gen_binary_expr(&mut self, expr: &Expr, op: &BinaryOp, left: &Expr, right: &Expr) -> String {
        if *op == BinaryOp::Is {
            return self.gen_is_expr(left, right);
        }
        // C's `&&` and `||` already sequence their left operand and
        // short-circuit the right one. Their children are generated as
        // expressions with internal comma steps, so no RHS work is
        // hoisted out of the conditional.
        if matches!(op, BinaryOp::And | BinaryOp::Or) {
            let left = self.gen_expr(left);
            let right = self.gen_expr(right);
            let operator = if *op == BinaryOp::And { "&&" } else { "||" };
            return format!("({left} {operator} {right})");
        }
        let left_ty = self.ty_of(left);
        let right_ty = self.ty_of(right);
        let (steps, values) = self.order_values(vec![(left, None), (right, None)]);
        let left = &values[0];
        let right = &values[1];
        let is_eq = matches!(op, BinaryOp::Eq | BinaryOp::Neq);
        let is_ord = matches!(
            op,
            BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte
        );
        let byte_slice_eq =
            is_eq && matches!(&left_ty, Ty::Slice(element) if **element == Ty::U8);
        let concat_code = if *op == BinaryOp::Add
            && matches!(&left_ty, Ty::Slice(_))
            && matches!(&right_ty, Ty::Slice(_))
        {
            if let (Ty::Slice(a_elem), Ty::Slice(b_elem)) = (&left_ty, &right_ty) {
                if **a_elem == **b_elem {
                    let element_c = self.c_type(a_elem);
                    Some(format!(
                        "loi_slice_concat({left}, {right}, sizeof({element_c}), {}, {})",
                        expr.span.line, expr.span.column
                    ))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };
        let helper = if is_eq && !byte_slice_eq && !self.native_eq(&left_ty) {
            Some((false, left_ty.clone()))
        } else if is_ord && !self.native_ord(&left_ty) {
            Some((true, left_ty.clone()))
        } else {
            None
        };
        let code = if let Some(code) = concat_code {
            code
        } else if let Some((ord, ty)) = helper {
            let call = self.cmp_expr(&ty, ord, left, right);
            if is_eq && *op == BinaryOp::Neq {
                format!("(!{call})")
            } else if is_ord {
                let operator = match op {
                    BinaryOp::Lt => "<",
                    BinaryOp::Lte => "<=",
                    BinaryOp::Gt => ">",
                    BinaryOp::Gte => ">=",
                    _ => unreachable!(),
                };
                format!("({call} {operator} 0)")
            } else {
                call
            }
        } else if byte_slice_eq {
            let call = format!("loi_slice_eq({left}, {right})");
            if *op == BinaryOp::Eq {
                call
            } else {
                format!("(!{call})")
            }
        } else {
            self.gen_binary_plain(expr, op, left, right, left_ty.clone(), right_ty.clone(), &values, steps.clone())
        };
        Self::with_order(steps, code)
    }

    fn gen_binary_plain(&mut self, expr: &Expr, op: &BinaryOp, left: &str, right: &str, left_ty: Ty, right_ty: Ty, values: &[String], steps: Vec<String>) -> String {
        // C's `%` is integer-only; float remainder uses `fmod`.
        if *op == BinaryOp::Mod
            && (matches!(left_ty, Ty::F32 | Ty::F64)
                || matches!(right_ty, Ty::F32 | Ty::F64))
        {
            let result_ty = types::common_numeric(&left_ty, &right_ty)
                .unwrap_or(Ty::Error)
                .concretize();
            let c_type = self.c_type(&result_ty);
            format!("(({c_type})fmod({left}, {right}))")
        } else {
            let operator = match op {
                BinaryOp::Is => "==",
                BinaryOp::Eq => "==",
                BinaryOp::Neq => "!=",
                BinaryOp::Lt => "<",
                BinaryOp::Lte => "<=",
                BinaryOp::Gt => ">",
                BinaryOp::Gte => ">=",
                BinaryOp::Add => "+",
                BinaryOp::Sub => "-",
                BinaryOp::Mul => "*",
                BinaryOp::Div => "/",
                BinaryOp::Mod => "%",
                BinaryOp::BitOr => "|",
                BinaryOp::BitXor => "^",
                BinaryOp::BitAnd => "&",
                BinaryOp::Shl => "<<",
                BinaryOp::Shr => ">>",
                BinaryOp::And | BinaryOp::Or => unreachable!(),
            };
            let result_ty = if matches!(op, BinaryOp::Shl | BinaryOp::Shr)
                || (*op == BinaryOp::Add
                    && matches!(&left_ty, Ty::Slice(_))
                    && matches!(&right_ty, Ty::Slice(_)))
            {
                left_ty.concretize()
            } else {
                types::common_numeric(&left_ty, &right_ty)
                    .unwrap_or(Ty::Error)
                    .concretize()
            };
            if matches!(op, BinaryOp::Shl | BinaryOp::Shr)
                && let Some(suffix) = integer_suffix(&result_ty)
            {
                let helper = if *op == BinaryOp::Shl { "shl" } else { "shr" };
                format!(
                    "loi_{helper}_{suffix}({left}, {right}, {}, {})",
                    expr.span.line, expr.span.column
                )
            } else {
                self.gen_binary_int_code(expr, op, left, right, left_ty.clone(), right_ty.clone(), result_ty.clone(), operator, values, steps)
            }
        }
    }

    fn gen_binary_int_code(&mut self, expr: &Expr, op: &BinaryOp, left: &str, right: &str, left_ty: Ty, right_ty: Ty, result_ty: Ty, operator: &str, values: &[String], steps: Vec<String>) -> String {
        let helper = match op {
            BinaryOp::Add => Some("add"),
            BinaryOp::Sub => Some("sub"),
            BinaryOp::Mul => Some("mul"),
            BinaryOp::Div => Some("div"),
            BinaryOp::Mod => Some("rem"),
            _ => None,
        };
        if let Some(helper) = helper
            && let Some(suffix) = integer_suffix(&result_ty)
        {
            let checked = matches!(op, BinaryOp::Div | BinaryOp::Mod)
                || (is_signed_integer(&result_ty) && self.checked_arithmetic);
            if checked {
                format!(
                    "loi_{helper}_{suffix}({left}, {right}, {}, {})",
                    expr.span.line, expr.span.column
                )
            } else {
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
                        "(({c_type})((({unsigned_type})({left})) {operator} (({unsigned_type})({right}))))"
                    )
                } else {
                    format!("(({c_type})(({left}) {operator} ({right})))")
                }
            }
        } else if *op == BinaryOp::Mul
            && (matches!(&left_ty, Ty::Slice(_))
                || matches!(&right_ty, Ty::Slice(_)))
        {
            let (slice_val, count_val, elem_ty) =
                if let Ty::Slice(elem) = &left_ty {
                    (&values[0], &values[1], elem.clone())
                } else {
                    (&values[1], &values[0], {
                        if let Ty::Slice(elem) = &right_ty {
                            elem.clone()
                        } else {
                            unreachable!()
                        }
                    })
                };
            let element_c = self.c_type(&elem_ty);
            let code = format!(
                "loi_slice_repeat({slice_val}, {count_val}, sizeof({element_c}), {}, {})",
                expr.span.line, expr.span.column
            );
            Self::with_order(steps, code)
        } else if matches!(
            op,
            BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::BitAnd
        ) {
            let c_type = self.c_type(&result_ty);
            format!("(({c_type})(({left}) {operator} ({right})))")
        } else {
            format!("({left} {operator} {right})")
        }
    }

    pub(crate) fn gen_slice_literal(&mut self, expr: &Expr, element_type: &Option<Type>, elements: &[Expr]) -> String {
        let element_ty = match self.ty_of(expr) {
            Ty::Slice(element) => *element,
            _ => element_type
                .as_ref()
                .map(|ty| self.resolve_type(ty))
                .unwrap_or(Ty::Error),
        };
        if elements.is_empty() {
            "(LoiSlice){ NULL, 0 }".to_string()
        } else {
            let element_c = self.c_type(&element_ty);
            let items = elements
                .iter()
                .map(|element| (element, Some(&element_ty)))
                .collect();
            let (steps, values) = self.order_values(items);
            let code = format!(
                "(LoiSlice){{ (void*)({element_c}[]){{ {} }}, {} }}",
                values.join(", "),
                elements.len()
            );
            Self::with_order(steps, code)
        }
    }

    pub(crate) fn gen_array_literal(&mut self, expr: &Expr, kind: &ArrayLiteralKind) -> String {
        let ty = self.ty_of(expr);
        let Ty::Array(element_ty, size) = ty else {
            return "/* array literal */".to_string();
        };
        let array_c = self.c_type(&Ty::Array(element_ty.clone(), size));

        match kind {
            ArrayLiteralKind::Repeated(value, _) => {
                // `order_values` evaluates a side-effecting initializer
                // once into a temporary, so repeating the resulting
                // expression initializes every element with the same
                // value without running the expression N times.
                let (steps, values) = self.order_values(vec![(value, Some(&element_ty))]);
                let value = &values[0];
                let repeated = std::iter::repeat_n(value.as_str(), size as usize)
                    .collect::<Vec<_>>()
                    .join(", ");
                let code = format!("(({array_c}){{ {{ {repeated} }} }})");
                Self::with_order(steps, code)
            }
            ArrayLiteralKind::Explicit(elements) => {
                if elements.is_empty() {
                    format!("(({array_c}){{ {{ 0 }} }})")
                } else {
                    let items = elements
                        .iter()
                        .map(|element| (element, Some(&*element_ty)))
                        .collect();
                    let (steps, values) = self.order_values(items);
                    let code = format!("(({array_c}){{ {{ {} }} }})", values.join(", "));
                    Self::with_order(steps, code)
                }
            }
        }
    }

    pub(crate) fn gen_unary_expr(&mut self, expr: &Expr, op: &UnaryOp, operand: &Expr) -> String {
        let operand_ty = self.ty_of(operand).concretize();
        let (steps, values) = self.order_values(vec![(operand, None)]);
        let operand = &values[0];
        let code = match op {
            UnaryOp::Neg => {
                if let Some(suffix) = integer_suffix(&operand_ty) {
                    if is_signed_integer(&operand_ty) && self.checked_arithmetic {
                        format!(
                            "loi_neg_{suffix}({operand}, {}, {})",
                            expr.span.line, expr.span.column
                        )
                    } else {
                        let c_type = self.c_type(&operand_ty);
                        if is_signed_integer(&operand_ty) {
                            let unsigned_type = match &operand_ty {
                                Ty::I8 => "uint8_t",
                                Ty::I16 => "uint16_t",
                                Ty::I32 => "uint32_t",
                                Ty::I64 => "uint64_t",
                                _ => "uint64_t",
                            };
                            format!(
                                "(({c_type})((({unsigned_type})0) - (({unsigned_type})({operand}))))"
                            )
                        } else {
                            format!("(({c_type})(-({c_type})({operand})))")
                        }
                    }
                } else {
                    format!("(-{operand})")
                }
            }
            UnaryOp::Not => format!("(!{operand})"),
            UnaryOp::BitNot => {
                let c_type = self.c_type(&operand_ty);
                format!("(({c_type})(~({operand})))")
            }
        };
        Self::with_order(steps, code)
    }

    pub(crate) fn gen_cast_expr(&mut self, expr: &Expr, inner: &Expr, ty: &Type) -> String {
        let (steps, values) = self.order_values(vec![(inner, None)]);
        let source_ty = self.ty_of(inner).concretize();
        let target_ty = self.resolve_type(ty).concretize();
        // cstr <-> [u8] conversions need runtime helpers; plain numeric
        // casts use a C cast.
        if source_ty.is_cstr() && target_ty.is_slice_of_u8() {
            let code = format!("loi_cstr_to_slice({})", values[0]);
            return Self::with_order(steps, code);
        }
        if source_ty.is_slice_of_u8() && target_ty.is_cstr() {
            let code = format!(
                "loi_slice_to_cstr({}, {}, {})",
                values[0], expr.span.line, expr.span.column
            );
            return Self::with_order(steps, code);
        }
        // opaque <-> numeric casts need uintptr_t to avoid C warnings
        // on pointer-integer conversions.
        if source_ty.is_opaque() && target_ty.is_numeric() {
            let code = format!("((uintptr_t){})", values[0]);
            return Self::with_order(steps, code);
        }
        if source_ty.is_numeric() && target_ty.is_opaque() {
            let code = format!("((void*)(uintptr_t){})", values[0]);
            return Self::with_order(steps, code);
        }
        // bool <-> numeric: C converts _Bool to/from integer directly,
        // but numeric->bool needs an explicit != 0 comparison.
        if source_ty.is_bool() && target_ty.is_numeric() {
            let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
            return Self::with_order(steps, code);
        }
        if source_ty.is_numeric() && target_ty.is_bool() {
            let code = format!("(({}) != 0)", values[0]);
            return Self::with_order(steps, code);
        }
        // mark <-> numeric: marks are i32 in the C ABI, so a direct cast
        // suffices.
        if source_ty.is_mark() && target_ty.is_numeric() {
            let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
            return Self::with_order(steps, code);
        }
        if source_ty.is_numeric() && target_ty.is_mark() {
            let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
            return Self::with_order(steps, code);
        }
        // choice -> numeric: extract the tag field.
        if source_ty.is_choice() && target_ty.is_numeric() {
            let code = format!("(({})({}).loi_f_tag)", self.c_type(&target_ty), values[0]);
            return Self::with_order(steps, code);
        }
        // Raw pointers interconvert with integers and the other
        // address-like handles through uintptr_t.
        if source_ty.is_ptr() && target_ty.is_numeric() {
            let code = format!("((uintptr_t){})", values[0]);
            return Self::with_order(steps, code);
        }
        if source_ty.is_numeric() && target_ty.is_ptr() {
            let code = format!("(({})(uintptr_t){})", self.c_type(&target_ty), values[0]);
            return Self::with_order(steps, code);
        }
        if (source_ty.is_opaque() || source_ty.is_cstr() || source_ty.is_ptr())
            && target_ty.is_ptr()
        {
            let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
            return Self::with_order(steps, code);
        }
        if source_ty.is_ptr() && (target_ty.is_opaque() || target_ty.is_cstr()) {
            let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
            return Self::with_order(steps, code);
        }
        let c_type = self.c_type(&target_ty);
        let code = format!("(({c_type}){})", values[0]);
        Self::with_order(steps, code)
    }

    pub(crate) fn gen_alloc_expr(&mut self, expr: &Expr, target: &Expr, element_type: &Type, count: &Expr) -> String {
        let element_c = self.c_type(&self.resolve_type(element_type));
        let (mut steps, target_place) = self.gen_place(target);
        let target_ty = self.ty_of(target).concretize();
        let c_type = self.c_type(&target_ty);
        let target_ptr = self.declare_temp_typed(&format!("{c_type}*"), "alloc_target");
        steps.push(format!("{target_ptr} = &({target_place})"));
        let (count_steps, count_value) = self.ordered_expr(count, None, false);
        steps.extend(count_steps);
        let code = format!(
            "(*{target_ptr} = loi_alloc_slice((size_t)({count_value}), sizeof({element_c}), {}, {}))",
            expr.span.line, expr.span.column
        );
        Self::with_order(steps, code)
    }

    /// Concrete choice name for a variant-reference base. The monomorphizer
    /// normally rewrites `Name<T>.Variant` to an identifier; this also accepts
    /// an unrewritten instantiated base.
    fn choice_base_name(&self, base: &Expr) -> Option<String> {
        match &base.kind {
            ExprKind::Ident(name) if self.choices.contains_key(name) => Some(name.clone()),
            ExprKind::GenericType { name, type_args } => {
                let concrete = crate::monomorphize::instantiation_name(name, type_args);
                self.choices.contains_key(&concrete).then_some(concrete)
            }
            _ => None,
        }
    }

    pub(crate) fn gen_member_expr(&mut self, expr: &Expr, base: &Expr, field: &str) -> String {
        if let ExprKind::Ident(name) = &base.kind
            && self.marks.contains_key(name)
        {
            return self.c_mark_variant(name, field);
        }
        // `Choice.Variant` without a payload constructs the value directly.
        if let Some(name) = self.choice_base_name(base)
            && let Some((index, None)) = self.choice_variant_entry(&name, field)
        {
            let choice_c = self.c_interface(&name);
            return format!("(({choice_c}){{ .loi_f_tag = {index}u }})");
        }
        let base_ty = self.ty_of(base);
        if field == "len" && matches!(base_ty, Ty::Slice(_)) {
            let (steps, values) = self.order_values(vec![(base, None)]);
            let code = format!("((uint64_t)({}).len)", values[0]);
            return Self::with_order(steps, code);
        }
        if field == "len"
            && let Ty::Array(_, size) = base_ty
        {
            return format!("((uint64_t){size})");
        }
        if let Ty::Choice(choice) = base_ty {
            let (steps, values) = self.order_values(vec![(base, None)]);
            let helper = self.c_choice_getter(&choice, field);
            let code = format!(
                "{helper}({}, {}, {})",
                values[0], expr.span.line, expr.span.column
            );
            return Self::with_order(steps, code);
        }
        let (steps, values) = self.order_values(vec![(base, None)]);
        let code = format!("({}).{}", values[0], self.c_field(field));
        Self::with_order(steps, code)
    }

    pub(crate) fn gen_index_expr(&mut self, expr: &Expr, base: &Expr, index: &Expr) -> String {
        let base_ty = self.ty_of(base);
        let (element_ty, array_length) = match &base_ty {
            Ty::Slice(element) => ((**element).clone(), None),
            Ty::Array(element, size) => ((**element).clone(), Some(*size)),
            _ => (Ty::Error, None),
        };
        let element_c = self.c_type(&element_ty);
        let (mut steps, values) = self.order_values(vec![(base, None), (index, None)]);
        let base_value = values[0].clone();
        let index_value = &values[1];
        let code = match array_length {
            Some(length) => {
                let base_address = if self.is_place(base) {
                    format!("&({base_value})")
                } else {
                    let temp = self.declare_temp(&base_ty, "array");
                    steps.push(format!("{temp} = {base_value}"));
                    format!("&({temp})")
                };
                format!(
                    "(*({element_c}*)loi_array_index((const void*)({base_address}), (size_t)({index_value}), {length}, sizeof({element_c}), {}, {}))",
                    expr.span.line, expr.span.column
                )
            }
            None => format!(
                "(*({element_c}*)loi_index(({base_value}), (size_t)({index_value}), sizeof({element_c}), {}, {}))",
                expr.span.line, expr.span.column
            ),
        };
        Self::with_order(steps, code)
    }


    pub(crate) fn gen_expr(&mut self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::GenericType { .. } => String::new(),
            ExprKind::Int(value) => c_int_literal(value),
            ExprKind::Float(value) => c_float_literal(value),
            ExprKind::Bool(value) => value.to_string(),
            ExprKind::Char(value) => value.to_string(),
            ExprKind::String(text) => {
                let index = self.string_index(text);
                format!("(LoiSlice){{ (void*)loi_str_{index}, {} }}", text.len())
            }
            ExprKind::SliceLiteral { element_type, elements } => self.gen_slice_literal(expr, element_type, elements),
            ExprKind::ArrayLiteral { kind, .. } => self.gen_array_literal(expr, kind),
            ExprKind::Ident(name) => self.var_ref(name),
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                self.interface_literal_code(name, fields)
            }
            ExprKind::Unary { op, operand } => self.gen_unary_expr(expr, op, operand),
            ExprKind::Binary { op, left, right } => self.gen_binary_expr(expr, op, left, right),
            ExprKind::Cast { expr: inner, ty } => self.gen_cast_expr(expr, inner, ty),
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => self.gen_call(callee, type_args, args),
            ExprKind::Alloc { target, element_type, count } => self.gen_alloc_expr(expr, target, element_type, count),
            ExprKind::Move(value) => self.gen_expr(value),
            ExprKind::Copy(value) => {
                let ty = self.ty_of(value).concretize();
                if self.ty_contains_slice(&ty) {
                    self.ensure_clone_helper(&ty);
                    let helper = self.clone_helper_name(&ty);
                    let (steps, values) = self.order_values(vec![(value, None)]);
                    let code = format!(
                        "{helper}({}, {}, {})",
                        values[0], expr.span.line, expr.span.column
                    );
                    Self::with_order(steps, code)
                } else {
                    self.gen_expr(value)
                }
            }
            ExprKind::Member { base, field } => self.gen_member_expr(expr, base, field),
            ExprKind::Index { base, index } => self.gen_index_expr(expr, base, index),
            ExprKind::Comptime(inner) => match self.const_expr_value(inner) {
                Some(value) => self.const_value_code(&value),
                None => self.gen_expr(inner),
            },
            ExprKind::Await(inner) => {
                let task_ty = self.ty_of(inner);
                let Ty::Task(result) = task_ty else {
                    return "/* await of non-task */ 0".to_string();
                };
                let helper = self.ensure_await_helper(&result);
                let (steps, value) = self.ordered_expr(inner, None, false);
                let code = format!("{helper}({value})");
                Self::with_order(steps, code)
            }
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                unreachable!("quote/unquote must be expanded before codegen")
            }
        }
    }

}

pub(crate) fn gen_expr(builder: &mut IrBuilder, expr: &Expr) -> Result<Reg, CodegenError> {
    match &expr.kind {
        ExprKind::GenericType { name, .. } => Err(CodegenError::new(
            format!("generic choice '{name}' was not monomorphized"),
        )),
        ExprKind::Int(text) => {
            let digits = text.replace('_', "");
            // Detect hex/binary prefixes
            let (radix, digits) =
                if let Some(rest) = digits.strip_prefix("0x").or(digits.strip_prefix("0X")) {
                    (16, rest)
                } else if let Some(rest) = digits.strip_prefix("0b").or(digits.strip_prefix("0B")) {
                    (2, rest)
                } else {
                    (10, digits.as_str())
                };
            let value: i128 = i128::from_str_radix(digits, radix).unwrap_or(0);
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Imm(reg, IrType::Int(32), value));
            Ok(reg)
        }
        ExprKind::Float(text) => {
            let value: f64 = text.replace('_', "").parse().unwrap_or(0.0);
            let reg = builder.fresh_reg();
            // For floats, we store the bits as an integer immediate
            builder.emit_inst(IrInst::Imm(reg, IrType::Float(64), value.to_bits() as i128));
            Ok(reg)
        }
        ExprKind::Bool(value) => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Imm(reg, IrType::Bool, if *value { 1 } else { 0 }));
            Ok(reg)
        }
        ExprKind::Char(value) => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Imm(reg, IrType::Int(32), *value as i128));
            Ok(reg)
        }
        ExprKind::String(_) | ExprKind::SliceLiteral { .. } => Err(CodegenError::new(
            "string and slice literals are not supported by the draft IR backend",
        )),
        ExprKind::Ident(name) => {
            let reg = builder.get_var_reg(name);
            builder.emit_inst(IrInst::Load(reg, IrType::Int(32), reg));
            Ok(reg)
        }
        ExprKind::Binary { op, left, right } => gen_ir_binary_expr(builder, op, left, right),
        ExprKind::Unary { op, operand } => gen_ir_unary_expr(builder, op, operand),
        ExprKind::Call { callee, args, .. } => gen_ir_call(builder, callee, args),
        ExprKind::Alloc { .. } => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::AllocSlice(reg, IrType::Int(32), Reg(0), Reg(0)));
            Ok(reg)
        }
        ExprKind::InterfaceLiteral { .. } => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Alloca(reg, IrType::Int(32)));
            Ok(reg)
        }
        ExprKind::Cast { .. } => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::BitCast(
                reg,
                IrType::Int(32),
                IrType::Int(32),
                Reg(0),
            ));
            Ok(reg)
        }
        ExprKind::Move(inner) | ExprKind::Copy(inner) => gen_expr(builder, inner),
        ExprKind::Member { base, field: _ } => gen_ir_member(builder, base),
        ExprKind::Index { base, index } => gen_ir_index(builder, base, index),
        ExprKind::Comptime(inner) => gen_expr(builder, inner),
        ExprKind::Await(_) => Err(CodegenError::new(
            "async/await is not supported by the draft IR backend".to_string(),
        )),
        ExprKind::ArrayLiteral { kind, .. } => gen_ir_array_literal(builder, kind),
        ExprKind::Quote(_) | ExprKind::Unquote(_) => Err(CodegenError::new(
            "quote/unquote must be expanded before IR generation".to_string(),
        )),
    }
}


fn gen_ir_binary_expr(builder: &mut IrBuilder, op: &BinaryOp, left: &Expr, right: &Expr) -> Result<Reg, CodegenError> {
        let lhs = gen_expr(builder, left)?;
        let rhs = gen_expr(builder, right)?;
        let result = builder.fresh_reg();
        let bin_op = match op {
            BinaryOp::Add => BinOp::Add,
            BinaryOp::Sub => BinOp::Sub,
            BinaryOp::Mul => BinOp::Mul,
            BinaryOp::Div => BinOp::SDiv,
            BinaryOp::Mod => BinOp::SRem,
            BinaryOp::BitAnd => BinOp::And,
            BinaryOp::BitOr => BinOp::Or,
            BinaryOp::BitXor => BinOp::Xor,
            BinaryOp::Shl => BinOp::Shl,
            BinaryOp::Shr => BinOp::AShr,
            _ => BinOp::Add,
        };
        builder.emit_inst(IrInst::BinOp(bin_op, IrType::Int(32), result, lhs, rhs));
        Ok(result)
}

fn gen_ir_unary_expr(builder: &mut IrBuilder, op: &UnaryOp, operand: &Expr) -> Result<Reg, CodegenError> {
        let operand_reg = gen_expr(builder, operand)?;
        let result = builder.fresh_reg();
        let un_op = match op {
            UnaryOp::Neg => UnOp::Neg,
            UnaryOp::Not => UnOp::Not,
            UnaryOp::BitNot => UnOp::BitNot,
        };
        builder.emit_inst(IrInst::UnOp(un_op, IrType::Int(32), result, operand_reg));
        Ok(result)
}

fn gen_ir_call(builder: &mut IrBuilder, callee: &Expr, args: &[CallArg]) -> Result<Reg, CodegenError> {
        if let ExprKind::Ident(name) = &callee.kind {
            let mut arg_regs = Vec::new();
            for arg in args {
                let arg_reg = gen_expr(builder, &arg.value)?;
                arg_regs.push(arg_reg);
            }
            let result = builder.fresh_reg();
            builder.emit_inst(IrInst::Call(
                result,
                name.clone(),
                arg_regs,
                IrType::Int(32),
            ));
            Ok(result)
        } else {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::BinOp(
                BinOp::Add,
                IrType::Int(32),
                reg,
                Reg(0),
                Reg(0),
            ));
            Ok(reg)
        }
}

fn gen_ir_member(builder: &mut IrBuilder, base: &Expr) -> Result<Reg, CodegenError> {
        let base_reg = gen_expr(builder, base)?;
        let result = builder.fresh_reg();
        // Simplified: just add field offset (0 for now, real implementation needs field offsets)
        builder.emit_inst(IrInst::GetElemPtr(
            result,
            IrType::Int(32),
            base_reg,
            Reg(0),
        ));
        Ok(result)
}

fn gen_ir_index(builder: &mut IrBuilder, base: &Expr, index: &Expr) -> Result<Reg, CodegenError> {
        let base_reg = gen_expr(builder, base)?;
        let index_reg = gen_expr(builder, index)?;
        let result = builder.fresh_reg();
        builder.emit_inst(IrInst::IndexSlice(
            result,
            IrType::Int(32),
            base_reg,
            index_reg,
        ));
        Ok(result)
}

fn gen_ir_array_literal(builder: &mut IrBuilder, kind: &ArrayLiteralKind) -> Result<Reg, CodegenError> {
        match kind {
            ArrayLiteralKind::Repeated(value, _) => gen_expr(builder, value),
            ArrayLiteralKind::Explicit(elements) => {
                // For array literals, we'd need to allocate and initialize
                // For now, just evaluate the first element as a placeholder
                if let Some(first) = elements.first() {
                    gen_expr(builder, first)
                } else {
                    let reg = builder.fresh_reg();
                    builder.emit_inst(IrInst::Imm(reg, IrType::Int(32), 0));
                    Ok(reg)
                }
            }
        }
}
