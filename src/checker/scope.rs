use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Scope helpers
    // ------------------------------------------------------------------
    pub(crate) fn lookup(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    pub(crate) fn declare_variable(&mut self, name: &str, info: VarInfo) {
        if name == "_" {
            return;
        }
        let duplicate = self
            .scopes
            .last()
            .map(|scope| scope.contains_key(name))
            .unwrap_or(false);
        if duplicate {
            self.error(info.span, format!("duplicate declaration of '{name}'"));
            return;
        }
        self.scopes
            .last_mut()
            .expect("declaration outside a scope")
            .insert(name.to_string(), info);
    }

    pub(crate) fn type_contains_slice(&self, ty: &Ty) -> bool {
        self.type_contains_slice_inner(ty, &mut HashSet::new())
    }

    pub(crate) fn type_contains_slice_inner(&self, ty: &Ty, visited: &mut HashSet<String>) -> bool {
        match ty {
            Ty::Slice(_) => true,
            Ty::Array(element, _) => self.type_contains_slice_inner(element, visited),
            Ty::Named(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                match self.interfaces.get(name) {
                    Some(info) => info
                        .fields
                        .iter()
                        .any(|field| self.type_contains_slice_inner(&field.ty, visited)),
                    None => false,
                }
            }
            Ty::Choice(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                match self.choices.get(name) {
                    Some(info) => info.variants.values().any(|variant| {
                        variant
                            .ty
                            .as_ref()
                            .is_some_and(|ty| self.type_contains_slice_inner(ty, visited))
                    }),
                    None => false,
                }
            }
            _ => false,
        }
    }
}
