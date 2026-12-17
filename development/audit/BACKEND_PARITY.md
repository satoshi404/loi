# C11 ↔ LLVM Backend Parity Matrix

**Audit:** Full compiler audit, Phase 2 update (2026-12-17)
**Environment:** Linux x86_64 (Ubuntu 24.04), Rust 1.100.1, GCC 13 C compiler,
and a locally extracted `clang 18.1.3` (`/tmp/clang18/root/usr/lib/llvm-18/bin/clang`,
Ubuntu 24.04 `llvm-18` packages) on `PATH`. Clang is not system-installed.
**Verified in Phase 2:** `tests/llvm.rs` ran **68 passed, 0 failed** with clang,
including its C11↔LLVM differential tests and the clang-built fixed-array and
pointer programs. `tests/backend_parity.rs` now detects clang and compared the
C11 and LLVM backends; exact full-suite results are in `AUDIT.md` §K.
**Limits:** LLVM execution is verified only on x86_64 Linux. wasm32, aarch64 and
Windows are verified at IR/object-compile level only (`clang --target=... -c`);
no cross runtime, linker or emulator was run. Windows x64 aggregate `extern flow`
ABI is still SysV-classified (BUG-013, open).

Status legend:

- `COMPLETE` — implementation exists for the documented surface and tests exist.
- `PARTIAL` — some documented cases work, others are missing or rejected.
- `BROKEN` — implementation exists but produces wrong or invalid output.
- `MISSING` — no implementation.
- `UNVERIFIED` — not measured in this phase (reason stated).
- `NOT APPLICABLE` — intentionally outside the language/backend contract.

Column meanings:

- **C11 / LLVM** — implementation status based on source inspection and tests.
- **Same semantics** — whether a differential C11/LLVM test asserts equal
  observable behavior. `VERIFIED x86_64` means it was executed in Phase 2; it
  does not claim exhaustive coverage of every language corner.
- **Execution tested** — what was actually executed or compiled in Phase 2.

## Matrix

| Feature | C11 | LLVM | Same semantics | Execution tested (Phase 2) |
|---|---|---|---|---|
| Integer types | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes, `tests/llvm.rs` 68/0 |
| Floating-point | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Arithmetic / overflow | COMPLETE (release wrapping fixed, BUG-014) | COMPLETE (release wrapping) | VERIFIED x86_64 (`backend_parity` + differential suite) | C11: yes (debug trap + release wrap); LLVM: yes |
| Comparisons | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Control flow | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Functions | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Parameters | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Return values | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Fixed arrays `[T; N]` | COMPLETE (named value structs) | COMPLETE (`[N x T]` aggregates) | VERIFIED x86_64 (`llvm_lowers_fixed_arrays_as_values` clang run passed) | C11: yes (`const_values::fixed_arrays_are_first_class_values_in_c11`, 1/0; strict C11 + runtime); LLVM: build/run passed with clang; wasm32 IR compile passed |
| Slices | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes; wasm32 IR compile test (BUG-012 fixed) |
| Dynamic allocation | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Structures | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Pointers `ptr<T>` | COMPLETE (raw `unsafe` model) | COMPLETE (opaque `ptr`) | VERIFIED x86_64 (`llvm_lowers_raw_pointer_operations` clang run passed, `30 10 7\n`) | C11: yes (`codegen::compiled_pointers_cover_addr_of_deref_offset_and_casts`, 1/0; strict C11 + sanitizer compile + runtime); LLVM: build/run passed with clang; policy documented in `LOI_SPEC.md` §5.2 |
| Globals | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Constants | COMPLETE (known literal fallback BUG-005) | COMPLETE (known literal fallback BUG-005) | VERIFIED x86_64 (differential suite incl. large negative literals) | C11: yes; LLVM: yes |
| Generics | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Ownership | COMPLETE (audited safe invariants; see `AUDIT.md` §E) | COMPLETE | VERIFIED x86_64 where runtime moves/cleanup occur | C11: yes (`checker` 204/0, `ownership_edges` 4/0, `data_path` 11/0, `handles` 5/0); LLVM: differential tests pass |
| Cleanup | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Imports | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| External functions | COMPLETE | COMPLETE (x86_64/AArch64 aggregate lowering) | VERIFIED x86_64 for tested extern/FFI cases | C11: yes; LLVM: yes; Windows x64 aggregate ABI open (BUG-013) |
| Entry points | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| Attributes | COMPLETE | COMPLETE | VERIFIED x86_64 (differential suite) | C11: yes; LLVM: yes |
| wasm32 target | PARTIAL (only with LLVM; C11 rejects wasm32) | COMPLETE at IR/object compile level | IR-only (no wasm runtime) | `llvm_gen_honors_an_explicit_target` and `llvm_wasm32_slice_and_io_helpers_use_32bit_sizes` compile with `clang --target=wasm32 -c` |
| aarch64 target | COMPLETE at C11 IR/source level (not built) | COMPLETE at IR/object compile level | UNVERIFIED (no runtime/linker) | Manual IR probe compiled with `clang --target=aarch64-unknown-linux-gnu -c` (exit 0) |
| Windows x64 target | NOT VERIFIED | PARTIAL (aggregate extern ABI uses SysV, BUG-013) | UNVERIFIED (no Windows runtime/linker; BUG-013) | Manual general IR probe compiled with `clang --target=x86_64-pc-windows-msvc -c`; aggregate extern ABI not tested |

## Evidence notes

### Fixed arrays (Phase 1 fixes; Phase 2 execution verified)

- **C11:** `Ty::Array` lowers to a named struct value
  `typedef struct { <elem> data[N]; } loi_arr_<suffix>;`. Array types are registered
  while lowering and emitted in topological order with shapes and choices.
  `generate`/`generate_header` build bodies/prototypes into a scratch buffer first so
  all array types are known; source-map line numbers are shifted by the prefix/helper
  length. Literals use compound literals; assignment/parameters/returns/globals copy
  struct values. Indexing uses bounds-checked `loi_array_index`, which is emitted
  only when the translation unit uses fixed arrays (BUG-007 fixed). `len(a)`/`a.len`
  fold to the compile-time length. Clone/equality helpers and zeroed out defaults
  handle arrays. Test:
  `tests/const_values.rs::fixed_arrays_are_first_class_values_in_c11` (build + run
  expects `3 13 3 4 21 9 2 8 9\n`; typedef text check; strict C11 compile) — **1
  passed, 0 failed**.
- **LLVM:** `Ty::Array` lowers to `[N x T]` aggregate values. Literals use
  `insertvalue`; parameters/returns/assignments carry the aggregate; indexing and
  element assignment use alloca/store/GEP with an `icmp uge` bounds check calling
  `checked_fail(..., "array index out of bounds", span)`. Globals/constants, clone/
  equality helpers, `zeroed`, `len`/`.len` and `ConstValue::Array` are handled.
  Test: `tests/llvm.rs::llvm_lowers_fixed_arrays_as_values` asserts `[2 x i32]`,
  `insertvalue [2 x i32]`, `icmp uge`; its clang build/run branch (expects
  `3 13 14 2 3\n`) **ran and passed** with clang 18.1.3 — **1 passed, 0 failed**.
- **Comptime:** `ConstValue::Array { element, values }` is distinct from `Slice`.
  Array literal evaluation supports repeated/explicit forms with element coercion
  and length validation; indexing checks bounds; `len`, equality/comparison and
  `convert_impl` for `Ty::Array` exist.

### Pointers (Phase 1 fixes; Phase 2 policy fixed and execution verified)

- **Checker model:** `ptr<T>` is a raw, nullable typed pointer.
  `addr_of`/`deref`/`ptr_offset`/`ptr_null`/`zeroed` of pointer-containing types
  require `unsafe` or `protect` and are rejected in pure flows; `ptr_is_null` is safe.
  Casts from numeric, opaque or `cstr` to `ptr<T>` require authorization (BUG-009
  fixed); reverse casts are safe observation. `zeroed<ShapeWithPtr>` is recursive and
  requires authorization (BUG-010 fixed). Phase 2 added
  `tests/checker.rs::raw_pointer_policy_requires_authorization_except_null_inspection`
  — **1 passed, 0 failed**.
- **Policy:** `development/LOI_SPEC.md` §5.2 and `development/DECISIONS.md`
  (2026-12-17) record that the compiler checks only the authorization boundary and
  pointer types; inside `unsafe`/`protect` there are no runtime null, bounds,
  alignment or lifetime checks and misuse is C/LLVM undefined behavior.
- **C11 lowering:** `T*`, `&(place)`, `*(p)`, `p + n`, `p == NULL`, `(T*)0`, explicit
  pointer casts and `uintptr_t` integer casts. Runtime test
  `tests/codegen.rs::compiled_pointers_cover_addr_of_deref_offset_and_casts` covers
  `addr_of` of array/shape places, `deref` read/write, `ptr_offset` positive and
  negative element scaling, `ptr_null`/`ptr_is_null`, shape field write through a
  pointer, `ptr_offset(addr_of(...))`, and `cstr -> ptr` inside `unsafe`. It is
  strict-C11 and sanitizer-compile checked and ran expecting `327` — **1 passed, 0
  failed**.
- **LLVM lowering:** opaque `ptr`, alloca/global addresses, `load`/`store`,
  `getelementptr` for `ptr_offset`, `icmp eq ptr ..., null`, `ptrtoint`/`inttoptr`
  for pointer/number casts, `null` for `ptr_null`/zeroed pointers. Test
  `tests/llvm.rs::llvm_lowers_raw_pointer_operations` asserts `ptrtoint ptr`,
  `inttoptr i64`, `icmp eq ptr`, `getelementptr i32`, `load i32, ptr`, `store i32`;
  its clang build/run branch ran with clang 18.1.3 and matched expecting
  `30 10 7\n` — **1 passed, 0 failed**.

### Targets (Phase 2; BUG-011 and BUG-012 fixed)

- **BUG-011:** `loi gen --emit-llvm-ir --target` now forwards the active target to
  LLVM (`tests/llvm.rs::llvm_gen_honors_an_explicit_target`, asserts wasm32 triple
  and `%LoiSlice = type { ptr, i32 }`, clang `--target=wasm32 -c` passes).
- **BUG-012:** wasm32 core lowering and helpers use target-sized lengths/indices,
  target pointer layout and 32-bit limits. Regression test
  `tests/llvm.rs::llvm_wasm32_slice_and_io_helpers_use_32bit_sizes` covers slices,
  concat, repeat, clone, `read_line`, `read_file`, `os::env` and `sleep_ms`, and
  compiles the IR with `clang --target=wasm32 -c` — **1 passed, 0 failed**.
- **Manual probes (not regression tests):** wasm32 IR probes for core slices and
  env/net helpers compiled with `clang --target=wasm32 -c` (exit 0, only expected
  module-triple override warning). A general IR probe compiled with
  `clang --target=aarch64-unknown-linux-gnu -c` and
  `clang --target=x86_64-pc-windows-msvc -c` (exit 0 for both).
- **Open (BUG-013):** Windows x64 aggregate `extern flow` ABI still uses
  `abi::classify_x86_64` SysV rules and pointer-width `long`; needs a Windows ABI
  classifier and Windows runtime/clang differential verification. No non-x86_64
  backend was linked or executed.

### Other findings

- **BUG-014 (fixed Phase 2):** C11 release builds now wrap signed unary negation
  like LLVM instead of always calling the overflow-checking helper.
  `tests/backend_parity.rs::backend_wrap_parity_release` caught the mismatch once
  clang was on `PATH`; `release_wrapping_negation_does_not_trap_in_c` checks C11
  even without clang.
- **Constants:** `const_int` and `parse_integer_literal` are still duplicated in 8
  source locations; all contain the `i128::MAX` fallback (BUG-005, open).
- **Effect propagation:** fixed in Phase 1 (BUG-003). `FlowSummary` carries
  `requires_protect`, `requires_comptime_protect` and `requires_unsafe`; the call-site
  check uses direct signature OR propagated summary. Tests:
  `checker::unsafe_requirement_propagates_transitively_to_callers` and
  `checker::protect_requirement_propagates_transitively_to_callers` — **2 passed, 0
  failed**.
- **BUG-008:** environment-sensitive tests fixed in Phase 2: C11 fixture uses
  `__attribute__((weak))`; clang-dependent LLVM execution cases skip cleanly when
  clang is absent, while option-rejection checks still run.

## Update rule

After each parity or backend fix in later phases, update the affected row, add the
exact test names that exercise it, and record the command output in `AUDIT.md` §K.
