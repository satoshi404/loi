use super::*;

impl<'a> Emitter<'a> {
    pub(crate) fn gen_extern_call(&mut self, decl: &FunctionDecl, args: &[CallArg]) -> Result<String, String> {
        let abi = self.extern_abi(decl)?;
        let name = self.function_name(decl);
        let mut operands: Vec<String> = Vec::new();

        let sret_slot = match &abi.ret {
            ExternValueAbi::Aggregate { llvm, abi }
                if matches!(abi.ret, crate::abi::Ret::Indirect) =>
            {
                let slot = self.fresh("%sret");
                self.current.line(format!("{slot} = alloca {llvm}"));
                operands.push(format!("ptr sret({llvm}) align {} {slot}", abi.align));
                Some(slot)
            }
            _ => None,
        };

        let variadic_index = decl.params.iter().position(|param| param.variadic);
        let fixed = variadic_index.unwrap_or(decl.params.len());
        for (index, (arg, param)) in args.iter().zip(decl.params.iter().take(fixed)).enumerate() {
            if param.direction != Direction::In {
                let (address, _) = self.gen_place(&arg.value)?;
                operands.push(format!("ptr {address}"));
                continue;
            }
            // `c_pass: "data"`: pass the slice buffer pointer, not the whole
            // %LoiSlice struct. Extract field 0 (the data pointer).
            if let Some("data") = param.c_pass.as_deref() {
                let ty = self.ast_type(&param.ty)?;
                let Ty::Slice(_) = &ty else {
                    return Err(format!(
                        "LLVM backend: 'c_pass: \"data\"' requires a slice parameter, found {ty}"
                    ));
                };
                let slice_code = self.gen_expr(&arg.value, Some(&ty))?;
                let result = self.fresh("%c_pass.data");
                self.current
                    .line(format!("{result} = extractvalue %LoiSlice {slice_code}, 0"));
                operands.push(format!("ptr {result}"));
                continue;
            }
            match &abi.params[index] {
                ExternValueAbi::Plain(ty) => {
                    let expected = self.ast_type(&param.ty)?;
                    // C array parameters decay to pointers: pass the address,
                    // not the loaded value.
                    if ty == "ptr" && matches!(expected, Ty::Array(..)) {
                        let (address, _) = self.gen_place(&arg.value)?;
                        operands.push(format!("ptr {address}"));
                        continue;
                    }
                    let inferred = self.infer(&arg.value, Some(&expected))?;
                    let code = self.gen_expr(&arg.value, Some(&expected))?;
                    let code = self.coerce(&code, &inferred, &expected)?;
                    operands.push(format!("{ty} {code}"));
                }
                ExternValueAbi::Aggregate { llvm, abi } => {
                    let expected = self.ast_type(&param.ty)?;
                    let value = self.gen_expr(&arg.value, Some(&expected))?;
                    let slot = self.spill_record(llvm, &value);
                    operands.extend(self.lower_aggregate_param(llvm, abi, &slot)?);
                }
            }
        }
        if let Some(index) = variadic_index {
            let element = self.ast_type(&decl.params[index].ty)?;
            let slice = self.gen_variadic_slice(&args[index.min(args.len())..], &element)?;
            operands.push(format!("%LoiSlice {slice}"));
        }

        let rendered = operands.join(", ");
        match &abi.ret {
            ExternValueAbi::Plain(ty) => {
                let ret = self.signature_return(decl);
                if ret == Ty::Void || ret == Ty::Never {
                    self.current.line(format!("call void @{name}({rendered})"));
                    Ok("void".to_string())
                } else {
                    let result = self.fresh("%call");
                    self.current
                        .line(format!("{result} = call {ty} @{name}({rendered})"));
                    Ok(result)
                }
            }
            ExternValueAbi::Aggregate { llvm, abi } => {
                let slot = match &abi.ret {
                    crate::abi::Ret::Indirect => {
                        sret_slot.expect("indirect aggregate return allocates an sret slot")
                    }
                    _ => {
                        let slot = self.fresh("%abi.ret");
                        self.current.line(format!("{slot} = alloca {llvm}"));
                        slot
                    }
                };
                let returned = match &abi.ret {
                    crate::abi::Ret::Indirect => {
                        self.current.line(format!("call void @{name}({rendered})"));
                        None
                    }
                    crate::abi::Ret::Struct => {
                        let result = self.fresh("%call");
                        self.current
                            .line(format!("{result} = call {llvm} @{name}({rendered})"));
                        Some(result)
                    }
                    crate::abi::Ret::Piece(piece) => {
                        let result = self.fresh("%call");
                        self.current.line(format!(
                            "{result} = call {} @{name}({rendered})",
                            piece.call
                        ));
                        Some(result)
                    }
                    crate::abi::Ret::Pair { first, second } => {
                        let result = self.fresh("%call");
                        self.current.line(format!(
                            "{result} = call {{ {}, {} }} @{name}({rendered})",
                            first.call, second.call
                        ));
                        Some(result)
                    }
                    crate::abi::Ret::Int16 { .. } => {
                        let result = self.fresh("%call");
                        self.current
                            .line(format!("{result} = call [2 x i64] @{name}({rendered})"));
                        Some(result)
                    }
                };
                if let Some(returned) = returned {
                    self.store_aggregate_return(llvm, abi, &slot, &returned)?;
                }
                let value = self.fresh("%abi.value");
                self.current
                    .line(format!("{value} = load {llvm}, ptr {slot}"));
                Ok(value)
            }
        }
    }

}
