# Attributes, ABI and conditional compilation — audit and delivery

This file records the Phase 0 architecture audit for the `@attribute` work and
the honest delivery state. A feature is only listed as implemented when it has
a parser/checker path and a test; a field on the AST is not evidence.

## Phase 0 — architecture audit

### Lexer and tokens

- `src/lexer.rs` is a single-pass lexer over `Vec<char>`; every token is
  `TokenKind` + lexeme + 1-based line/column (`src/token.rs`).
- Before this work `@` was not a token (the lexer test
  `unexpected_@` only checked the error). Attributes needed one new token,
  `TokenKind::At`.

### Parser and AST

- `src/parser.rs` is recursive descent. `parse_item` reads an optional
  `with { ... }` block, then visibility (`open`/`sealed`), then the effect
  modifiers (`comptime`, `pure`, `io`, `alloc`, `protect`, `unsafe`), then the
  declaration head.
- Declarations are `FunctionDecl`, `InterfaceDecl` (shape), `MarkDecl`,
  `ChoiceDecl`, `OpaqueDecl`, `GlobalDecl`, `ImportDecl` in `src/ast.rs`.
- `with { ... }` is already a typed `WithBlock` with `WithAttr { key, value }`
  and `WithValue { Bool, Integer, String, Identifier }`, validated centrally by
  `Checker::check_with_attrs` (`src/checker.rs`) and lowered by
  `layout_attributes` (`src/codegen.rs`).
- `extern flow` is `FunctionDecl { external: true, link_name, body: empty }`.
  The Loi name is the C symbol unless `as <symbol>` sets `link_name`.
- `open` = `Visibility::Visible`; it is re-exported by `open import`. It is
  **not** an export directive and not an entry point. This is preserved.

### Checker, `comptime`, imports

- `check_expanded` runs monomorphization, comptime validation, then a three-pass
  `Checker`. `with` attributes are validated in `check_all_with_attrs`.
- `comptime` functions and `quote`/`unquote`/`splice` are expanded before
  checking (`src/expand.rs`, `src/const_eval.rs`). There is no textual
  preprocessor and no `comptime if` expression.
- Imports are resolved by the driver (`src/main.rs`, `src/imports.rs`,
  `src/modules.rs`) before parsing/checking a compilation unit. That means
  `@cfg` on an `import` cannot be supported without changing the loader; it is
  rejected like a `with` block on an import.

### Backends and build

- C backend: `src/codegen.rs`. Functions are named through `c_func`; hidden
  flows become `static inline`, visible flows keep external linkage. Symbol
  collisions are rejected by `validate_c_symbols`.
- LLVM backend: `src/llvm.rs`. `function_name` mirrors `c_func`; `main` is
  special-cased. Function definitions already carried a `with { inline: true }`
  hint (`inlinehint`).
- Build/cache: `src/main.rs` hashes each module's external surface in
  `module_interface_hash`, including `with` blocks. The cache fingerprint did
  not include any declaration attribute (none existed).
- LSP/completion: `src/complete.rs` starts every completion with keywords and
  scope names; there was no `@` branch.

### Problems found

1. `with` is overloaded: it already holds `inline`, but there was no way to
   express noinline, cold, deprecation, exported symbols, calling conventions,
   entry kind or target selection.
2. `extern flow` conflates the imported C symbol with `link_name`; there was no
   way to rename a **defined** Loi flow's exported symbol.
3. `main` is hardcoded as the only entry; there is no entry-kind concept and no
   way to select Windows GUI.
4. There is no conditional compilation at all: every declaration in every
   parsed file must resolve on the current target.

## Implementation

### AST and parser

- New `Attribute`, `AttributeArg`, `AttributeValue` in `src/ast.rs`, with
  spans. Every declaration carries `attributes: Vec<Attribute>`.
- `parse_attributes` accepts stacked `@name` / `@name(args)` before the
  visibility. Arguments support positional values and `key = value`. Imports
  and post-signature attributes are parse errors.

### Central registry and lowering

- New `src/attributes.rs` is the only place that knows attribute names. It
  provides:
  - `validate` (unknown, duplicate, wrong target, wrong arguments,
    `@inline`+`@noinline`, calling-convention vocabulary, C identifier check);
  - typed accessors (`inline_kind`, `calling_convention`, `entry`,
    `export_name`, `deprecation`, `is_cold`, `is_nodiscard`, `is_packed`);
  - `CfgSet`/`cfg_allows`/`filter_program` for `@cfg`;
  - `usage_warnings` for `@deprecated` and `@nodiscard`.
- `Checker::check_all_attributes` validates every declaration, enforces a single
  `@entry` on `main` only, and enforces unique `@export_name` values.
- `check_expanded` filters `@cfg` before monomorphization and appends usage
  warnings.
- `@cfg` is also filtered at the C and LLVM entry points so the
  `check(&program); generate_c(&program)` test/embedding pattern stays
  consistent.

### Backends

- C: `c_function_attributes` emits `always_inline`, `noinline`, `cold` and
  `stdcall` **before** the declarator (GNU C requires this in a definition).
  `c_func` and `validate_c_symbols` honour `@export_name`. `layout_attributes`
  honours `@packed`.
- LLVM: `define` carries `alwaysinline`/`noinline`/`cold` (and the existing
  `inlinehint` from `with`), `function_name` honours `@export_name`, and
  `@calling_convention("stdcall")` emits `x86_stdcallcc` on both `define` and
  `declare`.
- LSP: `@` returns only attribute names, with a one-line detail.

### Entry point

- `@entry` is not decorative. On a flow whose name is not `main` the checker
  reports an error, so the attribute never sits on a declaration that the
  backend ignores. `@entry(console)` on `main` is the supported form.
- `@entry(windows_gui)` is a validation error until the `WinMain` wrapper and
  subsystem flag exist; it is never accepted as a silent no-op.

### Features and the cache

- One `CfgSet` per process: `attributes::install_cfg` is called by the `loi`
  driver and `active_cfg` is read by the checker and both backends, so
  `check`, `gen` and `build` agree on `@cfg`.
- `--feature NAME` (repeatable) and `--no-default-features` are accepted by
  `build`, `gen`, `check`, `make` and `test`. Default features come from
  `features = ["..."]` in `loi.zon`/`loi.toml`.
- `loi make` passes the resolved set to the build script and its child builds
  through `LOI_FEATURES` and `LOI_NO_DEFAULT_FEATURES`.
- `build_config_hash` mixes the sorted feature set, so switching features
  invalidates every cached object; `module_interface_hash` still hashes every
  declaration's `@attributes`, so ABI-affecting edits invalidate dependents.
- The checker/monomorphizer stage cache key (`semantic_stage_key`) also mixes
  the sorted feature set: a checked program is only valid for the feature set
  it was checked with.
- `loi make` does not rely on the child build alone. `build::config` copies the
  resolved `LOI_FEATURES` names into `BuildConfig.features`, `cache_hash_config`
  hashes them, and the build-script manifest is therefore invalidated when the
  set changes. Without this, `loi make` reported "up to date" and reused an
  artifact built with a different feature set.

## Not implemented (documented, not simulated)

- **`comptime if`** for declarations/imports. The language has `comptime`
  values and expanded code, but no conditional-expression form that drops a
  branch before checking. Implementing it correctly needs a pre-resolution
  branch evaluator plus inactive-branch AST retention; `@cfg` covers the target
  selection use case meanwhile.
- **Per-dependency feature selection.** Features are a project-level set; the
  package manifest does not yet turn a dependency's optional features on or
  off.
- **Windows GUI startup wrapper and linker subsystem.** `@entry(windows_gui)`
  is rejected with an error, because the C backend does not yet emit a
  `WinMain` wrapper or pass `/SUBSYSTEM:WINDOWS` to the linker. Do not claim a
  GUI executable.
- **Target-specific calling-convention validation** (e.g. `stdcall` only on
  32-bit x86 Windows). The vocabulary is validated; the backend emits the
  attribute and the C compiler/linker reports incompatibility.
- **`@cfg` on imports.** The loader resolves imports before the filtered
  program exists, so an attribute on an import is rejected.

## Tests

New `tests/attributes.rs` (36 tests) covers parser shapes, checker validation,
deprecation/nodiscard warnings, `@cfg` activity/inactivity and branch
collision, C emission of inline/noinline/cold/packed/export_name/stdcall, a
strict C11 compile of the generated code, an `-O0` link of an `@inline` flow,
LLVM export and optimization attributes, and LSP completion.

Regression runs in this session:

| Suite | Result |
|---|---|
| `cargo check --all-targets` | pass |
| `tests/lexer.rs` | 11 passed |
| `tests/parser.rs` | 50 passed |
| `tests/pretty.rs` | 25 passed |
| `tests/checker.rs` | 195 passed, 1 pre-existing failure (`rejects_negative_constant_slice_indexes`, message wording; see `AUDIT.md`) |
| `tests/codegen.rs` | 120 passed |
| `tests/completion.rs` | 17 passed |
| `tests/lsp.rs` | 19 passed |
| `tests/attributes.rs` | 36 passed |
| `tests/llvm.rs` | 61 passed, 3 environment failures (no `clang` in the sandbox) |
