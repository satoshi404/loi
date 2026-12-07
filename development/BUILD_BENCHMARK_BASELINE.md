# Loi Build System Benchmark Baseline

Generated: 2026-12-07 10:34:57

| Project | Build Type | Duration (s) | Cache Hit | Modules Recompiled | Workers | Success |
|---------|------------|--------------|-----------|-------------------|---------|---------|
| project-small | clean | 1.303 | ✗ | 0 | 1 | ✓ |
| project-small | noop | 0.456 | ✓ | 0 | 1 | ✓ |
| project-small | incremental-independent | 0.433 | ✓ | 0 | 1 | ✓ |
| project-small | incremental-dependency | 0.422 | ✓ | 0 | 1 | ✓ |
| project-small | header | 1.203 | ✗ | 0 | 1 | ✓ |
| project-small | config | 1.785 | ✗ | 0 | 1 | ✓ |
| project-small | parallel | 1.278 | ✗ | 0 | 1 | ✓ |
| project-small | serial | 0.466 | ✓ | 0 | 1 | ✓ |
| project-medium | clean | 4.487 | ✗ | 0 | 1 | ✓ |
| project-medium | noop | 3.604 | ✓ | 0 | 1 | ✓ |
| project-medium | incremental-independent | 3.810 | ✓ | 0 | 1 | ✓ |
| project-medium | incremental-dependency | 3.672 | ✓ | 0 | 1 | ✓ |
| project-medium | header | 4.520 | ✗ | 0 | 1 | ✓ |
| project-medium | config | 5.544 | ✗ | 0 | 1 | ✓ |
| project-medium | parallel | 4.678 | ✗ | 0 | 1 | ✓ |
| project-medium | serial | 3.634 | ✓ | 0 | 1 | ✓ |
| project-large | clean | 19.247 | ✗ | 0 | 1 | ✓ |
| project-large | noop | 17.906 | ✓ | 0 | 1 | ✓ |
| project-large | incremental-independent | 17.725 | ✓ | 0 | 1 | ✓ |
| project-large | incremental-dependency | 17.502 | ✓ | 0 | 1 | ✓ |
| project-large | header | 19.249 | ✗ | 0 | 1 | ✓ |
| project-large | config | 21.135 | ✗ | 0 | 1 | ✓ |
| project-large | parallel | 19.166 | ✗ | 0 | 1 | ✓ |
| project-large | serial | 18.080 | ✓ | 0 | 1 | ✓ |

## Summary by Project Size


### small

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 1.303 | - |
| noop | 0.456 | 2.86x |
| incremental-independent | 0.433 | 3.01x |
| incremental-dependency | 0.422 | 3.08x |
| header | 1.203 | 1.08x |
| config | 1.785 | 0.73x |
| parallel | 1.278 | 1.02x |
| serial | 0.466 | 2.80x |

### medium

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 4.487 | - |
| noop | 3.604 | 1.25x |
| incremental-independent | 3.810 | 1.18x |
| incremental-dependency | 3.672 | 1.22x |
| header | 4.520 | 0.99x |
| config | 5.544 | 0.81x |
| parallel | 4.678 | 0.96x |
| serial | 3.634 | 1.23x |

### large

| Build Type | Duration (s) | Speedup vs Clean |
|------------|--------------|------------------|
| clean | 19.247 | - |
| noop | 17.906 | 1.07x |
| incremental-independent | 17.725 | 1.09x |
| incremental-dependency | 17.502 | 1.10x |
| header | 19.249 | 1.00x |
| config | 21.135 | 0.91x |
| parallel | 19.166 | 1.00x |
| serial | 18.080 | 1.06x |
