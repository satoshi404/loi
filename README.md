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
signature. The compiler is Rust with no third-party dependencies and emits C11 by
default or LLVM IR on request.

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
$ ./target/debug/loi build examples/contracts.loi --backend llvm -o contracts-llvm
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
| Parser | `src/parser.rs` | AST; `quote`/`splice` expansion runs before checking |
| Checker | `src/checker.rs`, `src/lint.rs` | Types, ownership, regions, warnings |
| C backend | `src/codegen.rs` | Reference backend; portable C11 |
| LLVM backend | `src/llvm.rs` | LLVM IR, compiled by `clang` |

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

A `choice` payload must be a scalar, a `mark` or a slice-free shape; slices are
rejected because the C union would not be safe, and reading the wrong payload traps
at runtime. Rules: [§3](SINTAXE.md#3-declared-data-types).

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
enforces both:

```text
$ loi check bad.loi
error: pure flow cannot allocate
 --> bad.loi:4:5
  |
4 |     alloc(-> v, i32, 2)
  |     ^^^^^^^^^^^^^^^^^^^ here
  = note: while checking function 'allocs'
```

Every file is a module: `import os` exposes `os::env`, `open import os` brings names
in unqualified, and `--stdlib-dir DIR` adds an import root (`--lib-dir` is the legacy
alias). `stdlib/` is ordinary Loi source.

## Showcase

| Program | What it shows | Run |
|---|---|---|
| [`flow_syntax.loi`](examples/flow_syntax.loi) | Reference program: 256 particles, structs, loops, `give`, a `protect` arena stepped 3600 times. `particles.loi` is a byte-identical historical mirror. | `loi build examples/flow_syntax.loi -o flow && ./flow` |
| [`tictactoe.loi`](examples/tictactoe.loi) | Deterministic self-play with marks, choices and slices; prints the board after every move. | `loi build examples/tictactoe.loi -o ttt && ./ttt` |
| [`sound_synth.loi`](examples/sound_synth.loi) | Four waveforms synthesized sample by sample, drawn and played through raylib and `sound_shim.c`; its header carries the full build command. | see the file header |
| [`contracts.loi`](examples/contracts.loi) | Ownership end to end: `view`, `give`, `clone`, plus the goldens that reject the wrong order. | `loi build examples/contracts.loi -o contracts && ./contracts` |

Browser demos ship as WebAssembly builds: [`website/web/sound_synth.html`](website/web/sound_synth.html),
[`website/web/audio_visualizer.html`](website/web/audio_visualizer.html),
[`website/web/raylib_web.html`](website/web/raylib_web.html) and the
[`website/playground.html`](website/playground.html) scratchpad.

<!-- TODO(docs): record docs/assets/tictactoe.gif and docs/assets/sound_synth.gif
     from a real session, then embed them here with <img width="640">. -->

## Backends

| `--backend` | Output | Notes |
|---|---|---|
| `c` (default) | C11 | Reference backend and regression oracle; compiled with `$CC` or `cc`. |
| `llvm` | LLVM IR | Compiled by `clang` (or `$CC`) with `-x ir`. Multi-file builds work for executables but reject `--emit-c`, `--emit-h`, `--emit-ir`, `--emit-llvm-ir`, `--arena-size`, `--source-map` and `--auto-c-source`. |
| `tcc` | C11 | Compiles the C11 output with `tcc`; falls back to the C path with a warning when `tcc` is missing. |
| `auto` | — | Times the available backends, picks the fastest and caches the choice per source, profile and toolchain in `.loi/backend-cache`. |

`--emit-asm` is disabled: the x86-64 assembly backend is an unfinished draft and the
CLI rejects the flag.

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
- `loi check` — types, ownership, regions and the warnings from `src/lint.rs`; there is
  no separate `loi lint` command.
- `loi gen` — C source, headers, IR and source maps for inspection.
- Editors in [`editors/`](editors/): VS Code (`vscode-loi`), Neovim (`nvim/loi.lua`),
  Emacs (`emacs-loi.el`).
- Bindings: `python3 tools/bindgen/bindgen.py --header in.h --output out.loi
  [--shim out.c]`; generated bindings live in `vendor/`. Each package's
  `bindings.json` supplies include dirs, defines, shims and link inputs
  (including explicit `.a` static archives), so programs import the module and
  build without manual `--c-source`/`--cc-flag` flags. `loi bind generate
  [PKG...]` regenerates from that metadata deterministically and `loi bind
  generate --check` verifies the tracked files in CI.

## Status and open work

Loi runs the programs in `examples/` and its own standard library, and is still under
active development. Verified gaps:

- **Pointers.** `ptr<T>` with `addr_of`, `deref`, `ptr_offset`, `ptr_is_null` and
  `ptr_null` are available in both backends. The `low` keyword (alias for `unsafe`)
  gates raw operations, as in Flow. Threads and async are still absent.
- **`loi init` + `loi make` works** (including on Windows, via the platform-aware
  `process_shim.c`).
- **`pure` classifies I/O and allocation intrinsics**: a `pure flow` that calls
  `print`, `read_file`, `alloc`, etc. is rejected.
- **LLVM gaps.** Multi-file executables work, but the flags listed under
  [Backends](#backends) are rejected and `--emit-asm` is disabled.
- **C shims.** `os`, `net`, `process` and stdio-backed modules still need their
  `*_shim.c` on the C backend; LLVM implements more of them directly. Removal is
  tracked in `development/MASTER_PLAN.md` (section 7).
- **No generic `choice`**, and choice payloads cannot hold slices.
- **Benchmarks live in a single directory**, `benchmark/` (six workloads plus
  `results.json` and `run.py`).

## Contributing and license

Read [`development/AGENTS.md`](development/AGENTS.md) and [`SINTAXE.md`](SINTAXE.md)
first: the canonical spelling of every construct is in the syntax reference.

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
version = "0.1.0"

[dependencies.mylib]
path = "../mylib"

[dependencies.glib]
git = "https://github.com/user/glib"
branch = "main"
```

The package manager feeds resolved library roots (`<root>`, `<root>/src`, `<root>/lib`)
into the existing import resolver. `build::package` provides a native Loi API for
explicit package linking in `build.loi`. See [`development/PACKAGE_MANAGER.md`](development/PACKAGE_MANAGER.md).

---

Dual-licensed under MIT or Apache-2.0, at your option. See [`LICENSE-MIT`](LICENSE-MIT)
and [`LICENSE-APACHE`](LICENSE-APACHE).
