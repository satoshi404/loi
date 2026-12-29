use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Interface defaults
    // ------------------------------------------------------------------
    pub(crate) fn check_interface_defaults(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Interface(decl) = item else {
                continue;
            };
            if !self.is_canonical_interface(&decl.name, decl.span) {
                continue;
            }

            for field in &decl.fields {
                let Some(default) = &field.default else {
                    continue;
                };
                let Some(info) = self.interface_field(&decl.name, &field.name) else {
                    continue;
                };
                // Skip duplicated fields: only the first declaration is kept.
                if info.span != field.span {
                    continue;
                }

                let value_ty = self.check_expr(default);
                if !self.assignable_expr(&info.ty, &value_ty, default) {
                    self.error(
                        default.span,
                        format!(
                            "default for field '{}' has type {}, expected {}",
                            field.name, value_ty, info.ty
                        ),
                    );
                }
                self.check_literal_range(default, &info.ty);
            }
        }
    }

    pub(crate) fn interface_field(&self, interface: &str, field: &str) -> Option<FieldInfo> {
        let info = self.interfaces.get(interface)?;
        let index = *info.field_index.get(field)?;
        info.fields.get(index).cloned()
    }
}
