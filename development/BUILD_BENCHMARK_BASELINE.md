# Loi Build System Benchmark Baseline

Generated: 2026-12-10 00:18:54

Measured with the debug `loi` binary against a multi-object project (`main` + `solo` roots, `main -> dep -> lib`, filler modules imported by `main`).
Every row records what actually ran, parsed from `--timings` and `--explain`.

| Project | Scenario | Time (s) | Cache hit | Modules | Parsed | .lmi | Manifest | Parse hit/miss | Check hit/miss | Mono hit/miss | Objects compiled/reused | Links run/skipped | Modules recompiled |
|---------|----------|----------|-----------|---------|--------|------|----------|----------------|----------------|---------------|-------------------------|-------------------|--------------------|
| project-small | cold | 1.023 | no | 9 | 9 | 0 | 0 | 0/9 | 0/1 | 0/1 | 2/0 | 1/0 | 9 |
| project-small | noop | 0.021 | yes | 9 | 0 | 0 | 9 | 0/0 | 1/0 | 1/0 | 0/2 | 0/1 | 0 |
| project-small | private-body | 0.770 | no | 9 | 1 | 8 | 0 | 8/1 | 0/1 | 0/1 | 1/1 | 1/0 | 1 |
| project-small | public-interface | 0.908 | no | 9 | 1 | 8 | 0 | 8/1 | 0/1 | 0/1 | 1/1 | 1/0 | 3 |
| project-small | unrelated-module | 0.817 | no | 9 | 1 | 8 | 0 | 8/1 | 0/1 | 0/1 | 1/1 | 1/0 | 1 |
| project-small | config-debug-to-release | 1.271 | no | 9 | 0 | 9 | 0 | 9/0 | 1/0 | 1/0 | 2/0 | 1/0 | 9 |
| project-medium | cold | 2.402 | no | 54 | 54 | 0 | 0 | 0/54 | 0/1 | 0/1 | 2/0 | 1/0 | 54 |
| project-medium | noop | 0.064 | yes | 54 | 0 | 0 | 54 | 0/0 | 1/0 | 1/0 | 0/2 | 0/1 | 0 |
| project-medium | private-body | 2.194 | no | 54 | 1 | 53 | 0 | 53/1 | 0/1 | 0/1 | 1/1 | 1/0 | 1 |
| project-medium | public-interface | 2.191 | no | 54 | 1 | 53 | 0 | 53/1 | 0/1 | 0/1 | 1/1 | 1/0 | 3 |
| project-medium | unrelated-module | 1.750 | no | 54 | 1 | 53 | 0 | 53/1 | 0/1 | 0/1 | 1/1 | 1/0 | 1 |
| project-medium | config-debug-to-release | 2.555 | no | 54 | 0 | 54 | 0 | 54/0 | 1/0 | 1/0 | 2/0 | 1/0 | 54 |
| project-large | cold | 8.013 | no | 204 | 204 | 0 | 0 | 0/204 | 0/1 | 0/1 | 2/0 | 1/0 | 204 |
| project-large | noop | 0.121 | yes | 204 | 0 | 0 | 204 | 0/0 | 1/0 | 1/0 | 0/2 | 0/1 | 0 |
| project-large | private-body | 7.286 | no | 204 | 1 | 203 | 0 | 203/1 | 0/1 | 0/1 | 1/1 | 1/0 | 1 |
| project-large | public-interface | 8.444 | no | 204 | 1 | 203 | 0 | 203/1 | 0/1 | 0/1 | 1/1 | 1/0 | 3 |
| project-large | unrelated-module | 4.421 | no | 204 | 1 | 203 | 0 | 203/1 | 0/1 | 0/1 | 1/1 | 1/0 | 1 |
| project-large | config-debug-to-release | 9.036 | no | 204 | 0 | 204 | 0 | 204/0 | 1/0 | 1/0 | 2/0 | 1/0 | 204 |

## Speedup vs cold build


### small

| Scenario | Time (s) | Speedup vs cold |
|----------|----------|------------------|
| cold | 1.023 | 1.00x |
| noop | 0.021 | 48.21x |
| private-body | 0.770 | 1.33x |
| public-interface | 0.908 | 1.13x |
| unrelated-module | 0.817 | 1.25x |
| config-debug-to-release | 1.271 | 0.80x |

### medium

| Scenario | Time (s) | Speedup vs cold |
|----------|----------|------------------|
| cold | 2.402 | 1.00x |
| noop | 0.064 | 37.31x |
| private-body | 2.194 | 1.09x |
| public-interface | 2.191 | 1.10x |
| unrelated-module | 1.750 | 1.37x |
| config-debug-to-release | 2.555 | 0.94x |

### large

| Scenario | Time (s) | Speedup vs cold |
|----------|----------|------------------|
| cold | 8.013 | 1.00x |
| noop | 0.121 | 66.29x |
| private-body | 7.286 | 1.10x |
| public-interface | 8.444 | 0.95x |
| unrelated-module | 4.421 | 1.81x |
| config-debug-to-release | 9.036 | 0.89x |
