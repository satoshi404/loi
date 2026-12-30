use super::*;
impl<'a> Emitter<'a> {
    pub(crate) fn emit_globals(&mut self) -> Result<String, String> {
        let mut out = String::new();
        let order: Vec<String> = self.global_order.clone();
        for name in &order {
            // `Code` values are compile-time only: they are expanded by
            // `splice` before either backend runs and have no runtime
            // representation, so no global slot is emitted for them.
            if let Some(decl) = self.globals.get(name).copied()
                && let Some(ty) = &decl.ty
                && self.ast_type(ty).ok() == Some(crate::types::Ty::Code)
            {
                continue;
            }
            if matches!(
                self.global_values.get(name),
                Some(crate::const_eval::ConstValue::Code(_))
            ) {
                continue;
            }
            let ty = self.global_type(name)?;
            let llvm = self.llvm_type(&ty)?;
            let symbol = format!("@loi_g_{name}");
            let align = self
                .globals
                .get(name)
                .and_then(|decl| decl.with_attrs.as_ref())
                .and_then(|attrs| attrs.int_attr("align"))
                .or_else(|| self.type_alignment(&ty));
            let align = align
                .map(|value| format!(", align {value}"))
                .unwrap_or_default();
            let value = self.global_values.get(name).cloned();
            let Some(value) = value.as_ref() else {
                out.push_str(&format!(
                    "{symbol} = internal global {llvm} {}{align}\n",
                    self.zero_value(&ty)?
                ));
                continue;
            };
            let (initializer, arrays) = self.global_const(value, &ty, name)?;
            for array in arrays {
                out.push_str(&array);
                out.push('\n');
            }
            out.push_str(&format!(
                "{symbol} = internal global {llvm} {initializer}{align}\n"
            ));
        }
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out)
    }
    pub(crate) fn global_const(
        &mut self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
        name: &str,
    ) -> Result<(String, Vec<String>), String> {
        use crate::const_eval::ConstValue;
        match value {
            ConstValue::Void => Ok(("0".to_string(), Vec::new())),
            ConstValue::Int(_) | ConstValue::UInt(_) => {
                Ok((self.const_integer(value, ty)?, Vec::new()))
            }
            ConstValue::Float(number) => Ok((Self::const_float(*number, ty), Vec::new())),
            ConstValue::Bool(flag) => Ok((flag.to_string(), Vec::new())),
            ConstValue::Char(_) => Ok((self.const_integer(value, ty)?, Vec::new())),
            ConstValue::Mark {
                name: mark,
                variant,
            } => {
                let variants = self
                    .marks
                    .get(mark)
                    .ok_or_else(|| format!("LLVM backend could not resolve mark '{mark}'"))?;
                let (_, index) =
                    variants
                        .iter()
                        .find(|(key, _)| key == variant)
                        .ok_or_else(|| {
                            format!("LLVM backend: mark '{mark}' has no variant '{variant}'")
                        })?;
                Ok((index.to_string(), Vec::new()))
            }
            ConstValue::String(text) => {
                let array = format!("@loi_g_{name}.data");
                let definition = format!(
                    "{array} = internal constant [{} x i8] c\"{}\"",
                    text.len() + 1,
                    escape(text)
                );
                Ok((
                    format!("{{ ptr {array}, {} {} }}", self.size_llvm(), text.len()),
                    vec![definition],
                ))
            }
            ConstValue::CStr(text) => {
                let array = format!("@loi_g_{name}.data");
                let definition = format!(
                    "{array} = internal constant [{} x i8] c\"{}\"",
                    text.len() + 1,
                    escape(text)
                );
                Ok((format!("ptr {array}"), vec![definition]))
            }
            ConstValue::Array { .. } => Ok((self.const_scalar(value, ty)?, Vec::new())),
            ConstValue::Slice { element, values: items } => self.global_const_slice(element, items, name, ty),
            ConstValue::Shape {
                name: shape,
                fields,
            } => {
                let declared = self
                    .shapes
                    .get(shape)
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{shape}'"))?;
                let mut values = Vec::new();
                for (field, field_type) in declared {
                    let ty = self.ast_type(field_type)?;
                    let value = fields
                        .iter()
                        .find(|(key, _)| key == field)
                        .map(|(_, value)| value)
                        .ok_or_else(|| {
                            format!("LLVM backend: shape '{shape}' has no field '{field}'")
                        })?;
                    values.push(self.typed_const(value, &ty)?);
                }
                Ok((format!("{{ {} }}", values.join(", ")), Vec::new()))
            }
            ConstValue::Choice { .. } => Ok((self.const_scalar(value, ty)?, Vec::new())),
            ConstValue::Code(_) => Err(format!(
                "LLVM backend does not support global initializer for '{name}'"
            )),
        }
    }
    pub(crate) fn typed_const(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        let llvm = self.llvm_type(ty)?;
        Ok(format!("{} {}", llvm, self.const_scalar(value, ty)?))
    }
    /// Constant choice aggregate. Payloads restricted by the checker are
    /// scalar-like, so their bit pattern can be placed in the integer backing
    /// array. Shape payload constants would need a compile-time bitcast and
    /// stay on the C11 path until such a case appears.
    pub(crate) fn const_choice(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        let ConstValue::Choice {
            name: _,
            variant,
            payload,
        } = value
        else {
            return Err("LLVM backend: expected a choice constant".to_string());
        };
        let Ty::Choice(choice) = ty else {
            return Err("LLVM backend: expected a choice type".to_string());
        };
        let info = self
            .choices
            .get(choice)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
        let entry = info
            .variants
            .iter()
            .find(|candidate| candidate.name == *variant)
            .ok_or_else(|| format!("LLVM backend: choice '{choice}' has no variant '{variant}'"))?;
        let layout = self.choice_layout(choice)?;
        let Some(payload_ast) = &entry.ty else {
            return Err(format!(
                "LLVM backend: payload-free choice variant '{choice}.{variant}' is not supported yet"
            ));
        };
        let payload_ty = self.ast_type(payload_ast)?;
        let payload_word = match (&**payload, &payload_ty) {
            (ConstValue::Float(number), Ty::F32) => format!("{}", (*number as f32).to_bits()),
            (ConstValue::Float(number), _) => format!("{}", number.to_bits()),
            (_, Ty::F32 | Ty::F64 | Ty::FloatLiteral) => {
                return Err("LLVM backend cannot encode this float choice payload".to_string());
            }
            (ConstValue::Bool(flag), Ty::Bool) => u8::from(*flag).to_string(),
            (ConstValue::Mark { name, variant }, Ty::Mark(expected)) => {
                if name != expected {
                    return Err(format!(
                        "LLVM backend: choice payload mark '{name}' does not match '{expected}'"
                    ));
                }
                let variants = self
                    .marks
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve mark '{name}'"))?;
                let (_, index) =
                    variants
                        .iter()
                        .find(|(key, _)| key == variant)
                        .ok_or_else(|| {
                            format!("LLVM backend: mark '{name}' has no variant '{variant}'")
                        })?;
                index.to_string()
            }
            _ => self.const_integer(payload, &payload_ty)?,
        };
        let mut words = vec![format!("{} {}", layout.element, payload_word)];
        words.extend(std::iter::repeat_n(
            format!("{} 0", layout.element),
            layout.words as usize - 1,
        ));
        Ok(format!(
            "{{ i32 {}, {} [{}] }}",
            entry.index,
            layout.backing,
            words.join(", ")
        ))
    }
    pub(crate) fn const_scalar(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        match value {
            ConstValue::Int(_) | ConstValue::UInt(_) => self.const_integer(value, ty),
            ConstValue::Float(number) => Ok(Self::const_float(*number, ty)),
            ConstValue::Bool(flag) => Ok(flag.to_string()),
            ConstValue::Mark { name, variant } => {
                let variants = self
                    .marks
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve mark '{name}'"))?;
                let (_, index) =
                    variants
                        .iter()
                        .find(|(key, _)| key == variant)
                        .ok_or_else(|| {
                            format!("LLVM backend: mark '{name}' has no variant '{variant}'")
                        })?;
                Ok(index.to_string())
            }
            ConstValue::Choice { .. } => self.const_choice(value, ty),
            ConstValue::Array { element, values } => {
                let element_llvm = self.llvm_type(element)?;
                let items = values
                    .iter()
                    .map(|item| self.typed_const(item, element))
                    .collect::<Result<Vec<_>, _>>()?;
                if items.is_empty() {
                    Ok("zeroinitializer".to_string())
                } else {
                    let _ = element_llvm;
                    Ok(format!("[{}]", items.join(", ")))
                }
            }
            _ => Err("LLVM backend does not support this global initializer".to_string()),
        }
    }
    /// LLVM literal floats need a decimal point or exponent; Rust's `Display`
    /// prints integral values as bare integers (for example `55`), which clang
    /// rejects in a `double` constant. `float` constants must also be exactly
    /// representable, so they are emitted as the canonical bit pattern used by
    /// clang for C11 `0.86f` literals.
    pub(crate) fn const_float(number: f64, ty: &Ty) -> String {
        if *ty == Ty::F32 {
            let value = number as f32;
            if value.is_nan() {
                return "nan".to_string();
            }
            if value.is_infinite() {
                return if value.is_sign_negative() {
                    "-inf".to_string()
                } else {
                    "inf".to_string()
                };
            }
            return format!("0x{:016X}", (value as f64).to_bits());
        }
        if number.is_nan() {
            return "nan".to_string();
        }
        if number.is_infinite() {
            return if number.is_sign_negative() {
                "-inf".to_string()
            } else {
                "inf".to_string()
            };
        }
        normalize_float_text(number.to_string())
    }
    pub(crate) fn const_integer(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        let raw = match value {
            ConstValue::Int(number) => *number as u128,
            ConstValue::UInt(number) => *number,
            _ => return Err("LLVM backend: expected an integer constant".to_string()),
        };
        let bits = match ty {
            Ty::I8 | Ty::U8 => 8,
            Ty::I16 | Ty::U16 => 16,
            Ty::I32 | Ty::U32 | Ty::Mark(_) => 32,
            _ => 64,
        };
        let masked = if bits == 64 {
            raw
        } else {
            raw & ((1u128 << bits) - 1)
        };
        Ok(masked.to_string())
    }
    /// Evaluate a constant integer expression. Returns None if not a constant.
    pub(crate) fn const_int(expr: &crate::ast::Expr) -> Option<i128> {
        match &expr.kind {
            crate::ast::ExprKind::Int(text) => crate::ast::parse_integer_literal(text),
            crate::ast::ExprKind::Unary {
                op: crate::ast::UnaryOp::Neg,
                operand,
            } => Some(Self::const_int(operand)?.saturating_neg()),
            crate::ast::ExprKind::Binary { op, left, right } => {
                let left = Self::const_int(left)?;
                let right = Self::const_int(right)?;
                match op {
                    crate::ast::BinaryOp::Add => {
                        Some(left.checked_add(right).unwrap_or(if right >= 0 {
                            i128::MAX
                        } else {
                            i128::MIN
                        }))
                    }
                    crate::ast::BinaryOp::Sub => {
                        Some(left.checked_sub(right).unwrap_or(if right < 0 {
                            i128::MAX
                        } else {
                            i128::MIN
                        }))
                    }
                    crate::ast::BinaryOp::Mul => Some(left.checked_mul(right).unwrap_or(
                        if (left < 0) ^ (right < 0) {
                            i128::MIN
                        } else {
                            i128::MAX
                        },
                    )),
                    crate::ast::BinaryOp::Div => {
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
                    crate::ast::BinaryOp::Mod => {
                        if right == 0 {
                            None
                        } else {
                            Some(left.checked_rem(right).unwrap_or(0))
                        }
                    }
                    crate::ast::BinaryOp::BitAnd => Some(left & right),
                    crate::ast::BinaryOp::BitOr => Some(left | right),
                    crate::ast::BinaryOp::BitXor => Some(left ^ right),
                    crate::ast::BinaryOp::Shl => {
                        if !(0..128).contains(&right) {
                            None
                        } else {
                            Some(left.wrapping_shl(right as u32))
                        }
                    }
                    crate::ast::BinaryOp::Shr => {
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
    pub(crate) fn global_const_slice(
        &mut self,
        element: &Ty,
        items: &[crate::const_eval::ConstValue],
        name: &str,
        ty: &Ty,
    ) -> Result<(String, Vec<String>), String> {
    let element_llvm = self.llvm_type(element)?;
    let values = items
        .iter()
        .map(|item| self.typed_const(item, element))
        .collect::<Result<Vec<_>, _>>()?;
    let array = format!("@loi_g_{name}.data");
    let definition = if values.is_empty() {
        format!("{array} = internal constant [0 x {element_llvm}] zeroinitializer")
    } else {
        format!(
            "{array} = internal constant [{} x {element_llvm}] [{}]",
            values.len(),
            values.join(", ")
        )
    };
    Ok((
        format!("{{ ptr {array}, {} {} }}", self.size_llvm(), values.len()),
        vec![definition],
    ))
}
}
