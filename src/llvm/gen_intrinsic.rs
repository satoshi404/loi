use super::*;

impl<'a> Emitter<'a> {
    pub(crate) fn gen_intrinsic(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        span: &Span,
    ) -> Result<String, String> {
        match name {
            "addr_of" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'addr_of' requires one place".to_string())?;
                let (address, _) = self.gen_place(&arg.value)?;
                Ok(address)
            }
            "ptr_of" | "slice_ptr" => {
                // `ptr_of(xs)` / `slice_ptr(xs)` extracts the data pointer
                // from a `%LoiSlice` (field 0).
                let arg = args.first().ok_or_else(|| {
                    "LLVM backend: 'ptr_of/slice_ptr' requires one argument".to_string()
                })?;
                let ty = self.infer(&arg.value, None)?;
                let Ty::Slice(_element) = &ty else {
                    return Err(format!(
                        "LLVM backend: 'ptr_of/slice_ptr' expects a slice, found {ty}"
                    ));
                };
                let slice_code = self.gen_expr(&arg.value, Some(&ty))?;
                let result = self.fresh("%ptr.of");
                self.current
                    .line(format!("{result} = extractvalue %LoiSlice {slice_code}, 0"));
                Ok(result)
            }
            "deref" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'deref' requires a pointer".to_string())?;
                let pointer_ty = self.infer(&arg.value, None)?;
                let Ty::Ptr(inner) = pointer_ty else {
                    return Err(format!(
                        "LLVM backend: 'deref' expects a pointer, found {pointer_ty}"
                    ));
                };
                let pointer = self.gen_expr(&arg.value, Some(&Ty::Ptr(inner.clone())))?;
                Ok(self.load_raw(&pointer, &inner))
            }
            "ptr_offset" => {
                let [pointer_arg, offset_arg] = args else {
                    return Err(
                        "LLVM backend: 'ptr_offset' requires a pointer and an offset".to_string(),
                    );
                };
                let pointer_ty = self.infer(&pointer_arg.value, None)?;
                let Ty::Ptr(inner) = &pointer_ty else {
                    return Err(format!(
                        "LLVM backend: 'ptr_offset' expects a pointer, found {pointer_ty}"
                    ));
                };
                let element = self.llvm_type(inner)?;
                let pointer = self.gen_expr(&pointer_arg.value, Some(&pointer_ty))?;
                let index_ty = self.infer(&offset_arg.value, Some(&self.size_ty()))?;
                let index = self.gen_expr(&offset_arg.value, Some(&self.size_ty()))?;
                let index = self.coerce(&index, &index_ty, &self.size_ty())?;
                let result = self.fresh("%ptr.offset");
                let sz = self.size_llvm();
                self.current.line(format!(
                    "{result} = getelementptr {element}, ptr {pointer}, {sz} {index}"
                ));
                Ok(result)
            }
            "ptr_is_null" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'ptr_is_null' requires a pointer".to_string())?;
                let pointer_ty = self.infer(&arg.value, None)?;
                if !matches!(pointer_ty, Ty::Ptr(_)) {
                    return Err(format!(
                        "LLVM backend: 'ptr_is_null' expects a pointer, found {pointer_ty}"
                    ));
                }
                let pointer = self.gen_expr(&arg.value, Some(&pointer_ty))?;
                let result = self.fresh("%ptr.is_null");
                self.current
                    .line(format!("{result} = icmp eq ptr {pointer}, null"));
                Ok(result)
            }
            "ptr_null" => {
                let inner = type_args
                    .first()
                    .ok_or_else(|| {
                        "LLVM backend: 'ptr_null' requires one type argument".to_string()
                    })
                    .and_then(|ty| self.ast_type(ty))?;
                // Typed nulls all lower to the same opaque pointer value.
                let _ = inner;
                Ok("null".to_string())
            }
            "zeroed" => {
                let ty = type_args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'zeroed' requires one type argument".to_string())
                    .and_then(|ty| self.ast_type(ty))?;
                self.zero_value(&ty)
            }
            "callback" => {
                let (decl, _) = self.callback_target(args)?;
                // With opaque pointers, referencing the function symbol is the
                // function pointer value; no bitcast or thunk is needed.
                Ok(format!("@{}", self.function_name(decl)))
            }
            "print" | "eprint" => {
                let arg = args
                    .first()
                    .ok_or_else(|| format!("LLVM backend: '{name}' requires a slice"))?;
                let slice = self.gen_expr(&arg.value, None)?;
                let data = self.fresh("%write.data");
                let length = self.fresh("%write.len");
                self.current
                    .line(format!("{data} = extractvalue %LoiSlice {slice}, 0"));
                self.current
                    .line(format!("{length} = extractvalue %LoiSlice {slice}, 1"));
                let stream = self.load_stream(if name == "print" {
                    "@stdout"
                } else {
                    "@stderr"
                });
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "call {sz} @fwrite(ptr {data}, {sz} 1, {sz} {length}, ptr {stream})"
                    ));
                }
                Ok("void".to_string())
            }
            "assert_eq" => {
                return Err("LLVM backend does not support intrinsic 'assert_eq'".to_string());
            }
            "panic" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'panic' requires a slice".to_string())?;
                let slice = self.gen_expr(&arg.value, None)?;
                let data = self.fresh("%panic.data");
                let length = self.fresh("%panic.len");
                self.current
                    .line(format!("{data} = extractvalue %LoiSlice {slice}, 0"));
                self.current
                    .line(format!("{length} = extractvalue %LoiSlice {slice}, 1"));
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "call void @loi_panic(ptr {data}, {sz} {length}, i64 {}, i64 {})",
                        span.line, span.column
                    ));
                }
                Ok("void".to_string())
            }
            "len" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'len' requires a slice".to_string())?;
                let arg_ty = self.infer(&arg.value, None)?;
                if let Ty::Array(_, size) = arg_ty {
                    return Ok(size.to_string());
                }
                let slice = self.gen_expr(&arg.value, None)?;
                let length = self.fresh("%len");
                self.current
                    .line(format!("{length} = extractvalue %LoiSlice {slice}, 1"));
                Ok(self.widen_size_to_u64(&length))
            }
            "view" => {
                let source = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'view' requires three arguments".to_string())?;
                args.get(2)
                    .ok_or_else(|| "LLVM backend: 'view' requires three arguments".to_string())?;
                let source_ty = self.infer(&source.value, None)?;
                let Ty::Slice(ref element) = source_ty else {
                    return Err("LLVM backend: 'view' requires a slice".to_string());
                };
                let element_size = self.element_size(element)?;
                let source_code = self.gen_expr(&source.value, Some(&source_ty))?;
                let mut values = Vec::new();
                let size_ty = self.size_ty();
                for arg in args.iter().skip(1).take(2) {
                    let inferred = self.infer(&arg.value, Some(&size_ty))?;
                    let code = self.gen_expr(&arg.value, Some(&size_ty))?;
                    values.push(self.coerce(&code, &inferred, &size_ty)?);
                }
                let result = self.fresh("%view.slice");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{result} = call %LoiSlice @loi_view(%LoiSlice {source_code}, {sz} {}, {sz} {}, {sz} {element_size}, i64 {}, i64 {})",
                        values[0], values[1], source.value.span.line, source.value.span.column
                    ));
                }
                Ok(result)
            }
            "print_int" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'print_int' requires a value".to_string())?;
                let inferred = self.infer(&arg.value, Some(&Ty::I64))?;
                let value = self.gen_expr(&arg.value, Some(&Ty::I64))?;
                let value = self.coerce(&value, &inferred, &Ty::I64)?;
                let fmt = self.gep_string("%lld");
                self.current.line(format!(
                    "call i32 (ptr, ...) @printf(ptr {fmt}, i64 {value})"
                ));
                Ok("void".to_string())
            }
            "print_float" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'print_float' requires a value".to_string())?;
                let inferred = self.infer(&arg.value, Some(&Ty::F64))?;
                let value = self.gen_expr(&arg.value, Some(&Ty::F64))?;
                let value = self.coerce(&value, &inferred, &Ty::F64)?;
                self.uses_float_helper = true;
                self.current
                    .line(format!("call void @loi_print_float(double {value})"));
                Ok("void".to_string())
            }
            "printf" => {
                let fmt_arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'printf' requires a format string".to_string())?;
                let ExprKind::String(text) = &fmt_arg.value.kind else {
                    return Err(
                        "LLVM backend: 'printf' format must be a string literal".to_string()
                    );
                };
                let pieces = crate::format::parse_format(text)
                    .map_err(|message| format!("LLVM backend: invalid printf format: {message}"))?;
                let specs = pieces
                    .iter()
                    .filter_map(|piece| match piece {
                        crate::format::FormatPiece::Spec(spec) => Some(spec),
                        crate::format::FormatPiece::Text(_) => None,
                    })
                    .collect::<Vec<_>>();
                if specs.len() != args.len() - 1 {
                    return Err(format!(
                        "LLVM backend: 'printf' format expects {} argument(s), found {}",
                        specs.len(),
                        args.len() - 1
                    ));
                }

                let mut operands = Vec::new();
                for (spec, arg) in specs.iter().zip(args.iter().skip(1)) {
                    use crate::format::FormatKind;
                    let kind = spec.kind().ok_or_else(|| {
                        format!("LLVM backend: unsupported printf conversion '{}'", spec.raw)
                    })?;
                    match kind {
                        FormatKind::SignedInt | FormatKind::UnsignedInt => {
                            let ty = if matches!(spec.length.as_str(), "l" | "ll" | "j" | "z" | "t")
                            {
                                Ty::I64
                            } else {
                                Ty::I32
                            };
                            let inferred = self.infer(&arg.value, Some(&ty))?;
                            let value = self.gen_expr(&arg.value, Some(&ty))?;
                            let value = self.coerce(&value, &inferred, &ty)?;
                            let llvm = self.llvm_type(&ty)?;
                            operands.push(format!("{llvm} {value}"));
                        }
                        FormatKind::Float => {
                            if spec.length == "L" {
                                return Err(
                                    "LLVM backend: '%Lf' needs the C backend for long double"
                                        .to_string(),
                                );
                            }
                            let inferred = self.infer(&arg.value, Some(&Ty::F64))?;
                            let value = self.gen_expr(&arg.value, Some(&Ty::F64))?;
                            let value = self.coerce(&value, &inferred, &Ty::F64)?;
                            operands.push(format!("double {value}"));
                        }
                        FormatKind::Char => {
                            let inferred = self.infer(&arg.value, Some(&Ty::I32))?;
                            let value = self.gen_expr(&arg.value, Some(&Ty::I32))?;
                            let value = self.coerce(&value, &inferred, &Ty::I32)?;
                            operands.push(format!("i32 {value}"));
                        }
                        FormatKind::Str => {
                            let value = self.gen_expr(&arg.value, Some(&Ty::CStr))?;
                            operands.push(format!("ptr {value}"));
                        }
                    }
                }

                let fmt = self.gep_string(text);
                if operands.is_empty() {
                    self.current
                        .line(format!("call i32 (ptr, ...) @printf(ptr {fmt})"));
                } else {
                    self.current.line(format!(
                        "call i32 (ptr, ...) @printf(ptr {}, {})",
                        fmt,
                        operands.join(", ")
                    ));
                }
                Ok("void".to_string())
            }
            "read_line" => {
                self.uses_read_line = true;
                let result = self.fresh("%read_line");
                self.current.line(format!(
                    "{result} = call %LoiSlice @loi_read_line(i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "read_stdin" => {
                self.uses_file_io = true;
                let result = self.fresh("%read_stdin");
                self.current.line(format!(
                    "{result} = call %LoiSlice @loi_read_stdin(i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "read_file" => {
                self.uses_file_io = true;
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'read_file' requires a path".to_string())?;
                let path = self.gen_expr(&arg.value, None)?;
                let result = self.fresh("%read_file");
                self.current.line(format!(
                    "{result} = call %LoiSlice @loi_read_file(%LoiSlice {path}, i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "write_file" => {
                self.uses_file_io = true;
                let path_arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'write_file' requires a path".to_string())?;
                args.get(1)
                    .ok_or_else(|| "LLVM backend: 'write_file' requires data".to_string())?;
                let path = self.gen_expr(&path_arg.value, None)?;
                let data = self.gen_expr(&args[1].value, None)?;
                let result = self.fresh("%write_file");
                self.current.line(format!(
                    "{result} = call i1 @loi_write_file(%LoiSlice {path}, %LoiSlice {data}, i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "sqrt" | "floor" | "ceil" | "fabs" | "pow" | "fmod" => {
                let mut values = Vec::new();
                for arg in args {
                    values.push(self.gen_expr(&arg.value, Some(&Ty::F64))?);
                }
                self.uses_math.insert(name.to_string());
                let result = self.fresh("%math");
                let operands = values
                    .iter()
                    .map(|value| format!("double {value}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.current
                    .line(format!("{result} = call double @{name}({operands})"));
                Ok(result)
            }
            "clock_time" => {
                let result = self.fresh("%clock_time");
                self.current
                    .line(format!("{result} = call i64 @time(ptr null)"));
                Ok(result)
            }
            "sleep_ms" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'sleep_ms' requires milliseconds".to_string())?;
                let inferred = self.infer(&arg.value, Some(&Ty::I32))?;
                let value = self.gen_expr(&arg.value, Some(&Ty::I32))?;
                let value = self.coerce(&value, &inferred, &Ty::I32)?;
                self.uses_sleep_ms = true;
                self.current
                    .line(format!("call void @loi_sleep_ms(i32 {value})"));
                Ok("void".to_string())
            }
            "format" | "fmt::" => {
                let fmt_arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'format' requires a template".to_string())?;
                let ExprKind::String(text) = &fmt_arg.value.kind else {
                    return Err(
                        "LLVM backend: 'format' template must be a string literal".to_string()
                    );
                };
                use crate::format::BracedPiece;
                let pieces = crate::format::parse_braced_format(text)
                    .map_err(|message| format!("LLVM backend: invalid format: {message}"))?;
                let placeholders = pieces
                    .iter()
                    .filter(|piece| matches!(piece, BracedPiece::Placeholder))
                    .count();
                if placeholders != args.len().saturating_sub(1) {
                    return Err(format!(
                        "LLVM backend: 'format' expects {placeholders} argument(s), found {}",
                        args.len().saturating_sub(1)
                    ));
                }

                #[derive(Clone, Copy)]
                enum FormatArgKind {
                    Float,
                    Bool,
                    CStr,
                    ByteSlice,
                    Unsigned,
                    Signed,
                }

                let mut fmt_c = String::new();
                let mut specs: Vec<(FormatArgKind, &Expr)> = Vec::new();
                for piece in &pieces {
                    match piece {
                        BracedPiece::Text(part) => {
                            for ch in part.chars() {
                                if ch == '%' {
                                    fmt_c.push_str("%%");
                                } else {
                                    fmt_c.push(ch);
                                }
                            }
                        }
                        BracedPiece::Placeholder => {
                            let arg = &args[specs.len() + 1].value;
                            let ty = self.infer(arg, None)?.concretize();
                            let (kind, conversion) = if ty.is_float() {
                                (FormatArgKind::Float, "%g")
                            } else if matches!(ty, Ty::Bool) {
                                (FormatArgKind::Bool, "%s")
                            } else if matches!(ty, Ty::CStr) {
                                (FormatArgKind::CStr, "%s")
                            } else if matches!(&ty, Ty::Slice(inner) if inner.as_ref() == &Ty::U8) {
                                (FormatArgKind::ByteSlice, "%.*s")
                            } else if matches!(ty, Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64) {
                                (FormatArgKind::Unsigned, "%llu")
                            } else {
                                (FormatArgKind::Signed, "%lld")
                            };
                            fmt_c.push_str(conversion);
                            specs.push((kind, arg));
                        }
                    }
                }

                let mut operands = Vec::new();
                for (kind, arg) in specs {
                    match kind {
                        FormatArgKind::Float => {
                            let inferred = self.infer(arg, Some(&Ty::F64))?;
                            let value = self.gen_expr(arg, Some(&Ty::F64))?;
                            let value = self.coerce(&value, &inferred, &Ty::F64)?;
                            operands.push(format!("double {value}"));
                        }
                        FormatArgKind::Bool => {
                            let value = self.gen_expr(arg, Some(&Ty::Bool))?;
                            let yes = self.gep_string("true");
                            let no = self.gep_string("false");
                            let selected = self.fresh("%format.bool");
                            self.current.line(format!(
                                "{selected} = select i1 {value}, ptr {yes}, ptr {no}"
                            ));
                            operands.push(format!("ptr {selected}"));
                        }
                        FormatArgKind::CStr => {
                            let inferred = self.infer(arg, Some(&Ty::CStr))?;
                            let value = self.gen_expr(arg, Some(&Ty::CStr))?;
                            let value = self.coerce(&value, &inferred, &Ty::CStr)?;
                            operands.push(format!("ptr {value}"));
                        }
                        FormatArgKind::ByteSlice => {
                            let ty = Ty::Slice(Box::new(Ty::U8));
                            let inferred = self.infer(arg, Some(&ty))?;
                            let value = self.gen_expr(arg, Some(&ty))?;
                            let value = self.coerce(&value, &inferred, &ty)?;
                            let len = self.fresh("%format.len");
                            let data = self.fresh("%format.data");
                            let precision = self.fresh("%format.precision");
                            self.current
                                .line(format!("{len} = extractvalue %LoiSlice {value}, 1"));
                            self.current
                                .line(format!("{data} = extractvalue %LoiSlice {value}, 0"));
                            {
                                let sz = self.size_llvm();
                                if sz == "i64" {
                                    self.current
                                        .line(format!("{precision} = trunc i64 {len} to i32"));
                                } else {
                                    self.current.line(format!("{precision} = add i32 {len}, 0"));
                                }
                            }
                            operands.push(format!("i32 {precision}"));
                            operands.push(format!("ptr {data}"));
                        }
                        FormatArgKind::Unsigned => {
                            let inferred = self.infer(arg, Some(&Ty::U64))?;
                            let value = self.gen_expr(arg, Some(&Ty::U64))?;
                            let value = self.coerce(&value, &inferred, &Ty::U64)?;
                            operands.push(format!("i64 {value}"));
                        }
                        FormatArgKind::Signed => {
                            let inferred = self.infer(arg, Some(&Ty::I64))?;
                            let value = self.gen_expr(arg, Some(&Ty::I64))?;
                            let value = self.coerce(&value, &inferred, &Ty::I64)?;
                            operands.push(format!("i64 {value}"));
                        }
                    }
                }

                let fmt = self.gep_string(&fmt_c);
                let needed = self.fresh("%format.needed");
                let sz = self.size_llvm();
                let measure = if operands.is_empty() {
                    format!(
                        "{needed} = call i32 (ptr, {sz}, ptr, ...) @snprintf(ptr null, {sz} 0, ptr {fmt})"
                    )
                } else {
                    let ops = operands.join(", ");
                    format!(
                        "{needed} = call i32 (ptr, {sz}, ptr, ...) @snprintf(ptr null, {sz} 0, ptr {fmt}, {ops})"
                    )
                };
                self.current.line(measure);
                let size = self.fresh("%format.size");
                let allocation = self.fresh("%format.allocation");
                let data = self.fresh("%format.buffer");
                let sz = self.size_llvm();
                if sz == "i64" {
                    self.current
                        .line(format!("{size} = zext i32 {needed} to i64"));
                } else {
                    self.current.line(format!("{size} = add i32 {needed}, 0"));
                }
                self.current
                    .line(format!("{allocation} = add {sz} {size}, 1"));
                self.current.line(format!(
                    "{data} = call ptr @loi_alloc({sz} {allocation}, i64 {}, i64 {})",
                    span.line, span.column
                ));
                let written = self.fresh("%format.written");
                let write = if operands.is_empty() {
                    format!(
                        "{written} = call i32 (ptr, i64, ptr, ...) @snprintf(ptr {data}, i64 {allocation}, ptr {fmt})"
                    )
                } else {
                    format!(
                        "{written} = call i32 (ptr, i64, ptr, ...) @snprintf(ptr {data}, i64 {allocation}, ptr {fmt}, {})",
                        operands.join(", ")
                    )
                };
                self.current.line(write);
                let _ = written;
                let tagged = self.fresh("%format.tagged");
                self.current.line(format!(
                    "{tagged} = insertvalue %LoiSlice undef, ptr {data}, 0"
                ));
                let result = self.fresh("%format");
                self.current.line(format!(
                    "{result} = insertvalue %LoiSlice {tagged}, i64 {size}, 1"
                ));
                Ok(result)
            }
            _ => Err(format!("LLVM backend does not support intrinsic '{name}'")),
        }
    }

}

