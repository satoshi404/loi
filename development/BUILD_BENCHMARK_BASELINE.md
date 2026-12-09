# Loi Build System Benchmark Baseline

Generated: 2026-12-08 18:49:17

| Project | Build Type | Duration (s) | Cache Hit | Modules Recompiled | Workers | Success |
|---------|------------|--------------|-----------|-------------------|---------|---------|
| project-small | clean | 1.290 | ✗ | 0 | 1 | ✓ |
| project-small | noop | 0.037 | ✓ | 0 | 1 | ✓ |
| project-small | incremental-independent | 1.242 | ✓ | 0 | 1 | ✓ |
| project-small | incremental-dependency | 1.214 | ✓ | 0 | 1 | ✓ |
| project-small | header | 1.251 | ✗ | 0 | 1 | ✓ |
| project-small | config | 1.713 | ✗ | 0 | 1 | ✓ |
| project-small | parallel | 1.166 | ✗ | 0 | 1 | ✓ |
| project-small | serial | 0.033 | ✓ | 0 | 1 | ✓ |
| project-medium | clean | 4.455 | ✗ | 0 | 1 | ✓ |
| project-medium | noop | 0.070 | ✓ | 0 | 1 | ✓ |
| project-medium | incremental-independent | 4.141 | ✓ | 0 | 1 | ✓ |
| project-medium | incremental-dependency | 4.201 | ✓ | 0 | 1 | ✓ |
| project-medium | header | 4.091 | ✗ | 0 | 1 | ✓ |
| project-medium | config | 5.102 | ✗ | 0 | 1 | ✓ |
| project-medium | parallel | 4.357 | ✗ | 0 | 1 | ✓ |
| project-medium | serial | 0.063 | ✓ | 0 | 1 | ✓ |
| project-large | clean | 19.062 | ✗ | 0 | 1 | ✓ |
| project-large | noop | 0.132 | ✓ | 0 | 1 | ✓ |
| project-large | incremental-independent | 18.488 | ✓ | 0 | 1 | ✓ |
| project-large | incremental-dependency | 18.637 | ✓ | 0 | 1 | ✓ |
| project-large | header | 17.680 | ✗ | 0 | 1 | ✓ |
| project-large | config | 21.176 | ✗ | 0 | 1 | ✓ |
| project-large | parallel | 19.268 | ✗ | 0 | 1 | ✓ |
| project-large | serial | 0.135 | ✓ | 0 | 1 | ✓ |

## Summary by Project Size


### small

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 1.290 | - |
| noop | 0.037 | 35.25x |
| incremental-independent | 1.242 | 1.04x |
| incremental-dependency | 1.214 | 1.06x |
| header | 1.251 | 1.03x |
| config | 1.713 | 0.75x |
| parallel | 1.166 | 1.11x |
| serial | 0.033 | 39.46x |

### medium

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 4.455 | - |
| noop | 0.070 | 63.68x |
| incremental-independent | 4.141 | 1.08x |
| incremental-dependency | 4.201 | 1.06x |
| header | 4.091 | 1.09x |
| config | 5.102 | 0.87x |
| parallel | 4.357 | 1.02x |
| serial | 0.063 | 70.85x |

### large

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 19.062 | - |
| noop | 0.132 | 143.94x |
| incremental-independent | 18.488 | 1.03x |
| incremental-dependency | 18.637 | 1.02x |
| header | 17.680 | 1.08x |
| config | 21.176 | 0.90x |
| parallel | 19.268 | 0.99x |
| serial | 0.135 | 141.04x |
