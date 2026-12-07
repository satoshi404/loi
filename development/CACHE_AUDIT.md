# Loi Build System — Cache Audit

**Date**: 2026-12-07
**Auditor**: Based on code inspection of `src/main.rs`, `stdlib/build/cache.loi`, and benchmark results.

---

## 1. Current Cache Architecture

### 1.1 Two Cache Systems

| System | Location | Used By | Mechanism |
|--------|----------|---------|-----------|
| **Stamp-based (single-file)** | `src/main.rs` lines 4550-4650 | `loi build` (single file) | FNV-1a hash → `.loi-stamp` file |
| **FASE 4 Content Cache** | `stdlib/build/cache.loi` | `loi make` (multi-file) | FNV-1a versioned keys → `output/.loi-build/*.cache` |

### 1.2 Stamp-Based Cache (Single-File Builds)

**Fingerprint Inputs** (`build_fingerprint`):
```
- Compiler version (CARGO_PKG_VERSION)
- Compiler path + args
- Build kind (exe/obj/lib)
- Profile (Debug/O0/O1/O2/Release/O3/Os/Oz)
- CC flags (each flag)
- C source files (path + file contents)
- Arena size (if set)
- Archiver path + args
- **Generated C source code** (entire c_source string)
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

### 2.2 Generated C Source in Fingerprint (Major)
- **Location**: `build_fingerprint` line 4601: `mix(&mut hash, c_source.as_bytes())`
- **Issue**: Entire generated C source is hashed
- **Problems**:
  - Whitespace/formatting changes in generated C trigger rebuilds
  - Doesn't track which Loi source files map to which C code
  - False invalidation when generated C is semantically identical but syntactically different

### 2.3 No Source-Level Dependency Tracking (Major)
- **Current**: Fingerprint hashes **entire generated C source** as a blob
- **Missing**: Mapping from Loi source files → generated C artifacts
- **Impact**: Changing one module invalidates entire project in single-file builds

### 2.4 No Module-Level Caching (Major)
- **Single-file builds**: Entire project is one compilation unit
- **Multi-object (`--obj-dir`)**: Uses per-file C generation but no reuse of checker/monomorphizer results
- **FASE 4 cache**: Only used by `loi make`, not `loi build`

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

### 2.8 Stamp File Doesn't Track Source Dependencies (Correctness Risk)
- **Location**: `stamp_matches` line 4628-4640
- **Issue**: Only validates fingerprint + emit-c path
- **Missing**: No validation that source files haven't been added/removed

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

### P0 — Cache Hit Reporting (Immediate)
1. Add cache hit/miss to `Timings` struct
2. Report in `--timings` output
3. Track per-target cache status in multi-object builds

### P1 — Source-Level Fingerprinting (High)
1. Hash Loi source files directly, not generated C
2. Track per-module source hashes
3. Enable module-level invalidation

### P2 — Module-Level Caching (High)
1. Cache checker results per module
2. Cache monomorphization results per module
3. Reuse across builds when module fingerprint unchanged

### P3 — FASE 4 Cache Integration for `loi build` (Medium)
1. Use `build/cache.loi` logic in `loi build` for multi-file
2. Share cache between `loi build` and `loi make`

### P4 — Deterministic Codegen (Medium)
1. Ensure deterministic ordering in codegen (sort HashMap keys)
2. Add test for deterministic fingerprint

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

1. **Cache hit detection**: Add test that verifies no-op build reports "cache hit"
2. **Incremental build**: Change one module, verify only it recompiles
3. **Deterministic fingerprint**: Build twice, verify identical fingerprint
4. **Cross-build cache**: `loi make` then `loi build` shares cache
4. **Benchmark regression**: Run baseline suite after each change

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

**Next Step**: Implement P0 (Cache Hit Reporting) as it's the quickest win and enables measuring effectiveness of subsequent changes.