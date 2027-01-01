<p align="center">
  <picture>
    <source media="(prefers-color-scheme: dark)" srcset="website/assets/logo-dark.svg">
    <img src="website/assets/logo-light.svg" alt="Loi logo" width="88" height="88">
  </picture>
</p>

<h1 align="center">Loi</h1>

<p align="center">
  <strong>A compiled systems language with single ownership, explicit directions,<br>
  and lexical memory regions.</strong>
</p>

<p align="center">
  <a href="https://github.com/satoshi404/loi/actions/workflows/ci.yml"><img alt="CI" src="https://github.com/satoshi404/loi/actions/workflows/ci.yml/badge.svg"></a>
  <img alt="Rust 1.88+" src="https://img.shields.io/badge/Rust-1.88%2B-orange?logo=rust">
  <img alt="Edition 2024" src="https://img.shields.io/badge/edition-2024-lightgrey">
  <img alt="Backends: C11, LLVM, TCC" src="https://img.shields.io/badge/backends-C11%20%2B%20LLVM%20%2B%20TCC-informational">
  <img alt="License: MIT OR Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue">
</p>

<p align="center">
  <a href="#why-loi">Why Loi</a> &middot; <a href="#quick-start">Quick start</a> &middot;
  <a href="#language-tour">Language tour</a> &middot; <a href="SINTAXE.md">Syntax</a> &middot;
  <a href="website/docs.html">Docs</a> &middot; <a href="examples/">Examples</a> &middot;
  <a href="#performance">Performance</a>
</p>

---

Loi is a small systems language: a program is a set of `shape`s (data) and `flow`s
(functions), memory lives in `protect` regions, and ownership shows up in the
signature. The compiler is written in Rust and emits C11 by default or LLVM IR on
request.

**Contents:** [Why Loi](#why-loi) · [Quick start](#quick-start) ·
[How it compiles](#how-it-compiles) · [Language tour](#language-tour) ·
[Showcase](#showcase) · [Backends](#backends) · [Performance](#performance) ·
[Tooling](#tooling) · [Status](#status-and-open-work) ·
[Contributing](#contributing-and-license)

## Why Loi

### One owner per value

A value has exactly one live name. `give` transfers it and kills the source;
`clone` makes an explicit, deep copy. Using a moved value is a compile error, not a
runtime surprise. This program prints `7`.

```loi
shape Point { x: i32, y: i32 }

open flow main
    => i32
{
    a <- Point { x: 3, y: 4 }
    b <- give(a)      // a is dead from here on
    c <- clone(b)     // c is an independent copy
    print_int(b.x + c.y)
    => 0
}
```

### Directions in the signature

Every parameter says how it is used: `<-` reads, `->` initializes, `<->` reads and
writes, `=>` returns. The call site repeats the direction, so mutation is visible
where it happens. This program prints `40`, then `1`.

```loi
open flow area
    <- width: i32
    <- height: i32
    -> out: i32
    <-> calls: i32
{
    calls += 1
    out = width * height
}

open flow main
    => i32
{
    mut a: i32
    mut n: i32 <- 0
    area(10, 4, -> a, <-> n)
    print_int(a)
    print("\n")
    print_int(n)
    print("\n")
    => 0
}
```

### Lexical regions instead of a garbage collector

`protect { ... }` owns everything allocated inside it and releases the arena at the
closing brace; only plain scalars come out. `--arena-size` sets the first chunk
(64 MiB by default) and the arena grows from there. This program prints `9`.

```loi
shape Vec2 { x: f64, y: f64 }

open flow main
    => i32
{
    mut sum: f64 <- 0
    protect {
        mut points: [Vec2]
        alloc(-> points, Vec2, 3)
        for i in 0..3 {
            points[i] = Vec2 { x: i as f64, y: 2 * i as f64 }
            sum += points[i].x + points[i].y
        }
    }
    print_float(sum)
    print("\n")
    => 0
}
```

## Quick start

Rust 1.88 or newer plus a C compiler (`cc`) is enough; `clang` adds the LLVM backend
and `tcc` adds the TCC backend. `loi check` and `loi build` print nothing on success.

```text
$ git clone https://github.com/satoshi404/loi && cd loi
$ cargo build                                  # builds loi (with `loi lsp`) and loi-lsp
$ ./target/debug/loi --version
loi 2.1.0
$ ./target/debug/loi check examples/contracts.loi
$ ./target/debug/loi build examples/contracts.loi -o contracts
$ ./contracts
contracts ok
$ ./target/debug/loi gen examples/contracts.loi -o contracts.c --emit-h contracts.h
```

`loi init NAME` scaffolds `src/`, `build.loi`, `loi.zon`, `loi.lock`, `output/`,
and `loi make` builds the project described by `build.loi`. See [Package Manager](#package-manager).

## How it compiles

```mermaid
flowchart LR
  A[".loi sources"] --> B["lexer"]
  B --> C["parser"]
  C --> D["checker<br/>types · ownership · regions"]
  D --> E["code generator"]
  E --> F["C11 source"]
  E --> G["LLVM IR"]
  F --> H["cc: gcc · clang · tcc"]
  G --> I["clang -x ir"]
```

| Stage | Source | Role |
|---|---|---|
| Lexer | `src/lexer.rs` | Tokens, comments, literals |
| Parser | `src/parser/mod.rs` | AST; `quote`/`splice` expansion runs before checking |
| Checker | `src/checker/mod.rs` | Types, ownership, regions, warnings; warnings in `src/lint.rs` |
| C backend | `src/codegen/mod.rs` | Reference backend; portable C11 |
| LLVM backend | `src/llvm/mod.rs` | LLVM IR, compiled by `clang` |
| Draft IR/ASM | `src/ir.rs`, `src/asm.rs` | Textual IR and x86-64 assembly drafts; `--emit-asm` is disabled |

Both backends share one front end, so diagnostics and semantics are identical.

## Language tour

#### Shapes, marks and choices

```loi
mark Suit { Clubs, Diamonds, Hearts, Spades }
choice Token { Number: i32, Symbol: Suit }
shape Card { suit: Suit, value: i32 = 1 }

open flow main
    => i32
{
    c <- Card { suit: Suit.Hearts }
    t <- Token.Number(7)
    if c.suit == Suit.Hearts and t is Token.Number {
        print_int(t.Number)
        print("\n")
    }
    => 0
}
```

A `choice` payload may be a scalar, a `mark`, a `callback`, a slice, a fixed
array or a shape of those; nested choices, `cstr` and opaque handles are
rejected, and reading the wrong payload traps at runtime. Rules:
[§3](SINTAXE.md#3-declared-data-types).

#### Borrowed views

```loi
open flow head
    <- data: [u8]
    => [u8]
{
    => view(data, 0, 2)
}

open flow main
    => i32
{
    protect {
        text <- clone("loi")
        two <- head(text)
        print(two)
        print("\n")
    }
    => 0
}
```

A `<-` parameter is a lexical read view of the caller's value, and a slice view of
that storage may be returned. See [§11](SINTAXE.md#11-ownership).

#### Compile-time code

```loi
comptime flow double
    <- x: i32
    => i32
{
    => x * 2
}

LIMIT: i32 <- comptime double(21)

open flow main
    => i32
{
    print_int(LIMIT)
    => 0
}
```

`comptime flow` is a pure flow the compiler evaluates. Inside it, `quote { ... }`
builds a `Code` value that `splice` inserts as statements; the expanded program is
what the checker and both backends see. See [§5.5](SINTAXE.md#55-comptime) and
[`examples/code_as_value.loi`](examples/code_as_value.loi).

#### Effects

```loi
open pure flow double
    <- x: i32
    => i32
{
    => x * 2
}

open io flow report
    <- value: i32
{
    print_int(value)
    print("\n")
}

open flow main
    => i32
{
    report(double(21))
    => 0
}
```

A `pure flow` may not allocate and may not call an `io` or `alloc` flow; the checker
enforces both.

Every file is a module: `import os` exposes `os::env`, `open import os` brings names
in unqualified, and `--stdlib-dir DIR` adds an import root (`--lib-dir` is the legacy
alias). `stdlib/` is ordinary Loi source.

## Showcase

| Program | What it shows | Run |
|---|---|---|
| [`flow_syntax.loi`](examples/flow_syntax.loi) | Reference program: 256 particles, structs, loops, `give`, a `protect` arena stepped 3600 times. `particles.loi` is a byte-identical historical mirror. | `loi build examples/flow_syntax.loi -o flow && ./flow` |
| [`tictactoe.loi`](examples/tictactoe.loi) | Deterministic self-play with marks, choices and slices; prints the board after every move. | `loi build examples/tictactoe.loi -o ttt && ./ttt` |
| [`contracts.loi`](examples/contracts.loi) | Ownership end to end: `view`, `give`, `clone`, plus the goldens that reject the wrong order. | `loi build examples/contracts.loi -o contracts && ./contracts` |

Browser demos ship as WebAssembly builds: [`website/web/sound_synth.html`](website/web/sound_synth.html),
[`website/web/audio_visualizer.html`](website/web/audio_visualizer.html),
[`website/web/raylib_web.html`](website/web/raylib_web.html) and the
[`website/playground.html`](website/playground.html) scratchpad.

## Backends

| `--backend` | Output | Notes |
|---|---|---|
| `c` (default) | C11 | Reference backend, active evolution path and semantic oracle; compiled with `$CC` or `cc`. |
| `llvm` | LLVM IR | Compiled by `clang` (or `$CC`) with `-x ir`. LLVM parity advances in explicit phases; existing tests stay green. Multi-file builds work for executables but reject `--emit-c`, `--emit-h`, `--emit-ir`, `--emit-llvm-ir`, `--arena-size`, `--source-map` and `--auto-c-source`. |
| `tcc` | C11 | Compiles the C11 output with `tcc`; falls back to the C path with a warning when `tcc` is missing. |
| `auto` | — | Times the available backends, picks the fastest and caches the choice per source, profile and toolchain in `.loi/backend-cache`. |

C11 remains the semantic oracle while LLVM parity advances in explicit phases.
`--emit-asm` is disabled: the x86-64 assembly backend is an unfinished draft
and the CLI rejects the flag.

## Performance

Six benchmarks, minimum of 9 runs per executable, from
[`benchmark/results.json`](benchmark/results.json) (recorded 2026-11-25). Machine:
aarch64, Cortex-A55 + Cortex-A75, 8 CPUs, pinned to CPU 6. Loi ran as
`loi 0.2.0 --release --arena-size 16777216`; C as gcc 15.2.0-16ubuntu1 with
`-std=c11 -O2`.

| Benchmark | Loi (s) | C (s) | Loi / C |
|---|---:|---:|---:|
| hash | 0.6125 | 0.6119 | 1.001 |
| crc32 | 0.8160 | 0.7366 | 1.108 |
| sort | 0.2516 | 0.1798 | 1.399 |
| int_map | 0.0730 | 0.0617 | 1.184 |
| str_map | 0.0313 | 0.0371 | **0.842** |
| random | 0.5030 | 0.4953 | 1.016 |

The figures come from `loi 0.2.0` while the current compiler reports `loi 2.1.0`:
treat them as the last recorded run, not a property of today's build. Lower is
better; `str_map` is the one benchmark where Loi wins.

## Tooling

- `loi lsp` (and the standalone `loi-lsp`) — diagnostics, completion, hover,
  definition, references, rename, symbols, semantic tokens, inlay hints, folding
  ranges, code actions, formatting.
- `loi fmt` — canonical formatting that keeps `//` comments and is idempotent.
- `loi check` — types, ownership, regions and warnings from `src/lint.rs`; there is
  no separate `loi lint` command.
- `loi gen` — C source, headers, IR and source maps for inspection.
- Editors in [`editors/`](editors/): VS Code (`vscode-loi`), Neovim (`nvim/loi.lua`),
  Emacs (`emacs-loi.el`).
- Bindings: `python3 tools/bindgen/bindgen.py --header in.h --output out.loi`;
  generated bindings live in `vendor/`. Each package's `bindings.json` supplies
  include dirs, defines, link inputs and ABI checks, so programs import the module
  and build without manual flags. `loi bind generate [PKG...]` regenerates from
  that metadata deterministically and `loi bind generate --check` verifies the
  tracked files in CI.

## Status and open work

Loi runs the programs in `examples/` and its own standard library, and is still under
active development. Current version: `2.1.0`.

- **Backends.** C11 is the reference backend and the semantic oracle. LLVM
  parity advances in explicit phases; async/await, payload-free and payload
  choice variants, generic choices, callbacks with slices, user variadics and
  first-class fixed arrays are implemented in both backends. The draft x86-64
  assembly backend is disabled (`--emit-asm`).
- **Generic choices.** Parser, monomorphizer, checker and both C11 and LLVM
  codegen accept `choice Name<T>`, payload-free and payload variants and
  explicit `Name<T>.Variant` references.
- **Choice payloads.** Payloads may be scalars, marks, callbacks, slices, fixed
  arrays and shapes of those (including shapes containing them); nested choices,
  `cstr` and opaque handles are rejected.
- **FFI and stdlib.** The standard library uses `extern flow` to call libc.
  `stdlib/ffi_wrap.c` is the single remaining manual C wrapper; modules that need
  it require `--c-source stdlib/ffi_wrap.c`. Some `examples/` that use vendor
  libraries (`raylib`, `sdl2`, `sokol`) or the wrapper still fail without that
  file or flag.
- **Build model.** FASE 7 and FASE 8 completed the declarative build model
  (`build::model`, `build::runner`, `build::graph`, `build::cache`, `build::exec`,
  `build::config`); `loi make` uses it and the legacy `BuildPlan` stays supported.
- **Threads and concurrency.** `stdlib/concurrency.loi` provides threads and
  mutexes over `ffi_wrap.c`; language-level async/await is implemented in both
  C11 and LLVM.
- **Fixed-size arrays and slices.** Fixed arrays and slices are first-class in
  both backends, including callback signatures with slices and shape slice
  elements with array or callback fields.
- **Feedbacks and known defects.** The Fase 0 baseline records 23 failing test
  suites and `cargo fmt --check` failing in `src/imports.rs`. These are
  pre-existing and are tracked for the reconstruction work.

## Contributing and license

Read [`AGENTS.md`](AGENTS.md), [`SINTAXE.md`](SINTAXE.md) and
[`development/DECISIONS.md`](development/DECISIONS.md) first. The canonical
spelling of every construct is in the syntax reference.

```sh
./tools/ci.sh                 # full gate used by CI (LOI_REQUIRE_MSRV=1)
./tools/ci.sh tests           # a single step
cargo test --all-targets      # the same tests directly
```

Longer documents: [`SINTAXE.md`](SINTAXE.md) for the surface,
[`website/docs.html`](website/docs.html) for the public docs and
[`development/DECISIONS.md`](development/DECISIONS.md) for why the language is shaped
this way.

## Package Manager

The built-in package manager handles local, Git and URL dependencies. `loi.zon` and
`loi.lock` are the manifest and lockfile (TOML format). Commands:

```text
loi init NAME                    # create project with manifest + lockfile
loi add <name> --path ../lib     # add local dependency
loi add <name> --git URL --branch main  # add git dependency
loi fetch                        # resolve all deps, write loi.lock
loi tree                         # print dependency graph
loi update [PKG...]              # refresh lockfile (all if no names)
loi remove <name>                # drop dep from manifest, lockfile, cache
loi clean --packages             # remove .loi/packages cache
loi make                         # builds with package roots in import paths
```

Manifest example:
```toml
name = "myapp"
version = "2.1.0"

[dependencies.mylib]
path = "../mylib"

[dependencies.glib]
git = "https://github.com/user/glib"
branch = "main"
```

The package manager feeds resolved library roots (`<root>`, `<root>/src`, `<root>/lib`)
into the existing import resolver. `build::package` provides a native Loi API for
explicit package linking in `build.loi`.

---

Dual-licensed under MIT or Apache-2.0, at your option. See [`LICENSE-MIT`](LICENSE-MIT)
and [`LICENSE-APACHE`](LICENSE-APACHE).
