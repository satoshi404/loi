# Loi Build System Benchmark Baseline

Generated: 2026-12-07 17:38:22

| Project | Build Type | Duration (s) | Cache Hit | Modules Recompiled | Workers | Success |
|---------|------------|--------------|-----------|-------------------|---------|---------|
| project-small | clean | 1.403 | ✗ | 0 | 1 | ✓ |
| project-small | noop | 0.461 | ✓ | 0 | 1 | ✓ |
| project-small | incremental-independent | 1.386 | ✗ | 0 | 1 | ✓ |
| project-small | incremental-dependency | 1.380 | ✗ | 0 | 1 | ✓ |
| project-small | header | 1.326 | ✗ | 0 | 1 | ✓ |
| project-small | config | 1.866 | ✗ | 0 | 1 | ✓ |
| project-small | parallel | 1.378 | ✗ | 0 | 1 | ✓ |
| project-small | serial | 0.492 | ✓ | 0 | 1 | ✓ |
| project-medium | clean | 4.438 | ✗ | 0 | 1 | ✓ |
| project-medium | noop | 3.439 | ✓ | 0 | 1 | ✓ |
| project-medium | incremental-independent | 4.419 | ✗ | 0 | 1 | ✓ |
| project-medium | incremental-dependency | 3.785 | ✗ | 0 | 1 | ✓ |
| project-medium | header | 3.978 | ✗ | 0 | 1 | ✓ |
| project-medium | config | 5.208 | ✗ | 0 | 1 | ✓ |
| project-medium | parallel | 4.563 | ✗ | 0 | 1 | ✓ |
| project-medium | serial | 3.499 | ✓ | 0 | 1 | ✓ |
| project-large | clean | 18.103 | ✗ | 0 | 1 | ✓ |
| project-large | noop | 16.626 | ✓ | 0 | 1 | ✓ |
| project-large | incremental-independent | 18.001 | ✗ | 0 | 1 | ✓ |
| project-large | incremental-dependency | 18.079 | ✗ | 0 | 1 | ✓ |
| project-large | header | 17.798 | ✗ | 0 | 1 | ✓ |
| project-large | config | 18.939 | ✗ | 0 | 1 | ✓ |
| project-large | parallel | 17.843 | ✗ | 0 | 1 | ✓ |
| project-large | serial | 16.628 | ✓ | 0 | 1 | ✓ |

## Summary by Project Size


### small

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 1.403 | - |
| noop | 0.461 | 3.04x |
| incremental-independent | 1.386 | 1.01x |
| incremental-dependency | 1.380 | 1.02x |
| header | 1.326 | 1.06x |
| config | 1.866 | 0.75x |
| parallel | 1.378 | 1.02x |
| serial | 0.492 | 2.85x |

### medium

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 4.438 | - |
| noop | 3.439 | 1.29x |
| incremental-independent | 4.419 | 1.00x |
| incremental-dependency | 3.785 | 1.17x |
| header | 3.978 | 1.12x |
| config | 5.208 | 0.85x |
| parallel | 4.563 | 0.97x |
| serial | 3.499 | 1.27x |

### large

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 18.103 | - |
| noop | 16.626 | 1.09x |
| incremental-independent | 18.001 | 1.01x |
| incremental-dependency | 18.079 | 1.00x |
| header | 17.798 | 1.02x |
| config | 18.939 | 0.96x |
| parallel | 17.843 | 1.01x |
| serial | 16.628 | 1.09x |
