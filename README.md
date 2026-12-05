<p align="center">
  <img src="website/assets/logo.svg" alt="Loi" width="72" height="72">
</p>

<h1 align="center">Loi</h1>

<p align="center">
  <em>A compiled systems language with single ownership, explicit directions,
  and lexical memory regions.</em>
</p>

<p align="center">
  Rust 1.88+ &middot; C11 backend &middot; MIT OR Apache-2.0
</p>

---

## Contents

- [Why Loi](#why-loi)
- [Quick start](#quick-start)
- [Command-line interface](#command-line-interface)
- [Language at a glance](#language-at-a-glance)
- [Repository layout](#repository-layout)
- [Documentation](#documentation)
- [Testing](#testing)
- [License](#license)

## Why Loi

Loi is built around three ideas:

- **Single ownership** — one live name per value, with `give` for transfer and
  `clone` for an explicit duplicate.
- **Explicit directions** — `<-` reads, `->` initializes, `<->` reads and
  writes, `=>` returns. Effects are visible at the call site.
- **Lexical memory regions** — `protect { ... }` owns everything allocated
  inside it; nothing escapes.

The compiler is written in Rust (edition 2024, standard library only) and emits
C11, so the normal toolchain is Cargo plus a C compiler. Ambiguous expressions
are not rejected: Loi defines strict left-to-right evaluation for operands,
arguments and assignment, while `and`/`or` keep their short-circuit behavior.
Internally, the checker records ownership and loan effects in one `FlowSummary`
per flow using structured `DataPath`s; this model is compiler-only and adds no
syntax. See [`development/DATA_FLOW_DESIGN.md`](development/DATA_FLOW_DESIGN.md).

**Requirements:** Rust 1.88 or newer (the verified minimum supported version)
and a C11 compiler.

```loi
shape Vec2 { x: f64, y: f64 }

open flow main
    => i32
{
    mut total: f64 <- 0
    protect {
        mut points: [Vec2]
        alloc(-> points, Vec2, 3)
        for i in 0..3 {
            points[i] = Vec2 { x: i as f64, y: 2 * i as f64 }
            total += points[i].x + points[i].y
        }
    }
    if total != 9 {
        => 1
    }
    => 0
}
```

## Quick start

```sh
cargo build                         # builds both loi and the separate loi-lsp
./target/debug/loi check examples/flow_syntax.loi
./target/debug/loi build examples/flow_syntax.loi -o flow_demo
./flow_demo

# Or scaffold a project and let its build.loi drive compilation:
./target/debug/loi init demo
cd demo
../target/debug/loi make
./output/demo
```

## Command-line interface

```text
loi <lex|parse|fmt|check> FILE
loi complete FILE --line N --column N
loi lsp-info FILE --kind KIND [--line N --column N] [--uri URI] [--new-name NAME]
loi semantic-info FILE --kind completion|hover|definition|signature --line N --column N
          [--buffer FILE] [--uri URI] [--stdlib-dir DIR]...
loi gen FILE [-o out.c] [--emit-h header.h] [--emit-ir ir] [--source-map map.json]
loi build FILE... [-o out] [--emit exe|obj|lib] [--debug|--release] [--rebuild]
          [--emit-c c] [--emit-h header.h] [--emit-ir ir]
          [--arena-size BYTES] [--source-map map.json]
          [--cc-flag F]... [--c-source FILE]... [--obj-dir DIR]
          [--auto-c-source] [--stdlib-dir DIR]...
loi clean FILE [-o out]
loi init NAME
loi make
```

`--lib-dir` is still accepted as a legacy alias of `--stdlib-dir`.

`loi init NAME` creates a deterministic project: `src/main.loi`, `build.loi`,
`.gitignore` (ignoring `output/`) and `output/` with `config.txt` and `objects/`.
`config.txt` is an informational snapshot; the plan in `build.loi` is
authoritative. From that directory, `loi make` compiles and runs `build.loi`;
it builds the declared targets into `output/` and records one cache manifest per
target under `output/.loi-build/`, so an unchanged project reports
`[make] up to date`. `make` only builds: run `./output/NAME` yourself.

The generated plan uses the declarative build model:

```loi
open import build::model
import build::runner

open flow main
    => i32
{
    protect {
        mut project: model::Project
        model::project("demo", -> project)
        mut app: u64
        model::executable(<-> project, "demo", -> app)
        model::add_source(<-> project, app, "src/main.loi")
        model::default_target(<-> project, "demo")
        => runner::make(<-> project)
    }
}
```

`runner::make` applies the `LOI_BUILD_*` overrides, selects the default target
and executes the ordered graph through `build::exec`. Add sources with
`add_source`, dependencies with `add_dep`, system libraries with `add_lib("m")`
(forwards `-lm`), raw flags with `add_cc_flag`, and tasks with
`task`/`asset`/`embed_file`/`test`/`install`/`clean`; select named profiles with
`config::apply_profile`. `LOI_BUILD_TARGET` accepts a declared target id or the
legacy `exe|obj|lib` kinds, `LOI_BUILD_PROFILE=debug|release` and
`LOI_BUILD_REBUILD=1` override the plan without editing `build.loi`. The older
`BuildPlan` API in `stdlib/build.loi` remains supported, and a project-local
`stdlib/build.loi` still overrides the toolchain copy. `--obj-dir DIR` on `loi build` writes one object
and header per source into `DIR` instead of beside the sources; it forces the
multi-object pipeline even for a single input and therefore requires `-o`.

`cargo build` also produces `target/debug/loi-lsp`, a separate stdio language
server like `clangd`. Editors start it directly; it compiles and caches the
server written in `examples/lsp_server.loi` on first launch and uses the
compiler next to it for `loi check`. Set `LOI_COMPILER` to override that
compiler, or `LOI_LSP_CACHE_DIR` to move the cached server. `initialize`
advertises full-document sync, diagnostics, completion, hover, definition,
references, rename, document symbols, semantic tokens, inlay hints, folding
ranges, code actions, signature help, code lenses and call hierarchy; warnings
arrive as severity 2,
compiler suggestions are appended to diagnostic messages, and editor requests
are answered from a cache of the editor buffer. Completion, hover, definition
and signature help are forwarded to
`loi semantic-info FILE --kind ... [--line N --column N] [--buffer FILE] [--uri URI]`,
which resolves imports through the compiler and accepts unsaved editor text via
`--buffer`; the remaining kinds use
`loi lsp-info FILE --kind ... [--line N --column N] [--uri URI] [--new-name NAME]`.
The extra editor kinds are `codeLens` (a reference count above each flow) and
`callHierarchyPrepare` / `callHierarchyIncomingCalls` /
`callHierarchyOutgoingCalls`, all resolved from the same buffer; the code lens
runs the extension's `loi.showReferences` command.
`loi complete FILE --line N --column N` remains the raw-token completion for
direct editor use. File URIs are normalized to forward slashes, percent escapes
are decoded and the extra slash before a Windows drive is removed before the
compiler opens the path.

For VS Code, install the packaged `editors/vscode-loi` extension. It registers
the `.loi` language with syntax highlighting, snippets and bracket matching,
ships a `vs-seti`-based file icon theme with the Loi icon for `.loi` files, and
uses a real PNG icon in the Extensions view. It discovers `loi-lsp` on PATH and
in the workspace's `target/debug` / `target/release` folders, pairs it with the
`loi` binary next to it, and reports a specific error if neither is found. Set
`loi.lsp.command`, `loi.compiler` or `loi.lsp.cacheDir` when those defaults do
not fit your setup. A status-bar item shows the live number of Loi errors and
warnings (and opens Problems when clicked); **Loi: Restart Language Server**
and **Loi: Show Language Server Output** are in the Command Palette.

For Neovim, point `vim.g.loi_lsp_cmd` at the binary and load the bundled
integration; it works with the built-in client on Neovim 0.11+ and falls back to
`nvim-lspconfig` on older releases:

```lua
vim.g.loi_lsp_cmd = "/absolute/path/to/loi-lsp"
dofile("/absolute/path/to/loi/editors/nvim/loi.lua")
```

The plugin registers the `loi` filetype, uses `build.loi` and `.git` as
workspace markers, and adds buffer-local hover, definition, references, rename
and code-action keymaps (disable with `vim.g.loi_lsp_keymaps = false`). Set
`vim.g.loi_lsp_autocomplete = true` to enable completion on Neovim 0.11+.
`loi check` and the LSP resolve toolchain packages such as `build` and `std`
from the compiler's own `stdlib/` even when the project has no local copy, so a
generated `build.loi` produces no false import error in the editor.

Every mode accepts `--error-format human|short|json` (default `human`) and
`--color auto|always|never` (default `auto`). Human diagnostics show the source
line with labelled underlines and a final error count; `short` keeps the
historical `path:line:column: message` form for tools and editors; `json`
emits one machine-readable object per diagnostic. `auto` colors only when
standard error is a terminal and honors `NO_COLOR`; `CLICOLOR_FORCE` overrides
that detection.

`gen` writes C11; `build` invokes `cc` (or `$CC`) and `ar` (or `$AR`) and
supports incremental builds. `--emit-asm` is deliberately rejected: the x86-64
assembly backend is an unfinished draft. LLVM is the preferred backend for new
programs; C11 remains the default backend, reference oracle and compatibility
path.

On the PRoot/Termux development environment, use the host toolchain:

```sh
export PATH=/root/.cargo/bin:$PATH
export RUSTFLAGS="-C linker=/usr/bin/gcc"
cargo test --all-targets
```

## Language at a glance

- `shape` declares data; `flow` declares functions. Bodies use braces, data
  uses brackets, movement uses arrows.
- Slices are `[T]`, strings are `[u8]`, and indexing is bounds-checked.
- `protect` is a growable bump arena. `--arena-size` sets the initial chunk.
- Signed integer arithmetic traps on overflow; unsigned arithmetic wraps at
  its declared width; division and remainder by zero trap with a source
  position.
- Bitwise and shift operators (`&`, `|`, `^`, `~`, `<<`, `>>`) and compound
  forms are available for masks, flags and hashing; shift counts are checked.
- Operands, arguments and assignment are evaluated strictly left to right;
  `and` and `or` short-circuit. See `SINTAXE.md` under "Evaluation order".
- `read_file`, `write_file`, `read_stdin` and `read_line` cover whole-file and
  stdin I/O. `path_exists` in `stdlib/os/file.loi` checks a runtime byte-slice
  path through `os_shim.c`; a missing path is `false`, not a trap. `print_int`, `print_float` and `printf` print numbers and formatted
  text without building strings by hand; `printf` checks its varargs against a
  literal format string. `format` builds a string from `{}` placeholders; a
  `[u8]` argument prints its bytes, not its slice header. Reads and `format`
  allocate in the current `protect` region.
- `loi fmt` preserves `//` comments and is idempotent.
- Foreign C is available through `opaque` handles, `cstr`, `extern flow` and
  vendored shims.
- The explicit library is modular: `stdlib/std.loi`, `stdlib/math.loi` and
  `stdlib/ctype.loi` are pure Loi; `stdlib/os.loi` and `stdlib/net.loi` are thin bindings
  with POSIX shims.
- Every file is a module and `import` binds a namespace: `import os` exposes
  `os::env`, `import os as o` exposes `o::env`, `open import os` is the explicit
  way to use names unqualified, and `import os::env` binds one public item.
  See `SINTAXE.md` §13.

Start with [`SINTAXE.md`](SINTAXE.md) for the canonical surface and
[`examples/flow_syntax.loi`](examples/flow_syntax.loi) for a complete tour.
[`examples/marks.loi`](examples/marks.loi) and
[`examples/choices.loi`](examples/choices.loi) show finite tag sets and checked
tagged payloads. [`examples/layout.loi`](examples/layout.loi) demonstrates
`with { ... }` blocks for alignment, packing and inline hints.
[`examples/recent_features.loi`](examples/recent_features.loi)
combines comptime `quote`/`unquote`/`splice`, brace declarations, `Option<T>`,
deep `clone`, zero-copy `view`, structural comparison and `format` in one
runnable program. The raylib examples include an automatic sound synth and a
C3-inspired audio visualizer; see [`website/docs.html`](website/docs.html) for
their build commands.

## Repository layout

| Path | Contents |
|---|---|
| `src/` | Compiler binaries (`loi` and the `loi-lsp` launcher), lexer, parser, type/ownership checker, `flow.rs` effect primitives, C backend, draft IR/assembly |
| `tests/` | Lexer/parser/checker/codegen/CLI/bindgen integration tests, including `data_path.rs` for flow path effects |
| `stdlib/*.loi`, `stdlib/*_shim.c` | Modular library, the `loi make` runner (`build.loi`) and POSIX shims for `os`/`net` |
| `examples/` | Reference programs, including `flow_syntax.loi`, `marks.loi`, `choices.loi`, `layout.loi`, `recent_features.loi`, `systems.loi` and `tictactoe.loi` |
| `vendor/` | Generated Loi bindings for SDL2 and raylib 5.5, with shims and skip reports |
| `tools/bindgen/` | Header-to-Loi binding generator |
| `website/` | Static site, documentation and local playground |
| `development/` | Language spec, progress, decisions, audits, Data Flow design and agent instructions |

## Documentation

- [`SINTAXE.md`](SINTAXE.md) — canonical syntax reference.
- [`development/LOI_SPEC.md`](development/LOI_SPEC.md) — language design and
  rationale.
- [`development/PROGRESS.md`](development/PROGRESS.md) — current compiler
  state and limitations.
- [`development/DECISIONS.md`](development/DECISIONS.md) — decision log.
- [`development/DATA_FLOW_DESIGN.md`](development/DATA_FLOW_DESIGN.md) — internal Data Flow design and FASE 2 status.
- [`development/CONTRACTS.md`](development/CONTRACTS.md) — verifiable language contracts.
- [`development/MUTATION.md`](development/MUTATION.md) — manual mutation-smoke procedure.
- [`website/docs.html`](website/docs.html) — public documentation.
- [`website/README.md`](website/README.md) — how to run the site and
  playground.

## Testing

The reproducible gate used by CI is:

```sh
./tools/ci.sh
```

It runs formatting, clippy, all Rust targets, golden-file integrity, the declared
MSRV, example checks, strict C11 syntax checks, UBSan/ASan probes, runtime/contract
suites, fuzz-smoke/property suites, an ABI golden and differential C11/LLVM suites.
Individual steps can be selected, for example `./tools/ci.sh tests` or
`./tools/ci.sh c11-strict`.

The underlying commands are still available directly:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

Compile-and-run tests are skipped when `cc` is unavailable; the gate reports
those skips and fails unless `LOI_ALLOW_SKIPS=1` is set explicitly. The playground
and the binding generator have their own prerequisites (`node` and `clang`
respectively); see `website/README.md` and `vendor/<library>/README.md`. To
regenerate an expected file, set `LOI_BLESS=1`, review the diff and commit it;
CI rejects both `LOI_BLESS=1` and dirty golden files.

## License

MIT OR Apache-2.0.
