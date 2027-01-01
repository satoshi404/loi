use super::*;

impl Checker {
    pub(crate) fn register_intrinsics(&mut self) {
// Intrinsics: a closed, reserved set of compiler-known functions with
        // direct backend mappings (`SINTAXE.md`). Everything else belongs
        // to the explicitly imported standard library in `stdlib/std.loi`.
        //
        // print(in msg: []u8) -> void       -> fwrite(msg.data, 1, msg.len, stdout)
        // sqrt(in x: f64) -> f64            -> sqrt(x)
        self.register_intrinsic(
            "print",
            vec![("msg", Direction::In, Ty::Slice(Box::new(Ty::U8)))],
            Ty::Void,
        );
        self.register_intrinsic("sqrt", vec![("x", Direction::In, Ty::F64)], Ty::F64);
        self.register_intrinsic(
            "eprint",
            vec![("msg", Direction::In, Ty::Slice(Box::new(Ty::U8)))],
            Ty::Void,
        );
        self.register_intrinsic(
            "panic",
            vec![("msg", Direction::In, Ty::Slice(Box::new(Ty::U8)))],
            Ty::Never,
        );
        self.register_intrinsic(
            "read_file",
            vec![("path", Direction::In, Ty::Slice(Box::new(Ty::U8)))],
            Ty::Slice(Box::new(Ty::U8)),
        );
        self.register_intrinsic(
            "write_file",
            vec![
                ("path", Direction::In, Ty::Slice(Box::new(Ty::U8))),
                ("data", Direction::In, Ty::Slice(Box::new(Ty::U8))),
            ],
            Ty::Bool,
        );
        self.register_intrinsic("read_stdin", Vec::new(), Ty::Slice(Box::new(Ty::U8)));
        self.register_intrinsic("read_line", Vec::new(), Ty::Slice(Box::new(Ty::U8)));
        self.register_intrinsic(
            "print_int",
            vec![("value", Direction::In, Ty::I64)],
            Ty::Void,
        );
        self.register_intrinsic(
            "print_float",
            vec![("value", Direction::In, Ty::F64)],
            Ty::Void,
        );
        self.register_intrinsic("floor", vec![("x", Direction::In, Ty::F64)], Ty::F64);
        self.register_intrinsic("ceil", vec![("x", Direction::In, Ty::F64)], Ty::F64);
        self.register_intrinsic("fabs", vec![("x", Direction::In, Ty::F64)], Ty::F64);
        self.register_intrinsic(
            "pow",
            vec![
                ("base", Direction::In, Ty::F64),
                ("exponent", Direction::In, Ty::F64),
            ],
            Ty::F64,
        );
        self.register_intrinsic(
            "fmod",
            vec![
                ("left", Direction::In, Ty::F64),
                ("right", Direction::In, Ty::F64),
            ],
            Ty::F64,
        );
        self.register_intrinsic("clock_time", Vec::new(), Ty::I64);
        self.register_intrinsic(
            "sleep_ms",
            vec![("millis", Direction::In, Ty::I32)],
            Ty::Void,
        );

        // Classify intrinsics as I/O or allocating so that `pure flow` rejects
        // them, matching the declared effect of the equivalent stdlib flow.
        for name in [
            "print",
            "eprint",
            "panic",
            "print_int",
            "print_float",
            "read_file",
            "write_file",
            "read_stdin",
            "read_line",
            "clock_time",
            "sleep_ms",
        ] {
            if let Some(sig) = self.functions.get_mut(name) {
                sig.io = true;
            }
        }
        for name in ["read_file", "read_stdin", "read_line"] {
            if let Some(sig) = self.functions.get_mut(name) {
                sig.allocates = true;
            }
        }
    }

    pub(crate) fn collect_function_name(&mut self, decl: &FunctionDecl) {
if is_intrinsic_name(&decl.name) {
                        self.error_use_instead(
                            decl.span,
                            format!("intrinsic '{}' cannot be redeclared", decl.name),
                            format!("a different name like my_{}", decl.name),
                        );
                    } else if self.opaques.contains(&decl.name) {
                        self.error(
                            decl.span,
                            format!(
                                "function '{}' conflicts with an opaque type of the same name",
                                decl.name
                            ),
                        );
                    } else if self.marks.contains_key(&decl.name)
                        || self.choices.contains_key(&decl.name)
                    {
                        self.error(
                            decl.span,
                            format!(
                                "function '{}' conflicts with a type of the same name",
                                decl.name
                            ),
                        );
                    } else if self.functions.contains_key(&decl.name) {
                        self.error(decl.span, format!("duplicate function '{}'", decl.name));
                    } else {
                        if self.global_names.contains(&decl.name) {
                            self.error(
                                decl.span,
                                format!(
                                    "function '{}' conflicts with a global of the same name",
                                    decl.name
                                ),
                            );
                        }
                        self.functions.insert(
                            decl.name.clone(),
                            FunctionSig {
                                span: decl.span,
                                params: Vec::new(),
                                return_type: Ty::Void,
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

    pub(crate) fn collect_global_name(&mut self, decl: &GlobalDecl) {
if is_intrinsic_name(&decl.name) {
                        self.error_use_instead(
                            decl.span,
                            format!("intrinsic '{}' cannot be redeclared", decl.name),
                            format!("a different name like my_{}", decl.name),
                        );
                        return;
                    }
                    if self.opaques.contains(&decl.name) {
                        self.error(
                            decl.span,
                            format!(
                                "global '{}' conflicts with an opaque type of the same name",
                                decl.name
                            ),
                        );
                    }
                    if self.marks.contains_key(&decl.name) || self.choices.contains_key(&decl.name)
                    {
                        self.error(
                            decl.span,
                            format!(
                                "global '{}' conflicts with a type of the same name",
                                decl.name
                            ),
                        );
                    }
                    if !self.global_names.insert(decl.name.clone()) {
                        self.error(decl.span, format!("duplicate global '{}'", decl.name));
                    }
                    if self.functions.contains_key(&decl.name) {
                        self.error(
                            decl.span,
                            format!(
                                "global '{}' conflicts with a function of the same name",
                                decl.name
                            ),
                        );
                    }
    }

    pub(crate) fn collect_item_name(&mut self, item: &Item) {
        match item {

                Item::Import(_) => {}
                Item::Opaque(decl) => {
                    if is_intrinsic_name(&decl.name) {
                        self.error_use_instead(
                            decl.span,
                            format!("intrinsic '{}' cannot be redeclared", decl.name),
                            format!("a different name like my_{}", decl.name),
                        );
                    } else if self.opaques.contains(&decl.name)
                        || self.interfaces.contains_key(&decl.name)
                        || self.marks.contains_key(&decl.name)
                        || self.choices.contains_key(&decl.name)
                        || self.functions.contains_key(&decl.name)
                        || self.global_names.contains(&decl.name)
                    {
                        self.error(decl.span, format!("duplicate type '{}'", decl.name));
                    } else {
                        self.opaques.insert(decl.name.clone());
                    }
                }
                Item::Global(decl) => self.collect_global_name(decl),
                Item::Interface(decl) => {
                    if is_intrinsic_name(&decl.name) {
                        self.error_use_instead(
                            decl.span,
                            format!("intrinsic '{}' cannot be redeclared", decl.name),
                            format!("a different name like my_{}", decl.name),
                        );
                    } else if self.interfaces.contains_key(&decl.name) {
                        self.error(decl.span, format!("duplicate shape '{}'", decl.name));
                    } else if self.opaques.contains(&decl.name)
                        || self.marks.contains_key(&decl.name)
                        || self.choices.contains_key(&decl.name)
                        || self.functions.contains_key(&decl.name)
                        || self.global_names.contains(&decl.name)
                    {
                        self.error(decl.span, format!("duplicate type '{}'", decl.name));
                    } else {
                        self.interfaces.insert(
                            decl.name.clone(),
                            InterfaceInfo {
                                span: decl.span,
                                fields: Vec::new(),
                                field_index: HashMap::new(),
                            },
                        );
                    }
                }
                Item::Mark(decl) => {
                    self.register_sum_type_name(&decl.name, decl.span, "mark");
                }
                Item::Choice(decl) => {
                    self.register_sum_type_name(&decl.name, decl.span, "choice");
                }
                Item::Function(decl) => self.collect_function_name(decl),

        }
    }

    pub(crate) fn collect_names(&mut self, program: &Program) {
        self.register_intrinsics();

        for item in &program.items {
            self.collect_item_name(item);
        }

    }

    /// Register a `mark` or `choice` name during `collect_names`. Variant
    /// bodies are resolved later, after `shape` fields are known.
    pub(crate) fn register_sum_type_name(&mut self, name: &str, span: Span, keyword: &str) {
        if is_intrinsic_name(name) {
            self.error_use_instead(
                span,
                format!("intrinsic '{name}' cannot be redeclared"),
                "a different name like my_{name}",
            );
        } else if self.interfaces.contains_key(name)
            || self.marks.contains_key(name)
            || self.choices.contains_key(name)
            || self.opaques.contains(name)
            || self.functions.contains_key(name)
            || self.global_names.contains(name)
        {
            self.error(span, format!("duplicate type '{name}'"));
        } else if keyword == "mark" {
            self.marks.insert(
                name.to_string(),
                MarkInfo {
                    variants: HashMap::new(),
                },
            );
        } else {
            self.choices.insert(
                name.to_string(),
                ChoiceInfo {
                    variants: HashMap::new(),
                },
            );
        }
    }

    /// Register a built-in intrinsic with a fixed signature. Intrinsics are
    /// reserved names; user declarations are rejected in `collect_names`.
    pub(crate) fn register_intrinsic(
        &mut self,
        name: &str,
        params: Vec<(&str, Direction, Ty)>,
        return_type: Ty,
    ) {
        if self.functions.contains_key(name) {
            return; // duplicate declaration was already reported
        }
        let sig_params = params
            .into_iter()
            .map(|(name, direction, ty)| ParamSig {
                name: name.to_string(),
                direction,
                ty,
                variadic: false,
                c_pass: None,
            })
            .collect();
        self.functions.insert(
            name.to_string(),
            FunctionSig {
                span: Span::new(0, 0),
                params: sig_params,
                return_type,
                async_: false,
                external: false,
                io: false,
                allocates: false,
                protect: false,
                unsafe_: false,
                comptime_protect: false,
            },
        );
    }
}
