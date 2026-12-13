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
