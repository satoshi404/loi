use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Lvalues, members and indexes
    // ------------------------------------------------------------------
    /// Type of a place computed without mutating checker state. Used to detect
    /// writes into a choice payload before `lvalue_info` would accept them.
    pub(crate) fn static_place_ty(&self, expr: &Expr) -> Option<Ty> {
        match &expr.kind {
            ExprKind::Ident(name) => self.lookup(name).map(|info| info.ty.clone()),
            ExprKind::Member { base, field } => {
                let base_ty = self.static_place_ty(base)?;
                match &base_ty {
                    Ty::Named(name) => self.interfaces.get(name).and_then(|info| {
                        info.field_index
                            .get(field)
                            .map(|&index| info.fields[index].ty.clone())
                    }),
                    Ty::Choice(name) => self.choices.get(name).and_then(|info| {
                        info.variants
                            .get(field)
                            .and_then(|variant| variant.ty.clone())
                    }),
                    Ty::Slice(_) | Ty::Array(_, _) if field == "len" => Some(Ty::U64),
                    _ => None,
                }
            }
            ExprKind::Index { base, .. } => match self.static_place_ty(base)? {
                Ty::Slice(element) | Ty::Array(element, _) => Some(*element),
                _ => None,
            },
            ExprKind::Call { callee, args, .. } => match &callee.kind {
                ExprKind::Ident(name) if name == "deref" => {
                    let arg = args.first()?;
                    match self.static_place_ty(&arg.value)? {
                        Ty::Ptr(inner) => Some(*inner),
                        _ => None,
                    }
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Lightweight type resolution shared by the effect prepass and region
    /// tracking. `locals` supplies parameters and declarations discovered by
    /// the prepass; during body checking it is empty and `self.lookup` resolves
    /// every name. Unknown expressions resolve to `Ty::Error`, which is never
    /// reported as containing a slice, so this helper stays diagnostic-free.
    pub(crate) fn scan_call_ty(
        &self,
        callee: &Expr,
        type_args: &[Type],
        args: &[CallArg],
        locals: &HashMap<String, Ty>,
    ) -> Ty {
        match &callee.kind {
            ExprKind::Ident(name) if name == "addr_of" => args
                .first()
                .map(|arg| {
                    Ty::Ptr(Box::new(self.scan_expr_ty(&arg.value, locals).concretize()))
                })
                .unwrap_or(Ty::Error),
            ExprKind::Ident(name) if name == "deref" => args
                .first()
                .map(|arg| match self.scan_expr_ty(&arg.value, locals) {
                    Ty::Ptr(inner) => *inner,
                    _ => Ty::Error,
                })
                .unwrap_or(Ty::Error),
            ExprKind::Ident(name) if name == "ptr_offset" => args
                .first()
                .map(|arg| self.scan_expr_ty(&arg.value, locals))
                .unwrap_or(Ty::Error),
            ExprKind::Ident(name) if name == "ptr_is_null" => Ty::Bool,
            ExprKind::Ident(name) if name == "ptr_null" => type_args
                .first()
                .map(|ty| Ty::Ptr(Box::new(self.resolve_type_pure(ty))))
                .unwrap_or(Ty::Error),
            ExprKind::Ident(name) if name == "ptr_cast" => type_args
                .first()
                .map(|ty| Ty::Ptr(Box::new(self.resolve_type_pure(ty))))
                .unwrap_or(Ty::Error),
            ExprKind::Ident(name) if matches!(name.as_str(), "sizeof" | "alignof") => Ty::U64,
            ExprKind::Ident(name) if name == "zeroed" => type_args
                .first()
                .map(|ty| self.resolve_type_pure(ty))
                .unwrap_or(Ty::Error),
            ExprKind::Ident(name) => {
                if matches!(name.as_str(), "format" | "fmt::") {
                    Ty::Slice(Box::new(Ty::U8))
                } else if name == "printf" {
                    Ty::Void
                } else if let Some(Ty::Callback(sig)) = locals.get(name) {
                    (*sig.result).clone()
                } else if let Some(signature) = self.functions.get(name) {
                    signature.return_type.clone()
                } else if let Some(Ty::Callback(sig)) = self.lookup(name).map(|info| &info.ty) {
                    (*sig.result).clone()
                } else {
                    Ty::Error
                }
            }
            _ => match self.scan_expr_ty(callee, locals) {
                Ty::Callback(sig) => (*sig.result).clone(),
                _ => Ty::Error,
            },
        }
    }

    pub(crate) fn scan_expr_ty(&self, expr: &Expr, locals: &HashMap<String, Ty>) -> Ty {
        match &expr.kind {
            ExprKind::GenericType { .. } => Ty::Error,
            ExprKind::Await(inner) => match self.scan_expr_ty(inner, locals) {
                Ty::Task(result) => *result,
                _ => Ty::Error,
            },
            ExprKind::Int(_) => Ty::IntLiteral,
            ExprKind::Float(_) => Ty::FloatLiteral,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Char(_) => Ty::U8,
            ExprKind::String(_) => Ty::Slice(Box::new(Ty::U8)),
            ExprKind::Ident(name) => locals
                .get(name)
                .cloned()
                .or_else(|| self.lookup(name).map(|info| info.ty.clone()))
                .unwrap_or(Ty::Error),
            ExprKind::Member { base, field } => match self.scan_expr_ty(base, locals) {
                Ty::Named(name) => self
                    .interfaces
                    .get(&name)
                    .and_then(|info| {
                        info.field_index
                            .get(field)
                            .map(|&index| info.fields[index].ty.clone())
                    })
                    .unwrap_or(Ty::Error),
                Ty::Choice(name) => self
                    .choices
                    .get(&name)
                    .and_then(|info| {
                        info.variants
                            .get(field)
                            .and_then(|variant| variant.ty.clone())
                    })
                    .unwrap_or(Ty::Error),
                Ty::Slice(_) | Ty::Array(_, _) if field == "len" => Ty::U64,
                _ => Ty::Error,
            },
            ExprKind::Index { base, .. } => match self.scan_expr_ty(base, locals) {
                Ty::Slice(element) | Ty::Array(element, _) => *element,
                _ => Ty::Error,
            },
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => self.scan_call_ty(callee, type_args, args, locals),
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                let element = element_type
                    .as_ref()
                    .map(|ty| self.resolve_type_pure(ty))
                    .or_else(|| {
                        elements
                            .first()
                            .map(|first| self.scan_expr_ty(first, locals))
                    })
                    .unwrap_or(Ty::Error);
                Ty::Slice(Box::new(element))
            }
            ExprKind::InterfaceLiteral { name, .. } => Ty::Named(name.clone()),
            ExprKind::ArrayLiteral { element_type, .. } => {
                let element = element_type
                    .as_ref()
                    .map(|ty| self.resolve_type_pure(ty))
                    .unwrap_or(Ty::Error);
                Ty::Array(Box::new(element), 0) // Size not known in type-only scan
            }
            ExprKind::Cast { ty, .. } => self.resolve_type_pure(ty),
            ExprKind::Unary { operand, .. } => self.scan_expr_ty(operand, locals),
            ExprKind::Binary { op, left, .. } => match op {
                BinaryOp::Is => Ty::Bool,
                _ => self.scan_expr_ty(left, locals),
            },
            ExprKind::Move(inner)
            | ExprKind::Copy(inner)
            | ExprKind::Comptime(inner)
            | ExprKind::Alloc { target: inner, .. } => self.scan_expr_ty(inner, locals),
            ExprKind::Quote(_) => Ty::Code,
            ExprKind::Unquote(_) => Ty::Error,
        }
    }

    /// Like the free `is_place`, but treats `Mark.Variant` and
    /// `Choice.Variant` qualifiers as values, not places rooted at a variable.
    pub(crate) fn is_value_place(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Member { base, .. } => {
                if let ExprKind::Ident(name) = &base.kind
                    && (self.marks.contains_key(name) || self.choices.contains_key(name))
                {
                    return false;
                }
                self.is_value_place(base)
            }
            ExprKind::Index { base, .. } => self.is_value_place(base),
            _ => is_place(expr),
        }
    }

    /// Whether `expr` reads the payload of a choice, as in `result.Ok`. Such a
    /// place is a checked read-only view: assigning to it would bypass the
    /// runtime variant check, so the checker rejects it.
    pub(crate) fn is_choice_payload_place(&self, expr: &Expr) -> bool {
        let ExprKind::Member { base, .. } = &expr.kind else {
            return false;
        };
        matches!(self.static_place_ty(base), Some(Ty::Choice(_)))
    }

    pub(crate) fn lvalue_info(&mut self, expr: &Expr) -> LvalueInfo {
        match &expr.kind {
            ExprKind::Ident(name) => match self.lookup(name) {
                Some(info) => LvalueInfo {
                    ty: info.ty.clone(),
                    root: Some(name.clone()),
                    path: Some(String::new()),
                    indirect: false,
                    poisoned: false,
                },
                None => {
                    self.error_unknown(
                        expr.span,
                        format!("unknown variable '{name}'"),
                        name,
                        NameSpace::Variable,
                    );
                    LvalueInfo {
                        ty: Ty::Error,
                        root: None,
                        path: None,
                        indirect: false,
                        poisoned: true,
                    }
                }
            },
            ExprKind::Member { base, field } => {
                let base_info = self.lvalue_info(base);
                let ty = self.member_type(&base_info.ty, field, expr.span);
                LvalueInfo {
                    ty,
                    root: base_info.root,
                    path: base_info.path.map(|path| append_path(&path, field)),
                    indirect: base_info.indirect,
                    poisoned: base_info.poisoned,
                }
            }
            ExprKind::Index { base, index } => {
                let base_info = self.lvalue_info(base);
                let index_ty = self.check_expr(index);
                let ty = self.check_index(&base_info.ty, index, &index_ty, expr.span);
                LvalueInfo {
                    ty,
                    root: base_info.root,
                    path: base_info
                        .path
                        .map(|path| append_path(&path, &index_path(index))),
                    indirect: base_info.indirect,
                    poisoned: base_info.poisoned,
                }
            }
            // `deref(p)` is a place in the memory `p` points at. It has no
            // tracked root variable, so ownership and view rules do not apply;
            // the pointer itself was already checked for the unsafe context.
            ExprKind::Call { callee, args, .. } if matches!(&callee.kind, ExprKind::Ident(name) if name == "deref") =>
            {
                let ty = self.check_expr(expr);
                let poisoned = matches!(ty, Ty::Error);
                LvalueInfo {
                    ty,
                    root: None,
                    path: None,
                    indirect: true,
                    poisoned,
                }
            }
            _ => {
                self.error(expr.span, "invalid assignment target");
                LvalueInfo {
                    ty: Ty::Error,
                    root: None,
                    path: None,
                    indirect: false,
                    poisoned: true,
                }
            }
        }
    }

    pub(crate) fn member_type(&mut self, base: &Ty, field: &str, span: Span) -> Ty {
        match base {
            Ty::Slice(_) | Ty::Array(_, _) if field == "len" => Ty::U64,
            Ty::Named(name) => match self.interfaces.get(name) {
                Some(info) => match info.field_index.get(field) {
                    Some(&index) => info.fields[index].ty.clone(),
                    None => {
                        self.error(span, format!("shape '{name}' has no field '{field}'"));
                        Ty::Error
                    }
                },
                None => Ty::Error,
            },
            Ty::Choice(name) => match self.choices.get(name) {
                Some(info) => match info.variants.get(field) {
                    Some(variant) => match &variant.ty {
                        Some(ty) => ty.clone(),
                        None => {
                            self.error(
                                span,
                                format!("choice variant '{name}.{field}' has no payload"),
                            );
                            Ty::Error
                        }
                    },
                    None => {
                        self.error(span, format!("choice '{name}' has no variant '{field}'"));
                        Ty::Error
                    }
                },
                None => Ty::Error,
            },
            Ty::Error => Ty::Error,
            other => {
                self.error(
                    span,
                    format!("cannot access field '{field}' on type {other}"),
                );
                Ty::Error
            }
        }
    }

    pub(crate) fn check_index(&mut self, base: &Ty, index: &Expr, index_ty: &Ty, span: Span) -> Ty {
        let element = match base {
            Ty::Slice(element) => (**element).clone(),
            Ty::Array(element, _) => (**element).clone(),
            Ty::Error => Ty::Error,
            other => {
                self.error(span, format!("cannot index type {other}"));
                Ty::Error
            }
        };
        if !index_ty.is_integer() && !index_ty.is_error() {
            self.error(
                index.span,
                format!("index must be an integer, found {index_ty}"),
            );
        }
        // A negative slice/array index can never be valid.
        if const_int(index).is_some_and(|value| value < 0) {
            self.error(index.span, "index cannot be negative");
        }

        element
    }

    // ------------------------------------------------------------------
    // Ownership, definite assignment and branch state
    // ------------------------------------------------------------------
    pub(crate) fn require_lvalue(
        &mut self,
        info: &LvalueInfo,
        span: Span,
    ) -> Option<(String, String)> {
        if info.poisoned {
            return None;
        }
        let Some(name) = info.root.clone() else {
            self.error(span, "assignment target is not a variable");
            return None;
        };
        let Some(path) = info.path.clone() else {
            self.error(span, "assignment target is not a variable");
            return None;
        };
        Some((name, path))
    }

    /// Check a write to a place and update the variable's ownership state.
    ///
    /// A whole-variable write reinitializes every moved path. A field or element
    /// write is allowed only when the written path is alive, or when it exactly
    /// reinitializes a moved path (for example writing back `w.particles` after
    /// moving it out).
    pub(crate) fn check_write(
        &mut self,
        info: &LvalueInfo,
        initializing: bool,
        span: Span,
    ) -> bool {
        if info.indirect {
            return true;
        }
        let Some((name, path)) = self.require_lvalue(info, span) else {
            return false;
        };
        let Some(var) = self.lookup(&name) else {
            return false;
        };

        let direction = var.direction;
        let mutable = var.mutable;
        let initialized = var.initialized;
        let moved_here = path_is_moved(&var.moved, &path);
        let reinitializes = !path.is_empty()
            && var
                .moved
                .keys()
                .any(|moved| !moved.is_whole() && path_is_ancestor(&path, moved));

        if direction == Some(Direction::In) {
            self.error_readonly(
                span,
                format!("cannot write to '<-' parameter '{name}'"),
                &name,
                "declared as a '<-' parameter here",
            );
            return false;
        }

        if !initialized && !initializing {
            self.error(span, format!("use of uninitialized variable '{name}'"));
            return false;
        }

        if initialized && !mutable {
            self.error_readonly(
                span,
                format!("cannot assign to immutable variable '{name}'"),
                &name,
                "declared immutable here",
            );
            return false;
        }

        if moved_here && !path.is_empty() && !reinitializes {
            self.error_moved(
                span,
                format!("cannot write to moved value '{name}'"),
                &name,
                &path,
            );
            return false;
        }

        if self.check_view_source(&name, &path, span) {
            return false;
        }
        self.mark_written(&name, &path);
        true
    }

    /// Check a read/write borrow of a place (`inout` argument, `for inout`).
    pub(crate) fn check_mutable_access(&mut self, info: &LvalueInfo, span: Span) -> bool {
        if info.indirect {
            return true;
        }
        let Some((name, path)) = self.require_lvalue(info, span) else {
            return false;
        };
        let Some(var) = self.lookup(&name) else {
            return false;
        };

        let direction = var.direction;
        let mutable = var.mutable;
        let initialized = var.initialized;
        let moved = path_is_moved(&var.moved, &path);

        if direction == Some(Direction::In) {
            self.error_readonly(
                span,
                format!("cannot write to '<-' parameter '{name}'"),
                &name,
                "declared as a '<-' parameter here",
            );
            return false;
        }
        if !initialized {
            self.error(span, format!("use of uninitialized variable '{name}'"));
            return false;
        }
        if moved {
            self.error_moved(span, format!("use of moved value '{name}'"), &name, &path);
            return false;
        }
        if !mutable {
            self.error_readonly(
                span,
                format!("cannot assign to immutable variable '{name}'"),
                &name,
                "declared immutable here",
            );
            return false;
        }
        !self.check_view_source(&name, &path, span)
    }

    pub(crate) fn mark_written(&mut self, name: &str, path: &str) {
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(name) {
                info.initialized = true;
                if path.is_empty() {
                    info.moved.clear();
                } else {
                    info.moved.retain(|moved, _| !path_is_ancestor(path, moved));
                }
                let path = relative_data_path(path);
                info.taints.retain(|taint| !taint.path.may_overlap(&path));
                return;
            }
        }
    }

    pub(crate) fn record_move(&mut self, name: &str, path: &str, span: Span) {
        if self.check_view_source(name, path, span) {
            return;
        }
        if self.is_active_guard(name) {
            self.error(
                span,
                format!(
                    "cannot move guarded resource '{name}' out of its guard; it is released automatically by 'guard'"
                ),
            );
            return;
        }
        for scope in self.scopes.iter_mut().rev() {
            if let Some(info) = scope.get_mut(name) {
                if info.is_global {
                    return;
                }
                info.moved.retain(|moved, _| !path_is_ancestor(path, moved));
                info.moved.insert(relative_data_path(path), span);
                return;
            }
        }
    }
}
