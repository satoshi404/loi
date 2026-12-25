# Loi — Master Plan

This file is the single source of truth for the evolution of Loi. It replaces the scattered audit/roadmap/progress notes now archived in `development/archive/HISTORY.md`. Read `SINTAXE.md` for the language surface and `development/LOI_SPEC.md` for the formal spec.

## 1. Goal

Make Loi a clean, robust systems language with no gaps in the middle:

- A tidy file structure with few `.md` files (historical notes archived).
- Fix the verified limitations (see section 4).
- Absorb good ideas from `flow` and `goose` (section 5).
- First-class pointer and low-level support (section 6).
- Remove C shims by writing the standard library in Loi over `extern flow` + pointers (section 7).

## 2. Reference languages (in the workspace)

- `../flow` — Flow: modules as namespaces, capabilities, attributes, bitstruct/union, `low`/`gate`, atomics, asm, no C shims (std/rt holds libc primitives in Flow over `extern c`).
- `../goose` — Goose: no heap, data stacks, stable references, relative links, enums in two sizes, returns across calls, threads with no shared memory, compiles to one C file.

## 3. Current state (summary)

- Compiler: Rust, C11 default + LLVM IR. Parser, checker, monomorphizer, codegen.
- Pointers `ptr<T>` with 5 intrinsics (`addr_of`, `deref`, `ptr_offset`, `ptr_is_null`, `ptr_null`) already implemented in both backends.
- `loi init` + `loi make` now works on Windows (process shim made platform-aware).
- Shims remain: `os`, `net`, `process`, `stdio`, `lsp`, `os/process`.

## 4. Limitations to fix (from LOI_EVOLUTION_AUDIT / ROADMAP)

1. No generic `choice`; choice payloads cannot hold slices.
2. `pure` does not classify I/O intrinsics.
3. LLVM gaps: single-file exe only; some flags rejected.
4. `--emit-asm` disabled.
5. No allocator trait / region / pool beyond `protect`.
6. No module interfaces (`.lmi`) / incremental compilation.
7. No `loi add` package manager beyond local.

## 5. Ideas to absorb from flow and goose

From flow:
- Modules as namespaces with `export`/re-export; capabilities passed in brackets.
- Attributes with semantics (`@inline`, `@packed`, `@align`, `@repr(C)`, `@c_name`, `@deprecated`, `@must_use`).
- Bitstruct and union as native constructs.
- `low { }` / `low fn` for raw memory and intrinsics; `gate` to turn `raw<T>` into checked `ptr<T>`.
- Atomics and `@asm`.
- No C shims: stdlib written in the language over `extern c`.

From goose:
- Stable references that survive growth.
- Relative links narrower than pointers.
- Variable-size enums.
- In-place construction guarantee.
- Returns across multiple calls (`return E from f`).
- Threads with no shared memory via typed queues.

## 6. Pointers and low-level

Already present: `ptr<T>`, casts, `addr_of`/`deref`/`ptr_offset`/`ptr_is_null`/`ptr_null`. Next:

- Non-null pointers (`ptr!<T>` or `Option<ptr<T>>`).
- Bounds-checked pointer arithmetic / slices as the safe view.
- `low { }` block gating raw operations (adopt from flow) instead of `unsafe { }`.
- Allocator trait: `alloc`, `free`, `resize`, `alloc_zeroed`.
- Region/pool allocators and `drop` for owned pointers.
- Escape tracking for raw pointers.

## 7. Shim removal strategy

Goal: every stdlib module builds with `--backend llvm` without `--c-source`. Approach (one module at a time, parity verified against C11):

1. For each shim, identify the C primitives it uses.
2. Declare them as `extern flow` (or `extern c`) with `ptr<T>`/`opaque` types.
3. Reimplement the logic in Loi, using `low { }` for raw memory.
4. Add parity tests in `tests/llvm.rs`.
5. Delete the shim file and update docs.

Order: `stdio` (already LLVM-direct) -> `os` env/file/time -> `net` -> `process` -> `lsp`.

## 8. Documentation consolidation

- Historical notes moved to `development/archive/HISTORY.md`.
- Keep: `README.md`, `SINTAXE.md`, `development/LOI_SPEC.md`, `development/ROADMAP.md`, `development/CONTRACTS.md`, `development/DECISIONS.md`, `development/AGENTS.md`, `development/FRICTION.md`, `development/ideia.md`, `development/PACKAGE_MANAGER.md`, `development/PLAN_LLVM_SHIMS.md`, `development/MUTATION.md`, `development/fix_problems.md`, `development/LEGACY_FLOW.md`, `development/LOI_EVOLUTION_AUDIT.md`.
- Regenerate `website/docs.html` via `tools/sync_examples.py` after each change.

## 9. Immediate next steps

1. Add dedicated pointer tests (`tests/pointers.rs`) covering all 5 intrinsics, casts, FFI round-trip.
2. Fix `pure` I/O classification.
3. Make `os/process_shim.c` Windows-aware (done) and remove the duplicate by including the canonical file.
4. Start shim removal with `os` env/file.
