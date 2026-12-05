<p align="center">
  <img src="website/assets/logo.svg" alt="Loi logo" width="96" height="96">
</p>

<h1 align="center">Loi</h1>

<p align="center">
  <strong>A compiled systems language with single ownership, explicit directions,\n  and lexical memory regions.</strong>
</p>

<p align="center">
  <a href="https://www.rust-lang.org/"><img alt="Rust 1.88+" src="https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust"></a>
  <a href="LICENSE-MIT"><img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue"></a>
  <img alt="Backends: C11 + LLVM" src="https://img.shields.io/badge/backends-C11%20%2B%20LLVM%20%2B%20TCC-informational">
  <img alt="Edition 2024" src="https://img.shields.io/badge/edition-2024-lightgrey">
</p>

<p align="center">
  <a href="SINTAXE.md">Syntax</a> &middot;
  <a href="development/LOI_SPEC.md">Spec</a> &middot;
  <a href="website/docs.html">Documentation</a> &middot;
  <a href="examples/flow_syntax.loi">Examples</a>
</p>

---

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

- **C11** is the default backend, the reference oracle and the compatibility
  path. It emits portable C11 and links with `cc` (or `$CC`).
- **LLVM** is the preferred backend for new programs and is selected with
  `--backend llvm`. It emits real LLVM IR and reuses the same checker and
  ownership model. Requires `clang`/`llc` on `PATH` (or `$CC`).
- **TCC** is available with `--backend tcc` when `tcc` is installed. It uses
  the same C11 output and is useful for fast edit/compile cycles.
- **Auto** (`--backend auto`) benchmarks the available backends on the current
  program and caches the fastest choice in `.loi/backend-cache`.

Both backends share one front end, so diagnostics and semantics are identical
across them.

## Performance

Release builds (`--release`) omit checked-integer overflow helpers in both the
C and LLVM backends and avoid evaluation-order snapshots for pure calls, letting
the host compiler optimize hot code. Run `tools/bench.sh` to compare backends
on `fib`, `sum` and other programs.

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
- Signed integer arithmetic traps on overflow; unsigned arithmetic wraps at its
  declared width.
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

MIT OR Apache-2.0.