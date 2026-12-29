use super::*;

pub struct Emitter<'a> {
    pub(crate) program: &'a Program,
    pub(crate) target: LlvmTarget,
    pub(crate) functions: HashMap<String, &'a FunctionDecl>,
    pub(crate) shapes: HashMap<String, Vec<(String, Type)>>,
    pub(crate) shape_defaults: HashMap<String, HashMap<String, Expr>>,
    pub(crate) globals: HashMap<String, &'a GlobalDecl>,
    pub(crate) global_order: Vec<String>,
    pub(crate) global_values: HashMap<String, crate::const_eval::ConstValue>,
    pub(crate) marks: HashMap<String, Vec<(String, usize)>>,
    pub(crate) choices: HashMap<String, ChoiceInfo>,
    pub(crate) choice_order: Vec<String>,
    pub(crate) opaques: HashSet<String>,
    pub(crate) strings: Vec<(String, String)>,
    pub(crate) string_index: HashMap<String, String>,
    pub(crate) counter: usize,
    pub(crate) current: BasicBlock,
    pub(crate) finished: Vec<BasicBlock>,
    pub(crate) scopes: Vec<HashMap<String, Binding>>,
    pub(crate) loops: Vec<(String, String)>,
    pub(crate) loop_guard_bases: Vec<usize>,
    pub(crate) guards: Vec<GuardCleanup>,
    pub(crate) current_return: Ty,
    pub(crate) uses_float_helper: bool,
    pub(crate) uses_math: HashSet<String>,
    pub(crate) uses_read_line: bool,
    pub(crate) uses_file_io: bool,
    pub(crate) uses_sleep_ms: bool,
    pub(crate) clone_definitions: String,
    pub(crate) clone_helpers_emitted: HashSet<String>,
    pub(crate) cmp_declarations: String,
    pub(crate) cmp_definitions: String,
    pub(crate) cmp_helpers_emitted: HashSet<String>,
    pub(crate) provided_symbols: HashSet<String>,
    /// Path printed by runtime traps; `None` leaves it empty.
    pub(crate) source_file: Option<String>,
    /// Whether signed integer arithmetic traps on overflow.
    pub(crate) checked_arithmetic: bool,
    /// Functions that should be defined in this translation unit (multi-file).
    /// If empty, all non-external functions are defined (single-file mode).
    pub(crate) defined: HashSet<String>,
    /// Whether to emit runtime helpers (clone, cmp, slice, etc.). Only true for
    /// the translation unit containing `main` (or first unit in multi-file).
    pub(crate) emit_helpers: bool,
    /// Whether this emitter was explicitly configured for multi-file mode
    /// (even if `defined` is empty).
    pub(crate) is_multi_file: bool,
}


impl<'a> Emitter<'a> {
    pub(crate) fn new(
        program: &'a Program,
        provided_symbols: &HashSet<String>,
        target: LlvmTarget,
    ) -> Result<Self, String> {
        let mut emitter = Self {
            program,
            target,
            functions: HashMap::new(),
            shapes: HashMap::new(),
            shape_defaults: HashMap::new(),
            globals: HashMap::new(),
            global_order: Vec::new(),
            global_values: HashMap::new(),
            marks: HashMap::new(),
            choices: HashMap::new(),
            choice_order: Vec::new(),
            opaques: HashSet::new(),
            strings: Vec::new(),
            string_index: HashMap::new(),
            counter: 0,
            current: BasicBlock::new("entry".to_string()),
            finished: Vec::new(),
            scopes: Vec::new(),
            loops: Vec::new(),
            loop_guard_bases: Vec::new(),
            guards: Vec::new(),
            current_return: Ty::Void,
            uses_float_helper: false,
            uses_math: HashSet::new(),
            uses_read_line: false,
            uses_file_io: false,
            uses_sleep_ms: false,
            clone_definitions: String::new(),
            clone_helpers_emitted: HashSet::new(),
            cmp_declarations: String::new(),
            cmp_definitions: String::new(),
            cmp_helpers_emitted: HashSet::new(),
            provided_symbols: provided_symbols.clone(),
            source_file: None,
            checked_arithmetic: true,
            defined: HashSet::new(),
            emit_helpers: false,
            is_multi_file: false,
        };
        emitter.collect_names();
        {
            let mut evaluator = crate::const_eval::ConstEvaluator::new(program);
            for name in emitter.global_order.clone() {
                if let Some(decl) = emitter.globals.get(&name).copied()
                    && let Ok(value) = evaluator.eval_global(decl)
                {
                    emitter.global_values.insert(name, value);
                }
            }
        }
        emitter.validate()?;
        Ok(emitter)
    }

    pub(crate) fn size_llvm(&self) -> &'static str {
        self.target.size_llvm_ty()
    }
    pub(crate) fn size_ty(&self) -> Ty {
        self.target.size_ty()
    }
    // --------------------------------------------------------------
    // Type and value helpers
    // --------------------------------------------------------------

}

