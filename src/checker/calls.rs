use super::*;

impl Checker {

    pub(crate) fn check_ordinary_call_tail(&mut self, name: &str, args: &[CallArg], span: Span, signature: &FunctionSig) -> Ty {
let variadic_index = signature.params.iter().position(|param| param.variadic);
        let required = variadic_index.unwrap_or(signature.params.len());
        if variadic_index.is_some() {
            if args.len() < required {
                self.error(
                    span,
                    format!(
                        "function '{}' expects at least {} argument(s), found {}",
                        name,
                        required,
                        args.len()
                    ),
                );
            }
        } else if args.len() != signature.params.len() {
            self.error(
                span,
                format!(
                    "function '{}' expects {} argument(s), found {}",
                    name,
                    signature.params.len(),
                    args.len()
                ),
            );
        }

        let may_allocate = self
            .summary(name)
            .is_some_and(|summary| summary.unguarded_allocations);
        let mut out_targets = Vec::new();
        let output_arg = matches!(name, "print" | "eprint" | "panic");
        // A variadic parameter is seen by the body as `[]T`, but each call-site
        // argument is checked against `T` so literals get the right range and
        // coercion diagnostics.
        let vararg_param = variadic_index.map(|index| {
            let mut param = signature.params[index].clone();
            if let Ty::Slice(element) = &param.ty {
                param.ty = (**element).clone();
            }
            param.variadic = false;
            param
        });
        for (index, arg) in args.iter().enumerate() {
            if let Some(param) = vararg_param.as_ref()
                && index >= required
            {
                self.fmt_direct_arg = output_arg;
                let info = self.check_call_arg(arg, param, may_allocate, name, index);
                self.fmt_direct_arg = false;
                if let Some(info) = info {
                    out_targets.push((index, info));
                }
                continue;
            }
            match signature.params.get(index) {
                Some(param) => {
                    self.fmt_direct_arg = output_arg;
                    let info = self.check_call_arg(arg, param, may_allocate, name, index);
                    self.fmt_direct_arg = false;
                    if let Some(info) = info {
                        out_targets.push((index, info));
                    }
                }
                None => self.check_unmatched_arg(arg),
            }
        }

        // Ownership summaries are indexed by declared parameter. Trailing
        // arguments have no declared slot, so the region passes only see the
        // fixed prefix.
        let fixed_signature = match variadic_index {
            Some(index) => FunctionSig {
                params: signature.params[..index].to_vec(),
                ..signature.clone()
            },
            None => signature.clone(),
        };
        self.check_call_aliasing(name, args, &fixed_signature);
        self.apply_parameter_consumption(name, args, &fixed_signature);
        self.propagate_call_regions(name, args, &fixed_signature, &out_targets);
        self.propagate_call_views(name, args, &out_targets);

        signature.return_type.clone()
    }

    pub(crate) fn check_ordinary_call(
        &mut self,
        name: &str,
        args: &[CallArg],
        span: Span,
        callee: &Expr,
    ) -> Ty {
let Some(signature) = self.functions.get(name).cloned() else {
            self.error_unknown(
                callee.span,
                format!("unknown function '{name}'"),
                name,
                NameSpace::Function,
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        };

        // Declared memory contracts are checked at the call site. The two
        // authorizations are independent: a `protect` block does not grant
        // `unsafe`, and an `unsafe` block does not provide a protected region.
        // The call also inherits the transitive requirements of its callees,
        // so a wrapper cannot hide a downstream `protect` or `unsafe flow`.
        let summary = self.flow_summaries.get(name);
        let requires_protect = signature.protect
            || signature.comptime_protect
            || summary.is_some_and(|summary| summary.requires_protect);
        let requires_comptime_protect = signature.comptime_protect
            || summary.is_some_and(|summary| summary.requires_comptime_protect);
        let requires_unsafe =
            signature.unsafe_ || summary.is_some_and(|summary| summary.requires_unsafe);
        if requires_protect
            && self.current_protect_region().is_none()
            && self.protect_grant_depth == 0
        {
            let requirement = if requires_comptime_protect {
                "a 'protect' context with a temporary comptime arena"
            } else {
                "a 'protect' context"
            };
            self.error(span, format!("flow '{name}' requires {requirement}"));
        }
        if requires_unsafe && self.unsafe_block_depth == 0 {
            self.error(
                span,
                format!("flow '{name}' requires an explicit 'unsafe' block"),
            );
        }

        // Calling a foreign function is a memory-affecting operation: it may
        // read/write arbitrary memory and is only legal in an `unsafe` or
        // `protect` context.
        if signature.external && self.unsafe_depth == 0 {
            self.error(
                span,
                format!("extern flow '{name}' requires an 'unsafe' or 'protect' block"),
            );
        }

        if self.pure_function && (signature.io || signature.allocates) {
            self.error(
                span,
                format!("pure flow cannot call io/alloc flow '{name}'"),
            );
        }
        // A guarded resource's release flow is inserted on every exit path by
        // `guard`; calling it explicitly would release the resource twice.
        if let Some(resource) = self.guarded_release_target(name, args) {
            self.error(
                span,
                format!(
                    "cannot call '{name}' on guarded resource '{resource}'; it is released automatically by 'guard'"
                ),
            );
        }

        return self.check_ordinary_call_tail(name, args, span, &signature)
    }

    pub(crate) fn check_assert_eq_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        if args.len() != 2 {
            self.error(
                span,
                format!("assert_eq expects 2 arguments, found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::I32;
        }
        let t0 = self.check_expr(&args[0].value);
        let t1 = self.check_expr(&args[1].value);
        if !t0.is_error() && !t1.is_error() && t0 != t1 {
            self.error(
                args[1].value.span,
                format!("assert_eq expects equal types, found {t0} and {t1}"),
            );
        }
        Ty::I32
    }

    pub(crate) fn check_special_call(
        &mut self,
        name: &str,
        callee: &Expr,
        _type_args: &[Type],
        args: &[CallArg],
        span: Span,
        direct_fmt: bool,
    ) -> Option<Ty> {
if name == "len" {
            if args.len() != 1 {
                self.error(
                    span,
                    format!("len expects 1 argument, found {}", args.len()),
                );
                for arg in args {
                    self.check_unmatched_arg(arg);
                }
                return Some(Ty::U64);
            }
            let arg = &args[0];
            let ty = self.check_expr(&arg.value);
            if !matches!(ty, Ty::Slice(_) | Ty::Array(_, _) | Ty::Error) {
                self.error(arg.value.span, format!("len expects a slice, found {ty}"));
            }
            return Some(Ty::U64);
        }

        if name == "assert_eq" {
            return Some(self.check_assert_eq_call(args, span));
        }


        // `view(xs, start, end)` is a zero-copy subslice intrinsic. It has no
        // fixed element type, so it is checked here instead of being registered
        // with a concrete signature in `collect_names`.
        if name == "view" {
            return Some(self.check_view_call(args, span));
        }

        // `callback(flow)` builds a C callback value from a Loi flow. The
        // signature is inferred from the flow and checked at each use site.
        if name == "callback" {
            return Some(self.check_callback_call(args, span));
        }

        // `print_int` and `print_float` are generic over the numeric width so
        // callers do not have to cast every value to i64/f64 by hand.
        if matches!(name, "print_int" | "print_float") {
            if args.len() != 1 {
                self.error(
                    span,
                    format!("{name} expects 1 argument, found {}", args.len()),
                );
                for arg in args {
                    self.check_unmatched_arg(arg);
                }
                return Some(Ty::Void);
            }
            let arg = &args[0];
            if arg.direction != Direction::In {
                self.error(arg.value.span, format!("{name} expects a '<-' argument"));
            }
            let ty = self.check_expr(&arg.value);
            if name == "print_int" && !ty.is_integer() && !ty.is_error() {
                self.error(
                    arg.value.span,
                    format!("print_int expects an integer, found {ty}"),
                );
            }
            if name == "print_float" && !ty.is_float() && !ty.is_error() {
                self.error(
                    arg.value.span,
                    format!("print_float expects a float, found {ty}"),
                );
            }
            return Some(Ty::Void);
        }

        // `printf` is variadic: the first argument is a literal format string
        // whose conversions decide how many values follow and of which kind.
        if name == "printf" {
            return Some(self.check_printf_call(args, span));
        }
        // `fmt::(...)` is the immediate spelling of `format(...)`, allowed only
        // where the produced bytes are consumed at once by an output intrinsic.
        if name == "fmt::" {
            if !direct_fmt {
                self.error(
                    callee.span,
                    "fmt::(...) must be used directly inside print, eprint or panic",
                );
            }
            return Some(self.check_format_call(args, span));
        }
        if name == "format" {
            return Some(self.check_format_call(args, span));
        }
        None
    }

    pub(crate) fn check_call(
        &mut self,
        callee: &Expr,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        // `Name.Variant(value)` constructs a choice value. It is not a call to
        // a named flow, so handle it before the ordinary call rules.
        if let ExprKind::Member { base, field } = &callee.kind
            && let ExprKind::Ident(choice_name) = &base.kind
            && self.choices.contains_key(choice_name)
        {
            return self.check_choice_constructor(choice_name, field, args, span);
        }

        let ExprKind::Ident(name) = &callee.kind else {
            let ty = self.check_expr(callee);
            if let Ty::Callback(sig) = ty {
                return self.check_callback_call_args(&sig, args, span);
            }
            if !ty.is_error() {
                self.error(callee.span, "only named functions can be called");
            }
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        };
        // Only the outermost call of an output argument may be `fmt::(...)`.
        // Clear the slot before any nested call is checked.
        let direct_fmt = self.fmt_direct_arg;
        self.fmt_direct_arg = false;

        // Raw-pointer intrinsics are generic over the pointee type, so they are
        // checked here instead of being registered with a fixed signature.
        if matches!(
            name.as_str(),
            "addr_of"
                | "deref"
                | "ptr_offset"
                | "ptr_is_null"
                | "ptr_null"
                | "ptr_cast"
                | "ptr_of"
                | "slice_ptr"
        ) {
            return self.check_pointer_call(name, type_args, args, span);
        }

        // `zeroed<T>()` is the explicit zero value of a type: the same value an
        // uninitialized typed binding starts with in the LLVM backend.
        if name == "zeroed" {
            return self.check_zeroed_call(type_args, args, span);
        }

        // FFI/layout intrinsics.
        if matches!(name.as_str(), "sizeof" | "alignof") {
            return self.check_size_align_call(name, type_args, args, span);
        }

        // `len(xs)` is a compiler intrinsic: slices carry their length, so no
        // library function is needed. The name is reserved (`SINTAXE.md`).
        if let Some(result) = self.check_special_call(name, callee, type_args, args, span, direct_fmt) {
            return result;
        }

        // A local or global of callback type is a callable value: the callee
        // is the variable, not a flow name.
        if self
            .lookup(name)
            .is_some_and(|var| matches!(var.ty, Ty::Callback(_)))
        {
            let ty = self.check_ident_expr(name, callee);
            if let Ty::Callback(sig) = ty {
                return self.check_callback_call_args(&sig, args, span);
            }
        }

        self.check_ordinary_call(name, args, span, callee)
    }
    /// Check the `view` intrinsic: `view(xs, start, end)` returns a zero-copy
    /// subslice of `xs`. The caller's storage stays borrowed for as long as the
    /// resulting value is live; no allocation or element copy takes place.
    pub(crate) fn check_view_call(&mut self, args: &[CallArg], span: Span) -> Ty {
        if args.len() != 3 {
            self.error(
                span,
                format!("view expects 3 argument(s), found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        for arg in args {
            if arg.direction != Direction::In {
                self.error(arg.value.span, "view expects a '<-' argument");
            }
        }
        let source = self.check_expr(&args[0].value);
        let start = self.check_expr(&args[1].value);
        let end = self.check_expr(&args[2].value);
        let Ty::Slice(element) = source else {
            if !source.is_error() {
                self.error(
                    args[0].value.span,
                    format!("view expects a slice, found {source}"),
                );
            }
            return Ty::Error;
        };
        for (arg, ty) in [(&args[1], &start), (&args[2], &end)] {
            if !ty.is_integer() && !ty.is_error() {
                self.error(
                    arg.value.span,
                    format!("view expects an integer index, found {ty}"),
                );
            }
            self.check_literal_range(&arg.value, &Ty::U64);
        }
        Ty::Slice(element)
    }

    /// Check the raw-pointer intrinsics. They are generic over the pointee
    /// type, so they are handled before the ordinary call rules rather than
    /// being registered with a fixed signature.
    pub(crate) fn check_ptr_offset_call(&mut self, args: &[CallArg]) -> Ty {
        let pointer = self.check_expr(&args[0].value);
        let offset = self.check_expr(&args[1].value);
        if !offset.is_integer() && !offset.is_error() {
            self.error(
                args[1].value.span,
                format!("ptr_offset expects an integer offset, found {offset}"),
            );
        }
        match pointer {
            Ty::Ptr(_) => pointer,
            Ty::Error => Ty::Error,
            other => {
                self.error(
                    args[0].value.span,
                    format!("ptr_offset expects a pointer, found {other}"),
                );
                Ty::Error
            }
        }
    }

    pub(crate) fn check_pointer_call_kind(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
match name {
            "addr_of" => {
                let value = &args[0].value;
                if !self.is_value_place(value) {
                    self.error(value.span, "addr_of expects a place expression");
                }
                let ty = self.check_expr(value).concretize();
                if ty.is_error() {
                    return Ty::Error;
                }
                if matches!(ty, Ty::Void | Ty::Never | Ty::Code | Ty::Callback(_)) {
                    self.error(value.span, format!("cannot form a pointer to type {ty}"));
                    return Ty::Error;
                }
                Ty::Ptr(Box::new(ty))
            }
            "ptr_of" | "slice_ptr" => {
                // `ptr_of(xs)` / `slice_ptr(xs)` returns a raw pointer to the
                // underlying buffer of a slice. Safe to form the pointer;
                // dereferencing requires `unsafe`/`protect`.
                let arg = &args[0].value;
                let ty = self.check_expr(arg).concretize();
                if ty.is_error() {
                    return Ty::Error;
                }
                let element = match ty {
                    Ty::Slice(element) => element,
                    other => {
                        self.error(
                            arg.span,
                            format!("ptr_of/slice_ptr expects a slice, found {other}"),
                        );
                        return Ty::Error;
                    }
                };
                Ty::Ptr(element)
            }
            "deref" => {
                let ty = self.check_expr(&args[0].value);
                match ty {
                    Ty::Ptr(inner) => *inner,
                    Ty::Error => Ty::Error,
                    other => {
                        self.error(
                            args[0].value.span,
                            format!("deref expects a pointer, found {other}"),
                        );
                        Ty::Error
                    }
                }
            }
            "ptr_offset" => self.check_ptr_offset_call(args),
            "ptr_is_null" => {
                let ty = self.check_expr(&args[0].value);
                if !matches!(ty, Ty::Ptr(_) | Ty::Error) {
                    self.error(
                        args[0].value.span,
                        format!("ptr_is_null expects a pointer, found {ty}"),
                    );
                }
                Ty::Bool
            }
            "ptr_null" => {
                if type_args.len() != 1 {
                    self.error(
                        span,
                        format!(
                            "ptr_null expects 1 type argument, found {}",
                            type_args.len()
                        ),
                    );
                    return Ty::Error;
                }
                let inner = self.resolve_type(&type_args[0]);
                self.check_pointer_target(&inner, type_args[0].span());
                Ty::Ptr(Box::new(inner))
            }
            "ptr_cast" => {
                // ptr_cast<T>(p): reinterpret a raw pointer as ptr<T>. This is an
                // unsafe memory operation (the resulting pointer can be misused).
                if type_args.len() != 1 {
                    self.error(
                        span,
                        format!(
                            "ptr_cast expects 1 type argument, found {}",
                            type_args.len()
                        ),
                    );
                    return Ty::Error;
                }
                let source = self.check_expr(&args[0].value);
                if !matches!(source, Ty::Ptr(_) | Ty::Error) {
                    self.error(
                        args[0].value.span,
                        format!("ptr_cast expects a pointer, found {source}"),
                    );
                }
                let inner = self.resolve_type(&type_args[0]);
                self.check_pointer_target(&inner, type_args[0].span());
                Ty::Ptr(Box::new(inner))
            }
            _ => unreachable!("checked by the caller"),
        }
    }

    /// `sizeof<T>()` / `alignof<T>()` return the C layout size/alignment as u64.
    /// They take exactly one type argument and no value arguments.
    pub(crate) fn check_size_align_call(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        if !args.is_empty() {
            self.error(
                span,
                format!("{name} expects no value arguments, found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
        }
        if type_args.len() != 1 {
            self.error(
                span,
                format!("{name} expects 1 type argument, found {}", type_args.len()),
            );
            return Ty::U64;
        }
        let _ty = self.resolve_type(&type_args[0]);
        Ty::U64
    }

    pub(crate) fn check_pointer_call(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        let arity = match name {
            "addr_of" | "deref" | "ptr_is_null" | "ptr_of" | "slice_ptr" | "ptr_cast" => 1,
            "ptr_offset" => 2,
            "ptr_null" => 0,
            _ => unreachable!("checked by the caller"),
        };
        if args.len() != arity {
            self.error(
                span,
                format!("{name} expects {arity} argument(s), found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        // Creating, dereferencing, offsetting or null-initializing a raw
        // pointer is a memory operation. Inspecting one for null is safe.
        if name != "ptr_is_null" {
            if self.pure_function {
                self.error(
                    span,
                    format!("pure flow cannot use raw pointers ('{name}')"),
                );
            }
            if self.unsafe_depth == 0 {
                self.error(
                    span,
                    format!("{name} requires an 'unsafe' or 'protect' block"),
                );
            }
        }
        for arg in args {
            if arg.direction != Direction::In {
                self.error(arg.value.span, format!("{name} expects a '<-' argument"));
            }
        }
        self.check_pointer_call_kind(name, type_args, args, span)
    }
    /// Check `zeroed<T>()`. The intrinsic takes exactly one type argument and
    /// no values; its result is the zero value of that type. The supported set
    /// matches the backend's uninitialized-binding value, so `zeroed` never
    /// invents a representation one backend cannot emit.
    pub(crate) fn check_zeroed_call(
        &mut self,
        type_args: &[Type],
        args: &[CallArg],
        span: Span,
    ) -> Ty {
        if !args.is_empty() {
            self.error(
                span,
                format!("zeroed expects no arguments, found {}", args.len()),
            );
            for arg in args {
                self.check_unmatched_arg(arg);
            }
            return Ty::Error;
        }
        if type_args.len() != 1 {
            self.error(
                span,
                format!("zeroed expects 1 type argument, found {}", type_args.len()),
            );
            return Ty::Error;
        }
        let ty = self.resolve_type(&type_args[0]);
        if !self.is_zeroable(&ty) {
            self.error(
                type_args[0].span(),
                format!("zeroed does not support type {ty}"),
            );
            return Ty::Error;
        }
        // A zeroed raw pointer is a null pointer, so it needs the same
        // authorization as `ptr_null` even though no memory is touched. A
        // composite with a raw-pointer field also zero-initializes that field.
        if self.type_contains_pointer(&ty) {
            if self.pure_function {
                self.error(span, "pure flow cannot use raw pointers ('zeroed')");
            }
            if self.unsafe_depth == 0 {
                self.error(
                    span,
                    "zeroed of a pointer requires an 'unsafe' or 'protect' block",
                );
            }
        }
        ty
    }

    pub(crate) fn type_contains_pointer(&self, ty: &Ty) -> bool {
        self.type_contains_pointer_inner(ty, &mut HashSet::new())
    }

    pub(crate) fn type_contains_pointer_inner(
        &self,
        ty: &Ty,
        visited: &mut HashSet<String>,
    ) -> bool {
        match ty {
            Ty::Ptr(_) => true,
            Ty::Array(element, _) => self.type_contains_pointer_inner(element, visited),
            Ty::Named(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                match self.interfaces.get(name) {
                    Some(info) => info
                        .fields
                        .iter()
                        .any(|field| self.type_contains_pointer_inner(&field.ty, visited)),
                    None => false,
                }
            }
            Ty::Choice(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                match self.choices.get(name) {
                    Some(info) => info
                        .variants
                        .values()
                        .any(|variant| {
                            variant.ty.as_ref().is_some_and(|ty| {
                                self.type_contains_pointer_inner(ty, visited)
                            })
                        }),
                    None => false,
                }
            }
            _ => false,
        }
    }

    /// Types whose zero value both backends can represent. Arrays, `Code`,
    /// `void` and `!` are deliberately excluded.
    pub(crate) fn is_zeroable(&self, ty: &Ty) -> bool {
        match ty {
            Ty::Named(name) => self.interfaces.contains_key(name),
            Ty::Bool
            | Ty::CStr
            | Ty::Opaque(_)
            | Ty::Ptr(_)
            | Ty::Slice(_)
            | Ty::Callback(_)
            | Ty::Mark(_)
            | Ty::Choice(_) => true,
            _ => ty.is_integer() || ty.is_float(),
        }
    }

}
