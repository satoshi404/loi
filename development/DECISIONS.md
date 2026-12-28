# Loi Compiler — Decisions

Short index of active decisions. Implementation details live in the code
(`//!` and `///` comments and `// TODO(área):` markers); the project rules live
in [`AGENTS.md`](../AGENTS.md), and the canonical surface lives in
[`SINTAXE.md`](../SINTAXE.md).

| Date | Decision | Status | Details |
|------|----------|--------|---------|
| 2026-12-28 | Pausar a evolução do backend LLVM: o C11 é o único backend em evolução até estar completo; depois o LLVM é elevado à paridade. | Active | [details](DECISIONS.md#llvm-paused) |
| 2026-12-18 | Generic choices: parser and monomorphizer accept `choice Name<T>`; checker and codegen for unit variants and `Name<T>.Variant` are still open. | Active | [details](DECISIONS.md#generic-choices) |
| 2026-12-17 | Raw `ptr<T>` operations need `unsafe`/`protect`; no hidden runtime null, bounds or lifetime checks. | Active | [details](DECISIONS.md#raw-ptr) |
| 2026-12-26 | Stdlib and bindings use `extern flow` + `ptr<T>`; `stdlib/ffi_wrap.c` is the single remaining manual C wrapper. | Active | [details](DECISIONS.md#zero-shim-ffi) |
| 2026-12-05 | FASE 7 e FASE 8: `build::model` and `build::runner` drive `loi make`; legacy `BuildPlan` remains supported. | Active | [details](DECISIONS.md#build-model) |
| 2026-12-28 | Current release and implementation status is the Fase 0 baseline recorded in `AGENTS.md` and `.opencode/skills/testar-sempre/SKILL.md`. | Active | [details](DECISIONS.md#baseline) |

<a id="llvm-paused"></a>
## Backend direction — C11 first, LLVM paused

The C11 backend is the active evolution path and semantic oracle. The LLVM
backend stays in the contract and in its existing tests, but new features are
not written twice. After C11 is complete, LLVM is brought to parity.

**Reason:** two backends evolving together force every feature to be rewritten
twice.

<a id="generic-choices"></a>
## Generic choices — stage 1

The parser, AST, formatter and monomorphizer accept `choice Name<T>` with unit
variants and explicit `Name<T>.Variant` references. The checker and codegen
for those forms are the next steps.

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
