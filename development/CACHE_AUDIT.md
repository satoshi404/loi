# Loi Build System — Cache Audit

**Date**: 2026-12-09
**Auditor**: Based on code inspection of `src/main.rs`, `src/modules.rs`,
`tests/interface.rs`, `tests/build_manifest.rs`, and recorded benchmark runs.

> **Current status (2026-12-09).** The P0–P3 items below are implemented and
> covered by regression tests. The build now has four distinct cache layers:
> (1) persistent `.lmi` module interfaces with a public/private split,
> (2) whole-program checker/monomorphizer stage caches, (3) per-unit object
> reuse keyed by the real import closure, and (4) a manifest fast path plus a
> link fingerprint. What is *not* implemented is a per-module semantic cache:
> the checker and monomorphizer still run as one whole-program unit, so a
> private body edit re-runs them for the whole program even though only the
> owner's object is rebuilt. See §9 for the precise limitations.

---

## 0. Implemented Cache Layers (2026-12-09)

| Layer | Location | Key | What it avoids |
|-------|----------|-----|----------------|
| Manifest fast path | `<output>.loi-manifest` (`loi-build-manifest-v1`) | config hash + per-module source hashes + object/link fingerprints + external C hashes | lexing, parsing, checking, codegen, compiling and linking on a no-op |
| `.lmi` module interface | `<output>.loi-cache/lmi/*.lmi` | module name + source hash + `interface_abi()` | reparsing an unchanged module |
| Stage cache | `<output>.loi-cache/stages/*.json` | `loi-stage-cache-v2` + compiler identity + ABI + every module's path/source/interface hash | re-running the checker or monomorphizer when no semantic input changed |
| Object reuse | manifest `object` entries | unit input path + closure interface hashes + owned source hashes + monomorphized instances + config hash | recompiling and relinking unchanged translation units |

`.lmi` version 2 is `loi-lmi/2`, an integrity line, and a JSON
`ModuleInterface`. `public_items` holds only declarations a consumer can
observe; `items` holds the owner's full snapshot (private bodies included) for
cached-AST codegen. Version 1 files are migrated on read. Corrupt, truncated or
foreign-ABI files are discarded and the module is reparsed.

The checker/monomorphizer stage caches are **whole-program**, not per-module.
They are also **profile-independent** (the passes read only the expanded AST),
so debug and release may share them. That is safe because codegen, not the
checker, applies checked arithmetic, and object fingerprints include the
configuration hash, which prevents a debug object from being reused for a
release build.

---

## 1. Current Cache Architecture

### 1.1 Two Cache Systems

| System | Location | Used By | Mechanism |
|--------|----------|---------|-----------|
| **Stamp-based (single-file)** | `src/main.rs` | `loi build` (single file) | FNV-1a hash → `.loi-stamp` file |
| **Build manifest** | `src/main.rs` | `loi build` (single and multi-object) | `loi-build-manifest-v1` line format → `<output>.loi-manifest` |
| **FASE 4 Content Cache** | `stdlib/build/cache.loi` | `loi make` (multi-file) | FNV-1a versioned keys → `output/.loi-build/*.cache` |

### 1.2 Stamp-Based Cache (Single-File Builds)

**Fingerprint Inputs** (`build_fingerprint`) — *Updated 2026-12-07 to hash Loi sources directly*:
```
- Compiler version (CARGO_PKG_VERSION)
- Compiler path + args
- Build kind (exe/obj/lib)
- Profile (Debug/O0/O1/O2/Release/O3/Os/Oz)
- CC flags (each flag)
- C source files (path + file contents)
- Arena size (if set)
- Archiver path + args
- **Loi source files** (path + file contents, sorted by path for determinism)
```

**Stamp File** (`.loi-stamp`):
```
<16-char hex fingerprint>
emit-c=<percent-encoded path>  # only if --emit-c used
```

**Invalidation** (`stamp_matches`):
- Fingerprint must match exactly
- `emit-c` path must match (if `--emit-c` was used)

### 1.3 FASE 4 Content Cache (`loi make`)

**Key Format**: `loi-build-cache-v2 <project-name> <config> <target-deps-hash>`

**Hashed Inputs** (`cache_digest`):
```
- Target identity (id, kind, output path)
- Target config (profile, optimize, mode, target_os/arch/abi, backend, compiler, archiver)
- Toolchain (compiler, archiver, toolchain path)
- **Source files** (path + contents via `cache_hash_file`)
- C source files (path + contents)
- Headers (path + contents)
- Assets (path + contents)
- Include dirs (paths)
- Defines (key + value)
- Libraries (names)
- CC flags / Link flags
- Dependency target IDs (transitive)
- Task IDs
```

**Manifest**: `output/.loi-build/<target-id>.cache` with key text

---

## 2. Critical Issues Identified

### 2.1 Cache Hit Not Reported (Major)
- **Location**: `src/main.rs` `Timings::print()` and `Timings::mark()`
- **Issue**: No cache hit/miss reported in `--timings` output
- **Evidence**: Benchmark shows "Cache hit: false" for all runs including no-op
- **Root cause**: `Timings` struct only tracks phase durations, not cache decisions

### 2.2 Generated C Source in Fingerprint (Fixed 2026-12-07)
- **Location**: `build_fingerprint` line 4601 (now hashes Loi sources directly)
- **Issue**: Entire generated C source was hashed
- **Fix**: Now hashes Loi source files directly (path + content, sorted by path)
- **Impact**: 
  - Whitespace/formatting changes in generated C no longer trigger rebuilds
  - Tracks which Loi source files contribute to the fingerprint
  - No false invalidation when generated C is semantically identical

### 2.3 No Source-Level Dependency Tracking (Fixed 2026-12-08)
- **Previous**: Fingerprint hashed **entire generated C source** as a blob
- **Fixed**: Per-module `source_hash` + span-free `interface_hash`; `surface_hash`
  folds dependency interfaces transitively
- **Result**: A private body edit invalidates only its module; an interface edit
  invalidates consumers, transitively

### 2.4 No Module-Level Caching (Fixed 2026-12-08)
- **Single-file builds**: Parse-free no-op via the build manifest; diagnostics
  report which modules would recompile, but C codegen remains one unity unit
- **Multi-object (`--obj-dir`)**: Unchanged `.o` files are reused from the
  manifest; changed units are recompiled in parallel
- **FASE 4 cache**: Still only used by `loi make`; the compiler build keeps its
  own manifest (deliberate, see `DECISIONS.md`)

### 2.5 Generated C Source Hashing Includes Non-Deterministic Elements (Minor)
- **Location**: `c_source.as_bytes()` at line 4601
- **Risk**: If codegen emits non-deterministic ordering (e.g., HashMap iteration), fingerprints differ

### 2.5 FASE 4 Cache Only for `loi make` (Design Limitation)
- **Location**: `stdlib/build/cache.loi`
- **Issue**: `loi build` doesn't use this cache even for multi-file builds
- **Result**: `loi build file1.loi file2.loi` doesn't benefit from content-addressable cache

### 2.7 No Cache Hit/Miss in `--timings` Output (Observability)
- **Location**: `Timings::print()` in `src/main.rs` line 2731-2741
- **Issue**: Only shows phase durations, not cache effectiveness
- **Benchmark evidence**: "Cache hit: false" for all runs including no-op

### 2.8 Stamp File Doesn't Track Source Dependencies (Fixed 2026-12-08)
- **Location**: `stamp_matches` + `BuildManifest`
- **Previous**: Stamp only validated fingerprint + emit-c path
- **Fix**: The manifest records every module path/source hash and every external
  C source hash; a no-op hash check validates each one, and missing artifacts
  defeat the fast path

---

## 3. Benchmark Evidence (2026-12-09)

Recorded by `target/debug/benchmark_runner` in
`development/BUILD_BENCHMARK_BASELINE.md`. The harness builds a real
multi-object project (`main` + `solo` roots, `main -> dep -> lib`) and parses
`--timings`/`--explain` to record what actually ran. Times are wall-clock for a
debug compiler; use the shape, not the absolute numbers, for comparison.

| Project | Scenario | Time (s) | Modules recompiled | Objects compiled/reused | Links run/skipped | Parse hit/miss | Check hit/miss | Mono hit/miss |
|---------|----------|----------|--------------------|-------------------------|-------------------|----------------|----------------|---------------|
| small (9 mods) | cold | 1.023 | 9 | 2/0 | 1/0 | 0/9 | 0/1 | 0/1 |
| small | no-op | **0.021** | 0 | 0/2 | 0/1 | 0/0 | 1/0 | 1/0 |
| small | private body | 0.770 | 1 | 1/1 | 1/0 | 8/1 | 0/1 | 0/1 |
| small | public interface | 0.908 | 3 | 1/1 | 1/0 | 8/1 | 0/1 | 0/1 |
| small | unrelated module | 0.817 | 1 | 1/1 | 1/0 | 8/1 | 0/1 | 0/1 |
| medium (54 mods) | cold | 2.402 | 54 | 2/0 | 1/0 | 0/54 | 0/1 | 0/1 |
| medium | no-op | **0.064** | 0 | 0/2 | 0/1 | 0/0 | 1/0 | 1/0 |
| medium | private body | 2.194 | 1 | 1/1 | 1/0 | 53/1 | 0/1 | 0/1 |
| medium | public interface | 2.191 | 3 | 1/1 | 1/0 | 53/1 | 0/1 | 0/1 |
| medium | unrelated module | 1.750 | 1 | 1/1 | 1/0 | 53/1 | 0/1 | 0/1 |
| large (204 mods) | cold | 8.013 | 204 | 2/0 | 1/0 | 0/204 | 0/1 | 0/1 |
| large | no-op | **0.121** | 0 | 0/2 | 0/1 | 0/0 | 1/0 | 1/0 |
| large | private body | 7.286 | 1 | 1/1 | 1/0 | 203/1 | 0/1 | 0/1 |
| large | public interface | 8.444 | 3 | 1/1 | 1/0 | 203/1 | 0/1 | 0/1 |
| large | unrelated module | 4.421 | 1 | 1/1 | 1/0 | 203/1 | 0/1 | 0/1 |

No-op speedups versus cold: small **48.2x**, medium **37.5x**, large
**66.2x**. A no-op validates the manifest, so `modules` counts are reported as
manifest-validated and the frontend never runs.

**What the numbers prove and do not prove:**

- A private body edit recompiles exactly one module and reuses every other
  object, but it still shows `check: 0/1` and `mono: 0/1`: the semantic stage
  cache is whole-program and re-runs. The build is fast on a no-op, not on a
  one-line edit. This is the main remaining gap.
- An unrelated module edit recompiles only that module's unit and skips the
  other objects; the linker still runs because one object changed.
- A public interface edit updates the declaring module, its direct consumer
  (`dep`) and the transitive consumer (`main`); an independent unit stays
  reusable.
- Debug→release reuses parse/check/mono because the passes are
  profile-independent, and recompiles every object because the config hash is
  part of the object fingerprint.

Previous P0 measurements (before `.lmi`/stage-cache work) reported no-op wins
of 12.4x/49x/126x on a different project generator; they are kept in
`BUILD_PERFORMANCE_RESULTS.md` as historical context, not as a current claim.

---

## 4. Recommended Fixes (Priority Order)

### P0 — Cache Hit Reporting (Done 2026-12-07)
1. ✅ Add cache hit/miss to `Timings` struct
2. ✅ Report in `--timings` output
3. ✅ Track per-target cache status in multi-object builds

### P1 — Source-Level Fingerprinting (Done 2026-12-07)
1. ✅ Hash Loi source files directly, not generated C
2. ✅ Track per-module source hashes
3. ✅ Basic source-level invalidation working

### P2 — Module-Level Caching (Done 2026-12-08)
1. ✅ Per-module `ModuleFingerprint` (source, interface, transitive surface, direct deps)
2. ✅ Manifest records module hashes and is validated before parsing
3. ✅ Selective invalidation reported per module

### P3 — Module Dependency Tracking (Done 2026-12-08)
1. ✅ Dependency graph built from the real resolver (`LoadedModule.imports` / `imported_items`)
2. ✅ Interface vs implementation fingerprints
3. ✅ Selective invalidation (private body stops at owner; interface propagates transitively)

### P4 — FASE 4 Cache Integration for `loi build` (Medium)
1. Use `build/cache.loi` logic in `loi build` for multi-file
2. Share cache between `loi build` and `loi make`

### P5 — Deterministic Codegen (Medium)
1. Ensure deterministic ordering in codegen (sort HashMap keys)
2. Add test for deterministic fingerprint

### P6 — Smart Linking (Done 2026-12-08)
1. ✅ Per-object fingerprints keyed by unit identity
2. ✅ Linker skipped when objects and link inputs are unchanged
3. ✅ Reuses unchanged `.o` files in partial rebuilds

---

## 5. Files to Modify

| Priority | Files | Changes |
|----------|-------|---------|
| P0 | `src/main.rs` (Timings, build_fingerprint, build_source) | Add cache hit tracking, report in --timings |
| P1 | `src/main.rs` (build_fingerprint), `src/codegen.rs` | Hash source files, not generated C |
| P2 | `src/main.rs` (build_source, multi-object), `src/modules.rs` | Per-module caching |
| P3 | `src/main.rs` (build_source), `stdlib/build/cache.loi` | Integrate FASE 4 cache |
| P4 | `src/codegen.rs`, `src/llvm.rs` | Deterministic ordering |

---

## 6. Test Plan

1. **Cache hit detection**: `tests/build_manifest.rs` verifies no-op reports a cache hit ✅
2. **Incremental build**: private body vs public interface changes ✅
3. **Deterministic fingerprint**: manifest target fingerprint stable across runs ✅
4. **Object reuse / smart linking**: per-object hashes + linker skip ✅
5. **Benchmark regression**: run the baseline suite after each change ✅

---

## 7. Implementation Notes

### Fingerprint Redesign (P1)
```rust
// Instead of hashing generated C source:
fn build_fingerprint(
    source_files: &[(PathBuf, String)],  // (path, content)
    // ... other inputs
) -> String {
    // Sort by path for determinism
    let mut sources = source_files.clone();
    sources.sort_by_key(|(p, _)| p.clone());
    for (path, content) in sources {
        mix(&mut hash, path.to_string_lossy().as_bytes());
        mix(&mut hash, content.as_bytes());
    }
    // ... rest unchanged
}
```

### Cache Hit Tracking (P0)
```rust
struct Timings {
    enabled: bool,
    phases: Vec<(String, Duration)>,
    cache_hits: Vec<(String, bool)>,  // (target, hit)
    last: Instant,
}
```

---

**Next Step**: The remaining cache integration is P4 (`loi make`/`loi build` sharing) and P5 (fully deterministic codegen). The fast-path edge cases above are the first correctness follow-up if they become real.

---

## 8. Fast-Path Assumptions and Remaining Limits

The parse-free no-op trusts the manifest's recorded module list. It is sound for
the common cases:

- Editing an importer is the only way to change an explicit `import` set, and
  that edit changes the importer's `source_hash`.
- A deleted module fails the manifest hash read and forces a miss.
- Configuration, toolchain, compiler binary identity, `--lib-dir` roots, output
  path and emit options are folded into `config_hash`.
- External C link sources are recorded and rehashed, and every required output
  must exist.

Known edge cases, intentionally left conservative/unsolved for now:

- A **new** file that shadows a logical import (`import pkg::item`) without
  editing the importer is not detected by the manifest. Path imports are not
  affected.
- A **new** auto-discovered C shim that did not exist on the previous build is
  likewise not detected until the source or configuration changes.
- Single-file builds still regenerate the whole C unity unit on a miss; the
  manifest proves the no-op and explains selective invalidation but cannot skip
  a partial frontend for one module.

If these become real, the fix is to record the resolver's candidate list (or a
digest of the relevant directory listings) in the manifest.

---

## 9. Precisely What Is and Is Not Cached

**Implemented and tested:**

- `.lmi` public/private split, v1 migration, corruption fallback, ABI check,
  deterministic round-trip (`tests/interface.rs`).
- Parse-free no-op for single-file and multi-object builds.
- Private body edit recompiles only the owning object; public interface edit
  recompiles real dependents transitively; unrelated module leaves other
  objects reusable (`tests/build_manifest.rs`).
- Corrupted stage cache is discarded and the pass re-runs.
- Debug/release reuses checker and monomorphizer, rebuilds all objects.
- Checker/monomorphizer hits are proven by `--timings` counts, and object/link
  work by `--explain` counts.

**Not implemented (do not claim otherwise):**

- **Per-module semantic results.** The checker and monomorphizer cache one
  whole-program result keyed by all module hashes. Any source edit anywhere in
  the graph is a semantic miss, so `check`/`monomorphize` re-run for the whole
  program even when only one private body changed. This is the dominant cost of
  a one-line edit (see §3).
- **Per-module C code generation for the single-file path.** A single-file
  miss still regenerates the whole unity translation unit. Only the
  multi-object path (`--obj-dir`) gets per-unit object reuse.
- **`loi make` / `loi build` cache sharing.** `stdlib/build/cache.loi` remains
  the `loi make` cache; the compiler manifest is separate by decision.
- **Resolver candidate-list invalidation** for the new-file edge cases in §8.
- **Deterministic codegen audit.** Codegen ordering is deterministic enough for
  the current fingerprints, but there is no dedicated test that hashes generated
  C across runs.
