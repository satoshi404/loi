use super::*;

pub(crate) struct Checker {
    pub(crate) interfaces: HashMap<String, InterfaceInfo>,
    /// Payload-free tag sets declared with `mark`.
    pub(crate) marks: HashMap<String, MarkInfo>,
    /// Tagged unions declared with `choice`.
    pub(crate) choices: HashMap<String, ChoiceInfo>,
    /// Foreign handle names declared with `opaque`.
    pub(crate) opaques: HashSet<String>,
    pub(crate) functions: HashMap<String, FunctionSig>,
    pub(crate) scopes: Vec<HashMap<String, VarInfo>>,
    pub(crate) diagnostics: Vec<Diagnostic>,
    pub(crate) current_return: Ty,
    pub(crate) current_function: String,
    pub(crate) pure_function: bool,
    /// Nesting depth of `unsafe` blocks (and `protect` blocks, which imply an
    /// unsafe context for memory operations). Memory-affecting operations
    /// require this to be > 0.
    pub(crate) unsafe_depth: usize,
    /// Nesting depth of explicit `unsafe { }` blocks only. Unlike
    /// `unsafe_depth`, this is not raised by `protect` or by an allocating
    /// body, so calling an `unsafe flow` really requires an explicit `unsafe`
    /// authorization.
    pub(crate) unsafe_block_depth: usize,
    /// Non-zero inside a `protect flow` / `comptime protect flow` body, which
    /// has the caller's protected region available without a lexical
    /// `protect { }` block.
    pub(crate) protect_grant_depth: usize,
    /// Number of active `unsafe` blocks that were opened outside any `protect`
    /// region. Memory-affecting operations are rejected while this is > 0 and
    /// there is no enclosing `protect`.
    pub(crate) unsafe_without_protect: usize,
    /// Whether control can reach the current point in the current block.
    pub(crate) reachable: bool,
    /// Nesting depth of loops (`while`, `for`, `for in`, `for inout`). Used to
    /// validate that `break` and `continue` only appear inside loops.
    pub(crate) loop_depth: usize,
    /// Control-state snapshots taken at `break`/`continue` sites. A loop merges
    /// these into its fall-through state: a value moved on a path that leaves
    /// the loop early is still moved after the loop. Without this, a `give`
    /// inside an `if` whose branch ends in `break` is silently discarded by
    /// the `if` join.
    pub(crate) loop_exit_states: Vec<Vec<HashMap<String, ControlState>>>,
    /// Active linear-resource guards, innermost last.
    pub(crate) guards: Vec<GuardCleanup>,
    /// Single durable contract for every canonical function. Legacy maps for
    /// consumption, reads, views and allocation are derived through the
    /// compatibility accessors on `FlowSummary`.
    pub(crate) flow_summaries: HashMap<String, FlowSummary>,
    /// Names declared by top-level `let`/`var`, for duplicate diagnostics.
    pub(crate) global_names: HashSet<String>,
    /// Parent region for each lexical block or `protect` region.
    pub(crate) region_parents: Vec<Option<usize>>,
    /// Kind of each region, indexed by region id.
    pub(crate) region_kinds: Vec<RegionKind>,
    /// Where each region started, for escape diagnostics.
    pub(crate) region_origins: Vec<Option<Span>>,
    /// Regions currently active, innermost last.
    pub(crate) region_stack: Vec<usize>,
    /// True while checking the argument expression of `print`, `eprint` or
    /// `panic`. Only the root call may be `fmt::(...)`: it allocates through
    /// the same runtime helper but never escapes there, so it does not require
    /// a caller `protect` region.
    pub(crate) fmt_direct_arg: bool,
}

impl ComparisonEnv for Checker {
    fn shape_fields(&self, name: &str) -> Option<Vec<Ty>> {
        self.interfaces
            .get(name)
            .map(|decl| decl.fields.iter().map(|field| field.ty.clone()).collect())
    }

    fn choice_payloads(&self, name: &str) -> Option<Vec<Ty>> {
        self.choices.get(name).map(|decl| {
            decl.variants
                .values()
                .filter_map(|variant| variant.ty.clone())
                .collect()
        })
    }
}

impl Checker {
    pub(crate) fn new() -> Self {
        Self {
            interfaces: HashMap::new(),
            marks: HashMap::new(),
            choices: HashMap::new(),
            opaques: HashSet::new(),
            functions: HashMap::new(),
            // Index 0 is the global scope; function bodies push on top of it.
            scopes: vec![HashMap::new()],
            diagnostics: Vec::new(),
            current_return: Ty::Void,
            current_function: String::new(),
            pure_function: false,
            unsafe_depth: 0,
            unsafe_block_depth: 0,
            protect_grant_depth: 0,
            unsafe_without_protect: 0,
            reachable: true,
            loop_depth: 0,
            loop_exit_states: Vec::new(),
            guards: Vec::new(),
            flow_summaries: HashMap::new(),
            global_names: HashSet::new(),
            region_parents: Vec::new(),
            region_kinds: Vec::new(),
            region_origins: Vec::new(),
            region_stack: Vec::new(),
            fmt_direct_arg: false,
        }
    }

    pub(crate) fn summary(&self, name: &str) -> Option<&FlowSummary> {
        self.flow_summaries.get(name)
    }

    pub(crate) fn error(&mut self, span: Span, message: impl Into<String>) {
        let message = message.into();
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("here");
        if !self.current_function.is_empty() {
            diagnostic = diagnostic.with_note(format!(
                "while checking function '{}'",
                self.current_function
            ));
        }
        self.diagnostics.push(diagnostic);
    }

    /// Report an error with a "Try this instead" suggestion.
    pub(crate) fn error_with_suggestion(
        &mut self,
        span: Span,
        message: impl Into<String>,
        suggestion: impl Into<String>,
    ) {
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("here");
        diagnostic = diagnostic.with_help(format!("try {}", suggestion.into()));
        self.diagnostics.push(diagnostic);
    }

    /// Report an error with a "Use this instead" suggestion.
    pub(crate) fn error_use_instead(
        &mut self,
        span: Span,
        message: impl Into<String>,
        instead: impl Into<String>,
    ) {
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("here");
        diagnostic = diagnostic.with_help(format!("use {} instead", instead.into()));
        self.diagnostics.push(diagnostic);
    }

    /// Report an error with an "Initialize with" suggestion.
    pub(crate) fn error_initialize_with(
        &mut self,
        span: Span,
        message: impl Into<String>,
        init: impl Into<String>,
    ) {
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("here");
        diagnostic = diagnostic.with_help(format!("initialize with {}", init.into()));
        self.diagnostics.push(diagnostic);
    }

    /// Report an error with a "Cast to" suggestion.
    pub(crate) fn error_cast_to(
        &mut self,
        span: Span,
        message: impl Into<String>,
        cast: impl Into<String>,
    ) {
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("here");
        diagnostic = diagnostic.with_help(format!("cast to {}", cast.into()));
        self.diagnostics.push(diagnostic);
    }

    /// Report an unknown name and suggest the closest declaration when one is
    /// close enough. Message text is unchanged; the suggestion is a help line.
    pub(crate) fn error_unknown(
        &mut self,
        span: Span,
        message: impl Into<String>,
        name: &str,
        namespace: NameSpace,
    ) {
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("here");
        if let Some(suggestion) = self.name_suggestion(name, namespace) {
            diagnostic = diagnostic.with_help(format!("did you mean '{suggestion}'?"));
        }
        self.diagnostics.push(diagnostic);
    }

    /// Suggest only names that could have been meant in this position:
    /// variables for variables, flows for calls and shapes for types. Scopes
    /// are visited innermost first, so a nearby local wins over a global or a
    /// shape with the same spelling.
    pub(crate) fn name_suggestion(&self, name: &str, namespace: NameSpace) -> Option<String> {
        let mut seen = HashSet::new();
        let candidates: Vec<&str> = match namespace {
            NameSpace::Variable => self
                .scopes
                .iter()
                .rev()
                .flat_map(|scope| scope.keys())
                .filter(|candidate| seen.insert(candidate.as_str()))
                .map(String::as_str)
                .collect(),
            NameSpace::Function => self.functions.keys().map(String::as_str).collect(),
            NameSpace::Type => self
                .interfaces
                .keys()
                .chain(self.marks.keys())
                .chain(self.choices.keys())
                .chain(self.opaques.iter())
                .map(String::as_str)
                .collect(),
        };
        crate::diagnostic::suggest_name(name, candidates).map(str::to_string)
    }

    /// Report a use after move and point at the move that killed the value.
    pub(crate) fn error_moved(
        &mut self,
        span: Span,
        message: impl Into<String>,
        root: &str,
        path: &str,
    ) {
        let moved_here = self.moved_span(root, path);
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("used after move");
        if let Some(moved_here) = moved_here {
            diagnostic = diagnostic.with_secondary(moved_here, "moved here");
        }
        self.diagnostics.push(diagnostic);
    }

    pub(crate) fn moved_span(&self, root: &str, path: &str) -> Option<Span> {
        let path = relative_data_path(path);
        self.lookup(root).and_then(|var| {
            var.moved
                .iter()
                .find(|(moved, _)| moved.may_overlap(&path))
                .map(|(_, span)| *span)
        })
    }

    /// Report a write to read-only storage and point at the declaration.
    pub(crate) fn error_readonly(
        &mut self,
        span: Span,
        message: impl Into<String>,
        name: &str,
        label: &str,
    ) {
        let declared = self.lookup(name).map(|var| var.span);
        let mut diagnostic = Diagnostic::from_error(message, span).with_label("cannot write here");
        if let Some(declared) = declared {
            diagnostic = diagnostic.with_secondary(declared, label);
        }
        self.diagnostics.push(diagnostic);
    }
}
