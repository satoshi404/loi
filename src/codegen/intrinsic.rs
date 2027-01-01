use super::*;

impl<'a> Generator<'a> {
    pub(crate) fn gen_intrinsic_call(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        _span: Span,
    ) -> Option<String> {
        match name {
            "addr_of" | "ptr_of" | "slice_ptr" | "deref" | "ptr_offset" | "ptr_is_null"
            | "ptr_null" | "callback" => self.gen_intrinsic_pointer(name, type_args, args, _span),
            "zeroed" | "assert_eq" | "view" | "len" | "sqrt" | "floor" | "ceil" | "fabs"
            | "pow" | "fmod" => self.gen_intrinsic_value(name, type_args, args, _span),
            "print" | "eprint" | "panic" | "print_int" | "print_float" => {
                self.gen_intrinsic_output(name, args, _span)
            }
            "printf" => self.gen_intrinsic_printf(args, _span),
            "format" | "fmt::" => self.gen_intrinsic_format(args, _span),
            "read_file" | "write_file" | "read_stdin" | "read_line" | "clock_time"
            | "sleep_ms" => self.gen_intrinsic_io(name, args, _span),
            _ => None,
        }
    }

    fn gen_intrinsic_pointer(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        _span: Span,
    ) -> Option<String> {
        match name {
            "addr_of" => {
                let arg = args.first()?;
                let (steps, place) = self.gen_place(&arg.value);
                Some(Self::with_order(steps, format!("(&({place}))")))
            }
            "ptr_of" | "slice_ptr" => {
                // `ptr_of(xs)` / `slice_ptr(xs)` returns a raw pointer to the
                // underlying buffer of a slice: `(T *)xs.data`.
                let arg = args.first()?;
                let ty = self.ty_of(&arg.value).concretize();
                let Ty::Slice(element) = ty else {
                    return None;
                };
                let element_c = self.c_type(&element);
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                Some(Self::with_order(
                    steps,
                    format!("(({element_c} *)({value}).data)"),
                ))
            }
            "deref" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                Some(Self::with_order(steps, format!("(*({value}))")))
            }
            "ptr_offset" => {
                args.get(1)?;
                let items = args.iter().take(2).map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                Some(Self::with_order(
                    steps,
                    format!("(({}) + ({}))", values[0], values[1]),
                ))
            }
            "ptr_is_null" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                Some(Self::with_order(steps, format!("(({value}) == NULL)")))
            }
            "ptr_null" => {
                let inner = type_args.first().map(|ty| self.resolve_type(ty))?;
                let pointer = self.c_type(&inner);
                Some(format!("(({pointer}*)0)"))
            }
            "ptr_cast" => {
                let arg = args.first()?;
                let p = self.gen_expr(&arg.value);
                let inner = type_args.first().map(|ty| self.resolve_type(ty))?;
                let pointer = self.c_type(&inner);
                Some(format!("(({pointer}*)({p}))"))
            }
            "callback" => {
                let arg = args.first()?;
                let ExprKind::Ident(flow) = &arg.value.kind else {
                    return None;
                };
                // The flow's C symbol already has the callback signature, so it
                // is passed directly instead of generating a thunk.
                Some(self.c_func(flow))
            }
            _ => None,
        }
    }

    fn gen_intrinsic_value(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        _span: Span,
    ) -> Option<String> {
        match name {
            "sizeof" => {
                let ty = type_args.first().map(|ty| self.resolve_type(ty))?;
                let c_ty = self.c_type(&ty);
                Some(format!("((uint64_t)sizeof({c_ty}))"))
            }
            "alignof" => {
                let ty = type_args.first().map(|ty| self.resolve_type(ty))?;
                let c_ty = self.c_type(&ty);
                // C11 _Alignof gives the required alignment.
                Some(format!("((uint64_t)_Alignof({c_ty}))"))
            }
            "zeroed" => {
                let ty = type_args.first().map(|ty| self.resolve_type(ty))?;
                let c_ty = self.c_type(&ty);
                // A C compound literal zeroes scalars, pointers and aggregates
                // alike, matching the LLVM `zeroinitializer` used for
                // uninitialized typed bindings.
                Some(format!("({c_ty}){{0}}"))
            }
            "assert_eq" => {
                if args.len() != 2 {
                    return None;
                }
                let left = &args[0].value;
                let right = &args[1].value;
                let neq = Expr {
                    kind: ExprKind::Binary {
                        op: BinaryOp::Neq,
                        left: Box::new(left.clone()),
                        right: Box::new(right.clone()),
                    },
                    span: _span,
                };
                let cmp = self.gen_expr(&neq);
                Some(format!(
                    "({cmp} ? (printf(\"assertion failed: not equal\\n\"), 1) : 0)"
                ))
            }
            "len" => {
                let arg = args.first()?;
                if let Ty::Array(_, size) = self.ty_of(&arg.value) {
                    return Some(format!("((uint64_t){size})"));
                }
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                let slice_ty = self.ty_of(&arg.value);
                let slice_c = self.c_type(&slice_ty);
                let temp = self.declare_temp_typed(&slice_c, "len_arg");
                let mut steps = steps;
                steps.push(format!("{temp} = {value}"));
                Some(Self::with_order(steps, format!("((uint64_t){temp}.len)")))
            }
            "view" => {
                args.get(2)?;
                let element = match self.ty_of(&args[0].value) {
                    Ty::Slice(element) => element.concretize(),
                    _ => Ty::U8,
                };
                let items = args.iter().map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                let element_c = self.c_type(&element);
                let call = format!(
                    "loi_view({}, (uint64_t)({}), (uint64_t)({}), sizeof({}), {}, {})",
                    values[0], values[1], values[2], element_c, _span.line, _span.column
                );
                Some(Self::with_order(steps, call))
            }
            "sqrt" | "floor" | "ceil" | "fabs" => {
                let arg = args.first()?;
                let value = self.gen_expr(&arg.value);
                Some(format!("{name}({value})"))
            }
            "pow" | "fmod" => {
                args.get(1)?;
                let items = args.iter().take(2).map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                let call = format!("{name}({}, {})", values[0], values[1]);
                Some(Self::with_order(steps, call))
            }
            _ => None,
        }
    }

    fn gen_intrinsic_output(
        &mut self,
        name: &str,
        args: &[CallArg],
        _span: Span,
    ) -> Option<String> {
        match name {
            "print" | "eprint" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                // Declare the temporary without evaluating the argument. The
                // assignment is a comma step in the returned expression, so a
                // short-circuited operand never runs it.
                let slice_ty = self.ty_of(&arg.value);
                let slice_c = self.c_type(&slice_ty);
                let temp = self.declare_temp_typed(&slice_c, "print_arg");
                let mut steps = steps;
                steps.push(format!("{temp} = {value}"));
                let stream = if name == "print" { "stdout" } else { "stderr" };
                Some(Self::with_order(
                    steps,
                    format!("fwrite({temp}.data, 1, {temp}.len, {stream})"),
                ))
            }
            "panic" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                let slice_ty = self.ty_of(&arg.value);
                let slice_c = self.c_type(&slice_ty);
                let temp = self.declare_temp_typed(&slice_c, "panic_arg");
                let mut steps = steps;
                steps.push(format!("{temp} = {value}"));
                Some(Self::with_order(
                    steps,
                    format!(
                        "loi_panic({temp}.data, {temp}.len, {}, {})",
                        _span.line, _span.column
                    ),
                ))
            }
            "print_int" => {
                let arg = args.first()?;
                let ty = self.ty_of(&arg.value).concretize();
                let value = self.gen_expr(&arg.value);
                if matches!(ty, Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64) {
                    Some(format!("loi_print_uint((uint64_t)({value}))"))
                } else {
                    Some(format!("loi_print_int((int64_t)({value}))"))
                }
            }
            "print_float" => {
                let value = self.gen_expr(&args.first()?.value);
                Some(format!("loi_print_float((double)({value}))"))
            }
            _ => None,
        }
    }

    fn gen_intrinsic_printf(&mut self, args: &[CallArg], _span: Span) -> Option<String> {
        let fmt = args.first()?;
        let ExprKind::String(text) = &fmt.value.kind else {
            return None;
        };
        let pieces = crate::format::parse_format(text).ok()?;
        let specs = pieces
            .iter()
            .filter_map(|piece| match piece {
                crate::format::FormatPiece::Spec(spec) => Some(spec),
                crate::format::FormatPiece::Text(_) => None,
            })
            .collect::<Vec<_>>();
        let cstr_ty = Ty::CStr;
        let items = specs
            .iter()
            .zip(args.iter().skip(1))
            .map(|(spec, arg)| {
                if spec.kind() == Some(crate::format::FormatKind::Str) {
                    (&arg.value, Some(&cstr_ty))
                } else {
                    (&arg.value, None)
                }
            })
            .collect();
        let (steps, values) = self.order_values(items);
        // The literal already has a trailing NUL, so it is safe as a C
        // string without creating another static array.
        let index = self.string_index(text);
        let mut lowered = vec![format!("((const char*)loi_str_{index})")];
        for (spec, value) in specs.iter().zip(values) {
            if spec.kind() == Some(crate::format::FormatKind::Str) {
                lowered.push(value);
            } else {
                lowered.push(format!("(({})( {value} ))", spec.c_cast()));
            }
        }
        let call = format!("printf({})", lowered.join(", "));
        Some(Self::with_order(steps, call))
    }

    fn gen_intrinsic_format(&mut self, args: &[CallArg], _span: Span) -> Option<String> {
        let fmt = args.first()?;
        let ExprKind::String(text) = &fmt.value.kind else {
            return None;
        };
        let pieces = crate::format::parse_braced_format(text).ok()?;
        let mut fmt_c = String::new();
        let mut arg_items: Vec<(&Expr, Option<&Ty>)> = Vec::new();
        let mut arg_kinds: Vec<Ty> = Vec::new();
        let mut arg_index = 0usize;
        for piece in &pieces {
            match piece {
                crate::format::BracedPiece::Text(t) => {
                    for ch in t.chars() {
                        match ch {
                            '%' => fmt_c.push_str("%%"),
                            '\\' => fmt_c.push_str("\\\\"),
                            '"' => fmt_c.push_str("\\\""),
                            '\n' => fmt_c.push_str("\\n"),
                            '\r' => fmt_c.push_str("\\r"),
                            '\t' => fmt_c.push_str("\\t"),
                            _ => fmt_c.push(ch),
                        }
                    }
                }
                crate::format::BracedPiece::Placeholder => {
                    let arg = args.get(arg_index + 1)?;
                    let ty = self.ty_of(&arg.value).concretize();
                    if ty.is_float() {
                        fmt_c.push_str("%g");
                        arg_items.push((&arg.value, None));
                        arg_kinds.push(ty);
                    } else if matches!(ty, Ty::Bool) {
                        fmt_c.push_str("%s");
                        arg_items.push((&arg.value, None));
                        arg_kinds.push(ty);
                    } else if matches!(ty, Ty::CStr) {
                        fmt_c.push_str("%s");
                        arg_items.push((&arg.value, Some(&Ty::CStr)));
                        arg_kinds.push(ty);
                    } else if matches!(&ty, Ty::Slice(inner) if matches!(inner.as_ref(), Ty::U8))
                    {
                        // A `[u8]` value is a `(data, len)` slice header,
                        // not a NUL-terminated string. Pass its bytes
                        // with an explicit precision instead of handing
                        // the struct to varargs.
                        fmt_c.push_str("%.*s");
                        arg_items.push((&arg.value, None));
                        arg_kinds.push(ty);
                    } else if matches!(ty, Ty::U64 | Ty::U32 | Ty::U16 | Ty::U8) {
                        fmt_c.push_str("%llu");
                        arg_items.push((&arg.value, None));
                        arg_kinds.push(ty);
                    } else {
                        fmt_c.push_str("%lld");
                        arg_items.push((&arg.value, None));
                        arg_kinds.push(ty);
                    }
                    arg_index += 1;
                }
            }
        }
        let (steps, values) = self.order_values(arg_items);
        let mut lowered = vec![
            format!("{}", _span.line),
            format!("{}", _span.column),
            format!("\"{}\"", fmt_c),
        ];
        for (value, ty) in values.iter().zip(arg_kinds.iter()) {
            if ty.is_float() {
                lowered.push(format!("((double)({value}))"));
            } else if matches!(ty, Ty::Bool) {
                lowered.push(format!("(({value}) ? \"true\" : \"false\")"));
            } else if matches!(ty, Ty::CStr) {
                lowered.push(value.clone());
            } else if matches!(&ty, Ty::Slice(inner) if matches!(inner.as_ref(), Ty::U8)) {
                lowered.push(format!("((int)(({value}).len))"));
                lowered.push(format!("((const char*)(({value}).data))"));
            } else if matches!(ty, Ty::U64 | Ty::U32 | Ty::U16 | Ty::U8) {
                lowered.push(format!("((unsigned long long)({value}))"));
            } else {
                lowered.push(format!("((long long)({value}))"));
            }
        }
        let call = format!("loi_format({})", lowered.join(", "));
        Some(Self::with_order(steps, call))
    }

    fn gen_intrinsic_io(
        &mut self,
        name: &str,
        args: &[CallArg],
        _span: Span,
    ) -> Option<String> {
        match name {
            "read_file" => {
                let path = self.gen_expr(&args.first()?.value);
                Some(format!(
                    "loi_read_file({path}, {}, {})",
                    _span.line, _span.column
                ))
            }
            "write_file" => {
                args.get(1)?;
                let items = args.iter().take(2).map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                let call = format!(
                    "loi_write_file({}, {}, {}, {})",
                    values[0], values[1], _span.line, _span.column
                );
                Some(Self::with_order(steps, call))
            }
            "read_stdin" => Some(format!("loi_read_stdin({}, {})", _span.line, _span.column)),
            "read_line" => Some(format!("loi_read_line({}, {})", _span.line, _span.column)),
            "clock_time" => Some("loi_clock_time()".to_string()),
            "sleep_ms" => {
                let value = self.gen_expr(&args.first()?.value);
                Some(format!("loi_sleep_ms((int32_t)({value}))"))
            }
            _ => None,
        }
    }
}
