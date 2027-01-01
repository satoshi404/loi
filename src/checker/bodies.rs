use super::*;

impl Checker {
    // ------------------------------------------------------------------
    // Function bodies
    // ------------------------------------------------------------------
    pub(crate) fn check_functions(&mut self, program: &Program) {
        for item in &program.items {
            let Item::Function(decl) = item else {
                continue;
            };
            if self.is_canonical_function(&decl.name, decl.span) {
                self.check_function(decl);
            }
        }
    }

    pub(crate) fn check_function(&mut self, decl: &FunctionDecl) {
        if decl.external {
            return;
        }
        let Some(signature) = self.functions.get(&decl.name).cloned() else {
            return;
        };

        self.current_return = signature.return_type.clone();
        self.current_function = decl.name.clone();
        self.pure_function = decl.pure;
        if decl.pure && (decl.io || decl.allocates) {
            self.error(decl.span, "pure flow cannot be declared io or alloc");
        }
        let prev_unsafe_depth = self.unsafe_depth;
        let prev_unsafe_block_depth = self.unsafe_block_depth;
        let prev_protect_grant_depth = self.protect_grant_depth;
        // A `protect flow` body can use the caller's protected region without
        // opening a lexical `protect { }` block. `comptime protect flow` has
        // the same authorization during compile-time evaluation.
        if decl.protect || decl.comptime_protect {
            self.protect_grant_depth += 1;
        }
        // An `unsafe flow` body is authorized for the unsafe operations it
        // declares; that grant is independent from `protect`.
        if decl.unsafe_ {
            self.unsafe_block_depth += 1;
        }
        // An allocating flow runs in its caller's arena, so its body is an
        // implicit unsafe (memory-affecting) context. This includes both flows
        // declared with `alloc flow` and flows that allocate directly.
        let function_allocates = signature.allocates
            || self
                .flow_summaries
                .get(&decl.name)
                .map(|summary| summary.allocations || summary.unguarded_allocations)
                .unwrap_or(false);
        if decl.async_ && function_allocates {
            self.error(
                decl.span,
                "async flow cannot allocate because the caller arena is not thread-safe yet",
            );
        }
        if function_allocates {
            self.unsafe_depth += 1;
        }
        self.scopes.push(HashMap::new());
        let body_region = self.begin_region(RegionKind::Block, Some(decl.span));

        for (param, signature) in decl.params.iter().zip(signature.params.iter()) {
            let info = VarInfo {
                ty: signature.ty.clone(),
                mutable: signature.direction != Direction::In,
                initialized: signature.direction != Direction::Out,
                direction: Some(signature.direction),
                span: param.span,
                moved: HashMap::new(),
                home_region: None,
                taints: Vec::new(),
                views: Vec::new(),
                is_global: false,
            };
            self.scopes
                .last_mut()
                .expect("function scope")
                .entry(param.name.clone())
                .or_insert(info);
        }

        self.reachable = true;
        self.check_statements(&decl.body.statements);
        if self.reachable && !matches!(signature.return_type, Ty::Void | Ty::Never | Ty::Error) {
            self.error(
                decl.span,
                format!(
                    "function '{}' must return a value of type {} on all paths",
                    decl.name, signature.return_type
                ),
            );
        }

        self.end_region(body_region);
        self.scopes.pop();
        self.reachable = true;
        self.unsafe_depth = prev_unsafe_depth;
        self.unsafe_block_depth = prev_unsafe_block_depth;
        self.protect_grant_depth = prev_protect_grant_depth;
        self.current_return = Ty::Void;
        self.current_function.clear();
        self.pure_function = false;
        self.guards.clear();
    }
}
