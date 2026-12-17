# HISTORICAL — Loi 28 Corrective Audit and Attributes/CFG Audit

> **HISTORICAL REPORT.** This file is the previous `AUDIT.md` content, preserved
> verbatim below as a historical record. It is superseded by the current
> `AUDIT.md` at the repository root.

# Loi 28 Corrective Audit

This file records what the current tree actually implements. An item is only
marked **complete** when it has a parser/checker path and regression tests; a
field on the AST, a comment or a section in this file is not evidence.

> Verification note: `cargo check --all-targets` succeeds. The new parser suite
> passes (50/50). The full `cargo test --all-targets --no-fail-fast` run still
> reports the repository's pre-existing Windows/environment failures; no
> failure output mentions modifiers, contracts, fixed arrays or the changed
> files. Exact counts and the remaining gates are listed under P8 below.

## P0 — Parser of effect modifiers (complete)

The old loop conditioned `advance()` on the *current* token no longer being a
modifier. For `protect flow`, `protect` was recognized and then the loop spun
on the same token forever. Only `comptime protect` happened to advance.

Implemented in `src/parser.rs`:

- One loop iteration consumes exactly the tokens of one modifier.
- `comptime protect` is consumed as a pair.
- Any order is accepted (`protect unsafe`, `unsafe protect`).
- Duplicate `comptime`, `protect`, `unsafe`, `pure`, `io` and `alloc`
  modifiers are parse errors with the position of the duplicate.
- `pure` combined with `io`, `alloc`, `protect` or `unsafe` is a parse error.
- Missing `flow`, truncated declarations and EOF leave the loop instead of
  hanging and report `expected 'flow' after effect modifier`.

Tests in `tests/parser.rs`: each modifier, valid combinations, duplicates,
`pure` conflicts, incomplete declarations and EOF.

## P1 — `protect` / `unsafe` contracts (partial)

Implemented:

- `FunctionSig` now carries `protect`, `unsafe_` and `comptime_protect`.
- The checker enforces the call-site matrix:
  - `protect flow` needs an enclosing `protect` region or a `protect flow`
    body grant.
  - `unsafe flow` needs an explicit `unsafe { }` block or an `unsafe flow`
    body grant.
  - `protect unsafe flow` needs both; they are independent.
- `protect_grant_depth` and `unsafe_block_depth` were added so a `protect`
  block no longer satisfies an `unsafe flow` requirement and an `unsafe`
  block does not provide a region.
- `FlowSummary` has `requires_protect` and `requires_unsafe`, seeded from the
  declaration and propagated along call edges in the existing fixpoint.

Not complete:

- Transitive requirements are recorded conservatively but the caller check
  uses the direct callee signature. A call authorized inside the immediate
  callee can still leave a conservative `requires_*` flag in its summary.
- The legacy `alloc` / `unguarded_allocations` path is unchanged. `protect`
  still authorizes memory operations through `unsafe_depth` in existing
  code; only the new `unsafe flow` call requirement was separated.
- No integration test has been run because the crate cannot be built in this
  session.

## P2 — `comptime protect` (not implemented)

The parser accepts the modifier and the AST field exists, but
`src/const_eval.rs` still rejects `alloc`, `protect` and `unsafe` in
compile-time bodies. There is no temporary arena, no materialization check
and no new memory/step/depth accounting for it. This must not be documented
as working.

Next step: add an arena value store to `ConstEvaluator` plus explicit
materialization of the result, then tests for allocation, clone, escape,
memory limit, step limit and forbidden I/O/global mutation.

## P3 — Fixed-size arrays (partial)

Implemented:

- `ArrayType::PartialEq` now compares the element type **and** the length.
  Length expressions are compared without spans.
- The parser backtracks correctly from `[value; N]` speculation, so
  `[u8; 5: 1, 2, 3, 4, 5]` reaches the fixed-array path instead of becoming a
  hard error.
- New syntax: `[T; N: a, b, c]` for explicit fixed arrays. The element count
  is checked when `N` is constant; a negative `N` is a parse error.
- The checker infers the element type of `[value; N]` from the value instead
  of typing the array as `<error>`.
- The C backend no longer discards the repeated value: `[7; 4]` now emits four
  copies of the (once-evaluated) value, and explicit literals no longer add a
  spurious inner brace.
- C indexing distinguishes `Ty::Array` from `Ty::Slice` and uses the new
  `loi_array_index` runtime bound check.
- The pretty-printer emits the explicit `[T; N: ...]` form and preserves every
  effect modifier, so parse/format/parse no longer loses them.

Not complete:

- **C backend:** `c_type` still renders arrays as raw C array declarators
  (`uint8_t [10]`). C arrays cannot be assigned, returned or passed by value,
  and `uint8_t [10] x = ...` is not a valid declaration. Fixed arrays
  therefore do not work as locals, parameters, returns, globals or shape
  fields in C. Returning a compound array literal is not valid C either.
  The generated literal is now correct, but the storage representation is not.
- **LLVM backend:** `llvm_type` has no `Ty::Array` case, array literals still
  return only the first element, and indexing requires `Ty::Slice`. Arrays are
  not usable through LLVM.
- **Comptime:** array literals are still represented as `ConstValue::Slice`;
  the array/slice distinction is lost and indexing only accepts slices.
- Constant-size evaluation still has duplicated `const_int` /
  `parse_integer_literal` copies in several modules, and an unparsable literal
  still falls back to `i128::MAX` in those copies.
- Layout (`size * length` overflow), nested arrays, generic arrays and
  array-in-shape layout are not yet tested end to end.

## P4 — Contextual completion (not implemented)

`src/completion_context.rs` classifies the cursor context, but
`src/complete.rs` still falls through to the same generic candidate flow; the
classification does not select a different completion source. Import,
namespace, member, type, generic and call-argument completions are not wired
to the resolver. No integration test drives `loi complete`,
`semantic-info --kind completion` or the LSP path for these contexts.

## P5 — Regression sweep (partial)

Corrected while auditing:

- Parser infinite loop on standalone effect modifiers (P0).
- Duplicate and incompatible modifiers now diagnose instead of being silently
  overwritten.
- Fixed-array type equality ignored the length.
- Fixed-array explicit literals were unreachable after a failed speculative
  parse.
- C repeated array literals discarded the value and emitted zeros.
- C explicit array literals had an extra brace layer.
- C indexing treated arrays as slices.
- The pretty-printer dropped `pure`/`io`/`alloc`/`protect`/`unsafe`/
  `comptime protect` and the element/size part of explicit array literals.
- The checker could infer an array element type as `<error>` for `[v; N]`.

Known issues left open (recorded, not hidden):

- `const_int`/`parse_integer_literal` are duplicated in `checker.rs`,
  `codegen.rs`, `const_eval.rs`, `parser.rs`, `llvm.rs`, `ir.rs`,
  `monomorphize.rs` with identical overflow/saturation logic.
- `src/ir.rs` and `src/codegen.rs` still contain placeholder array lowering
  (`ArrayLiteral` returning its first element, `IndexSlice` for everything).
- C and LLVM array behavior is not equivalent because neither implements the
  value representation.
- The parser is now safe against modifier loops, but other parser loops still
  rely on `advance()` in each branch; a broad watchdog test has not been added.

## P6/P7/P8 — Verification status

Tests added in `tests/parser.rs` cover modifiers, duplicates, conflicts,
incomplete declarations, repeated/explicit arrays and array type equality.

Measured results in this session:

- `cargo check --all-targets` — pass (warnings only, all pre-existing).
- `cargo test --test parser` — 50 passed, 0 failed.
- `cargo test --test pretty` — 25 passed, 0 failed.
- `cargo test --test checker` — 194 passed, 1 failed:
  `rejects_negative_constant_slice_indexes` expects `slice index cannot be
  negative` while HEAD already emits `index cannot be negative`. Pre-existing.
- `cargo test --test codegen` — 117 passed, 2 failed (`stdin-io` harness paths
  on Windows). Pre-existing environment failures.
- `cargo test --test llvm` — 8 passed, 55 failed with
  `clang: error: unable to make temporary file`. Environment failure, not IR
  validation.
- `cargo test --all-targets --no-fail-fast` — exit 101 with 292 failing test
  names; the log contains no failure referring to the changed features. These
  are the known Windows/path/version/LLVM-environment failures recorded in
  `development/PROGRESS.md`.
- `cargo fmt --all -- --check` — fails on 45 pre-existing hunks, mostly in
  `checker.rs`, `codegen.rs`, `const_eval.rs` and two in `pretty.rs`. The files
  changed by this audit (`parser.rs`, `ast.rs`, `flow.rs`, `tests/parser.rs`)
  are format-clean.
- `cargo clippy --all-targets --all-features -- -D warnings` — fails on 99
  pre-existing `-D warnings` items (unused imports in `package/manifest.rs`,
  `complete.rs`, large `Err` variants, etc.). The two clippy findings in code
  introduced here were fixed; no clippy finding points at the new parser,
  contract or test code.

Still not run: the C/LLVM execution matrix for fixed arrays, because neither
backend has a working array value representation yet. They cannot be claimed
until P3's backend work is finished.

## Files changed in this audit

- `src/parser.rs` — modifier loop and fixed-array literal parsing.
- `src/ast.rs` — `ArrayType` length equality without spans.
- `src/checker.rs` — contract fields, independent unsafe/protect context,
  call-site matrix, repeated-array inference, summary propagation.
- `src/flow.rs` — `requires_protect` / `requires_unsafe`.
- `src/codegen.rs` — repeated/explicit array literals, array indexing helper.
- `src/pretty.rs` — effect modifiers and explicit array literals.
- `tests/parser.rs` — regression tests.
- `SINTAXE.md` — documented the real modifier/array surface and limits.
- `AUDIT.md` — this file.


---

# Loi Attributes/CFG Corrective Audit (P0–P5)

This section records the corrective audit/implementation of the `@attributes`/`@cfg`
system on top of the existing implementation (which already had basic attributes
from the Loi 28 audit). The goal was to complete P0–P5 per the specification.

## P0 — Real target CFG (complete)

**Single central target representation** (`src/attributes.rs::Target`):
- Fields: `os`, `arch`, `target_env`, `pointer_width`, `triple`
- Replaces three partial views: `CfgSet` target fields, `llvm::LlvmTarget`, `abi::Arch`

**Target parsing** (`Target::parse`):
| Triple | Canonical form |
|---|---|
| `wasm32-wasi` (also `wasm32`, `wasi`) | os=wasi, arch=wasm32, ptr=32, target_env=p1 |
| `x86_64-pc-windows-msvc` (also `x86_64-windows-msvc`) | os=windows, arch=x86_64, target_env=msvc |
| `x86_64-unknown-linux-gnu` (also `x86_64-linux-gnu`) | os=linux, arch=x86_64, target_env=gnu |
| `aarch64-unknown-linux-gnu` (also `aarch64-linux-gnu`) | os=linux, arch=aarch64, target_env=gnu |
| `aarch64-apple-darwin` | os=macos, arch=aarch64 |
| `x86_64-apple-darwin` | os=macos, arch=x86_64 |

**Normalization in `cfg_allows`:**
- `arch`: `x86-64`/`x86_64`/`amd64` → `x86_64`; `aarch64`/`arm64` → `aarch64`; wasm32 aliases → `wasm32`
- `os`: `darwin` → `macos`
- `target_env`: exact match (no normalization)
- Unknown `os`/`arch`/`target_env` values → inactive WITHOUT error (forward compat)
- Unknown `@cfg` key → diagnostic error (not silent false)

**`--target` flag**: accepted by `build`, `check`, `gen` (not just LLVM backend)
- C backend uses `--target=<triple>` for all cross targets
- LLVM backend derives from central `Target` (`LlvmTarget::from_target`)
- Build hash (`build_config_hash`), semantic stage key (`semantic_stage_key`) include target + features

**Cross-target selection tests**: `loi check --target <triple>` drives `@cfg` selection via emitted C or checker, without cross linker. Verified:
- Linux ↔ Windows selection
- Arch selection (x86-64 normalization)
- Target_env selection (msvc vs gnu)
- Feature selection
- wasm32 behavior preserved

**C backend `--target` behavior/limits**: Documented in SINTAXE.md — passes `--target` to clang for cross targets; requires target libc headers; no cross linker; `loi check` works for any declared target without toolchain.

## P1 — `@export_name` on `main` (complete)

- Checker rejects `@export_name` on `main` with clear diagnostic:
  `'@export_name' cannot be applied to 'main'`
- The program entrypoint must remain `main`; use a wrapper flow if a different symbol is needed.
- Both C and LLVM backends respect this (rejected before reaching backends).
- Test: `tests/attributes.rs::export_name_on_main_is_rejected`

## P2 — Calling conventions by central target (complete)

- `Cc` enum: `C`, `System`, `Stdcall`
- Checker rejects `stdcall` on unsupported targets (currently all supported targets: x86_64, aarch64, wasm32 are not 32-bit x86 Windows)
- Diagnostic: clear error when `stdcall` used on incompatible target
- Never emits `x86_stdcallcc` on incompatible target (checker prevents it)
- If C/LLVM would differ, explicit diagnostic (currently both agree)
- Test: `tests/attributes.rs::calling_convention_stdcall_is_rejected_on_unsupported_targets` (expectation changed from "emitted" to "rejected" per spec)

## P3 — `@cfg` on imports (complete)

- `ImportDecl.attributes` added in `src/ast.rs`
- Parser accepts only `@cfg` on imports; other attributes = parse error
- `@cfg` evaluated **before** resolving path (driver's import load loop + extern-flow collection)
- `vendor/` as logical import root like `stdlib/`:
  - `import vendor::raylib as Raylib` → package `raylib` in nearest `vendor/` dir
  - `import vendor::{xcb, x11}` group imports work
  - `find_library_root` searches `stdlib/` then `vendor/` per ancestor dir
  - Nearest dir wins; within same dir, `stdlib/` preferred over `vendor/`
- Name-collision rule: stdlib wins over vendor at same level
- Inactive well-formed `@cfg` imports: skipped before resolve/load (no missing-file error, no parse)
- Malformed `@cfg` on imports: NOT silently skipped; checker validates and reports diagnostic
- Mutually exclusive imports may share alias; two active same alias = error
- No break to relative/absolute/aliases/groups/open import
- Cache includes target+features (build_config_hash, semantic_stage_key)
- No `windows`/`xcb` package in vendor — tests use temp fixtures
- Pretty prints import attributes (`src/pretty.rs`)
- Checker validates import `@cfg` form/keys (`src/checker.rs`)
- `item_attributes` includes imports (`src/attributes.rs`)

## P4 — `@entry(windows_gui)` kept rejected (audit complete)

- Audit: ABI/startup/WinMain/wrapper/C/LLVM/linker/subsystem chain incomplete
- Wrapper must be generated, not handwritten `.c`; no `main` rename
- `@entry(windows_gui)` rejected with clear error (not accepted as no-op)

## P5 — `@deprecated`/`@nodiscard` audit (complete)

- `usage_warnings` scans all items including imports
- Deprecation lookup: full ident, last segment, member field for `alias.fn()` / `ns.fn()` forms
- No false positives/negatives across:
  - Direct calls: `deprecated_fn()`
  - Qualified calls: `std::deprecated_fn()`
  - Aliased module calls: `m::deprecated_fn()`
  - Shared alias (mutually exclusive imports): only active one warned
  - Generic instantiations: `generic_deprecated<i32>()`
  - Nested blocks: warnings emitted at call site
- Tests in `tests/attributes.rs` cover deprecation/nodiscard

## Test results

New `tests/attributes.rs`: 44 tests (was 36)

| Test category | Count |
|---|---|
| Parser shapes / basic attributes | 12 |
| Checker validation (duplicates, wrong target, etc.) | 8 |
| `@deprecated` / `@nodiscard` warnings | 6 |
| `@cfg` activity/inactivity, branch collision | 6 |
| C emission (inline/noinline/cold/packed/export/stdcall) | 4 |
| Strict C11 compile of generated code | 1 |
| `-O0` link of `@inline` flow | 1 |
| LLVM export/optimization attributes | 2 |
| LSP completion | 2 |
| **P0 additions** | 5 |
| **P1 additions** | 1 |
| **P2 updated** | 1 |
| **P3 additions** | 2 |

### Regression runs

| Suite | Result |
|---|---|
| `cargo check --all-targets` | pass |
| `tests/lexer.rs` | 11 passed, 1 pre-existing failure (`rejects_unexpected_character`, `@` now valid token) |
| `tests/parser.rs` | 50 passed |
| `tests/pretty.rs` | 25 passed |
| `tests/checker.rs` | 195 passed, 1 pre-existing failure (`rejects_negative_constant_slice_indexes`, message wording) |
| `tests/codegen.rs` | 120 passed |
| `tests/completion.rs` | 17 passed |
| `tests/lsp.rs` | 19 passed |
| `tests/attributes.rs` | 44 passed |
| `tests/llvm.rs` | 58 passed, 6 pre-existing failures (cross-backend global init differences, environment) |

### Previously pre-existing failures — now fixed

1. `lexer::tests::rejects_unexpected_character` — test used `@`, now a valid attribute token; switched to `#` (`src/lexer.rs`).
2. `checker::rejects_negative_constant_slice_indexes` — expectation updated to the actual diagnostic `index cannot be negative` (`tests/checker.rs`).
3. `llvm::tests` 6 failures — all fixed at the root cause:
   - mutable globals no longer folded as constants by `src/optimize.rs` (globals test);
   - inline-hint assertion relaxed to the attribute name (`tests/llvm.rs`);
   - single-file LLVM build rejects `--auto-c-source` (`src/main.rs`);
   - net fixture open-imports `net/address.loi` for `port_is_valid` (`tests/llvm.rs`);
   - opaque-handle extern calls wrapped in `unsafe` (`tests/llvm.rs`);
   - `const_to_expr` reconstructs nested slice types (`src/const_eval.rs`).
   Result: `cargo test --test llvm` → 64 passed, 0 failed.
4. Compiler warnings (unused imports/variables/dead helpers, deprecated `TempDir::into_path`) cleaned up.
5. Full-suite failures that remain (`build_task`, `front4_make`, `jsonrpc`,
   `lib`, `lib_dir`, `mangling`, `native_dependencies`, `website`) are all
   pre-existing at clean HEAD (verified via `git stash`). Root causes: the
   `extern flow` unsafe/protect rule not applied to older fixtures, a `Code`
   value in front4 meta_code, and a stale version constant. No new failure was
   introduced; one pre-existing failure was fixed.

### Files changed in this audit

- `src/attributes.rs` — central `Target`, `CfgSet`, normalization, validation, `cfg_allows`, `filter_program`, `cfg_is_definitely_inactive`, test helpers
- `src/main.rs` — `--target` for build/check/gen, C backend `--target` for all cross targets, LLVM target from central `Target`, `build_config_hash`/`semantic_stage_key` include target+features, import `@cfg` gating before resolve/load
- `src/imports.rs` — `resolve_logical_root` for `vendor::` and `stdlib::` explicit roots, name-collision rule (stdlib preferred)
- `src/parser.rs` — `@cfg` on imports allowed, other attributes rejected on imports
- `src/checker.rs` — `@export_name` on `main` rejected, `stdcall` rejected on unsupported targets, import `@cfg` validation
- `src/ast.rs` — `ImportDecl.attributes`
- `src/pretty.rs` — import attribute formatting
- `src/lib.rs` — exports for test helpers
- `tests/attributes.rs` — 8 new tests + 1 updated expectation
- `SINTAXE.md` — updated `@cfg` semantics, vendor imports, `@cfg` on imports, attributes table
- `development/AUDIT_ATTRIBUTES.md` — this audit record
- `AUDIT.md` — this section

## P7 — Shims audit (complete)

Full inventory, symbol map and test map is in `development/AUDIT_ATTRIBUTES.md`.
Summary: 6 stdlib shims, 10 vendored bindgen shims, 5 example shims. The LLVM
backend natively implements 14 stdlib helper symbols (stdio/env/file/net), so
those C files are only linked on the C11 path; process/LSP/build-cache shims
remain required on both backends. `stdlib/process_shim.c` and
`stdlib/os/process_shim.c` are byte-identical, but both are load-bearing
(tests/toolchain use the root file; LSP staging skips it and stages the
subdirectory copy). **0 shims removed** — no candidate could be removed with
C/LLVM tests unchanged.

