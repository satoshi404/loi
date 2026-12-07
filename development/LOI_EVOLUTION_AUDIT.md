# Loi Evolution Audit — State of the Compiler as of 2026-12-07

This document is the mandatory **FASE 0** audit before any evolution work begins. It captures the current architecture, implemented features, gaps, bugs, and measurable bottlenecks. All statements are based on inspecting the actual source code, tests, and documentation.

---

## 1. Architecture Overview

### 1.1 Compiler Pipeline

```
Source (.loi)
    ↓
Lexer (src/lexer.rs) → Token stream
    ↓
Parser (src/parser.rs) → AST (src/ast.rs)
    ↓
Expander (src/expand.rs) — quote/unquote/splice expansion, comptime Code templates
    ↓
Module Resolver (src/modules.rs) — imports, visibility, name mangling
    ↓
Checker (src/checker.rs) — 3 passes:
    1. collect names (interfaces, functions, marks, choices, opaques)
    2. resolve signatures & fields
    3. check bodies: ownership, moves, borrows, regions, definite return
    ↓
Monomorphizer (src/monomorphize.rs) — generic instantiation, mangling
    ↓
Optimizer (src/optimize.rs) — basic passes (dead code, constant folding)
    ↓
┌─────────────────────────────────────────┐
│ Backend                                 │
├──────────────────┬──────────────────────┤
│ C11 (src/codegen.rs)                    │
│   - C translation unit                  │
│   - Runtime helpers (arena, slices)     │
│   - Checked arithmetic intrinsics       │
│   - Compile with cc/tcc                 │
├──────────────────┼──────────────────────┤
│ LLVM IR (src/llvm.rs)                   │
│   - Opaque pointers                     │
│   - Same slice ABI {ptr, i64}           │
│   - Runtime helpers in IR               │
│   - Compile with clang -x ir            │
└──────────────────┴──────────────────────┘
```

### 1.2 Key Data Structures

| File | Purpose |
|------|---------|
| `src/ast.rs` | `Program`, `Item`, `Expr`, `Stmt`, `Type`, `FunctionDecl`, `Block` |
| `src/types.rs` | `Ty` enum (I8..U64, Bool, Named, Mark, Choice, Opaque, Callback, CStr, **Ptr**, Slice, Code, Void, Never, IntLiteral, FloatLiteral, Error) |
| `src/checker.rs` | `Checker`, `FunctionSig`, `FlowSummary`, `DataPath`, `ViewLoan`, region tracking |
| `src/codegen.rs` | `Generator` → C text, `LoiSlice` ABI, arena, intrinsics |
| `src/llvm.rs` | `Emitter` → LLVM IR text, same slice ABI, `ptr` type for pointers |
| `src/modules.rs` | `ModuleRegistry`, `ModuleView`, `ResolutionContext`, name mangling |
| `src/monomorphize.rs` | Generic instantiation, mangling, `instantiation_name` |
| `src/ir.rs` | Draft IR (`IrModule`, `IrInst`) — not used by production backends |
| `src/const_eval.rs` | `ConstEvaluator` for globals and comptime expressions |

---

## 2. Implemented Features (Verified by Tests)

### 2.1 Core Language
- **Declarations**: `shape`, `mark`, `choice`, `flow`, `opaque`, globals, imports
- **Parameter directions**: `<-` (in), `->` (out), `<->` (inout), `=>` (return)
- **Ownership**: `give(x)` transfer, `clone(x)` deep copy (recursive for slices), no implicit copies
- **Memory regions**: `protect { }` — bump arena, save/restore offset
- **Linear resources**: `guard x: Type = init { body }` — auto-calls `<snake_case>_release(<-> x)`
- **Views**: `view(xs, start, end)` — zero-copy subslice, lexical loans tracked
- **Comptime**: `comptime flow`, `comptime expr`, `Code` templates, `quote { }`, `unquote(expr)`, `splice expr`
- **Generics**: `shape Vec<T>`, `flow f<T>`, monomorphized at call sites, bounds `T: Clone + Copy + Eq + Ord`
- **Slices**: `[T]` — pointer + length, bounds-checked indexing, capacity table for writable lengths
- **FFI**: `opaque Name` → `void*`, `cstr` → `const char*`, `callback` / `callback(T,...) => R`, `extern flow` with `as c_symbol`
- **Intrinsics**: `len`, `alloc`, `view`, `format`/`fmt::`, `print`/`eprint`/`panic`, `printf`, `read_file`/`read_stdin`/`read_line`/`write_file`, `clock_time`, `sleep_ms`, `sqrt`/`floor`/`ceil`/`pow`/`fabs`/`fmod`, `callback(flow)`, `assert_eq`

### 2.2 Pointers (`ptr<T>`) — Recently Added (2026-12-06)
| Intrinsic | Arity | Safety | Description |
|-----------|-------|--------|-------------|
| `addr_of(place)` | 1 | `unsafe` | `ptr<T>` from a place expression |
| `deref(p)` | 1 | `unsafe` | Lvalue `T` from `ptr<T>` |
| `ptr_offset(p, n)` | 2 | `unsafe` | Pointer arithmetic, returns `ptr<T>` |
| `ptr_is_null(p)` | 1 | **safe** | `bool` — null check |
| `ptr_null<T>()` | 0 + type arg | `unsafe` | Typed null pointer |

- `ptr<T>` has `ComparisonCaps::IDENTITY` (equality only, no ordering)
- Cast rules: `ptr↔ptr`, `ptr↔numeric` (via `uintptr_t`, numeric→ptr requires `unsafe`), `ptr↔opaque`, `ptr↔cstr`
- C backend: `&place`, `*ptr`, `ptr + n`, `ptr == NULL`, `(T*)0`
- LLVM backend: `alloca`/address, `load`/`store`, `getelementptr`, `icmp eq null`

### 2.3 Build System (In-Process, Declarative)
- **`loi init NAME`** → scaffold `src/`, `build.loi`, `.gitignore`, `output/`
- **`loi make`** → compiles & runs `build.loi` (caches runner in `.loi/make-runner`)
- **`build.loi`** uses `build::model` + `build::runner`:
  - Shapes: `Project`, `BuildTarget`, `BuildTask`, `Artifact`, `BuildDependency`, `BuildConfig`, `BuildContext`, `BuildToolchain`, `BuildModule`, `BuildDefine`
  - Flows: `project`, `executable`/`static_library`/`shared_library`/`object`, `add_source`/`add_module`/..., `dependency`, `task`/`asset_dir`/`embed_file`/`test`/`install`/`clean`, `default_target`
- **Graph** (`build/graph.loi`): nodes = targets + tasks + artifacts, edges deduplicated by `(from, to, kind)`
- **Order** (`build/order.loi`): Kahn's algorithm, ties broken by declaration order
- **Cache** (`build/cache.loi`): FNV-1a key over identity, config, source bytes, includes, defines, libs, flags, deps; manifest at `output/.loi-build/<id>.cache`; `needs_build` / `write_manifest` / `invalidate`
- **Multi-object pipeline**: `--obj-dir` forces per-file C emission, parallel compilation via threads, single link step
- **Unity build**: `--unity` merges all sources into one TU (no incremental)
- **LLVM backend**: single-file exe only, multi-file via per-TU IR + object files + link

### 2.4 Standard Library (Explicit Import)
Package roots under `stdlib/`:
- `std.loi` → `num`, `convert`, `str`, `vec`, `slice`, `map`, `hash`, `crc32`, `random`, `ctype`, `fmt`, `color`, `debug`, `iter`
- `core/` → `result`, `option`, `ops`, `mem`, `cmp`
- `math/` → `matrix`, `integer`, `generic`, `float`, `const`
- `os/` → `time`, `stdio`, `process`, `path`, `file`, `env`
- `net/` → `tcp`, `udp`, `socket`, `address`
- `encoding/` → `json`, `jsonrpc`, `base64`
- `runtime/` → `arena`, `hooks`, `panic`
- `lsp/` → `protocol`, `shim`
- `build/` → `model`, `graph`, `order`, `cache`, `validate`, `exec`, `runner`

### 2.5 Bindgen (Clang JSON AST → Loi)
- Input: C header(s), prefixes, module name
- Output: `.loi` (opaque, shapes, marks, constants, extern flows), optional C shim, `skipped.txt`
- Maps: structs → `shape`, enums (0..n-1) → `mark`, typedefs → aliases, functions → `extern flow`
- Conservative: skips variadics, unions, bitfields, pointer-to-pointer, inline arrays, function pointer results, unsafe records
- Shim: `LoiSlice` layout, mirror structs with `_Static_assert` size/align, `memcpy` conversions

### 2.6 LSP Server (`loi-lsp`)
- Separate binary `loi-lsp` (cached launcher)
- `loi complete`, `lsp-info`, `semantic-info` share tolerant loader with `check`/`build`
- Completion: unqualified (module view), qualified (`alias::`), import paths, lexical fallback

### 2.7 Testing
| Suite | Tests | Notes |
|-------|-------|-------|
| `tests/abi_golden.rs` | 1 | C ABI stability |
| `tests/backend_parity.rs` | 9 | C11 vs LLVM vs TCC output equality (1 pre-existing failure: `backend_wrap_parity_release` — C traps on signed overflow in release, LLVM wraps) |
| `tests/llvm.rs` | ~63 | LLVM IR emission, cross-backend parity, slices, callbacks, globals, etc. (9 pre-existing failures) |
| `tests/checker.rs` | 189 | Ownership, regions, moves, borrows, generics, comptime |
| `tests/codegen.rs` | 119 | C emission, slices, arenas, layouts, FFI |
| `tests/completion.rs` | 4 | Semantic completion (module view, alias, open import) |
| `tests/module_contract.rs` | 18 | Import rules, sealed enforcement, qualified names |
| `tests/bindgen.rs` | ~10 | Bindgen output validation |
| `tests/build_*.rs` | ~20 | Graph, order, cache, make, model validation |

---

## 3. Gaps / Incomplete Features

### 3.1 Build System (FASE 1 Priority)
| Feature | Status | Notes |
|---------|--------|-------|
| **Compiled module interfaces (`.lmi`)** | **Missing** | No format for serialized module interface; every build re-parses all imports |
| **Incremental compilation by module** | Partial | Stamp-based per-output, not per-module; changing a private function body invalidates dependents |
| **Remote/shared cache** | Missing | Only local `.loi-build/` manifests |
| **Semantic invalidation** | Partial | Fingerprint covers all source bytes; no interface-level hash |
| **Parallel execution** | Basic | Thread pool per compilation chunk; no scheduler based on full graph |
| **Stage-level cache** | Missing | Parser, checker, monomorphizer, IR, objects not cached separately |

### 3.2 Module Interfaces (FASE 2)
| Feature | Status | Notes |
|---------|--------|-------|
| `.lmi` file format | **Missing** | Needed for independent compilation, ABI stability, pre-compiled libraries |
| Interface fingerprint | **Missing** | Must include: public symbols, types, signatures, layouts, constants, effects, deps, ABI version |
| Pre-compiled libraries | **Missing** | Vendor `.a`/`.so` + `.lmi` consumption |

### 3.3 Pointers & Memory (FASE 3)
| Feature | Status | Notes |
|---------|--------|-------|
| `ptr<T>` | **Implemented** (2026-12-06) | 5 intrinsics, casts, C/LLVM lowering |
| Non-null pointers | **Missing** | `ptr<T>` is nullable; no `ptr!<T>` or `Option<ptr<T>>` pattern |
| Pointer arithmetic safety | Partial | Only `ptr_offset` intrinsic; no bounds checking |
| Owner pointers | Missing | No `own<T>` or `unique_ptr<T>` distinction; all `ptr<T>` are raw |
| Region escape for pointers | Partial | `protect` arena escape check exists for slices; pointer escape not tracked |
| Allocator abstraction | Missing | Only `protect` bump arena; no `Allocator` trait, pool, region, heap |
| `free` / `resize` | Missing | Arena is bulk-free only; no individual free or resize |
| Destructors | `guard` only | No general `drop`/`free` for `ptr<T>` or shapes |

### 3.4 Advanced Memory (FASE 4)
| Feature | Status |
|---------|--------|
| `Allocator` trait / interface | Missing |
| Region/Pool/Heap allocators | Missing |
| Linear resources (beyond `guard`) | Missing |
| Temporary vs persistent memory distinction | Missing |

### 3.5 Const & Optimization (FASE 5)
| Feature | Status |
|---------|--------|
| Constant propagation across modules | Missing (no module interfaces) |
| Escape analysis for stack allocation | Missing |
| Alias analysis for `noalias` | Missing |
| Scalar replacement of aggregates | Missing |
| Dead code elimination (cross-module) | Missing |
| LTO / PGO | LLVM only via `-O2`/`-O3`/`-Os`/`-Oz` flags |

### 3.6 Metaprogramming (FASE 6)
| Feature | Status |
|---------|--------|
| Type reflection (`type_of`, `fields_of`, `size_of`, `align_of`) | `size_of`/`align_of` via `comptime` only; no structured reflection |
| Comptime loops / recursion limits | Step limit (configurable), no loop construct in `comptime` |
| Generic specialization | Monomorphization only; no `specialized` keyword |
| Static assertions | `assert_eq` at runtime; no `static_assert` |
| Automatic binding/serializer generation | Via bindgen only; no in-language derivation |

### 3.7 FFI & Bindgen (FASE 7)
| Feature | Status |
|---------|--------|
| Clang AST integration | Implemented (bindgen uses `clang -Xclang -ast-dump=json`) |
| Variadic functions | Skipped |
| Unions | Skipped |
| Bitfields | Skipped |
| Pointer-to-pointer params | Skipped |
| Function pointer results | Skipped |
| Macros (object-like) | Evaluated (integer only) |
| Macros (function-like) | Skipped |
| Transitive headers | Followed via `includedFrom` |
| Shim generation | Complete for shapes, slices, callbacks, scalars |

### 3.8 Package Manager (FASE 8)
| Feature | Status |
|---------|--------|
| `loi add <pkg>` | Missing |
| Vendor local structure | Conceptual only (`vendor/<pkg>/include`, `lib`, `<pkg>.loi`, `bindings.json`, `skipped.txt`) |
| System library discovery | Manual `--cc-flag`, `--c-source` |
| Pre-built binary fetching | Missing |
| Transitive dependency resolution | Missing |
| Versioning / hashes / platforms | Missing |

### 3.9 Static/Shared Libraries (FASE 9)
| Feature | Status |
|---------|--------|
| `.a` (static) | Implemented via `ar rcs` |
| `.so` / `.dll` / `.dylib` | `shared_library` target kind exists; extension hardcoded to `.so` |
| Import libraries (Windows) | Missing |
| PIC / RPATH | Not configurable |
| Export symbol control | All visible symbols exported |

### 3.10 Optimizer (FASE 10)
| Pass | Status |
|------|--------|
| `src/optimize.rs` | Basic: dead code elim, constant folding, simplify CFG |
| LLVM backend optimizations | Delegated to `clang -O2/-O3/-Os/-Oz` |
| LTO | Not enabled |
| PGO | Not supported |
| Vectorization | LLVM only |
| Devirtualization | LLVM only |

### 3.11 Documentation (FASE 11)
| Doc | Status |
|-----|--------|
| `development/LOI_SPEC.md` | Current (0.3.0-draft), some sections lag implementation |
| `SINTAXE.md` | Canonical surface; mostly current |
| `development/PROGRESS.md` | Current (this audit summarizes it) |
| `development/DECISIONS.md` | Index only; details in `development/decisions/` |
| `website/docs.html` | Generated from examples; run `python3 tools/sync_examples.py` |

### 3.12 Tests (FASE 12)
| Area | Coverage |
|------|----------|
| Build incremental / parallel / cache | `tests/build_*.rs` (graph, order, cache, make) |
| Pointers | **None yet** (added 2026-12-06, no dedicated tests) |
| Memory (allocator, region, pool) | N/A (not implemented) |
| Comptime reflection / codegen | `tests/const_values.rs`, `tests/code_as_value.loi` |
| Bindgen (SDL2, Sokol, raylib) | `tests/bindgen.rs`, `vendor/` |
| Cross-backend parity | `tests/backend_parity.rs`, `tests/llvm.rs` (some pre-existing failures) |

---

## 4. Reproducible Bugs

### 4.1 Backend Parity: Signed Overflow in Release
- **Test**: `tests/backend_parity.rs::backend_wrap_parity_release`
- **Program**: `mut x: i32 <- 2147483647; x = x + 1; if x != -2147483648 { => 1 }`
- **C11 (release -O2)**: traps → exit 1
- **LLVM (release -O2)**: wraps → exit 0
- **Root cause**: C backend uses checked arithmetic intrinsics (`loi_add_i32`) even in release; LLVM uses `llvm.sadd.with.overflow.i32` but the test expects wrap behavior. The spec says "Signed overflow traps" — this is a spec/backend alignment issue.

### 4.2 LLVM Tests Failing (9 pre-existing)
```
globals_match_c11_across_backends
llvm_backend_emits_packed_and_aligned_layouts
llvm_backend_emits_stored_and_fixed_callback_values
llvm_backend_emits_typed_scalar_callback_values
llvm_backend_rejects_incompatible_build_options
llvm_backend_runs_typed_scalar_callbacks_with_a_c_shim
nested_slices_clone_deeply_across_backends
net_helpers_need_no_shim_in_either_backend
opaque_handles_match_c11_across_backends
```
- Most are C emission issues (e.g., `loi_index` called with `int32_t` instead of `LoiSlice`) or LLVM IR emission gaps.

### 4.3 Windows-Specific Test Failures (Pre-existing)
- Path separators (`\` vs `/`) in test harnesses
- `.exe` extension handling
- Not blockers on Linux

### 4.4 `give` of Global / Field of Global
- **Decision 2026-11-16**: Rejected with "cannot give from global 'X'; use clone(...)"
- **Status**: Enforced in checker; `VarInfo.is_global` excluded from move recording

---

## 5. Measurable Bottlenecks

### 5.1 Compile Time (No Benchmarks Exist)
- **No baseline measurements** for: clean build, incremental no-change, single-file change, parallel vs serial
- **No `loi build --profile` output** integrated into CI
- **Single-threaded stages**: parser, checker, monomorphizer, codegen all run sequentially per TU

### 5.2 Memory Usage
- Full AST + expanded AST + monomorphized AST + IR all in memory simultaneously
- No streaming / incremental GC between stages

### 5.3 LLVM IR Generation
- Re-runs checker + monomorphizer + optimizer for each TU in multi-file builds
- No cached monomorphization results across TUs

---

## 6. Dependencies Between Components

```
lexer → parser → AST
    ↓
expand (quote/splice) → expanded AST
    ↓
modules (import resolution, mangling) → ModuleRegistry
    ↓
checker (3 passes) → diagnostics, FlowSummary, region info
    ↓
monomorphize → concrete AST + mangling map
    ↓
optimize → optimized AST
    ├─→ codegen (C11) → .c → cc/tcc
    └─→ llvm (LLVM IR) → .ll → clang
```

**Critical paths:**
- `checker` depends on `modules` for qualified names
- `monomorphize` depends on `checker`-resolved signatures
- `codegen`/`llvm` depend on `monomorphize` output
- `build_graph`/`cache` depend on `model` shapes (stdlib/build)

---

## 7. Implementation Plan (Phased)

### P0 — Build System Performance (Weeks 1-4)
1. **Measure baseline**: Add `loi build --timings` output parsing, create benchmark suite (small/medium/large projects)
2. **Module interface format (`.lmi`)**: Design binary/JSON schema with public symbols, types, signatures, layouts, constants, effects, deps, ABI version, fingerprint
3. **Per-module cache**: Cache parser output, checker results (per module), monomorphization instances
3. **Incremental by interface hash**: Recompile dependents only when `.lmi` fingerprint changes
4. **Parallel scheduler**: Topological sort of module graph → thread pool with work stealing
5. **Stage separation**: Cache parser → checker → monomorphize → IR → object independently

### P1 — Module Interfaces (Weeks 3-5)
1. Emit `.lmi` alongside `.c`/`.ll`
2. Loader reads `.lmi` instead of re-parsing `.loi` for dependencies
3. Validate version, fingerprint, ABI compatibility on load

### P2 — Pointers & Memory (Weeks 4-8)
1. **Pointer tests**: Add `tests/pointers.rs` with all 5 intrinsics, casts, ownership, FFI
2. **Non-null pointers**: `ptr!<T>` or `Option<ptr<T>>` pattern
3. **Allocator trait**: `alloc(->, T, n)`, `free(ptr)`, `resize(ptr, n)`, `alloc_zeroed`
4. **Region/Pool allocators**: `region { }` with explicit `free`, `resize`; `pool<T>` for object reuse
5. **Destructors**: `drop(ptr)` for owned pointers; `guard` for linear resources
6. **Escape tracking**: Extend region analysis to raw pointers

### P3 — Advanced Memory (Weeks 6-10)
1. **Heap allocator**: `malloc`/`free` integration
2. **Temporary arena**: `temp { }` for short-lived allocations
3. **Persistent arena**: `persist { }` for cross-region transfers
4. **Linear types**: Extend `guard` pattern to user-defined shapes with `drop`

### P4 — Bindgen & Native Packages (Weeks 8-12)
1. **`loi add <pkg>`**: Discover via pkg-config / CMake / vcpkg, run bindgen, create `vendor/<pkg>/`
2. **Pre-built binaries**: Download `.a`/`.so` + `.lmi` from configured registry
3. **Transitive deps**: Resolve `vendor/<pkg>/bindings.json` deps recursively
4. **Platform/arch**: Separate `vendor/<pkg>/linux-x86_64/`, `vendor/<pkg>/wasm32-wasi/`

### P5 — Metaprogramming (Weeks 10-14)
1. **Reflection**: `type_of(expr)`, `fields_of(Type)`, `variants_of(Choice)`, `size_of(Type)`, `align_of(Type)`
2. **Comptime loops**: `comptime for i in 0..N { }` with step limit
3. **Specialization**: `specialized flow f<T> where T: Trait { }`
4. **Static assert**: `static_assert(const_expr, "message")`

### P6 — Optimizations (Weeks 12-16)
1. **Escape analysis** → stack allocation for non-escaping pointers
2. **Alias analysis** → `noalias` attributes for `out`/`inout`
3. **LTO** → `clang -flto` for C backend, LLVM LTO for IR backend
4. **PGO** → `clang -fprofile-generate` / `-fprofile-use`

### P7 — Documentation (Ongoing)
1. Sync `LOI_SPEC.md` with implementation after each phase
2. Update `SINTAXE.md` for new syntax
3. Regenerate `website/docs.html` via `python3 tools/sync_examples.py`

---

## 8. Compatibility Risks

| Change | Risk | Mitigation |
|--------|------|------------|
| `.lmi` format | Breaks all existing builds | Versioned format; old compiler rejects new `.lmi` with clear message |
| Non-null pointers | New syntax `ptr!<T>` or `Option<ptr<T>>` | Additive; existing `ptr<T>` unchanged |
| Allocator trait | New stdlib shapes/flows | Additive; `protect` still works |
| `drop`/`free` | New intrinsics | Additive; `guard` unchanged |
| Module interface loading | Loader change | Fallback to source parse if `.lmi` missing |
| Parallel scheduler | Build graph execution order | Deterministic topological sort preserves order |

---

## 9. Next Immediate Steps

1. **Create benchmark harness** (`bench/`) with 3 project sizes; run `cargo test --timings` baseline
2. **Write failing test for `.lmi`** → implement emitter in `codegen.rs`/`llvm.rs`
3. **Add pointer tests** to `tests/pointers.rs` (all 5 intrinsics, casts, FFI round-trip)
4. **Fix backend_wrap_parity_release**: Decide whether release should trap or wrap; align C/LLVM
5. **Investigate 9 failing LLVM tests** — prioritize `globals_match_c11_across_backends` and `opaque_handles_match_c11_across_backends`

---

## Appendix: Key Files to Modify per Phase

| Phase | Files |
|-------|-------|
| P0 Build | `src/main.rs` (build_source, Timings), `src/codegen.rs`, `src/llvm.rs`, `src/modules.rs`, `stdlib/build/model.loi`, `stdlib/build/graph.loi`, `stdlib/build/order.loi`, `stdlib/build/cache.loi` |
| P1 Modules | `src/modules.rs` (emit/load `.lmi`), `src/main.rs` (loader integration) |
| P2 Pointers | `src/types.rs`, `src/checker.rs` (already done), `src/codegen.rs`, `src/llvm.rs`, `tests/pointers.rs` (new) |
| P3 Memory | `stdlib/runtime/arena.loi`, `stdlib/core/mem.loi`, `src/checker.rs`, `src/codegen.rs`, `src/llvm.rs` |
| P4 Bindgen | `tools/bindgen/bindgen.py`, `src/main.rs` (loi add command), `stdlib/build/model.loi` (vendor support) |
| P5 Metaprog | `src/const_eval.rs`, `src/expand.rs`, `src/checker.rs`, `src/parser.rs`, `src/ast.rs` |
| P6 Optimize | `src/optimize.rs`, `src/codegen.rs`, `src/llvm.rs`, `src/main.rs` (flags) |

---

**End of Audit** — This document reflects the state of the repository at commit `c29308f` (or equivalent) with working tree modifications for `ptr<T>` support. All claims are verifiable by reading the cited source files and running the cited tests.