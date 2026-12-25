# Loi standard library

The library is a set of small packages. Each package has a root file that
re-exports its public declarations and internal files that can be imported
directly when a narrower dependency is preferred.

```loi
import "stdlib/std.loi"        // broad: re-exports the whole std package
import "stdlib/std/fmt.loi"    // narrow: only the formatting helpers
```

Path imports are explicit and resolve from the importing file (or from the
filesystem root when absolute). Logical imports such as `std::fmt` and groups
such as `std::{fmt, vec}` resolve to `stdlib/std/fmt.loi` and `stdlib/std/vec.loi`
through the nearest `stdlib/` directory found by walking ancestors of the importing
file. There is no global search path, manifest, cwd lookup or download. Logical
paths may contain several segments, but they name files, not nested declaration
namespaces: `open import` remains a declaration-level re-export.

For a project outside this repository, pass this directory explicitly:
`loi check main.loi --stdlib-dir /path/to/loi/stdlib` (also accepted by `gen` and
`build`, repeatable; `--lib-dir` is a legacy alias). A nearer project
`stdlib/` still wins; `--auto-c-source`
discovers shims from these roots too.

`build.loi` is a toolchain runner, not another stdlib package. `loi make`
compiles it from this directory and executes it with `LOI_SELF` and
`LOI_TOOLCHAIN_STDLIB` (`LOI_TOOLCHAIN_LIB` remains a compatibility alias).
The scaffold now uses the declarative model: `loi init` writes a `build.loi`
that declares a `model::Project`, adds sources, selects `default_target` and
calls `runner::make`. `build::runner` fills the context, applies
`LOI_BUILD_TARGET` / `LOI_BUILD_PROFILE` / `LOI_BUILD_REBUILD` and the other
`LOI_BUILD_*` overrides, then executes the selected nodes through
`build::exec` with one manifest per target under `output/.loi-build/`. A target
id selects a declared target; the legacy `exe` / `obj` / `lib` aliases select a
kind or apply it to the default target. A project `stdlib/` still wins over the
toolchain copy because logical imports prefer the nearest library root. The
runner needs `process_shim.c` and the shims found by `--auto-c-source`.

The original `loi_build::BuildPlan` remains supported for projects that import
`build` directly. It keeps `new`, `source`, `lib`, `cc_flag`, `mode`,
`optimize`, `target`, `profile` and `run`, and caches its own fingerprint in
`output/.loi-build-cache`. Putting `stdlib/build.loi` in the project overrides
the toolchain copy.

`build/model.loi` and `build/validate.loi` are the opt-in FASE 2 model of the
same toolchain. A script imports them as `import build::model` and
`import build::validate`; `model::project(name)` creates a `Project`, mutators
return stable vector indices for targets/tasks/artifacts, and
`validate::validate_project(project)` checks ids, declared inputs, config and
dependency endpoints. The shapes are `Project`, `BuildTarget`, `BuildTask`,
`Artifact`, `BuildDependency`, `BuildConfig` and `BuildContext`; config is copied
to each target and the context carries root/toolchain/output_dir explicitly.

FASE 3 adds `build/graph.loi` and `build/order.loi` on top of that model.
`graph::build_graph(project)` returns a `BuildGraph` whose nodes follow
declaration order (targets, tasks, artifacts) and whose edges are deduplicated
by `(from, to, kind)`; `graph::target_sources` returns the deduplicated source
list of one target. `order::order_project(project)` runs a deterministic Kahn
sort: an edge `from -> to` means `from` depends on `to`, so `to` is emitted
first, ties are broken by declaration order, and a cycle panics with
`dependency cycle`. Edges of kind `input` are kept for future hashing but are
not graph nodes. None of these modules executes targets, writes manifests or
changes `loi init` / `loi make`: the legacy `BuildPlan` above remains the active
runner path.

FASE 4 adds `build/cache.loi`, also opt-in. `cache::artifact_key(project, id,
program)` returns a versioned FNV-1a key over the target identity, its config,
the effective compiler path and the bytes of every declared input: sources, C
sources, headers, assets, include directories, defines, libs, compiler flags,
link flags, dependency ids, task references and output path. FASE 7 extends the
key with the transitive contents of declared dependencies and writes manifests
through a temporary file plus rename (`loi_build_write_atomic` in `os_shim.c`),
so an interrupted write cannot leave a false success. `cache::needs_build` is
false only when the output and its manifest both exist and still carry that key;
`cache::write_manifest` commits the key after a successful build. The manifest
lives at the path in a declared `Artifact`, otherwise at
`output/.loi-build/<id>.cache`; its parent directory is created by
`loi_build_mkdir`. Headers and assets are declared with `model::add_header` and
`model::add_asset`. Nothing here reads the environment or scans directories, and
`loi make` still uses the legacy `output/.loi-build-cache` stamp.

FASE 5 adds `build/exec.loi`, also opt-in. `exec::run_project(project, program)`
validates the project, obtains the deterministic order from `order::order_project`
and visits one node at a time. For a target it checks `cache::needs_build`,
creates only the declared output/objects directories, calls the compiler through
`spawn_args` with an explicit argument vector, forwards stdout/stderr and
writes the manifest only after a zero exit status. Artifacts are descriptors and
are skipped. Tasks use a closed vocabulary: `operation` stays `noop` or
`generate`, while `set_task_action` selects `noop`, `write`, `copy` or `concat`,
`set_task_content` supplies literal bytes and `set_task_condition` selects
`changed` or `always`. `write` creates one declared output, `copy` reproduces a
declared input and `concat` joins declared inputs in order; no string is ever
interpreted as a shell command. Validation rejects duplicate output paths and
requires outputs under `output_dir`; the graph adds implicit `generate` edges
from a declared output's producer to its consumer. Task cache keys use the
`loi-task-v1` prefix, hash the task fields and declared input bytes, and commit
`output/.loi-build/<id>.cache` (or the declared `Artifact` manifest) only after a
successful action. The caller supplies the compiler path (typically `LOI_SELF`
read outside this module), so the executor itself reads no environment. Linking a
script that imports `build::exec` requires `os_shim.c` and `process_shim.c`;
`operation "run"`, parallelism and `loi make` remain unchanged. FASE 6 adds
`test`, `install` and `clean` below.

FASE 6 extends the same opt-in build modules. `model::asset_dir` (alias
`model::asset`) declares one source tree and destination; `cache::tree_paths`
uses `loi_build_list_files` in `os_shim.c` to return relative paths in lexical
order, skips symlinks and includes their names and bytes in the task key. The
executor copies that declared tree only when the key changes. `model::embed_file`
turns one declared file into a public Loi byte array named `_loi_embed_<id>`
(`open <symbol>: [u8] <- [u8: ...]`); the generated output must be declared as a
target input so a change invalidates the target. `model::test` declares a Loi
program compiled to `output/tests/<id>`; `exec::run_tests(project, program,
filter)` compiles through `spawn_args`, always executes the binary even
when compilation is cached, forwards output and commits the task manifest only
after a zero exit. An empty filter runs every test in declaration order; a
non-empty filter names exactly one. `model::install` copies one declared input
to a destination inside the project with permission bits preserved;
`exec::run_install(project, program)` runs install tasks in declaration order.
`model::clean` plus `model::add_clean_path` names exact paths removed by
`exec::run_clean(project)`. Validation rejects absolute paths and `..` in
install/clean paths before any file is touched, and recognizes outputs produced
by targets. `operation "run"` remains rejected: no string becomes a shell
command. Scripts still need `os_shim.c` and `process_shim.c`; `loi make`, the
CLI, the ABI and legacy `build.loi` are unaffected.

FASE 7 adds explicit toolchain/configuration support. `model::BuildToolchain`
separates host OS/arch/ABI, target OS/arch/ABI, C compiler, linker and archiver;
`model::toolchain()` returns conservative native defaults without reading the
environment. `model::shared_library(id)` declares an `output/lib<id>.so` target,
and validation accepts a non-native triple only when the build context names an
explicit toolchain — no compiler, linker or universal flag is guessed.
`build::config` documents named profiles (`debug`, `test`, `native`, `release`,
`speed`, `size`, `web`) with explicit optimize/mode rules and propagates them to
all targets. `config::apply_env(project, -> changes)` applies the documented
overrides `LOI_BUILD_PROFILE`, `LOI_BUILD_OPTIMIZE`, `LOI_BUILD_MODE`,
`LOI_BUILD_C_COMPILER` and `LOI_BUILD_ARCHIVER`, prints every override in the
form `[config] profile <- env LOI_BUILD_PROFILE=release`, and returns the same
strings. Precedence is defaults < profile < explicit `set_*` mutation <
environment; a caller that must beat the environment applies `apply_env` before
its final explicit mutation. The effective compiler path also participates in
the artifact key, so changing it rebuilds the target.

FASE 8 closed the migration contract and the next step connected it to the CLI.
`loi init` scaffolds a `build.loi` that uses `build::model` and `build::runner`,
and `loi make` runs that model through the graph, cache and executor. The legacy
`BuildPlan` in `stdlib/build.loi` remains importable and unchanged, so older
scripts still build. No legacy API was removed or silently rewritten as a
wrapper, and no parallel scheduling, implicit source discovery, shared library
on non-native targets, cross toolchain download or JSON build description was
introduced. See `SINTAXE.md` §19 for the public summary and
`development/PROGRESS.md` for the phase evidence and limitations.

| Package | Root | Internal files | Shim status |
|---|---|---|---|
| Foundation | `core.loi` | `core/option.loi`, `core/result.loi`, `core/cmp.loi`, `core/mem.loi`, `core/ops.loi` | none |
| Everyday utilities | `std.loi` | `std/num.loi`, `std/convert.loi`, `std/str.loi`, `std/vec.loi`, `std/slice.loi`, `std/map.loi`, `std/hash.loi`, `std/crc32.loi`, `std/random.loi`, `std/ctype.loi`, `std/fmt.loi`, `std/debug.loi`, `std/iter.loi` | none |
| Runtime concepts | `runtime.loi` | `runtime/arena.loi`, `runtime/panic.loi`, `runtime/hooks.loi` | none today |
| Pure math | `math.loi` | `math/const.loi`, `math/generic.loi`, `math/float.loi`, `math/integer.loi` | none |
| Build toolchain | `build.loi`, `build/runner.loi` | `build/cache.loi`, `build/config.loi`, `build/exec.loi`, `build/graph.loi`, `build/model.loi`, `build/order.loi`, `build/validate.loi` | C11 only: `os_shim.c` for env/file/cache and `process_shim.c` |
| Operating system | `os.loi` | `os/env.loi`, `os/time.loi`, `os/file.loi`, `os/path.loi` | C11: `os_shim.c` for env/file/cache; LLVM defines env/file; time uses intrinsics |
| Networking | `net.loi` | `net/address.loi`, `net/socket.loi`, `net/tcp.loi`, `net/udp.loi` | C11: `net_shim.c`; LLVM defines TCP |
| Encodings | `encoding.loi` | `encoding/base64.loi`, `encoding/json.loi`, `encoding/jsonrpc.loi` | C11: `stdio_shim.c` for JSON-RPC I/O; LLVM defines stdio; base64 is pure |
| Processes | `process.loi` | none | C11 only: `process_shim.c` |
| LSP helpers | `lsp.loi` | `lsp/protocol.loi`, `lsp/shim.loi` | C11 only: `lsp_shim.c`, plus stdio via JSON-RPC |

Across the narrow modules the public API uses the short name, because the module
already supplies the namespace: `import std::fmt` gives `fmt::label`,
`fmt::line` and `fmt::parens`, `std::vec` gives `vec::new`, `vec::size`,
`vec::push`, `vec::get` and `vec::sort`, `core::option` gives
`option::some`/`option::unwrap`, `math::generic` gives `min`/`sum`, and so on.
The prefixed duplicates (`fmt_line`, `vec_new`, ...) were removed. Broad package
roots re-export the same short names, so `std::line(...)` still works after
importing `stdlib/std.loi`. A few prefixed names stay because they are not
redundant: `len` is an intrinsic (hence `vec::size`), `view` and `clone` are
reserved, `file_release`, `process_release` and `tcp_stream_release` follow the
checker's `<shape>_release` cleanup convention, and names such as `bytes`,
`copy`, `root` and `state` would collide in a broad root or with locals in
another module. A few short names are shared by two packages (`new` in
`std::vec`/`json`, `assert` in `std`/`runtime`, `eq` in `core`/`std`, `none`
in `option`/`hooks`, `ok` in `result`/`process`, `clamp_f64` in `std`/`math`);
they stay module-resolved, so a program that opens both packages must qualify
them (`vec::new`, `std::assert`). Short names are program-wide declarations,
so narrow imports remain the recommended style.

`pid`, `exit`, `io_close` and `close` bind directly to libc
(`getpid`, `exit`, `close`) through `extern flow ... as`. The C11 backend still
links the package shims for env/file/cache, TCP, stdio, process and LSP; the
LLVM backend defines the env, file, TCP and stdio externs itself, so those
imports need no `--c-source`. `path_exists` in `os/file.loi` takes a runtime
byte-slice path and returns `false` for a missing entry through
`loi_os_path_exists`. No whole shim file has been removed: the remaining C
functions perform ABI conversion, state ownership or process work and stay as
the C11 parity oracle.

Dependencies point one way: `core` imports none of the other packages; `std`
may use `core`; `runtime` is independent; `os` may use `core`/`runtime`; `net`
may use `core`/`os`; `encoding` uses `std` and `os/stdio`; `lsp` uses `encoding`
and `std`. Vendored bindings under `../vendor/` are separate packages.

`encoding/base64.loi` adds RFC 4648 encoding and decoding in pure Loi. Both
flows allocate their result in the caller's `protect` region; decoding rejects
non-alphabet bytes, misplaced padding and lengths that are not a multiple of
four. `encode` / `decode` work from the broad package or the
narrow module; `base64::encode` / `base64::decode` are the same declarations
after importing `stdlib/base64.loi`. Both files bind the alias `base64`, so
import only one of them per module. It needs no C shim; see `../tests/base64.rs`
for round-trip tests over every padding length and invalid input.

Flat paths such as `stdlib/vec.loi` and `stdlib/json.loi` remain as compatibility
facades. They use `open import` with an explicit alias and resolve to the same
declarations and C symbols as the new internal files.

`open` declarations are public; `sealed` declarations stay private to their own
file and are never re-exported. Flows that allocate still require the caller to
write `protect`, and flows that own non-memory resources use `guard`; the
library never hides `alloc`, `give`, `clone`, `view` or `guard` ownership.

Realistic programs: `../examples/package_core.loi`,
`../examples/package_std.loi`, `../examples/package_runtime.loi`,
`../examples/package_math.loi`, `../examples/package_os.loi`,
`../examples/package_net.loi` and `../examples/package_encoding.loi`.
