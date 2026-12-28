//! C backend for Loi.
//!
//! The backend lowers a checked [`Program`] to a single C translation unit. It
//! owns no type inference of its own beyond what it needs to spell C types and
//! choose between value and pointer representations.
//!
//! Representation choices:
//!
//! - `in` parameters are passed by value (scalars, interfaces and slice
//!   headers). The checker already forbids storing or returning borrowed
//!   values; C copying is an implementation detail.
//! - `out` and `inout` parameters are passed by pointer in C.
//! - Slices stay `{ void* data; size_t len; }` for FFI compatibility. Capacity
//!   for writable lengths lives in an internal side table keyed by `(data, len)`;
//!   writing `len` checks that table without changing the slice ABI.
//! - Every `protect` block saves and restores a single bump-arena offset.
//!   Allocations made by callees use the nearest caller arena because the arena
//!   is global.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::path::Path;

use crate::ast::*;
use crate::const_eval::ConstValue;
use crate::ir::*;
use crate::types::{self, CallbackSig, ComparisonEnv, Ty};

/// A failure that prevents C emission.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CodegenError {
    pub message: String,
}

impl CodegenError {
    fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for CodegenError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for CodegenError {}

fn expand_for_codegen(program: &Program) -> Result<Program, CodegenError> {
    let program = crate::expand::expand_program(program).map_err(|errors| {
        let error = &errors[0];
        CodegenError::new(format!(
            "{}:{}: {}",
            error.span.line, error.span.column, error.message
        ))
    })?;
    Ok(without_code_templates(&program))
}

/// Code templates exist only to feed `splice`; after expansion they have no
/// runtime representation and must not reach the backend. Other comptime flows
/// may still be called at runtime or from a constant expression, so only the
/// declared `=> Code` templates are removed.
fn without_code_templates(program: &Program) -> Program {
    let mut program = program.clone();
    program.items.retain(|item| {
        !matches!(item, Item::Function(decl) if decl.comptime && crate::expand::is_code_template(decl))
    });
    program
}

/// Lower a checked program to a C translation unit.
///
/// If `source_map_path` is `Some`, a JSON Lines source map file is written
/// next to the generated C, mapping ranges of generated C lines back to the
/// source Loi positions. Comments `// loi:line:col` are also emitted inline
/// at each mapped position.
pub fn generate_c(
    program: &Program,
    source_map_path: Option<&Path>,
) -> Result<String, CodegenError> {
    generate_c_with_source(program, source_map_path, None, true)
}

/// Lower a checked program to C, naming the source file in runtime traps.
///
/// `source_file` is the path the user compiled. Checked arithmetic, indexing
/// and `panic` report it next to the line and column so a trap from a built
/// program points back at the Loi source instead of a temporary `.c` file.
pub fn generate_c_with_source(
    program: &Program,
    source_map_path: Option<&Path>,
    source_file: Option<&str>,
    checked_arithmetic: bool,
) -> Result<String, CodegenError> {
    let program = prepare_codegen_program(program)?;
    // Remove declarations whose `@cfg` does not match the host before
    // monomorphization so no instance of an inactive declaration is emitted.
    let program = crate::attributes::filter_program(&program, crate::attributes::active_cfg());
    let program = monomorphize_for_codegen(&program)?;
    generate_c_prepared(&program, source_map_path, source_file, checked_arithmetic)
}

/// Expand a program for the backend without monomorphizing it.
///
/// Stage-separated drivers call this once and reuse the expanded AST for the
/// checker, the monomorphization cache and every translation unit.
pub fn prepare_codegen_program(program: &Program) -> Result<Program, CodegenError> {
    expand_for_codegen(program)
}

fn monomorphize_for_codegen(program: &Program) -> Result<Program, CodegenError> {
    let (mut program, mono_errors) = crate::monomorphize::monomorphize(program);
    if let Some(error) = mono_errors.first() {
        return Err(CodegenError::new(format!(
            "{}:{}: {}",
            error.span.line, error.span.column, error.message
        )));
    }
    crate::optimize::optimize_program(&mut program);
    Ok(program)
}

/// Lower an already expanded, monomorphized and optimized program to C.
pub fn generate_c_prepared(
    program: &Program,
    source_map_path: Option<&Path>,
    source_file: Option<&str>,
    checked_arithmetic: bool,
) -> Result<String, CodegenError> {
    // A monomorphized program restored from the stage cache predates this
    // filter, so remove Code templates here as well: they cannot be lowered.
    // Always strip Code templates to handle cached programs and ensure they
    // never reach the backend, since Code has no C representation.
    let program = without_code_templates(program);
    let filtered = crate::attributes::filter_program(&program, crate::attributes::active_cfg());
    let program = &filtered;
    validate_c_symbols(program)?;
    Generator::new(program, source_map_path, None)
        .with_source_file(source_file)
        .with_checked_arithmetic(checked_arithmetic)
        .generate()
}

/// Lower a checked program to C, emitting only the declarations whose names
/// are in `defined`. Other declarations are emitted as external prototypes so
/// the resulting object can be linked with sibling objects from a multi-file
/// build.
pub fn generate_c_subset(
    program: &Program,
    source_map_path: Option<&Path>,
    defined: &std::collections::HashSet<String>,
) -> Result<String, CodegenError> {
    let program = prepare_codegen_program(program)?;
    let program = monomorphize_for_codegen(&program)?;
    generate_c_subset_prepared(&program, source_map_path, defined)
}

/// Subset emission for an already prepared program.
pub fn generate_c_subset_prepared(
    program: &Program,
    source_map_path: Option<&Path>,
    defined: &std::collections::HashSet<String>,
) -> Result<String, CodegenError> {
    let program = without_code_templates(program);
    let filtered = crate::attributes::filter_program(&program, crate::attributes::active_cfg());
    validate_c_symbols(&filtered)?;
    Generator::new(&filtered, source_map_path, Some(defined.clone())).generate()
}

/// Lower a checked program to a C header file containing only declarations
/// for `visible` items. This is optional and only emitted when requested
/// via `--emit-h`. `hidden` and unspecified-visibility items are not included.
pub fn generate_header(
    program: &Program,
    source_map_path: Option<&Path>,
) -> Result<String, CodegenError> {
    generate_header_named(program, source_map_path, None)
}

/// Emit a header whose include guard is derived from `header_path`.
pub fn generate_header_named(
    program: &Program,
    source_map_path: Option<&Path>,
    header_path: Option<&Path>,
) -> Result<String, CodegenError> {
    let program = prepare_codegen_program(program)?;
    let program = monomorphize_for_codegen(&program)?;
    generate_header_prepared(&program, source_map_path, header_path)
}

/// Header emission for an already prepared program.
pub fn generate_header_prepared(
    program: &Program,
    source_map_path: Option<&Path>,
    header_path: Option<&Path>,
) -> Result<String, CodegenError> {
    let program = without_code_templates(program);
    let filtered = crate::attributes::filter_program(&program, crate::attributes::active_cfg());
    validate_c_symbols(&filtered)?;
    let guard = header_path.map(header_guard);
    Generator::new(&filtered, source_map_path, None).generate_header(guard.as_deref())
}

/// Escape a Rust string for use inside a C string literal.
fn c_string_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '"' => out.push_str("\\\""),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            character => out.push(character),
        }
    }
    out
}

/// Turn a resolved Loi name into the identifier fragment used in C symbols.
/// Qualified names such as `a::helper` become `a__helper`; ordinary names are
/// unchanged, so single-module programs keep their existing ABI.
fn c_symbol(name: &str) -> String {
    name.chars()
        .map(|ch| {
            if ch.is_ascii_alphanumeric() || ch == '_' {
                ch
            } else {
                '_'
            }
        })
        .collect()
}

/// Translate `with { ... }` layout attributes into a GNU C attribute list.
///
/// The generated C is compiled with GCC/Clang, so `__attribute__` is available
/// even under `-std=c11 -pedantic-errors`. Unknown or misplaced attributes are
/// rejected by the checker before code generation.
fn layout_attributes(attrs: Option<&WithBlock>, declarations: &[Attribute]) -> String {
    let mut parts = Vec::new();
    if let Some(attrs) = attrs {
        if let Some(align) = attrs.int_attr("align") {
            parts.push(format!("aligned({align})"));
        }
        if attrs.bool_attr("packed") == Some(true) {
            parts.push("packed".to_string());
        }
    }
    // `@packed` is the declarative alias for the shape layout flag.
    if crate::attributes::is_packed(declarations) {
        parts.push("packed".to_string());
    }
    if parts.is_empty() {
        String::new()
    } else {
        format!(" __attribute__(({}))", parts.join(", "))
    }
}

/// Translate optimization `@attributes` into a GNU C attribute list applied to
/// a function declarator. Only hints the selected C compiler understands are
/// emitted; the checker has already rejected invalid combinations.
fn c_function_attributes(decl: &FunctionDecl) -> String {
    use crate::attributes::{Cc, InlineKind, calling_convention, inline_kind, is_cold};
    let mut parts = Vec::new();
    if matches!(calling_convention(&decl.attributes), Some(Cc::Stdcall)) {
        parts.push("stdcall");
    }
    match inline_kind(&decl.attributes) {
        InlineKind::Inline => parts.push("always_inline"),
        InlineKind::NoInline => parts.push("noinline"),
        InlineKind::None => {}
    }
    if is_cold(&decl.attributes) {
        parts.push("cold");
    }
    if parts.is_empty() {
        String::new()
    } else {
        // GNU C requires function attributes before the declarator in a
        // definition, so the caller prepends this string.
        format!("__attribute__(({})) ", parts.join(", "))
    }
}

/// Reject two resolved Loi names that would produce the same C identifier.
/// Qualified names are sanitized for C, so a user declaration such as
/// `a__helper` could otherwise collide with `a::helper`.
fn validate_c_symbols(program: &Program) -> Result<(), CodegenError> {
    #[derive(Clone)]
    enum Claim {
        Generated(String),
        LinkName(String),
    }

    impl Claim {
        fn owner(&self) -> &str {
            match self {
                Self::Generated(owner) | Self::LinkName(owner) => owner,
            }
        }
    }

    fn claim(
        seen: &mut HashMap<String, Claim>,
        symbol: String,
        owner: &str,
        explicit_link: bool,
    ) -> Result<(), CodegenError> {
        let next = if explicit_link {
            Claim::LinkName(owner.to_string())
        } else {
            Claim::Generated(owner.to_string())
        };
        if let Some(previous) = seen.get(&symbol) {
            // Several Loi names may intentionally import the same C symbol.
            if matches!((previous, &next), (Claim::LinkName(_), Claim::LinkName(_))) {
                return Ok(());
            }
            return Err(CodegenError::new(format!(
                "C symbol '{symbol}' is generated by both '{}' and '{owner}'; rename one of them",
                previous.owner()
            )));
        }
        seen.insert(symbol, next);
        Ok(())
    }

    let mut seen = HashMap::new();
    for item in &program.items {
        match item {
            Item::Import(_) | Item::Opaque(_) => {}
            Item::Interface(decl) => {
                claim(
                    &mut seen,
                    format!("loi_t_{}", c_symbol(&decl.name)),
                    &decl.name,
                    false,
                )?;
            }
            Item::Mark(decl) => {
                claim(
                    &mut seen,
                    format!("loi_t_{}", c_symbol(&decl.name)),
                    &decl.name,
                    false,
                )?;
                for variant in &decl.variants {
                    claim(
                        &mut seen,
                        format!("loi_m_{}_{}", c_symbol(&decl.name), variant.name),
                        &format!("{}.{}", decl.name, variant.name),
                        false,
                    )?;
                }
            }
            Item::Choice(decl) => {
                claim(
                    &mut seen,
                    format!("loi_t_{}", c_symbol(&decl.name)),
                    &decl.name,
                    false,
                )?;
                for variant in &decl.variants {
                    claim(
                        &mut seen,
                        format!("loi_get_{}_{}", c_symbol(&decl.name), variant.name),
                        &format!("{}.{}", decl.name, variant.name),
                        false,
                    )?;
                }
            }
            Item::Global(decl) => {
                claim(
                    &mut seen,
                    format!("loi_g_{}", c_symbol(&decl.name)),
                    &decl.name,
                    false,
                )?;
            }
            Item::Function(decl) => {
                let exported = crate::attributes::export_name(&decl.attributes);
                let explicit_link =
                    exported.is_some() || (decl.external && decl.link_name.is_some());
                let symbol = if decl.name == "main" {
                    "main".to_string()
                } else if let Some(exported) = exported {
                    exported
                } else if decl.external {
                    decl.link_name
                        .clone()
                        .unwrap_or_else(|| c_symbol(&decl.name))
                } else {
                    format!("loi_fn_{}", c_symbol(&decl.name))
                };
                claim(&mut seen, symbol, &decl.name, explicit_link)?;
            }
        }
    }
    Ok(())
}

fn header_guard(path: &Path) -> String {
    let stem = path
        .file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("loi");
    let mut guard = String::new();
    for ch in stem.chars() {
        if ch.is_ascii_alphanumeric() {
            if guard.is_empty() && ch.is_ascii_digit() {
                guard.push('_');
            }
            guard.push(ch.to_ascii_uppercase());
        } else {
            guard.push('_');
        }
    }
    if guard.is_empty() {
        "LOI_H".to_string()
    } else {
        format!("{guard}_H")
    }
}

/// Shared by the generated C file and emitted headers so `LoiSlice` and
/// `LoiCallback` have one definition even when a translation unit includes two
/// Loi headers.
const SHARED_SLICE_TYPE: &str = r#"#ifndef LOI_SLICE_DEFINED
#define LOI_SLICE_DEFINED
typedef struct {
    void* data;
    size_t len;
} LoiSlice;
#endif

#ifndef LOI_CALLBACK_DEFINED
#define LOI_CALLBACK_DEFINED
typedef int32_t (*LoiCallback)(int32_t, int32_t);
#endif
"#;

const PRELUDE: &str = r#"/* Generated by the Loi compiler. */
#ifndef _POSIX_C_SOURCE
#define _POSIX_C_SOURCE 200809L
#endif
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <stdarg.h>
#include <string.h>
#include <math.h>
#include <errno.h>
#include <time.h>

/* Console ANSI support. Windows only enables SGR escapes after the console
 * mode asks for virtual terminal processing; NOMINMAX/WIN32_LEAN_AND_MEAN keep
 * <windows.h> from renaming identifiers used by generated code. */
#ifdef _WIN32
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <fcntl.h>
#include <io.h>
#include <windows.h>
#define LOI_ISATTY _isatty
#define LOI_FILENO _fileno
#else
#include <unistd.h>
#define LOI_ISATTY isatty
#define LOI_FILENO fileno
#endif

/* Colored output follows the compiler's policy: an explicit CLICOLOR_FORCE
 * wins, NO_COLOR opts out, and otherwise colors require stderr to be a
 * terminal so redirected output stays machine-readable. */
static inline int loi_color_enabled(void) {
    const char* no_color = getenv("NO_COLOR");
    if (no_color != NULL && no_color[0] != '\0') {
        return 0;
    }
    const char* force = getenv("CLICOLOR_FORCE");
    if (force != NULL && force[0] != '\0' && force[0] != '0') {
        return 1;
    }
    if (!LOI_ISATTY(LOI_FILENO(stderr))) {
        return 0;
    }
#ifdef _WIN32
    {
        HANDLE handle = GetStdHandle(STD_ERROR_HANDLE);
        DWORD mode = 0;
        if (handle != INVALID_HANDLE_VALUE && GetConsoleMode(handle, &mode) != 0) {
            SetConsoleMode(handle, mode | ENABLE_VIRTUAL_TERMINAL_PROCESSING);
        }
    }
#endif
    return 1;
}

/* On Windows the CRT defaults to text mode, which translates every '\n'
 * written to stdout/stderr into '\r\n'. Both Loi backends instead emit exact
 * bytes so print("\n") is portable across platforms. On Windows this runs
 * before main (also when generated C is embedded in a C harness); the call in
 * generated main keeps the switch idempotent. */
#ifdef _WIN32
static void loi_init_streams(void) __attribute__((constructor));
#endif
static inline void loi_init_streams(void) {
#ifdef _WIN32
    _setmode(_fileno(stdout), _O_BINARY);
    _setmode(_fileno(stderr), _O_BINARY);
#endif
}

/* Shared types are guarded so a generated C file can link with callers that
 * include one or more generated headers. */
"#;

const PRELUDE_TYPES: &str = r#"#ifndef LOI_ARENA_SIZE
#define LOI_ARENA_SIZE (64u * 1024u * 1024u)
#endif

/* Growable bump arena. `loi_arena_top` is a logical offset into a chain of
 * chunks; generated code and tests may save/restore it directly. Chunks are
 * never moved or freed, so slices already handed out stay valid. */
typedef struct LoiArenaChunk {
    struct LoiArenaChunk* next;
    size_t base;
    size_t size;
    unsigned char* data;
} LoiArenaChunk;

static LoiArenaChunk* loi_arena_chunks = NULL;
static LoiArenaChunk* loi_arena_current = NULL;
static size_t loi_arena_capacity = 0;
static size_t loi_arena_next_size = LOI_ARENA_SIZE;
static size_t loi_arena_top = 0;

/* `--> file:line:column`, or `--> line:column` when the source file is not
 * known (library callers that generate C without naming a file). */
static inline void loi_print_location(size_t line, size_t column) {
    if (line == 0) {
        return;
    }
    int color = loi_color_enabled();
    if (LOI_SOURCE_FILE[0] != '\0') {
        fprintf(stderr,
                color ? "  \x1b[1;34m-->\x1b[0m %s:%zu:%zu\n" : "  --> %s:%zu:%zu\n",
                LOI_SOURCE_FILE, line, column);
    } else {
        fprintf(stderr,
                color ? "  \x1b[1;34m-->\x1b[0m %zu:%zu\n" : "  --> %zu:%zu\n",
                line, column);
    }
}

static inline void loi_runtime_fail(const char* message, size_t line, size_t column) {
    if (loi_color_enabled()) {
        fprintf(stderr, "\x1b[1;31merror\x1b[0m: %s\n", message);
    } else {
        fprintf(stderr, "error: %s\n", message);
    }
    loi_print_location(line, column);
    exit(1);
}

/* `panic(message)` from Loi code: the message is an arbitrary byte slice, so it
 * is written with fwrite instead of being treated as a C string. */
static inline void loi_panic(const void* message, size_t length, size_t line, size_t column) {
    if (loi_color_enabled()) {
        fputs("\x1b[1;31mpanic\x1b[0m: ", stderr);
    } else {
        fputs("panic: ", stderr);
    }
    fwrite(message, 1, length, stderr);
    fputc('\n', stderr);
    loi_print_location(line, column);
    exit(1);
}

/* Checked integer arithmetic. Signed overflow traps instead of relying on the
 * undefined behaviour of the corresponding C expression. Unsigned +, - and *
 * wrap, which C already guarantees; the backend casts their result back to the
 * Loi type so integer promotion does not leak into the language semantics. */
#define LOI_SIGNED_OPS(suffix, type, min_value, max_value) \
    static inline type loi_add_##suffix(type a, type b, size_t line, size_t column) { \
        if (b > 0 && a > (max_value) - b) \
            loi_runtime_fail("integer overflow", line, column); \
        if (b < 0 && a < (min_value) - b) \
            loi_runtime_fail("integer overflow", line, column); \
        return a + b; \
    } \
    static inline type loi_sub_##suffix(type a, type b, size_t line, size_t column) { \
        if (b < 0 && a > (max_value) + b) \
            loi_runtime_fail("integer overflow", line, column); \
        if (b > 0 && a < (min_value) + b) \
            loi_runtime_fail("integer overflow", line, column); \
        return a - b; \
    } \
    static inline type loi_mul_##suffix(type a, type b, size_t line, size_t column) { \
        if (a == 0 || b == 0) \
            return (type)0; \
        if (a > 0) { \
            if (b > 0 && a > (max_value) / b) \
                loi_runtime_fail("integer overflow", line, column); \
            if (b < 0 && b < (min_value) / a) \
                loi_runtime_fail("integer overflow", line, column); \
        } else { \
            if (b > 0 && a < (min_value) / b) \
                loi_runtime_fail("integer overflow", line, column); \
            if (b < 0 && a < (max_value) / b) \
                loi_runtime_fail("integer overflow", line, column); \
        } \
        return a * b; \
    } \
    static inline type loi_neg_##suffix(type a, size_t line, size_t column) { \
        if (a == (min_value)) \
            loi_runtime_fail("integer overflow", line, column); \
        return -a; \
    } \
    static inline type loi_div_##suffix(type a, type b, size_t line, size_t column) { \
        if (b == 0) \
            loi_runtime_fail("division by zero", line, column); \
        if (a == (min_value) && b == -1) \
            loi_runtime_fail("integer overflow", line, column); \
        return a / b; \
    } \
    static inline type loi_rem_##suffix(type a, type b, size_t line, size_t column) { \
        if (b == 0) \
            loi_runtime_fail("remainder by zero", line, column); \
        if (a == (min_value) && b == -1) \
            return 0; \
        return a % b; \
    } \

LOI_SIGNED_OPS(i8, int8_t, INT8_MIN, INT8_MAX)
LOI_SIGNED_OPS(i16, int16_t, INT16_MIN, INT16_MAX)
LOI_SIGNED_OPS(i32, int32_t, INT32_MIN, INT32_MAX)
LOI_SIGNED_OPS(i64, int64_t, INT64_MIN, INT64_MAX)

#define LOI_UNSIGNED_OPS(suffix, type) \
    static inline type loi_div_##suffix(type a, type b, size_t line, size_t column) { \
        if (b == 0) \
            loi_runtime_fail("division by zero", line, column); \
        return a / b; \
    } \
    static inline type loi_rem_##suffix(type a, type b, size_t line, size_t column) { \
        if (b == 0) \
            loi_runtime_fail("remainder by zero", line, column); \
        return a % b; \
    }

LOI_UNSIGNED_OPS(u8, uint8_t)
LOI_UNSIGNED_OPS(u16, uint16_t)
LOI_UNSIGNED_OPS(u32, uint32_t)
LOI_UNSIGNED_OPS(u64, uint64_t)

#undef LOI_SIGNED_OPS
#undef LOI_UNSIGNED_OPS

/* Shifts are defined for every bit pattern: the count must be in
 * [0, width), left shifts wrap modulo the width, unsigned right shifts are
 * logical, and signed right shifts are arithmetic. */
#define LOI_SIGNED_SHIFTS(suffix, type, unsigned_type, bits) \
    static inline type loi_shl_##suffix(type a, uint64_t b, size_t line, size_t column) { \
        if (b >= (bits)) \
            loi_runtime_fail("shift count out of range", line, column); \
        return (type)((unsigned_type)a << b); \
    } \
    static inline type loi_shr_##suffix(type a, uint64_t b, size_t line, size_t column) { \
        if (b >= (bits)) \
            loi_runtime_fail("shift count out of range", line, column); \
        if (a >= 0) \
            return (type)((unsigned_type)a >> b); \
        return (type)~((unsigned_type)(~(unsigned_type)a) >> b); \
    }

#define LOI_UNSIGNED_SHIFTS(suffix, type, bits) \
    static inline type loi_shl_##suffix(type a, uint64_t b, size_t line, size_t column) { \
        if (b >= (bits)) \
            loi_runtime_fail("shift count out of range", line, column); \
        return (type)(a << b); \
    } \
    static inline type loi_shr_##suffix(type a, uint64_t b, size_t line, size_t column) { \
        if (b >= (bits)) \
            loi_runtime_fail("shift count out of range", line, column); \
        return (type)(a >> b); \
    }

LOI_SIGNED_SHIFTS(i8, int8_t, uint8_t, 8)
LOI_SIGNED_SHIFTS(i16, int16_t, uint16_t, 16)
LOI_SIGNED_SHIFTS(i32, int32_t, uint32_t, 32)
LOI_SIGNED_SHIFTS(i64, int64_t, uint64_t, 64)
LOI_UNSIGNED_SHIFTS(u8, uint8_t, 8)
LOI_UNSIGNED_SHIFTS(u16, uint16_t, 16)
LOI_UNSIGNED_SHIFTS(u32, uint32_t, 32)
LOI_UNSIGNED_SHIFTS(u64, uint64_t, 64)

#undef LOI_SIGNED_SHIFTS
#undef LOI_UNSIGNED_SHIFTS

static LoiArenaChunk* loi_arena_chunk_at(size_t offset) {
    for (LoiArenaChunk* chunk = loi_arena_chunks; chunk != NULL; chunk = chunk->next) {
        if (offset >= chunk->base && offset < chunk->base + chunk->size) {
            return chunk;
        }
    }
    return NULL;
}

static LoiArenaChunk* loi_arena_chunk_from(size_t offset, size_t size) {
    for (LoiArenaChunk* chunk = loi_arena_chunks; chunk != NULL; chunk = chunk->next) {
        if (chunk->base >= offset && chunk->size >= size) {
            return chunk;
        }
    }
    return NULL;
}

static void loi_arena_grow(size_t minimum, size_t line, size_t column) {
    size_t chunk_size = loi_arena_next_size;
    if (chunk_size < minimum) {
        chunk_size = minimum;
    }
    if (chunk_size > SIZE_MAX - 7u) {
        loi_runtime_fail("allocation size overflow", line, column);
    }
    chunk_size = (chunk_size + 7u) & ~(size_t)7u;
    if (chunk_size > SIZE_MAX - loi_arena_capacity) {
        loi_runtime_fail("arena capacity overflow", line, column);
    }

    LoiArenaChunk* chunk = (LoiArenaChunk*)malloc(sizeof(*chunk));
    if (chunk == NULL) {
        loi_runtime_fail("arena allocation failed", line, column);
    }
    unsigned char* data = (unsigned char*)malloc(chunk_size);
    if (data == NULL) {
        free(chunk);
        loi_runtime_fail("arena allocation failed", line, column);
    }
    chunk->next = NULL;
    chunk->base = loi_arena_capacity;
    chunk->size = chunk_size;
    chunk->data = data;
    if (loi_arena_chunks == NULL) {
        loi_arena_chunks = chunk;
    } else {
        LoiArenaChunk* tail = loi_arena_chunks;
        while (tail->next != NULL) {
            tail = tail->next;
        }
        tail->next = chunk;
    }
    loi_arena_capacity += chunk_size;
    loi_arena_current = chunk;
    loi_arena_top = chunk->base;
    if (chunk_size <= SIZE_MAX / 2) {
        loi_arena_next_size = chunk_size * 2;
    } else {
        loi_arena_next_size = chunk_size;
    }
}

static inline void* loi_alloc(size_t size, size_t line, size_t column) {
    if (size > SIZE_MAX - 7u) {
        loi_runtime_fail("allocation size overflow", line, column);
    }
    if (size == 0) {
        size = 8;
    }
    size = (size + 7u) & ~(size_t)7u;

    /* `loi_arena_top` may have been restored directly (protect blocks and
     * user C code do that), so resynchronise the current chunk lazily. */
    LoiArenaChunk* chunk = loi_arena_current;
    if (chunk == NULL
        || loi_arena_top < chunk->base
        || loi_arena_top > chunk->base + chunk->size) {
        chunk = loi_arena_chunk_at(loi_arena_top);
        loi_arena_current = chunk;
    }

    size_t available = 0;
    if (chunk != NULL && loi_arena_top >= chunk->base) {
        available = chunk->base + chunk->size - loi_arena_top;
    }
    if (chunk == NULL || available < size) {
        LoiArenaChunk* reuse = loi_arena_chunk_from(loi_arena_top, size);
        if (reuse != NULL) {
            chunk = reuse;
            loi_arena_current = chunk;
            loi_arena_top = chunk->base;
        } else {
            loi_arena_grow(size, line, column);
            chunk = loi_arena_current;
        }
    }

    void* result = chunk->data + (loi_arena_top - chunk->base);
    loi_arena_top += size;
    return result;
}

/* Capacity for writable slice lengths is kept outside the two-field FFI ABI.
 * Entries are keyed by (data, len); a slice with no entry has capacity == len.
 * `protect` resets the table so reused arena addresses cannot inherit a stale
 * capacity from a previous scope. */
typedef struct {
    void* data;
    size_t len;
    size_t cap;
} LoiCapEntry;

static LoiCapEntry* loi_cap_entries = NULL;
static size_t loi_cap_count = 0;
static size_t loi_cap_capacity = 0;

static inline void loi_cap_set(void* data, size_t len, size_t cap) {
    if (data == NULL) {
        return;
    }
    for (size_t i = 0; i < loi_cap_count; ++i) {
        if (loi_cap_entries[i].data == data && loi_cap_entries[i].len == len) {
            loi_cap_entries[i].cap = cap;
            return;
        }
    }
    if (loi_cap_count == loi_cap_capacity) {
        size_t next = loi_cap_capacity == 0 ? 16 : loi_cap_capacity * 2;
        LoiCapEntry* grown = (LoiCapEntry*)realloc(loi_cap_entries, next * sizeof(LoiCapEntry));
        if (grown == NULL) {
            loi_runtime_fail("capacity table out of memory", 0, 0);
        }
        loi_cap_entries = grown;
        loi_cap_capacity = next;
    }
    loi_cap_entries[loi_cap_count++] = (LoiCapEntry){ data, len, cap };
}

static inline size_t loi_cap_get(void* data, size_t len) {
    if (data != NULL) {
        for (size_t i = 0; i < loi_cap_count; ++i) {
            if (loi_cap_entries[i].data == data && loi_cap_entries[i].len == len) {
                return loi_cap_entries[i].cap;
            }
        }
    }
    return len;
}

static inline void loi_cap_restore(size_t count) {
    loi_cap_count = count;
}

static inline size_t loi_set_len(LoiSlice* slice, size_t length, size_t line, size_t column) {
    size_t cap = loi_cap_get(slice->data, slice->len);
    if (length > cap) {
        loi_runtime_fail("slice length exceeds capacity", line, column);
    }
    loi_cap_set(slice->data, length, cap);
    slice->len = length;
    return length;
}

static inline LoiSlice loi_alloc_slice(size_t count, size_t element_size, size_t line, size_t column) {
    if (element_size != 0 && count > SIZE_MAX / element_size) {
        loi_runtime_fail("slice allocation overflow", line, column);
    }
    LoiSlice slice;
    slice.data = loi_alloc(count * element_size, line, column);
    slice.len = count;
    loi_cap_set(slice.data, count, count);
    return slice;
}

static inline bool loi_slice_eq(LoiSlice left, LoiSlice right) {
    return left.len == right.len
        && (left.len == 0 || memcmp(left.data, right.data, left.len) == 0);
}

/* Converte uma cstr (const char*) num slice de bytes [u8]. O slice aponta
 * diretamente para o armazenamento da cstr; não é dono da memória. */
static inline LoiSlice loi_cstr_to_slice(const char* cstr) {
    LoiSlice s;
    s.data = (void*)cstr;
    s.len = cstr ? strlen(cstr) : 0;
    return s;
}

/* Converte um slice de bytes [u8] numa cstr (const char* NUL-terminada).
 * O resultado é alocado na arena atual e deve ser usado dentro de um protect. */
static inline const char* loi_slice_to_cstr(LoiSlice slice, size_t line, size_t column) {
    if (slice.len == SIZE_MAX) {
        loi_runtime_fail("cstr conversion overflow", line, column);
    }
    char* buf = (char*)loi_alloc(slice.len + 1, line, column);
    if (slice.len > 0) {
        memcpy(buf, slice.data, slice.len);
    }
    buf[slice.len] = '\0';
    return buf;
}

/* Concatena dois slices do mesmo tipo de elemento num novo slice alocado
 * na arena atual. O resultado é dono do armazenamento e deve ser usado
 * dentro de um protect. */
static inline LoiSlice loi_slice_concat(LoiSlice a, LoiSlice b, size_t element_size, size_t line, size_t column) {
    size_t total = a.len + b.len;
    if (total < a.len) {
        loi_runtime_fail("slice concatenation overflow", line, column);
    }
    if (element_size != 0 && total > SIZE_MAX / element_size) {
        loi_runtime_fail("slice concatenation overflow", line, column);
    }
    size_t bytes = total * element_size;
    void* data = loi_alloc(bytes, line, column);
    if (a.len > 0) {
        memcpy(data, a.data, a.len * element_size);
    }
    if (b.len > 0) {
        memcpy((char*)data + a.len * element_size, b.data, b.len * element_size);
    }
    LoiSlice result;
    result.data = data;
    result.len = total;
    loi_cap_set(data, total, total);
    return result;
}

/* Repete um slice n vezes num novo slice alocado na arena atual. O resultado
 * é dono do armazenamento e deve ser usado dentro de um protect. */
static inline LoiSlice loi_slice_repeat(LoiSlice slice, size_t count, size_t element_size, size_t line, size_t column) {
    if (slice.len == 0 || count == 0) {
        LoiSlice result;
        result.data = loi_alloc(0, line, column);
        result.len = 0;
        loi_cap_set(result.data, 0, 0);
        return result;
    }
    if (element_size != 0 && count > SIZE_MAX / element_size) {
        loi_runtime_fail("slice repetition overflow", line, column);
    }
    size_t total = slice.len * count;
    if (element_size != 0 && total > SIZE_MAX / element_size) {
        loi_runtime_fail("slice repetition overflow", line, column);
    }
    size_t bytes = total * element_size;
    void* data = loi_alloc(bytes, line, column);
    for (size_t i = 0; i < count; ++i) {
        memcpy((char*)data + i * slice.len * element_size, slice.data, slice.len * element_size);
    }
    LoiSlice result;
    result.data = data;
    result.len = total;
    loi_cap_set(data, total, total);
    return result;
}

/* File, standard-input and numeric-printing helpers. Paths are byte slices,
 * not C strings, so they are copied into a temporary NUL-terminated buffer.
 * Returned file/stdin data lives in the current arena and must be used inside
 * a `protect` block. */

static inline char* loi_temp_path(LoiSlice path, size_t line, size_t column) {
    if (path.len == SIZE_MAX) {
        loi_runtime_fail("file path is too long", line, column);
    }
    char* name = (char*)malloc(path.len + 1);
    if (name == NULL) {
        loi_runtime_fail("out of memory reading file path", line, column);
    }
    if (path.len != 0) {
        memcpy(name, path.data, path.len);
    }
    name[path.len] = '\0';
    return name;
}

static inline LoiSlice loi_read_file(LoiSlice path, size_t line, size_t column) {
    char* name = loi_temp_path(path, line, column);
    FILE* file = fopen(name, "rb");
    free(name);
    if (file == NULL) {
        loi_runtime_fail("could not open file", line, column);
    }
    if (fseek(file, 0, SEEK_END) != 0) {
        fclose(file);
        loi_runtime_fail("could not read file", line, column);
    }
    long end = ftell(file);
    if (end < 0 || fseek(file, 0, SEEK_SET) != 0) {
        fclose(file);
        loi_runtime_fail("could not read file", line, column);
    }
    LoiSlice out;
    out.len = (size_t)end;
    out.data = loi_alloc(out.len, line, column);
    if (out.len != 0 && fread(out.data, 1, out.len, file) != out.len) {
        fclose(file);
        loi_runtime_fail("could not read file", line, column);
    }
    if (fclose(file) != 0) {
        loi_runtime_fail("could not read file", line, column);
    }
    return out;
}

static inline bool loi_write_file(LoiSlice path, LoiSlice data, size_t line, size_t column) {
    char* name = loi_temp_path(path, line, column);
    FILE* file = fopen(name, "wb");
    free(name);
    if (file == NULL) {
        return false;
    }
    bool ok = data.len == 0 || fwrite(data.data, 1, data.len, file) == data.len;
    if (fclose(file) != 0) {
        ok = false;
    }
    return ok;
}

static inline int64_t loi_clock_time(void) {
    return (int64_t)time(NULL);
}

static inline void loi_sleep_ms(int32_t millis) {
    if (millis <= 0) {
        return;
    }
    struct timespec remaining = {
        .tv_sec = millis / 1000,
        .tv_nsec = (long)(millis % 1000) * 1000000L,
    };
    while (nanosleep(&remaining, &remaining) == -1 && errno == EINTR) {
    }
}

static inline LoiSlice loi_read_stdin(size_t line, size_t column) {
    size_t capacity = 4096;
    size_t length = 0;
    unsigned char* buffer = (unsigned char*)malloc(capacity);
    if (buffer == NULL) {
        loi_runtime_fail("out of memory reading stdin", line, column);
    }
    for (;;) {
        if (length == capacity) {
            if (capacity > SIZE_MAX / 2) {
                free(buffer);
                loi_runtime_fail("stdin input is too large", line, column);
            }
            capacity *= 2;
            unsigned char* grown = (unsigned char*)realloc(buffer, capacity);
            if (grown == NULL) {
                free(buffer);
                loi_runtime_fail("out of memory reading stdin", line, column);
            }
            buffer = grown;
        }
        size_t count = fread(buffer + length, 1, capacity - length, stdin);
        length += count;
        if (count == 0) {
            break;
        }
    }
    if (ferror(stdin)) {
        free(buffer);
        loi_runtime_fail("could not read stdin", line, column);
    }
    LoiSlice out;
    out.len = length;
    out.data = loi_alloc(length, line, column);
    if (length != 0) {
        memcpy(out.data, buffer, length);
    }
    free(buffer);
    return out;
}

static inline LoiSlice loi_read_line(size_t line, size_t column) {
    size_t capacity = 128;
    size_t length = 0;
    unsigned char* buffer = (unsigned char*)malloc(capacity);
    if (buffer == NULL) {
        loi_runtime_fail("out of memory reading stdin", line, column);
    }
    int ch;
    while ((ch = getchar()) != EOF && ch != '\n') {
        if (length == capacity) {
            if (capacity > SIZE_MAX / 2) {
                free(buffer);
                loi_runtime_fail("stdin input is too large", line, column);
            }
            capacity *= 2;
            unsigned char* grown = (unsigned char*)realloc(buffer, capacity);
            if (grown == NULL) {
                free(buffer);
                loi_runtime_fail("out of memory reading stdin", line, column);
            }
            buffer = grown;
        }
        buffer[length++] = (unsigned char)ch;
    }
    if (ch == EOF && ferror(stdin)) {
        free(buffer);
        loi_runtime_fail("could not read stdin", line, column);
    }
    if (length != 0 && buffer[length - 1] == '\r') {
        length--;
    }
    LoiSlice out;
    out.len = length;
    out.data = loi_alloc(length, line, column);
    if (length != 0) {
        memcpy(out.data, buffer, length);
    }
    free(buffer);
    return out;
}

static inline void loi_print_int(int64_t value) {
    printf("%lld", (long long)value);
}

static inline void loi_print_uint(uint64_t value) {
    printf("%llu", (unsigned long long)value);
}

static inline void loi_print_float(double value) {
    char buffer[32];
    int precision;
    for (precision = 1; precision <= 17; precision++) {
        snprintf(buffer, sizeof buffer, "%.*g", precision, value);
        if (strtod(buffer, NULL) == value) {
            break;
        }
    }
    fputs(buffer, stdout);
}

static inline LoiSlice loi_format(size_t line, size_t column, const char* fmt, ...) {
    va_list args;
    va_list args_copy;
    va_start(args, fmt);
    va_copy(args_copy, args);
    int needed = vsnprintf(NULL, 0, fmt, args);
    va_end(args);
    if (needed < 0) {
        va_end(args_copy);
        loi_runtime_fail("format failed", line, column);
    }
    size_t size = (size_t)needed;
    LoiSlice out;
    out.len = size;
    out.data = loi_alloc(size + 1, line, column);
    vsnprintf((char*)out.data, size + 1, fmt, args_copy);
    va_end(args_copy);
    return out;
}

static inline void* loi_index(LoiSlice slice, size_t index, size_t element_size, size_t line, size_t column) {
    if (index >= slice.len) {
        loi_runtime_fail("slice index out of bounds", line, column);
    }
    return (unsigned char*)slice.data + index * element_size;
}

static inline LoiSlice loi_view(LoiSlice source, uint64_t start, uint64_t end, size_t element_size, size_t line, size_t column) {
    if (start > end || end > source.len) {
        loi_runtime_fail("view range out of bounds", line, column);
    }
    LoiSlice out;
    out.data = (unsigned char*)source.data + (size_t)start * element_size;
    out.len = (size_t)(end - start);
    return out;
}
"#;

/// Bounds-checked fixed-array indexing helper. Emitted only when the
/// translation unit uses a fixed array, so programs without arrays keep the
/// stable ABI golden output.
const ARRAY_INDEX_HELPER: &str = r#"static inline void* loi_array_index(const void* data, size_t index, size_t length, size_t element_size, size_t line, size_t column) {
    if (index >= length) {
        loi_runtime_fail("array index out of bounds", line, column);
    }
    return (unsigned char*)data + index * element_size;
}
"#;

/// How a variable is represented in generated C.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Repr {
    Value,
    Pointer,
}

/// A by-value type declaration that needs C layout. Marks are simple scalar
/// typedefs emitted separately; shapes and choices can embed each other and
/// therefore share one topological order.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum TypeDecl {
    Shape(String),
    Choice(String),
    /// A fixed-size array value type. It is a distinct C struct typedef so the
    /// array stays a first-class value (assignable, returnable, passable).
    Array(Ty),
}

impl TypeDecl {
    fn name(&self) -> String {
        match self {
            TypeDecl::Shape(name) | TypeDecl::Choice(name) => name.clone(),
            TypeDecl::Array(ty) => ty.to_string(),
        }
    }
}

#[derive(Debug, Clone)]
struct VarInfo {
    ty: Ty,
    repr: Repr,
}

/// A mapping from a position in generated C back to a position in the source
/// Loi file.
#[derive(Debug, Clone)]
struct SourceMapEntry {
    c_line: usize,
    c_column: usize,
    loi_line: usize,
    loi_column: usize,
    kind: String,
}

/// One `guard` binding waiting for its implicit release call.
struct GuardCleanup {
    /// Source name of the guarded binding.
    name: String,
    /// Release flow derived from the guarded shape.
    release: String,
}

/// Arena offset and capacity-table size saved by an active `protect`.
#[derive(Clone)]
struct ProtectSave {
    arena: String,
    cap: String,
}

struct Generator<'a> {
    program: &'a Program,
    interfaces: HashMap<String, &'a InterfaceDecl>,
    marks: HashMap<String, &'a MarkDecl>,
    choices: HashMap<String, &'a ChoiceDecl>,
    /// Foreign handle names declared with `opaque`.
    opaques: HashSet<String>,
    functions: HashMap<String, &'a FunctionDecl>,
    globals: HashMap<String, &'a GlobalDecl>,
    global_order: Vec<String>,
    /// Compile-time values of globals, used for static initializers.
    global_values: HashMap<String, ConstValue>,
    /// Static arrays backing slice constants in global initializers. Compound
    /// literals are not standard C constant expressions, so each slice gets a
    /// named array emitted at file scope.
    global_arrays: Vec<String>,
    global_array_counter: usize,
    /// When set, only these declarations are defined in the output; the rest
    /// are emitted as external declarations (multi-file builds).
    defined: Option<std::collections::HashSet<String>>,
    /// Decoded string literals and their static array index.
    strings: HashMap<String, usize>,
    string_order: Vec<String>,
    intrinsic_return_ty: HashMap<String, Ty>,
    /// Callback signatures used anywhere in the program, keyed by their stable
    /// structural name so headers and generated C agree on typedefs.
    callback_sigs: BTreeMap<String, CallbackSig>,
    interface_order: Vec<String>,
    mark_order: Vec<String>,
    choice_order: Vec<String>,
    /// Shapes, choices and array typedefs in dependency order.
    type_order: Vec<TypeDecl>,
    /// Array value types used anywhere in the translation unit. `c_type` can
    /// run on a shared reference, so registration uses interior mutability.
    array_types: RefCell<Vec<Ty>>,
    function_order: Vec<String>,
    /// Deep-clone helpers emitted on demand and inserted before function
    /// definitions. Each helper allocates fresh arena storage for every slice
    /// it reaches, so a clone never aliases its source.
    clone_helpers: String,
    clone_helpers_emitted: HashSet<String>,
    /// Structural `==`, `<` helpers emitted on demand for shapes, choices,
    /// slices and handles. Each helper returns a C `int`: equality helpers
    /// return 0/1, ordering helpers -1/0/1.
    cmp_helpers: String,
    cmp_helpers_emitted: HashSet<String>,
    out: String,
    depth: usize,
    temp_counter: usize,
    scopes: Vec<HashMap<String, VarInfo>>,
    protect_saves: Vec<ProtectSave>,
    loop_bases: Vec<usize>,
    /// Active `guard` cleanups, innermost last, with the guard depth at loop
    /// entry so `break`/`continue` only release guards they actually exit.
    guard_cleanups: Vec<GuardCleanup>,
    guard_bases: Vec<usize>,
    current_function: String,
    source_map_path: Option<&'a Path>,
    source_map_entries: Vec<SourceMapEntry>,
    /// Path reported by runtime traps. `None` in unit tests that only inspect
    /// generated C without building a program.
    source_file: Option<String>,
    /// Whether signed integer arithmetic traps on overflow. Release builds can
    /// disable this to let the C compiler optimize hot arithmetic.
    checked_arithmetic: bool,
    /// Functions known to have no observable side effects, used to avoid
    /// evaluation-order snapshots in generated C.
    pure_functions: HashSet<String>,
}

impl ComparisonEnv for Generator<'_> {
    fn shape_fields(&self, name: &str) -> Option<Vec<Ty>> {
        self.interfaces.get(name).map(|decl| {
            decl.fields
                .iter()
                .map(|field| self.resolve_type(&field.ty))
                .collect()
        })
    }

    fn choice_payloads(&self, name: &str) -> Option<Vec<Ty>> {
        self.choices.get(name).map(|decl| {
            decl.variants
                .iter()
                .filter_map(|variant| variant.ty.as_ref().map(|ty| self.resolve_type(ty)))
                .collect()
        })
    }
}

impl<'a> Generator<'a> {
    fn new(
        program: &'a Program,
        source_map_path: Option<&'a Path>,
        defined: Option<std::collections::HashSet<String>>,
    ) -> Self {
        let mut interfaces = HashMap::new();
        let mut marks = HashMap::new();
        let mut choices = HashMap::new();
        let mut opaques = HashSet::new();
        let mut functions = HashMap::new();
        let mut globals = HashMap::new();
        let mut global_order = Vec::new();
        let mut intrinsic_return_ty = HashMap::new();
        let mut interface_order = Vec::new();
        let mut mark_order = Vec::new();
        let mut choice_order = Vec::new();
        let mut function_order = Vec::new();

        // Intrinsics map to C library calls; they are not user functions and
        // have no AST declaration, so their signatures are tracked separately.
        intrinsic_return_ty.insert("print".to_string(), Ty::Void);
        intrinsic_return_ty.insert("eprint".to_string(), Ty::Void);
        intrinsic_return_ty.insert("panic".to_string(), Ty::Void);
        intrinsic_return_ty.insert("sqrt".to_string(), Ty::F64);
        intrinsic_return_ty.insert("floor".to_string(), Ty::F64);
        intrinsic_return_ty.insert("ceil".to_string(), Ty::F64);
        intrinsic_return_ty.insert("pow".to_string(), Ty::F64);
        intrinsic_return_ty.insert("fabs".to_string(), Ty::F64);
        intrinsic_return_ty.insert("fmod".to_string(), Ty::F64);
        intrinsic_return_ty.insert("len".to_string(), Ty::U64);
        intrinsic_return_ty.insert("assert_eq".to_string(), Ty::I32);
        intrinsic_return_ty.insert("callback".to_string(), Ty::Callback(CallbackSig::fixed()));
        intrinsic_return_ty.insert("read_file".to_string(), Ty::Slice(Box::new(Ty::U8)));
        intrinsic_return_ty.insert("read_stdin".to_string(), Ty::Slice(Box::new(Ty::U8)));
        intrinsic_return_ty.insert("read_line".to_string(), Ty::Slice(Box::new(Ty::U8)));
        intrinsic_return_ty.insert("write_file".to_string(), Ty::Bool);
        intrinsic_return_ty.insert("print_int".to_string(), Ty::Void);
        intrinsic_return_ty.insert("print_float".to_string(), Ty::Void);
        intrinsic_return_ty.insert("printf".to_string(), Ty::Void);
        intrinsic_return_ty.insert("clock_time".to_string(), Ty::I64);
        intrinsic_return_ty.insert("sleep_ms".to_string(), Ty::Void);
        let bytes = Ty::Slice(Box::new(Ty::U8));
        intrinsic_return_ty.insert("format".to_string(), bytes.clone());
        intrinsic_return_ty.insert("fmt::".to_string(), bytes);

        for item in &program.items {
            match item {
                Item::Import(_) => {}
                Item::Interface(decl) => {
                    if !interfaces.contains_key(&decl.name) {
                        interfaces.insert(decl.name.clone(), decl);
                        interface_order.push(decl.name.clone());
                    }
                }
                Item::Mark(decl) => {
                    if !marks.contains_key(&decl.name) {
                        marks.insert(decl.name.clone(), decl);
                        mark_order.push(decl.name.clone());
                    }
                }
                Item::Choice(decl) => {
                    if !choices.contains_key(&decl.name) {
                        choices.insert(decl.name.clone(), decl);
                        choice_order.push(decl.name.clone());
                    }
                }
                Item::Opaque(decl) => {
                    opaques.insert(decl.name.clone());
                }
                Item::Global(decl) => {
                    if !globals.contains_key(&decl.name) {
                        globals.insert(decl.name.clone(), decl);
                        global_order.push(decl.name.clone());
                    }
                }
                Item::Function(decl) => {
                    if !functions.contains_key(&decl.name) {
                        functions.insert(decl.name.clone(), decl);
                        function_order.push(decl.name.clone());
                    }
                }
            }
        }

        let mut strings = HashMap::new();
        let mut string_order = Vec::new();
        collect_program_strings(program, &mut strings, &mut string_order);

        let mut global_values = HashMap::new();
        {
            let mut evaluator = crate::const_eval::ConstEvaluator::new(program);
            for item in &program.items {
                if let Item::Global(decl) = item
                    && let Ok(value) = evaluator.eval_global(decl)
                {
                    global_values.insert(decl.name.clone(), value);
                }
            }
        }

        let pure_functions = compute_pure_functions(program);

        Self {
            program,
            interfaces,
            marks,
            choices,
            opaques,
            functions,
            globals,
            global_order,
            global_values,
            global_arrays: Vec::new(),
            global_array_counter: 0,
            defined,
            strings,
            string_order,
            intrinsic_return_ty,
            callback_sigs: BTreeMap::new(),
            interface_order,
            mark_order,
            choice_order,
            type_order: Vec::new(),
            array_types: RefCell::new(Vec::new()),
            function_order,
            clone_helpers: String::with_capacity(64 * 1024),
            clone_helpers_emitted: HashSet::new(),
            cmp_helpers: String::with_capacity(64 * 1024),
            cmp_helpers_emitted: HashSet::new(),
            out: String::with_capacity(1024 * 1024),
            depth: 0,
            temp_counter: 0,
            scopes: Vec::new(),
            protect_saves: Vec::new(),
            loop_bases: Vec::new(),
            guard_cleanups: Vec::new(),
            guard_bases: Vec::new(),
            current_function: String::new(),
            source_map_path,
            source_map_entries: Vec::new(),
            source_file: None,
            checked_arithmetic: true,
            pure_functions,
        }
    }

    fn with_source_file(mut self, source_file: Option<&str>) -> Self {
        self.source_file = source_file.map(str::to_string);
        self
    }

    fn with_checked_arithmetic(mut self, checked: bool) -> Self {
        self.checked_arithmetic = checked;
        self
    }

    fn generate(mut self) -> Result<String, CodegenError> {
        if let Some(main) = self.functions.get("main").copied() {
            if !main.params.is_empty() {
                return Err(CodegenError::new(
                    "the C backend requires 'main' to have no parameters",
                ));
            }
            if let Some(return_type) = &main.return_type {
                let ty = self.resolve_type(return_type);
                if !ty.is_integer() {
                    return Err(CodegenError::new(
                        "the C backend requires 'main' to return no value or an integer",
                    ));
                }
            }
        }

        self.collect_callback_sigs();
        self.register_declared_type_arrays();

        // Generate the body first so every array type used by a signature,
        // field, global, initializer or expression is registered before the
        // type dependency order is computed. Source-map positions are shifted
        // by the prefix length after the sections are assembled.
        let saved_out = std::mem::take(&mut self.out);
        self.emit_strings();
        self.emit_globals();
        self.emit_prototypes();
        self.emit_functions();
        let body = std::mem::replace(&mut self.out, saved_out);
        let body_entries = std::mem::take(&mut self.source_map_entries);
        let mut helpers = std::mem::take(&mut self.clone_helpers);
        helpers.push_str(&std::mem::take(&mut self.cmp_helpers));
        if !self.array_types.borrow().is_empty() {
            helpers.push_str(ARRAY_INDEX_HELPER);
        }

        self.type_order = self.compute_type_order()?;
        self.out.push_str(&format!(
            "#define LOI_SOURCE_FILE \"{}\"\n",
            c_string_escape(self.source_file.as_deref().unwrap_or(""))
        ));
        self.out.push_str(PRELUDE);
        self.out.push_str(SHARED_SLICE_TYPE);
        self.out.push('\n');
        self.emit_callback_typedefs();
        self.out.push_str(PRELUDE_TYPES);
        self.out.push('\n');
        self.emit_interfaces();
        let body_offset = self.out.bytes().filter(|byte| *byte == b'\n').count()
            + helpers.bytes().filter(|byte| *byte == b'\n').count();
        self.out.push_str(&helpers);
        self.out.push_str(&body);
        for mut entry in body_entries {
            entry.c_line += body_offset;
            self.source_map_entries.push(entry);
        }

        if let Some(map_path) = self.source_map_path {
            self.write_source_map(map_path)?;
        }

        Ok(self.out)
    }

    /// Write the collected source map entries as JSON Lines to `path`.
    fn write_source_map(&self, path: &Path) -> Result<(), CodegenError> {
        use std::fmt::Write;
        let mut content = String::new();
        for entry in &self.source_map_entries {
            let _ = writeln!(
                content,
                "{{\"c_line\":{}, \"c_column\":{}, \"loi_line\":{}, \"loi_column\":{}, \"kind\":\"{}\"}}",
                entry.c_line, entry.c_column, entry.loi_line, entry.loi_column, entry.kind
            );
        }
        std::fs::write(path, content).map_err(|e| {
            CodegenError::new(format!(
                "failed to write source map '{}': {e}",
                path.display()
            ))
        })?;
        Ok(())
    }

    /// Emit only declarations for `visible` items into a C header.
    fn generate_header(mut self, guard_override: Option<&str>) -> Result<String, CodegenError> {
        self.collect_callback_sigs();
        self.register_declared_type_arrays();
        // Prototypes may mention array types that no shape field uses, so
        // emit them once into a scratch buffer to register those types before
        // computing the dependency order.
        let saved_out = std::mem::take(&mut self.out);
        let saved_entries = std::mem::take(&mut self.source_map_entries);
        self.emit_prototypes_visible();
        let prototypes = std::mem::replace(&mut self.out, saved_out);
        let prototype_entries = std::mem::replace(&mut self.source_map_entries, saved_entries);
        self.type_order = self.compute_type_order()?;

        let header_name = guard_override
            .map(str::to_string)
            .or_else(|| self.functions.get("main").map(|_| "LOI_MAIN_H".to_string()))
            .unwrap_or_else(|| "LOI_H".to_string());

        self.emit(format!("#ifndef {header_name}"));
        self.emit(format!("#define {header_name}"));
        self.emit("");
        self.emit("#include <stdbool.h>");
        self.emit("#include <stddef.h>");
        self.emit("#include <stdint.h>");
        self.emit("");
        self.emit(SHARED_SLICE_TYPE.trim_end());
        self.emit("");
        self.emit_callback_typedefs();
        self.emit("#ifdef __cplusplus");
        self.emit("extern \"C\" {");
        self.emit("#endif");
        self.emit("");
        self.emit("/* Intrinsics */");
        self.emit("void loi_fn_print(void* data, size_t len);");
        self.emit("double loi_fn_sqrt(double x);");
        self.emit("");
        self.emit_interfaces_visible();
        let prototype_offset = self.out.bytes().filter(|byte| *byte == b'\n').count();
        self.out.push_str(&prototypes);
        for mut entry in prototype_entries {
            entry.c_line += prototype_offset;
            self.source_map_entries.push(entry);
        }
        self.emit("");
        self.emit("#ifdef __cplusplus");
        self.emit("}");
        self.emit("#endif");
        self.emit("#endif");

        if let Some(map_path) = self.source_map_path {
            self.write_source_map(map_path)?;
        }

        Ok(self.out)
    }

    // ------------------------------------------------------------------
    // Small output helpers
    // ------------------------------------------------------------------

    fn emit(&mut self, line: impl AsRef<str>) {
        for _ in 0..self.depth {
            self.out.push_str("    ");
        }
        self.out.push_str(line.as_ref());
        self.out.push('\n');
    }

    /// Emits a line with an inline `// loi:line:col` comment and records a
    /// source map entry mapping the generated C position to the source Loi
    /// position. Only records when `source_map_path` is set.
    fn emit_with_span(&mut self, line: impl AsRef<str>, span: Span, kind: &str) {
        let c_line = self.out.chars().filter(|&c| c == '\n').count() + 1;
        let c_column = self.out.lines().next_back().map_or(1, |l| l.len() + 1);
        self.emit(format!(
            "{}  // loi:{}:{}",
            line.as_ref(),
            span.line,
            span.column
        ));
        if self.source_map_path.is_some() {
            self.source_map_entries.push(SourceMapEntry {
                c_line,
                c_column,
                loi_line: span.line,
                loi_column: span.column,
                kind: kind.to_string(),
            });
        }
    }

    fn emit_open(&mut self, prefix: &str) {
        if prefix.is_empty() {
            self.emit("{");
        } else {
            self.emit(format!("{prefix} {{"));
        }
        self.depth += 1;
    }

    fn emit_close(&mut self) {
        self.depth -= 1;
        self.emit("}");
    }

    fn fresh(&mut self, hint: &str) -> String {
        self.temp_counter += 1;
        format!("loi_tmp_{hint}_{}", self.temp_counter)
    }

    /// Declare an unnamed temporary at the current C scope. The declaration has
    /// no runtime effect; assignments are emitted into the enclosing expression
    /// so conditional operators keep their short-circuit behavior.
    fn declare_temp(&mut self, ty: &Ty, hint: &str) -> String {
        let c_type = self.c_type(&ty.concretize());
        self.declare_temp_typed(&c_type, hint)
    }

    fn declare_temp_typed(&mut self, c_type: &str, hint: &str) -> String {
        let name = self.fresh(hint);
        self.emit(format!("{c_type} {name};"));
        name
    }

    /// Literals, compile-time values and mark variants have no runtime side
    /// effects. Reads and calls do: another operand may mutate the same state.
    fn is_order_pure(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::String(_)
            | ExprKind::Comptime(_) => true,
            ExprKind::Member { base, .. } => {
                matches!(&base.kind, ExprKind::Ident(name) if self.marks.contains_key(name))
            }
            _ => false,
        }
    }

    /// Join ordered steps into one C expression. Every assignment before the
    /// comma is sequenced, and the final expression uses only temporaries.
    fn with_order(prefix: Vec<String>, expr: String) -> String {
        if prefix.is_empty() {
            expr
        } else {
            format!("({}, {expr})", prefix.join(", "))
        }
    }

    /// Emit raw code for `expr` with its children already ordered. The caller
    /// decides whether the result itself needs a temporary.
    fn gen_value(&mut self, expr: &Expr, expected: Option<&Ty>) -> String {
        if matches!(expected, Some(Ty::CStr))
            && let ExprKind::String(text) = &expr.kind
        {
            let index = self.string_index(text);
            return format!("((const char*)loi_str_{index})");
        }
        // Fold `-<literal>` into a constant of the expected width. Emitting
        // `loi_neg_i32(<magnitude>)` would first narrow the magnitude to
        // `int32_t`, silently changing i64::MIN to 0 and trapping on i32::MIN.
        // The checker has already proved the folded value fits.
        if let ExprKind::Unary {
            op: UnaryOp::Neg,
            operand,
        } = &expr.kind
            && let ExprKind::Int(text) = &operand.kind
            && let Some(ty) = expected
            && let Some(literal) = folded_negative_literal(text, ty)
        {
            return literal;
        }
        self.gen_expr(expr)
    }

    fn ordered_temp_ty(&self, expr: &Expr, expected: Option<&Ty>) -> Ty {
        match expected {
            Some(Ty::Error) | None => self.ty_of(expr).concretize(),
            Some(ty) => ty.clone(),
        }
    }

    /// Whether evaluating `expr` can change observable state or trap. Calls,
    /// allocations, indexes and checked choice reads qualify; plain variable
    /// reads and literals do not.
    fn expr_has_side_effect(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::String(_)
            | ExprKind::Ident(_)
            | ExprKind::GenericType { .. }
            | ExprKind::Comptime(_) => false,
            ExprKind::Member { base, .. } => {
                if matches!(&base.kind, ExprKind::Ident(name) if self.marks.contains_key(name)) {
                    false
                } else {
                    self.expr_has_side_effect(base) || matches!(self.ty_of(base), Ty::Choice(_))
                }
            }
            ExprKind::Index { .. } | ExprKind::Alloc { .. } => true,
            ExprKind::Call { callee, args, .. } => {
                if args.iter().any(|arg| self.expr_has_side_effect(&arg.value)) {
                    true
                } else {
                    match &callee.kind {
                        ExprKind::Ident(name) => {
                            !self.pure_functions.contains(name)
                                && !matches!(
                                    name.as_str(),
                                    "sqrt" | "floor" | "ceil" | "pow" | "fabs" | "fmod" | "len"
                                )
                        }
                        _ => true,
                    }
                }
            }
            ExprKind::Unary { operand, .. } => self.expr_has_side_effect(operand),
            ExprKind::Binary { left, right, .. } => {
                self.expr_has_side_effect(left) || self.expr_has_side_effect(right)
            }
            ExprKind::Cast { expr, .. } | ExprKind::Move(expr) | ExprKind::Copy(expr) => {
                self.expr_has_side_effect(expr)
            }
            ExprKind::SliceLiteral { elements, .. } => elements
                .iter()
                .any(|element| self.expr_has_side_effect(element)),
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => self.expr_has_side_effect(value),
                ArrayLiteralKind::Explicit(elements) => elements
                    .iter()
                    .any(|element| self.expr_has_side_effect(element)),
            },
            ExprKind::InterfaceLiteral { fields, .. } => fields
                .iter()
                .any(|field| self.expr_has_side_effect(&field.value)),
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                unreachable!("quote/unquote must be expanded before codegen")
            }
        }
    }

    /// Sequence `expr` into a temporary so its value is fixed before a later
    /// operand runs. `force_snapshot` is set by operand lists containing side
    /// effects, where even a plain read must capture its earlier value.
    fn ordered_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Ty>,
        force_snapshot: bool,
    ) -> (Vec<String>, String) {
        if matches!(expected, Some(Ty::CStr))
            && let ExprKind::String(text) = &expr.kind
        {
            let index = self.string_index(text);
            return (Vec::new(), format!("((const char*)loi_str_{index})"));
        }
        let raw = self.gen_value(expr, expected);
        if self.is_order_pure(expr) || (!force_snapshot && !self.expr_has_side_effect(expr)) {
            return (Vec::new(), raw);
        }
        let ty = self.ordered_temp_ty(expr, expected);
        if matches!(ty, Ty::Void | Ty::Error) {
            return (Vec::new(), raw);
        }
        let temp = self.declare_temp(&ty, "order");
        (vec![format!("{temp} = {raw}")], temp)
    }

    /// Order a list of operands from left to right. Each side effect is placed
    /// into a separate comma step before the consuming expression is evaluated.
    fn order_values(&mut self, items: Vec<(&Expr, Option<&Ty>)>) -> (Vec<String>, Vec<String>) {
        let snapshot = items
            .iter()
            .any(|(expr, _)| self.expr_has_side_effect(expr));
        let mut steps = Vec::new();
        let mut values = Vec::new();
        for (expr, expected) in items {
            let (mut item_steps, value) = self.ordered_expr(expr, expected, snapshot);
            steps.append(&mut item_steps);
            values.push(value);
        }
        (steps, values)
    }

    fn is_place(&self, expr: &Expr) -> bool {
        match &expr.kind {
            ExprKind::Ident(_) | ExprKind::Index { .. } => true,
            ExprKind::Member { base, .. } => {
                !matches!(&base.kind, ExprKind::Ident(name) if self.marks.contains_key(name))
                    && self.is_place(base)
            }
            ExprKind::Call { callee, args, .. } => {
                matches!(&callee.kind, ExprKind::Ident(name) if name == "deref") && args.len() == 1
            }
            _ => false,
        }
    }

    fn place_from_value(&mut self, expr: &Expr) -> (Vec<String>, String) {
        let (mut steps, value) = self.ordered_expr(expr, None, false);
        if self.is_order_pure(expr) {
            let ty = self.ty_of(expr).concretize();
            if !matches!(ty, Ty::Void | Ty::Error) {
                let temp = self.declare_temp(&ty, "place");
                steps.push(format!("{temp} = {value}"));
                return (steps, temp);
            }
        }
        (steps, value)
    }

    /// Generate a C lvalue for a place, returning the sequencing steps that
    /// must run before the lvalue is read, written or addressed. The returned
    /// code is always a plain lvalue, never a top-level comma expression.
    fn gen_place(&mut self, expr: &Expr) -> (Vec<String>, String) {
        match &expr.kind {
            ExprKind::Ident(name) => (Vec::new(), self.var_ref(name)),
            ExprKind::Member { base, field } => {
                if !self.is_place(base) {
                    return self.place_from_value(expr);
                }
                let (steps, base_place) = self.gen_place(base);
                // Slice headers are the shared C struct `LoiSlice`, whose
                // fields are plain `data`/`len`; only Loi shapes get the
                // `loi_f_` field prefix. The surface exposes `len` on slices,
                // so writing it through a place must target the real field.
                let c_field = if matches!(self.ty_of(base), Ty::Slice(_)) {
                    field.clone()
                } else {
                    self.c_field(field)
                };
                (steps, format!("({base_place}).{c_field}"))
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.ty_of(base);
                let (element_ty, array_length) = match &base_ty {
                    Ty::Slice(element) => ((**element).clone(), None),
                    Ty::Array(element, size) => ((**element).clone(), Some(*size)),
                    _ => (Ty::Error, None),
                };
                let element_c = self.c_type(&element_ty);
                let (mut steps, values) = self.order_values(vec![(base, None), (index, None)]);
                let base_value = values[0].clone();
                let index_value = &values[1];
                let pointer = self.declare_temp_typed(&format!("{element_c}*"), "place");
                let access = match array_length {
                    Some(length) => {
                        let base_address = if self.is_place(base) {
                            format!("&({base_value})")
                        } else {
                            let temp = self.declare_temp(&base_ty, "array");
                            steps.push(format!("{temp} = {base_value}"));
                            format!("&({temp})")
                        };
                        format!(
                            "{pointer} = ({element_c}*)loi_array_index((const void*)({base_address}), (size_t)({index_value}), {length}, sizeof({element_c}), {}, {})",
                            expr.span.line, expr.span.column
                        )
                    }
                    None => format!(
                        "{pointer} = ({element_c}*)loi_index(({base_value}), (size_t)({index_value}), sizeof({element_c}), {}, {})",
                        expr.span.line, expr.span.column
                    ),
                };
                steps.push(access);
                (steps, format!("*{pointer}"))
            }
            ExprKind::Call { callee, args, .. } if matches!(&callee.kind, ExprKind::Ident(name) if name == "deref") =>
            {
                let arg = args.first().cloned();
                match arg {
                    Some(arg) => {
                        let (steps, value) = self.ordered_expr(&arg.value, None, false);
                        (steps, format!("(*({value}))"))
                    }
                    None => (Vec::new(), "/* missing deref operand */ 0".to_string()),
                }
            }
            _ => self.place_from_value(expr),
        }
    }

    /// Sequence all call arguments, including `out`/`inout` addresses, from
    /// left to right.
    fn order_call_args(
        &mut self,
        args: &[CallArg],
        params: &[(Direction, Ty, Option<&str>)],
        is_extern: bool,
    ) -> (Vec<String>, Vec<String>) {
        let snapshot = args.iter().any(|arg| self.expr_has_side_effect(&arg.value));
        self.order_call_args_with_snapshot(args, params, snapshot, is_extern)
    }

    fn order_call_args_with_snapshot(
        &mut self,
        args: &[CallArg],
        params: &[(Direction, Ty, Option<&str>)],
        snapshot: bool,
        is_extern: bool,
    ) -> (Vec<String>, Vec<String>) {
        let mut steps = Vec::new();
        let mut values = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let (direction, expected, c_pass) =
                params
                    .get(index)
                    .cloned()
                    .unwrap_or((arg.direction, Ty::Error, None));
            if direction == Direction::In {
                let (mut arg_steps, value) =
                    self.ordered_expr(&arg.value, Some(&expected), snapshot);
                // C array/slice parameters decay to pointers in extern calls.
                if is_extern {
                    if let Some("data") = c_pass {
                        // `c_pass: "data"`: pass the slice buffer pointer,
                        // not the whole LoiSlice struct.
                        match &expected {
                            Ty::Slice(element) => {
                                let elem_c = self.c_type(element.as_ref());
                                values.push(format!("(({elem_c} *)({value}).data)"));
                            }
                            _ => values.push(value),
                        }
                    } else if let Ty::Array(element, _) = &expected {
                        let elem_c = self.c_type(element.as_ref());
                        values.push(format!("({elem_c} *)&({value})"));
                    } else {
                        values.push(value);
                    }
                } else {
                    values.push(value);
                }
                steps.append(&mut arg_steps);
            } else {
                let (mut arg_steps, place) = self.gen_place(&arg.value);
                if arg_steps.is_empty() {
                    // A plain lvalue needs no snapshot: its address is the
                    // same before and after the other arguments run.
                    values.push(format!("&({place})"));
                    continue;
                }
                let ty = match expected {
                    Ty::Error => self.ty_of(&arg.value).concretize(),
                    ty => ty,
                };
                let c_type = self.c_type(&ty);
                let pointer = self.declare_temp_typed(&format!("{c_type}*"), "arg_ptr");
                arg_steps.push(format!("{pointer} = &({place})"));
                steps.extend(arg_steps);
                values.push(pointer);
            }
        }
        (steps, values)
    }

    // ------------------------------------------------------------------
    // Names
    // ------------------------------------------------------------------

    fn c_local(&self, name: &str) -> String {
        format!("loi_v_{name}")
    }

    fn c_global(&self, name: &str) -> String {
        format!("loi_g_{}", c_symbol(name))
    }

    fn c_func(&self, name: &str) -> String {
        if name == "main" {
            return "main".to_string();
        }
        if let Some(decl) = self.functions.get(name) {
            // `@export_name` renames the emitted symbol while the Loi name stays
            // the same. An explicit `link_name` on an extern flow is the C
            // symbol it imports.
            if let Some(exported) = crate::attributes::export_name(&decl.attributes) {
                return exported;
            }
            if decl.external {
                return decl.link_name.clone().unwrap_or_else(|| c_symbol(name));
            }
        }
        format!("loi_fn_{}", c_symbol(name))
    }

    fn c_interface(&self, name: &str) -> String {
        format!("loi_t_{}", c_symbol(name))
    }

    /// Guards for declarations that may be emitted into more than one header.
    fn c_guard(&self, prefix: &str, name: &str) -> String {
        let mut guard = format!("{prefix}_");
        for ch in name.chars() {
            if ch.is_ascii_alphanumeric() {
                guard.push(ch.to_ascii_uppercase());
            } else {
                guard.push('_');
            }
        }
        guard.push_str("_DEFINED");
        guard
    }

    fn c_field(&self, name: &str) -> String {
        format!("loi_f_{name}")
    }

    // ------------------------------------------------------------------
    // Types and declarations
    // ------------------------------------------------------------------

    /// Find every callback signature the emitted translation unit may mention,
    /// including signatures inferred from `callback(flow)` calls.
    fn collect_callback_sigs(&mut self) {
        let mut types = Vec::new();
        let mut flows = Vec::new();
        collect_callback_types_program(self.program, &mut types, &mut flows);

        for ty in types {
            if let Type::Callback { params, result, .. } = ty {
                let sig = CallbackSig {
                    params: params
                        .iter()
                        .map(|param| self.resolve_type(param))
                        .collect(),
                    result: Box::new(
                        result
                            .as_deref()
                            .map(|ty| self.resolve_type(ty))
                            .unwrap_or(Ty::Void),
                    ),
                };
                self.note_callback_sig(sig);
            }
        }
        for flow in flows {
            let Some(decl) = self.functions.get(flow).copied() else {
                continue;
            };
            let sig = CallbackSig {
                params: decl
                    .params
                    .iter()
                    .map(|param| self.resolve_type(&param.ty))
                    .collect(),
                result: Box::new(
                    decl.return_type
                        .as_ref()
                        .map(|ty| self.resolve_type(ty))
                        .unwrap_or(Ty::Void),
                ),
            };
            self.note_callback_sig(sig);
        }
    }

    fn note_callback_sig(&mut self, sig: CallbackSig) {
        if sig.is_fixed() {
            return;
        }
        self.callback_sigs.entry(sig.c_name()).or_insert(sig);
    }

    fn emit_callback_typedefs(&mut self) {
        let definitions: Vec<String> = self
            .callback_sigs
            .values()
            .map(|sig| {
                let name = sig.c_name();
                let guard = sig.c_guard();
                let params = if sig.params.is_empty() {
                    "void".to_string()
                } else {
                    sig.params
                        .iter()
                        .map(|ty| self.c_type(ty))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                format!(
                    "#ifndef {guard}\n#define {guard}\ntypedef {} (*{name})({params});\n#endif",
                    self.c_type(&sig.result)
                )
            })
            .collect();
        for definition in definitions {
            self.emit(definition);
            self.emit("");
        }
    }

    /// Evaluate a constant integer expression. Returns None if not a constant.
    fn const_int(&self, expr: &Expr) -> Option<i128> {
        match &expr.kind {
            ExprKind::Int(text) => parse_integer_literal(text),
            ExprKind::Unary {
                op: UnaryOp::Neg,
                operand,
            } => Some(self.const_int(operand)?.saturating_neg()),
            ExprKind::Binary { op, left, right } => {
                let left = self.const_int(left)?;
                let right = self.const_int(right)?;
                match op {
                    BinaryOp::Add => Some(left.checked_add(right).unwrap_or(if right >= 0 {
                        i128::MAX
                    } else {
                        i128::MIN
                    })),
                    BinaryOp::Sub => Some(left.checked_sub(right).unwrap_or(if right < 0 {
                        i128::MAX
                    } else {
                        i128::MIN
                    })),
                    BinaryOp::Mul => Some(left.checked_mul(right).unwrap_or(
                        if (left < 0) ^ (right < 0) {
                            i128::MIN
                        } else {
                            i128::MAX
                        },
                    )),
                    BinaryOp::Div => {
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
                    BinaryOp::Mod => {
                        if right == 0 {
                            None
                        } else {
                            Some(left.checked_rem(right).unwrap_or(0))
                        }
                    }
                    BinaryOp::BitAnd => Some(left & right),
                    BinaryOp::BitOr => Some(left | right),
                    BinaryOp::BitXor => Some(left ^ right),
                    BinaryOp::Shl => {
                        if !(0..128).contains(&right) {
                            None
                        } else {
                            Some(left.wrapping_shl(right as u32))
                        }
                    }
                    BinaryOp::Shr => {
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

    fn resolve_type(&self, ty: &Type) -> Ty {
        match ty {
            Type::Named(name, _) => {
                if let Some(primitive) = Ty::from_name(name) {
                    primitive
                } else if name == "cstr" {
                    Ty::CStr
                } else if name == "callback" {
                    Ty::Callback(CallbackSig::fixed())
                } else if name == "void" {
                    Ty::Void
                } else if self.marks.contains_key(name) {
                    Ty::Mark(name.clone())
                } else if self.choices.contains_key(name) {
                    Ty::Choice(name.clone())
                } else if self.opaques.contains(name) {
                    Ty::Opaque(name.clone())
                } else {
                    Ty::Named(name.clone())
                }
            }
            Type::Slice(element, _) => Ty::Slice(Box::new(self.resolve_type(element))),
            Type::Array(array) => Ty::Array(Box::new(self.resolve_type(&array.element)), {
                // Array size is a constant expression, evaluate it
                self.const_int(&*array.size).unwrap_or(0) as u64
            }),
            Type::Callback { params, result, .. } => Ty::Callback(CallbackSig {
                params: params
                    .iter()
                    .map(|param| self.resolve_type(param))
                    .collect(),
                result: Box::new(
                    result
                        .as_deref()
                        .map(|ty| self.resolve_type(ty))
                        .unwrap_or(Ty::Void),
                ),
            }),
            Type::Never(_) => Ty::Never,
            Type::Generic(name, args, _) if name == "ptr" => Ty::Ptr(Box::new(
                args.first()
                    .map(|arg| self.resolve_type(arg))
                    .unwrap_or(Ty::Error),
            )),
            Type::Generic(name, _, _) => Ty::Named(name.clone()),
        }
    }

    fn c_type(&self, ty: &Ty) -> String {
        match ty {
            Ty::I8 => "int8_t".to_string(),
            Ty::I16 => "int16_t".to_string(),
            Ty::I32 => "int32_t".to_string(),
            Ty::I64 => "int64_t".to_string(),
            Ty::U8 => "uint8_t".to_string(),
            Ty::U16 => "uint16_t".to_string(),
            Ty::U32 => "uint32_t".to_string(),
            Ty::U64 => "uint64_t".to_string(),
            Ty::F32 => "float".to_string(),
            Ty::F64 => "double".to_string(),
            Ty::Bool => "bool".to_string(),
            Ty::Named(name) | Ty::Mark(name) | Ty::Choice(name) => self.c_interface(name),
            Ty::Opaque(_) => "void *".to_string(),
            Ty::Ptr(inner) => format!("{} *", self.c_type(inner)),
            Ty::Callback(sig) => sig.c_name(),
            Ty::CStr => "const char *".to_string(),
            Ty::Slice(_) => "LoiSlice".to_string(),
            Ty::Array(_, _) => {
                self.register_array_type(ty);
                self.array_type_name(ty)
            }
            Ty::IntLiteral => "int32_t".to_string(),
            Ty::FloatLiteral => "double".to_string(),
            Ty::Void => "void".to_string(),
            Ty::Never => unreachable!("Never has no C representation"),
            Ty::Error => "void".to_string(),
            Ty::Code => unreachable!("Code has no C representation"),
        }
    }

    fn array_type_name(&self, ty: &Ty) -> String {
        format!("loi_arr_{}", self.clone_suffix(ty))
    }

    fn register_array_type(&self, ty: &Ty) {
        let mut pending = vec![ty.clone()];
        while let Some(current) = pending.pop() {
            if let Ty::Array(element, _) = &current {
                let mut list = self.array_types.borrow_mut();
                if !list.contains(&current) {
                    list.push(current.clone());
                }
                drop(list);
                if matches!(&**element, Ty::Array(_, _)) {
                    pending.push((**element).clone());
                }
            }
        }
    }

    /// Register array types that appear in declared shapes, choices, globals,
    /// function signatures and callback types. Body expressions are registered
    /// when the body is generated.
    fn register_declared_type_arrays(&self) {
        let mut tys = Vec::new();
        for decl in self.interfaces.values() {
            for field in &decl.fields {
                tys.push(self.resolve_type(&field.ty));
            }
        }
        for decl in self.choices.values() {
            for variant in &decl.variants {
                if let Some(ty) = &variant.ty {
                    tys.push(self.resolve_type(ty));
                }
            }
        }
        for decl in self.globals.values() {
            if let Some(ty) = &decl.ty {
                tys.push(self.resolve_type(ty));
            }
        }
        for decl in self.functions.values() {
            for param in &decl.params {
                tys.push(self.param_ty(param));
            }
            if let Some(ty) = &decl.return_type {
                tys.push(self.resolve_type(ty));
            }
        }
        for sig in self.callback_sigs.values() {
            for ty in &sig.params {
                tys.push(ty.clone());
            }
            tys.push((*sig.result).clone());
        }
        for ty in &tys {
            self.register_ty_arrays(ty);
        }
    }

    fn register_ty_arrays(&self, ty: &Ty) {
        match ty {
            Ty::Array(_, _) => self.register_array_type(ty),
            Ty::Ptr(inner) | Ty::Slice(inner) => self.register_ty_arrays(inner),
            Ty::Callback(sig) => {
                for param in &sig.params {
                    self.register_ty_arrays(param);
                }
                self.register_ty_arrays(&sig.result);
            }
            _ => {}
        }
    }

    /// Shapes, choices and fixed-array value structs in dependency order. A
    /// by-value cycle has no C layout, so it is rejected here.
    fn compute_type_order(&self) -> Result<Vec<TypeDecl>, CodegenError> {
        let mut order = Vec::new();
        let mut state: HashMap<TypeDecl, u8> = HashMap::new();
        let mut decls = Vec::new();
        decls.extend(
            self.interface_order
                .iter()
                .map(|name| TypeDecl::Shape(name.clone())),
        );
        decls.extend(
            self.choice_order
                .iter()
                .map(|name| TypeDecl::Choice(name.clone())),
        );
        decls.extend(
            self.array_types
                .borrow()
                .iter()
                .cloned()
                .map(TypeDecl::Array),
        );
        for decl in &decls {
            self.visit_type_decl(decl, &mut state, &mut order)?;
        }
        Ok(order)
    }

    fn visit_type_decl(
        &self,
        decl: &TypeDecl,
        state: &mut HashMap<TypeDecl, u8>,
        order: &mut Vec<TypeDecl>,
    ) -> Result<(), CodegenError> {
        match state.get(decl).copied().unwrap_or(0) {
            2 => return Ok(()),
            1 => {
                return Err(CodegenError::new(format!(
                    "type '{}' contains itself by value",
                    decl.name()
                )));
            }
            _ => {}
        }

        state.insert(decl.clone(), 1);
        for dependency in self.type_dependencies(decl) {
            self.visit_type_decl(&dependency, state, order)?;
        }
        state.insert(decl.clone(), 2);
        order.push(decl.clone());
        Ok(())
    }

    fn type_dependencies(&self, decl: &TypeDecl) -> Vec<TypeDecl> {
        let mut dependencies = Vec::new();
        match decl {
            TypeDecl::Shape(name) => {
                if let Some(decl) = self.interfaces.get(name) {
                    for field in &decl.fields {
                        self.collect_type_dependencies(&field.ty, &mut dependencies);
                    }
                }
            }
            TypeDecl::Choice(name) => {
                if let Some(decl) = self.choices.get(name) {
                    for variant in &decl.variants {
                        if let Some(ty) = &variant.ty {
                            self.collect_type_dependencies(ty, &mut dependencies);
                        }
                    }
                }
            }
            TypeDecl::Array(Ty::Array(element, _)) => match &**element {
                Ty::Array(_, _) => dependencies.push(TypeDecl::Array((**element).clone())),
                Ty::Named(name) if self.interfaces.contains_key(name) => {
                    dependencies.push(TypeDecl::Shape(name.clone()));
                }
                Ty::Choice(name) => dependencies.push(TypeDecl::Choice(name.clone())),
                _ => {}
            },
            TypeDecl::Array(_) => {}
        }
        dependencies
    }

    fn collect_type_dependencies(&self, ty: &Type, dependencies: &mut Vec<TypeDecl>) {
        match ty {
            Type::Named(name, _) => {
                if self.interfaces.contains_key(name) {
                    dependencies.push(TypeDecl::Shape(name.clone()));
                } else if self.choices.contains_key(name) {
                    dependencies.push(TypeDecl::Choice(name.clone()));
                }
            }
            Type::Array(_) => {
                dependencies.push(TypeDecl::Array(self.resolve_type(ty)));
            }
            _ => {}
        }
    }

    fn c_mark_variant(&self, mark: &str, variant: &str) -> String {
        format!("loi_m_{}_{variant}", c_symbol(mark))
    }

    fn c_choice_payload(&self, variant: &str) -> String {
        format!("loi_p_{variant}")
    }

    fn c_choice_getter(&self, choice: &str, variant: &str) -> String {
        format!("loi_get_{}_{variant}", c_symbol(choice))
    }

    fn choice_variant_index(&self, choice: &str, variant: &str) -> Option<usize> {
        self.choices
            .get(choice)?
            .variants
            .iter()
            .position(|candidate| candidate.name == variant)
    }

    fn choice_variant_ty(&self, choice: &str, variant: &str) -> Option<Ty> {
        self.choices
            .get(choice)?
            .variants
            .iter()
            .find_map(|candidate| {
                if candidate.name != variant {
                    return None;
                }
                candidate.ty.as_ref().map(|ty| self.resolve_type(ty))
            })
    }

    /// Whether a clone of `ty` must duplicate arena storage. Mirrors the
    /// checker's slice containment using codegen's resolved type information.
    fn ty_contains_slice(&self, ty: &Ty) -> bool {
        self.ty_contains_slice_inner(ty, &mut HashSet::new())
    }

    fn ty_contains_slice_inner(&self, ty: &Ty, visited: &mut HashSet<String>) -> bool {
        match ty {
            Ty::Slice(_) => true,
            Ty::Array(element, _) => self.ty_contains_slice_inner(element, visited),
            Ty::Named(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                self.interfaces.get(name).is_some_and(|decl| {
                    decl.fields.iter().any(|field| {
                        self.ty_contains_slice_inner(&self.resolve_type(&field.ty), visited)
                    })
                })
            }
            Ty::Choice(name) => {
                if !visited.insert(name.clone()) {
                    return false;
                }
                self.choices.get(name).is_some_and(|decl| {
                    decl.variants.iter().any(|variant| {
                        variant.ty.as_ref().is_some_and(|ty| {
                            self.ty_contains_slice_inner(&self.resolve_type(ty), visited)
                        })
                    })
                })
            }
            _ => false,
        }
    }

    /// Stable C identifier suffix for a Loi type, used to name clone and
    /// comparison helpers. Nested slices spell out their element type so
    /// `[[u8]]` and `[u8]` cannot collide.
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

    /// Emit a deep-clone helper for `ty` (and, recursively, for every nested
    /// type that owns a slice). Forward declarations go first so helpers may
    /// call each other regardless of emission order.
    fn ensure_clone_helper(&mut self, ty: &Ty) {
        if !self.ty_contains_slice(ty) {
            return;
        }
        let name = self.clone_helper_name(ty);
        if !self.clone_helpers_emitted.insert(name.clone()) {
            return;
        }
        let c_ty = self.c_type(ty);
        self.clone_helpers.push_str(&format!(
            "static inline {c_ty} {name}({c_ty}, size_t, size_t);\n"
        ));

        let mut body = format!(
            "static inline {c_ty} {name}({c_ty} loi_src, size_t loi_line, size_t loi_column) {{\n"
        );
        match ty {
            Ty::Slice(element) => {
                let element_c = self.c_type(element);
                body.push_str(&format!("    LoiSlice loi_result = loi_alloc_slice(loi_src.len, sizeof({element_c}), loi_line, loi_column);\n"));
                if self.ty_contains_slice(element) {
                    let element_helper = self.clone_helper_name(element);
                    self.ensure_clone_helper(element);
                    body.push_str(&format!(
                        "    const {element_c}* loi_in = (const {element_c}*)loi_src.data;\n"
                    ));
                    body.push_str(&format!(
                        "    {element_c}* loi_out = ({element_c}*)loi_result.data;\n"
                    ));
                    body.push_str("    for (size_t loi_i = 0; loi_i < loi_src.len; ++loi_i) {\n");
                    body.push_str(&format!("        loi_out[loi_i] = {element_helper}(loi_in[loi_i], loi_line, loi_column);\n"));
                    body.push_str("    }\n");
                } else {
                    body.push_str("    if (loi_src.len != 0) {\n");
                    body.push_str(&format!("        memcpy(loi_result.data, loi_src.data, loi_src.len * sizeof({element_c}));\n"));
                    body.push_str("    }\n");
                }
                body.push_str("    return loi_result;\n");
            }
            Ty::Array(element, size) => {
                body.push_str(&format!("    {c_ty} loi_result;\n"));
                if self.ty_contains_slice(element) {
                    let element_c = self.c_type(element);
                    let element_helper = self.clone_helper_name(element);
                    self.ensure_clone_helper(element);
                    body.push_str(&format!(
                        "    const {element_c}* loi_in = (const {element_c}*)loi_src.data;\n"
                    ));
                    body.push_str(&format!(
                        "    {element_c}* loi_out = ({element_c}*)loi_result.data;\n"
                    ));
                    body.push_str("    for (size_t loi_i = 0; loi_i < ");
                    body.push_str(&size.to_string());
                    body.push_str("; ++loi_i) {\n");
                    body.push_str(&format!("        loi_out[loi_i] = {element_helper}(loi_in[loi_i], loi_line, loi_column);\n"));
                    body.push_str("    }\n");
                } else {
                    body.push_str("    loi_result = loi_src;\n");
                }
                body.push_str("    return loi_result;\n");
            }
            Ty::Named(shape) => {
                let decl = self.interfaces.get(shape).copied();
                body.push_str(&format!("    {c_ty} loi_result;\n"));
                if let Some(decl) = decl {
                    for field in &decl.fields {
                        let field_ty = self.resolve_type(&field.ty);
                        let field_c = self.c_field(&field.name);
                        if self.ty_contains_slice(&field_ty) {
                            let field_helper = self.clone_helper_name(&field_ty);
                            self.ensure_clone_helper(&field_ty);
                            body.push_str(&format!("    loi_result.{field_c} = {field_helper}(loi_src.{field_c}, loi_line, loi_column);\n"));
                        } else {
                            body.push_str(&format!(
                                "    loi_result.{field_c} = loi_src.{field_c};\n"
                            ));
                        }
                    }
                }
                body.push_str("    return loi_result;\n");
            }
            // Choices cannot carry slices (the checker rejects slice payloads),
            // so a bit copy is complete for every choice type.
            _ => body.push_str("    return loi_src;\n"),
        }
        body.push_str("}\n\n");
        self.clone_helpers.push_str(&body);
    }

    fn native_eq(&self, ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::I8
                | Ty::I16
                | Ty::I32
                | Ty::I64
                | Ty::U8
                | Ty::U16
                | Ty::U32
                | Ty::U64
                | Ty::F32
                | Ty::F64
                | Ty::Bool
                | Ty::Mark(_)
                | Ty::Opaque(_)
                | Ty::Ptr(_)
                | Ty::IntLiteral
                | Ty::FloatLiteral
        )
    }

    fn native_ord(&self, ty: &Ty) -> bool {
        matches!(
            ty,
            Ty::I8
                | Ty::I16
                | Ty::I32
                | Ty::I64
                | Ty::U8
                | Ty::U16
                | Ty::U32
                | Ty::U64
                | Ty::F32
                | Ty::F64
                | Ty::Bool
                | Ty::Mark(_)
                | Ty::IntLiteral
                | Ty::FloatLiteral
        )
    }

    fn cmp_helper_name(&self, ty: &Ty, ord: bool) -> String {
        format!(
            "loi_{}_{}",
            if ord { "ord" } else { "eq" },
            self.clone_suffix(ty)
        )
    }

    /// Build the expression that compares two values of `ty`, emitting a
    /// structural helper on demand for composite types.
    fn cmp_expr(&mut self, ty: &Ty, ord: bool, left: &str, right: &str) -> String {
        let native = if ord {
            self.native_ord(ty)
        } else {
            self.native_eq(ty)
        };
        if native {
            if ord {
                format!("(({left} > {right}) - ({left} < {right}))")
            } else {
                format!("({left} == {right})")
            }
        } else {
            self.ensure_cmp_helper(ty, ord);
            let helper = self.cmp_helper_name(ty, ord);
            format!("{helper}({left}, {right})")
        }
    }

    fn ensure_cmp_helper(&mut self, ty: &Ty, ord: bool) {
        let caps = types::comparison_caps(ty, self);
        let supported = if ord { caps.ord } else { caps.eq };
        if !supported {
            return;
        }
        let key = format!(
            "{}:{}",
            if ord { "ord" } else { "eq" },
            self.clone_suffix(ty)
        );
        if !self.cmp_helpers_emitted.insert(key) {
            return;
        }
        // Forward declaration first: shapes and choices may compare fields of
        // types whose helpers are emitted later.
        let c_ty = self.c_type(ty);
        let return_ty = if ord { "int" } else { "bool" };
        let name = self.cmp_helper_name(ty, ord);
        self.cmp_helpers.push_str(&format!(
            "static inline {return_ty} {name}({c_ty} loi_a, {c_ty} loi_b);\n"
        ));

        let mut body = format!("static inline {return_ty} {name}({c_ty} loi_a, {c_ty} loi_b) {{\n");
        match ty {
            Ty::CStr => {
                if ord {
                    body.push_str("    int loi_r = strcmp(loi_a, loi_b);\n");
                    body.push_str("    return (loi_r > 0) - (loi_r < 0);\n");
                } else {
                    body.push_str("    return strcmp(loi_a, loi_b) == 0;\n");
                }
            }
            Ty::Slice(element) => {
                let element_c = self.c_type(element);
                body.push_str(&format!(
                    "    const {element_c}* loi_pa = (const {element_c}*)loi_a.data;\n"
                ));
                body.push_str(&format!(
                    "    const {element_c}* loi_pb = (const {element_c}*)loi_b.data;\n"
                ));
                if ord {
                    body.push_str(
                        "    size_t loi_n = loi_a.len < loi_b.len ? loi_a.len : loi_b.len;\n",
                    );
                    body.push_str("    for (size_t loi_i = 0; loi_i < loi_n; ++loi_i) {\n");
                    let element_cmp =
                        self.cmp_expr(element, true, "loi_pa[loi_i]", "loi_pb[loi_i]");
                    body.push_str(&format!("        int loi_c = {element_cmp};\n"));
                    body.push_str("        if (loi_c != 0) return loi_c;\n");
                    body.push_str("    }\n");
                    body.push_str(
                        "    return (loi_a.len > loi_b.len) - (loi_a.len < loi_b.len);\n",
                    );
                } else {
                    body.push_str("    if (loi_a.len != loi_b.len) return false;\n");
                    body.push_str("    for (size_t loi_i = 0; loi_i < loi_a.len; ++loi_i) {\n");
                    let element_cmp =
                        self.cmp_expr(element, false, "loi_pa[loi_i]", "loi_pb[loi_i]");
                    body.push_str(&format!("        if (!{element_cmp}) return false;\n"));
                    body.push_str("    }\n");
                    body.push_str("    return true;\n");
                }
            }
            Ty::Array(element, size) => {
                let element_c = self.c_type(element);
                body.push_str(&format!(
                    "    const {element_c}* loi_pa = (const {element_c}*)loi_a.data;\n"
                ));
                body.push_str(&format!(
                    "    const {element_c}* loi_pb = (const {element_c}*)loi_b.data;\n"
                ));
                if ord {
                    body.push_str("    for (size_t loi_i = 0; loi_i < ");
                    body.push_str(&size.to_string());
                    body.push_str("; ++loi_i) {\n");
                    let element_cmp =
                        self.cmp_expr(element, true, "loi_pa[loi_i]", "loi_pb[loi_i]");
                    body.push_str(&format!("        int loi_c = {element_cmp};\n"));
                    body.push_str("        if (loi_c != 0) return loi_c;\n");
                    body.push_str("    }\n");
                    body.push_str("    return 0;\n");
                } else {
                    body.push_str("    for (size_t loi_i = 0; loi_i < ");
                    body.push_str(&size.to_string());
                    body.push_str("; ++loi_i) {\n");
                    let element_cmp =
                        self.cmp_expr(element, false, "loi_pa[loi_i]", "loi_pb[loi_i]");
                    body.push_str(&format!("        if (!{element_cmp}) return false;\n"));
                    body.push_str("    }\n");
                    body.push_str("    return true;\n");
                }
            }
            Ty::Named(shape) => {
                let fields = self
                    .interfaces
                    .get(shape)
                    .map(|decl| {
                        decl.fields
                            .iter()
                            .map(|field| (self.c_field(&field.name), self.resolve_type(&field.ty)))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default();
                if ord {
                    for (index, (field, field_ty)) in fields.iter().enumerate() {
                        let cmp = self.cmp_expr(
                            field_ty,
                            true,
                            &format!("loi_a.{field}"),
                            &format!("loi_b.{field}"),
                        );
                        body.push_str(&format!("    int loi_c_{index} = {cmp};\n"));
                        body.push_str(&format!(
                            "    if (loi_c_{index} != 0) return loi_c_{index};\n"
                        ));
                    }
                    body.push_str("    return 0;\n");
                } else {
                    let mut conditions = Vec::new();
                    for (field, field_ty) in &fields {
                        conditions.push(self.cmp_expr(
                            field_ty,
                            false,
                            &format!("loi_a.{field}"),
                            &format!("loi_b.{field}"),
                        ));
                    }
                    if conditions.is_empty() {
                        body.push_str("    return true;\n");
                    } else {
                        body.push_str(&format!("    return {};\n", conditions.join(" && ")));
                    }
                }
            }
            Ty::Choice(choice) => {
                let variants =
                    self.choices
                        .get(choice)
                        .map(|decl| {
                            // Keep the declaration index in the tag: skipping unit
                            // variants must not shift later `case` labels.
                            decl.variants
                                .iter()
                                .enumerate()
                                .filter_map(|(index, variant)| {
                                    variant.ty.as_ref().map(|ty| {
                                        (index, variant.name.clone(), self.resolve_type(ty))
                                    })
                                })
                                .collect::<Vec<_>>()
                        })
                        .unwrap_or_default();
                if ord {
                    body.push_str("    if (loi_a.loi_f_tag != loi_b.loi_f_tag) {\n");
                    body.push_str("        return (loi_a.loi_f_tag > loi_b.loi_f_tag) - (loi_a.loi_f_tag < loi_b.loi_f_tag);\n");
                    body.push_str("    }\n");
                    body.push_str("    switch (loi_a.loi_f_tag) {\n");
                    for (index, variant, payload_ty) in variants.iter() {
                        let member = self.c_choice_payload(variant);
                        let cmp = self.cmp_expr(
                            payload_ty,
                            true,
                            &format!("loi_a.loi_u_payload.{member}"),
                            &format!("loi_b.loi_u_payload.{member}"),
                        );
                        body.push_str(&format!("    case {index}u: return {cmp};\n"));
                    }
                    body.push_str("    default: return 0;\n");
                    body.push_str("    }\n");
                } else {
                    body.push_str("    if (loi_a.loi_f_tag != loi_b.loi_f_tag) return false;\n");
                    body.push_str("    switch (loi_a.loi_f_tag) {\n");
                    for (index, variant, payload_ty) in variants.iter() {
                        let member = self.c_choice_payload(variant);
                        let cmp = self.cmp_expr(
                            payload_ty,
                            false,
                            &format!("loi_a.loi_u_payload.{member}"),
                            &format!("loi_b.loi_u_payload.{member}"),
                        );
                        body.push_str(&format!("    case {index}u: return {cmp};\n"));
                    }
                    body.push_str("    default: return true;\n");
                    body.push_str("    }\n");
                }
            }
            _ => body.push_str(if ord {
                "    return 0;\n"
            } else {
                "    return true;\n"
            }),
        }
        body.push_str("}\n\n");
        self.cmp_helpers.push_str(&body);
    }

    fn emit_marks(&mut self, visible_only: bool) {
        let names = self.mark_order.clone();
        for name in names {
            let Some(decl) = self.marks.get(&name).copied() else {
                continue;
            };
            if visible_only && decl.visibility != Visibility::Visible {
                continue;
            }
            let c_name = self.c_interface(&name);
            let guard = self.c_guard("LOI_MARK", &name);
            self.emit(format!("#ifndef {guard}"));
            self.emit(format!("#define {guard}"));
            self.emit_with_span(format!("typedef uint32_t {c_name};"), decl.span, "mark");
            for (index, variant) in decl.variants.iter().enumerate() {
                self.emit_with_span(
                    format!(
                        "#define {} (({c_name}){index}u)",
                        self.c_mark_variant(&name, &variant.name)
                    ),
                    variant.span,
                    "mark variant",
                );
            }
            self.emit("#endif");
            self.emit("");
        }
    }

    fn emit_shape_definition(&mut self, name: &str, visible_only: bool) {
        let Some(decl) = self.interfaces.get(name).copied() else {
            return;
        };
        if visible_only && decl.visibility != Visibility::Visible {
            return;
        }
        let ty = self.c_interface(name);
        let attrs = layout_attributes(decl.with_attrs.as_ref(), &decl.attributes);
        self.emit_with_span(format!("struct {ty} {{"), decl.span, "interface");
        self.depth += 1;
        if decl.fields.is_empty() {
            self.emit("unsigned char loi_f_empty;");
        }
        for field in &decl.fields {
            let field_ty = self.resolve_type(&field.ty);
            self.emit(format!(
                "{} {};",
                self.c_type(&field_ty),
                self.c_field(&field.name)
            ));
        }
        self.depth -= 1;
        self.emit(format!("}}{attrs};"));
        self.emit("");
    }

    fn emit_choice_definition(&mut self, name: &str, visible_only: bool) {
        let Some(decl) = self.choices.get(name).copied() else {
            return;
        };
        if visible_only && decl.visibility != Visibility::Visible {
            return;
        }
        let ty = self.c_interface(name);
        let attrs = layout_attributes(decl.with_attrs.as_ref(), &decl.attributes);
        self.emit_with_span(format!("struct {ty} {{"), decl.span, "choice");
        self.depth += 1;
        self.emit("uint32_t loi_f_tag;");
        if decl.variants.is_empty() {
            self.emit("unsigned char loi_u_payload;");
        } else {
            self.emit("union {");
            self.depth += 1;
            for variant in &decl.variants {
                // Unit variants only carry the tag; they have no union member.
                let Some(ty) = &variant.ty else {
                    continue;
                };
                let payload_ty = self.resolve_type(ty);
                self.emit(format!(
                    "{} {};",
                    self.c_type(&payload_ty),
                    self.c_choice_payload(&variant.name)
                ));
            }
            self.depth -= 1;
            self.emit("} loi_u_payload;");
        }
        self.depth -= 1;
        self.emit(format!("}}{attrs};"));
        self.emit("");
    }

    /// Checked payload readers. Each reader is parameterized by the source
    /// position of the access so an invalid read reports the exact place that
    /// caused the abort.
    fn emit_choice_getters(&mut self) {
        let names = self.choice_order.clone();
        for name in names {
            let Some(decl) = self.choices.get(&name).copied() else {
                continue;
            };
            let choice_c = self.c_interface(&name);
            for (index, variant) in decl.variants.iter().enumerate() {
                let Some(ty) = &variant.ty else {
                    continue;
                };
                let payload_ty = self.resolve_type(ty);
                let payload_c = self.c_type(&payload_ty);
                let helper = self.c_choice_getter(&name, &variant.name);
                self.emit(format!(
                    "static inline {payload_c} {helper}({choice_c} value, size_t line, size_t column) {{"
                ));
                self.depth += 1;
                self.emit(format!("if (value.loi_f_tag != {index}u) {{"));
                self.depth += 1;
                self.emit(format!(
                    "loi_runtime_fail(\"choice '{name}' does not hold '{}'\", line, column);",
                    variant.name
                ));
                self.depth -= 1;
                self.emit("}");
                self.emit(format!(
                    "return value.loi_u_payload.{};",
                    self.c_choice_payload(&variant.name)
                ));
                self.depth -= 1;
                self.emit("}");
            }
            if !decl.variants.is_empty() {
                self.emit("");
            }
        }
    }

    fn emit_interfaces(&mut self) {
        self.emit_marks(false);

        let order = self.type_order.clone();
        for decl in &order {
            self.emit_type_definition(decl, false);
        }

        self.emit_choice_getters();
    }

    fn emit_array_definition(&mut self, ty: &Ty) {
        let Ty::Array(element, size) = ty else {
            return;
        };
        let array_name = self.array_type_name(ty);
        let element_c = self.c_type(element);
        let guard = format!("LOI_ARRAY_{}_DEFINED", array_name.to_ascii_uppercase());
        self.emit(format!("#ifndef {guard}"));
        self.emit(format!("#define {guard}"));
        self.emit(format!(
            "typedef struct {{ {element_c} data[{size}]; }} {array_name};"
        ));
        self.emit("#endif");
        self.emit("");
    }

    /// Emit the forward typedef and layout for one shape, choice or fixed
    /// array. The guard lets several generated headers coexist in one
    /// translation unit even when they declare a type with the same generated
    /// C name.
    fn emit_type_definition(&mut self, decl: &TypeDecl, visible_only: bool) {
        if let TypeDecl::Array(ty) = decl {
            self.emit_array_definition(ty);
            return;
        }
        let visible = match decl {
            TypeDecl::Shape(name) => self
                .interfaces
                .get(name)
                .is_some_and(|decl| decl.visibility == Visibility::Visible),
            TypeDecl::Choice(name) => self
                .choices
                .get(name)
                .is_some_and(|decl| decl.visibility == Visibility::Visible),
            TypeDecl::Array(_) => true,
        };
        if visible_only && !visible {
            return;
        }

        let name = decl.name();
        let c_name = self.c_interface(&name);
        let (span, kind) = match decl {
            TypeDecl::Shape(name) => (
                self.interfaces
                    .get(name)
                    .map(|decl| decl.span)
                    .unwrap_or_default(),
                "interface",
            ),
            TypeDecl::Choice(name) => (
                self.choices
                    .get(name)
                    .map(|decl| decl.span)
                    .unwrap_or_default(),
                "choice",
            ),
            TypeDecl::Array(_) => unreachable!("arrays are emitted above"),
        };
        let guard = self.c_guard("LOI_TYPE", &name);
        self.emit(format!("#ifndef {guard}"));
        self.emit(format!("#define {guard}"));
        self.emit_with_span(format!("typedef struct {c_name} {c_name};"), span, kind);
        match decl {
            TypeDecl::Shape(name) => self.emit_shape_definition(name, false),
            TypeDecl::Choice(name) => self.emit_choice_definition(name, false),
            TypeDecl::Array(_) => unreachable!(),
        }
        self.emit("#endif");
        self.emit("");
    }

    /// Emit static byte arrays for every string literal in the program.
    fn emit_strings(&mut self) {
        if self.string_order.is_empty() {
            return;
        }
        let strings = self.string_order.clone();
        for (index, text) in strings.iter().enumerate() {
            let bytes = text.as_bytes();
            let values = if bytes.is_empty() {
                "0".to_string()
            } else {
                let bytes = bytes
                    .iter()
                    .map(|byte| byte.to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                // Always keep a trailing NUL so the same literal can be used
                // as a `cstr` at the FFI boundary. The slice length excludes it.
                format!("{bytes}, 0")
            };
            self.emit(format!(
                "static unsigned char loi_str_{index}[] = {{ {values} }};"
            ));
        }
        self.emit("");
    }

    /// Emit top-level `let`/`var` declarations as C globals.
    ///
    /// In a subset build (multi-file), globals owned by other translation units
    /// become `extern` declarations instead of definitions.
    fn emit_globals(&mut self) {
        let order = self.global_order.clone();
        self.global_arrays.clear();
        self.global_array_counter = 0;
        let mut declarations = Vec::new();
        for name in &order {
            let Some(decl) = self.globals.get(name).copied() else {
                continue;
            };
            let c_name = self.c_global(name);
            let local = self
                .defined
                .as_ref()
                .is_none_or(|defined| defined.contains(name));
            let ty = decl
                .ty
                .as_ref()
                .map(|ty| self.resolve_type(ty))
                .unwrap_or_else(|| self.ty_of(&decl.value).concretize());
            // `Code` values are compile-time only and have no C representation;
            // they are expanded by `splice` before backend emission.
            if ty == Ty::Code {
                continue;
            }
            let c_ty = self.c_type(&ty);
            let attrs = layout_attributes(decl.with_attrs.as_ref(), &decl.attributes);
            if local {
                let initializer = self.global_initializer(name, &ty, &decl.value);
                declarations.push(format!("{c_ty} {c_name}{attrs} = {initializer};"));
            } else {
                declarations.push(format!("extern {c_ty} {c_name}{attrs};"));
            }
        }

        // Slice constants need a named static array; a compound literal is
        // not a constant expression under `-std=c11 -pedantic-errors`.
        let arrays = std::mem::take(&mut self.global_arrays);
        for array in arrays {
            self.emit(array);
        }
        if !declarations.is_empty() {
            for declaration in declarations {
                self.emit(declaration);
            }
            self.emit("");
        }
    }

    fn global_initializer(&mut self, name: &str, ty: &Ty, value: &Expr) -> String {
        if let Some(constant) = self.global_values.get(name).cloned() {
            return self.const_value_static_code(&constant);
        }
        if matches!(ty, Ty::CStr) {
            return self.gen_coerced_expr(value, ty);
        }
        match &value.kind {
            ExprKind::String(text) => {
                let index = self.string_index(text);
                format!("{{ (void*)loi_str_{index}, {} }}", text.len())
            }
            _ => self.gen_expr(value),
        }
    }

    /// Emit a compile-time value as a standard C static initializer.
    ///
    /// Unlike [`Generator::const_value_code`], this never uses a compound
    /// literal: file-scope slices are backed by named arrays emitted before
    /// the globals, and shapes use plain brace initializers.
    fn const_value_static_code(&mut self, value: &ConstValue) -> String {
        match value {
            ConstValue::Void => "0".to_string(),
            ConstValue::Int(value) => c_signed_literal(*value),
            ConstValue::UInt(value) => c_unsigned_literal(*value),
            ConstValue::Float(value) => c_float_value(*value),
            ConstValue::Bool(value) => value.to_string(),
            ConstValue::Char(value) => c_unsigned_literal(*value as u128),
            ConstValue::String(text) => {
                let index = self.string_index(text);
                format!("{{ (void*)loi_str_{index}, {} }}", text.len())
            }
            ConstValue::CStr(text) => {
                let index = self.string_index(text);
                format!("((const char*)loi_str_{index})")
            }
            ConstValue::Slice { element, values } => {
                if values.is_empty() {
                    "{ NULL, 0 }".to_string()
                } else {
                    let element_c = self.c_type(element);
                    let items = values
                        .iter()
                        .map(|item| self.const_value_static_code(item))
                        .collect::<Vec<_>>()
                        .join(", ");
                    let array_name = format!("loi_gs_{}", self.global_array_counter);
                    self.global_array_counter += 1;
                    self.global_arrays.push(format!(
                        "static {element_c} {array_name}[] = {{ {items} }};"
                    ));
                    format!("{{ (void*){array_name}, {} }}", values.len())
                }
            }
            ConstValue::Array { element, values } => {
                let array_ty = Ty::Array(Box::new(element.clone()), values.len() as u64);
                let _ = self.c_type(&array_ty);
                let items = values
                    .iter()
                    .map(|item| self.const_value_static_code(item))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{{ {{ {items} }} }}")
            }
            ConstValue::Shape { fields, .. } => {
                if fields.is_empty() {
                    return "{0}".to_string();
                }
                let mut initializers = Vec::new();
                for (field_name, field_value) in fields {
                    let code = self.const_value_static_code(field_value);
                    initializers.push(format!(".{} = {code}", self.c_field(field_name)));
                }
                format!("{{ {} }}", initializers.join(", "))
            }
            ConstValue::Mark { name, variant } => self.c_mark_variant(name, variant),
            ConstValue::Choice {
                name,
                variant,
                payload,
            } => {
                let Some(index) = self.choice_variant_index(name, variant) else {
                    return "0".to_string();
                };
                let payload_code = self.const_value_static_code(payload);
                format!(
                    "{{ {index}u, {{ .{} = {payload_code} }} }}",
                    self.c_choice_payload(variant)
                )
            }
            ConstValue::Code(_) => unreachable!("Code cannot be emitted as a C constant"),
        }
        .trim()
        .to_string()
    }

    /// Emit a compile-time value as a C expression.
    fn const_value_code(&mut self, value: &ConstValue) -> String {
        match value {
            ConstValue::Void => "0".to_string(),
            ConstValue::Int(value) => c_signed_literal(*value),
            ConstValue::UInt(value) => c_unsigned_literal(*value),
            ConstValue::Float(value) => c_float_value(*value),
            ConstValue::Bool(value) => value.to_string(),
            ConstValue::Char(value) => c_unsigned_literal(*value as u128),
            ConstValue::String(text) => {
                let index = self.string_index(text);
                format!("(LoiSlice){{ (void*)loi_str_{index}, {} }}", text.len())
            }
            ConstValue::CStr(text) => {
                let index = self.string_index(text);
                format!("((const char*)loi_str_{index})")
            }
            ConstValue::Slice { element, values } => {
                if values.is_empty() {
                    "(LoiSlice){ NULL, 0 }".to_string()
                } else {
                    let element_c = self.c_type(element);
                    let items = values
                        .iter()
                        .map(|item| self.const_value_code(item))
                        .collect::<Vec<_>>()
                        .join(", ");
                    format!(
                        "(LoiSlice){{ (void*)({element_c}[]){{ {items} }}, {} }}",
                        values.len()
                    )
                }
            }
            ConstValue::Array { element, values } => {
                let array_ty = Ty::Array(Box::new(element.clone()), values.len() as u64);
                let array_c = self.c_type(&array_ty);
                let items = values
                    .iter()
                    .map(|item| self.const_value_code(item))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("(({array_c}){{ {{ {items} }} }})")
            }
            ConstValue::Shape { name, fields } => {
                let struct_name = self.c_interface(name);
                if fields.is_empty() {
                    return format!("({struct_name}){{0}}");
                }
                let mut initializers = Vec::new();
                for (field_name, field_value) in fields {
                    let code = self.const_value_code(field_value);
                    initializers.push(format!(".{} = {code}", self.c_field(field_name)));
                }
                format!("({struct_name}){{ {} }}", initializers.join(", "))
            }
            ConstValue::Mark { name, variant } => self.c_mark_variant(name, variant),
            ConstValue::Choice {
                name,
                variant,
                payload,
            } => {
                let Some(index) = self.choice_variant_index(name, variant) else {
                    return "0".to_string();
                };
                let Some(payload_ty) = self.choice_variant_ty(name, variant) else {
                    return "0".to_string();
                };
                let payload_c = self.c_type(&payload_ty);
                let payload_code = self.const_value_code(payload);
                let choice_c = self.c_interface(name);
                format!(
                    "(({choice_c}){{ {index}u, {{ .{} = ({payload_c})({payload_code}) }} }})",
                    self.c_choice_payload(variant)
                )
            }
            ConstValue::Code(_) => unreachable!("Code cannot be emitted as a C constant"),
        }
        .trim()
        .to_string()
    }

    fn string_index(&self, text: &str) -> usize {
        *self
            .strings
            .get(text)
            .expect("string literal should have been collected")
    }

    /// Emit declarations for `visible` marks, choices and shapes only.
    fn emit_interfaces_visible(&mut self) {
        self.emit_marks(true);

        let order = self.type_order.clone();
        for decl in &order {
            self.emit_type_definition(decl, true);
        }
    }

    /// A variadic parameter is declared as the element type in source, but its
    /// flow body receives the collected arguments as a `LoiSlice`.
    fn param_ty(&self, param: &Param) -> Ty {
        let ty = self.resolve_type(&param.ty);
        if param.variadic {
            Ty::Slice(Box::new(ty))
        } else {
            ty
        }
    }

    fn param_decl(&self, param: &Param, is_extern: bool) -> String {
        let c_type = if is_extern {
            // C array parameters decay to pointers in extern declarations.
            if let Some("data") = param.c_pass.as_deref() {
                // `c_pass: "data"` passes a slice buffer pointer (T *) instead
                // of the full LoiSlice struct.
                match self.param_ty(param) {
                    Ty::Slice(element) => format!("{} *", self.c_type(&element)),
                    other => self.c_type(&other),
                }
            } else {
                match self.param_ty(param) {
                    Ty::Array(element, _) => format!("{} *", self.c_type(&element)),
                    _ => self.c_type(&self.param_ty(param)),
                }
            }
        } else {
            self.c_type(&self.param_ty(param))
        };
        let name = self.c_local(&param.name);
        match param.direction {
            Direction::In => format!("{c_type} {name}"),
            Direction::Out | Direction::Inout => format!("{c_type}* {name}"),
        }
    }

    fn param_list(&self, params: &[Param], is_extern: bool) -> String {
        if params.is_empty() {
            "void".to_string()
        } else {
            params
                .iter()
                .map(|param| self.param_decl(param, is_extern))
                .collect::<Vec<_>>()
                .join(", ")
        }
    }

    fn function_return_ty(&self, name: &str) -> Ty {
        if let Some(ty) = self.intrinsic_return_ty.get(name) {
            return ty.clone();
        }
        self.functions
            .get(name)
            .and_then(|decl| decl.return_type.as_ref())
            .map(|ty| self.resolve_type(ty))
            .unwrap_or(Ty::Void)
    }

    fn field_ty(&self, interface: &str, field: &str) -> Option<Ty> {
        self.interfaces
            .get(interface)
            .and_then(|decl| decl.fields.iter().find(|candidate| candidate.name == field))
            .map(|decl| self.resolve_type(&decl.ty))
    }

    fn emit_prototypes(&mut self) {
        let order = self.function_order.clone();
        let subset = self.defined.is_some();
        for name in &order {
            let Some(decl) = self.functions.get(name).copied() else {
                continue;
            };
            if name == "main" {
                self.emit_with_span("int main(void);", decl.span, "function");
            } else if decl.external || subset || decl.visibility == Visibility::Visible {
                let return_ty = self.function_return_ty(name);
                let is_never = return_ty.is_never();
                let ret = if is_never {
                    "void".to_string()
                } else {
                    self.c_type(&return_ty)
                };
                let noreturn = if is_never {
                    "__attribute__((noreturn)) "
                } else {
                    ""
                };
                let params = self.param_list(&decl.params, decl.external);
                let fn_attrs = c_function_attributes(decl);
                self.emit_with_span(
                    format!("{fn_attrs}{noreturn}{ret} {}({params});", self.c_func(name)),
                    decl.span,
                    "function",
                );
            } else {
                let return_ty = self.function_return_ty(name);
                let is_never = return_ty.is_never();
                let ret = if is_never {
                    "void".to_string()
                } else {
                    self.c_type(&return_ty)
                };
                let noreturn = if is_never {
                    "__attribute__((noreturn)) "
                } else {
                    ""
                };
                let params = self.param_list(&decl.params, false);
                let fn_attrs = c_function_attributes(decl);
                self.emit(format!(
                    "{fn_attrs}static inline {noreturn}{ret} {}({params});",
                    self.c_func(name)
                ));
            }
        }
        self.emit("");
    }

    /// Emit function prototypes for `visible` functions only (header).
    /// `main` is always included since it is the program entry point.
    fn emit_prototypes_visible(&mut self) {
        let order = self.function_order.clone();
        for name in &order {
            let Some(decl) = self.functions.get(name).copied() else {
                continue;
            };
            if name == "main" {
                self.emit_with_span("int main(void);", decl.span, "function");
                continue;
            }
            if decl.external || decl.visibility != Visibility::Visible {
                continue;
            }
            let return_ty = self.function_return_ty(name);
            let is_never = return_ty.is_never();
            let ret = if is_never {
                "void".to_string()
            } else {
                self.c_type(&return_ty)
            };
            let noreturn = if is_never {
                "__attribute__((noreturn)) "
            } else {
                ""
            };
            let params = self.param_list(&decl.params, false);
            let fn_attrs = c_function_attributes(decl);
            self.emit_with_span(
                format!("{fn_attrs}{noreturn}{ret} {}({params});", self.c_func(name)),
                decl.span,
                "function",
            );
        }
    }

    fn emit_functions(&mut self) {
        let order = self.function_order.clone();
        for name in &order {
            let local = self
                .defined
                .as_ref()
                .is_none_or(|defined| defined.contains(name));
            if local {
                self.emit_function(name);
            }
        }
    }

    fn emit_function(&mut self, name: &str) {
        let Some(decl) = self.functions.get(name).copied() else {
            return;
        };
        if decl.external {
            return;
        }

        self.scopes.clear();
        self.protect_saves.clear();
        self.loop_bases.clear();
        self.guard_cleanups.clear();
        self.guard_bases.clear();
        self.scopes.push(HashMap::new());
        self.current_function = name.to_string();

        for param in &decl.params {
            let ty = self.param_ty(param);
            let repr = match param.direction {
                Direction::In => Repr::Value,
                Direction::Out | Direction::Inout => Repr::Pointer,
            };
            self.declare_var(&param.name, ty, repr);
        }

        let return_ty = self.function_return_ty(name);
        let is_never = return_ty.is_never();
        let c_ret = if is_never {
            "void".to_string()
        } else {
            self.c_type(&return_ty)
        };
        let noreturn = if is_never {
            "__attribute__((noreturn)) "
        } else {
            ""
        };
        let mut ret = if name == "main" {
            "int".to_string()
        } else if decl.visibility == Visibility::Visible || self.defined.is_some() {
            format!("{noreturn}{c_ret}")
        } else {
            format!("{noreturn}static inline {c_ret}")
        };
        // `always_inline` alone is valid on an ordinary definition and keeps
        // external linkage, so `@inline` never adds the `inline` keyword (which
        // would drop the external definition in C11). `@noinline` removes the
        // default `static inline` on hidden flows so the hint is not cancelled.
        if crate::attributes::inline_kind(&decl.attributes)
            == crate::attributes::InlineKind::NoInline
        {
            ret = ret.replace("static inline ", "static ");
        }
        let fn_attrs = c_function_attributes(decl);
        let params = self.param_list(&decl.params, false);
        self.emit_with_span(
            format!("{fn_attrs}{ret} {}({params})", self.c_func(name)),
            decl.span,
            "function",
        );
        self.emit_open("");
        if name == "main" {
            self.emit("loi_init_streams();");
        }
        // A variadic slice may be unused in the body (only its count matters at
        // the call site). Mark it used so generated C stays warning-clean under
        // `-Wall -Wextra -Werror`.
        for param in &decl.params {
            if param.variadic {
                self.emit(format!("(void){};", self.c_local(&param.name)));
            }
        }
        self.emit_out_defaults(decl);
        self.gen_block(&decl.body);
        if name == "main" {
            if is_never {
                self.emit("__builtin_unreachable();");
            } else {
                self.emit("return 0;");
            }
        } else if is_never {
            self.emit("__builtin_unreachable();");
        }
        self.emit_close();
        self.emit("");

        self.scopes.clear();
        self.protect_saves.clear();
        self.loop_bases.clear();
        self.guard_cleanups.clear();
        self.guard_bases.clear();
    }

    /// Apply interface field defaults to `out` composite parameters.
    ///
    /// The reference program relies on `World.tick = 0` even though its
    /// `world_new` only writes some fields. Starting the destination from its
    /// defaults makes that behavior explicit.
    fn emit_out_defaults(&mut self, decl: &'a FunctionDecl) {
        for param in &decl.params {
            if param.variadic || param.direction != Direction::Out {
                continue;
            }
            let ty = self.resolve_type(&param.ty);
            let name = self.c_local(&param.name);
            match ty {
                Ty::Named(interface) => {
                    let literal = self.default_interface_literal(&interface);
                    self.emit(format!("*{name} = {literal};"));
                }
                Ty::Slice(_) => {
                    self.emit(format!("*{name} = (LoiSlice){{0}};"));
                }
                Ty::Array(_, _) => {
                    let array_c = self.c_type(&ty);
                    self.emit(format!("*{name} = ({array_c}){{0}};"));
                }
                _ => {}
            }
        }
    }

    // ------------------------------------------------------------------
    // Scopes and variable representation
    // ------------------------------------------------------------------

    fn declare_var(&mut self, name: &str, ty: Ty, repr: Repr) {
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), VarInfo { ty, repr });
        }
    }

    fn lookup_var(&self, name: &str) -> Option<&VarInfo> {
        self.scopes.iter().rev().find_map(|scope| scope.get(name))
    }

    fn global_ty(&self, name: &str) -> Option<Ty> {
        self.globals.get(name).map(|decl| {
            decl.ty
                .as_ref()
                .map(|ty| self.resolve_type(ty))
                .unwrap_or_else(|| self.ty_of(&decl.value).concretize())
        })
    }

    fn var_ref(&self, name: &str) -> String {
        let c_name = self.c_local(name);
        match self.lookup_var(name) {
            Some(info) if info.repr == Repr::Pointer => format!("(*{c_name})"),
            Some(_) => c_name,
            None => self.c_global(name),
        }
    }

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------

    fn gen_block(&mut self, block: &Block) {
        self.scopes.push(HashMap::new());
        self.emit_open("");
        for statement in &block.statements {
            self.gen_stmt(statement);
        }
        self.emit_close();
        self.scopes.pop();
    }

    fn gen_stmt(&mut self, statement: &Stmt) {
        match &statement.kind {
            StmtKind::Let {
                name, ty, value, ..
            } => {
                let declared = ty.as_ref().map(|ty| self.resolve_type(ty));
                let value_ty = value.as_ref().map(|value| self.ty_of(value));
                let resolved = match (declared, value_ty) {
                    (Some(declared), _) => declared,
                    (None, Some(value_ty)) => value_ty.concretize(),
                    (None, None) => Ty::Error,
                };
                let initializer = value
                    .as_ref()
                    .map(|value| self.gen_coerced_expr(value, &resolved));
                let c_type = self.c_type(&resolved);
                let c_name = self.c_local(name);
                match initializer {
                    Some(value) => self.emit(format!("{c_type} {c_name} = {value};")),
                    None => self.emit(format!("{c_type} {c_name};")),
                }
                self.declare_var(name, resolved, Repr::Value);
            }
            StmtKind::Assign { target, op, value } => {
                let target_ty = self.ty_of(target);
                // A slice's `len` is a writable field, but the raw store must
                // go through a runtime capacity check. Keep the base place so
                // the checked setter can receive its address.
                let slice_len_base = match &target.kind {
                    ExprKind::Member { base, field }
                        if field == "len" && matches!(self.ty_of(base), Ty::Slice(_)) =>
                    {
                        Some(base.as_ref())
                    }
                    _ => None,
                };
                let place_expr = slice_len_base.unwrap_or(target);
                let (target_steps, base_place) = self.gen_place(place_expr);
                let len_place = if slice_len_base.is_some() {
                    format!("{base_place}.len")
                } else {
                    base_place.clone()
                };
                for step in target_steps {
                    self.emit(format!("{step};"));
                }
                let (value_steps, value) = self.ordered_expr(value, Some(&target_ty), false);

                // A compound assignment reads its left operand. Snapshot that
                // value before an effectful right operand can change it.
                let mut lhs_expr = len_place.clone();
                if !matches!(op, AssignOp::Assign)
                    && !value_steps.is_empty()
                    && !matches!(target_ty, Ty::Void | Ty::Error)
                {
                    let lhs_temp = self.declare_temp(&target_ty, "lhs");
                    self.emit(format!("{lhs_temp} = {len_place};"));
                    lhs_expr = lhs_temp;
                }
                for step in value_steps {
                    self.emit(format!("{step};"));
                }

                if matches!(op, AssignOp::Assign) {
                    if slice_len_base.is_some() {
                        self.emit(format!(
                            "loi_set_len(&{base_place}, {value}, {}, {});",
                            statement.span.line, statement.span.column
                        ));
                    } else {
                        self.emit(format!("{len_place} = {value};"));
                    }
                } else {
                    let result_ty = target_ty.concretize();
                    let call = match op {
                        AssignOp::Add
                        | AssignOp::Sub
                        | AssignOp::Mul
                        | AssignOp::Div
                        | AssignOp::Mod => {
                            let (helper, operator) = match op {
                                AssignOp::Add => ("add", "+"),
                                AssignOp::Sub => ("sub", "-"),
                                AssignOp::Mul => ("mul", "*"),
                                AssignOp::Div => ("div", "/"),
                                AssignOp::Mod => ("rem", "%"),
                                _ => unreachable!(),
                            };
                            match integer_suffix(&result_ty) {
                                Some(suffix)
                                    if matches!(op, AssignOp::Div | AssignOp::Mod)
                                        || (is_signed_integer(&result_ty)
                                            && self.checked_arithmetic) =>
                                {
                                    format!(
                                        "loi_{helper}_{suffix}({lhs_expr}, {value}, {}, {})",
                                        statement.span.line, statement.span.column
                                    )
                                }
                                Some(_) => {
                                    let c_type = self.c_type(&result_ty);
                                    if is_signed_integer(&result_ty) {
                                        let unsigned_type = match &result_ty {
                                            Ty::I8 => "uint8_t",
                                            Ty::I16 => "uint16_t",
                                            Ty::I32 => "uint32_t",
                                            Ty::I64 => "uint64_t",
                                            _ => "uint64_t",
                                        };
                                        format!(
                                            "(({c_type})((({unsigned_type})({lhs_expr})) {operator} (({unsigned_type})({value}))))"
                                        )
                                    } else {
                                        format!("(({c_type})(({lhs_expr}) {operator} ({value})))")
                                    }
                                }
                                None => format!("({lhs_expr} {operator} {value})"),
                            }
                        }
                        AssignOp::Shl | AssignOp::Shr => {
                            let helper = if matches!(op, AssignOp::Shl) {
                                "shl"
                            } else {
                                "shr"
                            };
                            match integer_suffix(&result_ty) {
                                Some(suffix) => format!(
                                    "loi_{helper}_{suffix}({lhs_expr}, {value}, {}, {})",
                                    statement.span.line, statement.span.column
                                ),
                                None => format!("({lhs_expr} {helper} {value})"),
                            }
                        }
                        AssignOp::BitAnd | AssignOp::BitOr | AssignOp::BitXor => {
                            let operator = match op {
                                AssignOp::BitAnd => "&",
                                AssignOp::BitOr => "|",
                                AssignOp::BitXor => "^",
                                _ => unreachable!(),
                            };
                            let c_type = self.c_type(&result_ty);
                            format!("(({c_type})(({lhs_expr}) {operator} ({value})))")
                        }
                        AssignOp::Assign => unreachable!(),
                    };
                    if slice_len_base.is_some() {
                        self.emit(format!(
                            "loi_set_len(&{base_place}, {call}, {}, {});",
                            statement.span.line, statement.span.column
                        ));
                    } else {
                        self.emit(format!("{len_place} = {call};"));
                    }
                }
            }
            StmtKind::Expr(expr) => {
                if let ExprKind::Alloc {
                    target,
                    element_type,
                    count,
                } = &expr.kind
                {
                    self.gen_alloc(expr.span, target, element_type, count);
                } else {
                    let value = self.gen_expr(expr);
                    self.emit(format!("(void)({value});"));
                }
            }
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                let condition = self.gen_expr(condition);
                self.emit(format!("if ({condition})"));
                self.gen_block(then_block);
                if let Some(else_branch) = else_branch {
                    match else_branch {
                        ElseBranch::Block(block) => {
                            self.emit("else");
                            self.gen_block(block);
                        }
                        ElseBranch::If(inner) => {
                            // A nested `if` may declare sequencing temporaries
                            // for its condition, so it needs an `else` block.
                            self.emit("else {");
                            self.depth += 1;
                            self.gen_stmt(inner);
                            self.depth -= 1;
                            self.emit("}");
                        }
                    }
                }
            }
            StmtKind::While { condition, body } => {
                let condition = self.gen_expr(condition);
                self.emit(format!("while ({condition})"));
                self.loop_bases.push(self.protect_saves.len());
                self.guard_bases.push(self.guard_cleanups.len());
                self.gen_block(body);
                self.loop_bases.pop();
                self.guard_bases.pop();
            }
            StmtKind::ForRange {
                variable,
                start,
                end,
                body,
            } => {
                let start_ty = self.ty_of(start);
                let end_ty = self.ty_of(end);
                let loop_ty = types::common_numeric(&start_ty, &end_ty)
                    .filter(Ty::is_integer)
                    .map(|ty| ty.concretize())
                    .unwrap_or(Ty::I64);
                // `int64_t` covers every integer width except u64 values above
                // i64::MAX, which need an unsigned induction variable.
                let index_c = if loop_ty == Ty::U64 {
                    "uint64_t"
                } else {
                    "int64_t"
                };
                self.emit_open("");
                // Evaluate `start` before `end`. A pure start stays inline in
                // the loop header; only an effectful start needs a snapshot.
                let (start_steps, start_value) = self.ordered_expr(start, None, false);
                for step in start_steps {
                    self.emit(format!("{step};"));
                }
                let end = self.gen_expr(end);
                let end_temp = self.fresh("end");
                self.emit(format!("{index_c} {end_temp} = ({index_c})({end});"));

                let c_var = if variable.as_str() == "_" {
                    self.fresh("index")
                } else {
                    self.c_local(variable)
                };
                self.emit(format!(
                    "for ({index_c} {c_var} = ({index_c})({start_value}); {c_var} < {end_temp}; {c_var}++) {{"
                ));
                self.depth += 1;
                self.scopes.push(HashMap::new());
                if variable.as_str() != "_" {
                    self.declare_var(variable, loop_ty, Repr::Value);
                }
                self.loop_bases.push(self.protect_saves.len());
                self.guard_bases.push(self.guard_cleanups.len());
                for statement in &body.statements {
                    self.gen_stmt(statement);
                }
                self.loop_bases.pop();
                self.guard_bases.pop();
                self.scopes.pop();
                self.depth -= 1;
                self.emit("}");
                self.emit_close();
            }
            StmtKind::ForEach {
                index,
                direction,
                variable,
                iterable,
                body,
            } => {
                let iterable_ty = self.ty_of(iterable);
                let element_ty = match iterable_ty {
                    Ty::Slice(element) => *element,
                    _ => Ty::Error,
                };
                let iterable = self.gen_expr(iterable);
                let slice_temp = self.fresh("slice");
                let index_temp = match index {
                    Some(name) if name != "_" => self.c_local(name),
                    _ => self.fresh("index"),
                };
                let element_c = self.c_type(&element_ty);

                self.emit_open("");
                self.emit(format!("LoiSlice {slice_temp} = {iterable};"));
                self.emit(format!(
                    "for (uint64_t {index_temp} = 0; {index_temp} < {slice_temp}.len; {index_temp}++) {{"
                ));
                self.depth += 1;
                self.scopes.push(HashMap::new());
                if let Some(name) = index {
                    if name != "_" {
                        self.declare_var(name, Ty::U64, Repr::Value);
                    }
                }
                if variable.as_str() != "_" {
                    let c_var = self.c_local(variable);
                    if *direction == Direction::Inout {
                        self.emit(format!(
                            "{element_c}* {c_var} = &((({element_c}*){slice_temp}.data)[{index_temp}]);"
                        ));
                        self.declare_var(variable, element_ty, Repr::Pointer);
                    } else {
                        self.emit(format!(
                            "{element_c} {c_var} = (({element_c}*){slice_temp}.data)[{index_temp}];"
                        ));
                        self.declare_var(variable, element_ty, Repr::Value);
                    }
                }
                self.loop_bases.push(self.protect_saves.len());
                self.guard_bases.push(self.guard_cleanups.len());
                for statement in &body.statements {
                    self.gen_stmt(statement);
                }
                self.loop_bases.pop();
                self.guard_bases.pop();
                self.scopes.pop();
                self.depth -= 1;
                self.emit("}");
                self.emit_close();
            }
            StmtKind::Guard {
                name,
                ty,
                value,
                body,
            } => {
                let declared = ty.as_ref().map(|ty| self.resolve_type(ty));
                let value_ty = self.ty_of(value);
                let resolved = declared.unwrap_or_else(|| value_ty.concretize());
                let release = types::release_flow_name(&resolved).unwrap_or_default();
                let initializer = self.gen_coerced_expr(value, &resolved);
                let c_type = self.c_type(&resolved);
                let c_name = self.c_local(name);

                // A nested C block scopes the guard local exactly as the source
                // guard scopes its binding.
                self.scopes.push(HashMap::new());
                self.emit_open("");
                self.emit(format!("{c_type} {c_name} = {initializer};"));
                self.declare_var(name, resolved, Repr::Value);
                self.guard_cleanups.push(GuardCleanup {
                    name: name.clone(),
                    release,
                });
                for statement in &body.statements {
                    self.gen_stmt(statement);
                }
                let cleanup = self
                    .guard_cleanups
                    .pop()
                    .expect("a guard pushes one cleanup");
                self.emit(format!(
                    "{}(&({}));",
                    self.c_func(&cleanup.release),
                    self.c_local(&cleanup.name)
                ));
                self.emit_close();
                self.scopes.pop();
            }
            StmtKind::Protect(block) => {
                self.scopes.push(HashMap::new());
                self.emit_open("");
                let arena_save = self.fresh("arena");
                let cap_save = self.fresh("cap_save");
                self.emit(format!("size_t {arena_save} = loi_arena_top;"));
                self.emit(format!("size_t {cap_save} = loi_cap_count;"));
                self.protect_saves.push(ProtectSave {
                    arena: arena_save.clone(),
                    cap: cap_save.clone(),
                });
                for statement in &block.statements {
                    self.gen_stmt(statement);
                }
                self.protect_saves.pop();
                self.emit(format!("loi_arena_top = {arena_save};"));
                self.emit(format!("loi_cap_restore({cap_save});"));
                self.emit_close();
                self.scopes.pop();
            }
            StmtKind::Region(block) => {
                // Region-based memory: allocations are not restored at the
                // closing brace; they live until the enclosing function returns.
                self.scopes.push(HashMap::new());
                self.emit_open("");
                for statement in &block.statements {
                    self.gen_stmt(statement);
                }
                self.emit_close();
                self.scopes.pop();
            }
            StmtKind::Unsafe(block) => {
                self.scopes.push(HashMap::new());
                self.emit_open("");
                for statement in &block.statements {
                    self.gen_stmt(statement);
                }
                self.emit_close();
                self.scopes.pop();
            }
            StmtKind::Return(value) => {
                let expected = self.function_return_ty(&self.current_function);
                let value_ty = value.as_ref().map(|value| {
                    if matches!(expected, Ty::CStr) {
                        expected.clone()
                    } else {
                        self.ty_of(value)
                    }
                });
                let value = value
                    .as_ref()
                    .map(|value| self.gen_coerced_expr(value, &expected));
                match value {
                    Some(value) => {
                        let temp = self.fresh("ret");
                        let temp_ty = value_ty.unwrap_or(Ty::Error).concretize();
                        self.emit(format!("{} {temp} = {value};", self.c_type(&temp_ty)));
                        self.emit_guard_releases(0);
                        self.restore_protects(0);
                        self.emit(format!("return {temp};"));
                    }
                    None => {
                        self.emit_guard_releases(0);
                        self.restore_protects(0);
                        if self.current_function == "main" {
                            self.emit("return 0;");
                        } else {
                            self.emit("return;");
                        }
                    }
                }
            }
            StmtKind::Continue => {
                let base = self.loop_bases.last().copied().unwrap_or(0);
                let guard_base = self.guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(guard_base);
                self.restore_protects(base);
                self.emit("continue;");
            }
            StmtKind::Break => {
                let base = self.loop_bases.last().copied().unwrap_or(0);
                let guard_base = self.guard_bases.last().copied().unwrap_or(0);
                self.emit_guard_releases(guard_base);
                self.restore_protects(base);
                self.emit("break;");
            }
            StmtKind::Splice(_) => unreachable!("splice must be expanded before codegen"),
        }
    }

    fn gen_alloc(&mut self, span: Span, target: &Expr, element_type: &Type, count: &Expr) {
        let element_ty = self.resolve_type(element_type);
        let element_c = self.c_type(&element_ty);

        // Sequence the operands explicitly instead of relying on C's
        // unspecified evaluation order: capture the target address first, then
        // evaluate the count exactly once, then allocate and store.
        let (target_steps, target_place) = self.gen_place(target);
        for step in target_steps {
            self.emit(format!("{step};"));
        }
        let target_ty = self.ty_of(target).concretize();
        let target_c = self.c_type(&target_ty);
        let target_ptr = self.fresh("alloc_target");
        self.emit(format!("{target_c}* {target_ptr} = &({target_place});"));

        let count = self.gen_expr(count);
        let count_temp = self.fresh("alloc_count");
        self.emit(format!("size_t {count_temp} = (size_t)({count});"));

        self.emit(format!(
            "*{target_ptr} = loi_alloc_slice({count_temp}, sizeof({element_c}), {line}, {column});",
            target_ptr = target_ptr,
            count_temp = count_temp,
            element_c = element_c,
            line = span.line,
            column = span.column,
        ));
    }

    /// Emit implicit resource releases from `from` to the innermost guard.
    /// Guards unwind in LIFO order, before any `protect` arena is restored, so a
    /// release can still observe slices owned by the caller's region.
    fn emit_guard_releases(&mut self, from: usize) {
        let releases = self.guard_cleanups[from..]
            .iter()
            .rev()
            .map(|cleanup| (cleanup.name.clone(), cleanup.release.clone()))
            .collect::<Vec<_>>();
        for (name, release) in releases {
            self.emit(format!(
                "{}(&({}));",
                self.c_func(&release),
                self.c_local(&name)
            ));
        }
    }

    fn restore_protects(&mut self, from: usize) {
        let saves = self.protect_saves[from..]
            .iter()
            .rev()
            .cloned()
            .collect::<Vec<_>>();
        for save in saves {
            self.emit(format!("loi_arena_top = {};", save.arena));
            self.emit(format!("loi_cap_restore({});", save.cap));
        }
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------

    fn ty_of(&self, expr: &Expr) -> Ty {
        match &expr.kind {
            ExprKind::GenericType { .. } => Ty::Error,
            ExprKind::Int(_) => Ty::IntLiteral,
            ExprKind::Float(_) => Ty::FloatLiteral,
            ExprKind::Bool(_) => Ty::Bool,
            ExprKind::Char(_) => Ty::U8,
            ExprKind::String(_) => Ty::Slice(Box::new(Ty::U8)),
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                let element = element_type
                    .as_ref()
                    .map(|ty| self.resolve_type(ty))
                    .or_else(|| {
                        elements
                            .iter()
                            .map(|element| self.ty_of(element))
                            .reduce(|left, right| {
                                types::common_numeric(&left, &right)
                                    .filter(|ty| !ty.is_error())
                                    .or_else(|| (left == right).then_some(left))
                                    .unwrap_or(Ty::Error)
                            })
                            .map(|ty| ty.concretize())
                    })
                    .unwrap_or(Ty::Error);
                Ty::Slice(Box::new(element))
            }
            ExprKind::ArrayLiteral { element_type, kind } => {
                if let Some(Type::Array(array)) = element_type {
                    let element = self.resolve_type(&array.element);
                    let size = self.const_int(&array.size).unwrap_or(0) as u64;
                    return Ty::Array(Box::new(element), size);
                }
                let element = match kind {
                    ArrayLiteralKind::Repeated(value, _) => self.ty_of(value).concretize(),
                    ArrayLiteralKind::Explicit(elements) => elements
                        .iter()
                        .map(|e| self.ty_of(e))
                        .reduce(|left, right| {
                            types::common_numeric(&left, &right)
                                .filter(|ty| !ty.is_error())
                                .or_else(|| (left == right).then_some(left))
                                .unwrap_or(Ty::Error)
                        })
                        .map(|ty| ty.concretize())
                        .unwrap_or(Ty::Error),
                };
                let size = match kind {
                    ArrayLiteralKind::Repeated(_, size) => self.const_int(size).unwrap_or(0) as u64,
                    ArrayLiteralKind::Explicit(elements) => elements.len() as u64,
                };
                Ty::Array(Box::new(element), size)
            }
            ExprKind::Ident(name) => self
                .lookup_var(name)
                .map(|info| info.ty.clone())
                .or_else(|| self.global_ty(name))
                .unwrap_or(Ty::Error),
            ExprKind::InterfaceLiteral { name, .. } => Ty::Named(name.clone()),
            ExprKind::Unary { op, operand } => match op {
                UnaryOp::Neg => self.ty_of(operand),
                UnaryOp::Not => Ty::Bool,
                UnaryOp::BitNot => self.ty_of(operand),
            },
            ExprKind::Binary { op, left, right } => match op {
                BinaryOp::Is
                | BinaryOp::Or
                | BinaryOp::And
                | BinaryOp::Eq
                | BinaryOp::Neq
                | BinaryOp::Lt
                | BinaryOp::Lte
                | BinaryOp::Gt
                | BinaryOp::Gte => Ty::Bool,
                BinaryOp::Add => {
                    if let (Ty::Slice(a_elem), Ty::Slice(b_elem)) =
                        (&self.ty_of(left), &self.ty_of(right))
                        && **a_elem == **b_elem
                    {
                        return self.ty_of(left);
                    }
                    types::common_numeric(&self.ty_of(left), &self.ty_of(right))
                        .unwrap_or(Ty::Error)
                }
                BinaryOp::Mul => {
                    // Repetição de slices: [T] * n => [T] e n * [T] => [T].
                    if let (Ty::Slice(_), _) = (&self.ty_of(left), &self.ty_of(right)) {
                        return self.ty_of(left);
                    }
                    if let (_, Ty::Slice(_)) = (&self.ty_of(left), &self.ty_of(right)) {
                        return self.ty_of(right);
                    }
                    types::common_numeric(&self.ty_of(left), &self.ty_of(right))
                        .unwrap_or(Ty::Error)
                }
                BinaryOp::Sub | BinaryOp::Div | BinaryOp::Mod => {
                    types::common_numeric(&self.ty_of(left), &self.ty_of(right))
                        .unwrap_or(Ty::Error)
                }
                BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::BitAnd => {
                    types::common_numeric(&self.ty_of(left), &self.ty_of(right))
                        .unwrap_or(Ty::Error)
                }
                BinaryOp::Shl | BinaryOp::Shr => self.ty_of(left),
            },
            ExprKind::Cast { ty, .. } => self.resolve_type(ty),
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => match &callee.kind {
                // Raw-pointer intrinsics are generic over their operand.
                ExprKind::Ident(name) if name == "addr_of" => args
                    .first()
                    .map(|arg| Ty::Ptr(Box::new(self.ty_of(&arg.value).concretize())))
                    .unwrap_or(Ty::Error),
                ExprKind::Ident(name) if name == "deref" => args
                    .first()
                    .map(|arg| match self.ty_of(&arg.value) {
                        Ty::Ptr(inner) => *inner,
                        _ => Ty::Error,
                    })
                    .unwrap_or(Ty::Error),
                ExprKind::Ident(name) if name == "ptr_offset" => args
                    .first()
                    .map(|arg| self.ty_of(&arg.value))
                    .unwrap_or(Ty::Error),
                ExprKind::Ident(name) if name == "ptr_is_null" => Ty::Bool,
                ExprKind::Ident(name) if name == "ptr_null" => type_args
                    .first()
                    .map(|ty| Ty::Ptr(Box::new(self.resolve_type(ty))))
                    .unwrap_or(Ty::Error),
                ExprKind::Ident(name) if name == "zeroed" => type_args
                    .first()
                    .map(|ty| self.resolve_type(ty))
                    .unwrap_or(Ty::Error),
                // The view intrinsic has no fixed signature: its element type
                // comes from the source slice.
                ExprKind::Ident(name) if name == "view" => args
                    .first()
                    .map(|arg| match self.ty_of(&arg.value) {
                        Ty::Slice(element) => Ty::Slice(element),
                        _ => Ty::Error,
                    })
                    .unwrap_or(Ty::Error),
                // The callback signature comes from the target flow rather than
                // from a fixed intrinsic signature.
                ExprKind::Ident(name) if name == "callback" => args
                    .first()
                    .and_then(|arg| match &arg.value.kind {
                        ExprKind::Ident(flow) => self.functions.get(flow).copied(),
                        _ => None,
                    })
                    .map(|decl| {
                        Ty::Callback(CallbackSig {
                            params: decl
                                .params
                                .iter()
                                .map(|param| self.resolve_type(&param.ty))
                                .collect(),
                            result: Box::new(
                                decl.return_type
                                    .as_ref()
                                    .map(|ty| self.resolve_type(ty))
                                    .unwrap_or(Ty::Void),
                            ),
                        })
                    })
                    .unwrap_or(Ty::Error),
                ExprKind::Ident(name) => self.function_return_ty(name),
                ExprKind::Member { base, field } => {
                    if let ExprKind::Ident(choice) = &base.kind
                        && self.choices.contains_key(choice)
                    {
                        self.choice_variant_ty(choice, field)
                            .map(|_| Ty::Choice(choice.clone()))
                            .unwrap_or(Ty::Error)
                    } else {
                        Ty::Error
                    }
                }
                _ => Ty::Error,
            },
            ExprKind::Alloc { .. } => Ty::Void,
            ExprKind::Move(value) | ExprKind::Copy(value) => self.ty_of(value),
            ExprKind::Member { base, field } => match &base.kind {
                ExprKind::Ident(name) if self.marks.contains_key(name) => Ty::Mark(name.clone()),
                _ => match self.ty_of(base) {
                    Ty::Named(interface) => self.field_ty(&interface, field).unwrap_or(Ty::Error),
                    Ty::Choice(choice) => {
                        self.choice_variant_ty(&choice, field).unwrap_or(Ty::Error)
                    }
                    Ty::Slice(_) | Ty::Array(_, _) if field == "len" => Ty::U64,
                    _ => Ty::Error,
                },
            },
            ExprKind::Index { base, .. } => match self.ty_of(base) {
                Ty::Slice(element) | Ty::Array(element, _) => *element,
                _ => Ty::Error,
            },
            ExprKind::Comptime(inner) => self.ty_of(inner),
            ExprKind::Quote(_) => Ty::Code,
            ExprKind::Unquote(_) => Ty::Error,
        }
    }

    fn gen_expr(&mut self, expr: &Expr) -> String {
        match &expr.kind {
            ExprKind::GenericType { .. } => String::new(),
            ExprKind::Int(value) => c_int_literal(value),
            ExprKind::Float(value) => c_float_literal(value),
            ExprKind::Bool(value) => value.to_string(),
            ExprKind::Char(value) => value.to_string(),
            ExprKind::String(text) => {
                let index = self.string_index(text);
                format!("(LoiSlice){{ (void*)loi_str_{index}, {} }}", text.len())
            }
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                let element_ty = match self.ty_of(expr) {
                    Ty::Slice(element) => *element,
                    _ => element_type
                        .as_ref()
                        .map(|ty| self.resolve_type(ty))
                        .unwrap_or(Ty::Error),
                };
                if elements.is_empty() {
                    "(LoiSlice){ NULL, 0 }".to_string()
                } else {
                    let element_c = self.c_type(&element_ty);
                    let items = elements
                        .iter()
                        .map(|element| (element, Some(&element_ty)))
                        .collect();
                    let (steps, values) = self.order_values(items);
                    let code = format!(
                        "(LoiSlice){{ (void*)({element_c}[]){{ {} }}, {} }}",
                        values.join(", "),
                        elements.len()
                    );
                    Self::with_order(steps, code)
                }
            }
            ExprKind::ArrayLiteral {
                element_type: _,
                kind,
            } => {
                let ty = self.ty_of(expr);
                let Ty::Array(element_ty, size) = ty else {
                    return "/* array literal */".to_string();
                };
                let array_c = self.c_type(&Ty::Array(element_ty.clone(), size));

                match kind {
                    ArrayLiteralKind::Repeated(value, _) => {
                        // `order_values` evaluates a side-effecting initializer
                        // once into a temporary, so repeating the resulting
                        // expression initializes every element with the same
                        // value without running the expression N times.
                        let (steps, values) = self.order_values(vec![(value, Some(&element_ty))]);
                        let value = &values[0];
                        let repeated = std::iter::repeat_n(value.as_str(), size as usize)
                            .collect::<Vec<_>>()
                            .join(", ");
                        let code = format!("(({array_c}){{ {{ {repeated} }} }})");
                        Self::with_order(steps, code)
                    }
                    ArrayLiteralKind::Explicit(elements) => {
                        if elements.is_empty() {
                            format!("(({array_c}){{ {{ 0 }} }})")
                        } else {
                            let items = elements
                                .iter()
                                .map(|element| (element, Some(&*element_ty)))
                                .collect();
                            let (steps, values) = self.order_values(items);
                            let code = format!("(({array_c}){{ {{ {} }} }})", values.join(", "));
                            Self::with_order(steps, code)
                        }
                    }
                }
            }
            ExprKind::Ident(name) => self.var_ref(name),
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                self.interface_literal_code(name, fields)
            }
            ExprKind::Unary { op, operand } => {
                let operand_ty = self.ty_of(operand).concretize();
                let (steps, values) = self.order_values(vec![(operand, None)]);
                let operand = &values[0];
                let code = match op {
                    UnaryOp::Neg => {
                        if let Some(suffix) = integer_suffix(&operand_ty) {
                            if is_signed_integer(&operand_ty) && self.checked_arithmetic {
                                format!(
                                    "loi_neg_{suffix}({operand}, {}, {})",
                                    expr.span.line, expr.span.column
                                )
                            } else {
                                let c_type = self.c_type(&operand_ty);
                                if is_signed_integer(&operand_ty) {
                                    let unsigned_type = match &operand_ty {
                                        Ty::I8 => "uint8_t",
                                        Ty::I16 => "uint16_t",
                                        Ty::I32 => "uint32_t",
                                        Ty::I64 => "uint64_t",
                                        _ => "uint64_t",
                                    };
                                    format!(
                                        "(({c_type})((({unsigned_type})0) - (({unsigned_type})({operand}))))"
                                    )
                                } else {
                                    format!("(({c_type})(-({c_type})({operand})))")
                                }
                            }
                        } else {
                            format!("(-{operand})")
                        }
                    }
                    UnaryOp::Not => format!("(!{operand})"),
                    UnaryOp::BitNot => {
                        let c_type = self.c_type(&operand_ty);
                        format!("(({c_type})(~({operand})))")
                    }
                };
                Self::with_order(steps, code)
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Is {
                    return self.gen_is_expr(left, right);
                }
                // C's `&&` and `||` already sequence their left operand and
                // short-circuit the right one. Their children are generated as
                // expressions with internal comma steps, so no RHS work is
                // hoisted out of the conditional.
                if matches!(op, BinaryOp::And | BinaryOp::Or) {
                    let left = self.gen_expr(left);
                    let right = self.gen_expr(right);
                    let operator = if *op == BinaryOp::And { "&&" } else { "||" };
                    return format!("({left} {operator} {right})");
                }
                let left_ty = self.ty_of(left);
                let right_ty = self.ty_of(right);
                let (steps, values) = self.order_values(vec![(left, None), (right, None)]);
                let left = &values[0];
                let right = &values[1];
                let is_eq = matches!(op, BinaryOp::Eq | BinaryOp::Neq);
                let is_ord = matches!(
                    op,
                    BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte
                );
                let byte_slice_eq =
                    is_eq && matches!(&left_ty, Ty::Slice(element) if **element == Ty::U8);
                let concat_code = if *op == BinaryOp::Add
                    && matches!(&left_ty, Ty::Slice(_))
                    && matches!(&right_ty, Ty::Slice(_))
                {
                    if let (Ty::Slice(a_elem), Ty::Slice(b_elem)) = (&left_ty, &right_ty) {
                        if **a_elem == **b_elem {
                            let element_c = self.c_type(a_elem);
                            Some(format!(
                                "loi_slice_concat({left}, {right}, sizeof({element_c}), {}, {})",
                                expr.span.line, expr.span.column
                            ))
                        } else {
                            None
                        }
                    } else {
                        None
                    }
                } else {
                    None
                };
                let helper = if is_eq && !byte_slice_eq && !self.native_eq(&left_ty) {
                    Some((false, left_ty.clone()))
                } else if is_ord && !self.native_ord(&left_ty) {
                    Some((true, left_ty.clone()))
                } else {
                    None
                };
                let code = if let Some(code) = concat_code {
                    code
                } else if let Some((ord, ty)) = helper {
                    let call = self.cmp_expr(&ty, ord, left, right);
                    if is_eq && *op == BinaryOp::Neq {
                        format!("(!{call})")
                    } else if is_ord {
                        let operator = match op {
                            BinaryOp::Lt => "<",
                            BinaryOp::Lte => "<=",
                            BinaryOp::Gt => ">",
                            BinaryOp::Gte => ">=",
                            _ => unreachable!(),
                        };
                        format!("({call} {operator} 0)")
                    } else {
                        call
                    }
                } else if byte_slice_eq {
                    let call = format!("loi_slice_eq({left}, {right})");
                    if *op == BinaryOp::Eq {
                        call
                    } else {
                        format!("(!{call})")
                    }
                } else {
                    // C's `%` is integer-only; float remainder uses `fmod`.
                    if *op == BinaryOp::Mod
                        && (matches!(left_ty, Ty::F32 | Ty::F64)
                            || matches!(right_ty, Ty::F32 | Ty::F64))
                    {
                        let result_ty = types::common_numeric(&left_ty, &right_ty)
                            .unwrap_or(Ty::Error)
                            .concretize();
                        let c_type = self.c_type(&result_ty);
                        format!("(({c_type})fmod({left}, {right}))")
                    } else {
                        let operator = match op {
                            BinaryOp::Is => "==",
                            BinaryOp::Eq => "==",
                            BinaryOp::Neq => "!=",
                            BinaryOp::Lt => "<",
                            BinaryOp::Lte => "<=",
                            BinaryOp::Gt => ">",
                            BinaryOp::Gte => ">=",
                            BinaryOp::Add => "+",
                            BinaryOp::Sub => "-",
                            BinaryOp::Mul => "*",
                            BinaryOp::Div => "/",
                            BinaryOp::Mod => "%",
                            BinaryOp::BitOr => "|",
                            BinaryOp::BitXor => "^",
                            BinaryOp::BitAnd => "&",
                            BinaryOp::Shl => "<<",
                            BinaryOp::Shr => ">>",
                            BinaryOp::And | BinaryOp::Or => unreachable!(),
                        };
                        let result_ty = if matches!(op, BinaryOp::Shl | BinaryOp::Shr)
                            || (*op == BinaryOp::Add
                                && matches!(&left_ty, Ty::Slice(_))
                                && matches!(&right_ty, Ty::Slice(_)))
                        {
                            left_ty.concretize()
                        } else {
                            types::common_numeric(&left_ty, &right_ty)
                                .unwrap_or(Ty::Error)
                                .concretize()
                        };
                        if matches!(op, BinaryOp::Shl | BinaryOp::Shr)
                            && let Some(suffix) = integer_suffix(&result_ty)
                        {
                            let helper = if *op == BinaryOp::Shl { "shl" } else { "shr" };
                            format!(
                                "loi_{helper}_{suffix}({left}, {right}, {}, {})",
                                expr.span.line, expr.span.column
                            )
                        } else {
                            let helper = match op {
                                BinaryOp::Add => Some("add"),
                                BinaryOp::Sub => Some("sub"),
                                BinaryOp::Mul => Some("mul"),
                                BinaryOp::Div => Some("div"),
                                BinaryOp::Mod => Some("rem"),
                                _ => None,
                            };
                            if let Some(helper) = helper
                                && let Some(suffix) = integer_suffix(&result_ty)
                            {
                                let checked = matches!(op, BinaryOp::Div | BinaryOp::Mod)
                                    || (is_signed_integer(&result_ty) && self.checked_arithmetic);
                                if checked {
                                    format!(
                                        "loi_{helper}_{suffix}({left}, {right}, {}, {})",
                                        expr.span.line, expr.span.column
                                    )
                                } else {
                                    let c_type = self.c_type(&result_ty);
                                    if is_signed_integer(&result_ty) {
                                        let unsigned_type = match &result_ty {
                                            Ty::I8 => "uint8_t",
                                            Ty::I16 => "uint16_t",
                                            Ty::I32 => "uint32_t",
                                            Ty::I64 => "uint64_t",
                                            _ => "uint64_t",
                                        };
                                        format!(
                                            "(({c_type})((({unsigned_type})({left})) {operator} (({unsigned_type})({right}))))"
                                        )
                                    } else {
                                        format!("(({c_type})(({left}) {operator} ({right})))")
                                    }
                                }
                            } else if *op == BinaryOp::Mul
                                && (matches!(&left_ty, Ty::Slice(_))
                                    || matches!(&right_ty, Ty::Slice(_)))
                            {
                                // Repetição de slices: [T] * n => [T] ou n * [T] => [T].
                                let (slice_val, count_val, elem_ty) =
                                    if let Ty::Slice(elem) = &left_ty {
                                        (&values[0], &values[1], elem.clone())
                                    } else {
                                        (&values[1], &values[0], {
                                            if let Ty::Slice(elem) = &right_ty {
                                                elem.clone()
                                            } else {
                                                unreachable!()
                                            }
                                        })
                                    };
                                let element_c = self.c_type(&elem_ty);
                                let code = format!(
                                    "loi_slice_repeat({slice_val}, {count_val}, sizeof({element_c}), {}, {})",
                                    expr.span.line, expr.span.column
                                );
                                Self::with_order(steps.clone(), code)
                            } else if matches!(
                                op,
                                BinaryOp::BitOr | BinaryOp::BitXor | BinaryOp::BitAnd
                            ) {
                                let c_type = self.c_type(&result_ty);
                                format!("(({c_type})(({left}) {operator} ({right})))")
                            } else {
                                format!("({left} {operator} {right})")
                            }
                        }
                    }
                };
                Self::with_order(steps, code)
            }
            ExprKind::Cast { expr: inner, ty } => {
                let (steps, values) = self.order_values(vec![(inner, None)]);
                let source_ty = self.ty_of(inner).concretize();
                let target_ty = self.resolve_type(ty).concretize();
                // cstr <-> [u8] conversions need runtime helpers; plain numeric
                // casts use a C cast.
                if source_ty.is_cstr() && target_ty.is_slice_of_u8() {
                    let code = format!("loi_cstr_to_slice({})", values[0]);
                    return Self::with_order(steps, code);
                }
                if source_ty.is_slice_of_u8() && target_ty.is_cstr() {
                    let code = format!(
                        "loi_slice_to_cstr({}, {}, {})",
                        values[0], expr.span.line, expr.span.column
                    );
                    return Self::with_order(steps, code);
                }
                // opaque <-> numeric casts need uintptr_t to avoid C warnings
                // on pointer-integer conversions.
                if source_ty.is_opaque() && target_ty.is_numeric() {
                    let code = format!("((uintptr_t){})", values[0]);
                    return Self::with_order(steps, code);
                }
                if source_ty.is_numeric() && target_ty.is_opaque() {
                    let code = format!("((void*)(uintptr_t){})", values[0]);
                    return Self::with_order(steps, code);
                }
                // bool <-> numeric: C converts _Bool to/from integer directly,
                // but numeric->bool needs an explicit != 0 comparison.
                if source_ty.is_bool() && target_ty.is_numeric() {
                    let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
                    return Self::with_order(steps, code);
                }
                if source_ty.is_numeric() && target_ty.is_bool() {
                    let code = format!("(({}) != 0)", values[0]);
                    return Self::with_order(steps, code);
                }
                // mark <-> numeric: marks are i32 in the C ABI, so a direct cast
                // suffices.
                if source_ty.is_mark() && target_ty.is_numeric() {
                    let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
                    return Self::with_order(steps, code);
                }
                if source_ty.is_numeric() && target_ty.is_mark() {
                    let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
                    return Self::with_order(steps, code);
                }
                // choice -> numeric: extract the tag field.
                if source_ty.is_choice() && target_ty.is_numeric() {
                    let code = format!("(({})({}).loi_f_tag)", self.c_type(&target_ty), values[0]);
                    return Self::with_order(steps, code);
                }
                // Raw pointers interconvert with integers and the other
                // address-like handles through uintptr_t.
                if source_ty.is_ptr() && target_ty.is_numeric() {
                    let code = format!("((uintptr_t){})", values[0]);
                    return Self::with_order(steps, code);
                }
                if source_ty.is_numeric() && target_ty.is_ptr() {
                    let code = format!("(({})(uintptr_t){})", self.c_type(&target_ty), values[0]);
                    return Self::with_order(steps, code);
                }
                if (source_ty.is_opaque() || source_ty.is_cstr() || source_ty.is_ptr())
                    && target_ty.is_ptr()
                {
                    let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
                    return Self::with_order(steps, code);
                }
                if source_ty.is_ptr() && (target_ty.is_opaque() || target_ty.is_cstr()) {
                    let code = format!("(({}){})", self.c_type(&target_ty), values[0]);
                    return Self::with_order(steps, code);
                }
                let c_type = self.c_type(&target_ty);
                let code = format!("(({c_type}){})", values[0]);
                Self::with_order(steps, code)
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => self.gen_call(callee, type_args, args),
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                let element_c = self.c_type(&self.resolve_type(element_type));
                let (mut steps, target_place) = self.gen_place(target);
                let target_ty = self.ty_of(target).concretize();
                let c_type = self.c_type(&target_ty);
                let target_ptr = self.declare_temp_typed(&format!("{c_type}*"), "alloc_target");
                steps.push(format!("{target_ptr} = &({target_place})"));
                let (count_steps, count_value) = self.ordered_expr(count, None, false);
                steps.extend(count_steps);
                let code = format!(
                    "(*{target_ptr} = loi_alloc_slice((size_t)({count_value}), sizeof({element_c}), {}, {}))",
                    expr.span.line, expr.span.column
                );
                Self::with_order(steps, code)
            }
            ExprKind::Move(value) => self.gen_expr(value),
            ExprKind::Copy(value) => {
                let ty = self.ty_of(value).concretize();
                if self.ty_contains_slice(&ty) {
                    self.ensure_clone_helper(&ty);
                    let helper = self.clone_helper_name(&ty);
                    let (steps, values) = self.order_values(vec![(value, None)]);
                    let code = format!(
                        "{helper}({}, {}, {})",
                        values[0], expr.span.line, expr.span.column
                    );
                    Self::with_order(steps, code)
                } else {
                    self.gen_expr(value)
                }
            }
            ExprKind::Member { base, field } => {
                if let ExprKind::Ident(name) = &base.kind
                    && self.marks.contains_key(name)
                {
                    return self.c_mark_variant(name, field);
                }
                let base_ty = self.ty_of(base);
                if field == "len" && matches!(base_ty, Ty::Slice(_)) {
                    let (steps, values) = self.order_values(vec![(base, None)]);
                    let code = format!("((uint64_t)({}).len)", values[0]);
                    return Self::with_order(steps, code);
                }
                if field == "len"
                    && let Ty::Array(_, size) = base_ty
                {
                    return format!("((uint64_t){size})");
                }
                if let Ty::Choice(choice) = base_ty {
                    let (steps, values) = self.order_values(vec![(base, None)]);
                    let helper = self.c_choice_getter(&choice, field);
                    let code = format!(
                        "{helper}({}, {}, {})",
                        values[0], expr.span.line, expr.span.column
                    );
                    return Self::with_order(steps, code);
                }
                let (steps, values) = self.order_values(vec![(base, None)]);
                let code = format!("({}).{}", values[0], self.c_field(field));
                Self::with_order(steps, code)
            }
            ExprKind::Index { base, index } => {
                let base_ty = self.ty_of(base);
                let (element_ty, array_length) = match &base_ty {
                    Ty::Slice(element) => ((**element).clone(), None),
                    Ty::Array(element, size) => ((**element).clone(), Some(*size)),
                    _ => (Ty::Error, None),
                };
                let element_c = self.c_type(&element_ty);
                let (mut steps, values) = self.order_values(vec![(base, None), (index, None)]);
                let base_value = values[0].clone();
                let index_value = &values[1];
                let code = match array_length {
                    Some(length) => {
                        let base_address = if self.is_place(base) {
                            format!("&({base_value})")
                        } else {
                            let temp = self.declare_temp(&base_ty, "array");
                            steps.push(format!("{temp} = {base_value}"));
                            format!("&({temp})")
                        };
                        format!(
                            "(*({element_c}*)loi_array_index((const void*)({base_address}), (size_t)({index_value}), {length}, sizeof({element_c}), {}, {}))",
                            expr.span.line, expr.span.column
                        )
                    }
                    None => format!(
                        "(*({element_c}*)loi_index(({base_value}), (size_t)({index_value}), sizeof({element_c}), {}, {}))",
                        expr.span.line, expr.span.column
                    ),
                };
                Self::with_order(steps, code)
            }
            ExprKind::Comptime(inner) => match self.const_expr_value(inner) {
                Some(value) => self.const_value_code(&value),
                None => self.gen_expr(inner),
            },
            ExprKind::Quote(_) | ExprKind::Unquote(_) => {
                unreachable!("quote/unquote must be expanded before codegen")
            }
        }
    }

    /// `value is Name.Variant` compares the choice tag with the variant index.
    fn gen_is_expr(&mut self, left: &Expr, right: &Expr) -> String {
        let ExprKind::Member { base, field } = &right.kind else {
            return "0".to_string();
        };
        let ExprKind::Ident(choice) = &base.kind else {
            return "0".to_string();
        };
        let Some(index) = self.choice_variant_index(choice, field) else {
            return "0".to_string();
        };
        let (steps, left_code) = self.ordered_expr(left, None, false);
        let code = format!("(({left_code}).loi_f_tag == {index}u)");
        Self::with_order(steps, code)
    }

    /// Evaluate an expression at compile time against the program's globals.
    fn const_expr_value(&self, expr: &Expr) -> Option<ConstValue> {
        let mut evaluator = crate::const_eval::ConstEvaluator::new(self.program);
        for item in &self.program.items {
            if let Item::Global(decl) = item {
                let _ = evaluator.eval_global(decl);
            }
        }
        evaluator.eval_expr(expr, None).ok()
    }

    /// Generate an expression in a context expecting `expected`. The only
    /// coercion is a string literal becoming a NUL-terminated `cstr`.
    fn gen_coerced_expr(&mut self, expr: &Expr, expected: &Ty) -> String {
        self.gen_value(expr, Some(expected))
    }

    fn gen_call(&mut self, callee: &Expr, type_args: &[Type], args: &[CallArg]) -> String {
        // `Name.Variant(value)` is a constructor, not a flow call.
        if let ExprKind::Member { base, field } = &callee.kind
            && let ExprKind::Ident(choice) = &base.kind
            && self.choices.contains_key(choice)
        {
            return self.choice_constructor_code(choice, field, args);
        }

        let ExprKind::Ident(name) = &callee.kind else {
            return "/* unsupported call target */ 0".to_string();
        };

        // Intrinsics map directly to C library calls instead of user functions.
        if !self.functions.contains_key(name)
            && let Some(c_code) = self.gen_intrinsic_call(name, type_args, args, callee.span)
        {
            return c_code;
        }

        let decl = self.functions.get(name).copied();
        let is_extern = decl.map(|d| d.external).unwrap_or(false);
        let params = decl
            .map(|decl| {
                decl.params
                    .iter()
                    .map(|param| {
                        (
                            param.direction,
                            self.param_ty(param),
                            param.c_pass.as_deref(),
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();

        // Trailing arguments are packed into the slice the callee sees. The
        // count is therefore the slice length; no C varargs ABI is involved.
        if let Some(decl) = decl
            && let Some(index) = decl.params.iter().position(|param| param.variadic)
        {
            let snapshot = args.iter().any(|arg| self.expr_has_side_effect(&arg.value));
            let (mut steps, mut lowered) = self.order_call_args_with_snapshot(
                &args[..index.min(args.len())],
                &params,
                snapshot,
                is_extern,
            );
            let element_ty = self.resolve_type(&decl.params[index].ty).concretize();
            let mut varargs = Vec::new();
            for arg in args.iter().skip(index) {
                let (mut arg_steps, value) =
                    self.ordered_expr(&arg.value, Some(&element_ty), snapshot);
                steps.append(&mut arg_steps);
                varargs.push(value);
            }
            let slice = if varargs.is_empty() {
                "(LoiSlice){ NULL, 0 }".to_string()
            } else {
                format!(
                    "(LoiSlice){{ (void*)({}[]){{ {} }}, {} }}",
                    self.c_type(&element_ty),
                    varargs.join(", "),
                    varargs.len()
                )
            };
            lowered.push(slice);
            let call = format!("{}({})", self.c_func(name), lowered.join(", "));
            return Self::with_order(steps, call);
        }

        let (steps, lowered) = self.order_call_args(args, &params, is_extern);
        let call = format!("{}({})", self.c_func(name), lowered.join(", "));
        Self::with_order(steps, call)
    }

    /// Emit `Name.Variant(value)` as a tagged C compound literal.
    fn choice_constructor_code(&mut self, choice: &str, variant: &str, args: &[CallArg]) -> String {
        let Some(index) = self.choice_variant_index(choice, variant) else {
            return "/* unknown choice variant */ 0".to_string();
        };
        let Some(expected) = self.choice_variant_ty(choice, variant) else {
            return "/* unknown choice variant */ 0".to_string();
        };
        let Some(arg) = args.first() else {
            return "/* missing choice payload */ 0".to_string();
        };
        let value = self.gen_coerced_expr(&arg.value, &expected);
        let payload_c = self.c_type(&expected);
        let choice_c = self.c_interface(choice);
        let payload_field = self.c_choice_payload(variant);
        format!("(({choice_c}){{ {index}u, {{ .{payload_field} = ({payload_c})({value}) }} }})")
    }

    /// Generate C for a built-in intrinsic call. Returns `None` for user
    /// functions. Intrinsics are defined in the checker's `collect_names`;
    //  their C mappings are temporary pending resolution of spec question 9.
    fn gen_intrinsic_call(
        &mut self,
        name: &str,
        type_args: &[Type],
        args: &[CallArg],
        _span: Span,
    ) -> Option<String> {
        match name {
            "addr_of" => {
                let arg = args.first()?;
                let (steps, place) = self.gen_place(&arg.value);
                Some(Self::with_order(steps, format!("(&({place}))")))
            }
            "ptr_of" | "slice_ptr" => {
                // `ptr_of(xs)` / `slice_ptr(xs)` returns a raw pointer to the
                // underlying buffer of a slice: `(T *)xs.data`.
                let arg = args.first()?;
                let ty = self.ty_of(&arg.value).concretize();
                let Ty::Slice(element) = ty else {
                    return None;
                };
                let element_c = self.c_type(&element);
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                Some(Self::with_order(
                    steps,
                    format!("(({element_c} *)({value}).data)"),
                ))
            }
            "deref" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                Some(Self::with_order(steps, format!("(*({value}))")))
            }
            "ptr_offset" => {
                args.get(1)?;
                let items = args.iter().take(2).map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                Some(Self::with_order(
                    steps,
                    format!("(({}) + ({}))", values[0], values[1]),
                ))
            }
            "ptr_is_null" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                Some(Self::with_order(steps, format!("(({value}) == NULL)")))
            }
            "ptr_null" => {
                let inner = type_args.first().map(|ty| self.resolve_type(ty))?;
                let pointer = self.c_type(&inner);
                Some(format!("(({pointer}*)0)"))
            }
            "zeroed" => {
                let ty = type_args.first().map(|ty| self.resolve_type(ty))?;
                let c_ty = self.c_type(&ty);
                // A C compound literal zeroes scalars, pointers and aggregates
                // alike, matching the LLVM `zeroinitializer` used for
                // uninitialized typed bindings.
                Some(format!("({c_ty}){{0}}"))
            }
            "assert_eq" => {
                if args.len() != 2 {
                    return None;
                }
                let left = &args[0].value;
                let right = &args[1].value;
                let neq = Expr {
                    kind: ExprKind::Binary {
                        op: BinaryOp::Neq,
                        left: Box::new(left.clone()),
                        right: Box::new(right.clone()),
                    },
                    span: _span,
                };
                let cmp = self.gen_expr(&neq);
                Some(format!(
                    "({cmp} ? (printf(\"assertion failed: not equal\\n\"), 1) : 0)"
                ))
            }
            "print" | "eprint" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                // Declare the temporary without evaluating the argument. The
                // assignment is a comma step in the returned expression, so a
                // short-circuited operand never runs it.
                let slice_ty = self.ty_of(&arg.value);
                let slice_c = self.c_type(&slice_ty);
                let temp = self.declare_temp_typed(&slice_c, "print_arg");
                let mut steps = steps;
                steps.push(format!("{temp} = {value}"));
                let stream = if name == "print" { "stdout" } else { "stderr" };
                Some(Self::with_order(
                    steps,
                    format!("fwrite({temp}.data, 1, {temp}.len, {stream})"),
                ))
            }
            "len" => {
                let arg = args.first()?;
                if let Ty::Array(_, size) = self.ty_of(&arg.value) {
                    return Some(format!("((uint64_t){size})"));
                }
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                let slice_ty = self.ty_of(&arg.value);
                let slice_c = self.c_type(&slice_ty);
                let temp = self.declare_temp_typed(&slice_c, "len_arg");
                let mut steps = steps;
                steps.push(format!("{temp} = {value}"));
                Some(Self::with_order(steps, format!("((uint64_t){temp}.len)")))
            }
            "callback" => {
                let arg = args.first()?;
                let ExprKind::Ident(flow) = &arg.value.kind else {
                    return None;
                };
                // The flow's C symbol already has the callback signature, so it
                // is passed directly instead of generating a thunk.
                Some(self.c_func(flow))
            }
            "view" => {
                args.get(2)?;
                let element = match self.ty_of(&args[0].value) {
                    Ty::Slice(element) => element.concretize(),
                    _ => Ty::U8,
                };
                let items = args.iter().map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                let element_c = self.c_type(&element);
                let call = format!(
                    "loi_view({}, (uint64_t)({}), (uint64_t)({}), sizeof({}), {}, {})",
                    values[0], values[1], values[2], element_c, _span.line, _span.column
                );
                Some(Self::with_order(steps, call))
            }
            "panic" => {
                let arg = args.first()?;
                let (steps, value) = self.ordered_expr(&arg.value, None, false);
                let slice_ty = self.ty_of(&arg.value);
                let slice_c = self.c_type(&slice_ty);
                let temp = self.declare_temp_typed(&slice_c, "panic_arg");
                let mut steps = steps;
                steps.push(format!("{temp} = {value}"));
                Some(Self::with_order(
                    steps,
                    format!(
                        "loi_panic({temp}.data, {temp}.len, {}, {})",
                        _span.line, _span.column
                    ),
                ))
            }
            "sqrt" | "floor" | "ceil" | "fabs" => {
                let arg = args.first()?;
                let value = self.gen_expr(&arg.value);
                Some(format!("{name}({value})"))
            }
            "pow" | "fmod" => {
                args.get(1)?;
                let items = args.iter().take(2).map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                let call = format!("{name}({}, {})", values[0], values[1]);
                Some(Self::with_order(steps, call))
            }
            "read_file" => {
                let path = self.gen_expr(&args.first()?.value);
                Some(format!(
                    "loi_read_file({path}, {}, {})",
                    _span.line, _span.column
                ))
            }
            "write_file" => {
                args.get(1)?;
                let items = args.iter().take(2).map(|arg| (&arg.value, None)).collect();
                let (steps, values) = self.order_values(items);
                let call = format!(
                    "loi_write_file({}, {}, {}, {})",
                    values[0], values[1], _span.line, _span.column
                );
                Some(Self::with_order(steps, call))
            }
            "read_stdin" => Some(format!("loi_read_stdin({}, {})", _span.line, _span.column)),
            "read_line" => Some(format!("loi_read_line({}, {})", _span.line, _span.column)),
            "clock_time" => Some("loi_clock_time()".to_string()),
            "sleep_ms" => {
                let value = self.gen_expr(&args.first()?.value);
                Some(format!("loi_sleep_ms((int32_t)({value}))"))
            }
            "print_int" => {
                let arg = args.first()?;
                let ty = self.ty_of(&arg.value).concretize();
                let value = self.gen_expr(&arg.value);
                if matches!(ty, Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64) {
                    Some(format!("loi_print_uint((uint64_t)({value}))"))
                } else {
                    Some(format!("loi_print_int((int64_t)({value}))"))
                }
            }
            "print_float" => {
                let value = self.gen_expr(&args.first()?.value);
                Some(format!("loi_print_float((double)({value}))"))
            }
            "printf" => {
                let fmt = args.first()?;
                let ExprKind::String(text) = &fmt.value.kind else {
                    return None;
                };
                let pieces = crate::format::parse_format(text).ok()?;
                let specs = pieces
                    .iter()
                    .filter_map(|piece| match piece {
                        crate::format::FormatPiece::Spec(spec) => Some(spec),
                        crate::format::FormatPiece::Text(_) => None,
                    })
                    .collect::<Vec<_>>();
                let cstr_ty = Ty::CStr;
                let items = specs
                    .iter()
                    .zip(args.iter().skip(1))
                    .map(|(spec, arg)| {
                        if spec.kind() == Some(crate::format::FormatKind::Str) {
                            (&arg.value, Some(&cstr_ty))
                        } else {
                            (&arg.value, None)
                        }
                    })
                    .collect();
                let (steps, values) = self.order_values(items);
                // The literal already has a trailing NUL, so it is safe as a C
                // string without creating another static array.
                let index = self.string_index(text);
                let mut lowered = vec![format!("((const char*)loi_str_{index})")];
                for (spec, value) in specs.iter().zip(values) {
                    if spec.kind() == Some(crate::format::FormatKind::Str) {
                        lowered.push(value);
                    } else {
                        lowered.push(format!("(({})( {value} ))", spec.c_cast()));
                    }
                }
                let call = format!("printf({})", lowered.join(", "));
                Some(Self::with_order(steps, call))
            }
            "format" | "fmt::" => {
                let fmt = args.first()?;
                let ExprKind::String(text) = &fmt.value.kind else {
                    return None;
                };
                let pieces = crate::format::parse_braced_format(text).ok()?;
                let mut fmt_c = String::new();
                let mut arg_items: Vec<(&Expr, Option<&Ty>)> = Vec::new();
                let mut arg_kinds: Vec<Ty> = Vec::new();
                let mut arg_index = 0usize;
                for piece in &pieces {
                    match piece {
                        crate::format::BracedPiece::Text(t) => {
                            for ch in t.chars() {
                                match ch {
                                    '%' => fmt_c.push_str("%%"),
                                    '\\' => fmt_c.push_str("\\\\"),
                                    '"' => fmt_c.push_str("\\\""),
                                    '\n' => fmt_c.push_str("\\n"),
                                    '\r' => fmt_c.push_str("\\r"),
                                    '\t' => fmt_c.push_str("\\t"),
                                    _ => fmt_c.push(ch),
                                }
                            }
                        }
                        crate::format::BracedPiece::Placeholder => {
                            let arg = args.get(arg_index + 1)?;
                            let ty = self.ty_of(&arg.value).concretize();
                            if ty.is_float() {
                                fmt_c.push_str("%g");
                                arg_items.push((&arg.value, None));
                                arg_kinds.push(ty);
                            } else if matches!(ty, Ty::Bool) {
                                fmt_c.push_str("%s");
                                arg_items.push((&arg.value, None));
                                arg_kinds.push(ty);
                            } else if matches!(ty, Ty::CStr) {
                                fmt_c.push_str("%s");
                                arg_items.push((&arg.value, Some(&Ty::CStr)));
                                arg_kinds.push(ty);
                            } else if matches!(&ty, Ty::Slice(inner) if matches!(inner.as_ref(), Ty::U8))
                            {
                                // A `[u8]` value is a `(data, len)` slice header,
                                // not a NUL-terminated string. Pass its bytes
                                // with an explicit precision instead of handing
                                // the struct to varargs.
                                fmt_c.push_str("%.*s");
                                arg_items.push((&arg.value, None));
                                arg_kinds.push(ty);
                            } else if matches!(ty, Ty::U64 | Ty::U32 | Ty::U16 | Ty::U8) {
                                fmt_c.push_str("%llu");
                                arg_items.push((&arg.value, None));
                                arg_kinds.push(ty);
                            } else {
                                fmt_c.push_str("%lld");
                                arg_items.push((&arg.value, None));
                                arg_kinds.push(ty);
                            }
                            arg_index += 1;
                        }
                    }
                }
                let (steps, values) = self.order_values(arg_items);
                let mut lowered = vec![
                    format!("{}", _span.line),
                    format!("{}", _span.column),
                    format!("\"{}\"", fmt_c),
                ];
                for (value, ty) in values.iter().zip(arg_kinds.iter()) {
                    if ty.is_float() {
                        lowered.push(format!("((double)({value}))"));
                    } else if matches!(ty, Ty::Bool) {
                        lowered.push(format!("(({value}) ? \"true\" : \"false\")"));
                    } else if matches!(ty, Ty::CStr) {
                        lowered.push(value.clone());
                    } else if matches!(&ty, Ty::Slice(inner) if matches!(inner.as_ref(), Ty::U8)) {
                        lowered.push(format!("((int)(({value}).len))"));
                        lowered.push(format!("((const char*)(({value}).data))"));
                    } else if matches!(ty, Ty::U64 | Ty::U32 | Ty::U16 | Ty::U8) {
                        lowered.push(format!("((unsigned long long)({value}))"));
                    } else {
                        lowered.push(format!("((long long)({value}))"));
                    }
                }
                let call = format!("loi_format({})", lowered.join(", "));
                Some(Self::with_order(steps, call))
            }
            _ => None,
        }
    }

    fn interface_literal_code(&mut self, name: &str, fields: &[FieldInit]) -> String {
        let declared = self
            .interfaces
            .get(name)
            .map(|decl| decl.fields.clone())
            .unwrap_or_default();
        let mut entries: Vec<(String, &Expr, Ty)> = Vec::new();
        let mut supplied = std::collections::HashSet::new();

        // Designated initializers may appear in any order in C, so evaluate
        // explicit fields in source order and append defaults afterwards.
        for init in fields {
            let Some(field) = declared.iter().find(|field| field.name == init.name) else {
                continue;
            };
            entries.push((init.name.clone(), &init.value, self.resolve_type(&field.ty)));
            supplied.insert(init.name.clone());
        }
        for field in &declared {
            if supplied.contains(&field.name) {
                continue;
            }
            let Some(default) = &field.default else {
                continue;
            };
            entries.push((field.name.clone(), default, self.resolve_type(&field.ty)));
        }
        let items = entries
            .iter()
            .map(|(_, expr, ty)| (*expr, Some(ty)))
            .collect();
        let (steps, values) = self.order_values(items);
        let initializers = entries
            .iter()
            .zip(values)
            .map(|((field_name, _, _), value)| format!(".{} = {value}", self.c_field(field_name)))
            .collect::<Vec<_>>();

        let ty = self.c_interface(name);
        let literal = if initializers.is_empty() {
            format!("({ty}){{0}}")
        } else {
            format!("({ty}){{ {} }}", initializers.join(", "))
        };
        Self::with_order(steps, literal)
    }

    fn default_interface_literal(&mut self, name: &str) -> String {
        self.interface_literal_code(name, &[])
    }
}

/// Collect callback type nodes and `callback(flow)` targets in source order.
fn collect_callback_types_program<'a>(
    program: &'a Program,
    types: &mut Vec<&'a Type>,
    flows: &mut Vec<&'a str>,
) {
    for item in &program.items {
        match item {
            Item::Import(_) => {}
            Item::Interface(decl) => {
                for field in &decl.fields {
                    collect_callback_type(&field.ty, types);
                    if let Some(default) = &field.default {
                        collect_callback_expr(default, types, flows);
                    }
                }
            }
            Item::Mark(_) => {}
            Item::Choice(decl) => {
                for variant in &decl.variants {
                    if let Some(ty) = &variant.ty {
                        collect_callback_type(ty, types);
                    }
                }
            }
            Item::Opaque(_) => {}
            Item::Global(decl) => {
                if let Some(ty) = &decl.ty {
                    collect_callback_type(ty, types);
                }
                collect_callback_expr(&decl.value, types, flows);
            }
            Item::Function(decl) => {
                for param in &decl.params {
                    collect_callback_type(&param.ty, types);
                }
                if let Some(ty) = &decl.return_type {
                    collect_callback_type(ty, types);
                }
                collect_callback_block(&decl.body, types, flows);
            }
        }
    }
}

fn collect_callback_type<'a>(ty: &'a Type, types: &mut Vec<&'a Type>) {
    if matches!(ty, Type::Callback { .. }) {
        types.push(ty);
    }
    match ty {
        Type::Slice(element, _) => collect_callback_type(element, types),
        Type::Array(array) => collect_callback_type(&array.element, types),
        Type::Generic(_, args, _) => {
            for arg in args {
                collect_callback_type(arg, types);
            }
        }
        Type::Named(_, _) | Type::Callback { .. } | Type::Never(_) => {}
    }
}

fn collect_callback_block<'a>(
    block: &'a Block,
    types: &mut Vec<&'a Type>,
    flows: &mut Vec<&'a str>,
) {
    for statement in &block.statements {
        collect_callback_stmt(statement, types, flows);
    }
}

fn collect_callback_stmt<'a>(
    statement: &'a Stmt,
    types: &mut Vec<&'a Type>,
    flows: &mut Vec<&'a str>,
) {
    match &statement.kind {
        StmtKind::Let { ty, value, .. } => {
            if let Some(ty) = ty {
                collect_callback_type(ty, types);
            }
            if let Some(value) = value {
                collect_callback_expr(value, types, flows);
            }
        }
        StmtKind::Guard { ty, value, .. } => {
            if let Some(ty) = ty {
                collect_callback_type(ty, types);
            }
            collect_callback_expr(value, types, flows);
        }
        StmtKind::Assign { target, value, .. } => {
            collect_callback_expr(target, types, flows);
            collect_callback_expr(value, types, flows);
        }
        StmtKind::Expr(expr) => collect_callback_expr(expr, types, flows),
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            collect_callback_expr(condition, types, flows);
            collect_callback_block(then_block, types, flows);
            match else_branch {
                Some(ElseBranch::Block(block)) => collect_callback_block(block, types, flows),
                Some(ElseBranch::If(stmt)) => collect_callback_stmt(stmt, types, flows),
                None => {}
            }
        }
        StmtKind::While { condition, body } => {
            collect_callback_expr(condition, types, flows);
            collect_callback_block(body, types, flows);
        }
        StmtKind::ForRange {
            start, end, body, ..
        } => {
            collect_callback_expr(start, types, flows);
            collect_callback_expr(end, types, flows);
            collect_callback_block(body, types, flows);
        }
        StmtKind::ForEach { iterable, body, .. } => {
            collect_callback_expr(iterable, types, flows);
            collect_callback_block(body, types, flows);
        }
        StmtKind::Protect(block) => collect_callback_block(block, types, flows),
        StmtKind::Region(block) => collect_callback_block(block, types, flows),
        StmtKind::Unsafe(block) => collect_callback_block(block, types, flows),
        StmtKind::Return(value) => {
            if let Some(value) = value {
                collect_callback_expr(value, types, flows);
            }
        }
        StmtKind::Continue | StmtKind::Break => {}
        StmtKind::Splice(expr) => collect_callback_expr(expr, types, flows),
    }
}

fn collect_callback_expr<'a>(expr: &'a Expr, types: &mut Vec<&'a Type>, flows: &mut Vec<&'a str>) {
    match &expr.kind {
        ExprKind::GenericType { .. } => {}
        ExprKind::String(_)
        | ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_) => {}
        ExprKind::Ident(_) => {}
        ExprKind::SliceLiteral {
            element_type,
            elements,
        } => {
            if let Some(ty) = element_type {
                collect_callback_type(ty, types);
            }
            for element in elements {
                collect_callback_expr(element, types, flows);
            }
        }
        ExprKind::InterfaceLiteral {
            type_args, fields, ..
        } => {
            for ty in type_args {
                collect_callback_type(ty, types);
            }
            for field in fields {
                collect_callback_expr(&field.value, types, flows);
            }
        }
        ExprKind::Unary { operand, .. } | ExprKind::Move(operand) | ExprKind::Copy(operand) => {
            collect_callback_expr(operand, types, flows)
        }
        ExprKind::Binary { left, right, .. } => {
            collect_callback_expr(left, types, flows);
            collect_callback_expr(right, types, flows);
        }
        ExprKind::Cast { expr: operand, ty } => {
            collect_callback_type(ty, types);
            collect_callback_expr(operand, types, flows);
        }
        ExprKind::Call {
            callee,
            type_args,
            args,
            ..
        } => {
            if let ExprKind::Ident(name) = &callee.kind
                && name == "callback"
                && let Some(arg) = args.first()
                && let ExprKind::Ident(flow) = &arg.value.kind
            {
                flows.push(flow);
            }
            collect_callback_expr(callee, types, flows);
            for ty in type_args {
                collect_callback_type(ty, types);
            }
            for arg in args {
                collect_callback_expr(&arg.value, types, flows);
            }
        }
        ExprKind::Alloc {
            target,
            element_type,
            count,
        } => {
            collect_callback_type(element_type, types);
            collect_callback_expr(target, types, flows);
            collect_callback_expr(count, types, flows);
        }
        ExprKind::Member { base, .. } => collect_callback_expr(base, types, flows),
        ExprKind::Index { base, index } => {
            collect_callback_expr(base, types, flows);
            collect_callback_expr(index, types, flows);
        }
        ExprKind::Comptime(inner) => collect_callback_expr(inner, types, flows),
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => collect_callback_expr(value, types, flows),
            ArrayLiteralKind::Explicit(elements) => {
                for element in elements {
                    collect_callback_expr(element, types, flows);
                }
            }
        },
        ExprKind::Quote(_) => {}
        ExprKind::Unquote(inner) => collect_callback_expr(inner, types, flows),
    }
}

/// Collect every string literal in a program in first-seen order.
fn collect_program_strings(
    program: &Program,
    indices: &mut HashMap<String, usize>,
    order: &mut Vec<String>,
) {
    for item in &program.items {
        match item {
            Item::Import(_) => {}
            Item::Interface(decl) => {
                for field in &decl.fields {
                    if let Some(default) = &field.default {
                        collect_expr_strings(default, indices, order);
                    }
                }
            }
            Item::Mark(_) | Item::Choice(_) | Item::Opaque(_) => {}
            Item::Global(decl) => collect_expr_strings(&decl.value, indices, order),
            Item::Function(decl) => collect_block_strings(&decl.body, indices, order),
        }
    }
}

fn collect_block_strings(
    block: &Block,
    indices: &mut HashMap<String, usize>,
    order: &mut Vec<String>,
) {
    for statement in &block.statements {
        collect_stmt_strings(statement, indices, order);
    }
}

fn collect_stmt_strings(
    statement: &Stmt,
    indices: &mut HashMap<String, usize>,
    order: &mut Vec<String>,
) {
    match &statement.kind {
        StmtKind::Let { value, .. } => {
            if let Some(value) = value {
                collect_expr_strings(value, indices, order);
            }
        }
        StmtKind::Assign { target, value, .. } => {
            collect_expr_strings(target, indices, order);
            collect_expr_strings(value, indices, order);
        }
        StmtKind::Expr(expr) => collect_expr_strings(expr, indices, order),
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            collect_expr_strings(condition, indices, order);
            collect_block_strings(then_block, indices, order);
            match else_branch {
                Some(ElseBranch::Block(block)) => collect_block_strings(block, indices, order),
                Some(ElseBranch::If(statement)) => collect_stmt_strings(statement, indices, order),
                None => {}
            }
        }
        StmtKind::While { condition, body } => {
            collect_expr_strings(condition, indices, order);
            collect_block_strings(body, indices, order);
        }
        StmtKind::ForRange {
            start, end, body, ..
        } => {
            collect_expr_strings(start, indices, order);
            collect_expr_strings(end, indices, order);
            collect_block_strings(body, indices, order);
        }
        StmtKind::ForEach { iterable, body, .. } => {
            collect_expr_strings(iterable, indices, order);
            collect_block_strings(body, indices, order);
        }
        StmtKind::Protect(block) => collect_block_strings(block, indices, order),
        StmtKind::Region(block) => collect_block_strings(block, indices, order),
        StmtKind::Unsafe(block) => collect_block_strings(block, indices, order),
        StmtKind::Guard { value, body, .. } => {
            collect_expr_strings(value, indices, order);
            collect_block_strings(body, indices, order);
        }
        StmtKind::Return(value) => {
            if let Some(value) = value {
                collect_expr_strings(value, indices, order);
            }
        }
        StmtKind::Continue | StmtKind::Break => {}
        StmtKind::Splice(expr) => collect_expr_strings(expr, indices, order),
    }
}

fn collect_expr_strings(
    expr: &Expr,
    indices: &mut HashMap<String, usize>,
    order: &mut Vec<String>,
) {
    match &expr.kind {
        ExprKind::GenericType { .. } => {}
        ExprKind::String(text) => {
            if !indices.contains_key(text) {
                indices.insert(text.clone(), order.len());
                order.push(text.clone());
            }
        }
        ExprKind::SliceLiteral { elements, .. } => {
            for element in elements {
                collect_expr_strings(element, indices, order);
            }
        }
        ExprKind::InterfaceLiteral { fields, .. } => {
            for field in fields {
                collect_expr_strings(&field.value, indices, order);
            }
        }
        ExprKind::Unary { operand, .. }
        | ExprKind::Cast { expr: operand, .. }
        | ExprKind::Move(operand)
        | ExprKind::Copy(operand) => collect_expr_strings(operand, indices, order),
        ExprKind::Binary { left, right, .. } => {
            collect_expr_strings(left, indices, order);
            collect_expr_strings(right, indices, order);
        }
        ExprKind::Call { callee, args, .. } => {
            collect_expr_strings(callee, indices, order);
            for arg in args {
                collect_expr_strings(&arg.value, indices, order);
            }
        }
        ExprKind::Alloc { target, count, .. } => {
            collect_expr_strings(target, indices, order);
            collect_expr_strings(count, indices, order);
        }
        ExprKind::Member { base, .. } => collect_expr_strings(base, indices, order),
        ExprKind::Index { base, index } => {
            collect_expr_strings(base, indices, order);
            collect_expr_strings(index, indices, order);
        }
        ExprKind::Comptime(inner) => collect_expr_strings(inner, indices, order),
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => collect_expr_strings(value, indices, order),
            ArrayLiteralKind::Explicit(elements) => {
                for element in elements {
                    collect_expr_strings(element, indices, order);
                }
            }
        },
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::Ident(_) => {}
        ExprKind::Quote(_) => {}
        ExprKind::Unquote(inner) => collect_expr_strings(inner, indices, order),
    }
}

fn integer_suffix(ty: &Ty) -> Option<&'static str> {
    match ty {
        Ty::I8 => Some("i8"),
        Ty::I16 => Some("i16"),
        Ty::I32 => Some("i32"),
        Ty::I64 => Some("i64"),
        Ty::U8 => Some("u8"),
        Ty::U16 => Some("u16"),
        Ty::U32 => Some("u32"),
        Ty::U64 => Some("u64"),
        _ => None,
    }
}

fn is_signed_integer(ty: &Ty) -> bool {
    matches!(ty, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64)
}

fn c_int_literal(text: &str) -> String {
    let digits = text.replace('_', "");
    // Preserve hex (0x/0X) and binary (0b/0B) prefixes for C; only add
    // suffixes for plain decimal literals.
    if digits.starts_with("0x")
        || digits.starts_with("0X")
        || digits.starts_with("0b")
        || digits.starts_with("0B")
    {
        return digits;
    }
    if let Ok(value) = digits.parse::<u128>() {
        if value > i64::MAX as u128 {
            return format!("{digits}ULL");
        }
        if value > u32::MAX as u128 {
            return format!("{digits}LL");
        }
    }
    digits
}

/// Compile-time folded negative integer literal for a known expected type.
/// Returns `None` when the expression is not a plain negative integer literal
/// or the expected type is not a signed integer.
fn folded_negative_literal(text: &str, ty: &Ty) -> Option<String> {
    let cleaned = text.replace('_', "");
    let (radix, digits) = if let Some(rest) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        (16, rest)
    } else if let Some(rest) = cleaned
        .strip_prefix("0b")
        .or_else(|| cleaned.strip_prefix("0B"))
    {
        (2, rest)
    } else {
        (10, cleaned.as_str())
    };
    let value = i128::from_str_radix(digits, radix).ok()?.checked_neg()?;
    let c_type = match ty {
        Ty::I8 => "int8_t",
        Ty::I16 => "int16_t",
        Ty::I32 => "int32_t",
        Ty::I64 => "int64_t",
        _ => return None,
    };
    // `-9223372036854775808` alone is unary minus applied to an unsigned
    // constant in C11 and triggers -Woverflow. Split it into a signed literal
    // and a subtraction so the generated C is warning-free.
    if value == i64::MIN as i128 {
        return Some("((int64_t)(-9223372036854775807LL - 1))".into());
    }
    Some(format!("(({c_type})({value}))"))
}

fn c_signed_literal(value: i128) -> String {
    if value > i64::MAX as i128 {
        return format!("{value}LL");
    }
    if value < i64::MIN as i128 {
        return format!("{value}LL");
    }
    value.to_string()
}

fn c_unsigned_literal(value: u128) -> String {
    if value > u64::MAX as u128 {
        return format!("{value}ULL");
    }
    if value > u32::MAX as u128 {
        return format!("{value}ULL");
    }
    value.to_string()
}

fn c_float_value(value: f64) -> String {
    if value.is_nan() {
        "NAN".to_string()
    } else if value.is_infinite() {
        if value.is_sign_negative() {
            "-INFINITY".to_string()
        } else {
            "INFINITY".to_string()
        }
    } else {
        format!("{value:?}")
    }
}

fn c_float_literal(text: &str) -> String {
    text.replace('_', "")
}

// ------------------------------------------------------------------
// IR code generation
// ------------------------------------------------------------------

/// Lower a checked program to an IR module text.
pub fn generate_ir(program: &Program) -> Result<String, CodegenError> {
    let expanded = expand_for_codegen(program)?;
    let (owned, mono_errors) = crate::monomorphize::monomorphize(&expanded);
    if let Some(error) = mono_errors.first() {
        return Err(CodegenError::new(format!(
            "{}:{}: {}",
            error.span.line, error.span.column, error.message
        )));
    }
    let program = &owned;
    let mut builder = IrBuilder::new();

    // Add interface types.
    for item in &program.items {
        if let Item::Interface(decl) = item {
            let mut fields = Vec::new();
            for field in &decl.fields {
                let ir_ty = resolve_ir_type(&field.ty)?;
                fields.push((field.name.clone(), ir_ty));
            }
            builder.add_interface(decl.name.clone(), fields);
        }
    }

    // Add functions.
    for item in &program.items {
        if let Item::Function(decl) = item {
            let mut params = Vec::new();
            for param in &decl.params {
                let ir_ty = resolve_ir_type(&param.ty)?;
                params.push((param.name.clone(), ir_ty));
            }
            let return_ty = match &decl.return_type {
                Some(ty) => resolve_ir_type(ty)?,
                None => IrType::Void,
            };
            builder.start_function(&decl.name, decl.visibility, params, return_ty);
            builder.start_block("entry");
            gen_block(&mut builder, &decl.body)?;
            builder.finish_block();
            builder.finish_function();
        }
    }

    Ok(builder.module().emit())
}

/// Evaluate a constant integer expression. Returns None if not a constant.
fn const_int(expr: &Expr) -> Option<i128> {
    match &expr.kind {
        ExprKind::Int(text) => parse_integer_literal(text),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            operand,
        } => Some(const_int(operand)?.saturating_neg()),
        ExprKind::Binary { op, left, right } => {
            let left = const_int(left)?;
            let right = const_int(right)?;
            match op {
                BinaryOp::Add => Some(left.checked_add(right).unwrap_or(if right >= 0 {
                    i128::MAX
                } else {
                    i128::MIN
                })),
                BinaryOp::Sub => Some(left.checked_sub(right).unwrap_or(if right < 0 {
                    i128::MAX
                } else {
                    i128::MIN
                })),
                BinaryOp::Mul => Some(left.checked_mul(right).unwrap_or(
                    if (left < 0) ^ (right < 0) {
                        i128::MIN
                    } else {
                        i128::MAX
                    },
                )),
                BinaryOp::Div => {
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
                BinaryOp::Mod => {
                    if right == 0 {
                        None
                    } else {
                        Some(left.checked_rem(right).unwrap_or(0))
                    }
                }
                BinaryOp::BitAnd => Some(left & right),
                BinaryOp::BitOr => Some(left | right),
                BinaryOp::BitXor => Some(left ^ right),
                BinaryOp::Shl => {
                    if !(0..128).contains(&right) {
                        None
                    } else {
                        Some(left.wrapping_shl(right as u32))
                    }
                }
                BinaryOp::Shr => {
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

/// Resolve a Loi `Type` to an IR type.
fn resolve_ir_type(ty: &Type) -> Result<IrType, CodegenError> {
    match ty {
        Type::Named(name, _) => {
            if let Some(ir_ty) = resolve_primitive(name) {
                Ok(ir_ty)
            } else {
                Ok(IrType::Named(name.clone()))
            }
        }
        Type::Slice(element, _) => {
            let elem_ty = resolve_ir_type(element)?;
            Ok(IrType::Slice(Box::new(elem_ty)))
        }
        Type::Never(_) => Ok(IrType::Void),
        Type::Array(array) => {
            let elem_ty = resolve_ir_type(&array.element)?;
            let size = const_int(&*array.size).unwrap_or(0) as u64;
            Ok(IrType::Array(Box::new(elem_ty), size))
        }
        Type::Generic(name, args, _) if name == "ptr" => {
            let inner = match args.first() {
                Some(inner) => resolve_ir_type(inner)?,
                None => IrType::Void,
            };
            Ok(IrType::Ptr(Box::new(inner)))
        }
        Type::Generic(name, _, _) => Ok(IrType::Named(name.clone())),
        Type::Callback { .. } => Ok(IrType::Ptr(Box::new(IrType::Void))),
    }
}

fn resolve_primitive(name: &str) -> Option<IrType> {
    match name {
        "i8" => Some(IrType::Int(8)),
        "i16" => Some(IrType::Int(16)),
        "i32" => Some(IrType::Int(32)),
        "i64" => Some(IrType::Int(64)),
        "u8" => Some(IrType::Uint(8)),
        "u16" => Some(IrType::Uint(16)),
        "u32" => Some(IrType::Uint(32)),
        "u64" => Some(IrType::Uint(64)),
        "f32" => Some(IrType::Float(32)),
        "f64" => Some(IrType::Float(64)),
        "bool" => Some(IrType::Bool),
        "void" => Some(IrType::Void),
        "callback" | "cstr" => Some(IrType::Ptr(Box::new(IrType::Void))),
        _ => None,
    }
}

/// Generate IR statements into the current block.
fn gen_block(builder: &mut IrBuilder, block: &Block) -> Result<(), CodegenError> {
    for stmt in &block.statements {
        gen_stmt(builder, stmt)?;
    }
    Ok(())
}

fn gen_stmt(builder: &mut IrBuilder, stmt: &Stmt) -> Result<(), CodegenError> {
    match &stmt.kind {
        StmtKind::Let {
            mutable: _,
            name: _,
            ty,
            value,
        } => {
            let ty = match ty {
                Some(t) => resolve_ir_type(t)?,
                None => IrType::Int(32), // default for inferred
            };
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Alloca(reg, ty.clone()));
            if let Some(value) = value {
                let val_reg = gen_expr(builder, value)?;
                builder.emit_inst(IrInst::Store(ty, reg, val_reg));
            }
        }
        StmtKind::Assign { target, op, value } => {
            let value_reg = gen_expr(builder, value)?;
            match op {
                AssignOp::Assign => {
                    // Store into target - need to resolve target to a reg/ptr
                    let target_reg = gen_expr(builder, target)?;
                    builder.emit_inst(IrInst::Store(IrType::Int(32), target_reg, value_reg));
                }
                _ => {
                    // Compound assignment - for now just store
                    let target_reg = gen_expr(builder, target)?;
                    builder.emit_inst(IrInst::Store(IrType::Int(32), target_reg, value_reg));
                }
            }
        }
        StmtKind::Expr(expr) => {
            gen_expr(builder, expr)?;
        }
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            let cond_reg = gen_expr(builder, condition)?;
            let then_label = builder.fresh_block();
            let else_label = builder.fresh_block();
            let end_label = builder.fresh_block();
            builder.emit_inst(IrInst::CondJump(
                cond_reg,
                then_label.clone(),
                else_label.clone(),
            ));
            builder.finish_block();
            builder.start_block(&then_label);
            gen_block(builder, then_block)?;
            builder.emit_inst(IrInst::Jump(end_label.clone()));
            builder.finish_block();
            builder.start_block(&else_label);
            if let Some(else_branch) = else_branch {
                match else_branch {
                    ElseBranch::Block(block) => gen_block(builder, block)?,
                    ElseBranch::If(inner) => gen_stmt(builder, inner)?,
                }
            }
            builder.emit_inst(IrInst::Jump(end_label.clone()));
            builder.finish_block();
            builder.start_block(&end_label);
        }
        StmtKind::While { condition, body } => {
            let cond_label = builder.fresh_block();
            let body_label = builder.fresh_block();
            let end_label = builder.fresh_block();
            builder.emit_inst(IrInst::Jump(cond_label.clone()));
            builder.finish_block();
            builder.start_block(&cond_label);
            let cond_reg = gen_expr(builder, condition)?;
            builder.emit_inst(IrInst::CondJump(
                cond_reg,
                body_label.clone(),
                end_label.clone(),
            ));
            builder.finish_block();
            builder.start_block(&body_label);
            gen_block(builder, body)?;
            builder.emit_inst(IrInst::Jump(cond_label.clone()));
            builder.finish_block();
            builder.start_block(&end_label);
        }
        StmtKind::ForRange {
            variable: _,
            start,
            end,
            body: _,
        } => {
            // Simple for-range: for i in start..end
            let start_reg = gen_expr(builder, start)?;
            let end_reg = gen_expr(builder, end)?;
            let i_reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Alloca(i_reg, IrType::Int(32)));
            builder.emit_inst(IrInst::Store(IrType::Int(32), i_reg, start_reg));
            let cond_label = builder.fresh_block();
            let body_label = builder.fresh_block();
            let end_label = builder.fresh_block();
            builder.emit_inst(IrInst::Jump(cond_label.clone()));
            builder.finish_block();
            builder.start_block(&cond_label);
            let i_val_reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Load(i_reg, IrType::Int(32), i_reg));
            let cmp_result = builder.fresh_reg();
            builder.emit_inst(IrInst::Cmp(
                CmpOp::Slt,
                IrType::Int(32),
                cmp_result,
                i_val_reg,
                end_reg,
            ));
            // For simplicity, we'll just store and continue - a full implementation
            // would need proper SSA. For now, emit a simple structure.
            let _ = cond_label;
            let _ = body_label;
            let _ = end_label;
        }
        StmtKind::ForEach { .. } => {
            // For-each not yet fully implemented in IR
        }
        StmtKind::Protect(block) => {
            gen_block(builder, block)?;
        }
        StmtKind::Region(block) => {
            gen_block(builder, block)?;
        }
        StmtKind::Unsafe(block) => {
            gen_block(builder, block)?;
        }
        StmtKind::Guard { body, .. } => {
            // The draft IR has no resource release instruction yet.
            gen_block(builder, body)?;
        }
        StmtKind::Return(value) => {
            if let Some(value) = value {
                let val_reg = gen_expr(builder, value)?;
                builder.emit_inst(IrInst::Return(Some(val_reg)));
            } else {
                builder.emit_inst(IrInst::Return(None));
            }
        }
        StmtKind::Continue => {}
        StmtKind::Break => {}
        StmtKind::Splice(_) => {
            return Err(CodegenError::new(
                "splice must be expanded before IR generation".to_string(),
            ));
        }
    }
    Ok(())
}

/// Generate an expression into a register.
fn gen_expr(builder: &mut IrBuilder, expr: &Expr) -> Result<Reg, CodegenError> {
    match &expr.kind {
        ExprKind::GenericType { .. } => Err(CodegenError::new(
            // TODO(generics): lower `Name<T>.Variant` and unit variants once
            // the checker accepts them.
            "generic choice variant references are not supported yet".to_string(),
        )),
        ExprKind::Int(text) => {
            let digits = text.replace('_', "");
            // Detect hex/binary prefixes
            let (radix, digits) =
                if let Some(rest) = digits.strip_prefix("0x").or(digits.strip_prefix("0X")) {
                    (16, rest)
                } else if let Some(rest) = digits.strip_prefix("0b").or(digits.strip_prefix("0B")) {
                    (2, rest)
                } else {
                    (10, digits.as_str())
                };
            let value: i128 = i128::from_str_radix(digits, radix).unwrap_or(0);
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Imm(reg, IrType::Int(32), value));
            Ok(reg)
        }
        ExprKind::Float(text) => {
            let value: f64 = text.replace('_', "").parse().unwrap_or(0.0);
            let reg = builder.fresh_reg();
            // For floats, we store the bits as an integer immediate
            builder.emit_inst(IrInst::Imm(reg, IrType::Float(64), value.to_bits() as i128));
            Ok(reg)
        }
        ExprKind::Bool(value) => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Imm(reg, IrType::Bool, if *value { 1 } else { 0 }));
            Ok(reg)
        }
        ExprKind::Char(value) => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Imm(reg, IrType::Int(32), *value as i128));
            Ok(reg)
        }
        ExprKind::String(_) | ExprKind::SliceLiteral { .. } => Err(CodegenError::new(
            "string and slice literals are not supported by the draft IR backend",
        )),
        ExprKind::Ident(name) => {
            let reg = builder.get_var_reg(name);
            builder.emit_inst(IrInst::Load(reg, IrType::Int(32), reg));
            Ok(reg)
        }
        ExprKind::Binary { op, left, right } => {
            let lhs = gen_expr(builder, left)?;
            let rhs = gen_expr(builder, right)?;
            let result = builder.fresh_reg();
            let bin_op = match op {
                BinaryOp::Add => BinOp::Add,
                BinaryOp::Sub => BinOp::Sub,
                BinaryOp::Mul => BinOp::Mul,
                BinaryOp::Div => BinOp::SDiv,
                BinaryOp::Mod => BinOp::SRem,
                BinaryOp::BitAnd => BinOp::And,
                BinaryOp::BitOr => BinOp::Or,
                BinaryOp::BitXor => BinOp::Xor,
                BinaryOp::Shl => BinOp::Shl,
                BinaryOp::Shr => BinOp::AShr,
                _ => BinOp::Add,
            };
            builder.emit_inst(IrInst::BinOp(bin_op, IrType::Int(32), result, lhs, rhs));
            Ok(result)
        }
        ExprKind::Unary { op, operand } => {
            let operand_reg = gen_expr(builder, operand)?;
            let result = builder.fresh_reg();
            let un_op = match op {
                UnaryOp::Neg => UnOp::Neg,
                UnaryOp::Not => UnOp::Not,
                UnaryOp::BitNot => UnOp::BitNot,
            };
            builder.emit_inst(IrInst::UnOp(un_op, IrType::Int(32), result, operand_reg));
            Ok(result)
        }
        ExprKind::Call { callee, args, .. } => {
            if let ExprKind::Ident(name) = &callee.kind {
                let mut arg_regs = Vec::new();
                for arg in args {
                    let arg_reg = gen_expr(builder, &arg.value)?;
                    arg_regs.push(arg_reg);
                }
                let result = builder.fresh_reg();
                builder.emit_inst(IrInst::Call(
                    result,
                    name.clone(),
                    arg_regs,
                    IrType::Int(32),
                ));
                Ok(result)
            } else {
                let reg = builder.fresh_reg();
                builder.emit_inst(IrInst::BinOp(
                    BinOp::Add,
                    IrType::Int(32),
                    reg,
                    Reg(0),
                    Reg(0),
                ));
                Ok(reg)
            }
        }
        ExprKind::Alloc { .. } => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::AllocSlice(reg, IrType::Int(32), Reg(0), Reg(0)));
            Ok(reg)
        }
        ExprKind::InterfaceLiteral { .. } => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::Alloca(reg, IrType::Int(32)));
            Ok(reg)
        }
        ExprKind::Cast { .. } => {
            let reg = builder.fresh_reg();
            builder.emit_inst(IrInst::BitCast(
                reg,
                IrType::Int(32),
                IrType::Int(32),
                Reg(0),
            ));
            Ok(reg)
        }
        ExprKind::Move(inner) | ExprKind::Copy(inner) => gen_expr(builder, inner),
        ExprKind::Member { base, field: _ } => {
            let base_reg = gen_expr(builder, base)?;
            let result = builder.fresh_reg();
            // Simplified: just add field offset (0 for now, real implementation needs field offsets)
            builder.emit_inst(IrInst::GetElemPtr(
                result,
                IrType::Int(32),
                base_reg,
                Reg(0),
            ));
            Ok(result)
        }
        ExprKind::Index { base, index } => {
            let base_reg = gen_expr(builder, base)?;
            let index_reg = gen_expr(builder, index)?;
            let result = builder.fresh_reg();
            builder.emit_inst(IrInst::IndexSlice(
                result,
                IrType::Int(32),
                base_reg,
                index_reg,
            ));
            Ok(result)
        }
        ExprKind::Comptime(inner) => gen_expr(builder, inner),
        ExprKind::ArrayLiteral { kind, .. } => {
            match kind {
                ArrayLiteralKind::Repeated(value, _) => gen_expr(builder, value),
                ArrayLiteralKind::Explicit(elements) => {
                    // For array literals, we'd need to allocate and initialize
                    // For now, just evaluate the first element as a placeholder
                    if let Some(first) = elements.first() {
                        gen_expr(builder, first)
                    } else {
                        let reg = builder.fresh_reg();
                        builder.emit_inst(IrInst::Imm(reg, IrType::Int(32), 0));
                        Ok(reg)
                    }
                }
            }
        }
        ExprKind::Quote(_) | ExprKind::Unquote(_) => Err(CodegenError::new(
            "quote/unquote must be expanded before IR generation".to_string(),
        )),
    }
}

fn compute_pure_functions(program: &Program) -> HashSet<String> {
    let mut pure: HashSet<String> = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(decl) => Some(decl.name.clone()),
            _ => None,
        })
        .collect();
    loop {
        let mut changed = false;
        for item in &program.items {
            if let Item::Function(decl) = item
                && pure.contains(&decl.name)
                && !function_body_pure(decl, &pure)
            {
                pure.remove(&decl.name);
                changed = true;
            }
        }
        if !changed {
            break;
        }
    }
    for item in &program.items {
        if let Item::Function(decl) = item {
            if decl.pure {
                pure.insert(decl.name.clone());
            }
            if decl.io || decl.allocates {
                pure.remove(&decl.name);
            }
        }
    }
    pure
}

fn function_body_pure(decl: &FunctionDecl, pure: &HashSet<String>) -> bool {
    block_pure(&decl.body, pure)
}

fn block_pure(block: &Block, pure: &HashSet<String>) -> bool {
    block
        .statements
        .iter()
        .all(|statement| stmt_pure(statement, pure))
}

fn stmt_pure(statement: &Stmt, pure: &HashSet<String>) -> bool {
    match &statement.kind {
        StmtKind::Let {
            value: Some(value), ..
        } => expr_pure(value, pure),
        StmtKind::Let { value: None, .. } => true,
        StmtKind::Assign { .. } => false,
        StmtKind::Expr(expr) => expr_pure(expr, pure),
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            expr_pure(condition, pure)
                && block_pure(then_block, pure)
                && else_branch
                    .as_ref()
                    .map(|branch| else_branch_pure(branch, pure))
                    .unwrap_or(true)
        }
        StmtKind::While { .. } | StmtKind::ForRange { .. } | StmtKind::ForEach { .. } => false,
        StmtKind::Protect(block) => block_pure(block, pure),
        StmtKind::Region(block) => block_pure(block, pure),
        StmtKind::Unsafe(block) => block_pure(block, pure),
        StmtKind::Guard { value, body, .. } => expr_pure(value, pure) && block_pure(body, pure),
        StmtKind::Return(Some(value)) => expr_pure(value, pure),
        StmtKind::Return(None) | StmtKind::Continue | StmtKind::Break => true,
        StmtKind::Splice(_) => false,
    }
}

fn else_branch_pure(branch: &ElseBranch, pure: &HashSet<String>) -> bool {
    match branch {
        ElseBranch::Block(block) => block_pure(block, pure),
        ElseBranch::If(statement) => stmt_pure(statement, pure),
    }
}

fn expr_pure(expr: &Expr, pure: &HashSet<String>) -> bool {
    match &expr.kind {
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::String(_)
        | ExprKind::Comptime(_)
        | ExprKind::GenericType { .. }
        | ExprKind::Ident(_) => true,
        ExprKind::Member { base, .. } => expr_pure(base, pure),
        ExprKind::Unary { operand, .. } => expr_pure(operand, pure),
        ExprKind::Binary { left, right, .. } => expr_pure(left, pure) && expr_pure(right, pure),
        ExprKind::Cast { expr, .. } | ExprKind::Move(expr) | ExprKind::Copy(expr) => {
            expr_pure(expr, pure)
        }
        ExprKind::Call { callee, args, .. } => {
            args.iter().all(|arg| expr_pure(&arg.value, pure))
                && match &callee.kind {
                    ExprKind::Ident(name) => {
                        pure.contains(name)
                            || matches!(
                                name.as_str(),
                                "sqrt" | "floor" | "ceil" | "pow" | "fabs" | "fmod" | "len"
                            )
                    }
                    _ => false,
                }
        }
        ExprKind::Index { .. } | ExprKind::Alloc { .. } => false,
        ExprKind::SliceLiteral { elements, .. } => {
            elements.iter().all(|element| expr_pure(element, pure))
        }
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => expr_pure(value, pure),
            ArrayLiteralKind::Explicit(elements) => {
                elements.iter().all(|element| expr_pure(element, pure))
            }
        },
        ExprKind::InterfaceLiteral { fields, .. } => {
            fields.iter().all(|field| expr_pure(&field.value, pure))
        }
        ExprKind::Quote(_) | ExprKind::Unquote(_) => true,
    }
}
