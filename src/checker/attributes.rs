use super::*;

impl Checker {
    /// Validate `@attributes` on every declaration and check cross-declaration
    /// rules (one entry point, unique exported symbols).
    pub(crate) fn check_all_attributes(&mut self, program: &Program) {
        use crate::attributes::AttrTarget;

        let mut entry_span: Option<Span> = None;
        let mut entry_name: Option<String> = None;
        let mut exports: HashMap<String, String> = HashMap::new();

        for item in &program.items {
            if let Item::Import(decl) = item {
                // Only @cfg is allowed on imports (parser enforces too, but be defensive).
                for attr in &decl.attributes {
                    if attr.name != "cfg" {
                        self.diagnostics.push(Diagnostic::error(
                            format!("'@{}' cannot be applied to import", attr.name),
                            attr.span,
                        ));
                    } else {
                        for issue in crate::attributes::validate(
                            std::slice::from_ref(attr),
                            AttrTarget::Flow,
                        ) {
                            // validate() will complain about wrong target; validate cfg manually.
                            let _ = issue;
                        }
                        // manual cfg validation (reuse validate_cfg logic via validate on a fake flow is wrong)
                        // so just check unknown keys/shape directly:
                        if attr.args.is_empty() {
                            self.diagnostics.push(Diagnostic::error(
                                "'@cfg' needs at least one condition".to_string(),
                                attr.span,
                            ));
                        }
                        for arg in &attr.args {
                            let Some(key) = arg.key.as_deref() else {
                                self.diagnostics.push(Diagnostic::error(
                                    "'@cfg' conditions must be named, e.g. os = \"linux\""
                                        .to_string(),
                                    arg.span,
                                ));
                                continue;
                            };
                            if !["os", "arch", "feature", "target_env"].contains(&key) {
                                self.diagnostics.push(
                                    Diagnostic::error(
                                        format!("unknown '@cfg' key '{key}'"),
                                        arg.span,
                                    )
                                    .with_help("valid keys: os, arch, feature, target_env"),
                                );
                                continue;
                            }
                            let ok = matches!(
                                &arg.value,
                                crate::ast::AttributeValue::String(_)
                                    | crate::ast::AttributeValue::Identifier(_)
                            );
                            if !ok {
                                self.diagnostics.push(Diagnostic::error(
                                    format!("'@cfg' key '{key}' expects a string or identifier"),
                                    arg.span,
                                ));
                            }
                        }
                    }
                }
                continue;
            }
            let (attrs, target): (&[Attribute], AttrTarget) = match item {
                Item::Import(_) => continue,
                Item::Interface(decl) => (&decl.attributes, AttrTarget::Shape),
                Item::Mark(decl) => (&decl.attributes, AttrTarget::Mark),
                Item::Choice(decl) => (&decl.attributes, AttrTarget::Choice),
                Item::Opaque(decl) => (&decl.attributes, AttrTarget::Opaque),
                Item::Global(decl) => (&decl.attributes, AttrTarget::Global),
                Item::Function(decl) => (
                    &decl.attributes,
                    if decl.external {
                        AttrTarget::ExternFlow
                    } else {
                        AttrTarget::Flow
                    },
                ),
            };
            for issue in crate::attributes::validate(attrs, target) {
                self.diagnostics.push(issue.into_diagnostic());
            }

            let Item::Function(decl) = item else {
                continue;
            };

            if crate::attributes::entry(&decl.attributes).is_some() {
                // `@entry` selects the program entry point. Only `main` is
                // lowered as the entry symbol, so the attribute is rejected on
                // any other flow instead of being accepted without effect.
                if decl.name != "main" {
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!(
                                "'@entry' is only allowed on 'main', but it marks '{}'",
                                decl.name
                            ),
                            decl.span,
                        )
                        .with_help("rename the flow to 'main' or remove the attribute"),
                    );
                } else if let Some(previous) = entry_span {
                    self.diagnostics.push(
                        Diagnostic::error(
                            format!(
                                "multiple '@entry' flows: '{}' and '{}'",
                                entry_name.as_deref().unwrap_or("<unknown>"),
                                decl.name
                            ),
                            decl.span,
                        )
                        .with_secondary(previous, "first entry point here"),
                    );
                } else {
                    entry_span = Some(decl.span);
                    entry_name = Some(decl.name.clone());
                }
            }

            if let Some(symbol) = crate::attributes::export_name(&decl.attributes) {
                if decl.name == "main" {
                    self.diagnostics.push(Diagnostic::error(
                        "'@export_name' cannot be applied to 'main'".to_string(),
                        decl.span,
                    ).with_help("the program entrypoint must remain 'main'; rename the flow or call it from a wrapper"));
                } else if let Some(previous) = exports.get(&symbol) {
                    self.diagnostics.push(Diagnostic::error(
                        format!(
                            "exported symbol '{symbol}' is declared by both '{previous}' and '{}'",
                            decl.name
                        ),
                        decl.span,
                    ));
                } else {
                    exports.insert(symbol, decl.name.clone());
                }
            }
        }
    }

    /// Validate `with { ... }` attributes on every declaration in the program.
    pub(crate) fn check_all_with_attrs(&mut self, program: &Program) {
        for item in &program.items {
            match item {
                Item::Interface(decl) => {
                    if let Some(attrs) = &decl.with_attrs {
                        self.check_with_attrs(attrs, "shape", decl.span);
                    }
                }
                Item::Mark(decl) => {
                    if let Some(attrs) = &decl.with_attrs {
                        self.check_with_attrs(attrs, "mark", decl.span);
                    }
                }
                Item::Choice(decl) => {
                    if let Some(attrs) = &decl.with_attrs {
                        self.check_with_attrs(attrs, "choice", decl.span);
                    }
                }
                Item::Global(decl) => {
                    if let Some(attrs) = &decl.with_attrs {
                        self.check_with_attrs(attrs, "global", decl.span);
                    }
                }
                Item::Function(decl) => {
                    if let Some(attrs) = &decl.with_attrs {
                        self.check_with_attrs(attrs, "flow", decl.span);
                    }
                }
                Item::Opaque(decl) => {
                    if let Some(attrs) = &decl.with_attrs {
                        self.check_with_attrs(attrs, "opaque", decl.span);
                    }
                }
                Item::Import(_) => {}
            }
        }
    }
}
