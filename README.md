<p align="center">
  <img src="website/assets/logo.svg" alt="Loi logo" width="96" height="96">
</p>

<h1 align="center">Loi</h1>

<p align="center">
  <strong>A compiled systems language with single ownership, explicit directions,<br>
  and lexical memory regions.</strong>
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img alt="Rust 1.88+" src="https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust"></a>
  <a href="LICENSE-MIT"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue"></a>
  <img alt="Backends: C11 + LLVM + TCC" src="https://img.shields.io/badge/backends-C11%20%2B%20LLVM%20%2B%20TCC-informational">
  <img alt="Edition 2024" src="https://img.shields.io/badge/edition-2024-lightgrey">
</p>

<p align="center">
  <a href="SINTAXE.md">Syntax</a> &middot;
  <a href="development/LOI_SPEC.md">Spec</a> &middot;
  <a href="website/docs.html">Documentation</a> &middot;
  <a href="examples/">Examples</a>
</p>

---

## Table of contents

- [Overview](#overview)
- [Quick start](#quick-start)
- [Backends](#backends)
- [Examples](#examples)
- [Command-line interface](#command-line-interface)
- [Language at a glance](#language-at-a-glance)
- [Project workflow](#project-workflow)
- [Packages](#packages)
- [Repository layout](#repository-layout)
- [Documentation](#documentation)
- [Testing](#testing)
- [License](#license)

## Overview

Loi is a small, compiled systems language built around three ideas:

- **Single ownership** — one live name per value, with `give` for transfer and
  `clone` for an explicit duplicate.
- **Explicit directions** — `<-` reads, `->` initializes, `<->` reads and
  writes, `=>` returns. Effects are visible at every call site.
- **Lexical memory regions** — `protect { ... }` owns everything allocated
  inside it; nothing escapes.

The compiler is written in Rust (edition 2024, standard library only) and emits
C11 by default, with an LLVM backend available for new programs. The normal
toolchain is Cargo plus a C compiler.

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
    if total != 9 { => 1 }
    => 0
}
```

## Quick start

```sh
cargo build                         # builds loi and loi-lsp (LSP server)
./target/debug/loi check examples/flow_syntax.loi
./target/debug/loi build examples/flow_syntax.loi -o flow_demo
./flow_demo

# Scaffold a project and let its build.loi drive compilation:
./target/debug/loi init demo
cd demo
../target/debug/loi make
./output/demo
```

## Backends

| Backend | Flag | Notes |
|---|---|---|
| C11 | `--backend c` (default) | Reference oracle; portable C11; links with `cc`/`$CC`. |
| LLVM | `--backend llvm` | Real LLVM IR; requires `clang`/`llc` on `PATH`. |
| TCC | `--backend tcc` | Uses C11 output; fast edit/compile cycles. |
| Auto | `--backend auto` | Benchmarks available backends and caches the fastest in `.loi/backend-cache`. |

Both backends share one front end, so diagnostics and semantics are identical
across them.

## Examples

```sh
# Check and run a single file
./target/debug/loi check examples/effects.loi
./target/debug/loi build examples/effects.loi -o effects --release
./effects

# Generate C for inspection
./target/debug/loi gen examples/flow_syntax.loi -o out.c --emit-h out.h

# LSP info
./target/debug/loi lsp-info examples/flow_syntax.loi --line 5 --column 3 --kind hover
```

### Effects

```loi
open pure flow pure_add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

open flow main
    => i32
{
    => pure_add(1, 2)
}
```

`pure` flows cannot call `io`/`alloc` flows; `io flow` and `alloc flow` force
impurity.

## Command-line interface

```text
loi <lex|parse|fmt|check> FILE
loi complete FILE --line N --column N
loi gen FILE [-o out.c] [--emit-h header.h] [--emit-ir ir] [--source-map map.json]
loi build FILE... [-o out] [--backend c|llvm|tcc|auto] [--emit exe|obj|lib] [--debug|--release]
loi clean FILE [-o out]
loi init NAME
loi make
```

`--lib-dir` is accepted as a legacy alias of `--stdlib-dir`.

`loi init NAME` creates a deterministic project (`src/main.loi`, `build.loi`,
`.gitignore`, `output/`). From that directory, `loi make` compiles the declared
targets into `output/` and caches one manifest per target under
`output/.loi-build/`.

Every mode accepts `--error-format human|short|json` and `--color auto|always|never`.

## Language at a glance

- `shape` declares data; `flow` declares functions. Bodies use braces, data uses
  brackets, movement uses arrows.
- Slices are `[T]`, strings are `[u8]`, and indexing is bounds-checked.
- `protect` is a growable bump arena. `--arena-size` sets the initial chunk.
- Signed integer arithmetic traps on overflow in debug; unsigned arithmetic wraps
  at its declared width. Release builds omit checked-integer helpers.
- Operands, arguments and assignment are evaluated strictly left to right;
  `and` and `or` short-circuit.
- `read_file`, `write_file`, `read_stdin` and `read_line` cover whole-file and
  stdin I/O. `print_int`, `print_float` and `printf` print without building
  strings by hand.
- `loi fmt` preserves `//` comments and is idempotent.
- Foreign C is available through `opaque` handles, `cstr`, `extern flow` and
  vendored shims.
- Every file is a module: `import os` exposes `os::env`, `open import os`
  brings names in unqualified.

Start with [`SINTAXE.md`](SINTAXE.md) for the canonical surface and
[`examples/flow_syntax.loi`](examples/flow_syntax.loi) for a complete tour.

## Project workflow

```sh
./target/debug/loi init myapp
cd myapp
# edit src/main.loi and build.loi
../target/debug/loi make          # incremental, cached
../target/debug/loi make          # up to date
../target/debug/loi clean src/main.loi -o output/myapp
```

`loi make` caches the compiled runner in `.loi/make-runner` keyed by source and
dependency hashes.

## Binding generation

C headers are converted to Loi modules with the binding generator:

```sh
python3 tools/bindgen/bindgen.py input.h -o output.loi
```

See `tools/bindgen/` for options and examples.

### Current limitations
- Callbacks are supported only for top-level function parameters whose
  signature can be mapped to Loi types; function pointers embedded in
  structs (e.g. Sokol's `sapp_desc`) still require manual shims.
- Variadic functions, complex macros, `static inline` and bitfields are
  skipped and listed in the skipped report.
- Large platform headers (Emscripten) need manual include paths and
  defines; the output is not curated.

## Repository layout

| Path | Contents |
|---|---|
| `src/` | Compiler binaries (`loi`, `loi-lsp`), lexer, parser, checker, C and LLVM backends |
| `tests/` | Lexer, parser, checker, codegen, CLI and differential backend tests |
| `stdlib/` | Modular library and the `loi make` runner |
| `examples/` | Reference programs and feature tours |
| `vendor/` | Generated Loi bindings for SDL2 and raylib |
| `tools/` | Binding generator and CI gate |
| `website/` | Static site, documentation and playground |
| `development/` | Spec, progress, decisions, audits and contracts |

## Documentation

The `loi-lsp` server supports diagnostics, completion, hover, definition,
references, rename, symbols, semantic tokens, inlay hints, folding ranges,
code actions and `textDocument/formatting`.


- [`SINTAXE.md`](SINTAXE.md) — canonical syntax reference.
- [`development/LOI_SPEC.md`](development/LOI_SPEC.md) — language design and
  rationale.
- [`development/PROGRESS.md`](development/PROGRESS.md) — compiler state and
  limitations.
- [`development/ROADMAP.md`](development/ROADMAP.md) — active fronts and plan.
- [`website/docs.html`](website/docs.html) — public documentation.

## Testing

The reproducible gate used by CI is:

```sh
./tools/ci.sh
```

Individual steps can be selected, for example `./tools/ci.sh tests`. The
underlying commands are also available directly:

```sh
cargo fmt --check
cargo clippy --all-targets -- -D warnings
cargo test --all-targets
```

Compile-and-run tests are skipped when `cc` is unavailable.

## License

Dual-licensed under MIT or Apache-2.0. See `LICENSE-MIT` and `LICENSE-APACHE`.
