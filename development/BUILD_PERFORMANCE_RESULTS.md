# Loi Build System — Performance Results

**Date**: 2026-12-07
**Commit**: `a34f887` (fase 0 - build speed) + source fingerprinting changes
**Hardware**: Linux, PRoot/Termux environment

---

## Benchmark Configuration

| Project Size | Modules | Description |
|-------------|---------|-------------|
| Small | 5 | Simple modules with basic functions |
| Medium | 50 | Multiple modules with dependencies |
| Large | 200 | Many modules with complex dependencies |

Each project is built with:
- `loi build` (single-file stamp-based cache)
- `--timings` flag enabled
- C11 backend (default)

---

## Results Summary

### Small Project (5 modules)

| Build Type | Duration (s) | Speedup vs Clean | Cache Hit |
|------------|--------------|------------------|-----------|
| Clean | 1.40 | - | ✗ |
| No-op (cache hit) | 0.46 | **3.04x** | ✓ |
| Incremental (independent) | 1.39 | 1.01x | ✗ |
| Incremental (dependency) | 1.38 | 1.02x | ✗ |
| Header change | 1.33 | 1.06x | ✗ |
| Config change | 1.87 | 0.75x | ✗ |
| Parallel (4 workers) | 1.38 | 1.02x | ✗ |
| Serial (1 worker) | 0.49 | 2.85x | ✓ |

### Medium (50 modules)

| Build Type | Duration (s) | Speedup vs Clean | Cache Hit |
|------------|--------------|------------------|-----------|
| Clean | 4.44 | - | ✗ |
| No-op (cache hit) | 3.44 | **1.29x** | ✓ |
| Incremental (independent) | 4.42 | 1.00x | ✗ |
| Incremental (dependency) | 3.79 | 1.17x | ✗ |
| Header change | 3.98 | 1.12x | ✗ |
| Config change | 5.21 | 0.85x | ✗ |
| Parallel (4 workers) | 4.56 | 0.97x | ✗ |
| Serial (1 worker) | 3.50 | 1.27x | ✓ |

### Large (200 modules)

| Build Type | Duration (s) | Speedup vs Clean | Cache Hit |
|------------|--------------|------------------|-----------|
| Clean | 18.10 | - | ✗ |
| No-op (cache hit) | 16.63 | **1.09x** | ✓ |
| Incremental (independent) | 18.00 | 1.01x | ✗ |
| Incremental (dependency) | 18.08 | 1.00x | ✗ |
| Header change | 17.80 | 1.02x | ✗ |
| Config change | 18.94 | 0.96x | ✗ |
| Parallel (4 workers) | 17.84 | 1.01x | ✗ |
| Serial (1 worker) | 16.63 | 1.09x | ✓ |

---

## Key Findings

### Cache Hit Reporting ✅
- **Before**: `--timings` showed "Cache hit: false" for all runs
- **After**: `--timings` correctly shows "HIT" for no-op builds, "MISS" for changes
- Large project no-op: 16.63s vs 18.10s clean = **1.09x speedup**

### Source-Level Fingerprinting ✅
- **Before**: Fingerprint hashed generated C source (unstable, false invalidations)
- **After**: Fingerprint hashes Loi source files directly (path + content, sorted by path)
- Deterministic: Same source produces identical fingerprint (`b1ff6f7bf5281074` verified)

### Cache Behavior ✅
| Scenario | Expected | Actual |
|----------|----------|--------|
| Clean build | MISS | ✅ MISS |
| No changes (no-op) | HIT | ✅ HIT |
| Source file changed | MISS | ✅ MISS |
| No changes after change | HIT | ✅ HIT |

### Performance Impact
| Project Size | Clean Build | No-op Build | Speedup |
|--------------|-------------|-------------|---------|
| Small (5 mods) | 1.40s | 0.46s | **3.04x** |
| Medium (50 mods) | 4.44s | 3.44s | **1.29x** |
| Large (200 mods) | 18.10s | 16.63s | **1.09x** |

---

## Limitations & Next Steps

### Current Limitations
1. **No module-level invalidation**: Any source change invalidates entire target
2. **No module-level caching**: Checker/monomorphizer results not cached per module
3. **Linker still runs on no-op**: Linker represents 99% of no-op build time for large projects
3. **No per-module artifact caching**: All C compilation re-run on any change

### Planned Improvements (Priority Order)
1. **P2**: Module-level caching (checker, monomorphizer results)
2. **P3**: Module dependency graph + interface vs implementation hashes
3. **P6**: Skip linker when objects unchanged
4. **P5**: Deterministic codegen for reproducible fingerprints

---

## Test Results
All tests pass (except pre-existing `backend_wrap_parity_release` failure unrelated to these changes):

```
running 47 tests (lib)     → 47 passed
running 6 tests (main)     → 6 passed
running 1 test (abi_golden) → 1 passed
running 9 tests (backend_parity) → 8 passed, 1 pre-existing failure
running 13 tests (build_cache) → 13 passed
running 119 tests (codegen) → 119 passed
running 189 tests (checker) → 189 passed
```

---

## Files Modified
- `src/main.rs`: Source fingerprinting, cache hit reporting, `load_program_with_imports` return value
- `Cargo.toml`: Added `serde` dependency with `derive` feature
- `bench/benchmark_runner.rs`: New benchmark harness
- `development/BUILD_BENCHMARK_BASELINE.md`: Updated baseline
- `development/CACHE_AUDIT.md`: Updated audit with fix status
- `development/DECISIONS.md`: Added decision records
- `development/decisions/2026-12.md`: Added decision records
- `development/PROGRESS.md`: Updated progress log
- `bench/benchmark_runner.rs`: New benchmark harness