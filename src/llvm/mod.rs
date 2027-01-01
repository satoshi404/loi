//! Opt-in LLVM IR backend for the scalar and slice subset of Loi.
//!
//! This is deliberately separate from `ir.rs`, whose textual output is an
//! early draft and not valid LLVM IR. The emitter works from the checked,
//! monomorphized AST and produces textual IR with opaque pointers so it can be
//! compiled directly by `clang -x ir`. C11 is the reference backend and
//! semantic oracle; LLVM parity advances in explicit phases.
//!
//! User variadics and first-class fixed arrays are implemented in both
//! backends, including shape slice elements with array and callback fields.
//! TODO(backend): review the remaining C11 parity edges. Unsupported features
//! are rejected with a diagnostic, never lowered incorrectly.
//!
//! Slices use the C ABI layout `{ ptr, size_t }` (`void* data`, `size_t len`) and
//! the same runtime contract as the C11 backend: a bump arena whose offset is
//! saved and restored by `protect`, checked indexing and byte-wise printing.
mod target;
mod helpers;
mod stdio_helpers;
mod env_helpers;
mod file_helpers;
mod net_helpers;
mod read_line_helper;
mod file_io_helpers;
mod slice_runtime;
mod emitter;
pub use emitter::Emitter;
pub use target::LlvmTarget;
mod collection;
mod module_emission;
mod statements;
mod expressions;
mod gen_expr;
mod gen_intrinsic;
mod gen_intrinsic_helpers;
mod utils;
mod expr_helpers;
mod cmp;
mod abi;
mod async_helpers;
mod clone;
mod type_helpers;
mod globals;
mod externs;
use std::collections::{HashMap, HashSet};
use helpers::*;
use stdio_helpers::*;
use env_helpers::*;
use file_helpers::*;
use net_helpers::*;
use read_line_helper::*;
use file_io_helpers::*;
use slice_runtime::*;
use std::path::Path;
use crate::ast::{self, *};
use crate::types::{self, CallbackSig, Ty};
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
