use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Linear resources and `guard` blocks
    // ------------------------------------------------------------------

    /// Resolve `ty`'s convention-named release flow and validate its signature.
    /// Emits a diagnostic and returns `None` when `ty` is not a linear resource.
    pub(crate) fn checked_release_flow(&mut self, ty: &Ty, span: Span) -> Option<String> {
        let Ty::Named(shape) = ty else {
            self.error(span, "guard requires a named shape with a release flow");
            return None;
        };
        let release = types::release_flow_name(ty).expect("named shape has a release name");
        let Some(sig) = self.functions.get(&release) else {
            self.error(
                span,
                format!("shape '{shape}' has no resource release flow '{release}'"),
            );
            return None;
        };
        let valid = sig.params.len() == 1
            && sig.params[0].direction == Direction::Inout
            && &sig.params[0].ty == ty
            && sig.return_type == Ty::Void;
        if !valid {
            self.error(
                span,
                format!(
                    "invalid resource release flow '{release}' for shape '{shape}'; expected flow {release}(<-> value: {shape}) with no return"
                ),
            );
            return None;
        }
        Some(release)
    }

    /// True when `name` is an active `guard` binding and cannot be moved out.
    pub(crate) fn is_active_guard(&self, name: &str) -> bool {
        self.guards.iter().any(|guard| guard.name == name)
    }

    /// Find a guarded resource passed to its own release flow, which would be
    /// a double release because `guard` inserts that call automatically.
    pub(crate) fn guarded_release_target(&self, callee: &str, args: &[CallArg]) -> Option<String> {
        self.guards.iter().find_map(|guard| {
            if guard.release != callee {
                return None;
            }
            args.iter()
                .find_map(|arg| place_root(&arg.value))
                .filter(|root| root == &guard.name)
        })
    }

}
