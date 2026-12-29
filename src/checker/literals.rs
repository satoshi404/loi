use super::*;

impl Checker {
    pub(crate) fn check_slice_literal(
        &mut self,
        element_type: Option<&Type>,
        elements: &[Expr],
        span: Span,
    ) -> Ty {
        if let Some(element_type) = element_type {
            let element_ty = self.resolve_type(element_type);
            for element in elements {
                let actual = self.check_expr(element);
                if !self.assignable_expr(&element_ty, &actual, element) {
                    self.error(
                        element.span,
                        format!("slice literal element has type {actual}, expected {element_ty}"),
                    );
                }
                self.check_literal_range(element, &element_ty);
                self.reject_implicit_copy(element, &actual);
            }
            return Ty::Slice(Box::new(element_ty));
        }

        let mut types_in_literal: Vec<Ty> = Vec::with_capacity(elements.len());
        let mut inferred: Option<Ty> = None;
        for element in elements {
            let actual = self.check_expr(element);
            types_in_literal.push(actual.clone());
            if actual.is_error() {
                continue;
            }
            inferred = Some(match inferred {
                None => actual,
                Some(previous) => {
                    if let Some(common) = types::common_numeric(&previous, &actual) {
                        common
                    } else if previous == actual {
                        previous
                    } else {
                        self.error_with_suggestion(
                            element.span,
                            format!(
                                "slice literal elements have incompatible types {previous} and {actual}"
                            ),
                            "make all elements the same type",
                        );
                        Ty::Error
                    }
                }
            });
        }

        let element_ty = match inferred {
            Some(ty) => ty.concretize(),
            None => {
                if elements.is_empty() {
                    self.error(
                        span,
                        "cannot infer the element type of an empty slice literal; write [T:]",
                    );
                }
                Ty::Error
            }
        };

        for (element, actual) in elements.iter().zip(types_in_literal.iter()) {
            self.check_literal_range(element, &element_ty);
            self.reject_implicit_copy(element, actual);
        }

        Ty::Slice(Box::new(element_ty))
    }

    /// Type-check `[value; N]` or `[T: a, b, c]` (array literal).
    pub(crate) fn check_array_literal(
        &mut self,
        element_type: Option<&Type>,
        kind: &ArrayLiteralKind,
        span: Span,
    ) -> Ty {
        match kind {
            ArrayLiteralKind::Repeated(value, size) => {
                // `[value; N]` - repeated value
                let size_val = const_int(size)
                    .ok_or_else(|| {
                        self.error(size.span, "array size must be a compile-time integer")
                    })
                    .unwrap_or(0);
                if size_val <= 0 {
                    self.error(size.span, "array size must be positive");
                    return Ty::Error;
                }

                let actual = self.check_expr(value);
                // `[value; N]` has no element type in its surface form; infer
                // it from the value instead of typing the array as `<error>`.
                let expected = element_type
                    .as_ref()
                    .map(|ty| self.resolve_type(ty))
                    .unwrap_or_else(|| actual.clone().concretize());

                if !self.assignable_expr(&expected, &actual, value) {
                    self.error(
                        value.span,
                        format!("array element has type {actual}, expected {expected}"),
                    );
                }
                self.check_literal_range(value, &expected);
                self.reject_implicit_copy(value, &actual);

                Ty::Array(Box::new(expected), size_val as u64)
            }
            ArrayLiteralKind::Explicit(elements) => {
                // `[T; N: a, b, c]` - explicit elements
                let expected = element_type
                    .as_ref()
                    .map(|ty| self.resolve_type(ty))
                    .unwrap_or(Ty::Error);

                let Ty::Array(elem_ty, array_size) = &expected else {
                    self.error(span, "expected array type");
                    return Ty::Error;
                };

                if elements.len() != *array_size as usize {
                    self.error(
                        span,
                        format!(
                            "array literal has {} elements, but array type requires {}",
                            elements.len(),
                            array_size
                        ),
                    );
                    return Ty::Error;
                }

                for element in elements {
                    let actual = self.check_expr(element);
                    if !self.assignable_expr(elem_ty, &actual, element) {
                        self.error(
                            element.span,
                            format!("array element has type {actual}, expected {elem_ty}"),
                        );
                    }
                    self.check_literal_range(element, elem_ty);
                    self.reject_implicit_copy(element, &actual);
                }

                expected
            }
        }
    }

    /// Type of the base of a member/index access. Places are read through
    /// `lvalue_info` so the whole ownership path is considered, but the read
    /// itself is reported by [`Checker::check_place_state`].
    pub(crate) fn check_base_type(&mut self, base: &Expr) -> Ty {
        if is_place(base) {
            self.lvalue_info(base).ty
        } else {
            self.check_expr(base)
        }
    }

    pub(crate) fn check_place_state(&mut self, expr: &Expr, span: Span) {
        let (Some(root), Some(path)) = (place_root(expr), place_path(expr)) else {
            return;
        };
        let Some((initialized, moved)) = self
            .lookup(&root)
            .map(|var| (var.initialized, path_is_moved(&var.moved, &path)))
        else {
            return;
        };
        if !initialized {
            self.error(span, format!("use of uninitialized variable '{root}'"));
        } else if moved {
            self.error_moved(span, format!("use of moved value '{root}'"), &root, &path);
        }
    }

    pub(crate) fn check_interface_literal(
        &mut self,
        name: &str,
        fields: &[FieldInit],
        span: Span,
    ) -> Ty {
        if !self.interfaces.contains_key(name) {
            self.error_unknown(
                span,
                format!("unknown shape '{name}'"),
                name,
                NameSpace::Type,
            );
            for field in fields {
                self.check_expr(&field.value);
            }
            return Ty::Error;
        }

        let mut seen = HashSet::new();
        for field in fields {
            let value_ty = self.check_expr(&field.value);
            let duplicate = !seen.insert(field.name.clone());
            match self.interface_field(name, &field.name) {
                Some(info) => {
                    if !self.assignable_expr(&info.ty, &value_ty, &field.value) {
                        self.error(
                            field.value.span,
                            format!(
                                "field '{}' has type {}, expected {}",
                                field.name, value_ty, info.ty
                            ),
                        );
                    }
                    self.check_literal_range(&field.value, &info.ty);
                    self.reject_implicit_copy(&field.value, &value_ty);
                }
                None => self.error(
                    field.value.span,
                    format!("unknown field '{}' in literal '{name}'", field.name),
                ),
            }
            if duplicate {
                self.error(
                    field.value.span,
                    format!("duplicate field '{}' in literal '{name}'", field.name),
                );
            }
        }

        let info = self.interfaces.get(name).cloned().expect("known interface");
        for field in &info.fields {
            if !field.has_default && !fields.iter().any(|init| init.name == field.name) {
                self.error(
                    span,
                    format!("missing field '{}' in literal '{name}'", field.name),
                );
            }
        }

        Ty::Named(name.to_string())
    }
}
