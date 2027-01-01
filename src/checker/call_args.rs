use super::*;

impl Checker {
    /// Check `callback(flow)`. The value is a C function pointer whose signature
    /// comes from the target flow. Only non-`extern` Loi flows with all `<-`
    /// parameters can be used; the flow symbol itself is passed to C, so no
    /// thunk is generated.
    pub(crate) fn check_callback_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        if args.len() != 1 {
            self.error(
                span,
                format!("callback expects 1 argument, found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        let arg = &args[0];
        if arg.direction != Direction::In {
            self.error(arg.value.span, "callback expects a '<-' argument");
        }
        let ExprKind::Ident(flow) = &arg.value.kind else {
            self.error(arg.value.span, "callback expects a flow name");
            return Ty::Error;
        };
        let Some(signature) = self.functions.get(flow).cloned() else {
            self.error(
                arg.value.span,
                format!("unknown flow '{flow}' for callback"),
            );
            return Ty::Error;
        };
        if signature.params.iter().any(|param| param.variadic) {
            self.error(
                arg.value.span,
                format!("variadic flow '{flow}' cannot be used as a callback"),
            );
            return Ty::Error;
        }
        let callback_sig = CallbackSig {
            params: signature
                .params
                .iter()
                .map(|param| param.ty.clone())
                .collect(),
            result: Box::new(signature.return_type.clone()),
        };
        let fixed_shape = signature.params.len() == 2
            && signature.params.iter().all(|param| param.ty == Ty::I32)
            && signature.return_type == Ty::I32;
        if signature.external {
            let message = if fixed_shape {
                format!(
                    "extern flow '{flow}' cannot be used as a callback; declare a Loi flow with signature flow {flow}(<- a: i32, <- b: i32) => i32"
                )
            } else {
                format!(
                    "extern flow '{flow}' cannot be used as a callback; declare a Loi flow with signature {}",
                    callback_sig.display()
                )
            };
            self.error(arg.value.span, message);
            return Ty::Error;
        }
        let all_input = signature
            .params
            .iter()
            .all(|param| param.direction == Direction::In);
        if !all_input {
            let message = if fixed_shape {
                format!(
                    "callback flow '{flow}' must have signature flow {flow}(<- a: i32, <- b: i32) => i32"
                )
            } else {
                format!(
                    "callback flow '{flow}' must have signature {}",
                    callback_sig.display()
                )
            };
            self.error(arg.value.span, message);
            return Ty::Error;
        }
        Ty::Callback(callback_sig)
    }

    /// Check a call through a callback value. Callback parameters are
    /// input-only, so every argument must use `<-` and match the declared
    /// signature.
    pub(crate) fn check_callback_call_args(
        &mut self,
        sig: &CallbackSig,
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        if args.len() != sig.params.len() {
            self.error(
                span,
                format!(
                    "callback expects {} argument(s), found {}",
                    sig.params.len(),
                    args.len()
                ),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return (*sig.result).clone();
        }
        for (index, (arg, ty)) in args.iter().zip(sig.params.iter()).enumerate() {
            let param = ParamSig {
                name: format!("arg{index}"),
                direction: Direction::In,
                ty: ty.clone(),
                variadic: false,
                c_pass: None,
            };
            self.check_call_arg(arg, &param, false, "<callback>", index);
        }
        (*sig.result).clone()
    }

    /// Check `Name.Variant(value)`, the constructor of a `choice`. Exactly one
    /// `<-` argument is required and its type must match the variant payload.
    /// A payload-free variant is a value (`Name.Variant`), not a call.
    pub(crate) fn check_choice_constructor(
        &mut self,
        choice_name: &str,
        variant_name: &str,
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        let Some(info) = self.choices.get(choice_name).cloned() else {
            return Ty::Error;
        };
        let Some(variant) = info.variants.get(variant_name) else {
            self.error(
                span,
                format!("choice '{choice_name}' has no variant '{variant_name}'"),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        };

        let Some(expected) = variant.ty.clone() else {
            if !args.is_empty() {
                self.error(
                    span,
                    format!(
                        "choice variant '{choice_name}.{variant_name}' takes no value, found {}",
                        args.len()
                    ),
                );
                for arg in args {
                    self.check_unmatched_arg(arg);
                }
            }
            }
            return Ty::Choice(choice_name.to_string());
        };

        if args.len() != 1 {
            self.error(
                span,
                format!(
                    "choice variant '{choice_name}.{variant_name}' expects 1 argument, found {}",
                    args.len()
                ),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Choice(choice_name.to_string());
        }

        let arg = &args[0];
        if arg.direction != Direction::In {
            self.error(
                arg.value.span,
                format!("choice variant '{choice_name}.{variant_name}' expects a '<-' argument"),
            );
        }
        let actual = self.check_expr(&arg.value);
        if !self.assignable_expr(&expected, &actual, &arg.value) {
            self.error(
                arg.value.span,
                format!(
                    "argument of '{choice_name}.{variant_name}' has type {actual}, expected {expected}"
                ),
            );
        }
        self.check_literal_range(&arg.value, &expected);
        Ty::Choice(choice_name.to_string())
    }
}
