//! Opt-in LLVM IR backend for the scalar and slice subset of Loi.
//!
//! This is deliberately separate from `ir.rs`, whose textual output is an
//! early draft and not valid LLVM IR. The emitter works from the checked,
//! monomorphized AST and produces textual IR with opaque pointers so it can be
//! compiled directly by `clang -x ir`. C11 is the active backend and reference;
//! LLVM evolution is paused until C11 is complete.
//!
//! TODO(backend): after C11 is complete, bring LLVM to parity (generic choices,
//! user variadics, callbacks with slices and first-class arrays). Unsupported
//! features are rejected with a diagnostic, never lowered incorrectly.
//!
//! Slices use the C ABI layout `{ ptr, size_t }` (`void* data`, `size_t len`) and
//! the same runtime contract as the C11 backend: a bump arena whose offset is
//! saved and restored by `protect`, checked indexing and byte-wise printing.

use std::collections::{HashMap, HashSet};
use std::path::Path;

use crate::ast::{self, *};
use crate::types::{self, CallbackSig, Ty};

/// Target for LLVM IR emission / linking.
///
/// Derived from the central `attributes::Target`. `Native` means "the host this
/// compiler is running on" (no explicit triple in emitted IR); other variants
/// carry the requested target.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LlvmTarget {
    Native,
    /// A resolved non-host target (wasm32 or a cross-compilation triple).
    Target(crate::attributes::Target),
}

impl LlvmTarget {
    pub fn from_target(target: &crate::attributes::Target) -> Self {
        let host = crate::attributes::Target::host();
        // Treat an explicit host-equivalent triple as Native so IR stays clean,
        // but keep real cross targets (including different env/os/arch) distinct.
        if target.os == host.os
            && target.arch == host.arch
            && target.target_env == host.target_env
            && target.pointer_width == host.pointer_width
        {
            // If the user explicitly asked for wasm32, it's not native.
            if target.is_wasm32() {
                return Self::Target(target.clone());
            }
            return Self::Native;
        }
        if target.is_wasm32() {
            return Self::Target(target.clone());
        }
        // For now native codegen path is used for host; cross targets are
        // represented explicitly.
        Self::Target(target.clone())
    }

    pub fn is_wasm32(&self) -> bool {
        matches!(self, Self::Target(t) if t.is_wasm32())
    }

    pub fn is_windows(&self) -> bool {
        match self {
            Self::Native => cfg!(target_os = "windows"),
            Self::Target(t) => t.os == "windows",
        }
    }

    fn pointer_width(&self) -> u32 {
        match self {
            Self::Native => {
                if cfg!(target_pointer_width = "32") {
                    32
                } else {
                    64
                }
            }
            Self::Target(t) => t.pointer_width,
        }
    }

    pub fn size_llvm_ty(&self) -> &'static str {
        if self.pointer_width() == 32 {
            "i32"
        } else {
            "i64"
        }
    }
    pub fn size_ty(&self) -> Ty {
        if self.pointer_width() == 32 {
            Ty::U32
        } else {
            Ty::U64
        }
    }
    pub fn size_bits(&self) -> u32 {
        self.pointer_width()
    }
    pub fn long_llvm_ty(&self) -> &'static str {
        // C `long` is 32-bit on Windows (LLP64), even on x86_64.
        if self.is_windows() {
            "i32"
        } else if self.pointer_width() == 32 {
            "i32"
        } else {
            "i64"
        }
    }
    pub fn ptr_int_llvm_ty(&self) -> &'static str {
        self.size_llvm_ty()
    }
    pub fn triple(&self) -> Option<String> {
        match self {
            Self::Native => None,
            Self::Target(t) => t.llvm_triple().map(|s| s.to_string()).or_else(|| {
                if t.is_wasm32() {
                    Some("wasm32-unknown-wasi".to_string())
                } else {
                    None
                }
            }),
        }
    }
    pub fn datalayout(&self) -> Option<&'static str> {
        match self {
            Self::Native => None,
            Self::Target(t) => t.llvm_datalayout(),
        }
    }
    pub fn arch(&self) -> crate::abi::Arch {
        match self {
            Self::Native => crate::abi::native_arch().unwrap_or(crate::abi::Arch::X86_64),
            Self::Target(t) => t.abi_arch().unwrap_or(crate::abi::Arch::X86_64),
        }
    }
    pub fn is_native(&self) -> bool {
        matches!(self, Self::Native)
    }
}

/// Generate textual LLVM IR for a checked program.
///
/// Returns a human-readable error when the program uses a feature outside the
/// scalar subset. The caller reports it with the source path and a normal
/// frontend-style diagnostic prefix.
pub fn generate_llvm_ir(program: &Program) -> Result<String, String> {
    generate_llvm_ir_with(program, &HashSet::new(), None, true)
}

/// Generate LLVM IR and name the compiled source file in runtime traps.
///
/// The emitted helpers print `error: ...` followed by `--> file:line:column`
/// so a trap from a built program identifies the Loi source, matching the C11
/// backend. ANSI colors stay disabled here: the IR has no way to enable
/// virtual-terminal processing on Windows consoles.
pub fn generate_llvm_ir_with_source(
    program: &Program,
    provided_symbols: &HashSet<String>,
    source_file: Option<&str>,
    checked_arithmetic: bool,
) -> Result<String, String> {
    generate_llvm_ir_with_source_target(
        program,
        provided_symbols,
        source_file,
        checked_arithmetic,
        LlvmTarget::Native,
    )
}

pub fn generate_llvm_ir_with_source_target(
    program: &Program,
    provided_symbols: &HashSet<String>,
    source_file: Option<&str>,
    checked_arithmetic: bool,
    target: LlvmTarget,
) -> Result<String, String> {
    generate_llvm_ir_with_subset(
        program,
        provided_symbols,
        None,
        source_file,
        checked_arithmetic,
        target,
    )
}

/// Generate LLVM IR while treating helper symbols implemented by linked C
/// sources as externally provided. This prevents duplicate definitions when a
/// program passes explicit `--c-source` shims that overlap the LLVM helpers.
pub fn generate_llvm_ir_with(
    program: &Program,
    provided_symbols: &HashSet<String>,
    source_file: Option<&str>,
    checked_arithmetic: bool,
) -> Result<String, String> {
    generate_llvm_ir_with_subset(
        program,
        provided_symbols,
        None,
        source_file,
        checked_arithmetic,
        LlvmTarget::Native,
    )
}

/// Generate LLVM IR for a subset of functions (multi-file builds).
///
/// `defined` contains the names of functions that should be defined in this
/// translation unit. Other functions are emitted as external declarations.
/// Runtime helpers and clone/comparison helpers are only emitted when
/// `emit_helpers` is true (typically for the translation unit containing `main`).
pub fn generate_llvm_ir_with_subset(
    program: &Program,
    provided_symbols: &HashSet<String>,
    defined: Option<&HashSet<String>>,
    source_file: Option<&str>,
    checked_arithmetic: bool,
    target: LlvmTarget,
) -> Result<String, String> {
    let expanded = crate::expand::expand_program(program).map_err(|errors| {
        let error = &errors[0];
        format!(
            "{}:{}: {}",
            error.span.line, error.span.column, error.message
        )
    })?;
    let expanded = crate::attributes::filter_program(&expanded, crate::attributes::active_cfg());
    let mut expanded = expanded;
    expanded.items.retain(|item| {
        !matches!(item, ast::Item::Function(decl) if decl.comptime && crate::expand::is_code_template(decl))
    });
    let (mut owned, errors) = crate::monomorphize::monomorphize(&expanded);
    if let Some(error) = errors.first() {
        return Err(format!(
            "{}:{}: {}",
            error.span.line, error.span.column, error.message
        ));
    }
    crate::optimize::optimize_program(&mut owned);
    let mut emitter = Emitter::new(&owned, provided_symbols, target)?;
    if let Some(def) = defined {
        emitter.defined = def.clone();
        emitter.is_multi_file = true;
    }
    // Compute emit_helpers after is_multi_file is set.
    // Single-file mode (not is_multi_file): always emit helpers.
    // Multi-file mode: only emit helpers if this unit defines "main".
    emitter.emit_helpers = !emitter.is_multi_file || emitter.defined.contains("main");
    emitter.source_file = source_file.map(str::to_string);
    emitter.checked_arithmetic = checked_arithmetic;
    emitter.emit_module()
}

/// Detect which built-in helper symbols are defined by user-supplied C shims.
/// Grouped helpers are emitted as one object, so one detected symbol suppresses
/// the whole group and the extern declarations are left in the IR for the shim.
pub fn helper_symbols_in_c_sources(sources: &[impl AsRef<Path>]) -> HashSet<String> {
    let texts = sources
        .iter()
        .filter_map(|source| std::fs::read_to_string(source.as_ref()).ok())
        .collect::<Vec<_>>();
    ALL_HELPER_SYMBOLS
        .iter()
        .filter(|symbol| {
            texts
                .iter()
                .any(|text| text.contains(&format!("{symbol}(")))
        })
        .map(|symbol| (*symbol).to_string())
        .collect()
}

/// Escape a Rust string for use inside an LLVM string constant.
fn ir_string_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for byte in text.bytes() {
        match byte {
            b'\\' => out.push_str("\\\\"),
            b'"' => out.push_str("\\\""),
            0x20..=0x7e => out.push(byte as char),
            other => out.push_str(&format!("\\{:02X}", other)),
        }
    }
    out
}

/// A basic block under construction.
struct BasicBlock {
    label: String,
    lines: Vec<String>,
    terminator: Option<String>,
}

impl BasicBlock {
    fn new(label: String) -> Self {
        Self {
            label,
            lines: Vec::new(),
            terminator: None,
        }
    }

    fn line(&mut self, text: impl Into<String>) {
        if self.terminator.is_none() {
            self.lines.push(text.into());
        }
    }

    fn terminate(&mut self, text: impl Into<String>) {
        if self.terminator.is_none() {
            self.terminator = Some(text.into());
        }
    }

    fn finish(self, out: &mut String) {
        out.push_str(&format!("{}:\n", self.label));
        for line in self.lines {
            out.push_str(&format!("  {line}\n"));
        }
        if let Some(terminator) = self.terminator {
            out.push_str(&format!("  {terminator}\n"));
        }
        out.push('\n');
    }
}

#[derive(Clone)]
struct Binding {
    value: String,
    ty: Ty,
}

#[derive(Clone)]
struct GuardCleanup {
    name: String,
    release: String,
    span: Span,
}

#[derive(Clone)]
struct ChoiceVariantInfo {
    name: String,
    /// `None` for a payload-free variant such as `Nil`.
    ty: Option<Type>,
    index: usize,
}

#[derive(Clone)]
struct ChoiceInfo {
    variants: Vec<ChoiceVariantInfo>,
}

/// The integer array backing a choice payload. LLVM has no union type, so a
/// choice is `{ i32 tag, [N x iW] payload }`; `N` and `W` come from the largest
/// payload and keep the struct size/alignment equal to the C11 union layout.
struct ChoiceLayout {
    backing: String,
    element: String,
    words: i64,
}

/// How an extern parameter or return value crosses the C ABI.
#[derive(Clone)]
enum ExternValueAbi {
    /// The natural LLVM type is already ABI-correct.
    Plain(String),
    /// A scalar-only record that C passes in registers (or indirectly).
    Aggregate {
        /// Natural LLVM type of the record (`%loi_t_X`).
        llvm: String,
        abi: crate::abi::AggregateAbi,
    },
}

struct ExternAbi {
    ret: ExternValueAbi,
    params: Vec<ExternValueAbi>,
}

struct Emitter<'a> {
    program: &'a Program,
    target: LlvmTarget,
    functions: HashMap<String, &'a FunctionDecl>,
    shapes: HashMap<String, Vec<(String, Type)>>,
    shape_defaults: HashMap<String, HashMap<String, Expr>>,
    globals: HashMap<String, &'a GlobalDecl>,
    global_order: Vec<String>,
    global_values: HashMap<String, crate::const_eval::ConstValue>,
    marks: HashMap<String, Vec<(String, usize)>>,
    choices: HashMap<String, ChoiceInfo>,
    choice_order: Vec<String>,
    opaques: HashSet<String>,
    strings: Vec<(String, String)>,
    string_index: HashMap<String, String>,
    counter: usize,
    current: BasicBlock,
    finished: Vec<BasicBlock>,
    scopes: Vec<HashMap<String, Binding>>,
    loops: Vec<(String, String)>,
    loop_guard_bases: Vec<usize>,
    guards: Vec<GuardCleanup>,
    current_return: Ty,
    uses_float_helper: bool,
    uses_math: HashSet<String>,
    uses_read_line: bool,
    uses_file_io: bool,
    uses_sleep_ms: bool,
    clone_definitions: String,
    clone_helpers_emitted: HashSet<String>,
    cmp_declarations: String,
    cmp_definitions: String,
    cmp_helpers_emitted: HashSet<String>,
    provided_symbols: HashSet<String>,
    /// Path printed by runtime traps; `None` leaves it empty.
    source_file: Option<String>,
    /// Whether signed integer arithmetic traps on overflow.
    checked_arithmetic: bool,
    /// Functions that should be defined in this translation unit (multi-file).
    /// If empty, all non-external functions are defined (single-file mode).
    defined: HashSet<String>,
    /// Whether to emit runtime helpers (clone, cmp, slice, etc.). Only true for
    /// the translation unit containing `main` (or first unit in multi-file).
    emit_helpers: bool,
    /// Whether this emitter was explicitly configured for multi-file mode
    /// (even if `defined` is empty).
    is_multi_file: bool,
}

impl<'a> Emitter<'a> {
    fn new(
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

    fn size_llvm(&self) -> &'static str {
        self.target.size_llvm_ty()
    }
    fn size_ty(&self) -> Ty {
        self.target.size_ty()
    }
    // --------------------------------------------------------------
    // Collection and validation
    // --------------------------------------------------------------

    fn collect_names(&mut self) {
        for item in &self.program.items {
            match item {
                Item::Function(decl) => {
                    self.functions.insert(decl.name.clone(), decl);
                }
                Item::Interface(decl) => {
                    self.shapes.insert(
                        decl.name.clone(),
                        decl.fields
                            .iter()
                            .map(|field| (field.name.clone(), field.ty.clone()))
                            .collect(),
                    );
                    let defaults = decl
                        .fields
                        .iter()
                        .filter_map(|field| {
                            field
                                .default
                                .clone()
                                .map(|default| (field.name.clone(), default))
                        })
                        .collect();
                    self.shape_defaults.insert(decl.name.clone(), defaults);
                }
                Item::Global(decl) => {
                    self.globals.insert(decl.name.clone(), decl);
                    self.global_order.push(decl.name.clone());
                }
                Item::Mark(decl) => {
                    self.marks.insert(
                        decl.name.clone(),
                        decl.variants
                            .iter()
                            .enumerate()
                            .map(|(index, variant)| (variant.name.clone(), index))
                            .collect(),
                    );
                }
                Item::Choice(decl) => {
                    let variants = decl
                        .variants
                        .iter()
                        .enumerate()
                        .map(|(index, variant)| ChoiceVariantInfo {
                            name: variant.name.clone(),
                            ty: variant.ty.clone(),
                            index,
                        })
                        .collect();
                    self.choice_order.push(decl.name.clone());
                    self.choices
                        .insert(decl.name.clone(), ChoiceInfo { variants });
                }
                Item::Opaque(decl) => {
                    self.opaques.insert(decl.name.clone());
                }
                _ => {}
            }
        }
    }

    fn validate(&self) -> Result<(), String> {
        for item in &self.program.items {
            match item {
                Item::Import(_) => {}
                Item::Interface(decl) => {
                    for field in &decl.fields {
                        self.validate_type(&field.ty)?;
                    }
                }
                Item::Mark(_) => {}
                Item::Choice(decl) => {
                    self.validate_choice(&decl.name)?;
                }
                Item::Opaque(_) => {}
                Item::Global(decl) => {
                    if let Some(ty) = &decl.ty {
                        self.validate_type(ty)?;
                    }
                }
                Item::Function(decl) => {
                    for param in &decl.params {
                        self.validate_type(&param.ty)?;
                    }
                    if let Some(ty) = &decl.return_type {
                        self.validate_type(ty)?;
                    }
                    if !decl.external {
                        self.validate_block(&decl.body)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn validate_type(&self, ty: &Type) -> Result<(), String> {
        match ty {
            Type::Never(_) => Ok(()),
            Type::Array(array) => {
                self.validate_type(&array.element)?;
                Ok(())
            }
            Type::Named(name, _) => {
                if name == "void" || name == "cstr" || Ty::from_name(name).is_some() {
                    Ok(())
                } else if name == "callback" {
                    self.validate_callback_signature(&CallbackSig::fixed())
                } else if self.shapes.contains_key(name)
                    || self.marks.contains_key(name)
                    || self.choices.contains_key(name)
                    || self.opaques.contains(name)
                {
                    Ok(())
                } else {
                    Err("LLVM backend does not support shape types".to_string())
                }
            }
            Type::Slice(element, _) => {
                self.validate_slice_element(element)?;
                Ok(())
            }
            Type::Generic(name, args, _) if name == "ptr" => {
                if args.len() != 1 {
                    return Err(
                        "LLVM backend: 'ptr' requires exactly one type argument".to_string()
                    );
                }
                self.validate_type(&args[0])
            }
            Type::Generic(_, _, _) => {
                Err("LLVM backend does not support unresolved generic declarations".to_string())
            }
            Type::Callback { params, result, .. } => {
                let sig = self.callback_sig(params, result.as_deref())?;
                self.validate_callback_signature(&sig)
            }
        }
    }

    /// A choice payload must have a fixed byte layout, matching the checker's
    /// restriction to scalars, marks and slice-free shapes. The value is stored
    /// in an integer backing array, so every payload also needs an LLVM type.
    fn validate_choice(&self, name: &str) -> Result<(), String> {
        let info = self
            .choices
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{name}'"))?;
        for variant in &info.variants {
            let Some(payload) = &variant.ty else {
                continue;
            };
            let ty = self.ast_type(payload)?;
            self.llvm_type(&ty)?;
            self.value_layout(&ty, &mut Vec::new())?;
        }
        Ok(())
    }

    /// Callback values use the opaque-pointer ABI, but their signature must be
    /// expressible with LLVM scalar types. Composites, slices, `cstr` and nested
    /// callbacks still need an agreed C/LLVM ABI and stay on the C11 path.
    fn validate_callback_signature(&self, sig: &CallbackSig) -> Result<(), String> {
        for ty in &sig.params {
            if ty == &Ty::Void || !self.is_llvm_callback_type(ty) {
                return Err(format!(
                    "LLVM backend does not support callback signature '{}': parameter type '{}'",
                    sig.display(),
                    ty
                ));
            }
        }
        if *sig.result != Ty::Void && !self.is_llvm_callback_type(&sig.result) {
            return Err(format!(
                "LLVM backend does not support callback signature '{}': result type '{}'",
                sig.display(),
                sig.result
            ));
        }
        Ok(())
    }

    /// Whether a type can be carried in a callback signature. This is broader
    /// than the scalar subset: slices, `cstr`, opaque handles, marks, choices,
    /// shapes and nested callbacks all have an LLVM representation and follow
    /// the same C ABI as the corresponding Loi flow.
    fn is_llvm_callback_type(&self, ty: &Ty) -> bool {
        !matches!(ty, Ty::Void | Ty::Never | Ty::Error) && self.llvm_type(ty).is_ok()
    }

    fn is_scalar_llvm_type(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::I8
                | Ty::U8
                | Ty::I16
                | Ty::U16
                | Ty::I32
                | Ty::U32
                | Ty::I64
                | Ty::U64
                | Ty::Bool
                | Ty::F32
                | Ty::F64
                | Ty::IntLiteral
                | Ty::FloatLiteral
                | Ty::Mark(_)
                | Ty::Opaque(_)
                | Ty::Ptr(_)
        )
    }

    /// Convert a syntactic callback signature into its semantic type.
    fn callback_sig(&self, params: &[Type], result: Option<&Type>) -> Result<CallbackSig, String> {
        let params = params
            .iter()
            .map(|param| self.ast_type(param))
            .collect::<Result<Vec<_>, _>>()?;
        let result = match result {
            Some(ty) => self.ast_type(ty)?,
            None => Ty::Void,
        };
        Ok(CallbackSig {
            params,
            result: Box::new(result),
        })
    }

    /// Resolve `callback(flow)` to the flow's C-compatible signature. The flow
    /// itself must be a local flow with input-only parameters; the C11 backend
    /// passes its symbol directly, and the LLVM backend does the same.
    fn callback_target(&self, args: &[CallArg]) -> Result<(&'a FunctionDecl, CallbackSig), String> {
        let [arg] = args else {
            return Err("LLVM backend: 'callback' requires exactly one flow argument".to_string());
        };
        let ExprKind::Ident(flow) = &arg.value.kind else {
            return Err("LLVM backend: 'callback' requires a named flow".to_string());
        };
        let decl = *self
            .functions
            .get(flow)
            .ok_or_else(|| format!("LLVM backend could not resolve flow '{flow}'"))?;
        if decl.external {
            return Err("LLVM backend: 'callback' requires a non-extern flow".to_string());
        }
        if decl
            .params
            .iter()
            .any(|param| param.direction != Direction::In)
        {
            return Err(
                "LLVM backend: 'callback' requires a flow with input parameters only".to_string(),
            );
        }
        let param_types = decl
            .params
            .iter()
            .map(|param| param.ty.clone())
            .collect::<Vec<_>>();
        let sig = self.callback_sig(&param_types, decl.return_type.as_ref())?;
        self.validate_callback_signature(&sig)?;
        Ok((decl, sig))
    }

    /// Slice elements need a fixed byte size and must be copied bit-for-bit.
    /// Scalars and shapes made only of scalars satisfy both: their LLVM struct
    /// layout matches C11 and `clone` is just a value copy. Nested slices and
    /// shapes with owned fields still need an agreed deep-copy ABI, so they
    /// stay on the C11 path.
    fn validate_slice_element(&self, element: &Type) -> Result<(), String> {
        match element {
            Type::Never(_) => Err("LLVM backend does not support never slice elements".to_string()),
            Type::Named(name, _) if name == "void" => {
                Err("LLVM backend does not support void slice elements".to_string())
            }
            Type::Named(name, _) if name == "callback" => {
                self.validate_callback_signature(&CallbackSig::fixed())
            }
            Type::Named(name, _) if Ty::from_name(name).is_some() => Ok(()),
            Type::Named(name, _) if self.shapes.contains_key(name) => {
                self.validate_copy_shape(name, &mut Vec::new())
            }
            Type::Named(name, _) if self.choices.contains_key(name) => self.validate_choice(name),
            Type::Named(_, _) => self.validate_type(element),
            Type::Slice(_, _) => self.validate_type(element),
            Type::Array(array) => self.validate_type(&array.element),
            Type::Generic(name, _, _) if name == "ptr" => self.validate_type(element),
            Type::Generic(_, _, _) => {
                Err("LLVM backend does not support unresolved generic declarations".to_string())
            }
            Type::Callback { params, result, .. } => {
                let sig = self.callback_sig(params, result.as_deref())?;
                self.validate_callback_signature(&sig)
            }
        }
    }

    /// Shapes with fixed-layout scalar, choice, nested-shape or slice fields can
    /// be stored in an LLVM slice. Slices are deep-copied by the generated clone
    /// helper; callbacks, opaque handles and recursive shapes stay on the C11
    /// path because they have no agreed value-copy ABI.
    fn validate_copy_shape(&self, name: &str, seen: &mut Vec<String>) -> Result<(), String> {
        if seen.iter().any(|entry| entry == name) {
            return Err(format!(
                "LLVM backend cannot size recursive shape '{name}' for a slice"
            ));
        }
        seen.push(name.to_string());
        let fields = self
            .shapes
            .get(name)
            .cloned()
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        for (field, field_type) in fields {
            let ty = self.ast_type(&field_type)?;
            if Self::is_scalar_llvm_type(&ty) || matches!(ty, Ty::Slice(_)) {
                continue;
            }
            if let Ty::Named(nested) = &ty
                && self.shapes.contains_key(nested)
            {
                self.validate_copy_shape(nested, seen)?;
                continue;
            }
            if let Ty::Choice(choice) = &ty
                && self.choices.contains_key(choice)
            {
                self.validate_choice(choice)?;
                continue;
            }
            seen.clear();
            return Err(format!(
                "LLVM backend does not support shape slice elements with field '{field}' of type '{ty}'"
            ));
        }
        seen.pop();
        Ok(())
    }

    fn validate_block(&self, block: &ast::Block) -> Result<(), String> {
        for statement in &block.statements {
            self.validate_stmt(statement)?;
        }
        Ok(())
    }

    fn validate_stmt(&self, statement: &Stmt) -> Result<(), String> {
        match &statement.kind {
            StmtKind::Let { ty, value, .. } => {
                if let Some(ty) = ty {
                    self.validate_type(ty)?;
                }
                match value {
                    Some(value) => self.validate_expr(value)?,
                    None => {
                        if ty.is_none() {
                            return Err(
                                "LLVM backend requires a type for every uninitialized binding"
                                    .to_string(),
                            );
                        }
                    }
                }
            }
            StmtKind::Assign { target, value, .. } => {
                self.validate_expr(target)?;
                self.validate_expr(value)?;
                let is_deref = matches!(
                    &target.kind,
                    ExprKind::Call { callee, .. }
                        if matches!(&callee.kind, ExprKind::Ident(name) if name == "deref")
                );
                if !is_deref
                    && !matches!(
                        target.kind,
                        ExprKind::Ident(_) | ExprKind::Index { .. } | ExprKind::Member { .. }
                    )
                {
                    return Err(
                        "LLVM backend only supports assignment to a binding, slice element or shape field"
                            .to_string(),
                    );
                }
            }
            StmtKind::Expr(expr) | StmtKind::Return(Some(expr)) => self.validate_expr(expr)?,
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                self.validate_expr(condition)?;
                self.validate_block(then_block)?;
                match else_branch {
                    Some(ElseBranch::Block(block)) => self.validate_block(block)?,
                    Some(ElseBranch::If(statement)) => self.validate_stmt(statement)?,
                    None => {}
                }
            }
            StmtKind::While { condition, body } => {
                self.validate_expr(condition)?;
                self.validate_block(body)?;
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                self.validate_expr(start)?;
                self.validate_expr(end)?;
                self.validate_block(body)?;
            }
            StmtKind::Protect(block) => self.validate_block(block)?,
            StmtKind::Region(block) => self.validate_block(block)?,
            StmtKind::Unsafe(block) => self.validate_block(block)?,
            StmtKind::Guard {
                ty, value, body, ..
            } => {
                if let Some(ty) = ty {
                    self.validate_type(ty)?;
                }
                self.validate_expr(value)?;
                self.validate_block(body)?;
            }
            StmtKind::ForEach { iterable, body, .. } => {
                self.validate_expr(iterable)?;
                self.validate_block(body)?;
            }
            StmtKind::Return(None) | StmtKind::Continue | StmtKind::Break => {}
            StmtKind::Splice(_) => {
                return Err("splice must be expanded before LLVM validation".to_string());
            }
        }
        Ok(())
    }

    /// Recognize `Choice.Variant(value)` before the ordinary call rules: its
    /// callee is a member expression, not an identifier naming a flow.
    fn choice_constructor<'expr>(
        &self,
        expr: &'expr Expr,
    ) -> Option<(&'expr str, &'expr str, &'expr Expr)> {
        let ExprKind::Call { callee, args, .. } = &expr.kind else {
            return None;
        };
        let [arg] = args.as_slice() else {
            return None;
        };
        let ExprKind::Member { base, field } = &callee.kind else {
            return None;
        };
        let ExprKind::Ident(name) = &base.kind else {
            return None;
        };
        let info = self.choices.get(name)?;
        if info.variants.iter().any(|variant| variant.name == *field) {
            Some((name, field, &arg.value))
        } else {
            None
        }
    }

    fn choice_variant_reference<'expr>(
        &self,
        expr: &'expr Expr,
    ) -> Option<(&'expr str, &'expr str, usize)> {
        let ExprKind::Member { base, field } = &expr.kind else {
            return None;
        };
        let ExprKind::Ident(name) = &base.kind else {
            return None;
        };
        let info = self.choices.get(name)?;
        info.variants
            .iter()
            .find(|variant| variant.name == *field)
            .map(|variant| (name.as_str(), field.as_str(), variant.index))
    }

    fn validate_expr(&self, expr: &Expr) -> Result<(), String> {
        match &expr.kind {
            ExprKind::GenericType { .. } => {}
            ExprKind::String(_)
            | ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_) => {}
            ExprKind::Ident(_) => {}
            ExprKind::Unary { operand, .. } => self.validate_expr(operand)?,
            ExprKind::Binary { left, right, .. } => {
                self.validate_expr(left)?;
                self.validate_expr(right)?;
            }
            ExprKind::Cast { expr, ty } => {
                self.validate_expr(expr)?;
                self.validate_type(ty)?;
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
                ..
            } => {
                let type_arg_intrinsic = matches!(
                    &callee.kind,
                    ExprKind::Ident(name) if name == "ptr_null" || name == "zeroed"
                );
                if !type_args.is_empty() && !type_arg_intrinsic {
                    return Err(
                        "LLVM backend does not support unresolved generic declarations".to_string(),
                    );
                }
                if type_arg_intrinsic {
                    if type_args.len() != 1 {
                        return Err(
                            "LLVM backend: type-argument intrinsic requires exactly one type argument"
                                .to_string(),
                        );
                    }
                    self.validate_type(&type_args[0])?;
                }
                if let Some((_, _, value)) = self.choice_constructor(expr) {
                    self.validate_expr(value)?;
                    return Ok(());
                }
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err(
                        "LLVM backend does not support indirect calls or function values"
                            .to_string(),
                    );
                };
                if name == "callback" {
                    self.callback_target(args)?;
                } else if !SUPPORTED_INTRINSICS.contains(&name.as_str())
                    && !self.functions.contains_key(name)
                {
                    return Err(format!("LLVM backend does not support intrinsic '{name}'"));
                }
                for arg in args {
                    self.validate_expr(&arg.value)?;
                }
            }
            ExprKind::Move(inner) | ExprKind::Copy(inner) => self.validate_expr(inner)?,
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                if let Some(element_type) = element_type {
                    self.validate_slice_element(element_type)?;
                }
                for element in elements {
                    self.validate_expr(element)?;
                }
            }
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                let shape_fields = self
                    .shapes
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                for init in fields {
                    if !shape_fields.iter().any(|(field, _)| field == &init.name) {
                        return Err(format!(
                            "LLVM backend: shape '{name}' has no field '{}'",
                            init.name
                        ));
                    }
                    self.validate_expr(&init.value)?;
                }
            }
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                if !matches!(target.kind, ExprKind::Ident(_)) {
                    return Err("LLVM backend: 'alloc' requires a binding".to_string());
                }
                self.validate_slice_element(element_type)?;
                self.validate_expr(count)?;
            }
            ExprKind::Member { base, .. } => {
                // `Mark.Variant` and `Choice.Variant` are constants, not field
                // accesses. The latter is only valid as the right side of `is`.
                if let ExprKind::Ident(name) = &base.kind
                    && (self.marks.contains_key(name) || self.choices.contains_key(name))
                {
                    return Ok(());
                }
                // Field existence is checked during emission, where bindings
                // and their resolved shape types are in scope.
                self.validate_expr(base)?;
            }
            ExprKind::Index { base, index } => {
                self.validate_expr(base)?;
                self.validate_expr(index)?;
            }
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => self.validate_expr(value)?,
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.validate_expr(element)?;
                    }
                }
            },
            ExprKind::Comptime(inner) => self.validate_expr(inner)?,
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                return Err("quote/unquote must be expanded before LLVM validation".to_string());
            }
        }
        Ok(())
    }

    // --------------------------------------------------------------
    // Module emission
    // --------------------------------------------------------------

    /// Emit shape and choice aggregate types in dependency order. LLVM requires
    /// a named struct to be declared before it appears in another definition;
    /// the C11 backend has the same ordering rule for its generated structs.
    fn emit_type_definitions(&self) -> Result<String, String> {
        let mut order = Vec::new();
        let mut done = HashSet::new();
        for item in &self.program.items {
            match item {
                Item::Interface(decl) => {
                    self.collect_type_order(false, &decl.name, &mut done, &mut order)?
                }
                Item::Choice(decl) => {
                    self.collect_type_order(true, &decl.name, &mut done, &mut order)?
                }
                _ => {}
            }
        }
        let mut out = String::new();
        for (is_choice, name) in order {
            if is_choice {
                let layout = self.choice_layout(&name)?;
                out.push_str(&format!(
                    "{} = type {{ i32, {} }}\n",
                    llvm_type_name(&name),
                    layout.backing
                ));
            } else {
                let decl = self
                    .program
                    .items
                    .iter()
                    .find_map(|item| match item {
                        Item::Interface(decl) if decl.name == name => Some(decl),
                        _ => None,
                    })
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                let packed = decl
                    .with_attrs
                    .as_ref()
                    .and_then(|attrs| attrs.bool_attr("packed"))
                    == Some(true);
                let mut fields = Vec::new();
                for field in &decl.fields {
                    let ty = self.ast_type(&field.ty)?;
                    fields.push(self.llvm_type(&ty)?);
                }
                // `with { align: N }` raises the type's alignment (and rounds
                // its size up) like C's `__attribute__((aligned(N)))`. LLVM
                // has no type-level alignment attribute, so a zero-length
                // strongly-aligned array plus explicit trailing padding
                // reproduces the C layout for nested values and slices.
                let (natural_size, natural_align) = self.natural_shape_layout(&name, packed)?;
                let declared_align = decl
                    .with_attrs
                    .as_ref()
                    .and_then(|attrs| attrs.int_attr("align"));
                let target_align = natural_align.max(declared_align.unwrap_or(0));
                let target_size = Self::align_up(natural_size, target_align);
                if target_align > natural_align {
                    fields.push(Self::zero_aligned_type(target_align));
                }
                if target_size > natural_size {
                    fields.push(format!("[{} x i8]", target_size - natural_size));
                }
                // `with { packed: true }` removes inter-field padding. LLVM
                // spells a packed struct with angle brackets; GEP, load and
                // store already work on the resulting layout.
                let (open, close) = if packed { ("<{ ", " }>") } else { ("{ ", " }") };
                out.push_str(&format!(
                    "{} = type {open}{}{close}\n",
                    llvm_type_name(&name),
                    fields.join(", ")
                ));
            }
        }
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out)
    }

    fn collect_type_order(
        &self,
        is_choice: bool,
        name: &str,
        done: &mut HashSet<(bool, String)>,
        order: &mut Vec<(bool, String)>,
    ) -> Result<(), String> {
        let key = (is_choice, name.to_string());
        if done.contains(&key) {
            return Ok(());
        }
        done.insert(key.clone());
        let dependencies: Vec<Type> = if is_choice {
            self.choices
                .get(name)
                .map(|info| {
                    info.variants
                        .iter()
                        .filter_map(|variant| variant.ty.clone())
                        .collect()
                })
                .unwrap_or_default()
        } else {
            self.shapes
                .get(name)
                .map(|fields| fields.iter().map(|(_, ty)| ty.clone()).collect())
                .unwrap_or_default()
        };
        for ty in dependencies {
            match ty {
                Type::Named(dependency, _) => {
                    if let Some(fields) = self.shapes.get(&dependency) {
                        let _ = fields;
                        self.collect_type_order(false, &dependency, done, order)?;
                    } else if self.choices.contains_key(&dependency) {
                        self.collect_type_order(true, &dependency, done, order)?;
                    }
                }
                Type::Slice(_, _) => {}
                _ => {}
            }
        }
        order.push(key);
        Ok(())
    }

    fn emit_module(&mut self) -> Result<String, String> {
        let mut header = String::from("; Generated by the Loi LLVM backend\n");
        if let Some(triple) = self.target.triple() {
            header.push_str(&format!("target triple = \"{triple}\"\n"));
        }
        if let Some(dl) = self.target.datalayout() {
            header.push_str(&format!("target datalayout = \"{dl}\"\n"));
        }
        header.push('\n');
        header.push_str(&format!(
            "%LoiSlice = type {{ ptr, {} }}\n\n",
            self.size_llvm()
        ));
        header.push_str(&self.emit_type_definitions()?);
        header.push_str("declare i32 @printf(ptr, ...)\n");
        header.push_str(&format!(
            "declare i32 @snprintf(ptr, {}, ptr, ...)\n",
            self.size_llvm()
        ));
        header.push_str("declare i32 @fputs(ptr, ptr)\n");
        header.push_str("declare i32 @ferror(ptr)\n");
        header.push_str(&format!(
            "declare {} @fwrite(ptr, {sz}, {sz}, ptr)\n",
            self.size_llvm(),
            sz = self.size_llvm()
        ));
        header.push_str("declare i64 @time(ptr)\n");
        header.push_str("declare void @free(ptr)\n");
        header.push_str(&format!(
            "declare ptr @memcpy(ptr, ptr, {})\n",
            self.size_llvm()
        ));
        header.push_str(&format!("declare void @llvm.memcpy.p0.p0.{sz}(ptr noalias nocapture writeonly, ptr noalias nocapture readonly, {sz}, i1 immarg)\n", sz=self.size_llvm()));
        header.push_str("declare ptr @getenv(ptr)\n");
        header.push_str(&format!("declare {} @strlen(ptr)\n", self.size_llvm()));
        header.push_str(&format!(
            "declare {} @strtol(ptr, ptr, i32)\n",
            self.target.long_llvm_ty()
        ));
        header.push_str("declare i32 @close(i32)\n");
        // Windows CRTs (MSVC UCRT and MinGW-w64 UCRT) do not export
        // `stdin`/`stdout`/`stderr` as addressable globals; `FILE*` streams are
        // obtained through `__acrt_iob_func`. On POSIX the C standard streams
        // are globals. `@loi_stream` hides the difference from every generated
        // helper and intrinsic.
        if self.target.is_windows() {
            header.push_str("declare ptr @__acrt_iob_func(i32)\n");
            header.push_str("define internal ptr @loi_stream(i32 %idx) {\n");
            header.push_str("  %p = call ptr @__acrt_iob_func(i32 %idx)\n");
            header.push_str("  ret ptr %p\n");
            header.push_str("}\n");
        } else {
            header.push_str("@stdin = external global ptr\n");
            header.push_str("@stdout = external global ptr\n");
            header.push_str("@stderr = external global ptr\n");
            header.push_str("define internal ptr @loi_stream(i32 %idx) {\n");
            header.push_str("  switch i32 %idx, label %null [");
            header.push_str("i32 0, label %in i32 1, label %out i32 2, label %err ]\n");
            header.push_str("in:\n  %s0 = load ptr, ptr @stdin\n  ret ptr %s0\n");
            header.push_str("out:\n  %s1 = load ptr, ptr @stdout\n  ret ptr %s1\n");
            header.push_str("err:\n  %s2 = load ptr, ptr @stderr\n  ret ptr %s2\n");
            header.push_str("null:\n  ret ptr null\n}\n");
        }
        // Match the C11 backend's exact-byte stdout/stderr on Windows.
        if self.target.is_windows() {
            header.push_str("declare i32 @_setmode(i32, i32)\n");
            header.push_str("define internal void @loi_init_streams() {\n");
            header.push_str("  %out = call i32 @_setmode(i32 1, i32 32768)\n");
            header.push_str("  %err = call i32 @_setmode(i32 2, i32 32768)\n");
            header.push_str("  ret void\n");
            header.push_str("}\n");
        } else {
            header.push_str("define internal void @loi_init_streams() {\n  ret void\n}\n");
        }
        // Checked signed arithmetic needs the overflow intrinsics. Declaring
        // all widths up front keeps the emitted IR self-contained.
        for width in [8, 16, 32, 64] {
            let ty = format!("i{width}");
            for intrinsic in ["sadd", "ssub", "smul"] {
                header.push_str(&format!(
                    "declare {{{ty}, i1}} @llvm.{intrinsic}.with.overflow.{ty}({ty}, {ty})\n"
                ));
            }
        }

        // The LLVM backend supplies selected `extern flow`s directly so those
        // packages build without a C shim. The C11 path keeps using the shim as
        // its reference implementation; parity is checked in `tests/llvm.rs`.
        let group_provided = |group: &[&str]| {
            group
                .iter()
                .any(|symbol| self.provided_symbols.contains(*symbol))
        };
        let uses_stdio_helpers = !group_provided(LLVM_STDIO_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_STDIO_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_env_helpers = !group_provided(LLVM_ENV_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_ENV_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_file_helpers = !group_provided(LLVM_FILE_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_FILE_HELPERS.contains(&self.function_name(decl).as_str()))
            });
        let uses_net_helpers = !group_provided(LLVM_NET_HELPERS)
            && self.program.items.iter().any(|item| {
                matches!(item, Item::Function(decl) if decl.external
                    && LLVM_NET_HELPERS.contains(&self.function_name(decl).as_str()))
            });

        let mut declarations = String::new();
        for decl in self.program.items.iter().filter_map(|item| match item {
            Item::Function(decl) => Some(decl),
            _ => None,
        }) {
            if !decl.external {
                continue;
            }
            let name = self.function_name(decl);
            let helper_group = [
                LLVM_STDIO_HELPERS,
                LLVM_ENV_HELPERS,
                LLVM_FILE_HELPERS,
                LLVM_NET_HELPERS,
            ]
            .into_iter()
            .find(|group| group.contains(&name.as_str()));
            if helper_group.is_some_and(|group| !group_provided(group))
                || LLVM_PREDECLARED_EXTERNS.contains(&name.as_str())
            {
                continue;
            }
            declarations.push_str(&self.extern_declaration_text(decl)?);
        }

        let is_multi_file = self.is_multi_file;

        // Emit external declarations for functions defined in other translation units.
        if is_multi_file {
            for decl in self.program.items.iter().filter_map(|item| match item {
                Item::Function(decl) => Some(decl),
                _ => None,
            }) {
                if decl.external {
                    continue;
                }
                if self.defined.contains(&decl.name) {
                    continue; // Defined in this unit.
                }
                let name = self.function_name(decl);
                let return_ty = self.llvm_type(&self.signature_return(decl))?;
                let params = decl
                    .params
                    .iter()
                    .map(|param| {
                        if param.direction == Direction::In {
                            self.param_ty(param).and_then(|ty| self.llvm_type(&ty))
                        } else {
                            Ok("ptr".to_string())
                        }
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                let signature = params.join(", ");
                let cc_prefix = match crate::attributes::calling_convention(&decl.attributes) {
                    Some(crate::attributes::Cc::Stdcall) => "x86_stdcallcc ",
                    _ => "",
                };
                declarations.push_str(&format!(
                    "declare {cc_prefix}{return_ty} @{name}({signature})\n"
                ));
            }
        }
        declarations.push('\n');

        let mut body = String::new();
        let is_multi_file = self.is_multi_file;
        for decl in self.program.items.iter().filter_map(|item| match item {
            Item::Function(decl) => Some(decl),
            _ => None,
        }) {
            if decl.external {
                continue;
            }
            if is_multi_file && !self.defined.contains(&decl.name) {
                // Function is defined in another translation unit; skip definition.
                continue;
            }
            self.emit_function(decl, &mut body)?;
        }
        // Comparison helpers are discovered while emitting bodies, so their
        // declarations are appended after that pass but before the bodies in
        // the final module text.
        declarations.push_str(&self.cmp_declarations.clone());

        let mut strings = String::new();
        for (name, literal) in &self.strings {
            // C11 emits string literals as mutable `static unsigned char[]`;
            // LLVM globals must be writable too so `s[0] = ...` has the same
            // semantics in both backends.
            strings.push_str(&format!("{name} = internal global {literal}\n"));
        }
        if !strings.is_empty() {
            strings.push('\n');
        }

        let mut helpers = String::new();
        if self.emit_helpers {
            if self.uses_float_helper {
                helpers.push_str(&declare_float_helper_decls());
                helpers.push_str(&loi_print_float_helper(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            for name in &self.uses_math {
                let params = if *name == "pow" {
                    "double, double"
                } else {
                    "double"
                };
                helpers.push_str(&format!("declare double @{name}({params})\n"));
            }
            if self.uses_sleep_ms {
                helpers.push_str(&loi_sleep_ms_helper(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if uses_stdio_helpers {
                helpers.push_str(&loi_stdio_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if uses_env_helpers {
                helpers.push_str(&loi_env_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                    self.target.is_windows(),
                ));
            }
            if uses_file_helpers {
                helpers.push_str(&loi_file_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                    self.target.is_windows(),
                ));
            }
            if uses_net_helpers {
                helpers.push_str(&loi_net_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if !helpers.is_empty() {
                helpers.push('\n');
            }
        }

        let globals = self.emit_globals()?;
        let mut result = String::new();
        result.push_str(&header);
        result.push_str(&globals);
        result.push_str(&strings);
        result.push_str(&helpers);
        result.push_str(&declarations);
        result.push_str(&body);
        let source_file = self.source_file.clone().unwrap_or_default();
        result.push_str(&format!(
            "@.loi_source_file = internal constant [{} x i8] c\"{}\\00\"\n",
            source_file.len() + 1,
            ir_string_escape(&source_file)
        ));
        if self.emit_helpers {
            result.push_str(&loi_slice_runtime(
                self.size_llvm(),
                self.target.long_llvm_ty(),
            ));
            result.push_str(&self.clone_definitions);
            result.push_str(&self.cmp_definitions);
            if self.uses_read_line {
                result.push_str(&loi_read_line_helper(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
            if self.uses_file_io {
                result.push_str(&loi_file_io_helpers(
                    self.size_llvm(),
                    self.target.long_llvm_ty(),
                ));
            }
        }
        Ok(self.apply_type_alignments(result))
    }

    fn emit_function(&mut self, decl: &FunctionDecl, out: &mut String) -> Result<(), String> {
        self.current = BasicBlock::new("entry".to_string());
        if decl.name == "main" {
            self.current.line("call void @loi_init_streams()");
        }
        self.finished.clear();
        self.scopes.clear();
        self.loops.clear();
        self.loop_guard_bases.clear();
        self.guards.clear();
        self.current_return = self.declared_return(decl);
        let signature_return = self.signature_return(decl);

        let mut parameters = Vec::new();
        let mut scope = HashMap::new();
        for param in &decl.params {
            let semantic = self.param_ty(param)?;
            let local = self.fresh_local(&param.name);
            if param.direction == Direction::In {
                let ty = self.llvm_type(&semantic)?;
                let variable = format!("{local}.addr");
                self.current.line(format!("{variable} = alloca {ty}"));
                self.current
                    .line(format!("store {ty} {local}, ptr {variable}"));
                scope.insert(
                    param.name.clone(),
                    Binding {
                        value: variable,
                        ty: semantic,
                    },
                );
                parameters.push(format!("{ty} {local}"));
            } else {
                // C11 passes `->` and `<->` parameters by pointer. Reuse the
                // incoming pointer as the binding's place so stores to the
                // parameter are visible to the caller.
                scope.insert(
                    param.name.clone(),
                    Binding {
                        value: local.clone(),
                        ty: semantic,
                    },
                );
                parameters.push(format!("ptr {local}"));
            }
        }
        self.scopes.push(scope);

        self.emit_block(&decl.body)?;
        if self.current.terminator.is_none() {
            let terminator = if signature_return == Ty::Void || signature_return == Ty::Never {
                "ret void".to_string()
            } else if decl.name == "main" {
                "ret i32 0".to_string()
            } else {
                format!(
                    "ret {} {}",
                    self.llvm_type(&signature_return)?,
                    self.zero_value(&signature_return)?
                )
            };
            self.current.terminate(terminator);
        }

        let name = self.function_name(decl);
        let llvm_ret = if signature_return == Ty::Never {
            "void".to_string()
        } else {
            self.llvm_type(&signature_return)?
        };
        // `with { inline: true }` is a best-effort hint. LLVM spells it
        // `inlinehint`; it never changes the ABI and stays valid for recursive
        // flows, unlike `alwaysinline`.
        let mut fn_attrs = String::new();
        match crate::attributes::inline_kind(&decl.attributes) {
            crate::attributes::InlineKind::Inline => fn_attrs.push_str(" alwaysinline"),
            crate::attributes::InlineKind::NoInline => fn_attrs.push_str(" noinline"),
            crate::attributes::InlineKind::None => {}
        }
        if crate::attributes::is_cold(&decl.attributes) {
            fn_attrs.push_str(" cold");
        }
        if decl.name != "main"
            && decl
                .with_attrs
                .as_ref()
                .and_then(|attrs| attrs.bool_attr("inline"))
                == Some(true)
        {
            fn_attrs.push_str(" inlinehint");
        }
        let cc_prefix = match crate::attributes::calling_convention(&decl.attributes) {
            Some(crate::attributes::Cc::Stdcall) => "x86_stdcallcc ",
            _ => "",
        };
        out.push_str(&format!(
            "define {cc_prefix}{} @{name}({}){fn_attrs} nounwind {{\n",
            llvm_ret,
            parameters.join(", ")
        ));
        for block in std::mem::take(&mut self.finished) {
            block.finish(out);
        }
        let last = std::mem::replace(&mut self.current, BasicBlock::new("entry".to_string()));
        last.finish(out);
        out.push_str("}\n\n");
        Ok(())
    }

    // --------------------------------------------------------------
    // Statements
    // --------------------------------------------------------------

    fn emit_block(&mut self, block: &ast::Block) -> Result<(), String> {
        self.scopes.push(HashMap::new());
        for statement in &block.statements {
            if self.current.terminator.is_some() {
                break;
            }
            self.emit_stmt(statement)?;
        }
        self.scopes.pop();
        Ok(())
    }

    fn emit_stmt(&mut self, statement: &Stmt) -> Result<(), String> {
        match &statement.kind {
            StmtKind::Let {
                name, ty, value, ..
            } => {
                let expected = match ty {
                    Some(ty) => Some(self.ast_type(ty)?),
                    None => None,
                };
                let Some(value) = value else {
                    let ty = expected.ok_or_else(|| {
                        "LLVM backend requires a type for every uninitialized binding".to_string()
                    })?;
                    let llvm = self.llvm_type(&ty)?;
                    let variable = self.fresh_local(name);
                    self.current.line(format!("{variable} = alloca {llvm}"));
                    self.current.line(format!(
                        "store {llvm} {}, ptr {variable}",
                        self.zero_value(&ty)?
                    ));
                    self.bind(name, variable, ty);
                    return Ok(());
                };
                let inferred = self.infer(value, expected.as_ref())?;
                let final_ty = expected.unwrap_or_else(|| inferred.clone());
                let code = self.gen_expr(value, Some(&final_ty))?;
                let code = self.coerce(&code, &inferred, &final_ty)?;
                let variable = self.fresh_local(name);
                let llvm = self.llvm_type(&final_ty)?;
                self.current.line(format!("{variable} = alloca {llvm}"));
                self.current
                    .line(format!("store {llvm} {code}, ptr {variable}"));
                self.bind(name, variable, final_ty);
            }
            StmtKind::Assign { target, op, value } => {
                // Writes to a slice `len` go through a runtime capacity check.
                // Keep the slice pointer so the checked setter can inspect its
                // internal `cap`; ordinary places still store directly.
                let slice_len_base = match &target.kind {
                    ExprKind::Member { base, field } if field == "len" => Some(base.as_ref()),
                    _ => None,
                };
                let is_slice_len = match slice_len_base {
                    Some(base) => matches!(self.infer(base, None)?, Ty::Slice(_)),
                    None => false,
                };
                let mut checked_slice_pointer = None;
                let (pointer, ty) = if is_slice_len {
                    let base = slice_len_base.expect("slice len has a base");
                    let (slice_pointer, _) = self.gen_place(base)?;
                    checked_slice_pointer = Some(slice_pointer.clone());
                    let len_pointer = self.fresh("%slice.len.ptr");
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{len_pointer} = getelementptr inbounds %LoiSlice, ptr {slice_pointer}, {sz} 0, i32 1"
                    ));
                    (len_pointer, self.size_ty())
                } else {
                    self.gen_place(target)?
                };
                let inferred = self.infer(value, Some(&ty))?;
                let mut code = self.gen_expr(value, Some(&ty))?;
                code = self.coerce(&code, &inferred, &ty)?;
                if *op != AssignOp::Assign {
                    let previous = self.load_raw(&pointer, &ty);
                    code =
                        self.binary_code(op_to_binary(*op), &previous, &code, &ty, statement.span)?;
                }
                if is_slice_len {
                    let slice_pointer = checked_slice_pointer.expect("slice len has a pointer");
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "call {sz} @loi_set_len(ptr {slice_pointer}, {sz} {code}, i64 {}, i64 {})",
                        statement.span.line, statement.span.column
                    ));
                } else {
                    self.current.line(format!(
                        "store {} {code}, ptr {}",
                        self.llvm_type(&ty)?,
                        pointer
                    ));
                }
            }
            StmtKind::Expr(expr) => {
                self.gen_expr(expr, None)?;
            }
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                let condition = self.gen_expr(condition, Some(&Ty::Bool))?;
                let then_label = self.fresh_label("then");
                let else_label = self.fresh_label("else");
                let end_label = self.fresh_label("end");
                self.current.terminate(format!(
                    "br i1 {condition}, label %{then_label}, label %{else_label}"
                ));
                self.push_block(then_label);
                self.emit_block(then_block)?;
                if self.current.terminator.is_none() {
                    self.current.terminate(format!("br label %{end_label}"));
                }

                self.push_block(else_label.clone());
                match else_branch {
                    Some(ElseBranch::Block(block)) => self.emit_block(block)?,
                    Some(ElseBranch::If(statement)) => self.emit_stmt(statement)?,
                    None => {}
                }
                if self.current.terminator.is_none() {
                    self.current.terminate(format!("br label %{end_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::While { condition, body } => {
                let cond_label = self.fresh_label("while.cond");
                let body_label = self.fresh_label("while.body");
                let end_label = self.fresh_label("while.end");
                self.current.terminate(format!("br label %{cond_label}"));
                self.push_block(cond_label.clone());
                let condition = self.gen_expr(condition, Some(&Ty::Bool))?;
                self.current.terminate(format!(
                    "br i1 {condition}, label %{body_label}, label %{end_label}"
                ));
                self.loops.push((cond_label.clone(), end_label.clone()));
                self.loop_guard_bases.push(self.guards.len());
                self.push_block(body_label);
                self.emit_block(body)?;
                self.loops.pop();
                self.loop_guard_bases.pop();
                if self.current.terminator.is_none() {
                    self.current.terminate(format!("br label %{cond_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::ForRange {
                variable,
                start,
                end,
                body,
            } => {
                let start_ty = self.infer(start, Some(&Ty::I32))?;
                let start_code = self.gen_expr(start, Some(&start_ty))?;
                let end_ty = self.infer(end, Some(&start_ty))?;
                let end_code = self.gen_expr(end, Some(&end_ty))?;
                let end_code = self.coerce(&end_code, &end_ty, &start_ty)?;
                let iterator = self.fresh_local(variable);
                let limit = self.fresh_local("limit");
                let llvm = self.llvm_type(&start_ty)?;
                self.current.line(format!("{iterator} = alloca {llvm}"));
                self.current.line(format!("{limit} = alloca {llvm}"));
                self.current
                    .line(format!("store {llvm} {start_code}, ptr {iterator}"));
                self.current
                    .line(format!("store {llvm} {end_code}, ptr {limit}"));
                let cond_label = self.fresh_label("for.cond");
                let body_label = self.fresh_label("for.body");
                let end_label = self.fresh_label("for.end");
                self.current.terminate(format!("br label %{cond_label}"));
                self.push_block(cond_label.clone());
                let index = self.load_raw(&iterator, &start_ty);
                let bound = self.load_raw(&limit, &start_ty);
                let comparison = self.fresh("%cmp");
                self.current
                    .line(format!("{comparison} = icmp slt {llvm} {index}, {bound}"));
                self.current.terminate(format!(
                    "br i1 {comparison}, label %{body_label}, label %{end_label}"
                ));
                self.loops.push((cond_label.clone(), end_label.clone()));
                self.loop_guard_bases.push(self.guards.len());
                self.push_block(body_label);
                self.scopes.push(HashMap::new());
                self.bind(variable, iterator.clone(), start_ty.clone());
                self.emit_block_contents(body)?;
                self.scopes.pop();
                self.loops.pop();
                self.loop_guard_bases.pop();
                if self.current.terminator.is_none() {
                    let next = self.fresh("%next");
                    self.current.line(format!("{next} = add {llvm} {index}, 1"));
                    self.current
                        .line(format!("store {llvm} {next}, ptr {iterator}"));
                    self.current.terminate(format!("br label %{cond_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::Return(value) => match value {
                Some(expr) => {
                    let return_ty = self.current_return.clone();
                    let inferred = self.infer(expr, Some(&return_ty))?;
                    let code = self.gen_expr(expr, Some(&return_ty))?;
                    let code = self.coerce(&code, &inferred, &return_ty)?;
                    self.emit_guard_releases(0)?;
                    self.current
                        .terminate(format!("ret {} {code}", self.llvm_type(&return_ty)?));
                }
                None => {
                    if self.current_return != Ty::Void {
                        return Err("LLVM backend requires a value in this return".to_string());
                    }
                    self.emit_guard_releases(0)?;
                    self.current.terminate("ret void".to_string());
                }
            },
            StmtKind::Continue => {
                let cond = self
                    .loops
                    .last()
                    .map(|(cond, _)| cond.clone())
                    .ok_or_else(|| "LLVM backend found 'continue' outside a loop".to_string())?;
                let base = self.loop_guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(base)?;
                self.current.terminate(format!("br label %{cond}"));
            }
            StmtKind::Break => {
                let end = self
                    .loops
                    .last()
                    .map(|(_, end)| end.clone())
                    .ok_or_else(|| "LLVM backend found 'break' outside a loop".to_string())?;
                let base = self.loop_guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(base)?;
                self.current.terminate(format!("br label %{end}"));
            }
            StmtKind::Unsafe(block) => {
                self.emit_block(block)?;
            }
            StmtKind::Region(block) => {
                self.emit_block(block)?;
            }
            StmtKind::Protect(block) => {
                let save = self.fresh("%arena.save");
                let cap_save = self.fresh("%cap.save");
                self.current
                    .line(format!("{save} = load ptr, ptr @loi_arena_ptr"));
                self.current.line({
                    let sz = self.size_llvm();
                    format!("{cap_save} = load {sz}, ptr @loi_cap_count")
                });
                self.emit_block(block)?;
                self.current
                    .line(format!("store ptr {save}, ptr @loi_arena_ptr"));
                self.current.line({
                    let sz = self.size_llvm();
                    format!("call void @loi_cap_restore({sz} {cap_save})")
                });
            }
            StmtKind::Guard {
                name,
                ty,
                value,
                body,
            } => {
                let expected = ty.as_ref().map(|ty| self.ast_type(ty)).transpose()?;
                let inferred = self.infer(value, expected.as_ref())?.concretize();
                let resolved = expected.unwrap_or_else(|| inferred.clone());
                let release = types::release_flow_name(&resolved).ok_or_else(|| {
                    format!("LLVM backend: type '{resolved}' has no guard release flow")
                })?;
                if !self.functions.contains_key(&release) {
                    return Err(format!(
                        "LLVM backend could not resolve guard release flow '{release}'"
                    ));
                }
                let code = self.gen_expr(value, Some(&resolved))?;
                let code = self.coerce(&code, &inferred, &resolved)?;
                let llvm = self.llvm_type(&resolved)?;
                let local = self.fresh_local(name);
                self.current.line(format!("{local} = alloca {llvm}"));
                self.current
                    .line(format!("store {llvm} {code}, ptr {local}"));
                self.scopes.push(HashMap::new());
                self.bind(name, local, resolved);
                self.guards.push(GuardCleanup {
                    name: name.clone(),
                    release,
                    span: statement.span,
                });
                self.emit_block_contents(body)?;
                let cleanup = self.guards.pop().expect("a guard pushes one cleanup");
                if self.current.terminator.is_none() {
                    self.emit_guard_release(&cleanup)?;
                }
                self.scopes.pop();
            }
            StmtKind::ForEach {
                index: index_binding,
                direction,
                variable,
                iterable,
                body,
            } => {
                let iterable_ty = self.infer(iterable, None)?.concretize();
                let Ty::Slice(element) = &iterable_ty else {
                    return Err("LLVM backend: 'for' over a non-slice requires a range".to_string());
                };
                let element = element.as_ref().clone();
                let iterable_code = self.gen_expr(iterable, Some(&iterable_ty))?;
                let slice = self.fresh_local("foreach.slice");
                let index = self.fresh_local("foreach.index");
                let length = self.fresh_local("foreach.len");
                let index_value = match index_binding {
                    Some(name) if name != "_" => Some(self.fresh_local("foreach.index_value")),
                    _ => None,
                };
                let slice_llvm = self.llvm_type(&iterable_ty)?;
                let element_llvm = self.llvm_type(&element)?;
                let element_size = self.element_size(&element)?;
                let index_llvm = self.llvm_type(&self.size_ty())?;
                self.current.line(format!("{slice} = alloca {slice_llvm}"));
                self.current.line(format!("{index} = alloca {index_llvm}"));
                self.current.line(format!("{length} = alloca {index_llvm}"));
                if let Some(value) = &index_value {
                    let value_llvm = self.llvm_type(&Ty::U64)?;
                    self.current.line(format!("{value} = alloca {value_llvm}"));
                }
                self.current
                    .line(format!("store {slice_llvm} {iterable_code}, ptr {slice}"));
                self.current
                    .line(format!("store {index_llvm} 0, ptr {index}"));
                let slice_value = self.load_raw(&slice, &iterable_ty);
                let bound = self.fresh("%foreach.bound");
                self.current
                    .line(format!("{bound} = extractvalue %LoiSlice {slice_value}, 1"));
                self.current
                    .line(format!("store {index_llvm} {bound}, ptr {length}"));

                let cond_label = self.fresh_label("foreach.cond");
                let body_label = self.fresh_label("foreach.body");
                let end_label = self.fresh_label("foreach.end");
                self.current.terminate(format!("br label %{cond_label}"));
                self.push_block(cond_label.clone());
                let at = self.load_raw(&index, &self.size_ty());
                let limit = self.load_raw(&length, &self.size_ty());
                let more = self.fresh("%foreach.more");
                self.current
                    .line(format!("{more} = icmp ult {index_llvm} {at}, {limit}"));
                self.current.terminate(format!(
                    "br i1 {more}, label %{body_label}, label %{end_label}"
                ));

                self.loops.push((cond_label.clone(), end_label.clone()));
                self.loop_guard_bases.push(self.guards.len());
                self.push_block(body_label);
                self.scopes.push(HashMap::new());
                if let Some(name) = &index_binding {
                    if name != "_" {
                        let local = index_value.as_ref().expect("a named index has an alloca");
                        let widened = self.coerce(&at, &self.size_ty(), &Ty::U64)?;
                        self.current
                            .line(format!("store i64 {widened}, ptr {local}"));
                        self.bind(name, local.clone(), Ty::U64);
                    }
                }
                if variable != "_" {
                    let pointer = self.fresh("%foreach.elem");
                    {
                        let sz = self.size_llvm();
                        self.current.line(format!(
                            "{pointer} = call ptr @loi_index(%LoiSlice {slice_value}, {sz} {at}, {sz} {element_size}, i64 {}, i64 {})",
                            statement.span.line,
                            statement.span.column
                        ));
                    }
                    if *direction == Direction::Inout {
                        self.bind(variable, pointer, element);
                    } else {
                        let value = self.fresh("%foreach.value");
                        let local = self.fresh_local(variable);
                        self.current
                            .line(format!("{value} = load {element_llvm}, ptr {pointer}"));
                        self.current
                            .line(format!("{local} = alloca {element_llvm}"));
                        self.current
                            .line(format!("store {element_llvm} {value}, ptr {local}"));
                        self.bind(variable, local, element);
                    }
                }
                self.emit_block_contents(body)?;
                self.scopes.pop();
                self.loops.pop();
                self.loop_guard_bases.pop();
                if self.current.terminator.is_none() {
                    let next = self.fresh("%foreach.next");
                    let next_index = self.load_raw(&index, &self.size_ty());
                    self.current
                        .line(format!("{next} = add {index_llvm} {next_index}, 1"));
                    self.current
                        .line(format!("store {index_llvm} {next}, ptr {index}"));
                    self.current.terminate(format!("br label %{cond_label}"));
                }
                self.push_block(end_label);
            }
            StmtKind::Splice(_) => {
                return Err("splice must be expanded before LLVM emission".to_string());
            }
        }
        Ok(())
    }

    /// Emit the statements of an already-scoped block.
    fn emit_block_contents(&mut self, block: &ast::Block) -> Result<(), String> {
        for statement in &block.statements {
            if self.current.terminator.is_some() {
                break;
            }
            self.emit_stmt(statement)?;
        }
        Ok(())
    }

    // --------------------------------------------------------------
    // Expressions
    // --------------------------------------------------------------

    fn gen_expr(&mut self, expr: &Expr, expected: Option<&Ty>) -> Result<String, String> {
        match &expr.kind {
            ExprKind::GenericType { .. } => {
                Err("generic choice variant references are not supported yet".to_string())
            }
            ExprKind::Int(text) => {
                let ty = expected
                    .filter(|ty| ty.is_numeric())
                    .cloned()
                    .unwrap_or(Ty::I32)
                    .concretize();
                if ty.is_float() {
                    Ok(float_literal(text, &ty))
                } else {
                    Ok(int_literal(text, &ty)?)
                }
            }
            ExprKind::Float(text) => {
                let ty = expected
                    .filter(|ty| ty.is_float())
                    .cloned()
                    .unwrap_or(Ty::F64);
                Ok(float_literal(text, &ty))
            }
            ExprKind::Bool(value) => Ok(if *value { "true" } else { "false" }.to_string()),
            ExprKind::Char(value) => {
                let ty = expected
                    .filter(|ty| ty.is_numeric())
                    .cloned()
                    .unwrap_or(Ty::U8)
                    .concretize();
                int_literal(&value.to_string(), &ty)
            }
            ExprKind::String(text) => {
                let name = self.string_constant(text);
                let literal_len = text.len() + 1;
                if expected == Some(&Ty::CStr) {
                    let ptr = self.fresh("%cstr");
                    self.current.line(format!(
                        "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                    ));
                    return Ok(ptr);
                }
                let ptr = self.fresh("%str");
                self.current.line(format!(
                    "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                ));
                let slice = self.fresh("%str.slice");
                self.current.line(format!(
                    "{slice} = insertvalue %LoiSlice undef, ptr {ptr}, 0"
                ));
                let result = self.fresh("%str.slice.len");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{result} = insertvalue %LoiSlice {slice}, {sz} {len}, 1",
                        len = text.len()
                    ));
                }
                Ok(result)
            }
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup(name) {
                    return Ok(self.load_binding(&binding));
                }
                if self.globals.contains_key(name) {
                    let ty = self.global_type(name)?;
                    return Ok(self.load_raw(&format!("@loi_g_{name}"), &ty));
                }
                Err(format!("LLVM backend could not resolve binding '{name}'"))
            }
            ExprKind::Unary { op, operand } => {
                let ty = self.infer(operand, expected)?.concretize();
                // Fold `-<literal>` into a constant of the expected width. The
                // positive magnitude of i64::MIN does not fit in i64, so
                // emitting it raw would wrap instead of producing the minimum.
                if *op == UnaryOp::Neg
                    && is_signed(&ty)
                    && let ExprKind::Int(text) = &operand.kind
                    && let Some(literal) = negative_int_literal(text, &ty)
                {
                    return Ok(literal);
                }
                let value = self.gen_expr(operand, Some(&ty))?;
                let llvm = self.llvm_type(&ty)?;
                if self.checked_arithmetic && *op == UnaryOp::Neg && is_signed(&ty) {
                    let minimum = signed_min(&ty)
                        .ok_or_else(|| format!("LLVM backend cannot check negation of '{ty}'"))?;
                    let is_min = self.fresh("%neg_overflow");
                    self.current
                        .line(format!("{is_min} = icmp eq {llvm} {value}, {minimum}"));
                    self.checked_fail(&is_min, "integer overflow", expr.span);
                }
                let result = self.fresh("%un");
                let code = match op {
                    UnaryOp::Neg if ty.is_float() => format!("{result} = fneg {llvm} {value}"),
                    UnaryOp::Neg => format!("{result} = sub {llvm} 0, {value}"),
                    UnaryOp::Not => format!("{result} = icmp eq {llvm} {value}, false"),
                    UnaryOp::BitNot => format!("{result} = xor {llvm} {value}, -1"),
                };
                self.current.line(code);
                Ok(result)
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Is {
                    return self.gen_is_expr(left, right);
                }
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    return self.gen_logical(*op, left, right);
                }
                // Concatenação de slices: [T] + [T] => [T].
                if *op == BinaryOp::Add {
                    let left_ty = self.infer(left, None)?;
                    let right_ty = self.infer(right, None)?;
                    if let (Ty::Slice(a_elem), Ty::Slice(b_elem)) = (&left_ty, &right_ty)
                        && **a_elem == **b_elem
                    {
                        return self.gen_slice_concat(left, right, *(*a_elem).clone(), expr.span);
                    }
                }
                let left_ty = self.infer_binary_operand(left, expected)?;
                let right_ty = self.infer_binary_operand(right, Some(&left_ty))?;
                // Repetição de slices: [T] * n => [T] e n * [T] => [T].
                if *op == BinaryOp::Mul {
                    if let (Ty::Slice(elem), _) = (&left_ty, &right_ty) {
                        return self.gen_slice_repeat(left, right, (**elem).clone(), expr.span);
                    }
                    if let (_, Ty::Slice(elem)) = (&left_ty, &right_ty) {
                        return self.gen_slice_repeat(right, left, (**elem).clone(), expr.span);
                    }
                }
                let common = types::common_numeric(&left_ty, &right_ty)
                    .unwrap_or_else(|| left_ty.concretize())
                    .concretize();
                let left_literal = Self::is_numeric_literal(left);
                let right_literal = Self::is_numeric_literal(right);
                let left = self.gen_expr(left, Some(&common))?;
                let right = self.gen_expr(right, Some(&common))?;
                // LLVM literals are untyped constants; their text is emitted
                // with `common` as the expected width, so no cast is needed.
                let left = if left_literal {
                    left
                } else {
                    self.coerce(&left, &left_ty, &common)?
                };
                let right = if right_literal {
                    right
                } else {
                    self.coerce(&right, &right_ty, &common)?
                };
                self.binary_code(*op, &left, &right, &common, expr.span)
            }
            ExprKind::Cast { expr, ty } => {
                let target = self.ast_type(ty)?;
                let source = self.infer(expr, None)?;
                let value = self.gen_expr(expr, Some(&source))?;
                self.coerce(&value, &source, &target)
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
                ..
            } => {
                let type_arg_intrinsic = matches!(
                    &callee.kind,
                    ExprKind::Ident(name) if name == "ptr_null" || name == "zeroed"
                );
                if !type_args.is_empty() && !type_arg_intrinsic {
                    return Err(
                        "LLVM backend does not support unresolved generic declarations".to_string(),
                    );
                }
                if let Some((choice, variant, value)) = self.choice_constructor(expr) {
                    return self.gen_choice_constructor(choice, variant, value);
                }
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err(
                        "LLVM backend does not support indirect calls or function values"
                            .to_string(),
                    );
                };
                if SUPPORTED_INTRINSICS.contains(&name.as_str()) {
                    self.gen_intrinsic(name, type_args, args, &expr.span)
                } else {
                    let decl = *self.functions.get(name).ok_or_else(|| {
                        format!("LLVM backend could not resolve function '{name}'")
                    })?;
                    if decl.external {
                        return self.gen_extern_call(decl, args);
                    }
                    let mut values = Vec::new();
                    let variadic_index = decl.params.iter().position(|param| param.variadic);
                    let fixed_params = variadic_index.unwrap_or(decl.params.len());
                    for (arg, param) in args.iter().zip(decl.params.iter().take(fixed_params)) {
                        if param.direction == Direction::In {
                            let expected = self.ast_type(&param.ty)?;
                            let inferred = self.infer(&arg.value, Some(&expected))?;
                            let code = self.gen_expr(&arg.value, Some(&expected))?;
                            let code = self.coerce(&code, &inferred, &expected)?;
                            values.push(format!(
                                "{} {code}",
                                self.llvm_type(&expected).unwrap_or_default()
                            ));
                        } else {
                            // Match the C11 ABI: output and inout parameters
                            // receive the address of the caller's place, so
                            // reassignment and field writes stay observable.
                            let (address, _) = self.gen_place(&arg.value)?;
                            values.push(format!("ptr {address}"));
                        }
                    }
                    if let Some(index) = variadic_index {
                        let element = self.ast_type(&decl.params[index].ty)?;
                        let slice =
                            self.gen_variadic_slice(&args[index.min(args.len())..], &element)?;
                        values.push(format!("%LoiSlice {slice}"));
                    }
                    let rendered = values.join(", ");
                    let result = self.fresh("%call");
                    let ret = self.declared_return(decl);
                    if ret == Ty::Void || ret == Ty::Never {
                        self.current.line(format!(
                            "call void @{}({rendered})",
                            self.function_name(decl)
                        ));
                        Ok("void".to_string())
                    } else {
                        self.current.line(format!(
                            "{result} = call {} @{}({rendered})",
                            self.llvm_type(&ret)?,
                            self.function_name(decl)
                        ));
                        Ok(result)
                    }
                }
            }
            ExprKind::Move(inner) => self.gen_expr(inner, expected),
            ExprKind::Copy(inner) => {
                let ty = self.infer(inner, expected)?.concretize();
                if !self.ty_contains_slice(&ty) {
                    return self.gen_expr(inner, expected);
                }
                self.ensure_clone_helper(&ty)?;
                let value = self.gen_expr(inner, Some(&ty))?;
                let helper = self.clone_helper_name(&ty);
                let result = self.fresh("%clone");
                if matches!(ty, Ty::Slice(_)) {
                    {
                        let sz = self.size_llvm();
                        self.current.line(format!(
                            "{result} = call %LoiSlice @{helper}(%LoiSlice {value}, {sz} {}, {sz} {})",
                            expr.span.line, expr.span.column
                        ));
                    }
                } else {
                    let source = self.fresh("%clone.src");
                    let llvm = self.llvm_type(&ty)?;
                    self.current.line(format!("{source} = alloca {llvm}"));
                    self.current
                        .line(format!("store {llvm} {value}, ptr {source}"));
                    {
                        let sz = self.size_llvm();
                        self.current.line(format!(
                            "{result} = call {llvm} @{helper}(ptr {source}, {sz} {}, {sz} {})",
                            expr.span.line, expr.span.column
                        ));
                    }
                }
                Ok(result)
            }
            ExprKind::SliceLiteral { elements, .. } => {
                let ty = self.infer(expr, expected)?;
                let Ty::Slice(element) = ty else {
                    return Err("LLVM backend expected a slice literal type".to_string());
                };
                let llvm_element = self.llvm_type(&element)?;
                let element_size = self.element_size(&element)?;
                let count = elements.len() as i64;
                if count == 0 {
                    return Ok(format!("{{ ptr null, {} 0 }}", self.size_llvm()));
                }
                let slice = self.fresh("%slice.literal");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{slice} = call %LoiSlice @loi_alloc_slice({sz} {count}, {sz} {element_size}, i64 {}, i64 {})",
                        expr.span.line, expr.span.column
                    ));
                }
                let data = self.fresh("%slice.data");
                self.current
                    .line(format!("{data} = extractvalue %LoiSlice {slice}, 0"));
                for (index, value) in elements.iter().enumerate() {
                    let inferred = self.infer(value, Some(&element))?;
                    let code = self.gen_expr(value, Some(&element))?;
                    let code = self.coerce(&code, &inferred, &element)?;
                    let pointer = self.fresh("%slice.elem");
                    self.current.line(format!(
                        "{pointer} = getelementptr {llvm_element}, ptr {data}, i64 {index}"
                    ));
                    self.current
                        .line(format!("store {llvm_element} {code}, ptr {pointer}"));
                }
                Ok(slice)
            }
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                let shape_ty = Ty::Named(name.clone());
                let llvm = self.llvm_type(&shape_ty)?;
                let declared = self
                    .shapes
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                let defaults = self.shape_defaults.get(name).cloned().unwrap_or_default();
                let mut value = "undef".to_string();
                for (index, (field_name, field_type)) in declared.iter().enumerate() {
                    let ty = self.ast_type(field_type)?;
                    let init = fields
                        .iter()
                        .find(|init| &init.name == field_name)
                        .map(|init| init.value.clone())
                        .or_else(|| defaults.get(field_name).cloned());
                    let (inferred, code) = match init {
                        Some(expr) => (
                            self.infer(&expr, Some(&ty))?,
                            self.gen_expr(&expr, Some(&ty))?,
                        ),
                        None => (ty.clone(), self.zero_value(&ty)?),
                    };
                    let code = self.coerce(&code, &inferred, &ty)?;
                    let next = self.fresh("%shape");
                    self.current.line(format!(
                        "{next} = insertvalue {llvm} {value}, {} {code}, {index}",
                        self.llvm_type(&ty)?
                    ));
                    value = next;
                }
                Ok(value)
            }
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                let ExprKind::Ident(name) = &target.kind else {
                    return Err("LLVM backend: 'alloc' requires a binding".to_string());
                };
                let binding = self
                    .lookup(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve binding '{name}'"))?;
                let element = self.ast_type(element_type)?;
                let element_size = self.element_size(&element)?;
                let inferred = self.infer(count, Some(&self.size_ty()))?;
                let count_code = self.gen_expr(count, Some(&self.size_ty()))?;
                let count_code = self.coerce(&count_code, &inferred, &self.size_ty())?;
                let slice = self.fresh("%alloc.slice");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{slice} = call %LoiSlice @loi_alloc_slice({sz} {count_code}, {sz} {element_size}, i64 {}, i64 {})",
                        expr.span.line, expr.span.column
                    ));
                }
                self.current
                    .line(format!("store %LoiSlice {slice}, ptr {}", binding.value));
                Ok("void".to_string())
            }
            ExprKind::Member { base, field } => {
                if let ExprKind::Ident(name) = &base.kind
                    && let Some(variants) = self.marks.get(name)
                    && let Some((_, index)) = variants.iter().find(|(variant, _)| variant == field)
                {
                    return Ok(index.to_string());
                }
                if self.choice_variant_reference(expr).is_some() {
                    return Err(format!(
                        "LLVM backend: choice variant '{field}' is only valid in an 'is' test"
                    ));
                }
                let base_ty = self.infer(base, None)?.concretize();
                if matches!(base_ty, Ty::Choice(_)) {
                    return self.gen_choice_payload(base, field, expr.span);
                }
                if field == "len" && matches!(base_ty, Ty::Slice(_)) {
                    let base_code = self.gen_expr(base, Some(&base_ty))?;
                    let length = self.fresh("%len");
                    self.current
                        .line(format!("{length} = extractvalue %LoiSlice {base_code}, 1"));
                    return Ok(self.widen_size_to_u64(&length));
                }
                if field == "len"
                    && let Ty::Array(_, size) = base_ty
                {
                    return Ok(size.to_string());
                }
                let Ty::Named(name) = &base_ty else {
                    return Err("LLVM backend does not support field access".to_string());
                };
                let (index, _) = self.shape_field(name, field)?;
                let base_code = self.gen_expr(base, Some(&base_ty))?;
                let result = self.fresh("%field");
                self.current.line(format!(
                    "{result} = extractvalue {} {base_code}, {index}",
                    llvm_type_name(name)
                ));
                Ok(result)
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.infer(base, None)?;
                match &base_ty {
                    Ty::Slice(element) => {
                        let base_code = self.gen_expr(base, Some(&base_ty))?;
                        let inferred = self.infer(index, Some(&self.size_ty()))?;
                        let index_code = self.gen_expr(index, Some(&self.size_ty()))?;
                        let index_code = self.coerce(&index_code, &inferred, &self.size_ty())?;
                        let element_size = self.element_size(element)?;
                        let pointer = self.fresh("%index.ptr");
                        {
                            let sz = self.size_llvm();
                            self.current.line(format!(
                                "{pointer} = call ptr @loi_index(%LoiSlice {base_code}, {sz} {index_code}, {sz} {element_size}, i64 {}, i64 {})",
                                expr.span.line, expr.span.column
                            ));
                        }
                        let llvm_element = self.llvm_type(element)?;
                        let result = self.fresh("%index.load");
                        self.current
                            .line(format!("{result} = load {llvm_element}, ptr {pointer}"));
                        Ok(result)
                    }
                    Ty::Array(element, size) => {
                        let base_code = self.gen_expr(base, Some(&base_ty))?;
                        let llvm = self.llvm_type(&base_ty)?;
                        let array_ptr = self.fresh("%array.ptr");
                        self.current.line(format!("{array_ptr} = alloca {llvm}"));
                        self.current
                            .line(format!("store {llvm} {base_code}, ptr {array_ptr}"));
                        let inferred = self.infer(index, Some(&self.size_ty()))?;
                        let index_code = self.gen_expr(index, Some(&self.size_ty()))?;
                        let index_code = self.coerce(&index_code, &inferred, &self.size_ty())?;
                        let sz = self.size_llvm();
                        let out_of_bounds = self.fresh("%array.oob");
                        self.current.line(format!(
                            "{out_of_bounds} = icmp uge {sz} {index_code}, {size}"
                        ));
                        self.checked_fail(&out_of_bounds, "array index out of bounds", expr.span);
                        let pointer = self.fresh("%index.ptr");
                        self.current.line(format!(
                            "{pointer} = getelementptr {llvm}, ptr {array_ptr}, i64 0, {sz} {index_code}"
                        ));
                        let llvm_element = self.llvm_type(element)?;
                        let result = self.fresh("%index.load");
                        self.current
                            .line(format!("{result} = load {llvm_element}, ptr {pointer}"));
                        Ok(result)
                    }
                    other => Err(format!(
                        "LLVM backend: indexing requires a slice or array, found '{other}'"
                    )),
                }
            }
            ExprKind::Comptime(inner) => {
                let value = self.const_expr_value(inner)?;
                self.const_value_code(&value, expr.span)
            }
            ExprKind::ArrayLiteral { kind, .. } => {
                let ty = self.infer(expr, expected)?.concretize();
                let Ty::Array(element, size) = &ty else {
                    return Err(format!(
                        "LLVM backend expected an array literal type, found '{ty}'"
                    ));
                };
                let llvm = self.llvm_type(&ty)?;
                let element_ty = (**element).clone();
                let element_llvm = self.llvm_type(&element_ty)?;
                let mut value = "undef".to_string();
                match kind {
                    ArrayLiteralKind::Repeated(expr_value, _) => {
                        let inferred = self.infer(expr_value, Some(&element_ty))?;
                        let code = self.gen_expr(expr_value, Some(&element_ty))?;
                        let code = self.coerce(&code, &inferred, &element_ty)?;
                        for index in 0..*size {
                            let next = self.fresh("%array");
                            self.current.line(format!(
                                "{next} = insertvalue {llvm} {value}, {element_llvm} {code}, {index}"
                            ));
                            value = next;
                        }
                    }
                    ArrayLiteralKind::Explicit(elements) => {
                        for (index, item) in elements.iter().enumerate() {
                            let inferred = self.infer(item, Some(&element_ty))?;
                            let code = self.gen_expr(item, Some(&element_ty))?;
                            let code = self.coerce(&code, &inferred, &element_ty)?;
                            let next = self.fresh("%array");
                            self.current.line(format!(
                                "{next} = insertvalue {llvm} {value}, {element_llvm} {code}, {index}"
                            ));
                            value = next;
                        }
                    }
                }
                Ok(value)
            }
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                Err("quote/unquote must be expanded before LLVM generation".to_string())
            }
        }
    }

    /// Evaluate a `comptime` expression to a compile-time constant, using the
    /// program's globals as context. Mirrors `Generator::const_expr_value` in the
    /// C11 backend.
    fn const_expr_value(&self, expr: &Expr) -> Result<crate::const_eval::ConstValue, String> {
        let mut evaluator = crate::const_eval::ConstEvaluator::new(self.program);
        for item in &self.program.items {
            if let crate::ast::Item::Global(decl) = item {
                let _ = evaluator.eval_global(decl);
            }
        }
        evaluator.eval_expr(expr, None).map_err(|e| {
            format!(
                "LLVM backend could not evaluate compile-time expression: {}",
                e.message
            )
        })
    }

    /// Emit a compile-time constant as an LLVM expression string. The result is
    /// a plain LLVM constant (integer, float, boolean, pointer, etc.) that can
    /// be used directly in an instruction.
    fn const_value_code(
        &mut self,
        value: &crate::const_eval::ConstValue,
        span: ast::Span,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        match value {
            ConstValue::Void => Ok("0".to_string()),
            ConstValue::Int(value) => Ok(format!("{value}")),
            ConstValue::UInt(value) => Ok(format!("{value}")),
            ConstValue::Float(value) => {
                let text = value.to_string();
                Ok(normalize_float_text(text))
            }
            ConstValue::Bool(value) => Ok(if *value {
                "true".to_string()
            } else {
                "false".to_string()
            }),
            ConstValue::Char(value) => Ok(format!("{value}")),
            ConstValue::Mark { name, variant } => {
                // Marks are i32 variant indices; find the variant index in the mark declaration.
                let variants = self
                    .marks
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend: unknown mark '{name}' at {span:?}"))?;
                let index = variants
                    .iter()
                    .position(|(v_name, _)| v_name == variant)
                    .ok_or_else(|| {
                        format!(
                            "LLVM backend: mark '{name}' has no variant '{variant}' at {span:?}"
                        )
                    })?;
                Ok(format!("{index}"))
            }
            ConstValue::CStr(text) => {
                let name = self.string_constant(text);
                let literal_len = text.len() + 1;
                let ptr = self.fresh("%cstr.ptr");
                self.current.line(format!(
                    "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                ));
                Ok(ptr)
            }
            ConstValue::String(text) => {
                let name = self.string_constant(text);
                let literal_len = text.len() + 1;
                let ptr = self.fresh("%cstr.ptr");
                self.current.line(format!(
                    "{ptr} = getelementptr inbounds [{literal_len} x i8], ptr {name}, i64 0, i64 0"
                ));
                let slice = self.fresh("%slice");
                self.current.line(format!(
                    "{slice} = insertvalue %LoiSlice undef, ptr {ptr}, 0"
                ));
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{slice} = insertvalue %LoiSlice {slice}, {sz} {lenv}, 1",
                        lenv = text.len()
                    ));
                }
                Ok(slice)
            }
            ConstValue::Array { .. } => self.const_scalar(value, &value.ty()),
            ConstValue::Slice { .. } => Err(format!(
                "LLVM backend: compile-time slice value not supported at {span:?}"
            )),
            ConstValue::Shape { .. } => Err(format!(
                "LLVM backend: compile-time shape value not supported at {span:?}"
            )),
            ConstValue::Choice { .. } => Err(format!(
                "LLVM backend: compile-time choice value not supported at {span:?}"
            )),
            ConstValue::Code(_) => Err(format!(
                "LLVM backend: compile-time Code value not supported at {span:?}"
            )),
        }
    }

    /// `value is Choice.Variant` compares the tag, matching the C11 backend's
    /// `loi_f_tag` test without narrowing or constructing a payload.
    fn gen_is_expr(&mut self, left: &Expr, right: &Expr) -> Result<String, String> {
        let left_ty = self.infer(left, None)?.concretize();
        let Ty::Choice(choice) = &left_ty else {
            return Err(format!(
                "LLVM backend: 'is' requires a choice on the left, found '{left_ty}'"
            ));
        };
        let Some((name, _, index)) = self.choice_variant_reference(right) else {
            return Err("LLVM backend: 'is' requires a 'Choice.Variant' on the right".to_string());
        };
        if name != choice {
            return Err(format!(
                "LLVM backend: 'is' compares '{choice}' with variant of '{name}'"
            ));
        }
        let value = self.gen_expr(left, Some(&left_ty))?;
        let llvm = self.llvm_type(&left_ty)?;
        let tag = self.fresh("%choice.tag");
        self.current
            .line(format!("{tag} = extractvalue {llvm} {value}, 0"));
        let result = self.fresh("%choice.is");
        self.current
            .line(format!("{result} = icmp eq i32 {tag}, {index}"));
        Ok(result)
    }

    /// Construct `Choice.Variant(value)` by storing the payload into the
    /// integer backing array, mirroring the C11 compound literal union store.
    fn gen_choice_constructor(
        &mut self,
        choice: &str,
        variant: &str,
        value: &Expr,
    ) -> Result<String, String> {
        let (index, payload_ty) = {
            let info = self
                .choices
                .get(choice)
                .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
            let entry = info
                .variants
                .iter()
                .find(|candidate| candidate.name == variant)
                .ok_or_else(|| {
                    format!("LLVM backend: choice '{choice}' has no variant '{variant}'")
                })?;
            let Some(payload) = &entry.ty else {
                return Err(format!(
                    "LLVM backend: payload-free choice variant '{choice}.{variant}' is not supported yet"
                ));
            };
            (entry.index, self.ast_type(payload)?)
        };
        let inferred = self.infer(value, Some(&payload_ty))?;
        let code = self.gen_expr(value, Some(&payload_ty))?;
        let code = self.coerce(&code, &inferred, &payload_ty)?;
        let choice_ty = Ty::Choice(choice.to_string());
        let llvm = self.llvm_type(&choice_ty)?;
        let layout = self.choice_layout(choice)?;
        let payload_llvm = self.llvm_type(&payload_ty)?;
        let temporary = self.fresh("%choice.payload");
        self.current
            .line(format!("{temporary} = alloca {}", layout.backing));
        let pointer = self.fresh("%choice.payload.ptr");
        self.current.line(format!(
            "{pointer} = bitcast ptr {temporary} to {payload_llvm}*"
        ));
        self.current
            .line(format!("store {payload_llvm} {code}, ptr {pointer}"));
        let bits = self.fresh("%choice.bits");
        self.current
            .line(format!("{bits} = load {}, ptr {temporary}", layout.backing));
        let tagged = self.fresh("%choice.tagged");
        self.current.line(format!(
            "{tagged} = insertvalue {llvm} undef, i32 {index}, 0"
        ));
        let result = self.fresh("%choice");
        self.current.line(format!(
            "{result} = insertvalue {llvm} {tagged}, {} {bits}, 1",
            layout.backing
        ));
        Ok(result)
    }

    /// Checked payload read. A wrong variant aborts with the same diagnostic
    /// text and source position as the C11 getter.
    fn gen_choice_payload(
        &mut self,
        base: &Expr,
        field: &str,
        span: Span,
    ) -> Result<String, String> {
        let choice_ty = self.infer(base, None)?.concretize();
        let Ty::Choice(choice) = &choice_ty else {
            return Err("LLVM backend: payload access requires a choice".to_string());
        };
        let (choice_name, index, payload_ty) = {
            let info = self
                .choices
                .get(choice)
                .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
            let entry = info
                .variants
                .iter()
                .find(|candidate| candidate.name == field)
                .ok_or_else(|| {
                    format!("LLVM backend: choice '{choice}' has no variant '{field}'")
                })?;
            let Some(payload) = &entry.ty else {
                return Err(format!(
                    "LLVM backend: payload-free choice variant '{choice}.{field}' is not supported yet"
                ));
            };
            (choice.clone(), entry.index, self.ast_type(payload)?)
        };
        let llvm = self.llvm_type(&choice_ty)?;
        let value = self.gen_expr(base, Some(&choice_ty))?;
        let temporary = self.fresh("%choice.value");
        self.current.line(format!("{temporary} = alloca {llvm}"));
        self.current
            .line(format!("store {llvm} {value}, ptr {temporary}"));
        let tag_pointer = self.fresh("%choice.tag.ptr");
        self.current.line(format!(
            "{tag_pointer} = getelementptr {llvm}, ptr {temporary}, i32 0, i32 0"
        ));
        let tag = self.fresh("%choice.tag");
        self.current
            .line(format!("{tag} = load i32, ptr {tag_pointer}"));
        let wrong = self.fresh("%choice.wrong");
        self.current
            .line(format!("{wrong} = icmp ne i32 {tag}, {index}"));
        self.checked_fail(
            &wrong,
            &format!("choice '{choice_name}' does not hold '{field}'"),
            span,
        );
        let backing_pointer = self.fresh("%choice.payload.ptr");
        self.current.line(format!(
            "{backing_pointer} = getelementptr {llvm}, ptr {temporary}, i32 0, i32 1"
        ));
        let payload_llvm = self.llvm_type(&payload_ty)?;
        let typed_pointer = self.fresh("%choice.payload.typed");
        self.current.line(format!(
            "{typed_pointer} = bitcast ptr {backing_pointer} to {payload_llvm}*"
        ));
        let result = self.fresh("%choice.payload");
        self.current.line(format!(
            "{result} = load {payload_llvm}, ptr {typed_pointer}"
        ));
        Ok(result)
    }

    fn gen_logical(&mut self, op: BinaryOp, left: &Expr, right: &Expr) -> Result<String, String> {
        let left = self.gen_expr(left, Some(&Ty::Bool))?;
        let rhs_label = self.fresh_label("logic.rhs");
        let end_label = self.fresh_label("logic.end");
        let result = self.fresh("%logic");
        self.current.line(format!("{result} = alloca i1"));
        self.current.line(format!("store i1 {left}, ptr {result}"));
        if op == BinaryOp::And {
            self.current.terminate(format!(
                "br i1 {left}, label %{rhs_label}, label %{end_label}"
            ));
        } else {
            self.current.terminate(format!(
                "br i1 {left}, label %{end_label}, label %{rhs_label}"
            ));
        }
        self.push_block(rhs_label);
        let right = self.gen_expr(right, Some(&Ty::Bool))?;
        self.current.line(format!("store i1 {right}, ptr {result}"));
        self.current.terminate(format!("br label %{end_label}"));
        self.push_block(end_label);
        let loaded = self.fresh("%logic.load");
        self.current
            .line(format!("{loaded} = load i1, ptr {result}"));
        Ok(loaded)
    }

    fn gen_intrinsic(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        span: &Span,
    ) -> Result<String, String> {
        match name {
            "addr_of" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'addr_of' requires one place".to_string())?;
                let (address, _) = self.gen_place(&arg.value)?;
                Ok(address)
            }
            "ptr_of" | "slice_ptr" => {
                // `ptr_of(xs)` / `slice_ptr(xs)` extracts the data pointer
                // from a `%LoiSlice` (field 0).
                let arg = args.first().ok_or_else(|| {
                    "LLVM backend: 'ptr_of/slice_ptr' requires one argument".to_string()
                })?;
                let ty = self.infer(&arg.value, None)?;
                let Ty::Slice(_element) = &ty else {
                    return Err(format!(
                        "LLVM backend: 'ptr_of/slice_ptr' expects a slice, found {ty}"
                    ));
                };
                let slice_code = self.gen_expr(&arg.value, Some(&ty))?;
                let result = self.fresh("%ptr.of");
                self.current
                    .line(format!("{result} = extractvalue %LoiSlice {slice_code}, 0"));
                Ok(result)
            }
            "deref" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'deref' requires a pointer".to_string())?;
                let pointer_ty = self.infer(&arg.value, None)?;
                let Ty::Ptr(inner) = pointer_ty else {
                    return Err(format!(
                        "LLVM backend: 'deref' expects a pointer, found {pointer_ty}"
                    ));
                };
                let pointer = self.gen_expr(&arg.value, Some(&Ty::Ptr(inner.clone())))?;
                Ok(self.load_raw(&pointer, &inner))
            }
            "ptr_offset" => {
                let [pointer_arg, offset_arg] = args else {
                    return Err(
                        "LLVM backend: 'ptr_offset' requires a pointer and an offset".to_string(),
                    );
                };
                let pointer_ty = self.infer(&pointer_arg.value, None)?;
                let Ty::Ptr(inner) = &pointer_ty else {
                    return Err(format!(
                        "LLVM backend: 'ptr_offset' expects a pointer, found {pointer_ty}"
                    ));
                };
                let element = self.llvm_type(inner)?;
                let pointer = self.gen_expr(&pointer_arg.value, Some(&pointer_ty))?;
                let index_ty = self.infer(&offset_arg.value, Some(&self.size_ty()))?;
                let index = self.gen_expr(&offset_arg.value, Some(&self.size_ty()))?;
                let index = self.coerce(&index, &index_ty, &self.size_ty())?;
                let result = self.fresh("%ptr.offset");
                let sz = self.size_llvm();
                self.current.line(format!(
                    "{result} = getelementptr {element}, ptr {pointer}, {sz} {index}"
                ));
                Ok(result)
            }
            "ptr_is_null" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'ptr_is_null' requires a pointer".to_string())?;
                let pointer_ty = self.infer(&arg.value, None)?;
                if !matches!(pointer_ty, Ty::Ptr(_)) {
                    return Err(format!(
                        "LLVM backend: 'ptr_is_null' expects a pointer, found {pointer_ty}"
                    ));
                }
                let pointer = self.gen_expr(&arg.value, Some(&pointer_ty))?;
                let result = self.fresh("%ptr.is_null");
                self.current
                    .line(format!("{result} = icmp eq ptr {pointer}, null"));
                Ok(result)
            }
            "ptr_null" => {
                let inner = type_args
                    .first()
                    .ok_or_else(|| {
                        "LLVM backend: 'ptr_null' requires one type argument".to_string()
                    })
                    .and_then(|ty| self.ast_type(ty))?;
                // Typed nulls all lower to the same opaque pointer value.
                let _ = inner;
                Ok("null".to_string())
            }
            "zeroed" => {
                let ty = type_args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'zeroed' requires one type argument".to_string())
                    .and_then(|ty| self.ast_type(ty))?;
                self.zero_value(&ty)
            }
            "callback" => {
                let (decl, _) = self.callback_target(args)?;
                // With opaque pointers, referencing the function symbol is the
                // function pointer value; no bitcast or thunk is needed.
                Ok(format!("@{}", self.function_name(decl)))
            }
            "print" | "eprint" => {
                let arg = args
                    .first()
                    .ok_or_else(|| format!("LLVM backend: '{name}' requires a slice"))?;
                let slice = self.gen_expr(&arg.value, None)?;
                let data = self.fresh("%write.data");
                let length = self.fresh("%write.len");
                self.current
                    .line(format!("{data} = extractvalue %LoiSlice {slice}, 0"));
                self.current
                    .line(format!("{length} = extractvalue %LoiSlice {slice}, 1"));
                let stream = self.load_stream(if name == "print" {
                    "@stdout"
                } else {
                    "@stderr"
                });
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "call {sz} @fwrite(ptr {data}, {sz} 1, {sz} {length}, ptr {stream})"
                    ));
                }
                Ok("void".to_string())
            }
            "assert_eq" => {
                return Err("LLVM backend does not support intrinsic 'assert_eq'".to_string());
            }
            "panic" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'panic' requires a slice".to_string())?;
                let slice = self.gen_expr(&arg.value, None)?;
                let data = self.fresh("%panic.data");
                let length = self.fresh("%panic.len");
                self.current
                    .line(format!("{data} = extractvalue %LoiSlice {slice}, 0"));
                self.current
                    .line(format!("{length} = extractvalue %LoiSlice {slice}, 1"));
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "call void @loi_panic(ptr {data}, {sz} {length}, i64 {}, i64 {})",
                        span.line, span.column
                    ));
                }
                Ok("void".to_string())
            }
            "len" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'len' requires a slice".to_string())?;
                let arg_ty = self.infer(&arg.value, None)?;
                if let Ty::Array(_, size) = arg_ty {
                    return Ok(size.to_string());
                }
                let slice = self.gen_expr(&arg.value, None)?;
                let length = self.fresh("%len");
                self.current
                    .line(format!("{length} = extractvalue %LoiSlice {slice}, 1"));
                Ok(self.widen_size_to_u64(&length))
            }
            "view" => {
                let source = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'view' requires three arguments".to_string())?;
                args.get(2)
                    .ok_or_else(|| "LLVM backend: 'view' requires three arguments".to_string())?;
                let source_ty = self.infer(&source.value, None)?;
                let Ty::Slice(ref element) = source_ty else {
                    return Err("LLVM backend: 'view' requires a slice".to_string());
                };
                let element_size = self.element_size(element)?;
                let source_code = self.gen_expr(&source.value, Some(&source_ty))?;
                let mut values = Vec::new();
                let size_ty = self.size_ty();
                for arg in args.iter().skip(1).take(2) {
                    let inferred = self.infer(&arg.value, Some(&size_ty))?;
                    let code = self.gen_expr(&arg.value, Some(&size_ty))?;
                    values.push(self.coerce(&code, &inferred, &size_ty)?);
                }
                let result = self.fresh("%view.slice");
                {
                    let sz = self.size_llvm();
                    self.current.line(format!(
                        "{result} = call %LoiSlice @loi_view(%LoiSlice {source_code}, {sz} {}, {sz} {}, {sz} {element_size}, i64 {}, i64 {})",
                        values[0], values[1], source.value.span.line, source.value.span.column
                    ));
                }
                Ok(result)
            }
            "print_int" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'print_int' requires a value".to_string())?;
                let inferred = self.infer(&arg.value, Some(&Ty::I64))?;
                let value = self.gen_expr(&arg.value, Some(&Ty::I64))?;
                let value = self.coerce(&value, &inferred, &Ty::I64)?;
                let fmt = self.gep_string("%lld");
                self.current.line(format!(
                    "call i32 (ptr, ...) @printf(ptr {fmt}, i64 {value})"
                ));
                Ok("void".to_string())
            }
            "print_float" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'print_float' requires a value".to_string())?;
                let inferred = self.infer(&arg.value, Some(&Ty::F64))?;
                let value = self.gen_expr(&arg.value, Some(&Ty::F64))?;
                let value = self.coerce(&value, &inferred, &Ty::F64)?;
                self.uses_float_helper = true;
                self.current
                    .line(format!("call void @loi_print_float(double {value})"));
                Ok("void".to_string())
            }
            "printf" => {
                let fmt_arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'printf' requires a format string".to_string())?;
                let ExprKind::String(text) = &fmt_arg.value.kind else {
                    return Err(
                        "LLVM backend: 'printf' format must be a string literal".to_string()
                    );
                };
                let pieces = crate::format::parse_format(text)
                    .map_err(|message| format!("LLVM backend: invalid printf format: {message}"))?;
                let specs = pieces
                    .iter()
                    .filter_map(|piece| match piece {
                        crate::format::FormatPiece::Spec(spec) => Some(spec),
                        crate::format::FormatPiece::Text(_) => None,
                    })
                    .collect::<Vec<_>>();
                if specs.len() != args.len() - 1 {
                    return Err(format!(
                        "LLVM backend: 'printf' format expects {} argument(s), found {}",
                        specs.len(),
                        args.len() - 1
                    ));
                }

                let mut operands = Vec::new();
                for (spec, arg) in specs.iter().zip(args.iter().skip(1)) {
                    use crate::format::FormatKind;
                    let kind = spec.kind().ok_or_else(|| {
                        format!("LLVM backend: unsupported printf conversion '{}'", spec.raw)
                    })?;
                    match kind {
                        FormatKind::SignedInt | FormatKind::UnsignedInt => {
                            let ty = if matches!(spec.length.as_str(), "l" | "ll" | "j" | "z" | "t")
                            {
                                Ty::I64
                            } else {
                                Ty::I32
                            };
                            let inferred = self.infer(&arg.value, Some(&ty))?;
                            let value = self.gen_expr(&arg.value, Some(&ty))?;
                            let value = self.coerce(&value, &inferred, &ty)?;
                            let llvm = self.llvm_type(&ty)?;
                            operands.push(format!("{llvm} {value}"));
                        }
                        FormatKind::Float => {
                            if spec.length == "L" {
                                return Err(
                                    "LLVM backend: '%Lf' needs the C backend for long double"
                                        .to_string(),
                                );
                            }
                            let inferred = self.infer(&arg.value, Some(&Ty::F64))?;
                            let value = self.gen_expr(&arg.value, Some(&Ty::F64))?;
                            let value = self.coerce(&value, &inferred, &Ty::F64)?;
                            operands.push(format!("double {value}"));
                        }
                        FormatKind::Char => {
                            let inferred = self.infer(&arg.value, Some(&Ty::I32))?;
                            let value = self.gen_expr(&arg.value, Some(&Ty::I32))?;
                            let value = self.coerce(&value, &inferred, &Ty::I32)?;
                            operands.push(format!("i32 {value}"));
                        }
                        FormatKind::Str => {
                            let value = self.gen_expr(&arg.value, Some(&Ty::CStr))?;
                            operands.push(format!("ptr {value}"));
                        }
                    }
                }

                let fmt = self.gep_string(text);
                if operands.is_empty() {
                    self.current
                        .line(format!("call i32 (ptr, ...) @printf(ptr {fmt})"));
                } else {
                    self.current.line(format!(
                        "call i32 (ptr, ...) @printf(ptr {}, {})",
                        fmt,
                        operands.join(", ")
                    ));
                }
                Ok("void".to_string())
            }
            "read_line" => {
                self.uses_read_line = true;
                let result = self.fresh("%read_line");
                self.current.line(format!(
                    "{result} = call %LoiSlice @loi_read_line(i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "read_stdin" => {
                self.uses_file_io = true;
                let result = self.fresh("%read_stdin");
                self.current.line(format!(
                    "{result} = call %LoiSlice @loi_read_stdin(i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "read_file" => {
                self.uses_file_io = true;
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'read_file' requires a path".to_string())?;
                let path = self.gen_expr(&arg.value, None)?;
                let result = self.fresh("%read_file");
                self.current.line(format!(
                    "{result} = call %LoiSlice @loi_read_file(%LoiSlice {path}, i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "write_file" => {
                self.uses_file_io = true;
                let path_arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'write_file' requires a path".to_string())?;
                args.get(1)
                    .ok_or_else(|| "LLVM backend: 'write_file' requires data".to_string())?;
                let path = self.gen_expr(&path_arg.value, None)?;
                let data = self.gen_expr(&args[1].value, None)?;
                let result = self.fresh("%write_file");
                self.current.line(format!(
                    "{result} = call i1 @loi_write_file(%LoiSlice {path}, %LoiSlice {data}, i64 {}, i64 {})",
                    span.line, span.column
                ));
                Ok(result)
            }
            "sqrt" | "floor" | "ceil" | "fabs" | "pow" | "fmod" => {
                let mut values = Vec::new();
                for arg in args {
                    values.push(self.gen_expr(&arg.value, Some(&Ty::F64))?);
                }
                self.uses_math.insert(name.to_string());
                let result = self.fresh("%math");
                let operands = values
                    .iter()
                    .map(|value| format!("double {value}"))
                    .collect::<Vec<_>>()
                    .join(", ");
                self.current
                    .line(format!("{result} = call double @{name}({operands})"));
                Ok(result)
            }
            "clock_time" => {
                let result = self.fresh("%clock_time");
                self.current
                    .line(format!("{result} = call i64 @time(ptr null)"));
                Ok(result)
            }
            "sleep_ms" => {
                let arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'sleep_ms' requires milliseconds".to_string())?;
                let inferred = self.infer(&arg.value, Some(&Ty::I32))?;
                let value = self.gen_expr(&arg.value, Some(&Ty::I32))?;
                let value = self.coerce(&value, &inferred, &Ty::I32)?;
                self.uses_sleep_ms = true;
                self.current
                    .line(format!("call void @loi_sleep_ms(i32 {value})"));
                Ok("void".to_string())
            }
            "format" | "fmt::" => {
                let fmt_arg = args
                    .first()
                    .ok_or_else(|| "LLVM backend: 'format' requires a template".to_string())?;
                let ExprKind::String(text) = &fmt_arg.value.kind else {
                    return Err(
                        "LLVM backend: 'format' template must be a string literal".to_string()
                    );
                };
                use crate::format::BracedPiece;
                let pieces = crate::format::parse_braced_format(text)
                    .map_err(|message| format!("LLVM backend: invalid format: {message}"))?;
                let placeholders = pieces
                    .iter()
                    .filter(|piece| matches!(piece, BracedPiece::Placeholder))
                    .count();
                if placeholders != args.len().saturating_sub(1) {
                    return Err(format!(
                        "LLVM backend: 'format' expects {placeholders} argument(s), found {}",
                        args.len().saturating_sub(1)
                    ));
                }

                #[derive(Clone, Copy)]
                enum FormatArgKind {
                    Float,
                    Bool,
                    CStr,
                    ByteSlice,
                    Unsigned,
                    Signed,
                }

                let mut fmt_c = String::new();
                let mut specs: Vec<(FormatArgKind, &Expr)> = Vec::new();
                for piece in &pieces {
                    match piece {
                        BracedPiece::Text(part) => {
                            for ch in part.chars() {
                                if ch == '%' {
                                    fmt_c.push_str("%%");
                                } else {
                                    fmt_c.push(ch);
                                }
                            }
                        }
                        BracedPiece::Placeholder => {
                            let arg = &args[specs.len() + 1].value;
                            let ty = self.infer(arg, None)?.concretize();
                            let (kind, conversion) = if ty.is_float() {
                                (FormatArgKind::Float, "%g")
                            } else if matches!(ty, Ty::Bool) {
                                (FormatArgKind::Bool, "%s")
                            } else if matches!(ty, Ty::CStr) {
                                (FormatArgKind::CStr, "%s")
                            } else if matches!(&ty, Ty::Slice(inner) if inner.as_ref() == &Ty::U8) {
                                (FormatArgKind::ByteSlice, "%.*s")
                            } else if matches!(ty, Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64) {
                                (FormatArgKind::Unsigned, "%llu")
                            } else {
                                (FormatArgKind::Signed, "%lld")
                            };
                            fmt_c.push_str(conversion);
                            specs.push((kind, arg));
                        }
                    }
                }

                let mut operands = Vec::new();
                for (kind, arg) in specs {
                    match kind {
                        FormatArgKind::Float => {
                            let inferred = self.infer(arg, Some(&Ty::F64))?;
                            let value = self.gen_expr(arg, Some(&Ty::F64))?;
                            let value = self.coerce(&value, &inferred, &Ty::F64)?;
                            operands.push(format!("double {value}"));
                        }
                        FormatArgKind::Bool => {
                            let value = self.gen_expr(arg, Some(&Ty::Bool))?;
                            let yes = self.gep_string("true");
                            let no = self.gep_string("false");
                            let selected = self.fresh("%format.bool");
                            self.current.line(format!(
                                "{selected} = select i1 {value}, ptr {yes}, ptr {no}"
                            ));
                            operands.push(format!("ptr {selected}"));
                        }
                        FormatArgKind::CStr => {
                            let inferred = self.infer(arg, Some(&Ty::CStr))?;
                            let value = self.gen_expr(arg, Some(&Ty::CStr))?;
                            let value = self.coerce(&value, &inferred, &Ty::CStr)?;
                            operands.push(format!("ptr {value}"));
                        }
                        FormatArgKind::ByteSlice => {
                            let ty = Ty::Slice(Box::new(Ty::U8));
                            let inferred = self.infer(arg, Some(&ty))?;
                            let value = self.gen_expr(arg, Some(&ty))?;
                            let value = self.coerce(&value, &inferred, &ty)?;
                            let len = self.fresh("%format.len");
                            let data = self.fresh("%format.data");
                            let precision = self.fresh("%format.precision");
                            self.current
                                .line(format!("{len} = extractvalue %LoiSlice {value}, 1"));
                            self.current
                                .line(format!("{data} = extractvalue %LoiSlice {value}, 0"));
                            {
                                let sz = self.size_llvm();
                                if sz == "i64" {
                                    self.current
                                        .line(format!("{precision} = trunc i64 {len} to i32"));
                                } else {
                                    self.current.line(format!("{precision} = add i32 {len}, 0"));
                                }
                            }
                            operands.push(format!("i32 {precision}"));
                            operands.push(format!("ptr {data}"));
                        }
                        FormatArgKind::Unsigned => {
                            let inferred = self.infer(arg, Some(&Ty::U64))?;
                            let value = self.gen_expr(arg, Some(&Ty::U64))?;
                            let value = self.coerce(&value, &inferred, &Ty::U64)?;
                            operands.push(format!("i64 {value}"));
                        }
                        FormatArgKind::Signed => {
                            let inferred = self.infer(arg, Some(&Ty::I64))?;
                            let value = self.gen_expr(arg, Some(&Ty::I64))?;
                            let value = self.coerce(&value, &inferred, &Ty::I64)?;
                            operands.push(format!("i64 {value}"));
                        }
                    }
                }

                let fmt = self.gep_string(&fmt_c);
                let needed = self.fresh("%format.needed");
                let sz = self.size_llvm();
                let measure = if operands.is_empty() {
                    format!(
                        "{needed} = call i32 (ptr, {sz}, ptr, ...) @snprintf(ptr null, {sz} 0, ptr {fmt})"
                    )
                } else {
                    let ops = operands.join(", ");
                    format!(
                        "{needed} = call i32 (ptr, {sz}, ptr, ...) @snprintf(ptr null, {sz} 0, ptr {fmt}, {ops})"
                    )
                };
                self.current.line(measure);
                let size = self.fresh("%format.size");
                let allocation = self.fresh("%format.allocation");
                let data = self.fresh("%format.buffer");
                let sz = self.size_llvm();
                if sz == "i64" {
                    self.current
                        .line(format!("{size} = zext i32 {needed} to i64"));
                } else {
                    self.current.line(format!("{size} = add i32 {needed}, 0"));
                }
                self.current
                    .line(format!("{allocation} = add {sz} {size}, 1"));
                self.current.line(format!(
                    "{data} = call ptr @loi_alloc({sz} {allocation}, i64 {}, i64 {})",
                    span.line, span.column
                ));
                let written = self.fresh("%format.written");
                let write = if operands.is_empty() {
                    format!(
                        "{written} = call i32 (ptr, i64, ptr, ...) @snprintf(ptr {data}, i64 {allocation}, ptr {fmt})"
                    )
                } else {
                    format!(
                        "{written} = call i32 (ptr, i64, ptr, ...) @snprintf(ptr {data}, i64 {allocation}, ptr {fmt}, {})",
                        operands.join(", ")
                    )
                };
                self.current.line(write);
                let _ = written;
                let tagged = self.fresh("%format.tagged");
                self.current.line(format!(
                    "{tagged} = insertvalue %LoiSlice undef, ptr {data}, 0"
                ));
                let result = self.fresh("%format");
                self.current.line(format!(
                    "{result} = insertvalue %LoiSlice {tagged}, i64 {size}, 1"
                ));
                Ok(result)
            }
            _ => Err(format!("LLVM backend does not support intrinsic '{name}'")),
        }
    }

    // --------------------------------------------------------------
    // Type and value helpers
    // --------------------------------------------------------------

    fn ast_type(&self, ty: &Type) -> Result<Ty, String> {
        match ty {
            Type::Named(name, _) => {
                if name == "void" {
                    Ok(Ty::Void)
                } else if let Some(ty) = Ty::from_name(name) {
                    Ok(ty)
                } else if name == "callback" {
                    self.validate_type(ty)?;
                    Ok(Ty::Callback(CallbackSig::fixed()))
                } else if name == "cstr" {
                    self.validate_type(ty)?;
                    Ok(Ty::CStr)
                } else if self.shapes.contains_key(name) {
                    self.validate_type(ty)?;
                    Ok(Ty::Named(name.clone()))
                } else if self.marks.contains_key(name) {
                    self.validate_type(ty)?;
                    Ok(Ty::Mark(name.clone()))
                } else if self.opaques.contains(name) {
                    self.validate_type(ty)?;
                    Ok(Ty::Opaque(name.clone()))
                } else if self.choices.contains_key(name) {
                    self.validate_choice(name)?;
                    Ok(Ty::Choice(name.clone()))
                } else {
                    self.validate_type(ty)?;
                    Ok(Ty::Error)
                }
            }
            Type::Slice(element, _) => {
                self.validate_slice_element(element)?;
                Ok(Ty::Slice(Box::new(self.ast_type(element)?)))
            }
            Type::Never(_) => Ok(Ty::Never),
            Type::Array(array) => {
                self.validate_type(&array.element)?;
                Ok(Ty::Array(
                    Box::new(self.ast_type(&array.element)?),
                    Self::const_int(&*array.size).unwrap_or(0) as u64,
                ))
            }
            Type::Generic(name, args, _) if name == "ptr" => {
                if args.len() != 1 {
                    return Err(
                        "LLVM backend: 'ptr' requires exactly one type argument".to_string()
                    );
                }
                self.validate_type(ty)?;
                Ok(Ty::Ptr(Box::new(self.ast_type(&args[0])?)))
            }
            Type::Generic(_, _, _) => self.validate_type(ty).map(|()| Ty::Error),
            Type::Callback { params, result, .. } => {
                let sig = self.callback_sig(params, result.as_deref())?;
                self.validate_callback_signature(&sig)?;
                Ok(Ty::Callback(sig))
            }
        }
    }

    /// Payload backing layout for a choice. The C11 backend uses a union whose
    /// alignment is the largest payload alignment; an integer array with that
    /// element width gives LLVM the same size and alignment.
    fn choice_layout(&self, name: &str) -> Result<ChoiceLayout, String> {
        let info = self
            .choices
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{name}'"))?;
        let mut max_size = 1i64;
        let mut max_align = 1i64;
        for variant in &info.variants {
            let Some(payload) = &variant.ty else {
                continue;
            };
            let ty = self.ast_type(payload)?;
            let (size, alignment) = self.value_layout(&ty, &mut Vec::new())?;
            max_size = max_size.max(size);
            max_align = max_align.max(alignment);
        }
        let alignment = max_align.max(4);
        let words = (max_size + alignment - 1) / alignment;
        let align_bits = (alignment * 8) as u32;
        Ok(ChoiceLayout {
            backing: format!("[{words} x i{align_bits}]"),
            element: format!("i{align_bits}"),
            words,
        })
    }

    fn llvm_type(&self, ty: &Ty) -> Result<String, String> {
        match ty {
            Ty::I8 | Ty::U8 => Ok("i8".to_string()),
            Ty::I16 | Ty::U16 => Ok("i16".to_string()),
            Ty::I32 | Ty::U32 | Ty::IntLiteral => Ok("i32".to_string()),
            Ty::I64 | Ty::U64 => Ok("i64".to_string()),
            Ty::Bool => Ok("i1".to_string()),
            Ty::F32 => Ok("float".to_string()),
            Ty::F64 | Ty::FloatLiteral => Ok("double".to_string()),
            Ty::Void => Ok("void".to_string()),
            Ty::Never => Ok("void".to_string()),
            Ty::CStr => Ok("ptr".to_string()),
            // `opaque` handles are foreign pointers in the C11 ABI.
            Ty::Opaque(_) => Ok("ptr".to_string()),
            // Raw pointers use LLVM's opaque pointer type; the pointee only
            // matters for indexing and load/store typing.
            Ty::Ptr(_) => Ok("ptr".to_string()),
            // Marks are payload-free tags; C11 emits them as `uint32_t`.
            Ty::Mark(_) => Ok("i32".to_string()),
            Ty::Named(name) if self.shapes.contains_key(name) => Ok(llvm_type_name(name)),
            Ty::Choice(name) => Ok(llvm_type_name(name)),
            Ty::Slice(_) => Ok("%LoiSlice".to_string()),
            Ty::Array(element, size) => Ok(format!("[{size} x {}]", self.llvm_type(element)?)),
            // Callback signatures are checked separately; the LLVM ABI is the
            // same opaque function pointer used by the C11 backend.
            Ty::Callback(_) => Ok("ptr".to_string()),
            other => Err(format!("LLVM backend does not support type '{other}'")),
        }
    }

    fn global_type(&self, name: &str) -> Result<Ty, String> {
        let decl = self
            .globals
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve global '{name}'"))?;
        if let Some(ty) = &decl.ty {
            return self.ast_type(ty);
        }
        if let Ok(ty) = self.infer(&decl.value, None) {
            return Ok(ty.concretize());
        }
        use crate::const_eval::ConstValue;
        Ok(match self.global_values.get(name) {
            Some(ConstValue::Float(_)) => Ty::F64,
            Some(ConstValue::Bool(_)) => Ty::Bool,
            Some(ConstValue::String(_)) => Ty::Slice(Box::new(Ty::U8)),
            Some(ConstValue::CStr(_)) => Ty::CStr,
            Some(ConstValue::Slice { element, .. }) => Ty::Slice(Box::new(element.clone())),
            Some(ConstValue::Array { element, values }) => {
                Ty::Array(Box::new(element.clone()), values.len() as u64)
            }
            Some(ConstValue::Mark { name, .. }) => Ty::Mark(name.clone()),
            Some(ConstValue::Shape { name, .. }) => Ty::Named(name.clone()),
            Some(ConstValue::Choice { name, .. }) => Ty::Choice(name.clone()),
            _ => Ty::I32,
        })
    }

    fn shape_decl(&self, name: &str) -> Option<&InterfaceDecl> {
        self.program.items.iter().find_map(|item| match item {
            Item::Interface(decl) if decl.name == name => Some(decl),
            _ => None,
        })
    }

    /// Natural `(size, alignment)` of a shape without its own `align`
    /// attribute. Nested shapes and choices keep their declared attributes.
    fn natural_shape_layout(&self, name: &str, packed: bool) -> Result<(i64, i64), String> {
        let fields = self
            .shapes
            .get(name)
            .cloned()
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        let mut size = 0;
        let mut alignment = 1;
        for (_, field_type) in fields {
            let field = self.ast_type(&field_type)?;
            let (field_size, field_alignment) = self.value_layout(&field, &mut Vec::new())?;
            if packed {
                size += field_size;
            } else {
                size = Self::align_up(size, field_alignment);
                size += field_size;
                alignment = alignment.max(field_alignment);
            }
        }
        if packed {
            alignment = 1;
        }
        Ok((Self::align_up(size, alignment), alignment))
    }

    /// LLVM type with size zero and alignment `align`, used to raise a struct's
    /// alignment without adding bytes.
    fn zero_aligned_type(align: i64) -> String {
        if align <= 8 {
            format!("[0 x i{}]", align * 8)
        } else {
            format!("[0 x <{} x i64>]", align / 8)
        }
    }

    /// Minimum alignment declared by `with { align: N }` on a shape or choice.
    fn declared_type_alignment(&self, name: &str) -> Option<i64> {
        self.program.items.iter().find_map(|item| match item {
            Item::Interface(decl) if decl.name == name => decl
                .with_attrs
                .as_ref()
                .and_then(|attrs| attrs.int_attr("align")),
            Item::Choice(decl) if decl.name == name => decl
                .with_attrs
                .as_ref()
                .and_then(|attrs| attrs.int_attr("align")),
            _ => None,
        })
    }

    fn type_alignment(&self, ty: &Ty) -> Option<i64> {
        match ty {
            Ty::Named(name) => self.declared_type_alignment(name),
            Ty::Choice(name) => self.declared_type_alignment(name),
            _ => None,
        }
    }

    /// Append `, align N` to every `alloca` of a type that declares a minimum
    /// alignment. LLVM has no type-level alignment attribute, so the alignment
    /// has to be attached to each allocation and global instead.
    fn apply_type_alignments(&self, text: String) -> String {
        let mut aligned = HashMap::new();
        for item in &self.program.items {
            match item {
                Item::Interface(decl) => {
                    if let Some(align) = self.declared_type_alignment(&decl.name) {
                        aligned.insert(llvm_type_name(&decl.name), align);
                    }
                }
                Item::Choice(decl) => {
                    if let Some(align) = self.declared_type_alignment(&decl.name) {
                        aligned.insert(llvm_type_name(&decl.name), align);
                    }
                }
                _ => {}
            }
        }
        if aligned.is_empty() {
            return text;
        }

        let mentions_type = |line: &str, ty: &str| {
            let mut rest = line;
            while let Some(index) = rest.find(ty) {
                let after = &rest[index + ty.len()..];
                let next = after.chars().next();
                if !next.is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_') {
                    return true;
                }
                rest = after;
            }
            false
        };

        let mut out = String::with_capacity(text.len());
        for line in text.split_inclusive('\n') {
            let body = line.trim_end_matches('\n');
            let mut rendered = body.to_string();
            if body.contains(" alloca ") && !body.contains(", align ") {
                for (ty, align) in &aligned {
                    if mentions_type(body, ty) {
                        rendered = format!("{body}, align {align}");
                        break;
                    }
                }
            }
            out.push_str(&rendered);
            if line.ends_with('\n') {
                out.push('\n');
            }
        }
        out
    }

    /// File-scope bindings are emitted as internal globals with the same symbol
    /// shape as the C11 backend. Constant initializers are folded by the shared
    /// const evaluator, so `comptime` values agree across backends.
    fn emit_globals(&self) -> Result<String, String> {
        let mut out = String::new();
        for name in &self.global_order {
            // `Code` values are compile-time only: they are expanded by
            // `splice` before either backend runs and have no runtime
            // representation, so no global slot is emitted for them.
            if let Some(decl) = self.globals.get(name).copied()
                && let Some(ty) = &decl.ty
                && self.ast_type(ty).ok() == Some(crate::types::Ty::Code)
            {
                continue;
            }
            if matches!(
                self.global_values.get(name),
                Some(crate::const_eval::ConstValue::Code(_))
            ) {
                continue;
            }
            let ty = self.global_type(name)?;
            let llvm = self.llvm_type(&ty)?;
            let symbol = format!("@loi_g_{name}");
            let align = self
                .globals
                .get(name)
                .and_then(|decl| decl.with_attrs.as_ref())
                .and_then(|attrs| attrs.int_attr("align"))
                .or_else(|| self.type_alignment(&ty));
            let align = align
                .map(|value| format!(", align {value}"))
                .unwrap_or_default();
            let Some(value) = self.global_values.get(name) else {
                out.push_str(&format!(
                    "{symbol} = internal global {llvm} {}{align}\n",
                    self.zero_value(&ty)?
                ));
                continue;
            };
            let (initializer, arrays) = self.global_const(value, &ty, name)?;
            for array in arrays {
                out.push_str(&array);
                out.push('\n');
            }
            out.push_str(&format!(
                "{symbol} = internal global {llvm} {initializer}{align}\n"
            ));
        }
        if !out.is_empty() {
            out.push('\n');
        }
        Ok(out)
    }

    fn global_const(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
        name: &str,
    ) -> Result<(String, Vec<String>), String> {
        use crate::const_eval::ConstValue;
        match value {
            ConstValue::Void => Ok(("0".to_string(), Vec::new())),
            ConstValue::Int(_) | ConstValue::UInt(_) => {
                Ok((self.const_integer(value, ty)?, Vec::new()))
            }
            ConstValue::Float(number) => Ok((Self::const_float(*number, ty), Vec::new())),
            ConstValue::Bool(flag) => Ok((flag.to_string(), Vec::new())),
            ConstValue::Char(_) => Ok((self.const_integer(value, ty)?, Vec::new())),
            ConstValue::Mark {
                name: mark,
                variant,
            } => {
                let variants = self
                    .marks
                    .get(mark)
                    .ok_or_else(|| format!("LLVM backend could not resolve mark '{mark}'"))?;
                let (_, index) =
                    variants
                        .iter()
                        .find(|(key, _)| key == variant)
                        .ok_or_else(|| {
                            format!("LLVM backend: mark '{mark}' has no variant '{variant}'")
                        })?;
                Ok((index.to_string(), Vec::new()))
            }
            ConstValue::String(text) => {
                let array = format!("@loi_g_{name}.data");
                let definition = format!(
                    "{array} = internal constant [{} x i8] c\"{}\"",
                    text.len() + 1,
                    escape(text)
                );
                Ok((
                    format!("{{ ptr {array}, {} {} }}", self.size_llvm(), text.len()),
                    vec![definition],
                ))
            }
            ConstValue::CStr(text) => {
                let array = format!("@loi_g_{name}.data");
                let definition = format!(
                    "{array} = internal constant [{} x i8] c\"{}\"",
                    text.len() + 1,
                    escape(text)
                );
                Ok((format!("ptr {array}"), vec![definition]))
            }
            ConstValue::Array { .. } => Ok((self.const_scalar(value, ty)?, Vec::new())),
            ConstValue::Slice {
                element,
                values: items,
            } => {
                let element_llvm = self.llvm_type(element)?;
                let values = items
                    .iter()
                    .map(|item| self.typed_const(item, element))
                    .collect::<Result<Vec<_>, _>>()?;
                let array = format!("@loi_g_{name}.data");
                let definition = if values.is_empty() {
                    format!("{array} = internal constant [0 x {element_llvm}] zeroinitializer")
                } else {
                    format!(
                        "{array} = internal constant [{} x {element_llvm}] [{}]",
                        values.len(),
                        values.join(", ")
                    )
                };
                Ok((
                    format!("{{ ptr {array}, {} {} }}", self.size_llvm(), values.len()),
                    vec![definition],
                ))
            }
            ConstValue::Shape {
                name: shape,
                fields,
            } => {
                let declared = self
                    .shapes
                    .get(shape)
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{shape}'"))?;
                let mut values = Vec::new();
                for (field, field_type) in declared {
                    let ty = self.ast_type(field_type)?;
                    let value = fields
                        .iter()
                        .find(|(key, _)| key == field)
                        .map(|(_, value)| value)
                        .ok_or_else(|| {
                            format!("LLVM backend: shape '{shape}' has no field '{field}'")
                        })?;
                    values.push(self.typed_const(value, &ty)?);
                }
                Ok((format!("{{ {} }}", values.join(", ")), Vec::new()))
            }
            ConstValue::Choice { .. } => Ok((self.const_scalar(value, ty)?, Vec::new())),
            ConstValue::Code(_) => Err(format!(
                "LLVM backend does not support global initializer for '{name}'"
            )),
        }
    }

    fn typed_const(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        let llvm = self.llvm_type(ty)?;
        Ok(format!("{} {}", llvm, self.const_scalar(value, ty)?))
    }

    /// Constant choice aggregate. Payloads restricted by the checker are
    /// scalar-like, so their bit pattern can be placed in the integer backing
    /// array. Shape payload constants would need a compile-time bitcast and
    /// stay on the C11 path until such a case appears.
    fn const_choice(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        let ConstValue::Choice {
            name: _,
            variant,
            payload,
        } = value
        else {
            return Err("LLVM backend: expected a choice constant".to_string());
        };
        let Ty::Choice(choice) = ty else {
            return Err("LLVM backend: expected a choice type".to_string());
        };
        let info = self
            .choices
            .get(choice)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
        let entry = info
            .variants
            .iter()
            .find(|candidate| candidate.name == *variant)
            .ok_or_else(|| format!("LLVM backend: choice '{choice}' has no variant '{variant}'"))?;
        let layout = self.choice_layout(choice)?;
        let Some(payload_ast) = &entry.ty else {
            return Err(format!(
                "LLVM backend: payload-free choice variant '{choice}.{variant}' is not supported yet"
            ));
        };
        let payload_ty = self.ast_type(payload_ast)?;
        let payload_word = match (&**payload, &payload_ty) {
            (ConstValue::Float(number), Ty::F32) => format!("{}", (*number as f32).to_bits()),
            (ConstValue::Float(number), _) => format!("{}", number.to_bits()),
            (_, Ty::F32 | Ty::F64 | Ty::FloatLiteral) => {
                return Err("LLVM backend cannot encode this float choice payload".to_string());
            }
            (ConstValue::Bool(flag), Ty::Bool) => u8::from(*flag).to_string(),
            (ConstValue::Mark { name, variant }, Ty::Mark(expected)) => {
                if name != expected {
                    return Err(format!(
                        "LLVM backend: choice payload mark '{name}' does not match '{expected}'"
                    ));
                }
                let variants = self
                    .marks
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve mark '{name}'"))?;
                let (_, index) =
                    variants
                        .iter()
                        .find(|(key, _)| key == variant)
                        .ok_or_else(|| {
                            format!("LLVM backend: mark '{name}' has no variant '{variant}'")
                        })?;
                index.to_string()
            }
            _ => self.const_integer(payload, &payload_ty)?,
        };
        let mut words = vec![format!("{} {}", layout.element, payload_word)];
        words.extend(std::iter::repeat_n(
            format!("{} 0", layout.element),
            layout.words as usize - 1,
        ));
        Ok(format!(
            "{{ i32 {}, {} [{}] }}",
            entry.index,
            layout.backing,
            words.join(", ")
        ))
    }

    fn const_scalar(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        match value {
            ConstValue::Int(_) | ConstValue::UInt(_) => self.const_integer(value, ty),
            ConstValue::Float(number) => Ok(Self::const_float(*number, ty)),
            ConstValue::Bool(flag) => Ok(flag.to_string()),
            ConstValue::Mark { name, variant } => {
                let variants = self
                    .marks
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve mark '{name}'"))?;
                let (_, index) =
                    variants
                        .iter()
                        .find(|(key, _)| key == variant)
                        .ok_or_else(|| {
                            format!("LLVM backend: mark '{name}' has no variant '{variant}'")
                        })?;
                Ok(index.to_string())
            }
            ConstValue::Choice { .. } => self.const_choice(value, ty),
            ConstValue::Array { element, values } => {
                let element_llvm = self.llvm_type(element)?;
                let items = values
                    .iter()
                    .map(|item| self.typed_const(item, element))
                    .collect::<Result<Vec<_>, _>>()?;
                if items.is_empty() {
                    Ok("zeroinitializer".to_string())
                } else {
                    let _ = element_llvm;
                    Ok(format!("[{}]", items.join(", ")))
                }
            }
            _ => Err("LLVM backend does not support this global initializer".to_string()),
        }
    }

    /// LLVM literal floats need a decimal point or exponent; Rust's `Display`
    /// prints integral values as bare integers (for example `55`), which clang
    /// rejects in a `double` constant. `float` constants must also be exactly
    /// representable, so they are emitted as the canonical bit pattern used by
    /// clang for C11 `0.86f` literals.
    fn const_float(number: f64, ty: &Ty) -> String {
        if *ty == Ty::F32 {
            let value = number as f32;
            if value.is_nan() {
                return "nan".to_string();
            }
            if value.is_infinite() {
                return if value.is_sign_negative() {
                    "-inf".to_string()
                } else {
                    "inf".to_string()
                };
            }
            return format!("0x{:016X}", (value as f64).to_bits());
        }
        if number.is_nan() {
            return "nan".to_string();
        }
        if number.is_infinite() {
            return if number.is_sign_negative() {
                "-inf".to_string()
            } else {
                "inf".to_string()
            };
        }
        normalize_float_text(number.to_string())
    }

    fn const_integer(
        &self,
        value: &crate::const_eval::ConstValue,
        ty: &Ty,
    ) -> Result<String, String> {
        use crate::const_eval::ConstValue;
        let raw = match value {
            ConstValue::Int(number) => *number as u128,
            ConstValue::UInt(number) => *number,
            _ => return Err("LLVM backend: expected an integer constant".to_string()),
        };
        let bits = match ty {
            Ty::I8 | Ty::U8 => 8,
            Ty::I16 | Ty::U16 => 16,
            Ty::I32 | Ty::U32 | Ty::Mark(_) => 32,
            _ => 64,
        };
        let masked = if bits == 64 {
            raw
        } else {
            raw & ((1u128 << bits) - 1)
        };
        Ok(masked.to_string())
    }

    /// Evaluate a constant integer expression. Returns None if not a constant.
    fn const_int(expr: &crate::ast::Expr) -> Option<i128> {
        match &expr.kind {
            crate::ast::ExprKind::Int(text) => crate::ast::parse_integer_literal(text),
            crate::ast::ExprKind::Unary {
                op: crate::ast::UnaryOp::Neg,
                operand,
            } => Some(Self::const_int(operand)?.saturating_neg()),
            crate::ast::ExprKind::Binary { op, left, right } => {
                let left = Self::const_int(left)?;
                let right = Self::const_int(right)?;
                match op {
                    crate::ast::BinaryOp::Add => {
                        Some(left.checked_add(right).unwrap_or(if right >= 0 {
                            i128::MAX
                        } else {
                            i128::MIN
                        }))
                    }
                    crate::ast::BinaryOp::Sub => {
                        Some(left.checked_sub(right).unwrap_or(if right < 0 {
                            i128::MAX
                        } else {
                            i128::MIN
                        }))
                    }
                    crate::ast::BinaryOp::Mul => Some(left.checked_mul(right).unwrap_or(
                        if (left < 0) ^ (right < 0) {
                            i128::MIN
                        } else {
                            i128::MAX
                        },
                    )),
                    crate::ast::BinaryOp::Div => {
                        if right == 0 {
                            None
                        } else {
                            Some(
                                left.checked_div(right)
                                    .unwrap_or(if (left < 0) ^ (right < 0) {
                                        i128::MIN
                                    } else {
                                        i128::MAX
                                    }),
                            )
                        }
                    }
                    crate::ast::BinaryOp::Mod => {
                        if right == 0 {
                            None
                        } else {
                            Some(left.checked_rem(right).unwrap_or(0))
                        }
                    }
                    crate::ast::BinaryOp::BitAnd => Some(left & right),
                    crate::ast::BinaryOp::BitOr => Some(left | right),
                    crate::ast::BinaryOp::BitXor => Some(left ^ right),
                    crate::ast::BinaryOp::Shl => {
                        if !(0..128).contains(&right) {
                            None
                        } else {
                            Some(left.wrapping_shl(right as u32))
                        }
                    }
                    crate::ast::BinaryOp::Shr => {
                        if !(0..128).contains(&right) {
                            None
                        } else {
                            Some(left.wrapping_shr(right as u32))
                        }
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn shape_field(&self, name: &str, field: &str) -> Result<(usize, Ty), String> {
        let fields = self
            .shapes
            .get(name)
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        let index = fields
            .iter()
            .position(|(key, _)| key == field)
            .ok_or_else(|| format!("LLVM backend: shape '{name}' has no field '{field}'"))?;
        Ok((index, self.ast_type(&fields[index].1)?))
    }

    fn zero_value(&self, ty: &Ty) -> Result<String, String> {
        match ty {
            Ty::Bool => Ok("false".to_string()),
            Ty::F32 | Ty::F64 | Ty::FloatLiteral => Ok("0.0".to_string()),
            Ty::Slice(_) => Ok(format!("{{ ptr null, {} 0 }}", self.size_llvm())),
            Ty::Array(_, _) => Ok("zeroinitializer".to_string()),
            Ty::Callback(_) | Ty::CStr | Ty::Opaque(_) | Ty::Ptr(_) => Ok("null".to_string()),
            Ty::Mark(_) => Ok("0".to_string()),
            Ty::Named(name) if self.shapes.contains_key(name) => Ok("zeroinitializer".to_string()),
            Ty::Choice(_) => Ok("zeroinitializer".to_string()),
            _ if ty.is_integer() => Ok("0".to_string()),
            other => Err(format!(
                "LLVM backend cannot make a zero value for '{other}'"
            )),
        }
    }

    /// Byte size of a slice element. Scalars and scalar-only shapes have a
    /// static layout that matches the C11 backend.
    fn element_size(&self, ty: &Ty) -> Result<i64, String> {
        Ok(self.value_layout(ty, &mut Vec::new())?.0)
    }

    /// `(size, alignment)` of a value stored in an LLVM slice. The rules mirror
    /// the C11 struct layout for the scalar subset accepted by
    /// `validate_slice_element`.
    fn value_layout(&self, ty: &Ty, seen: &mut Vec<String>) -> Result<(i64, i64), String> {
        let layout = match ty {
            Ty::Bool | Ty::I8 | Ty::U8 => (1, 1),
            Ty::I16 | Ty::U16 => (2, 2),
            Ty::I32 | Ty::U32 | Ty::IntLiteral | Ty::F32 | Ty::Mark(_) => (4, 4),
            Ty::I64 | Ty::U64 | Ty::F64 | Ty::FloatLiteral => (8, 8),
            Ty::Opaque(_) | Ty::CStr | Ty::Callback(_) | Ty::Ptr(_) => {
                let pointer = (self.target.size_bits() / 8) as i64;
                (pointer, pointer)
            }
            Ty::Slice(_) => {
                let pointer = (self.target.size_bits() / 8) as i64;
                (pointer * 2, pointer)
            }
            Ty::Array(element, size) => {
                let (element_size, element_alignment) = self.value_layout(element, seen)?;
                (element_size * *size as i64, element_alignment)
            }
            Ty::Named(name) if self.shapes.contains_key(name) => {
                if seen.iter().any(|entry| entry == name) {
                    return Err(format!(
                        "LLVM backend cannot size recursive shape '{name}' for a slice"
                    ));
                }
                seen.push(name.clone());
                let fields = self
                    .shapes
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                let packed = self
                    .shape_decl(name)
                    .and_then(|decl| decl.with_attrs.as_ref())
                    .and_then(|attrs| attrs.bool_attr("packed"))
                    .unwrap_or(false);
                let mut size = 0;
                let mut alignment = 1;
                for (_, field_type) in fields {
                    let field = self.ast_type(&field_type)?;
                    let (field_size, field_alignment) = self.value_layout(&field, seen)?;
                    if packed {
                        size += field_size;
                    } else {
                        size = Self::align_up(size, field_alignment);
                        size += field_size;
                        alignment = alignment.max(field_alignment);
                    }
                }
                if packed {
                    // A packed struct has alignment 1 regardless of its fields.
                    alignment = 1;
                }
                if let Some(align) = self.declared_type_alignment(name) {
                    alignment = alignment.max(align);
                }
                seen.pop();
                (Self::align_up(size, alignment), alignment)
            }
            Ty::Choice(name) => {
                if seen.iter().any(|entry| entry == name) {
                    return Err(format!(
                        "LLVM backend cannot size recursive choice '{name}' for a slice"
                    ));
                }
                seen.push(name.clone());
                let info = self
                    .choices
                    .get(name)
                    .ok_or_else(|| format!("LLVM backend could not resolve choice '{name}'"))?;
                let mut payload_size = 1i64;
                let mut payload_align = 1i64;
                for variant in &info.variants {
                    let Some(payload) = &variant.ty else {
                        continue;
                    };
                    let ty = self.ast_type(payload)?;
                    let (size, alignment) = self.value_layout(&ty, seen)?;
                    payload_size = payload_size.max(size);
                    payload_align = payload_align.max(alignment);
                }
                seen.pop();
                // The tag is an i32, so a choice is always at least 4-byte
                // aligned. Payloads may declare a larger alignment.
                let alignment = payload_align.max(4);
                let offset = Self::align_up(4, alignment);
                let words = (payload_size + alignment - 1) / alignment;
                (
                    Self::align_up(offset + words * alignment, alignment),
                    alignment,
                )
            }
            other => {
                return Err(format!(
                    "LLVM backend does not support slice element type '{other}'"
                ));
            }
        };
        Ok(layout)
    }

    fn align_up(value: i64, alignment: i64) -> i64 {
        (value + alignment - 1) / alignment * alignment
    }

    fn clone_suffix(&self, ty: &Ty) -> String {
        let raw = match ty {
            Ty::Slice(element) => format!("slice_{}", self.clone_suffix(element)),
            other => other.to_string(),
        };
        raw.chars()
            .map(|ch| {
                if ch.is_ascii_alphanumeric() {
                    ch.to_ascii_lowercase()
                } else {
                    '_'
                }
            })
            .collect()
    }

    fn clone_helper_name(&self, ty: &Ty) -> String {
        format!("loi_clone_{}", self.clone_suffix(ty))
    }

    fn ty_contains_slice(&self, ty: &Ty) -> bool {
        self.ty_contains_slice_seen(ty, &mut Vec::new())
    }

    fn ty_contains_slice_seen(&self, ty: &Ty, seen: &mut Vec<String>) -> bool {
        match ty {
            Ty::Slice(_) => true,
            Ty::Array(element, _) => self.ty_contains_slice_seen(element, seen),
            Ty::Named(name) if self.shapes.contains_key(name) && !seen.contains(name) => {
                seen.push(name.clone());
                let found = self.shapes.get(name).is_some_and(|fields| {
                    fields.iter().any(|(_, field)| {
                        self.ty_contains_slice_seen(
                            &self.ast_type(field).unwrap_or(Ty::Error),
                            seen,
                        )
                    })
                });
                seen.pop();
                found
            }
            _ => false,
        }
    }

    fn collect_clone_types(&self, ty: &Ty, out: &mut Vec<Ty>) {
        if !self.ty_contains_slice(ty)
            || out
                .iter()
                .any(|entry| self.clone_helper_name(entry) == self.clone_helper_name(ty))
        {
            return;
        }
        out.push(ty.clone());
        match ty {
            Ty::Slice(element) => self.collect_clone_types(element, out),
            Ty::Array(element, _) => self.collect_clone_types(element, out),
            Ty::Named(name) => {
                if let Some(fields) = self.shapes.get(name) {
                    for (_, field) in fields {
                        self.collect_clone_types(&self.ast_type(field).unwrap_or(Ty::Error), out);
                    }
                }
            }
            _ => {}
        }
    }

    fn clone_signature(&self, ty: &Ty) -> Result<(String, String), String> {
        match ty {
            Ty::Slice(_) => Ok((
                "%LoiSlice".to_string(),
                "%LoiSlice %src, i64 %line, i64 %column".to_string(),
            )),
            Ty::Named(name) if self.shapes.contains_key(name) => Ok((
                llvm_type_name(name),
                "ptr %src, i64 %line, i64 %column".to_string(),
            )),
            Ty::Array(_, _) => Ok((
                self.llvm_type(ty)?,
                "ptr %src, i64 %line, i64 %column".to_string(),
            )),
            other => Err(format!(
                "LLVM backend cannot build a clone helper for '{other}'"
            )),
        }
    }

    /// Emit deep-clone helpers for every owned slice reachable from `ty`. The
    /// declarations are emitted before function bodies and the definitions
    /// after the shared slice runtime, matching the C11 helper contract.
    fn ensure_clone_helper(&mut self, ty: &Ty) -> Result<(), String> {
        if !self.ty_contains_slice(ty) {
            return Ok(());
        }
        let mut types = Vec::new();
        self.collect_clone_types(ty, &mut types);
        let mut pending = Vec::new();
        for item in types {
            let name = self.clone_helper_name(&item);
            if self.clone_helpers_emitted.insert(name.clone()) {
                pending.push((item, name));
            }
        }
        for (item, name) in pending {
            let definition = self.clone_definition(&item, &name)?;
            self.clone_definitions.push_str(&definition);
            self.clone_definitions.push('\n');
        }
        Ok(())
    }

    fn clone_definition(&self, ty: &Ty, name: &str) -> Result<String, String> {
        let (result, params) = self.clone_signature(ty)?;
        let mut lines = vec![
            format!("define {result} @{name}({params}) {{"),
            "entry:".to_string(),
        ];
        match ty {
            Ty::Slice(element) => {
                let element_llvm = self.llvm_type(element)?;
                let element_size = self.element_size(element)?;
                let sz = self.size_llvm();
                lines.push("%len = extractvalue %LoiSlice %src, 1".to_string());
                lines.push(format!(
                    "%result = call %LoiSlice @loi_alloc_slice({sz} %len, {sz} {element_size}, i64 %line, i64 %column)"
                ));
                lines.push("%out = extractvalue %LoiSlice %result, 0".to_string());
                lines.push("%in = extractvalue %LoiSlice %src, 0".to_string());
                if self.ty_contains_slice(element) {
                    let helper = self.clone_helper_name(element);
                    lines.push(format!("%i = alloca {sz}"));
                    lines.push(format!("store {sz} 0, ptr %i"));
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.cond:".to_string());
                    lines.push(format!("%at = load {sz}, ptr %i"));
                    lines.push(format!("%more = icmp ult {sz} %at, %len"));
                    lines.push("br i1 %more, label %clone.body, label %clone.end".to_string());
                    lines.push("clone.body:".to_string());
                    lines.push(format!(
                        "%src.elem = getelementptr {element_llvm}, ptr %in, {sz} %at"
                    ));
                    lines.push(format!(
                        "%dst.elem = getelementptr {element_llvm}, ptr %out, {sz} %at"
                    ));
                    let argument = if matches!(&**element, Ty::Slice(_)) {
                        lines.push(format!("%value = load {element_llvm}, ptr %src.elem"));
                        format!("{element_llvm} %value")
                    } else {
                        "ptr %src.elem".to_string()
                    };
                    lines.push(format!(
                        "%cloned = call {element_llvm} @{helper}({argument}, i64 %line, i64 %column)"
                    ));
                    lines.push(format!("store {element_llvm} %cloned, ptr %dst.elem"));
                    lines.push(format!("%next = add {sz} %at, 1"));
                    lines.push(format!("store {sz} %next, ptr %i"));
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.end:".to_string());
                } else {
                    lines.push(format!("%bytes = mul {sz} %len, {element_size}"));
                    lines.push(format!("call ptr @memcpy(ptr %out, ptr %in, {sz} %bytes)"));
                }
                lines.push("ret %LoiSlice %result".to_string());
            }
            Ty::Array(element, size) => {
                let llvm = self.llvm_type(ty)?;
                let element_llvm = self.llvm_type(element)?;
                lines.push(format!("%result = alloca {llvm}"));
                if self.ty_contains_slice(element) {
                    let helper = self.clone_helper_name(element);
                    lines.push("%i = alloca i64".to_string());
                    lines.push("store i64 0, ptr %i".to_string());
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.cond:".to_string());
                    lines.push("%at = load i64, ptr %i".to_string());
                    lines.push(format!("%more = icmp ult i64 %at, {size}"));
                    lines.push("br i1 %more, label %clone.body, label %clone.end".to_string());
                    lines.push("clone.body:".to_string());
                    lines.push(format!(
                        "%src.elem = getelementptr {element_llvm}, ptr %src, i64 %at"
                    ));
                    lines.push(format!(
                        "%dst.elem = getelementptr {element_llvm}, ptr %result, i64 %at"
                    ));
                    let argument = if matches!(&**element, Ty::Slice(_)) {
                        lines.push(format!("%value = load {element_llvm}, ptr %src.elem"));
                        format!("{element_llvm} %value")
                    } else {
                        "ptr %src.elem".to_string()
                    };
                    lines.push(format!(
                        "%cloned = call {element_llvm} @{helper}({argument}, i64 %line, i64 %column)"
                    ));
                    lines.push(format!("store {element_llvm} %cloned, ptr %dst.elem"));
                    lines.push("%next = add i64 %at, 1".to_string());
                    lines.push("store i64 %next, ptr %i".to_string());
                    lines.push("br label %clone.cond".to_string());
                    lines.push("clone.end:".to_string());
                } else {
                    lines.push(format!("%value = load {llvm}, ptr %src"));
                    lines.push(format!("store {llvm} %value, ptr %result"));
                }
                lines.push(format!("%done = load {llvm}, ptr %result"));
                lines.push(format!("ret {llvm} %done"));
            }
            Ty::Named(name) => {
                let llvm = self.llvm_type(ty)?;
                let fields = self
                    .shapes
                    .get(name)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
                lines.push(format!("%result = alloca {llvm}"));
                for (index, (_, field_type)) in fields.iter().enumerate() {
                    let field = self.ast_type(field_type)?;
                    let field_llvm = self.llvm_type(&field)?;
                    lines.push(format!(
                        "%src.field.{index} = getelementptr {llvm}, ptr %src, i32 0, i32 {index}"
                    ));
                    lines.push(format!(
                        "%dst.field.{index} = getelementptr {llvm}, ptr %result, i32 0, i32 {index}"
                    ));
                    if self.ty_contains_slice(&field) {
                        let helper = self.clone_helper_name(&field);
                        let argument = if matches!(field, Ty::Slice(_)) {
                            lines.push(format!(
                                "%value.{index} = load {field_llvm}, ptr %src.field.{index}"
                            ));
                            format!("{field_llvm} %value.{index}")
                        } else {
                            format!("ptr %src.field.{index}")
                        };
                        lines.push(format!(
                            "%cloned.{index} = call {field_llvm} @{helper}({argument}, i64 %line, i64 %column)"
                        ));
                        lines.push(format!(
                            "store {field_llvm} %cloned.{index}, ptr %dst.field.{index}"
                        ));
                    } else {
                        lines.push(format!(
                            "%value.{index} = load {field_llvm}, ptr %src.field.{index}"
                        ));
                        lines.push(format!(
                            "store {field_llvm} %value.{index}, ptr %dst.field.{index}"
                        ));
                    }
                }
                lines.push(format!("%done = load {llvm}, ptr %result"));
                lines.push(format!("ret {llvm} %done"));
            }
            other => {
                return Err(format!(
                    "LLVM backend cannot build a clone helper for '{other}'"
                ));
            }
        }
        lines.push("}".to_string());
        Ok(lines.join("\n"))
    }

    fn declared_return(&self, decl: &FunctionDecl) -> Ty {
        match &decl.return_type {
            Some(ty) => self.ast_type(ty).unwrap_or(Ty::Void),
            None => Ty::Void,
        }
    }

    /// `main` always has a C-compatible `i32` result, even when the Loi flow
    /// omits its return type; the driver then returns zero.
    fn signature_return(&self, decl: &FunctionDecl) -> Ty {
        let declared = self.declared_return(decl);
        if decl.name == "main" && declared == Ty::Void {
            Ty::I32
        } else {
            declared
        }
    }

    /// A variadic parameter is declared with its element type, but its flow
    /// body receives the collected arguments as a `%LoiSlice`, matching C11.
    fn param_ty(&self, param: &Param) -> Result<Ty, String> {
        let ty = self.ast_type(&param.ty)?;
        if param.variadic {
            Ok(Ty::Slice(Box::new(ty)))
        } else {
            Ok(ty)
        }
    }

    fn function_name(&self, decl: &FunctionDecl) -> String {
        if decl.name == "main" {
            return "main".to_string();
        }
        if let Some(exported) = crate::attributes::export_name(&decl.attributes) {
            return exported;
        }
        if decl.external {
            return decl
                .link_name
                .clone()
                .unwrap_or_else(|| sanitize(&decl.name));
        }
        format!("loi_fn_{}", sanitize(&decl.name))
    }

    /// Calling convention family used for by-value records. Untargeted IR is
    /// compiled by the host clang, so the host architecture picks the rules.
    /// wasm32 has no by-value record ABI without multivalue, so generated
    /// bindings keep their shim there.
    fn native_abi_arch(&self) -> Result<crate::abi::Arch, String> {
        if self.target.is_wasm32() {
            return Err(
                "LLVM backend: records passed by value to extern flows need a C shim on wasm32"
                    .to_string(),
            );
        }
        Ok(self.target.arch())
    }

    /// Classify a shape for a by-value extern parameter or return.
    fn record_abi(&self, name: &str) -> Result<crate::abi::AggregateAbi, String> {
        let ty = Ty::Named(name.to_string());
        let (size, align) = self.value_layout(&ty, &mut Vec::new())?;
        let mut fields = Vec::new();
        self.flatten_record_fields(name, 0, &mut fields)?;
        crate::abi::classify(self.native_abi_arch()?, size as u32, align as u32, &fields)
    }

    /// Flatten a scalar-only record into ABI leaf fields at absolute byte
    /// offsets. Packed or over-aligned shapes are rejected: their layout (and
    /// sometimes their ABI class) differs enough that the shim remains safer.
    fn flatten_record_fields(
        &self,
        name: &str,
        base: u32,
        out: &mut Vec<crate::abi::Field>,
    ) -> Result<(), String> {
        if let Some(decl) = self.shape_decl(name)
            && let Some(attrs) = &decl.with_attrs
            && (attrs.bool_attr("packed") == Some(true) || attrs.int_attr("align").is_some())
        {
            return Err(format!(
                "LLVM backend: shape '{name}' with 'packed'/'align' needs a C shim for by-value extern calls"
            ));
        }
        let fields = self
            .shapes
            .get(name)
            .cloned()
            .ok_or_else(|| format!("LLVM backend could not resolve shape '{name}'"))?;
        let mut offset = base;
        for (_, field_type) in fields {
            let ty = self.ast_type(&field_type)?;
            let (size, align) = self.value_layout(&ty, &mut Vec::new())?;
            offset = Self::align_up(offset as i64, align) as u32;
            self.flatten_record_field(&ty, offset, out)?;
            offset += size as u32;
        }
        Ok(())
    }

    fn flatten_record_field(
        &self,
        ty: &Ty,
        offset: u32,
        out: &mut Vec<crate::abi::Field>,
    ) -> Result<(), String> {
        use crate::abi::{Field, FieldClass};
        match ty {
            Ty::Named(name) if self.shapes.contains_key(name) => {
                return self.flatten_record_fields(name, offset, out);
            }
            Ty::Choice(name) => {
                return Err(format!(
                    "LLVM backend: union '{name}' passed by value needs a C shim"
                ));
            }
            Ty::Slice(_) => {
                return Err(
                    "LLVM backend: slice fields in a by-value record need a C shim".to_string(),
                );
            }
            _ => {}
        }
        let (size, _) = self.value_layout(ty, &mut Vec::new())?;
        if size == 0 {
            return Ok(());
        }
        let class = match ty {
            Ty::F32 | Ty::F64 | Ty::FloatLiteral => FieldClass::Float,
            _ => FieldClass::Integer,
        };
        out.push(Field {
            offset,
            size: size as u32,
            class,
        });
        Ok(())
    }

    fn extern_value_abi(&self, ty: &Ty) -> Result<ExternValueAbi, String> {
        match ty {
            Ty::Array(..) => {
                // C array parameters decay to pointers in the extern ABI.
                Ok(ExternValueAbi::Plain("ptr".to_string()))
            }
            Ty::Named(name) if self.shapes.contains_key(name) => Ok(ExternValueAbi::Aggregate {
                llvm: self.llvm_type(ty)?,
                abi: self.record_abi(name)?,
            }),
            Ty::Choice(_) => Err(
                "LLVM backend: unions/choices passed by value to extern flows need a C shim"
                    .to_string(),
            ),
            _ => Ok(ExternValueAbi::Plain(self.llvm_type(ty)?)),
        }
    }

    fn extern_abi(&self, decl: &FunctionDecl) -> Result<ExternAbi, String> {
        let ret = self.extern_value_abi(&self.signature_return(decl))?;
        let mut params = Vec::with_capacity(decl.params.len());
        for param in &decl.params {
            if param.direction != Direction::In {
                params.push(ExternValueAbi::Plain("ptr".to_string()));
            } else if param.variadic {
                params.push(ExternValueAbi::Plain("%LoiSlice".to_string()));
            } else if let Some("data") = param.c_pass.as_deref() {
                // `c_pass: "data"`: pass the slice buffer pointer (ptr) instead
                // of the full %LoiSlice struct.
                params.push(ExternValueAbi::Plain("ptr".to_string()));
            } else {
                let ty = self.ast_type(&param.ty)?;
                params.push(self.extern_value_abi(&ty)?);
            }
        }
        Ok(ExternAbi { ret, params })
    }

    /// Render an extern declaration with the coerced C ABI types.
    fn extern_declaration_text(&self, decl: &FunctionDecl) -> Result<String, String> {
        let abi = self.extern_abi(decl)?;
        let name = self.function_name(decl);
        let mut operands: Vec<String> = Vec::new();
        let return_ty = match &abi.ret {
            ExternValueAbi::Plain(ty) => ty.clone(),
            ExternValueAbi::Aggregate { llvm, abi } => match &abi.ret {
                crate::abi::Ret::Struct => llvm.clone(),
                crate::abi::Ret::Piece(piece) => piece.call.clone(),
                crate::abi::Ret::Pair { first, second } => {
                    format!("{{ {}, {} }}", first.call, second.call)
                }
                crate::abi::Ret::Int16 { .. } => "[2 x i64]".to_string(),
                crate::abi::Ret::Indirect => {
                    operands.push(format!("ptr sret({llvm}) align {}", abi.align));
                    "void".to_string()
                }
            },
        };
        for value in &abi.params {
            match value {
                ExternValueAbi::Plain(ty) => operands.push(ty.clone()),
                ExternValueAbi::Aggregate { llvm, abi } => match &abi.param {
                    crate::abi::Param::Direct(pieces) => {
                        operands.extend(pieces.iter().map(|piece| piece.call.clone()));
                    }
                    crate::abi::Param::Int8 { .. } => operands.push("i64".to_string()),
                    crate::abi::Param::Int16 { .. } => operands.push("[2 x i64]".to_string()),
                    crate::abi::Param::Hfa {
                        element_size,
                        count,
                    } => {
                        let element = if *element_size == 4 {
                            "float"
                        } else {
                            "double"
                        };
                        operands.push(format!("[{count} x {element}] alignstack(8)"));
                    }
                    crate::abi::Param::Indirect { byval: true } => {
                        operands.push(format!("ptr byval({llvm}) align {}", abi.align));
                    }
                    crate::abi::Param::Indirect { byval: false } => {
                        operands.push("ptr".to_string());
                    }
                },
            }
        }
        Ok(format!(
            "declare {return_ty} @{name}({})\n",
            operands.join(", ")
        ))
    }

    fn spill_record(&mut self, llvm: &str, value: &str) -> String {
        let slot = self.fresh("%abi.arg");
        self.current.line(format!("{slot} = alloca {llvm}"));
        self.current
            .line(format!("store {llvm} {value}, ptr {slot}"));
        slot
    }

    fn byte_pointer(&mut self, address: &str, offset: u32) -> String {
        if offset == 0 {
            return address.to_string();
        }
        let pointer = self.fresh("%abi.ptr");
        self.current.line(format!(
            "{pointer} = getelementptr i8, ptr {address}, i64 {offset}"
        ));
        pointer
    }

    fn lower_aggregate_param(
        &mut self,
        llvm: &str,
        abi: &crate::abi::AggregateAbi,
        address: &str,
    ) -> Result<Vec<String>, String> {
        let mut operands = Vec::new();
        match &abi.param {
            crate::abi::Param::Direct(pieces) => {
                for piece in pieces {
                    let pointer = self.byte_pointer(address, piece.offset);
                    let value = self.fresh("%abi.piece");
                    self.current.line(format!(
                        "{value} = load {}, ptr {pointer}",
                        piece.load.llvm()
                    ));
                    operands.push(format!("{} {value}", piece.call));
                }
            }
            crate::abi::Param::Int8 { size } => {
                let width = size * 8;
                let value = self.fresh("%abi.int");
                self.current
                    .line(format!("{value} = load i{width}, ptr {address}"));
                if width == 64 {
                    operands.push(format!("i64 {value}"));
                } else {
                    let extended = self.fresh("%abi.ext");
                    self.current
                        .line(format!("{extended} = zext i{width} {value} to i64"));
                    operands.push(format!("i64 {extended}"));
                }
            }
            crate::abi::Param::Int16 { size } => {
                let array = self.fresh("%abi.arr");
                self.current.line(format!("{array} = alloca [2 x i64]"));
                self.current
                    .line(format!("store [2 x i64] zeroinitializer, ptr {array}"));
                self.current.line(format!(
                    "call void @llvm.memcpy.p0.p0.{sz}(ptr {array}, ptr {address}, {sz} {size}, i1 false)",
                    sz = self.size_llvm()
                ));
                let value = self.fresh("%abi.pair");
                self.current
                    .line(format!("{value} = load [2 x i64], ptr {array}"));
                operands.push(format!("[2 x i64] {value}"));
            }
            crate::abi::Param::Hfa {
                element_size,
                count,
            } => {
                let element = if *element_size == 4 {
                    "float"
                } else {
                    "double"
                };
                let array = format!("[{count} x {element}]");
                let value = self.fresh("%abi.hfa");
                self.current
                    .line(format!("{value} = load {array}, ptr {address}"));
                operands.push(format!("{array} alignstack(8) {value}"));
            }
            crate::abi::Param::Indirect { byval } => {
                if *byval {
                    operands.push(format!("ptr byval({llvm}) align {} {address}", abi.align));
                } else {
                    operands.push(format!("ptr {address}"));
                }
            }
        }
        Ok(operands)
    }

    fn store_aggregate_return(
        &mut self,
        llvm: &str,
        abi: &crate::abi::AggregateAbi,
        slot: &str,
        returned: &str,
    ) -> Result<(), String> {
        match &abi.ret {
            crate::abi::Ret::Struct => {
                self.current
                    .line(format!("store {llvm} {returned}, ptr {slot}"));
            }
            crate::abi::Ret::Piece(piece) => {
                let pointer = self.byte_pointer(slot, piece.offset);
                self.current
                    .line(format!("store {} {returned}, ptr {pointer}", piece.call));
            }
            crate::abi::Ret::Pair { first, second } => {
                let literal = format!("{{ {}, {} }}", first.call, second.call);
                let first_value = self.fresh("%abi.first");
                self.current.line(format!(
                    "{first_value} = extractvalue {literal} {returned}, 0"
                ));
                let first_pointer = self.byte_pointer(slot, first.offset);
                self.current.line(format!(
                    "store {} {first_value}, ptr {first_pointer}",
                    first.call
                ));
                let second_value = self.fresh("%abi.second");
                self.current.line(format!(
                    "{second_value} = extractvalue {literal} {returned}, 1"
                ));
                let second_pointer = self.byte_pointer(slot, second.offset);
                self.current.line(format!(
                    "store {} {second_value}, ptr {second_pointer}",
                    second.call
                ));
            }
            crate::abi::Ret::Int16 { size } => {
                let temporary = self.fresh("%abi.ret16");
                self.current.line(format!("{temporary} = alloca [2 x i64]"));
                self.current
                    .line(format!("store [2 x i64] {returned}, ptr {temporary}"));
                self.current.line(format!(
                    "call void @llvm.memcpy.p0.p0.{sz}(ptr {slot}, ptr {temporary}, {sz} {size}, i1 false)",
                    sz = self.size_llvm()
                ));
            }
            crate::abi::Ret::Indirect => {
                return Err("LLVM backend: indirect sret return reached a direct path".to_string());
            }
        }
        Ok(())
    }

    fn gen_extern_call(&mut self, decl: &FunctionDecl, args: &[CallArg]) -> Result<String, String> {
        let abi = self.extern_abi(decl)?;
        let name = self.function_name(decl);
        let mut operands: Vec<String> = Vec::new();

        let sret_slot = match &abi.ret {
            ExternValueAbi::Aggregate { llvm, abi }
                if matches!(abi.ret, crate::abi::Ret::Indirect) =>
            {
                let slot = self.fresh("%sret");
                self.current.line(format!("{slot} = alloca {llvm}"));
                operands.push(format!("ptr sret({llvm}) align {} {slot}", abi.align));
                Some(slot)
            }
            _ => None,
        };

        let variadic_index = decl.params.iter().position(|param| param.variadic);
        let fixed = variadic_index.unwrap_or(decl.params.len());
        for (index, (arg, param)) in args.iter().zip(decl.params.iter().take(fixed)).enumerate() {
            if param.direction != Direction::In {
                let (address, _) = self.gen_place(&arg.value)?;
                operands.push(format!("ptr {address}"));
                continue;
            }
            // `c_pass: "data"`: pass the slice buffer pointer, not the whole
            // %LoiSlice struct. Extract field 0 (the data pointer).
            if let Some("data") = param.c_pass.as_deref() {
                let ty = self.ast_type(&param.ty)?;
                let Ty::Slice(_) = &ty else {
                    return Err(format!(
                        "LLVM backend: 'c_pass: \"data\"' requires a slice parameter, found {ty}"
                    ));
                };
                let slice_code = self.gen_expr(&arg.value, Some(&ty))?;
                let result = self.fresh("%c_pass.data");
                self.current
                    .line(format!("{result} = extractvalue %LoiSlice {slice_code}, 0"));
                operands.push(format!("ptr {result}"));
                continue;
            }
            match &abi.params[index] {
                ExternValueAbi::Plain(ty) => {
                    let expected = self.ast_type(&param.ty)?;
                    // C array parameters decay to pointers: pass the address,
                    // not the loaded value.
                    if ty == "ptr" && matches!(expected, Ty::Array(..)) {
                        let (address, _) = self.gen_place(&arg.value)?;
                        operands.push(format!("ptr {address}"));
                        continue;
                    }
                    let inferred = self.infer(&arg.value, Some(&expected))?;
                    let code = self.gen_expr(&arg.value, Some(&expected))?;
                    let code = self.coerce(&code, &inferred, &expected)?;
                    operands.push(format!("{ty} {code}"));
                }
                ExternValueAbi::Aggregate { llvm, abi } => {
                    let expected = self.ast_type(&param.ty)?;
                    let value = self.gen_expr(&arg.value, Some(&expected))?;
                    let slot = self.spill_record(llvm, &value);
                    operands.extend(self.lower_aggregate_param(llvm, abi, &slot)?);
                }
            }
        }
        if let Some(index) = variadic_index {
            let element = self.ast_type(&decl.params[index].ty)?;
            let slice = self.gen_variadic_slice(&args[index.min(args.len())..], &element)?;
            operands.push(format!("%LoiSlice {slice}"));
        }

        let rendered = operands.join(", ");
        match &abi.ret {
            ExternValueAbi::Plain(ty) => {
                let ret = self.signature_return(decl);
                if ret == Ty::Void || ret == Ty::Never {
                    self.current.line(format!("call void @{name}({rendered})"));
                    Ok("void".to_string())
                } else {
                    let result = self.fresh("%call");
                    self.current
                        .line(format!("{result} = call {ty} @{name}({rendered})"));
                    Ok(result)
                }
            }
            ExternValueAbi::Aggregate { llvm, abi } => {
                let slot = match &abi.ret {
                    crate::abi::Ret::Indirect => {
                        sret_slot.expect("indirect aggregate return allocates an sret slot")
                    }
                    _ => {
                        let slot = self.fresh("%abi.ret");
                        self.current.line(format!("{slot} = alloca {llvm}"));
                        slot
                    }
                };
                let returned = match &abi.ret {
                    crate::abi::Ret::Indirect => {
                        self.current.line(format!("call void @{name}({rendered})"));
                        None
                    }
                    crate::abi::Ret::Struct => {
                        let result = self.fresh("%call");
                        self.current
                            .line(format!("{result} = call {llvm} @{name}({rendered})"));
                        Some(result)
                    }
                    crate::abi::Ret::Piece(piece) => {
                        let result = self.fresh("%call");
                        self.current.line(format!(
                            "{result} = call {} @{name}({rendered})",
                            piece.call
                        ));
                        Some(result)
                    }
                    crate::abi::Ret::Pair { first, second } => {
                        let result = self.fresh("%call");
                        self.current.line(format!(
                            "{result} = call {{ {}, {} }} @{name}({rendered})",
                            first.call, second.call
                        ));
                        Some(result)
                    }
                    crate::abi::Ret::Int16 { .. } => {
                        let result = self.fresh("%call");
                        self.current
                            .line(format!("{result} = call [2 x i64] @{name}({rendered})"));
                        Some(result)
                    }
                };
                if let Some(returned) = returned {
                    self.store_aggregate_return(llvm, abi, &slot, &returned)?;
                }
                let value = self.fresh("%abi.value");
                self.current
                    .line(format!("{value} = load {llvm}, ptr {slot}"));
                Ok(value)
            }
        }
    }

    fn cmp_helper_name(&self, ty: &Ty, ord: bool) -> String {
        format!(
            "loi_{}_{}",
            if ord { "ord" } else { "eq" },
            self.clone_suffix(ty)
        )
    }

    fn native_eq(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::I8
                | Ty::U8
                | Ty::I16
                | Ty::U16
                | Ty::I32
                | Ty::U32
                | Ty::I64
                | Ty::U64
                | Ty::Bool
                | Ty::F32
                | Ty::F64
                | Ty::Mark(_)
                | Ty::Opaque(_)
                | Ty::Ptr(_)
                | Ty::IntLiteral
                | Ty::FloatLiteral
        )
    }

    fn native_ord(ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::I8
                | Ty::U8
                | Ty::I16
                | Ty::U16
                | Ty::I32
                | Ty::U32
                | Ty::I64
                | Ty::U64
                | Ty::Bool
                | Ty::F32
                | Ty::F64
                | Ty::Mark(_)
                | Ty::IntLiteral
                | Ty::FloatLiteral
        )
    }

    fn native_cmp(&self, ty: &Ty, ord: bool) -> bool {
        if ord {
            Self::native_ord(ty)
        } else {
            Self::native_eq(ty)
        }
    }

    fn cmp_fresh(counter: &mut usize, prefix: &str) -> String {
        *counter += 1;
        format!("{prefix}{}", *counter)
    }

    fn cmp_label(counter: &mut usize, prefix: &str) -> String {
        *counter += 1;
        format!("{prefix}{}", *counter)
    }

    /// Collect composite types that need a structural comparison helper. The
    /// root is emitted first, followed by its dependencies, so the textual IR
    /// always contains a declaration before a helper is called.
    fn collect_cmp_types(&self, ty: &Ty, ord: bool, out: &mut Vec<Ty>) {
        if self.native_cmp(ty, ord) || out.contains(ty) {
            return;
        }
        out.push(ty.clone());
        match ty {
            Ty::Slice(element) => self.collect_cmp_types(element, ord, out),
            Ty::Array(element, _) => self.collect_cmp_types(element, ord, out),
            Ty::Named(name) => {
                if let Some(fields) = self.shapes.get(name) {
                    for (_, field) in fields {
                        let field_ty = self.ast_type(field).unwrap_or(Ty::Error);
                        self.collect_cmp_types(&field_ty, ord, out);
                    }
                }
            }
            Ty::Choice(name) => {
                if let Some(info) = self.choices.get(name) {
                    for variant in &info.variants {
                        let Some(payload_ast) = &variant.ty else {
                            continue;
                        };
                        let payload = self.ast_type(payload_ast).unwrap_or(Ty::Error);
                        self.collect_cmp_types(&payload, ord, out);
                    }
                }
            }
            _ => {}
        }
    }

    fn ensure_cmp_helpers(&mut self, ty: &Ty, ord: bool) -> Result<(), String> {
        let mut types = Vec::new();
        self.collect_cmp_types(ty, ord, &mut types);
        for item in types {
            if self.native_cmp(&item, ord) {
                continue;
            }
            let key = format!("{}:{}", ord, self.clone_suffix(&item));
            if !self.cmp_helpers_emitted.insert(key) {
                continue;
            }
            let name = self.cmp_helper_name(&item, ord);
            if matches!(item, Ty::CStr) && !self.cmp_declarations.contains("@strcmp(") {
                self.cmp_declarations
                    .push_str("declare i32 @strcmp(ptr, ptr)\n");
            }
            let definition = self.cmp_definition(&item, ord, &name)?;
            self.cmp_definitions.push_str(&definition);
            self.cmp_definitions.push('\n');
        }
        Ok(())
    }

    /// Append instructions comparing two SSA values of `ty`. Composite values
    /// call generated helpers mirroring the C11 contract: equality is
    /// field-wise, ordering returns -1/0/1.
    fn cmp_value(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        ty: &Ty,
        ord: bool,
        left: &str,
        right: &str,
    ) -> Result<String, String> {
        if self.native_cmp(ty, ord) {
            return self.native_cmp_value(out, counter, ty, ord, left, right);
        }
        let helper = self.cmp_helper_name(ty, ord);
        let result = Self::cmp_fresh(counter, "%cmp.call");
        let llvm = self.llvm_type(ty)?;
        let result_ty = if ord { "i32" } else { "i1" };
        out.push(format!(
            "{result} = call {result_ty} @{helper}({llvm} {left}, {llvm} {right})"
        ));
        Ok(result)
    }

    fn native_cmp_value(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        ty: &Ty,
        ord: bool,
        left: &str,
        right: &str,
    ) -> Result<String, String> {
        let llvm = self.llvm_type(ty)?;
        let result = Self::cmp_fresh(counter, "%cmp");
        let float = ty.is_float();
        if !ord {
            let opcode = if float { "fcmp oeq" } else { "icmp eq" };
            out.push(format!("{result} = {opcode} {llvm} {left}, {right}"));
            return Ok(result);
        }
        let less = Self::cmp_fresh(counter, "%cmp.lt");
        let greater = Self::cmp_fresh(counter, "%cmp.gt");
        let less_i = Self::cmp_fresh(counter, "%cmp.lt.i");
        let greater_i = Self::cmp_fresh(counter, "%cmp.gt.i");
        let (lt_op, gt_op) = if float {
            ("fcmp olt", "fcmp ogt")
        } else if is_signed(ty) {
            ("icmp slt", "icmp sgt")
        } else {
            ("icmp ult", "icmp ugt")
        };
        out.push(format!("{less} = {lt_op} {llvm} {left}, {right}"));
        out.push(format!("{greater} = {gt_op} {llvm} {left}, {right}"));
        out.push(format!("{less_i} = zext i1 {less} to i32"));
        out.push(format!("{greater_i} = zext i1 {greater} to i32"));
        out.push(format!("{result} = sub i32 {greater_i}, {less_i}"));
        Ok(result)
    }

    fn cmp_definition(&self, ty: &Ty, ord: bool, name: &str) -> Result<String, String> {
        let llvm = self.llvm_type(ty)?;
        let result_ty = if ord { "i32" } else { "i1" };
        let mut out = vec![
            format!("define {result_ty} @{name}({llvm} %loi_a, {llvm} %loi_b) {{"),
            "entry:".to_string(),
        ];
        let mut counter = 0usize;
        let result = match ty {
            Ty::CStr => {
                let call = Self::cmp_fresh(&mut counter, "%strcmp");
                out.push(format!("{call} = call i32 @strcmp(ptr %loi_a, ptr %loi_b)"));
                if ord {
                    self.native_cmp_value(&mut out, &mut counter, &Ty::I32, true, &call, "0")?
                } else {
                    let equal = Self::cmp_fresh(&mut counter, "%cstr.eq");
                    out.push(format!("{equal} = icmp eq i32 {call}, 0"));
                    equal
                }
            }
            Ty::Slice(element) => {
                self.cmp_slice_definition(&mut out, &mut counter, element, ord)?
            }
            Ty::Array(element, size) => {
                self.cmp_array_definition(&mut out, &mut counter, &llvm, element, *size, ord)?
            }
            Ty::Named(shape) => {
                let fields = self
                    .shapes
                    .get(shape)
                    .cloned()
                    .ok_or_else(|| format!("LLVM backend could not resolve shape '{shape}'"))?;
                if ord {
                    for (index, (_, field_type)) in fields.iter().enumerate() {
                        let field = self.ast_type(field_type)?;
                        let left = Self::cmp_fresh(&mut counter, "%cmp.a");
                        let right = Self::cmp_fresh(&mut counter, "%cmp.b");
                        out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                        out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                        let value =
                            self.cmp_value(&mut out, &mut counter, &field, true, &left, &right)?;
                        let different = Self::cmp_fresh(&mut counter, "%cmp.different");
                        let return_label = Self::cmp_label(&mut counter, "cmp.shape.return");
                        let next_label = Self::cmp_label(&mut counter, "cmp.shape.next");
                        out.push(format!("{different} = icmp ne i32 {value}, 0"));
                        out.push(format!(
                            "br i1 {different}, label %{return_label}, label %{next_label}"
                        ));
                        out.push(format!("{return_label}:"));
                        out.push(format!("ret i32 {value}"));
                        out.push(format!("{next_label}:"));
                    }
                    "0".to_string()
                } else {
                    let mut accumulated: Option<String> = None;
                    for (index, (_, field_type)) in fields.iter().enumerate() {
                        let field = self.ast_type(field_type)?;
                        let left = Self::cmp_fresh(&mut counter, "%cmp.a");
                        let right = Self::cmp_fresh(&mut counter, "%cmp.b");
                        out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                        out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                        let equal =
                            self.cmp_value(&mut out, &mut counter, &field, false, &left, &right)?;
                        accumulated = Some(match accumulated {
                            None => equal,
                            Some(previous) => {
                                let combined = Self::cmp_fresh(&mut counter, "%cmp.and");
                                out.push(format!("{combined} = and i1 {previous}, {equal}"));
                                combined
                            }
                        });
                    }
                    accumulated.unwrap_or_else(|| "true".to_string())
                }
            }
            Ty::Choice(choice) => {
                self.cmp_choice_definition(&mut out, &mut counter, choice, ord)?
            }
            other => {
                return Err(format!(
                    "LLVM backend cannot build a comparison helper for '{other}'"
                ));
            }
        };
        out.push(format!("ret {result_ty} {result}"));
        out.push("}".to_string());
        Ok(out.join("\n"))
    }

    fn cmp_array_definition(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        llvm: &str,
        element: &Ty,
        size: u64,
        ord: bool,
    ) -> Result<String, String> {
        if ord {
            for index in 0..size {
                let left = Self::cmp_fresh(counter, "%cmp.a");
                let right = Self::cmp_fresh(counter, "%cmp.b");
                out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                let value = self.cmp_value(out, counter, element, true, &left, &right)?;
                let different = Self::cmp_fresh(counter, "%cmp.different");
                let return_label = Self::cmp_label(counter, "cmp.array.return");
                let next_label = Self::cmp_label(counter, "cmp.array.next");
                out.push(format!("{different} = icmp ne i32 {value}, 0"));
                out.push(format!(
                    "br i1 {different}, label %{return_label}, label %{next_label}"
                ));
                out.push(format!("{return_label}:"));
                out.push(format!("ret i32 {value}"));
                out.push(format!("{next_label}:"));
            }
            Ok("0".to_string())
        } else {
            let mut accumulated: Option<String> = None;
            for index in 0..size {
                let left = Self::cmp_fresh(counter, "%cmp.a");
                let right = Self::cmp_fresh(counter, "%cmp.b");
                out.push(format!("{left} = extractvalue {llvm} %loi_a, {index}"));
                out.push(format!("{right} = extractvalue {llvm} %loi_b, {index}"));
                let equal = self.cmp_value(out, counter, element, false, &left, &right)?;
                accumulated = Some(match accumulated {
                    None => equal,
                    Some(previous) => {
                        let combined = Self::cmp_fresh(counter, "%cmp.and");
                        out.push(format!("{combined} = and i1 {previous}, {equal}"));
                        combined
                    }
                });
            }
            Ok(accumulated.unwrap_or_else(|| "true".to_string()))
        }
    }

    fn cmp_slice_definition(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        element: &Ty,
        ord: bool,
    ) -> Result<String, String> {
        let element_llvm = self.llvm_type(element)?;
        let sz = self.size_llvm();
        let left_data = Self::cmp_fresh(counter, "%cmp.left.data");
        let right_data = Self::cmp_fresh(counter, "%cmp.right.data");
        let left_len = Self::cmp_fresh(counter, "%cmp.left.len");
        let right_len = Self::cmp_fresh(counter, "%cmp.right.len");
        out.push(format!("{left_len} = extractvalue %LoiSlice %loi_a, 1"));
        out.push(format!("{right_len} = extractvalue %LoiSlice %loi_b, 1"));
        out.push(format!("{left_data} = extractvalue %LoiSlice %loi_a, 0"));
        out.push(format!("{right_data} = extractvalue %LoiSlice %loi_b, 0"));
        let false_label = Self::cmp_label(counter, "cmp.slice.false");
        let count = if ord {
            let less = Self::cmp_fresh(counter, "%cmp.shorter");
            out.push(format!("{less} = icmp ult {sz} {left_len}, {right_len}"));
            let select = Self::cmp_fresh(counter, "%cmp.count");
            out.push(format!(
                "{select} = select i1 {less}, {sz} {left_len}, {sz} {right_len}"
            ));
            select
        } else {
            let same = Self::cmp_fresh(counter, "%cmp.same.len");
            out.push(format!("{same} = icmp eq {sz} {left_len}, {right_len}"));
            let loop_label = Self::cmp_label(counter, "cmp.slice.loop");
            out.push(format!(
                "br i1 {same}, label %{loop_label}, label %{false_label}"
            ));
            out.push(format!("{false_label}:"));
            out.push("ret i1 false".to_string());
            out.push(format!("{loop_label}:"));
            left_len.clone()
        };
        let index_ptr = Self::cmp_fresh(counter, "%cmp.index");
        out.push(format!("{index_ptr} = alloca {sz}"));
        out.push(format!("store {sz} 0, ptr {index_ptr}"));
        let cond_label = Self::cmp_label(counter, "cmp.slice.cond");
        out.push(format!("br label %{cond_label}"));
        out.push(format!("{cond_label}:"));
        let at = Self::cmp_fresh(counter, "%cmp.at");
        let more = Self::cmp_fresh(counter, "%cmp.more");
        let body_label = Self::cmp_label(counter, "cmp.slice.body");
        let done_label = Self::cmp_label(counter, "cmp.slice.done");
        out.push(format!("{at} = load {sz}, ptr {index_ptr}"));
        out.push(format!("{more} = icmp ult {sz} {at}, {count}"));
        out.push(format!(
            "br i1 {more}, label %{body_label}, label %{done_label}"
        ));
        out.push(format!("{body_label}:"));
        let left_element_ptr = Self::cmp_fresh(counter, "%cmp.left.elem");
        let right_element_ptr = Self::cmp_fresh(counter, "%cmp.right.elem");
        let left_element = Self::cmp_fresh(counter, "%cmp.left.value");
        let right_element = Self::cmp_fresh(counter, "%cmp.right.value");
        out.push(format!(
            "{left_element_ptr} = getelementptr {element_llvm}, ptr {left_data}, {sz} {at}"
        ));
        out.push(format!(
            "{right_element_ptr} = getelementptr {element_llvm}, ptr {right_data}, {sz} {at}"
        ));
        out.push(format!(
            "{left_element} = load {element_llvm}, ptr {left_element_ptr}"
        ));
        out.push(format!(
            "{right_element} = load {element_llvm}, ptr {right_element_ptr}"
        ));
        let value = self.cmp_value(out, counter, element, ord, &left_element, &right_element)?;
        let next_label = Self::cmp_label(counter, "cmp.slice.next");
        if ord {
            let different = Self::cmp_fresh(counter, "%cmp.different");
            out.push(format!("{different} = icmp ne i32 {value}, 0"));
            out.push(format!(
                "br i1 {different}, label %{done_label}, label %{next_label}"
            ));
        } else {
            out.push(format!(
                "br i1 {value}, label %{next_label}, label %{false_label}"
            ));
        }
        out.push(format!("{next_label}:"));
        let next = Self::cmp_fresh(counter, "%cmp.next");
        out.push(format!("{next} = add {sz} {at}, 1"));
        out.push(format!("store {sz} {next}, ptr {index_ptr}"));
        out.push(format!("br label %{cond_label}"));
        out.push(format!("{done_label}:"));
        if ord {
            if sz == "i64" {
                self.native_cmp_value(out, counter, &Ty::U64, true, &left_len, &right_len)
            } else {
                let left64 = Self::cmp_fresh(counter, "%cmp.left.len64");
                let right64 = Self::cmp_fresh(counter, "%cmp.right.len64");
                out.push(format!("{left64} = zext {sz} {left_len} to i64"));
                out.push(format!("{right64} = zext {sz} {right_len} to i64"));
                self.native_cmp_value(out, counter, &Ty::U64, true, &left64, &right64)
            }
        } else {
            Ok("true".to_string())
        }
    }

    fn cmp_choice_definition(
        &self,
        out: &mut Vec<String>,
        counter: &mut usize,
        choice: &str,
        ord: bool,
    ) -> Result<String, String> {
        let info = self
            .choices
            .get(choice)
            .ok_or_else(|| format!("LLVM backend could not resolve choice '{choice}'"))?;
        let llvm = llvm_type_name(choice);
        let left_ptr = Self::cmp_fresh(counter, "%cmp.choice.a");
        let right_ptr = Self::cmp_fresh(counter, "%cmp.choice.b");
        out.push(format!("{left_ptr} = alloca {llvm}"));
        out.push(format!("{right_ptr} = alloca {llvm}"));
        out.push(format!("store {llvm} %loi_a, ptr {left_ptr}"));
        out.push(format!("store {llvm} %loi_b, ptr {right_ptr}"));
        let left_tag_ptr = Self::cmp_fresh(counter, "%cmp.choice.a.tag");
        let right_tag_ptr = Self::cmp_fresh(counter, "%cmp.choice.b.tag");
        let left_tag = Self::cmp_fresh(counter, "%cmp.choice.a.tag.value");
        let right_tag = Self::cmp_fresh(counter, "%cmp.choice.b.tag.value");
        out.push(format!(
            "{left_tag_ptr} = getelementptr {llvm}, ptr {left_ptr}, i32 0, i32 0"
        ));
        out.push(format!(
            "{right_tag_ptr} = getelementptr {llvm}, ptr {right_ptr}, i32 0, i32 0"
        ));
        out.push(format!("{left_tag} = load i32, ptr {left_tag_ptr}"));
        out.push(format!("{right_tag} = load i32, ptr {right_tag_ptr}"));
        let default_label = Self::cmp_label(counter, "cmp.choice.default");
        let switch_label = Self::cmp_label(counter, "cmp.choice.switch");
        if ord {
            let tags =
                self.native_cmp_value(out, counter, &Ty::I32, true, &left_tag, &right_tag)?;
            let different = Self::cmp_fresh(counter, "%cmp.choice.different");
            let different_label = Self::cmp_label(counter, "cmp.choice.different");
            out.push(format!("{different} = icmp ne i32 {tags}, 0"));
            out.push(format!(
                "br i1 {different}, label %{different_label}, label %{switch_label}"
            ));
            out.push(format!("{different_label}:"));
            out.push(format!("ret i32 {tags}"));
        } else {
            let same = Self::cmp_fresh(counter, "%cmp.choice.same");
            out.push(format!("{same} = icmp eq i32 {left_tag}, {right_tag}"));
            out.push(format!(
                "br i1 {same}, label %{switch_label}, label %{default_label}"
            ));
        }
        out.push(format!("{switch_label}:"));
        let cases: Vec<(usize, String)> = info
            .variants
            .iter()
            .map(|variant| {
                (
                    variant.index,
                    Self::cmp_label(counter, &format!("cmp.choice.case{}", variant.index)),
                )
            })
            .collect();
        let switch_cases: Vec<String> = cases
            .iter()
            .map(|(index, label)| format!("i32 {index}, label %{label}"))
            .collect();
        let default_value = if ord { "0" } else { "true" };
        out.push(format!(
            "switch i32 {left_tag}, label %{default_label} [ {} ]",
            switch_cases.join(" ")
        ));
        out.push(format!("{default_label}:"));
        out.push(format!(
            "ret {} {default_value}",
            if ord { "i32" } else { "i1" }
        ));
        let ret_ty = if ord { "i32" } else { "i1" };
        for (variant, (_, label)) in info.variants.iter().zip(cases) {
            out.push(format!("{label}:"));
            let Some(payload_ast) = &variant.ty else {
                // Two values of the same unit variant are always equal.
                out.push(format!("ret {} {}", ret_ty, if ord { "0" } else { "true" }));
                continue;
            };
            let payload_ty = self.ast_type(payload_ast)?;
            let payload_llvm = self.llvm_type(&payload_ty)?;
            let left_backing = Self::cmp_fresh(counter, "%cmp.choice.a.payload");
            let right_backing = Self::cmp_fresh(counter, "%cmp.choice.b.payload");
            let left_typed = Self::cmp_fresh(counter, "%cmp.choice.a.typed");
            let right_typed = Self::cmp_fresh(counter, "%cmp.choice.b.typed");
            let left_value = Self::cmp_fresh(counter, "%cmp.choice.a.value");
            let right_value = Self::cmp_fresh(counter, "%cmp.choice.b.value");
            out.push(format!(
                "{left_backing} = getelementptr {llvm}, ptr {left_ptr}, i32 0, i32 1"
            ));
            out.push(format!(
                "{right_backing} = getelementptr {llvm}, ptr {right_ptr}, i32 0, i32 1"
            ));
            out.push(format!(
                "{left_typed} = bitcast ptr {left_backing} to {payload_llvm}*"
            ));
            out.push(format!(
                "{right_typed} = bitcast ptr {right_backing} to {payload_llvm}*"
            ));
            out.push(format!(
                "{left_value} = load {payload_llvm}, ptr {left_typed}"
            ));
            out.push(format!(
                "{right_value} = load {payload_llvm}, ptr {right_typed}"
            ));
            let value =
                self.cmp_value(out, counter, &payload_ty, ord, &left_value, &right_value)?;
            out.push(format!("ret {ret_ty} {value}"));
        }
        Ok(if ord {
            "0".to_string()
        } else {
            "true".to_string()
        })
    }
    fn binary_code(
        &mut self,
        op: BinaryOp,
        left: &str,
        right: &str,
        ty: &Ty,
        span: Span,
    ) -> Result<String, String> {
        if matches!(ty, Ty::Callback(_)) {
            return Err("LLVM backend does not support operations on callback values".to_string());
        }
        let comparison = match op {
            BinaryOp::Eq | BinaryOp::Neq => Some(false),
            BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => Some(true),
            _ => None,
        };
        if let Some(ord) = comparison
            && !self.native_cmp(ty, ord)
        {
            self.ensure_cmp_helpers(ty, ord)?;
            let llvm = self.llvm_type(ty)?;
            let helper = self.cmp_helper_name(ty, ord);
            let value = self.fresh("%cmp.result");
            let result_ty = if ord { "i32" } else { "i1" };
            self.current.line(format!(
                "{value} = call {result_ty} @{helper}({llvm} {left}, {llvm} {right})"
            ));
            return match op {
                BinaryOp::Eq => Ok(value),
                BinaryOp::Neq => {
                    let result = self.fresh("%cmp.neq");
                    self.current
                        .line(format!("{result} = xor i1 {value}, true"));
                    Ok(result)
                }
                BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => {
                    let predicate = match op {
                        BinaryOp::Lt => "slt",
                        BinaryOp::Lte => "sle",
                        BinaryOp::Gt => "sgt",
                        _ => "sge",
                    };
                    let result = self.fresh("%cmp.order");
                    self.current
                        .line(format!("{result} = icmp {predicate} i32 {value}, 0"));
                    Ok(result)
                }
                _ => unreachable!(),
            };
        }
        if matches!(ty, Ty::Slice(_)) {
            return Err(format!(
                "LLVM backend cannot lower operator '{op:?}' on slices"
            ));
        }
        let llvm = self.llvm_type(ty)?;
        let result = self.fresh("%bin");
        let signed = is_signed(ty);

        // Signed +, - and * trap on overflow, exactly like the C11 helpers,
        // unless unchecked arithmetic is enabled for this build.
        if self.checked_arithmetic
            && signed
            && let Some(intrinsic) = match op {
                BinaryOp::Add => Some("sadd"),
                BinaryOp::Sub => Some("ssub"),
                BinaryOp::Mul => Some("smul"),
                _ => None,
            }
        {
            let pair = self.fresh("%overflow");
            let overflowed = self.fresh("%overflowed");
            let value = self.fresh("%checked");
            self.current.line(format!(
                "{pair} = call {{{llvm}, i1}} @llvm.{intrinsic}.with.overflow.{llvm}({llvm} {left}, {llvm} {right})"
            ));
            self.current
                .line(format!("{value} = extractvalue {{{llvm}, i1}} {pair}, 0"));
            self.current.line(format!(
                "{overflowed} = extractvalue {{{llvm}, i1}} {pair}, 1"
            ));
            self.checked_fail(&overflowed, "integer overflow", span);
            return Ok(value);
        }

        // Divisions and remainders trap on a zero divisor. Signed division also
        // traps on MIN / -1; signed MIN % -1 is defined to be zero in Loi.
        if int_bits(ty).is_some() && matches!(op, BinaryOp::Div | BinaryOp::Mod) {
            let divisor_is_zero = self.fresh("%divisor_zero");
            self.current
                .line(format!("{divisor_is_zero} = icmp eq {llvm} {right}, 0"));
            let message = if op == BinaryOp::Div {
                "division by zero"
            } else {
                "remainder by zero"
            };
            self.checked_fail(&divisor_is_zero, message, span);

            if signed {
                let minimum = signed_min(ty)
                    .ok_or_else(|| format!("LLVM backend cannot check division for '{ty}'"))?;
                let left_min = self.fresh("%left_min");
                let right_minus_one = self.fresh("%right_minus_one");
                let edge = self.fresh("%div_edge");
                self.current
                    .line(format!("{left_min} = icmp eq {llvm} {left}, {minimum}"));
                self.current
                    .line(format!("{right_minus_one} = icmp eq {llvm} {right}, -1"));
                self.current
                    .line(format!("{edge} = and i1 {left_min}, {right_minus_one}"));
                if op == BinaryOp::Div {
                    self.checked_fail(&edge, "integer overflow", span);
                } else {
                    // Avoid `srem MIN, -1` altogether: substitute 1 as the
                    // divisor for that case and select the defined zero result.
                    let safe_divisor = self.fresh("%rem_divisor");
                    let raw = self.fresh("%rem_raw");
                    self.current.line(format!(
                        "{safe_divisor} = select i1 {edge}, {llvm} 1, {llvm} {right}"
                    ));
                    self.current
                        .line(format!("{raw} = srem {llvm} {left}, {safe_divisor}"));
                    self.current.line(format!(
                        "{result} = select i1 {edge}, {llvm} 0, {llvm} {raw}"
                    ));
                    return Ok(result);
                }
            }
        }

        // Shift counts must be in [0, width), as in the C11 backend.
        if matches!(op, BinaryOp::Shl | BinaryOp::Shr)
            && let Some(bits) = int_bits(ty)
        {
            let out_of_range = self.fresh("%shift_bad");
            self.current
                .line(format!("{out_of_range} = icmp uge {llvm} {right}, {bits}"));
            self.checked_fail(&out_of_range, "shift count out of range", span);
        }

        let code = match op {
            BinaryOp::Add if ty.is_float() => format!("{result} = fadd {llvm} {left}, {right}"),
            BinaryOp::Add => format!("{result} = add {llvm} {left}, {right}"),
            BinaryOp::Sub if ty.is_float() => format!("{result} = fsub {llvm} {left}, {right}"),
            BinaryOp::Sub => format!("{result} = sub {llvm} {left}, {right}"),
            BinaryOp::Mul if ty.is_float() => format!("{result} = fmul {llvm} {left}, {right}"),
            BinaryOp::Mul => format!("{result} = mul {llvm} {left}, {right}"),
            BinaryOp::Div if ty.is_float() => format!("{result} = fdiv {llvm} {left}, {right}"),
            BinaryOp::Div if signed => format!("{result} = sdiv {llvm} {left}, {right}"),
            BinaryOp::Div => format!("{result} = udiv {llvm} {left}, {right}"),
            BinaryOp::Mod if ty.is_float() => format!("{result} = frem {llvm} {left}, {right}"),
            BinaryOp::Mod if signed => format!("{result} = srem {llvm} {left}, {right}"),
            BinaryOp::Mod => format!("{result} = urem {llvm} {left}, {right}"),
            BinaryOp::BitOr => format!("{result} = or {llvm} {left}, {right}"),
            BinaryOp::BitAnd => format!("{result} = and {llvm} {left}, {right}"),
            BinaryOp::BitXor => format!("{result} = xor {llvm} {left}, {right}"),
            BinaryOp::Shl => format!("{result} = shl {llvm} {left}, {right}"),
            BinaryOp::Shr if signed => format!("{result} = ashr {llvm} {left}, {right}"),
            BinaryOp::Shr => format!("{result} = lshr {llvm} {left}, {right}"),
            BinaryOp::Eq if ty.is_float() => format!("{result} = fcmp oeq {llvm} {left}, {right}"),
            BinaryOp::Eq => format!("{result} = icmp eq {llvm} {left}, {right}"),
            BinaryOp::Neq if ty.is_float() => format!("{result} = fcmp one {llvm} {left}, {right}"),
            BinaryOp::Neq => format!("{result} = icmp ne {llvm} {left}, {right}"),
            BinaryOp::Lt if ty.is_float() => format!("{result} = fcmp olt {llvm} {left}, {right}"),
            BinaryOp::Lt if signed => format!("{result} = icmp slt {llvm} {left}, {right}"),
            BinaryOp::Lt => format!("{result} = icmp ult {llvm} {left}, {right}"),
            BinaryOp::Lte if ty.is_float() => format!("{result} = fcmp ole {llvm} {left}, {right}"),
            BinaryOp::Lte if signed => format!("{result} = icmp sle {llvm} {left}, {right}"),
            BinaryOp::Lte => format!("{result} = icmp ule {llvm} {left}, {right}"),
            BinaryOp::Gt if ty.is_float() => format!("{result} = fcmp ogt {llvm} {left}, {right}"),
            BinaryOp::Gt if signed => format!("{result} = icmp sgt {llvm} {left}, {right}"),
            BinaryOp::Gt => format!("{result} = icmp ugt {llvm} {left}, {right}"),
            BinaryOp::Gte if ty.is_float() => format!("{result} = fcmp oge {llvm} {left}, {right}"),
            BinaryOp::Gte if signed => format!("{result} = icmp sge {llvm} {left}, {right}"),
            BinaryOp::Gte => format!("{result} = icmp uge {llvm} {left}, {right}"),
            BinaryOp::And | BinaryOp::Or | BinaryOp::Is => {
                return Err(format!("LLVM backend cannot lower operator '{op:?}' here"));
            }
        };
        self.current.line(code);
        Ok(result)
    }

    fn coerce(&mut self, value: &str, from: &Ty, to: &Ty) -> Result<String, String> {
        let from = from.concretize();
        let to = to.concretize();
        if from == to || to == Ty::Error || from == Ty::Error {
            return Ok(value.to_string());
        }
        // cstr <-> [u8] conversions need runtime helpers.
        if from.is_cstr() && to.is_slice_of_u8() {
            let result = self.fresh("%cstr.to.slice");
            let slice_data = self.fresh("%cstr.to.slice.data");
            let len = self.fresh("%cstr.len");
            {
                let sz = self.size_llvm();
                self.current
                    .line(format!("{len} = call {sz} @strlen(ptr {value})"));
            }
            self.current.line(format!(
                "{slice_data} = insertvalue %LoiSlice undef, ptr {value}, 0"
            ));
            {
                let sz = self.size_llvm();
                self.current.line(format!(
                    "{result} = insertvalue %LoiSlice {slice_data}, {sz} {len}, 1"
                ));
            }
            return Ok(result);
        }
        if from.is_slice_of_u8() && to.is_cstr() {
            // Extract data and len from the slice.
            let data_ptr = self.fresh("%slice.data");
            let len_val = self.fresh("%slice.len");
            self.current
                .line(format!("{data_ptr} = extractvalue %LoiSlice {value}, 0"));
            self.current
                .line(format!("{len_val} = extractvalue %LoiSlice {value}, 1"));
            let result = self.fresh("%slice.to.cstr");
            self.current.line(format!(
                "{result} = call ptr @loi_slice_to_cstr(ptr {data_ptr}, i64 {len_val}, i64 0, i64 0)"
            ));
            return Ok(result);
        }
        // opaque <-> numeric conversions use ptrtoint / inttoptr.
        if from.is_opaque() && to.is_numeric() {
            let result = self.fresh("%ptr.to.int");
            let to_llvm = self.llvm_type(&to)?;
            self.current
                .line(format!("{result} = ptrtoint ptr {value} to {to_llvm}"));
            return Ok(result);
        }
        // Raw pointers follow the same address/integer conversions.
        if from.is_ptr() && to.is_numeric() {
            let result = self.fresh("%ptr.to.int");
            let to_llvm = self.llvm_type(&to)?;
            self.current
                .line(format!("{result} = ptrtoint ptr {value} to {to_llvm}"));
            return Ok(result);
        }
        if from.is_numeric() && (to.is_opaque() || to.is_ptr()) {
            let result = self.fresh("%int.to.ptr");
            let from_llvm = self.llvm_type(&from)?;
            self.current
                .line(format!("{result} = inttoptr {from_llvm} {value} to ptr"));
            return Ok(result);
        }
        // choice -> numeric: extract the tag field (element 0 of the choice aggregate).
        if from.is_choice() && to.is_numeric() {
            let result = self.fresh("%choice.to.int");
            let from_llvm = self.llvm_type(&from)?;
            self.current
                .line(format!("{result} = extractvalue {from_llvm} {value}, 0"));
            // Truncate/extend to the target width if needed.
            let to_llvm = self.llvm_type(&to)?;
            if from_llvm != to_llvm {
                let final_result = self.fresh("%choice.to.int.conv");
                let is_signed_to = matches!(&to, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64);
                let conv = if is_signed_to { "sext" } else { "zext" };
                self.current
                    .line(format!("{final_result} = {conv} i32 {result} to {to_llvm}"));
                return Ok(final_result);
            }
            return Ok(result);
        }
        // mark <-> numeric: marks are i32 in the LLVM ABI.
        if from.is_mark() && to.is_integer() {
            let result = self.fresh("%mark.to.int");
            let to_llvm = self.llvm_type(&to)?;
            self.current
                .line(format!("{result} = trunc i32 {value} to {to_llvm}"));
            return Ok(result);
        }
        if from.is_integer() && to.is_mark() {
            let result = self.fresh("%int.to.mark");
            let from_llvm = self.llvm_type(&from)?;
            self.current
                .line(format!("{result} = trunc {from_llvm} {value} to i32"));
            return Ok(result);
        }
        // Callback values all lower to opaque `ptr`; keep signature mismatches
        // as a backend error instead of silently erasing them in the IR.
        if let (Ty::Callback(from_sig), Ty::Callback(to_sig)) = (&from, &to) {
            return Err(format!(
                "LLVM backend cannot convert callback '{}' to '{}'",
                from_sig.display(),
                to_sig.display()
            ));
        }
        let result = self.fresh("%cast");
        let from_llvm = self.llvm_type(&from)?;
        let to_llvm = self.llvm_type(&to)?;
        // Signedness is a source-level distinction only: two integer types
        // with the same LLVM representation need no instruction at all.
        if from_llvm == to_llvm {
            return Ok(value.to_string());
        }
        let instruction = match (&from, &to) {
            (Ty::Bool, _) if to.is_integer() => {
                format!("{result} = zext {from_llvm} {value} to {to_llvm}")
            }
            (Ty::Bool, _) if to.is_float() => {
                format!("{result} = sitofp {from_llvm} {value} to {to_llvm}")
            }
            (_, Ty::Bool) if from.is_integer() => {
                format!("{result} = icmp ne {from_llvm} {value}, 0")
            }
            _ if from.is_integer() && to.is_integer() => {
                let width = |ty: &Ty| -> u32 {
                    match ty {
                        Ty::I8 | Ty::U8 => 8,
                        Ty::I16 | Ty::U16 => 16,
                        Ty::I32 | Ty::U32 => 32,
                        Ty::I64 | Ty::U64 => 64,
                        _ => 32,
                    }
                };
                if width(&from) > width(&to) {
                    format!("{result} = trunc {from_llvm} {value} to {to_llvm}")
                } else if is_signed(&from) {
                    format!("{result} = sext {from_llvm} {value} to {to_llvm}")
                } else {
                    format!("{result} = zext {from_llvm} {value} to {to_llvm}")
                }
            }
            _ if from.is_integer() && to.is_float() => {
                if is_signed(&from) {
                    format!("{result} = sitofp {from_llvm} {value} to {to_llvm}")
                } else {
                    format!("{result} = uitofp {from_llvm} {value} to {to_llvm}")
                }
            }
            _ if from.is_float() && to.is_integer() => {
                if is_signed(&to) {
                    format!("{result} = fptosi {from_llvm} {value} to {to_llvm}")
                } else {
                    format!("{result} = fptoui {from_llvm} {value} to {to_llvm}")
                }
            }
            _ if from.is_float() && to.is_float() => {
                let float_bits = |ty: &Ty| match ty {
                    Ty::F32 => 32,
                    Ty::F64 | Ty::FloatLiteral => 64,
                    _ => 64,
                };
                let opcode = if float_bits(&from) > float_bits(&to) {
                    "fptrunc"
                } else {
                    "fpext"
                };
                format!("{result} = {opcode} {from_llvm} {value} to {to_llvm}")
            }
            _ => {
                return Err(format!("LLVM backend cannot convert '{from}' to '{to}'"));
            }
        };
        self.current.line(instruction);
        Ok(result)
    }

    /// Pack trailing call arguments into the `%LoiSlice` a variadic parameter
    /// receives. The values live in a stack array for the duration of the call,
    /// matching the C11 compound literal and its `LoiSlice` ABI.
    fn gen_variadic_slice(&mut self, args: &[CallArg], element: &Ty) -> Result<String, String> {
        let element_ty = self.llvm_type(element)?;
        let len = args.len();
        let slice_data = self.fresh("%varargs.slice.data");
        let slice = self.fresh("%varargs.slice");
        if len == 0 {
            let sz = self.size_llvm();
            self.current.line(format!(
                "{slice_data} = insertvalue %LoiSlice undef, ptr null, 0"
            ));
            self.current.line(format!(
                "{slice} = insertvalue %LoiSlice {slice_data}, {sz} 0, 1"
            ));
            return Ok(slice);
        }
        let array = self.fresh("%varargs.array");
        self.current
            .line(format!("{array} = alloca [{len} x {element_ty}]"));
        for (index, arg) in args.iter().enumerate() {
            let inferred = self.infer(&arg.value, Some(element))?;
            let code = self.gen_expr(&arg.value, Some(element))?;
            let code = self.coerce(&code, &inferred, element)?;
            let slot = self.fresh("%varargs.slot");
            self.current.line(format!(
                "{slot} = getelementptr inbounds [{len} x {element_ty}], ptr {array}, i64 0, i64 {index}"
            ));
            self.current
                .line(format!("store {element_ty} {code}, ptr {slot}"));
        }
        self.current.line(format!(
            "{slice_data} = insertvalue %LoiSlice undef, ptr {array}, 0"
        ));
        let sz = self.size_llvm();
        self.current.line(format!(
            "{slice} = insertvalue %LoiSlice {slice_data}, {sz} {len}, 1"
        ));
        Ok(slice)
    }

    fn gen_slice_concat(
        &mut self,
        left: &Expr,
        right: &Expr,
        elem_ty: Ty,
        span: Span,
    ) -> Result<String, String> {
        let left = self.gen_expr(left, None)?;
        let right = self.gen_expr(right, None)?;
        let element_size = self.element_size_of(&elem_ty)? as i64;
        let sz = self.size_llvm();
        let result = self.fresh("%slice.concat");
        self.current.line(format!(
            "{result} = call %LoiSlice @loi_slice_concat(%LoiSlice {left}, %LoiSlice {right}, {sz} {element_size}, i64 {}, i64 {})",
            span.line, span.column
        ));
        Ok(result)
    }

    fn gen_slice_repeat(
        &mut self,
        slice: &Expr,
        count: &Expr,
        elem_ty: Ty,
        span: Span,
    ) -> Result<String, String> {
        let slice = self.gen_expr(slice, None)?;
        let count_ty = self.infer(count, Some(&self.size_ty()))?;
        let count_code = self.gen_expr(count, Some(&self.size_ty()))?;
        let count_code = self.coerce(&count_code, &count_ty, &self.size_ty())?;
        let element_size = self.element_size_of(&elem_ty)? as i64;
        let sz = self.size_llvm();
        let result = self.fresh("%slice.repeat");
        self.current.line(format!(
            "{result} = call %LoiSlice @loi_slice_repeat(%LoiSlice {slice}, {sz} {count_code}, {sz} {element_size}, i64 {}, i64 {})",
            span.line, span.column
        ));
        Ok(result)
    }

    /// Tamanho em bytes de um elemento de slice, para passar ao helper de concatenação.
    fn element_size_of(&self, ty: &Ty) -> Result<u32, String> {
        Ok(match ty.concretize() {
            Ty::U8 | Ty::I8 => 1,
            Ty::U16 | Ty::I16 => 2,
            Ty::U32 | Ty::I32 => 4,
            Ty::U64 | Ty::I64 => 8,
            Ty::F32 => 4,
            Ty::F64 => 8,
            Ty::Bool => 1,
            _ => {
                return Err(format!(
                    "LLVM backend: slice concatenation not supported for element type '{ty}'"
                ));
            }
        })
    }

    fn is_numeric_literal(expr: &Expr) -> bool {
        matches!(
            expr.kind,
            ExprKind::Int(_) | ExprKind::Float(_) | ExprKind::Char(_)
        )
    }

    /// Keep unsuffixed literals unsuffixed until the other operand supplies a
    /// width. This mirrors `types::common_numeric`, which lets `0xc0 | u64`
    /// lower to `i64` instead of defaulting the literal to `i32` first.
    fn infer_binary_operand(&self, expr: &Expr, expected: Option<&Ty>) -> Result<Ty, String> {
        match &expr.kind {
            ExprKind::Int(_) if expected.is_none() || expected == Some(&Ty::IntLiteral) => {
                Ok(Ty::IntLiteral)
            }
            ExprKind::Char(_) if expected.is_none() || expected == Some(&Ty::IntLiteral) => {
                Ok(Ty::U8)
            }
            ExprKind::Float(_) if expected.is_none() || expected == Some(&Ty::FloatLiteral) => {
                Ok(Ty::FloatLiteral)
            }
            _ => self.infer(expr, expected).map(|ty| ty.concretize()),
        }
    }

    fn infer(&self, expr: &Expr, expected: Option<&Ty>) -> Result<Ty, String> {
        match &expr.kind {
            ExprKind::GenericType { .. } => {
                Err("generic choice variant references are not supported yet".to_string())
            }
            ExprKind::Int(_) => Ok(expected
                .filter(|ty| ty.is_numeric())
                .cloned()
                .unwrap_or(Ty::I32)
                .concretize()),
            ExprKind::Char(_) => Ok(expected
                .filter(|ty| ty.is_numeric())
                .cloned()
                .unwrap_or(Ty::U8)
                .concretize()),
            ExprKind::Float(_) => Ok(expected
                .filter(|ty| ty.is_float())
                .cloned()
                .unwrap_or(Ty::F64)),
            ExprKind::Bool(_) => Ok(Ty::Bool),
            ExprKind::String(_) => Ok(match expected {
                Some(Ty::CStr) => Ty::CStr,
                _ => Ty::Slice(Box::new(Ty::U8)),
            }),
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup(name) {
                    return Ok(binding.ty);
                }
                if self.globals.contains_key(name) {
                    return self.global_type(name);
                }
                Err(format!("LLVM backend could not resolve binding '{name}'"))
            }
            ExprKind::Unary { operand, .. } => self.infer(operand, expected),
            ExprKind::Binary { op, left, right } => {
                if matches!(
                    op,
                    BinaryOp::Eq
                        | BinaryOp::Neq
                        | BinaryOp::Lt
                        | BinaryOp::Lte
                        | BinaryOp::Gt
                        | BinaryOp::Gte
                        | BinaryOp::And
                        | BinaryOp::Or
                        | BinaryOp::Is
                ) {
                    return Ok(Ty::Bool);
                }
                let left = self.infer_binary_operand(left, expected)?;
                let right = self.infer_binary_operand(right, Some(&left))?;
                Ok(types::common_numeric(&left, &right)
                    .unwrap_or_else(|| left.concretize())
                    .concretize())
            }
            ExprKind::Cast { ty, .. } => self.ast_type(ty),
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                if let Some((choice, _, _)) = self.choice_constructor(expr) {
                    return Ok(Ty::Choice(choice.to_string()));
                }
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err("LLVM backend cannot infer an indirect call".to_string());
                };
                if name == "addr_of" {
                    let arg = args
                        .first()
                        .ok_or_else(|| "LLVM backend: 'addr_of' requires one place".to_string())?;
                    return Ok(Ty::Ptr(Box::new(
                        self.infer(&arg.value, None)?.concretize(),
                    )));
                }
                if name == "ptr_of" || name == "slice_ptr" {
                    let arg = args.first().ok_or_else(|| {
                        "LLVM backend: 'ptr_of/slice_ptr' requires one argument".to_string()
                    })?;
                    let ty = self.infer(&arg.value, None)?;
                    return match ty {
                        Ty::Slice(element) => Ok(Ty::Ptr(element)),
                        other => Err(format!(
                            "LLVM backend: 'ptr_of/slice_ptr' expects a slice, found {other}"
                        )),
                    };
                }
                if name == "deref" {
                    let arg = args
                        .first()
                        .ok_or_else(|| "LLVM backend: 'deref' requires a pointer".to_string())?;
                    let pointer = self.infer(&arg.value, None)?;
                    return match pointer {
                        Ty::Ptr(inner) => Ok(*inner),
                        other => Err(format!(
                            "LLVM backend: 'deref' expects a pointer, found {other}"
                        )),
                    };
                }
                if name == "ptr_offset" {
                    let arg = args.first().ok_or_else(|| {
                        "LLVM backend: 'ptr_offset' requires a pointer".to_string()
                    })?;
                    let pointer = self.infer(&arg.value, None)?;
                    return match pointer {
                        Ty::Ptr(_) => Ok(pointer),
                        other => Err(format!(
                            "LLVM backend: 'ptr_offset' expects a pointer, found {other}"
                        )),
                    };
                }
                if name == "ptr_is_null" {
                    return Ok(Ty::Bool);
                }
                if name == "ptr_null" {
                    let ty = type_args.first().ok_or_else(|| {
                        "LLVM backend: 'ptr_null' requires one type argument".to_string()
                    })?;
                    return Ok(Ty::Ptr(Box::new(self.ast_type(ty)?)));
                }
                if name == "zeroed" {
                    let ty = type_args.first().ok_or_else(|| {
                        "LLVM backend: 'zeroed' requires one type argument".to_string()
                    })?;
                    return self.ast_type(ty);
                }
                if name == "callback" {
                    return Ok(Ty::Callback(self.callback_target(args)?.1));
                }
                if SUPPORTED_INTRINSICS.contains(&name.as_str()) {
                    Ok(match name.as_str() {
                        "sqrt" | "floor" | "ceil" | "fabs" | "pow" | "fmod" => Ty::F64,
                        "len" => Ty::U64,
                        "read_line" | "read_stdin" | "read_file" | "format" | "fmt::" => {
                            Ty::Slice(Box::new(Ty::U8))
                        }
                        "write_file" => Ty::Bool,
                        "clock_time" => Ty::I64,
                        "view" => {
                            let source = args.first().ok_or_else(|| {
                                "LLVM backend: 'view' requires three arguments".to_string()
                            })?;
                            match self.infer(&source.value, None)? {
                                Ty::Slice(element) => Ty::Slice(element),
                                _ => {
                                    return Err("LLVM backend: 'view' requires a slice".to_string());
                                }
                            }
                        }
                        _ => Ty::Void,
                    })
                } else {
                    self.functions
                        .get(name)
                        .map(|decl| self.declared_return(decl))
                        .ok_or_else(|| format!("LLVM backend could not resolve function '{name}'"))
                }
            }
            ExprKind::Move(inner) | ExprKind::Copy(inner) => self.infer(inner, expected),
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                let element = match element_type {
                    Some(ty) => self.ast_type(ty)?,
                    None => match elements.first() {
                        Some(first) => self.infer(first, None)?.concretize(),
                        None => Ty::I32,
                    },
                };
                Ok(Ty::Slice(Box::new(element)))
            }
            ExprKind::InterfaceLiteral { name, .. } => {
                if !self.shapes.contains_key(name) {
                    return Err(format!("LLVM backend could not resolve shape '{name}'"));
                }
                Ok(Ty::Named(name.clone()))
            }
            ExprKind::Alloc { .. } => Ok(Ty::Void),
            ExprKind::Member { base, field } => {
                if let ExprKind::Ident(name) = &base.kind
                    && let Some(variants) = self.marks.get(name)
                    && variants.iter().any(|(variant, _)| variant == field)
                {
                    return Ok(Ty::Mark(name.clone()));
                }
                if let Some((name, _, _)) = self.choice_variant_reference(expr) {
                    return Ok(Ty::Choice(name.to_string()));
                }
                let base_ty = self.infer(base, None)?.concretize();
                if field == "len" && matches!(base_ty, Ty::Slice(_) | Ty::Array(_, _)) {
                    return Ok(Ty::U64);
                }
                if let Ty::Choice(choice) = &base_ty {
                    let info = self.choices.get(choice).ok_or_else(|| {
                        format!("LLVM backend could not resolve choice '{choice}'")
                    })?;
                    let entry = info
                        .variants
                        .iter()
                        .find(|variant| variant.name == *field)
                        .ok_or_else(|| {
                            format!("LLVM backend: choice '{choice}' has no variant '{field}'")
                        })?;
                    let Some(payload) = &entry.ty else {
                        return Err(format!(
                            "LLVM backend: choice variant '{choice}.{field}' has no payload"
                        ));
                    };
                    return self.ast_type(payload);
                }
                let Ty::Named(name) = base_ty else {
                    return Err("LLVM backend does not support field access".to_string());
                };
                Ok(self.shape_field(&name, field)?.1)
            }
            ExprKind::Index { base, .. } => match self.infer(base, None)? {
                Ty::Slice(element) | Ty::Array(element, _) => Ok(*element),
                _ => Err("LLVM backend: indexing requires a slice or array".to_string()),
            },
            ExprKind::Comptime(inner) => Ok(self.infer(inner, None)?.concretize()),
            ExprKind::ArrayLiteral { element_type, kind } => match kind {
                ArrayLiteralKind::Repeated(value, size) => {
                    let element = match expected {
                        Some(Ty::Array(element, _)) => (**element).clone(),
                        _ => self.infer(value, expected)?.concretize(),
                    };
                    let size = Self::const_int(size).unwrap_or(0) as u64;
                    Ok(Ty::Array(Box::new(element), size))
                }
                ArrayLiteralKind::Explicit(elements) => match element_type {
                    Some(ty) => self.ast_type(ty),
                    None => {
                        let element = match elements.first() {
                            Some(first) => self.infer(first, expected)?.concretize(),
                            None => Ty::I32,
                        };
                        Ok(Ty::Array(Box::new(element), elements.len() as u64))
                    }
                },
            },
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                Err("quote/unquote must be expanded before LLVM inference".to_string())
            }
        }
    }

    fn string_constant(&mut self, text: &str) -> String {
        if let Some(name) = self.string_index.get(text) {
            return name.clone();
        }
        let name = format!("@.str{}", self.strings.len());
        let literal = format!("[{} x i8] c\"{}\"", text.len() + 1, escape(text));
        self.strings.push((name.clone(), literal));
        self.string_index.insert(text.to_string(), name.clone());
        name
    }

    fn gep_string(&mut self, text: &str) -> String {
        self.string_constant(text);
        let length = text.len() + 1;
        let name = self
            .string_index
            .get(text)
            .expect("string was just interned")
            .clone();
        let ptr = self.fresh("%fmt");
        self.current.line(format!(
            "{ptr} = getelementptr inbounds [{length} x i8], ptr {name}, i64 0, i64 0"
        ));
        ptr
    }

    fn bind(&mut self, name: &str, value: String, ty: Ty) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), Binding { value, ty });
        }
    }

    fn lookup(&self, name: &str) -> Option<Binding> {
        self.scopes
            .iter()
            .rev()
            .find_map(|scope| scope.get(name).cloned())
    }

    /// Address of an assignable place. Slices are passed as `{ ptr, i64 }`
    /// values, so an index assignment needs a checked element pointer first.
    fn gen_place(&mut self, expr: &Expr) -> Result<(String, Ty), String> {
        match &expr.kind {
            ExprKind::Ident(name) => {
                if let Some(binding) = self.lookup(name) {
                    return Ok((binding.value, binding.ty));
                }
                if self.globals.contains_key(name) {
                    let ty = self.global_type(name)?;
                    return Ok((format!("@loi_g_{name}"), ty));
                }
                Err(format!("LLVM backend could not resolve binding '{name}'"))
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.infer(base, None)?;
                match &base_ty {
                    Ty::Slice(element) => {
                        let base_code = self.gen_expr(base, Some(&base_ty))?;
                        let inferred = self.infer(index, Some(&self.size_ty()))?;
                        let index_code = self.gen_expr(index, Some(&self.size_ty()))?;
                        let index_code = self.coerce(&index_code, &inferred, &self.size_ty())?;
                        let element_size = self.element_size(element)?;
                        let pointer = self.fresh("%place.ptr");
                        {
                            let sz = self.size_llvm();
                            self.current.line(format!(
                                "{pointer} = call ptr @loi_index(%LoiSlice {base_code}, {sz} {index_code}, {sz} {element_size}, i64 {}, i64 {})",
                                expr.span.line, expr.span.column
                            ));
                        }
                        Ok((pointer, element.as_ref().clone()))
                    }
                    Ty::Array(element, size) => {
                        let (base_ptr, _) = self.gen_place(base)?;
                        let inferred = self.infer(index, Some(&self.size_ty()))?;
                        let index_code = self.gen_expr(index, Some(&self.size_ty()))?;
                        let index_code = self.coerce(&index_code, &inferred, &self.size_ty())?;
                        let sz = self.size_llvm();
                        let out_of_bounds = self.fresh("%array.oob");
                        self.current.line(format!(
                            "{out_of_bounds} = icmp uge {sz} {index_code}, {size}"
                        ));
                        self.checked_fail(&out_of_bounds, "array index out of bounds", expr.span);
                        let pointer = self.fresh("%place.ptr");
                        let llvm = self.llvm_type(&base_ty)?;
                        self.current.line(format!(
                            "{pointer} = getelementptr {llvm}, ptr {base_ptr}, i64 0, {sz} {index_code}"
                        ));
                        Ok((pointer, element.as_ref().clone()))
                    }
                    other => Err(format!(
                        "LLVM backend: indexing requires a slice or array, found '{other}'"
                    )),
                }
            }
            ExprKind::Member { base, field } => {
                let base_ty = self.infer(base, None)?.concretize();
                let Ty::Named(name) = &base_ty else {
                    return Err("LLVM backend: field assignment requires a shape".to_string());
                };
                let (index, ty) = self.shape_field(name, field)?;
                // Any assignable place works here: a binding is an alloca,
                // while an indexed slice element already resolves to a checked
                // element pointer. Chained fields only need another GEP.
                let (base_pointer, _) = self.gen_place(base)?;
                let pointer = self.fresh("%field.ptr");
                self.current.line(format!(
                    "{pointer} = getelementptr {}, ptr {base_pointer}, i32 0, i32 {index}",
                    llvm_type_name(name)
                ));
                Ok((pointer, ty))
            }
            ExprKind::Call { callee, args, .. } if matches!(&callee.kind, ExprKind::Ident(name) if name == "deref") =>
            {
                let [arg] = args.as_slice() else {
                    return Err("LLVM backend: 'deref' requires exactly one argument".to_string());
                };
                let pointer_ty = self.infer(&arg.value, None)?;
                let Ty::Ptr(inner) = pointer_ty else {
                    return Err(format!(
                        "LLVM backend: 'deref' expects a pointer, found {pointer_ty}"
                    ));
                };
                let pointer = self.gen_expr(&arg.value, Some(&Ty::Ptr(inner.clone())))?;
                Ok((pointer, *inner))
            }
            _ => Err(
                "LLVM backend only supports assignment to a binding, slice element or shape field"
                    .to_string(),
            ),
        }
    }

    fn load_binding(&mut self, binding: &Binding) -> String {
        let pointer = binding.value.clone();
        self.load_raw(&pointer, &binding.ty)
    }

    /// Call the conventional `<shape>_release` flow through the same inout ABI
    /// used by explicit calls, so a guard observes writes to its resource.
    fn emit_guard_release(&mut self, cleanup: &GuardCleanup) -> Result<(), String> {
        if !self.functions.contains_key(&cleanup.release) {
            return Err(format!(
                "LLVM backend could not resolve guard release flow '{}'",
                cleanup.release
            ));
        }
        let call = Expr::new(
            ExprKind::Call {
                callee: Box::new(Expr::new(
                    ExprKind::Ident(cleanup.release.clone()),
                    cleanup.span,
                )),
                type_args: Vec::new(),
                args: vec![CallArg {
                    direction: Direction::Inout,
                    value: Expr::new(ExprKind::Ident(cleanup.name.clone()), cleanup.span),
                }],
            },
            cleanup.span,
        );
        self.gen_expr(&call, None)?;
        Ok(())
    }

    /// Unwind active guards in LIFO order. Returns release every guard; loops
    /// pass the guard depth at loop entry so `break`/`continue` only unwind
    /// guards opened inside that loop.
    fn emit_guard_releases(&mut self, from: usize) -> Result<(), String> {
        let active = self.guards[from..].to_vec();
        for cleanup in active.iter().rev() {
            self.emit_guard_release(cleanup)?;
        }
        Ok(())
    }

    /// Resolve a standard `FILE*` stream through `@loi_stream` (globals on
    /// POSIX, `__acrt_iob_func` on Windows).
    fn load_stream(&mut self, global: &str) -> String {
        let index = match global {
            "@stdin" => 0,
            "@stdout" => 1,
            "@stderr" => 2,
            other => return other.to_string(),
        };
        let stream = self.fresh("%stream");
        self.current
            .line(format!("{stream} = call ptr @loi_stream(i32 {index})"));
        stream
    }

    fn load_raw(&mut self, pointer: &str, ty: &Ty) -> String {
        let result = self.fresh("%load");
        let value = self.llvm_type(ty).unwrap_or_else(|_| "i32".to_string());
        self.current
            .line(format!("{result} = load {value}, ptr {pointer}"));
        result
    }

    /// Slice lengths are pointer-sized in the IR, while the Loi surface type of
    /// `len(x)` / `x.len` is `u64`. Widen on 32-bit targets.
    fn widen_size_to_u64(&mut self, value: &str) -> String {
        if self.size_llvm() == "i32" {
            let widened = self.fresh("%len64");
            self.current
                .line(format!("{widened} = zext i32 {value} to i64"));
            widened
        } else {
            value.to_string()
        }
    }

    fn push_block(&mut self, label: String) {
        let finished = std::mem::replace(&mut self.current, BasicBlock::new(label));
        self.finished.push(finished);
    }

    /// Branch to a trap block when `condition` holds, then continue in a fresh
    /// block. The trap uses the same diagnostic text and source position as the
    /// C11 runtime so both backends report arithmetic failures identically.
    fn checked_fail(&mut self, condition: &str, message: &str, span: Span) {
        let fail_label = self.fresh_label("arith.fail");
        let cont_label = self.fresh_label("arith.cont");
        self.current.terminate(format!(
            "br i1 {condition}, label %{fail_label}, label %{cont_label}"
        ));
        self.push_block(fail_label);
        let text = self.gep_string(message);
        self.current.line(format!(
            "call void @loi_runtime_fail(ptr {text}, i64 {}, i64 {})",
            span.line, span.column
        ));
        self.current.terminate("unreachable".to_string());
        self.push_block(cont_label);
    }

    fn fresh(&mut self, prefix: &str) -> String {
        self.counter += 1;
        format!("{}{}", prefix, self.counter)
    }

    fn fresh_local(&mut self, name: &str) -> String {
        self.counter += 1;
        format!("%{}.{}", sanitize(name), self.counter)
    }

    fn fresh_label(&mut self, name: &str) -> String {
        self.counter += 1;
        format!("{}.{}", name, self.counter)
    }
}

const SUPPORTED_INTRINSICS: &[&str] = &[
    "callback",
    "print",
    "eprint",
    "panic",
    "print_int",
    "print_float",
    "printf",
    "format",
    "fmt::",
    "read_line",
    "read_stdin",
    "read_file",
    "write_file",
    "len",
    "view",
    "sqrt",
    "floor",
    "ceil",
    "fabs",
    "pow",
    "fmod",
    "clock_time",
    "sleep_ms",
    "assert_eq",
    "addr_of",
    "deref",
    "ptr_offset",
    "ptr_is_null",
    "ptr_null",
    "ptr_of",
    "slice_ptr",
    "zeroed",
];

fn is_signed(ty: &Ty) -> bool {
    matches!(ty, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64 | Ty::IntLiteral)
}

/// Bit width of an integer Loi type (booleans are not counted: their shifts
/// are rejected elsewhere).
fn int_bits(ty: &Ty) -> Option<usize> {
    match ty {
        Ty::I8 | Ty::U8 => Some(8),
        Ty::I16 | Ty::U16 => Some(16),
        Ty::I32 | Ty::U32 | Ty::IntLiteral => Some(32),
        Ty::I64 | Ty::U64 => Some(64),
        _ => None,
    }
}

/// The most negative value of a signed type, in LLVM integer syntax.
fn signed_min(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::I8 => Some("-128"),
        Ty::I16 => Some("-32768"),
        Ty::I32 | Ty::IntLiteral => Some("-2147483648"),
        Ty::I64 => Some("-9223372036854775808"),
        _ => None,
    }
}

fn op_to_binary(op: AssignOp) -> BinaryOp {
    match op {
        AssignOp::Add => BinaryOp::Add,
        AssignOp::Sub => BinaryOp::Sub,
        AssignOp::Mul => BinaryOp::Mul,
        AssignOp::Div => BinaryOp::Div,
        AssignOp::Mod => BinaryOp::Mod,
        AssignOp::BitAnd => BinaryOp::BitAnd,
        AssignOp::BitOr => BinaryOp::BitOr,
        AssignOp::BitXor => BinaryOp::BitXor,
        AssignOp::Shl => BinaryOp::Shl,
        AssignOp::Shr => BinaryOp::Shr,
        AssignOp::Assign => BinaryOp::Add,
    }
}

fn sanitize(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' || ch == '.' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// LLVM local type identifiers cannot contain `::`, which qualified imports
/// use in their Loi names. Mirror the C11 `loi_t_` prefix so both backends have
/// a stable, collision-free spelling for each shape.
fn llvm_type_name(name: &str) -> String {
    format!("%loi_t_{}", sanitize(name))
}

/// Fold a negative integer literal into an LLVM constant of the expected
/// signed width. Returns `None` if the literal is malformed or out of range.
fn negative_int_literal(text: &str, ty: &Ty) -> Option<String> {
    let cleaned = text.replace('_', "");
    // Unquoted compile-time values carry their sign in the text, while source
    // negation wraps a positive magnitude. In both cases the folded constant is
    // the negation of the magnitude after stripping an optional leading '-'.
    let magnitude = cleaned.strip_prefix('-').unwrap_or(cleaned.as_str());
    let (radix, digits) = if let Some(rest) = magnitude
        .strip_prefix("0x")
        .or_else(|| magnitude.strip_prefix("0X"))
    {
        (16, rest)
    } else if let Some(rest) = magnitude
        .strip_prefix("0b")
        .or_else(|| magnitude.strip_prefix("0B"))
    {
        (2, rest)
    } else {
        (10, magnitude)
    };
    let parsed = i128::from_str_radix(digits, radix).ok()?;
    let value = parsed.checked_neg()?;
    let bits = match ty {
        Ty::I8 => 8,
        Ty::I16 => 16,
        Ty::I32 | Ty::IntLiteral => 32,
        Ty::I64 => 64,
        _ => return None,
    };
    let min = -(1i128 << (bits - 1));
    let max = (1i128 << (bits - 1)) - 1;
    if value < min || value > max {
        return None;
    }
    Some(value.to_string())
}

fn int_literal(text: &str, ty: &Ty) -> Result<String, String> {
    let text = text.replace('_', "");
    // Unquoting a compile-time integer can produce a signed literal directly,
    // unlike the parser which wraps it in a unary negation. Accept that form so
    // `splice require_range(-40, ...)` lowers to the same IR as `-40` in source.
    if text.starts_with('-')
        && let Some(negative) = negative_int_literal(&text, ty)
    {
        return Ok(negative);
    }
    let value = if let Some(hex) = text.strip_prefix("0x").or_else(|| text.strip_prefix("0X")) {
        u128::from_str_radix(hex, 16)
    } else if let Some(binary) = text.strip_prefix("0b").or_else(|| text.strip_prefix("0B")) {
        u128::from_str_radix(binary, 2)
    } else {
        text.parse::<u128>()
    }
    .map_err(|_| format!("LLVM backend could not parse integer literal '{text}'"))?;
    Ok(value.to_string())
}

/// LLVM requires a decimal point in the mantissa even when an exponent is
/// present: `1e-6` is parsed as an integer constant, while `1.0e-6` is valid.
fn normalize_float_text(text: String) -> String {
    if let Some(position) = text.find(['e', 'E']) {
        if !text[..position].contains('.') {
            let mut normalized = text;
            normalized.insert_str(position, ".0");
            return normalized;
        }
        return text;
    }
    if text.contains('.') {
        text
    } else {
        format!("{text}.0")
    }
}

fn float_literal(text: &str, ty: &Ty) -> String {
    let text = text.replace('_', "");
    if *ty == Ty::F32 {
        return text
            .parse::<f32>()
            .map(|value| format!("0x{:016X}", (value as f64).to_bits()))
            .unwrap_or_else(|_| normalize_float_text(text.clone()));
    }
    let parsed = text
        .parse::<f64>()
        .map(|value| format!("{value:?}"))
        .unwrap_or(text.clone());
    normalize_float_text(parsed)
}

fn escape(text: &str) -> String {
    let mut out = String::new();
    for byte in text.as_bytes() {
        match byte {
            b'"' => out.push_str("\\22"),
            b'\\' => out.push_str("\\5C"),
            b'\n' => out.push_str("\\0A"),
            b'\r' => out.push_str("\\0D"),
            b'\t' => out.push_str("\\09"),
            0x20..=0x7E => out.push(*byte as char),
            other => out.push_str(&format!("\\{other:02X}")),
        }
    }
    out.push_str("\\00");
    out
}

fn declare_float_helper_decls() -> String {
    "@.loi_float_fmt = internal constant [5 x i8] c\"%.*g\\00\"\n".to_string()
}

fn loi_print_float_helper(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"define void @loi_print_float(double %value) {
entry:
  %buf = alloca [32 x i8]
  %precision = alloca i32
  store i32 1, ptr %precision
  br label %loop

loop:
  %prec = load i32, ptr %precision
  %within = icmp ule i32 %prec, 17
  br i1 %within, label %body, label %fallback

body:
  %fmt = getelementptr inbounds [5 x i8], ptr @.loi_float_fmt, i64 0, i64 0
  %bufptr = getelementptr inbounds [32 x i8], ptr %buf, i64 0, i64 0
  %written = call i32 (ptr, __SZ__, ptr, ...) @snprintf(ptr %bufptr, __SZ__ 32, ptr %fmt, i32 %prec, double %value)
  %parsed = call double @strtod(ptr %bufptr, ptr null)
  %same = fcmp oeq double %parsed, %value
  br i1 %same, label %done, label %next

next:
  %incremented = add i32 %prec, 1
  store i32 %incremented, ptr %precision
  br label %loop

fallback:
  %final = getelementptr inbounds [32 x i8], ptr %buf, i64 0, i64 0
  %stdout = call ptr @loi_stream(i32 1)
  call i32 @fputs(ptr %final, ptr %stdout)
  ret void

done:
  %donebuf = getelementptr inbounds [32 x i8], ptr %buf, i64 0, i64 0
  %donestream = call ptr @loi_stream(i32 1)
  call i32 @fputs(ptr %donebuf, ptr %donestream)
  ret void
}

declare double @strtod(ptr, ptr)
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
    }
    s
}

/// POSIX millisecond sleep. The helper mirrors `nanosleep` retries from the
/// C11 runtime so LLVM builds do not need a C shim for the clock package.
fn loi_sleep_ms_helper(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
%LoiTimespec = type { i64, __LG__ }

declare i32 @nanosleep(ptr, ptr)

define void @loi_sleep_ms(i32 %millis) {
entry:
  %negative = icmp slt i32 %millis, 0
  br i1 %negative, label %done, label %setup

setup:
  %ms64 = sext i32 %millis to i64
  %seconds = sdiv i64 %ms64, 1000
  %remainder = srem i64 %ms64, 1000
  %nanos64 = mul i64 %remainder, 1000000
__NANOS_CONVERT__
  %request = alloca %LoiTimespec, align 8
  %remaining = alloca %LoiTimespec, align 8
  %sec_ptr = getelementptr %LoiTimespec, ptr %request, i32 0, i32 0
  store i64 %seconds, ptr %sec_ptr, align 8
  %nsec_ptr = getelementptr %LoiTimespec, ptr %request, i32 0, i32 1
  store __LG__ %nanos, ptr %nsec_ptr
  br label %loop

loop:
  %status = call i32 @nanosleep(ptr %request, ptr %remaining)
  %finished = icmp eq i32 %status, 0
  br i1 %finished, label %done, label %resume

resume:
  %rest_sec_ptr = getelementptr %LoiTimespec, ptr %remaining, i32 0, i32 0
  %rest_sec = load i64, ptr %rest_sec_ptr, align 8
  %rest_nsec_ptr = getelementptr %LoiTimespec, ptr %remaining, i32 0, i32 1
  %rest_nsec = load __LG__, ptr %rest_nsec_ptr
  store i64 %rest_sec, ptr %sec_ptr, align 8
  store __LG__ %rest_nsec, ptr %nsec_ptr
  br label %loop

done:
  ret void
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__LG__", lg);
    if lg == "i32" {
        s = s.replace("__NANOS_CONVERT__", "  %nanos = trunc i64 %nanos64 to i32");
    } else {
        s = s.replace("__NANOS_CONVERT__", "  %nanos = add i64 %nanos64, 0");
    }
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
    }
    s
}

/// Symbols implemented by the LLVM backend itself, matching the ABI of
/// `stdlib/ffi_wrap.c` so `stdlib/stdio.loi` needs no `--c-source` here.
const LLVM_STDIO_HELPERS: &[&str] = &[
    "loi_stdio_read_exact",
    "loi_stdio_write_all",
    "loi_stdio_flush",
];

/// Byte-exact framed I/O on the C `FILE*` streams. The loop and error contract
/// mirror `stdlib/ffi_wrap.c`; LLVM calls libc directly instead of linking a
/// C translation unit, preserving ordering with `print` and `printf`.
fn loi_stdio_helpers(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
declare __SZ__ @fread(ptr, __SZ__, __SZ__, ptr)
declare i32 @fflush(ptr)

define __SZ__ @loi_stdio_read_exact(ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %empty = icmp eq __SZ__ %len, 0
  br i1 %empty, label %done, label %check_buffer

check_buffer:
  %missing = icmp eq ptr %buffer, null
  br i1 %missing, label %invalid, label %loop

invalid:
  ret __SZ__ -1

loop:
  %total = phi __SZ__ [ 0, %check_buffer ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %read

read:
  %dest = getelementptr i8, ptr %buffer, __SZ__ %total
  %stream = call ptr @loi_stream(i32 0)
  %got_bytes = call __SZ__ @fread(ptr %dest, __SZ__ 1, __SZ__ %remaining, ptr %stream)
  %stalled = icmp eq __SZ__ %got_bytes, 0
  br i1 %stalled, label %eof, label %got

eof:
  %error = call i32 @ferror(ptr %stream)
  %failed = icmp ne i32 %error, 0
  br i1 %failed, label %invalid, label %done

got:
  %next = add __SZ__ %total, %got_bytes
  br label %loop

done:
  %result = phi __SZ__ [ 0, %entry ], [ %total, %loop ], [ %total, %eof ]
  ret __SZ__ %result
}

define __SZ__ @loi_stdio_write_all(%LoiSlice %data) {
entry:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop

invalid:
  ret __SZ__ -1

loop:
  %total = phi __SZ__ [ 0, %entry ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %write

write:
  %source = getelementptr i8, ptr %buffer, __SZ__ %total
  %stream = call ptr @loi_stream(i32 1)
  %put_bytes = call __SZ__ @fwrite(ptr %source, __SZ__ 1, __SZ__ %remaining, ptr %stream)
  %stalled = icmp eq __SZ__ %put_bytes, 0
  br i1 %stalled, label %eof, label %got

eof:
  %error = call i32 @ferror(ptr %stream)
  %failed = icmp ne i32 %error, 0
  br i1 %failed, label %invalid, label %done

got:
  %next = add __SZ__ %total, %put_bytes
  br label %loop

done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %eof ]
  ret __SZ__ %result
}

define void @loi_stdio_flush() {
entry:
  %stream = call ptr @loi_stream(i32 1)
  %result = call i32 @fflush(ptr %stream)
  ret void
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
    }
    s
}

/// Symbols already declared by the emitted runtime, so the extern-flow
/// declaration pass must not emit a second `declare`.
const LLVM_PREDECLARED_EXTERNS: &[&str] = &["exit", "close", "malloc", "free"];

/// Symbols implemented by the LLVM backend for `stdlib/os/env.loi`.
const LLVM_ENV_HELPERS: &[&str] = &[
    "loi_os_has_env",
    "loi_os_env_i32",
    "loi_os_getenv",
    "loi_os_errno",
];

/// Environment access that mirrors `stdlib/ffi_wrap.c`. `loi_os_pid` and
/// `loi_os_exit` already bind to libc directly and need no local helper.
fn loi_env_helpers(sz: &str, lg: &str, windows: bool) -> String {
    let mut s = String::from(
        r#"
define i1 @loi_os_has_env(ptr %name) {
entry:
  %missing_name = icmp eq ptr %name, null
  br i1 %missing_name, label %absent, label %lookup

lookup:
  %value = call ptr @getenv(ptr %name)
  %found = icmp ne ptr %value, null
  ret i1 %found

absent:
  ret i1 false
}

define i32 @loi_os_env_i32(ptr %name, i32 %fallback) {
entry:
  %missing_name = icmp eq ptr %name, null
  br i1 %missing_name, label %fallback_block, label %lookup

lookup:
  %text = call ptr @getenv(ptr %name)
  %missing = icmp eq ptr %text, null
  br i1 %missing, label %fallback_block, label %first_byte

first_byte:
  %first = load i8, ptr %text
  %empty = icmp eq i8 %first, 0
  br i1 %empty, label %fallback_block, label %convert

convert:
  %end = alloca ptr
  %raw = call __LG__ @strtol(ptr %text, ptr %end, i32 10)
  %value = __STRTOL_EXTEND__
  %endptr = load ptr, ptr %end
  %no_digits = icmp eq ptr %endptr, %text
  %terminator = load i8, ptr %endptr
  %trailing = icmp ne i8 %terminator, 0
  %too_small = icmp slt __SZ__ %value, -2147483648
  %too_large = icmp sgt __SZ__ %value, 2147483647
  %invalid_end = or i1 %no_digits, %trailing
  %invalid_low = or i1 %invalid_end, %too_small
  %invalid = or i1 %invalid_low, %too_large
  br i1 %invalid, label %fallback_block, label %ok

fallback_block:
  ret i32 %fallback

ok:
  %result = trunc __SZ__ %value to i32
  ret i32 %result
}

define i64 @loi_os_getenv(%LoiSlice %name, ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %name_len = extractvalue %LoiSlice %name, 1
  %name_data = extractvalue %LoiSlice %name, 0
  %data_len = extractvalue %LoiSlice %data, 1
  %data_data = extractvalue %LoiSlice %data, 0
  %name_nonempty = icmp ne __SZ__ %name_len, 0
  %name_missing = icmp eq ptr %name_data, null
  %bad_name = and i1 %name_nonempty, %name_missing
  br i1 %bad_name, label %invalid, label %allocate

allocate:
  %key_size = add __SZ__ %name_len, 1
  %key = call ptr @malloc(__SZ__ %key_size)
  %alloc_failed = icmp eq ptr %key, null
  br i1 %alloc_failed, label %invalid, label %copy_key

copy_key:
  %nonempty = icmp ne __SZ__ %name_len, 0
  br i1 %nonempty, label %copy_bytes, label %terminate

copy_bytes:
  %copied = call ptr @memcpy(ptr %key, ptr %name_data, __SZ__ %name_len)
  br label %terminate

terminate:
  %end = getelementptr i8, ptr %key, __SZ__ %name_len
  store i8 0, ptr %end
  %value = call ptr @getenv(ptr %key)
  call void @free(ptr %key)
  %missing = icmp eq ptr %value, null
  br i1 %missing, label %invalid, label %length

length:
  %full = call __SZ__ @strlen(ptr %value)
  %fits = icmp ult __SZ__ %full, %data_len
  %count = select i1 %fits, __SZ__ %full, __SZ__ %data_len
  %has_bytes = icmp ne __SZ__ %count, 0
  br i1 %has_bytes, label %check_data, label %done

check_data:
  %null_data = icmp eq ptr %data_data, null
  br i1 %null_data, label %invalid, label %copy_value

copy_value:
  %written = call ptr @memcpy(ptr %data_data, ptr %value, __SZ__ %count)
  br label %done

done:
__ENV_DONE_RETURN__

invalid:
  ret i64 -1
}

__ERRNO_DEFINITION__
"#,
    );
    let errno_definition = if windows {
        "declare ptr @_errno()\n\
         define i32 @loi_os_errno() {\n\
         entry:\n\
           %location = call ptr @_errno()\n\
           %value = load i32, ptr %location\n\
           ret i32 %value\n\
         }\n"
    } else {
        "declare extern_weak ptr @__errno_location()\n\
         declare extern_weak ptr @__errno()\n\
         define i32 @loi_os_errno() {\n\
         entry:\n\
           %glibc = icmp ne ptr @__errno_location, null\n\
           br i1 %glibc, label %glibc_call, label %bionic_call\n\
         glibc_call:\n\
           %location = call ptr @__errno_location()\n\
           %value = load i32, ptr %location\n\
           ret i32 %value\n\
         bionic_call:\n\
           %bionic_location = call ptr @__errno()\n\
           %bionic_value = load i32, ptr %bionic_location\n\
           ret i32 %bionic_value\n\
         }\n"
    };
    let strtol_extend = if sz == lg {
        format!("add {sz} %raw, 0")
    } else {
        format!("sext {lg} %raw to {sz}")
    };
    s = s
        .replace("__ERRNO_DEFINITION__", errno_definition)
        .replace("__STRTOL_EXTEND__", &strtol_extend)
        .replace("__SZ__", sz)
        .replace("__LG__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "__ENV_DONE_RETURN__",
            "  %full64 = zext i32 %full to i64\n  ret i64 %full64",
        );
    } else {
        s = s.replace("__ENV_DONE_RETURN__", "  ret i64 %full");
    }
    s
}

/// Symbols implemented by the LLVM backend for `stdlib/os/file.loi`. `close`
/// binds directly to libc and needs no local helper.
const LLVM_FILE_HELPERS: &[&str] = &[
    "loi_io_open",
    "loi_os_path_exists",
    "loi_io_read",
    "loi_io_write",
];

/// POSIX/Windows file helpers mirroring `stdlib/ffi_wrap.c`. Paths arrive as
/// Loi slices and are copied into NUL-terminated buffers before entering libc.
fn loi_file_helpers(sz: &str, lg: &str, windows: bool) -> String {
    let mut s = String::from(
        r#"
declare i32 @open(ptr, i32, ...)
declare i32 @access(ptr, i32)
declare __SZ__ @read(i32, ptr, __SZ__)
declare __SZ__ @write(i32, ptr, __SZ__)

define i32 @loi_io_open(ptr %path, i32 %write) {
entry:
  %missing = icmp eq ptr %path, null
  br i1 %missing, label %invalid, label %flags

flags:
  %writing = icmp ne i32 %write, 0
  %read_flags = select i1 %writing, i32 577, i32 0
  %fd = call i32 (ptr, i32, ...) @open(ptr %path, i32 %read_flags, i32 420)
  %failed = icmp slt i32 %fd, 0
  br i1 %failed, label %invalid, label %ok

invalid:
  ret i32 -1

ok:
  ret i32 %fd
}

define i1 @loi_os_path_exists(%LoiSlice %path) {
entry:
  %len = extractvalue %LoiSlice %path, 1
  %data = extractvalue %LoiSlice %path, 0
  %empty = icmp eq __SZ__ %len, 0
  br i1 %empty, label %absent, label %check_data

check_data:
  %missing = icmp eq ptr %data, null
  br i1 %missing, label %absent, label %copy

copy:
  %size = add __SZ__ %len, 1
  %buffer = call ptr @malloc(__SZ__ %size)
  %alloc_failed = icmp eq ptr %buffer, null
  br i1 %alloc_failed, label %absent, label %memcpy

memcpy:
  %copied = call ptr @memcpy(ptr %buffer, ptr %data, __SZ__ %len)
  %end = getelementptr i8, ptr %buffer, __SZ__ %len
  store i8 0, ptr %end
  %status = call i32 @access(ptr %buffer, i32 0)
  call void @free(ptr %buffer)
  %found = icmp eq i32 %status, 0
  br i1 %found, label %present, label %absent

present:
  ret i1 true

absent:
  ret i1 false
}

define i64 @loi_io_read(i32 %fd, ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %invalid, label %check_data

check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop

invalid:
  ret i64 -1

loop:
  %total = phi __SZ__ [ 0, %check_data ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %read

read:
  %dest = getelementptr i8, ptr %buffer, __SZ__ %total
  %got_bytes = call __SZ__ @read(i32 %fd, ptr %dest, __SZ__ %remaining)
  %stalled = icmp slt __SZ__ %got_bytes, 1
  br i1 %stalled, label %check_error, label %got

check_error:
  %negative = icmp slt __SZ__ %got_bytes, 0
  br i1 %negative, label %invalid, label %done

got:
  %next = add __SZ__ %total, %got_bytes
  br label %loop

done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %check_error ]
__IO_READ_DONE_RETURN__
}

define i64 @loi_io_write(i32 %fd, %LoiSlice %data) {
entry:
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %invalid, label %check_data

check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %invalid_buffer = and i1 %has_data, %missing
  br i1 %invalid_buffer, label %invalid, label %loop

invalid:
  ret i64 -1

loop:
  %total = phi __SZ__ [ 0, %check_data ], [ %next, %got ]
  %remaining = sub __SZ__ %len, %total
  %complete = icmp eq __SZ__ %remaining, 0
  br i1 %complete, label %done, label %write

write:
  %source = getelementptr i8, ptr %buffer, __SZ__ %total
  %put_bytes = call __SZ__ @write(i32 %fd, ptr %source, __SZ__ %remaining)
  %stalled = icmp slt __SZ__ %put_bytes, 1
  br i1 %stalled, label %check_error_write, label %got

check_error_write:
  %negative = icmp slt __SZ__ %put_bytes, 0
  br i1 %negative, label %invalid, label %done

got:
  %next = add __SZ__ %total, %put_bytes
  br label %loop

done:
  %result = phi __SZ__ [ %total, %loop ], [ %total, %check_error_write ]
__IO_WRITE_DONE_RETURN__
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__LG__", lg);
    if windows {
        // UCRT spells the POSIX names with a leading underscore, uses Windows
        // `_O_*` flags and returns `int` (32-bit `long` is not used here).
        s = s
            .replace("declare i32 @open(ptr, i32, ...)", "declare i32 @_open(ptr, i32, i32)")
            .replace("declare i32 @access(ptr, i32)", "declare i32 @_access(ptr, i32)")
            .replace(
                &format!("declare {sz} @read(i32, ptr, {sz})"),
                "declare i32 @_read(i32, ptr, i32)",
            )
            .replace(
                &format!("declare {sz} @write(i32, ptr, {sz})"),
                "declare i32 @_write(i32, ptr, i32)",
            )
            .replace(
                "select i1 %writing, i32 577, i32 0",
                "select i1 %writing, i32 33537, i32 32768",
            )
            .replace(
                "@open(ptr %path, i32 %read_flags, i32 420)",
                "@_open(ptr %path, i32 %read_flags, i32 384)",
            )
            .replace("@access(ptr %buffer, i32 0)", "@_access(ptr %buffer, i32 0)")
            .replace(
                &format!("  %got_bytes = call {sz} @read(i32 %fd, ptr %dest, {sz} %remaining)"),
                &format!(
                    "  %remaining32 = trunc {sz} %remaining to i32\n  %raw_got = call i32 @_read(i32 %fd, ptr %dest, i32 %remaining32)\n  %got_bytes = sext i32 %raw_got to {sz}"
                ),
            )
            .replace(
                &format!("  %put_bytes = call {sz} @write(i32 %fd, ptr %source, {sz} %remaining)"),
                &format!(
                    "  %remaining32 = trunc {sz} %remaining to i32\n  %raw_put = call i32 @_write(i32 %fd, ptr %source, i32 %remaining32)\n  %put_bytes = sext i32 %raw_put to {sz}"
                ),
            );
    }
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "__ENV_DONE_RETURN__",
            "  %full64 = zext i32 %full to i64\n  ret i64 %full64",
        );
        s = s.replace(
            "__IO_READ_DONE_RETURN__",
            "  %result64 = zext i32 %result to i64\n  ret i64 %result64",
        );
        s = s.replace(
            "__IO_WRITE_DONE_RETURN__",
            "  %result64 = zext i32 %result to i64\n  ret i64 %result64",
        );
    } else {
        s = s.replace("__ENV_DONE_RETURN__", "  ret i64 %full");
        s = s.replace("__IO_READ_DONE_RETURN__", "  ret i64 %result");
        s = s.replace("__IO_WRITE_DONE_RETURN__", "  ret i64 %result");
    }
    s
}

/// Symbols implemented by the LLVM backend for `stdlib/net/socket.loi`.
const LLVM_NET_HELPERS: &[&str] = &["loi_net_tcp_connect", "loi_net_send", "loi_net_recv"];

const ALL_HELPER_SYMBOLS: &[&str] = &[
    "loi_stdio_read_exact",
    "loi_stdio_write_all",
    "loi_stdio_flush",
    "loi_os_has_env",
    "loi_os_env_i32",
    "loi_os_getenv",
    "loi_os_errno",
    "loi_io_open",
    "loi_os_path_exists",
    "loi_io_read",
    "loi_io_write",
    "loi_net_tcp_connect",
    "loi_net_send",
    "loi_net_recv",
];

/// TCP client helpers matching `stdlib/ffi_wrap.c`. The 16-byte `sockaddr_in`
/// is assembled with explicit stores so no C header layout leaks into IR.
fn loi_net_helpers(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
declare i32 @socket(i32, i32, i32)
declare i32 @connect(ptr, ptr, i32)
declare i32 @htons(i32)
declare i32 @inet_addr(ptr)
declare __SZ__ @send(i32, ptr, __SZ__, i32)
declare __SZ__ @recv(i32, ptr, __SZ__, i32)

define i32 @loi_net_tcp_connect(ptr %host, i32 %port) {
entry:
  %missing = icmp eq ptr %host, null
  %zero_port = icmp eq i32 %port, 0
  %too_large = icmp ugt i32 %port, 65535
  %invalid_port = or i1 %zero_port, %too_large
  %invalid = or i1 %missing, %invalid_port
  br i1 %invalid, label %fail, label %socket

socket:
  %fd = call i32 @socket(i32 2, i32 1, i32 0)
  %failed = icmp slt i32 %fd, 0
  br i1 %failed, label %fail, label %address

address:
  %sockaddr = alloca [16 x i8]
  %base = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, __SZ__ 0
  store i8 2, ptr %base
  %zero = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, __SZ__ 1
  store i8 0, ptr %zero
  %port_word = call i32 @htons(i32 %port)
  %port_net = trunc i32 %port_word to i16
  %port_ptr = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, i64 2
  store i16 %port_net, ptr %port_ptr
  %addr = call i32 @inet_addr(ptr %host)
  %bad_addr = icmp eq i32 %addr, -1
  br i1 %bad_addr, label %close, label %addr_store

addr_store:
  %addr_ptr = getelementptr [16 x i8], ptr %sockaddr, __SZ__ 0, i64 4
  store i32 %addr, ptr %addr_ptr
  %status = call i32 @connect(i32 %fd, ptr %base, i32 16)
  %connected = icmp eq i32 %status, 0
  br i1 %connected, label %ok, label %close

close:
  %closed = call i32 @close(i32 %fd)
  br label %fail

fail:
  ret i32 -1

ok:
  ret i32 %fd
}

define i64 @loi_net_send(i32 %fd, %LoiSlice %data) {
entry:
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %fail, label %check_data

check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %bad_buffer = and i1 %has_data, %missing
  br i1 %bad_buffer, label %fail, label %send

send:
  %written = call __SZ__ @send(i32 %fd, ptr %buffer, __SZ__ %len, i32 0)
__NET_SEND_RETURN__

fail:
  ret i64 -1
}

define i64 @loi_net_recv(i32 %fd, ptr %data_ptr) {
entry:
  %data = load %LoiSlice, ptr %data_ptr
  %invalid_fd = icmp slt i32 %fd, 0
  br i1 %invalid_fd, label %fail, label %check_data

check_data:
  %len = extractvalue %LoiSlice %data, 1
  %buffer = extractvalue %LoiSlice %data, 0
  %has_data = icmp ne __SZ__ %len, 0
  %missing = icmp eq ptr %buffer, null
  %bad_buffer = and i1 %has_data, %missing
  br i1 %bad_buffer, label %fail, label %recv

recv:
  %received = call __SZ__ @recv(i32 %fd, ptr %buffer, __SZ__ %len, i32 0)
__NET_RECV_RETURN__

fail:
  ret i64 -1
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "__NET_SEND_RETURN__",
            "  %written64 = sext i32 %written to i64\n  ret i64 %written64",
        );
        s = s.replace(
            "__NET_RECV_RETURN__",
            "  %received64 = sext i32 %received to i64\n  ret i64 %received64",
        );
    } else {
        s = s.replace("__NET_SEND_RETURN__", "  ret i64 %written");
        s = s.replace("__NET_RECV_RETURN__", "  ret i64 %received");
    }
    s
}

/// Reads one line from stdin into the caller's `protect` region. The loop and
/// CRLF handling mirror `loi_read_line` in the C11 prelude; the temporary buffer
/// is heap allocated and released before the arena slice is returned.
fn loi_read_line_helper(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
declare i32 @getchar()

@.loi_read_line_oom = internal constant [28 x i8] c"out of memory reading stdin\00"
@.loi_read_line_large = internal constant [25 x i8] c"stdin input is too large\00"
@.loi_read_line_error = internal constant [21 x i8] c"could not read stdin\00"

define %LoiSlice @loi_read_line(i64 %line, i64 %column) {
entry:
  %cap = alloca __SZ__
  %len = alloca __SZ__
  %buf = alloca ptr
  store __SZ__ 128, ptr %cap
  store __SZ__ 0, ptr %len
  %initial = call ptr @malloc(__SZ__ 128)
  %initial_failed = icmp eq ptr %initial, null
  br i1 %initial_failed, label %fail_oom, label %ready

ready:
  store ptr %initial, ptr %buf
  br label %read_loop

read_loop:
  %ch = call i32 @getchar()
  %at_eof = icmp eq i32 %ch, -1
  br i1 %at_eof, label %finish, label %newline_check

newline_check:
  %is_newline = icmp eq i32 %ch, 10
  br i1 %is_newline, label %finish, label %capacity_check

capacity_check:
  %cur_len = load __SZ__, ptr %len
  %cur_cap = load __SZ__, ptr %cap
  %is_full = icmp eq __SZ__ %cur_len, %cur_cap
  br i1 %is_full, label %grow_check, label %append

grow_check:
  %too_large = icmp ugt __SZ__ %cur_cap, 9223372036854775807
  br i1 %too_large, label %fail_large, label %grow

grow:
  %new_cap = shl __SZ__ %cur_cap, 1
  %cur_buf = load ptr, ptr %buf
  %grown = call ptr @realloc(ptr %cur_buf, __SZ__ %new_cap)
  %realloc_failed = icmp eq ptr %grown, null
  br i1 %realloc_failed, label %fail_oom, label %grown_ok

grown_ok:
  store ptr %grown, ptr %buf
  store __SZ__ %new_cap, ptr %cap
  br label %append

append:
  %append_buf = load ptr, ptr %buf
  %append_len = load __SZ__, ptr %len
  %slot = getelementptr inbounds i8, ptr %append_buf, __SZ__ %append_len
  %byte = trunc i32 %ch to i8
  store i8 %byte, ptr %slot
  %next_len = add __SZ__ %append_len, 1
  store __SZ__ %next_len, ptr %len
  br label %read_loop

finish:
  %stream = call ptr @loi_stream(i32 0)
  %read_error = call i32 @ferror(ptr %stream)
  %failed = icmp ne i32 %read_error, 0
  br i1 %failed, label %fail_error, label %strip_cr

strip_cr:
  %final_len = load __SZ__, ptr %len
  %empty = icmp eq __SZ__ %final_len, 0
  br i1 %empty, label %copy, label %last_byte

last_byte:
  %final_buf = load ptr, ptr %buf
  %last_index = sub __SZ__ %final_len, 1
  %last_ptr = getelementptr inbounds i8, ptr %final_buf, __SZ__ %last_index
  %last = load i8, ptr %last_ptr
  %is_cr = icmp eq i8 %last, 13
  br i1 %is_cr, label %shorten, label %copy

shorten:
  %shorter = sub __SZ__ %final_len, 1
  store __SZ__ %shorter, ptr %len
  br label %copy

copy:
  %copy_len = load __SZ__, ptr %len
  %copy_buf = load ptr, ptr %buf
  %memory = call ptr @loi_alloc(__SZ__ %copy_len, i64 %line, i64 %column)
  %nonempty = icmp ne __SZ__ %copy_len, 0
  br i1 %nonempty, label %do_copy, label %release

do_copy:
  %copied = call ptr @memcpy(ptr %memory, ptr %copy_buf, __SZ__ %copy_len)
  br label %release

release:
  %old_buf = load ptr, ptr %buf
  call void @free(ptr %old_buf)
  %slice = insertvalue %LoiSlice undef, ptr %memory, 0
  %result = insertvalue %LoiSlice %slice, __SZ__ %copy_len, 1
  ret %LoiSlice %result

fail_large:
  %large_text = getelementptr inbounds [25 x i8], ptr @.loi_read_line_large, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %large_text, i64 %line, i64 %column)
  unreachable

fail_oom:
  %oom_text = getelementptr inbounds [28 x i8], ptr @.loi_read_line_oom, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %oom_text, i64 %line, i64 %column)
  unreachable

fail_error:
  %error_text = getelementptr inbounds [21 x i8], ptr @.loi_read_line_error, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %error_text, i64 %line, i64 %column)
  unreachable
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "icmp ugt i32 %cur_cap, 9223372036854775807",
            "icmp ugt i32 %cur_cap, 2147483647",
        );
    }
    s
}

/// File I/O for the `read_file` / `write_file` intrinsics. This mirrors the
/// C11 prelude: paths are copied to a NUL-terminated temporary buffer, reads are
/// allocated in the caller's `protect` arena and write failures are reported as
/// `false` rather than trapped.
fn loi_file_io_helpers(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
declare ptr @fopen(ptr, ptr)
declare i32 @fclose(ptr)
declare i32 @fseek(ptr, __SZ__, i32)
declare __SZ__ @ftell(ptr)
declare __SZ__ @fread(ptr, __SZ__, __SZ__, ptr)

@.loi_path_oom = internal constant [32 x i8] c"out of memory reading file path\00"
@.loi_file_open_fail = internal constant [20 x i8] c"could not open file\00"
@.loi_file_read_fail = internal constant [20 x i8] c"could not read file\00"
@.loi_file_rb = internal constant [3 x i8] c"rb\00"
@.loi_file_wb = internal constant [3 x i8] c"wb\00"

define ptr @loi_temp_path(%LoiSlice %path, i64 %line, i64 %column) {
entry:
  %len = extractvalue %LoiSlice %path, 1
  %size = add __SZ__ %len, 1
  %name = call ptr @malloc(__SZ__ %size)
  %failed = icmp eq ptr %name, null
  br i1 %failed, label %fail, label %copy

fail:
  %msg = getelementptr inbounds [32 x i8], ptr @.loi_path_oom, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable

copy:
  %data = extractvalue %LoiSlice %path, 0
  %nonempty = icmp ne __SZ__ %len, 0
  br i1 %nonempty, label %do_copy, label %terminate

do_copy:
  call ptr @memcpy(ptr %name, ptr %data, __SZ__ %len)
  br label %terminate

terminate:
  %end = getelementptr inbounds i8, ptr %name, __SZ__ %len
  store i8 0, ptr %end
  ret ptr %name
}

define %LoiSlice @loi_read_file(%LoiSlice %path, i64 %line, i64 %column) {
entry:
  %name = call ptr @loi_temp_path(%LoiSlice %path, i64 %line, i64 %column)
  %mode = getelementptr inbounds [3 x i8], ptr @.loi_file_rb, __SZ__ 0, __SZ__ 0
  %file = call ptr @fopen(ptr %name, ptr %mode)
  call void @free(ptr %name)
  %open_failed = icmp eq ptr %file, null
  br i1 %open_failed, label %fail_open, label %seek_end

fail_open:
  %open_msg = getelementptr inbounds [20 x i8], ptr @.loi_file_open_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %open_msg, i64 %line, i64 %column)
  unreachable

seek_end:
  %seeked = call i32 @fseek(ptr %file, __SZ__ 0, i32 2)
  %seek_failed = icmp ne i32 %seeked, 0
  br i1 %seek_failed, label %fail_read, label %tell

tell:
  %end = call __SZ__ @ftell(ptr %file)
  %invalid = icmp slt __SZ__ %end, 0
  br i1 %invalid, label %fail_read, label %rewind

rewind:
  %reset = call i32 @fseek(ptr %file, __SZ__ 0, i32 0)
  %reset_failed = icmp ne i32 %reset, 0
  br i1 %reset_failed, label %fail_read, label %allocate

allocate:
  %memory = call ptr @loi_alloc(__SZ__ %end, i64 %line, i64 %column)
  %with_data = insertvalue %LoiSlice undef, ptr %memory, 0
  %slice = insertvalue %LoiSlice %with_data, __SZ__ %end, 1
  %nonempty = icmp ne __SZ__ %end, 0
  br i1 %nonempty, label %read, label %close

read:
  %got = call __SZ__ @fread(ptr %memory, __SZ__ 1, __SZ__ %end, ptr %file)
  %short = icmp ne __SZ__ %got, %end
  br i1 %short, label %fail_read, label %close

close:
  %closed = call i32 @fclose(ptr %file)
  %close_failed = icmp ne i32 %closed, 0
  br i1 %close_failed, label %fail_after_close, label %done

done:
  ret %LoiSlice %slice

fail_after_close:
  %late_msg = getelementptr inbounds [20 x i8], ptr @.loi_file_read_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %late_msg, i64 %line, i64 %column)
  unreachable

fail_read:
  %discard = call i32 @fclose(ptr %file)
  %read_msg = getelementptr inbounds [20 x i8], ptr @.loi_file_read_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %read_msg, i64 %line, i64 %column)
  unreachable
}

define i1 @loi_write_file(%LoiSlice %path, %LoiSlice %data, i64 %line, i64 %column) {
entry:
  %result = alloca i1
  store i1 true, ptr %result
  %name = call ptr @loi_temp_path(%LoiSlice %path, i64 %line, i64 %column)
  %mode = getelementptr inbounds [3 x i8], ptr @.loi_file_wb, __SZ__ 0, __SZ__ 0
  %file = call ptr @fopen(ptr %name, ptr %mode)
  call void @free(ptr %name)
  %failed = icmp eq ptr %file, null
  br i1 %failed, label %no, label %write_check

write_check:
  %len = extractvalue %LoiSlice %data, 1
  %nonempty = icmp ne __SZ__ %len, 0
  br i1 %nonempty, label %write, label %close

write:
  %ptr = extractvalue %LoiSlice %data, 0
  %written = call __SZ__ @fwrite(ptr %ptr, __SZ__ 1, __SZ__ %len, ptr %file)
  %ok = icmp eq __SZ__ %written, %len
  store i1 %ok, ptr %result
  br label %close

close:
  %closed = call i32 @fclose(ptr %file)
  %close_failed = icmp ne i32 %closed, 0
  br i1 %close_failed, label %no, label %yes

yes:
  %final = load i1, ptr %result
  ret i1 %final

no:
  ret i1 false
}

@.loi_read_stdin_oom = internal constant [28 x i8] c"out of memory reading stdin\00"
@.loi_read_stdin_large = internal constant [25 x i8] c"stdin input is too large\00"
@.loi_read_stdin_error = internal constant [21 x i8] c"could not read stdin\00"

define %LoiSlice @loi_read_stdin(i64 %line, i64 %column) {
entry:
  %cap = alloca __SZ__
  %len = alloca __SZ__
  %buf = alloca ptr
  store __SZ__ 4096, ptr %cap
  store __SZ__ 0, ptr %len
  %initial = call ptr @malloc(__SZ__ 4096)
  %initial_failed = icmp eq ptr %initial, null
  br i1 %initial_failed, label %fail_oom, label %ready

ready:
  store ptr %initial, ptr %buf
  br label %read_loop

read_loop:
  %cur_len = load __SZ__, ptr %len
  %cur_cap = load __SZ__, ptr %cap
  %is_full = icmp eq __SZ__ %cur_len, %cur_cap
  br i1 %is_full, label %grow_check, label %read

grow_check:
  %too_large = icmp ugt __SZ__ %cur_cap, 9223372036854775807
  br i1 %too_large, label %fail_large, label %grow

grow:
  %new_cap = shl __SZ__ %cur_cap, 1
  %cur_buf = load ptr, ptr %buf
  %grown = call ptr @realloc(ptr %cur_buf, __SZ__ %new_cap)
  %realloc_failed = icmp eq ptr %grown, null
  br i1 %realloc_failed, label %fail_oom, label %grown_ok

grown_ok:
  store ptr %grown, ptr %buf
  store __SZ__ %new_cap, ptr %cap
  br label %read

read:
  %read_buf = load ptr, ptr %buf
  %read_len = load __SZ__, ptr %len
  %slot = getelementptr inbounds i8, ptr %read_buf, __SZ__ %read_len
  %cur_cap2 = load __SZ__, ptr %cap
  %remaining = sub __SZ__ %cur_cap2, %read_len
  %stream = call ptr @loi_stream(i32 0)
  %count = call __SZ__ @fread(ptr %slot, __SZ__ 1, __SZ__ %remaining, ptr %stream)
  %new_len = add __SZ__ %read_len, %count
  store __SZ__ %new_len, ptr %len
  %done = icmp eq __SZ__ %count, 0
  br i1 %done, label %finish, label %read_loop

finish:
  %finish_stream = call ptr @loi_stream(i32 0)
  %read_error = call i32 @ferror(ptr %finish_stream)
  %failed = icmp ne i32 %read_error, 0
  br i1 %failed, label %fail_error, label %copy

copy:
  %copy_len = load __SZ__, ptr %len
  %copy_buf = load ptr, ptr %buf
  %memory = call ptr @loi_alloc(__SZ__ %copy_len, i64 %line, i64 %column)
  %nonempty = icmp ne __SZ__ %copy_len, 0
  br i1 %nonempty, label %do_copy, label %release

do_copy:
  %copied = call ptr @memcpy(ptr %memory, ptr %copy_buf, __SZ__ %copy_len)
  br label %release

release:
  %old_buf = load ptr, ptr %buf
  call void @free(ptr %old_buf)
  %slice = insertvalue %LoiSlice undef, ptr %memory, 0
  %result = insertvalue %LoiSlice %slice, __SZ__ %copy_len, 1
  ret %LoiSlice %result

fail_large:
  %large_text = getelementptr inbounds [25 x i8], ptr @.loi_read_stdin_large, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %large_text, i64 %line, i64 %column)
  unreachable

fail_oom:
  %oom_text = getelementptr inbounds [28 x i8], ptr @.loi_read_stdin_oom, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %oom_text, i64 %line, i64 %column)
  unreachable

fail_error:
  %error_text = getelementptr inbounds [21 x i8], ptr @.loi_read_stdin_error, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %error_text, i64 %line, i64 %column)
  unreachable
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace(
            "icmp ugt i32 %cur_cap, 9223372036854775807",
            "icmp ugt i32 %cur_cap, 2147483647",
        );
    }
    s
}

/// Runtime helpers for the slice ABI. They mirror the C11 contracts: a bump
/// arena with a restorable top, checked indexing and byte-wise comparison.
/// `protect` saves and restores `@loi_arena_ptr` from generated code.
fn loi_slice_runtime(sz: &str, lg: &str) -> String {
    let mut s = String::from(
        r#"
%LoiCapEntry = type { ptr, __SZ__, __SZ__ }

declare i32 @fprintf(ptr, ptr, ...)
declare void @exit(i32)
declare ptr @malloc(__SZ__)
declare ptr @realloc(ptr, __SZ__)
declare i32 @memcmp(ptr, ptr, __SZ__)

@loi_arena_ptr = internal global ptr null
@loi_arena_end = internal global ptr null
@loi_cap_entries = internal global ptr null
@loi_cap_count = internal global __SZ__ 0
@loi_cap_capacity = internal global __SZ__ 0
@.loi_fail_fmt = internal constant [30 x i8] c"error: %s\0A  --> %s:%lld:%lld\0A\00"
@.loi_panic_fmt = internal constant [32 x i8] c"panic: %.*s\0A  --> %s:%lld:%lld\0A\00"
@.loi_arena_fail = internal constant [24 x i8] c"arena allocation failed\00"
@.loi_slice_alloc_fail = internal constant [26 x i8] c"slice allocation overflow\00"
@.loi_slice_repeat_overflow = internal constant [26 x i8] c"slice repetition overflow\00"
@.loi_slice_concat_overflow = internal constant [29 x i8] c"slice concatenation overflow\00"
@.loi_slice_to_cstr_overflow = internal constant [25 x i8] c"cstr conversion overflow\00"
@.loi_index_fail = internal constant [26 x i8] c"slice index out of bounds\00"
@.loi_view_fail = internal constant [25 x i8] c"view range out of bounds\00"
@.loi_len_fail = internal constant [30 x i8] c"slice length exceeds capacity\00"
@.loi_cap_fail = internal constant [29 x i8] c"capacity table out of memory\00"

define void @loi_runtime_fail(ptr %message, i64 %line, i64 %column) {
entry:
  %fmt = getelementptr inbounds [30 x i8], ptr @.loi_fail_fmt, __SZ__ 0, __SZ__ 0
  %file = getelementptr inbounds i8, ptr @.loi_source_file, __SZ__ 0
  %stream = call ptr @loi_stream(i32 2)
  %result = call i32 (ptr, ptr, ...) @fprintf(ptr %stream, ptr %fmt, ptr %message, ptr %file, i64 %line, i64 %column)
  call void @exit(i32 1)
  unreachable
}

define void @loi_panic(ptr %message, __SZ__ %length, i64 %line, i64 %column) {
entry:
  %fmt = getelementptr inbounds [32 x i8], ptr @.loi_panic_fmt, __SZ__ 0, __SZ__ 0
  %file = getelementptr inbounds i8, ptr @.loi_source_file, __SZ__ 0
  %stream = call ptr @loi_stream(i32 2)
  %length32 = trunc __SZ__ %length to i32
  %result = call i32 (ptr, ptr, ...) @fprintf(ptr %stream, ptr %fmt, i32 %length32, ptr %message, ptr %file, i64 %line, i64 %column)
  call void @exit(i32 1)
  unreachable
}

define void @loi_cap_set(ptr %data, __SZ__ %len, __SZ__ %cap) {
entry:
  %empty = icmp eq ptr %data, null
  br i1 %empty, label %done, label %scan

scan:
  %i = alloca __SZ__
  store __SZ__ 0, ptr %i
  br label %scan.cond

scan.cond:
  %at = load __SZ__, ptr %i
  %count = load __SZ__, ptr @loi_cap_count
  %more = icmp ult __SZ__ %at, %count
  br i1 %more, label %scan.body, label %append

scan.body:
  %base = load ptr, ptr @loi_cap_entries
  %slot = getelementptr %LoiCapEntry, ptr %base, __SZ__ %at
  %data.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 0
  %stored.data = load ptr, ptr %data.ptr
  %same.data = icmp eq ptr %stored.data, %data
  br i1 %same.data, label %check.len, label %next

check.len:
  %len.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 1
  %stored.len = load __SZ__, ptr %len.ptr
  %same.len = icmp eq __SZ__ %stored.len, %len
  br i1 %same.len, label %update, label %next

update:
  %cap.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 2
  store __SZ__ %cap, ptr %cap.ptr
  ret void

next:
  %advance = add __SZ__ %at, 1
  store __SZ__ %advance, ptr %i
  br label %scan.cond

append:
  %current.count = load __SZ__, ptr @loi_cap_count
  %current.capacity = load __SZ__, ptr @loi_cap_capacity
  %full = icmp uge __SZ__ %current.count, %current.capacity
  br i1 %full, label %grow, label %store

grow:
  %doubled = mul __SZ__ %current.capacity, 2
  %is.zero = icmp eq __SZ__ %current.capacity, 0
  %next.capacity = select i1 %is.zero, __SZ__ 16, __SZ__ %doubled
  %bytes = mul __SZ__ %next.capacity, 24
  %old = load ptr, ptr @loi_cap_entries
  %grown = call ptr @realloc(ptr %old, __SZ__ %bytes)
  %failed = icmp eq ptr %grown, null
  br i1 %failed, label %fail, label %install

fail:
  %message = getelementptr inbounds [28 x i8], ptr @.loi_cap_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, __SZ__ 0, __SZ__ 0)
  unreachable

install:
  store ptr %grown, ptr @loi_cap_entries
  store __SZ__ %next.capacity, ptr @loi_cap_capacity
  br label %store

store:
  %base2 = load ptr, ptr @loi_cap_entries
  %where = load __SZ__, ptr @loi_cap_count
  %new.slot = getelementptr %LoiCapEntry, ptr %base2, __SZ__ %where
  %slot.data = getelementptr %LoiCapEntry, ptr %new.slot, __SZ__ 0, i32 0
  %slot.len = getelementptr %LoiCapEntry, ptr %new.slot, __SZ__ 0, i32 1
  %slot.cap = getelementptr %LoiCapEntry, ptr %new.slot, __SZ__ 0, i32 2
  store ptr %data, ptr %slot.data
  store __SZ__ %len, ptr %slot.len
  store __SZ__ %cap, ptr %slot.cap
  %new.count = add __SZ__ %where, 1
  store __SZ__ %new.count, ptr @loi_cap_count
  ret void

done:
  ret void
}

define __SZ__ @loi_cap_get(ptr %data, __SZ__ %len) {
entry:
  %empty = icmp eq ptr %data, null
  br i1 %empty, label %fallback, label %scan

scan:
  %i = alloca __SZ__
  store __SZ__ 0, ptr %i
  br label %scan.cond

scan.cond:
  %at = load __SZ__, ptr %i
  %count = load __SZ__, ptr @loi_cap_count
  %more = icmp ult __SZ__ %at, %count
  br i1 %more, label %scan.body, label %fallback

scan.body:
  %base = load ptr, ptr @loi_cap_entries
  %slot = getelementptr %LoiCapEntry, ptr %base, __SZ__ %at
  %data.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 0
  %stored.data = load ptr, ptr %data.ptr
  %same.data = icmp eq ptr %stored.data, %data
  br i1 %same.data, label %check.len, label %next

check.len:
  %len.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 1
  %stored.len = load __SZ__, ptr %len.ptr
  %same.len = icmp eq __SZ__ %stored.len, %len
  br i1 %same.len, label %found, label %next

found:
  %cap.ptr = getelementptr %LoiCapEntry, ptr %slot, __SZ__ 0, i32 2
  %cap = load __SZ__, ptr %cap.ptr
  ret __SZ__ %cap

next:
  %advance = add __SZ__ %at, 1
  store __SZ__ %advance, ptr %i
  br label %scan.cond

fallback:
  ret __SZ__ %len
}

define void @loi_cap_restore(__SZ__ %count) {
entry:
  store __SZ__ %count, ptr @loi_cap_count
  ret void
}

define __SZ__ @loi_set_len(ptr %slice, __SZ__ %length, i64 %line, i64 %column) {
entry:
  %data.ptr = getelementptr %LoiSlice, ptr %slice, __SZ__ 0, i32 0
  %data = load ptr, ptr %data.ptr
  %len.ptr = getelementptr %LoiSlice, ptr %slice, __SZ__ 0, i32 1
  %len = load __SZ__, ptr %len.ptr
  %cap = call __SZ__ @loi_cap_get(ptr %data, __SZ__ %len)
  %valid = icmp ule __SZ__ %length, %cap
  br i1 %valid, label %ok, label %fail

fail:
  %message = getelementptr inbounds [30 x i8], ptr @.loi_len_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

ok:
  call void @loi_cap_set(ptr %data, __SZ__ %length, __SZ__ %cap)
  store __SZ__ %length, ptr %len.ptr
  ret __SZ__ %length
}

define ptr @loi_alloc(__SZ__ %size, i64 %line, i64 %column) {
entry:
  %empty = icmp eq __SZ__ %size, 0
  %minimum = select i1 %empty, __SZ__ 8, __SZ__ %size
  %rounded = add __SZ__ %minimum, 7
  %aligned = and __SZ__ %rounded, -8
  %current = load ptr, ptr @loi_arena_ptr
  %end = load ptr, ptr @loi_arena_end
  %current_int = ptrtoint ptr %current to __SZ__
  %end_int = ptrtoint ptr %end to __SZ__
  %remaining = sub __SZ__ %end_int, %current_int
  %fits = icmp uge __SZ__ %remaining, %aligned
  br i1 %fits, label %reuse, label %grow

reuse:
  %next = getelementptr i8, ptr %current, __SZ__ %aligned
  store ptr %next, ptr @loi_arena_ptr
  ret ptr %current

grow:
  %small = icmp ult __SZ__ %aligned, 65536
  %chunk_size = select i1 %small, __SZ__ 65536, __SZ__ %aligned
  %memory = call ptr @malloc(__SZ__ %chunk_size)
  %failed = icmp eq ptr %memory, null
  br i1 %failed, label %fail, label %install

fail:
  %message = getelementptr inbounds [24 x i8], ptr @.loi_arena_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

install:
  %finish = getelementptr i8, ptr %memory, __SZ__ %chunk_size
  %after = getelementptr i8, ptr %memory, __SZ__ %aligned
  store ptr %finish, ptr @loi_arena_end
  store ptr %after, ptr @loi_arena_ptr
  ret ptr %memory
}

define %LoiSlice @loi_alloc_slice(__SZ__ %count, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %has_element = icmp ne __SZ__ %element_size, 0
  br i1 %has_element, label %check, label %allocate

check:
  %limit = udiv __SZ__ -1, %element_size
  %overflow = icmp ugt __SZ__ %count, %limit
  br i1 %overflow, label %fail, label %allocate

fail:
  %message = getelementptr inbounds [26 x i8], ptr @.loi_slice_alloc_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

allocate:
  %bytes = mul __SZ__ %count, %element_size
  %data = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  call void @loi_cap_set(ptr %data, __SZ__ %count, __SZ__ %count)
  %with_data = insertvalue %LoiSlice undef, ptr %data, 0
  %result = insertvalue %LoiSlice %with_data, __SZ__ %count, 1
  ret %LoiSlice %result
}

; Converte uma cstr (i8*) num slice de bytes [u8]. O slice aponta diretamente
; * para o armazenamento da cstr; não copia nem é dono da memória. 
define %LoiSlice @loi_cstr_to_slice(ptr %cstr) {
entry:
  %len = call __SZ__ @strlen(ptr %cstr)
  %with_data = insertvalue %LoiSlice undef, ptr %cstr, 0
  %result = insertvalue %LoiSlice %with_data, __SZ__ %len, 1
  ret %LoiSlice %result
}

; Converte um slice de bytes [u8] numa cstr (i8* NUL-terminada).
; * O resultado é alocado na arena atual (@loi_arena_ptr) e deve ser usado
; * dentro de um protect. 
define ptr @loi_slice_to_cstr(ptr %data, __SZ__ %len, i64 %line, i64 %column) {
entry:
  %len_is_max = icmp eq __SZ__ %len, -1
  br i1 %len_is_max, label %overflow_fail, label %compute_bytes

compute_bytes:
  %bytes = add __SZ__ %len, 1
  %buf = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  %is_nonzero = icmp ne __SZ__ %len, 0
  br i1 %is_nonzero, label %copy, label %done

copy:
  call ptr @memcpy(ptr %buf, ptr %data, __SZ__ %len)
  br label %done

done:
  %null_ptr = getelementptr inbounds i8, ptr %buf, __SZ__ %len
  store i8 0, ptr %null_ptr
  ret ptr %buf

overflow_fail:
  %msg = getelementptr inbounds [26 x i8], ptr @.loi_slice_to_cstr_overflow, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable
}

; Concatena dois slices do mesmo tipo de elemento num novo slice alocado
; * na arena atual. 
define %LoiSlice @loi_slice_concat(%LoiSlice %a, %LoiSlice %b, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %a_data = extractvalue %LoiSlice %a, 0
  %a_len = extractvalue %LoiSlice %a, 1
  %b_data = extractvalue %LoiSlice %b, 0
  %b_len = extractvalue %LoiSlice %b, 1
  %total = add __SZ__ %a_len, %b_len
  %len_overflow = icmp ugt __SZ__ %total, %a_len
  br i1 %len_overflow, label %overflow_fail, label %check_bytes

check_bytes:
  %elem_not_zero = icmp ne __SZ__ %element_size, 0
  br i1 %elem_not_zero, label %check_bytes_overflow, label %compute_bytes

check_bytes_overflow:
  %max_size = add __SZ__ -1, 0
  %max_div_elem = udiv __SZ__ %max_size, %element_size
  %bytes_overflow = icmp ugt __SZ__ %total, %max_div_elem
  br i1 %bytes_overflow, label %overflow_fail, label %compute_bytes

compute_bytes:
  %bytes = mul __SZ__ %total, %element_size
  %data = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  %a_bytes = mul __SZ__ %a_len, %element_size
  %a_nonzero = icmp ne __SZ__ %a_len, 0
  br i1 %a_nonzero, label %copy_a, label %skip_a

copy_a:
  call ptr @memcpy(ptr %data, ptr %a_data, __SZ__ %a_bytes)
  br label %skip_a

skip_a:
  %b_nonzero = icmp ne __SZ__ %b_len, 0
  br i1 %b_nonzero, label %copy_b, label %skip_b

copy_b:
  %b_bytes = mul __SZ__ %b_len, %element_size
  %dest = getelementptr i8, ptr %data, __SZ__ %a_bytes
  call ptr @memcpy(ptr %dest, ptr %b_data, __SZ__ %b_bytes)
  br label %skip_b

skip_b:
  %with_data_s = insertvalue %LoiSlice undef, ptr %data, 0
  %result_s = insertvalue %LoiSlice %with_data_s, __SZ__ %total, 1
  ret %LoiSlice %result_s

overflow_fail:
  %msg = getelementptr inbounds [28 x i8], ptr @.loi_slice_concat_overflow, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable
}

; Repete um slice n vezes num novo slice alocado na arena atual. 
define %LoiSlice @loi_slice_repeat(%LoiSlice %slice, __SZ__ %count, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %slice_data = extractvalue %LoiSlice %slice, 0
  %slice_len = extractvalue %LoiSlice %slice, 1
  %slice_is_zero = icmp eq __SZ__ %slice_len, 0
  %count_is_zero = icmp eq __SZ__ %count, 0
  %early_return = or i1 %slice_is_zero, %count_is_zero
  br i1 %early_return, label %zero_result, label %check_overflow

check_overflow:
  %elem_not_zero = icmp ne __SZ__ %element_size, 0
  br i1 %elem_not_zero, label %check_count_overflow, label %compute_total

check_count_overflow:
  %max_size = add __SZ__ -1, 0
  %max_div_elem = udiv __SZ__ %max_size, %element_size
  %count_overflow = icmp ugt __SZ__ %count, %max_div_elem
  br i1 %count_overflow, label %overflow_fail, label %compute_total

compute_total:
  %total = mul __SZ__ %slice_len, %count
  %bytes = mul __SZ__ %total, %element_size
  %data = call ptr @loi_alloc(__SZ__ %bytes, i64 %line, i64 %column)
  br label %done

overflow_fail:
  %msg = getelementptr inbounds [26 x i8], ptr @.loi_slice_repeat_overflow, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %msg, i64 %line, i64 %column)
  unreachable

zero_result:
  %zero_data = call ptr @loi_alloc(__SZ__ 0, i64 %line, i64 %column)
  %with_data_z = insertvalue %LoiSlice undef, ptr %zero_data, 0
  %result_z = insertvalue %LoiSlice %with_data_z, __SZ__ 0, 1
  ret %LoiSlice %result_z

done:
  %with_data_d = insertvalue %LoiSlice undef, ptr %data, 0
  %result_d = insertvalue %LoiSlice %with_data_d, __SZ__ %total, 1
  ret %LoiSlice %result_d
}

define ptr @loi_index(%LoiSlice %slice, __SZ__ %index, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %length = extractvalue %LoiSlice %slice, 1
  %outside = icmp uge __SZ__ %index, %length
  br i1 %outside, label %fail, label %ok

fail:
  %message = getelementptr inbounds [26 x i8], ptr @.loi_index_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

ok:
  %data = extractvalue %LoiSlice %slice, 0
  %offset = mul __SZ__ %index, %element_size
  %pointer = getelementptr i8, ptr %data, __SZ__ %offset
  ret ptr %pointer
}

define i1 @loi_slice_eq(%LoiSlice %left, %LoiSlice %right) {
entry:
  %left_len = extractvalue %LoiSlice %left, 1
  %right_len = extractvalue %LoiSlice %right, 1
  %same = icmp eq __SZ__ %left_len, %right_len
  br i1 %same, label %bytes, label %false

bytes:
  %empty = icmp eq __SZ__ %left_len, 0
  br i1 %empty, label %true, label %compare

compare:
  %left_data = extractvalue %LoiSlice %left, 0
  %right_data = extractvalue %LoiSlice %right, 0
  %cmp = call i32 @memcmp(ptr %left_data, ptr %right_data, __SZ__ %left_len)
  %equal = icmp eq i32 %cmp, 0
  br label %done

true:
  br label %done

false:
  br label %done

done:
  %result = phi i1 [ false, %false ], [ true, %true ], [ %equal, %compare ]
  ret i1 %result
}

define %LoiSlice @loi_view(%LoiSlice %source, __SZ__ %start, __SZ__ %end, __SZ__ %element_size, i64 %line, i64 %column) {
entry:
  %length = extractvalue %LoiSlice %source, 1
  %ordered = icmp ule __SZ__ %start, %end
  %bounded = icmp ule __SZ__ %end, %length
  %valid = and i1 %ordered, %bounded
  br i1 %valid, label %ok, label %fail

fail:
  %message = getelementptr inbounds [25 x i8], ptr @.loi_view_fail, __SZ__ 0, __SZ__ 0
  call void @loi_runtime_fail(ptr %message, i64 %line, i64 %column)
  unreachable

ok:
  %data = extractvalue %LoiSlice %source, 0
  %skip = mul __SZ__ %start, %element_size
  %pointer = getelementptr i8, ptr %data, __SZ__ %skip
  %view_len = sub __SZ__ %end, %start
  %with_data = insertvalue %LoiSlice undef, ptr %pointer, 0
  %result = insertvalue %LoiSlice %with_data, __SZ__ %view_len, 1
  ret %LoiSlice %result
}
"#,
    );
    s = s.replace("__SZ__", sz).replace("__SZ__", lg);
    if sz == "i32" {
        s = s.replace("trunc i32 %length to i32", "add i32 %length, 0");
        s = s.replace("trunc i32 %value to i32", "add i32 %value, 0");
        s = s.replace("mul i32 %next.capacity, 24", "mul i32 %next.capacity, 12");
    }
    s
}
