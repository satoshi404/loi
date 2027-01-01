# Loi Compiler — Decisions

Short index of active decisions. Implementation details live in the code
(`//!` and `///` comments and `// TODO(área):` markers); the project rules live
in [`AGENTS.md`](../AGENTS.md), and the canonical surface lives in
[`SINTAXE.md`](../SINTAXE.md).

| Date | Decision | Status | Details |
|------|----------|--------|---------|
| 2026-12-28 | Pausar a evolução do backend LLVM: o C11 é o único backend em evolução até estar completo; depois o LLVM é elevado à paridade. | Superseded by [LLVM parity](DECISIONS.md#llvm-parity) | [details](DECISIONS.md#llvm-paused) |
| 2027-01-01 | Iniciar a paridade do LLVM pelo suporte a `async flow`/`await` (helpers pthread, task e await equivalents ao C11). | Active | [details](DECISIONS.md#llvm-parity) |
| 2027-01-01 | Payload-free choice variants are values (`Name.Variant`); generic choices with unit variants are checked and lowered by the C11 backend. | Active | [details](DECISIONS.md#unit-choice-variants) |
| 2027-01-01 | LLVM parity: payload-free choice variants (construction, `is`, equality, globals and generic choices). | Active | [details](DECISIONS.md#llvm-unit-choices) |
| 2027-01-01 | LLVM parity: generic choices with payload and callbacks with slices (deep clone of choice payloads, slice callback ABI). | Active | [details](DECISIONS.md#llvm-choice-payload-callbacks) |
| 2027-01-01 | LLVM parity: shape slice elements with fixed arrays, callbacks and `cstr` fields; user variadics and first-class arrays confirmed in both backends. | Active | [details](DECISIONS.md#llvm-shape-slice-fields) |
| 2027-01-01 | Async/await: modelo thread + `Task<T>` + `await` (join bloqueante); C11 e LLVM implementados. | Active | [details](DECISIONS.md#async) |
| 2027-01-01 | Generic choices: parser, monomorphizer, checker and C11 codegen accept `choice Name<T>` with payload and payload-free variants and `Name<T>.Variant` references. | Active | [details](DECISIONS.md#generic-choices) |
| 2026-12-18 | Generic choices: parser and monomorphizer accept `choice Name<T>`; checker and codegen for unit variants and `Name<T>.Variant` are still open. | Superseded by [unit choice variants](DECISIONS.md#unit-choice-variants) | [details](DECISIONS.md#generic-choices) |
| 2026-12-17 | Raw `ptr<T>` operations need `unsafe`/`protect`; no hidden runtime null, bounds or lifetime checks. | Active | [details](DECISIONS.md#raw-ptr) |
| 2026-12-26 | Stdlib and bindings use `extern flow` + `ptr<T>`; `stdlib/ffi_wrap.c` is the single remaining manual C wrapper. | Active | [details](DECISIONS.md#zero-shim-ffi) |
| 2026-12-05 | FASE 7 e FASE 8: `build::model` and `build::runner` drive `loi make`; legacy `BuildPlan` remains supported. | Active | [details](DECISIONS.md#build-model) |
| 2026-12-28 | Current release and implementation status is the Fase 0 baseline recorded in `AGENTS.md` and `.opencode/skills/testar-sempre/SKILL.md`. | Active | [details](DECISIONS.md#baseline) |

<a id="unit-choice-variants"></a>
## Payload-free choice variants

A choice variant without `: Type` carries only its tag. It is written
`Name.Variant` as a value (not a call), tested with `is`, and cannot be read as
a payload. Generic choices are monomorphized before checking, so
`choice Option<T> { Some: T, None }` works with explicit type arguments. The
LLVM backend reports these variants as unsupported until it reaches C11
parity.

<a id="llvm-paused"></a>
## Backend direction — C11 first, LLVM paused (superseded)

The C11 backend remains the semantic oracle. This pause decision was
superseded on 2027-01-01: LLVM parity now proceeds in phases, starting with
async/await. New C11 work stays first when the backends diverge, and LLVM
parity catches up in explicit phases.

<a id="async"></a>
## Async/await — thread + Task<T>

The surface is `async flow` (an effect modifier), calls returning `Task<T>`, and
`await expr` producing `T`. The chosen model is one thread per call with a
blocking join. `Task<T>` is move-only and cannot be named in source. First-phase
restrictions: `<-` non-variadic parameters and a non-void return restricted to
copyable handles/scalars (`i8`–`u64`, `f32`, `f64`, `bool`, `mark`, `callback`,
`cstr`, `opaque`, `ptr<T>`); no `extern`, `comptime`, `main`, `protect` or
`alloc` async flows; no allocation in the caller arena; no `await` inside
`comptime`. Awaiting frees the result buffer and the task/argument block. C11
codegen is implemented (`pthread_create`/`pthread_join`), and the LLVM backend
has matching async/await support (pthread on POSIX targets and MinGW winpthreads
on Windows; wasm32 still rejects async).

<a id="llvm-parity"></a>
## LLVM parity — start with async/await

LLVM parity starts with `async flow` and `await`, matching the C11 thread +
`Task<T>` model. The LLVM backend emits per-flow internal spawn/entry helpers,
declares `pthread_create`/`pthread_join`, stores the result in a task block and
frees the task and result on `await`. Windows builds use the MinGW pthread
runtime; wasm32 targets still reject async until a thread runtime exists for
them. Slice and callback parameters cross the platform C ABI (Microsoft x64
passes `%LoiSlice` records by reference and uses internal C-ABI thunks for
slice callbacks). Follow-up parity phases added payload-free choice variants,
generic choices with payload, callbacks with slices, shape slice elements with
fixed-array or callback fields, user variadics and first-class fixed arrays.
Remaining C11 edges stay on the LLVM parity roadmap in later phases.

<a id="generic-choices"></a>
## Generic choices

The parser, AST, formatter and monomorphizer accept `choice Name<T>` with
payload and payload-free variants and explicit `Name<T>.Variant` references.
The checker and both the C11 and LLVM codegen accept both kinds of variants.
LLVM builds a payload-free variant with only the tag and a zeroed backing array.

<a id="llvm-unit-choices"></a>
## LLVM payload-free choice variants

The LLVM backend lowers `Choice.Variant` to `{ i32 tag, [N x iW] zeroinitializer }`
for locals, calls and globals. `is` compares the tag and equality compares the
tag plus the active payload, matching the C11 backend. Generic choices are
monomorphized before lowering, so `Option<i32>.Nil` and `Option<i32>.Some(7)`
share the same representation.

<a id="llvm-choice-payload-callbacks"></a>
## LLVM generic choices with payload and callbacks with slices

Generic choices are monomorphized before lowering, so payload variants use the
same tagged aggregate as payload-free variants for locals, globals, parameters
and returns. Choices whose variants own slices (generic or not) emit a clone
helper that switches on the tag and deep-copies the active payload, including
nested arrays and shapes; `ptr` callback payloads avoid invalid `ptr*` bitcasts
and compare/read through the opaque pointer representation. Callback signatures
with slices lower to the opaque C function-pointer ABI: `%LoiSlice` parameters
and results match the C `LoiSlice` struct on the platform ABI. Runtime parity
tests cover slice callbacks passed directly, returned from callbacks, stored in
shapes and stored in choice payloads, against the C11 backend with a C shim.

<a id="llvm-shape-slice-fields"></a>
## LLVM shape slice elements with array and callback fields

Shapes stored in slices may contain fixed-array, callback and `cstr` fields in
addition to scalars, slices, choices and nested shapes. LLVM lays out those
fields with the C11 struct rules, copies pointer and array fields by value in
clone helpers, and compares arrays field-wise. Runtime parity tests cover
clone and equality for shape slices with array fields and callback calls for
shape slices with callback fields. User variadics and first-class fixed arrays
are verified in both backends and are no longer open parity items.

<a id="raw-ptr"></a>
## Raw pointers

`ptr<T>` is raw and nullable. `unsafe`/`protect` gates raw operations; there are
no runtime null, bounds or lifetime checks.

<a id="zero-shim-ffi"></a>
## Zero-shim FFI

The standard library and generated bindings call C through `extern flow` with
`ptr<T>`. `stdlib/ffi_wrap.c` is the single manual wrapper left, only where C
names or types cannot be expressed directly.

<a id="build-model"></a>
## Declarative build model (FASE 7 and FASE 8)

`build::model` and `build::runner` drive `loi init` and `loi make` through the
graph, cache and executor. The legacy `BuildPlan` in `stdlib/build.loi` remains
importable and supported.

<a id="baseline"></a>
## Reconstruction baseline

The reconstruction starts from version `2.1.0`. The Fase 0 baseline is:
`cargo build` ok; `cargo test --no-fail-fast` 48 suites ok and 23 failing;
`cargo clippy --all-targets` 80 warnings; `cargo fmt --check` fails in
`src/imports.rs`; LLVM examples cannot be validated without `clang`.
