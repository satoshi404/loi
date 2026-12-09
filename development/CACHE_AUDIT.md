# Loi Build System — Cache Audit

**Date**: 2026-12-07
**Auditor**: Based on code inspection of `src/main.rs`, `stdlib/build/cache.loi`, and benchmark results.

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

## 3. Benchmark Evidence

| Project | Clean Build | No-op (Expected Hit) | Speedup |
|---------|-------------|---------------------|---------|
| Small (5 mods) | 1.14s | 0.46s | 2.48x |
| Medium (50 mods) | 4.69s | 3.52s | 1.33x |
| Large (200 mods) | 19.11s | 18.13s | 1.05x |

**Analysis**:
- Large project no-op is only 5% faster → cache not working effectively
- Medium project: 29% speedup on no-op → partial cache working
- Cache hit detection broken → "Cache hit: false" for all runs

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
