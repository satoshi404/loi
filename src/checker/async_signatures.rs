use super::*;

impl Checker {
    fn check_async_signature(
        &mut self,
        decl: &FunctionDecl,
        params: &[ParamSig],
        return_type: &Ty,
    ) {
        if decl.external {
            self.error(decl.span, "extern flow cannot be declared async");
        }
        if decl.comptime || decl.comptime_protect {
            self.error(decl.span, "comptime flow cannot be declared async");
        }
        if decl.name == "main" {
            self.error(decl.span, "flow 'main' cannot be declared async");
        }
        if decl.protect || decl.allocates {
            self.error(
                decl.span,
                "async flow cannot use 'protect' or 'alloc' because the caller arena is not thread-safe yet",
            );
        }
        if !Self::valid_async_value(return_type) {
            self.error(
                decl.return_type
                    .as_ref()
                    .map(|ty| ty.span())
                    .unwrap_or(decl.span),
                format!(
                    "async flow '{}' must return a scalar, bool, mark, callback, cstr, opaque handle or pointer, found {return_type}",
                    decl.name
                ),
            );
        }
        for param in &decl.params {
            if param.direction != Direction::In || param.variadic {
                self.error(
                    param.span,
                    "async flow parameters must use '<-' and cannot be variadic",
                );
            }
            let Some(sig) = params.iter().find(|sig| sig.name == param.name) else {
                continue;
            };
            if !sig.ty.is_error() && !Self::valid_async_value(&sig.ty) {
                self.error(
                    param.span,
                    format!(
                        "async flow parameter '{}' has unsupported type {}",
                        param.name, sig.ty
                    ),
                );
            }
        }
    }

    pub(crate) fn resolve_functions(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Function(decl) = item else {
                continue;
            };
            if !self.is_canonical_function(&decl.name, decl.span) {
                continue;
            }

            let mut params = Vec::new();
            let mut seen = HashSet::new();
            let variadic_count = decl.params.iter().filter(|param| param.variadic).count();
            let variadic_index = decl.params.iter().position(|param| param.variadic);
            if variadic_count > 1 {
                self.error(
                    decl.span,
                    format!(
                        "function '{}' has more than one variadic parameter",
                        decl.name
                    ),
                );
            }
            if let Some(index) = variadic_index
                && index + 1 != decl.params.len()
            {
                self.error(
                    decl.params[index].span,
                    format!(
                        "variadic parameter '{}' must be the last parameter",
                        decl.params[index].name
                    ),
                );
            }
            for param in &decl.params {
                if let Some(sig) = self.resolve_one_param(decl, param, &mut seen) {
                    params.push(sig);
                }
            }

            let return_type = match &decl.return_type {
                Some(ty) => self.resolve_type(ty),
                None => Ty::Void,
            };
            if decl.external && matches!(return_type, Ty::Callback(_)) {
                self.error(
                    decl.return_type
                        .as_ref()
                        .map(|ty| ty.span())
                        .unwrap_or(decl.span),
                    format!(
                        "extern flow '{}' cannot return callback; callbacks are input-only",
                        decl.name
                    ),
                );
            }
            if decl.async_ {
                self.check_async_signature(decl, &params, &return_type);
            }

            self.functions.insert(
                decl.name.clone(),
                FunctionSig {
                    span: decl.span,
                    params,
                    return_type,
                    async_: decl.async_,
                    external: decl.external,
                    io: decl.io,
                    allocates: decl.allocates,
                    protect: decl.protect,
                    unsafe_: decl.unsafe_,
                    comptime_protect: decl.comptime_protect,
                },
            );
        }
    }

    /// Value types that an async flow may pass between caller and worker
    /// thread in the first phase: plain copyable handles and scalars.
    pub(crate) fn valid_async_value(ty: &Ty) -> bool {
        ty.is_numeric()
            || matches!(
                ty,
                Ty::Bool | Ty::Mark(_) | Ty::Callback(_) | Ty::CStr | Ty::Opaque(_) | Ty::Ptr(_)
            )
    }
}
