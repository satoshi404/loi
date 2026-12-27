//! Detailed help topics for the Loi command-line interface.
//!
//! `loi --help` and `loi help` print the general `USAGE` block in `main.rs`.
//! Adding a topic prints one short entry from here instead, so the two views
//! cannot drift: the general view lists the surface, this module explains it.

/// Return the detailed help for a command or option, or `None` when unknown.
pub fn help_for_option(topic: &str) -> Option<&'static str> {
    match topic {
        // Commands
        "lex" => Some(LEX),
        "parse" => Some(PARSE),
        "fmt" => Some(FMT),
        "check" => Some(CHECK),
        "complete" => Some(COMPLETE),
        "lsp-info" => Some(LSP_INFO),
        "lsp" => Some(LSP),
        "semantic-info" => Some(SEMANTIC_INFO),
        "gen" => Some(GEN),
        "build" => Some(BUILD),
        "bind" => Some(BIND),
        "clean" => Some(CLEAN),
        "init" => Some(INIT),
        "make" => Some(MAKE),

        // General options
        "help" | "-h" | "--help" => Some(HELP),
        "--version" | "-V" => Some(VERSION),
        "--stdlib-dir" | "--lib-dir" => Some(STDLIB_DIR),
        "--error-format" => Some(ERROR_FORMAT),
        "--color" => Some(COLOR),

        // Editor positions and results
        "--line" => Some(LINE),
        "--column" => Some(COLUMN),
        "--kind" => Some(KIND),
        "--uri" => Some(URI),
        "--buffer" => Some(BUFFER),
        "--new-name" => Some(NEW_NAME),

        // Generate and build
        "-o" | "--output" => Some(OUTPUT),
        "--emit" => Some(EMIT),
        "--emit-c" => Some(EMIT_C),
        "--emit-h" => Some(EMIT_H),
        "--source-map" => Some(SOURCE_MAP),
        "--emit-ir" => Some(EMIT_IR),
        "--emit-llvm-ir" => Some(EMIT_LLVM_IR),
        "--backend" => Some(BACKEND),
        "-g" | "--debug" => Some(DEBUG),
        "--release" => Some(RELEASE),
        "--rebuild" => Some(REBUILD),
        "--arena-size" => Some(ARENA_SIZE),
        "--cc-flag" => Some(CC_FLAG),
        "--obj-dir" => Some(OBJ_DIR),
        "--c-source" => Some(C_SOURCE),
        "--auto-c-source" => Some(AUTO_C_SOURCE),
        "--feature" => Some(FEATURE),
        "--no-default-features" => Some(NO_DEFAULT_FEATURES),
        "--timings" => Some(TIMINGS),
        "--explain" => Some(EXPLAIN),
        "--graph" => Some(GRAPH),
        "--why" => Some(WHY),
        "--jobs" | "-j" => Some(JOBS),
        "--unity" => Some(UNITY),
        _ => None,
    }
}

const HELP: &str = r#"loi help [TOPIC] — Show general or detailed help

USAGE:
    loi --help
    loi help
    loi --help TOPIC
    loi help TOPIC

About:
    Without a topic, print the general help grouped by task. With a topic,
    print details for one command or option. Unknown topics exit with code 2.

Example:
    loi --help            # general help
    loi help --backend    # details for --backend
"#;

const VERSION: &str = r#"loi --version — Print the compiler version

USAGE:
    loi --version
    loi -V

About:
    Print the current compiler version and exit.

Example:
    loi --version
"#;

const LEX: &str = r#"loi lex FILE — Print the token stream

USAGE:
    loi lex FILE

About:
    Tokenize FILE and print one line per token with its 1-based line and
    column. Newline tokens are reported as `newline`.

Example:
    loi lex examples/flow_syntax.loi
"#;

const PARSE: &str = r#"loi parse FILE — Print the parsed AST

USAGE:
    loi parse FILE

About:
    Tokenize and parse FILE, then print the syntax tree. This stage does not
    check types; use `loi check` for semantic diagnostics.

Example:
    loi parse examples/flow_syntax.loi
"#;

const FMT: &str = r#"loi fmt FILE — Print canonical Loi source

USAGE:
    loi fmt FILE

About:
    Parse FILE and print the canonical formatting, including comments. The
    source file is not modified; redirect stdout to rewrite it.

Example:
    loi fmt main.loi > main.formatted.loi
"#;

const CHECK: &str = r#"loi check FILE — Check a program without building

USAGE:
    loi check FILE [--stdlib-dir DIR]...

About:
    Parse, resolve imports, check types, ownership and regions, and report
    diagnostics. `check` has no backend flag: both backends are validated by
    building and comparing their output.

Example:
    loi check main.loi --stdlib-dir stdlib
"#;

const LSP: &str = r#"loi lsp — Serve an editor over the Language Server Protocol

USAGE:
    loi lsp [--stdio]
    loi lsp --probe

About:
    Start the Loi language server on stdin and stdout. The launcher compiles
    the embedded Loi server into a cache directory on first use and reuses it
    until the embedded sources change. `--probe` prints `loi lsp 3.17` and
    exits, so an editor can check that the compiler provides the server.

Example:
    loi lsp --probe
"#;

const COMPLETE: &str = r#"loi complete FILE — Print completion candidates

USAGE:
    loi complete FILE --line N --column N

About:
    Return completion candidates as JSON for the 1-based cursor position.
    Intended for editor integrations.

Example:
    loi complete main.loi --line 10 --column 5
"#;

const LSP_INFO: &str = r#"loi lsp-info FILE — Print a ready-to-use LSP result

USAGE:
    loi lsp-info FILE --kind KIND --line N --column N [--uri URI]

About:
    Resolve one LSP request from a saved file. KINDS: hover, definition,
    signature, references, prepareRename, rename (with --new-name),
    documentSymbol, semanticTokens, inlayHint, foldingRange.

Example:
    loi lsp-info main.loi --kind hover --line 10 --column 5
"#;

const SEMANTIC_INFO: &str = r#"loi semantic-info FILE — Editor info for unsaved buffers

USAGE:
    loi semantic-info FILE --kind KIND [--line N --column N]
                           [--buffer FILE] [--uri URI]

About:
    Like `lsp-info`, but checks the buffer text from --buffer when supplied,
    so editors can query unsaved changes.

Example:
    loi semantic-info main.loi --kind hover --line 10 --column 5 --buffer /tmp/buf.loi
"#;

const GEN: &str = r#"loi gen FILE — Emit C or IR without linking

USAGE:
    loi gen FILE [-o out.c] [--emit-h header.h] [--emit-ir ir]
                 [--emit-llvm-ir ir] [--source-map map.json]

About:
    Check FILE and write generated artifacts. `-o` writes the C file to disk.
    `--emit-llvm-ir` writes LLVM IR; `--emit-ir` writes the draft IR.

Example:
    loi gen main.loi -o main.c --emit-h main.h
"#;

const BUILD: &str = r#"loi build FILE... — Compile and link

USAGE:
    loi build FILE... [-o out] [--emit exe|obj|lib] [--backend c|llvm]
                      [--debug|--release] [--rebuild] [--emit-c FILE]
                      [--emit-h FILE] [--source-map FILE] [--arena-size BYTES]
                      [--cc-flag FLAG]... [--c-source FILE]...
                      [--auto-c-source] [--obj-dir DIR]
                      [--explain] [--graph] [--why MODULE]

About:
    Build an executable (default), object or static library. C11 is the
    default, reference backend; `--backend llvm` is opt-in and supports
    single-file executables.

Example:
    loi build main.loi -o main
    loi build main.loi --backend llvm -o main-llvm
"#;

const BIND: &str = r#"loi bind — Manage package C bindings

USAGE:
    loi bind generate [PKG...] [--check]
    loi bind verify [--strict]
    loi bind list [PKG...]

About:
    Each package that wraps a C library ships a bindings.json next to its
    .loi module. `generate` reads that metadata and regenerates the tracked
    .loi, C shim and skipped.txt with tools/bindgen/bindgen.py. The build
    itself discovers the metadata from imports, so programs need no
    --c-source or --cc-flag.

    With no PKG, every bindings.json under the current directory is used. A
    PKG may be a package directory, a .loi module or a name under vendor/.

    `--check` regenerates into sibling temporary files and fails when any
    tracked file differs; use it in CI. Generation is reproducible: the
    command line and absolute checkout paths are not embedded.

    `verify --strict` enforces the zero-shim policy: it fails if any
    `*_shim.c` file exists anywhere in the repository, or if any binding
    fails to regenerate reproducibly.

Example:
    loi bind generate raylib
    loi bind generate --check
    loi bind verify --strict
    loi bind list
"#;

const CLEAN: &str = r#"loi clean FILE — Remove a previous build

USAGE:
    loi clean FILE [-o out]

About:
    Remove the named output, its incremental stamp and retained generated C.
    It does not read or check the source and needs no --stdlib-dir.

Example:
    loi clean main.loi -o main
"#;

const INIT: &str = r#"loi init NAME — Create a project layout

USAGE:
    loi init NAME

About:
    Create NAME/src/main.loi, NAME/build.loi and NAME/output/. The name may
    contain letters, digits, '-' and '_', starting with a letter or '_'.

Example:
    loi init demo && cd demo && loi make
"#;

const MAKE: &str = r#"loi make — Build and run build.loi from the current directory

USAGE:
    loi make

About:
    Compile and run the local build.loi declarative build plan using the C11
    pipeline. `make` takes no input files.

Example:
    cd demo && loi make
"#;

const STDLIB_DIR: &str = r#"loi --stdlib-dir DIR — Add a logical-import root

USAGE:
    loi --stdlib-dir DIR
    loi --lib-dir DIR          (legacy alias)

About:
    Add DIR to the search path for logical imports such as `std::fmt`.
    Repeat the flag to add more roots; they are searched in order.
    A project-local stdlib/ is checked first, and the compiler's own
    stdlib/ is the final fallback, so toolchain packages work without
    copying them into the project.

Example:
    loi check main.loi --stdlib-dir vendor/stdlib
"#;

const ERROR_FORMAT: &str = r#"loi --error-format FORMAT — Choose the diagnostic format

USAGE:
    loi --error-format human
    loi --error-format short
    loi --error-format json

About:
    Select how diagnostics are rendered. `human` is the default, `short`
    prints one line per diagnostic, and `json` is structured for editors.

Example:
    loi check main.loi --error-format json
"#;

const COLOR: &str = r#"loi --color COLOR — Control diagnostic colors

USAGE:
    loi --color auto           (default)
    loi --color always
    loi --color never

About:
    `auto` enables ANSI colors only for a terminal, `always` forces them and
    `never` disables them. A non-empty NO_COLOR also opts out.

Example:
    loi check main.loi --color never > errors.txt
"#;

const LINE: &str = r#"loi --line N — 1-based line number

USAGE:
    loi --line N

About:
    Set the cursor line for `complete`, `lsp-info` and `semantic-info`.
    Editor LSP line 0 is line 1 on the CLI.

Example:
    loi lsp-info main.loi --kind hover --line 10 --column 5
"#;

const COLUMN: &str = r#"loi --column N — 1-based column number

USAGE:
    loi --column N

About:
    Set the cursor column for `complete`, `lsp-info` and `semantic-info`.
    Editor LSP character 0 is column 1 on the CLI.

Example:
    loi lsp-info main.loi --kind hover --line 10 --column 5
"#;

const KIND: &str = r#"loi --kind KIND — Select the editor info request

USAGE:
    loi --kind KIND

About:
    KINDS: completion, hover, definition, signature, references,
    prepareRename, rename, documentSymbol, semanticTokens, inlayHint,
    foldingRange. Only `lsp-info` and `semantic-info` accept this flag.

Example:
    loi lsp-info main.loi --kind definition --line 10 --column 5
"#;

const URI: &str = r#"loi --uri URI — Document URI for editor results

USAGE:
    loi --uri URI

About:
    Supply the `file://` URI echoed in LSP results, used by `lsp-info` and
    `semantic-info` to resolve definition locations.

Example:
    loi lsp-info main.loi --kind definition --uri file:///proj/main.loi --line 10 --column 5
"#;

const BUFFER: &str = r#"loi --buffer FILE — Unsaved buffer text

USAGE:
    loi --buffer FILE

About:
    Read the current, unsaved document text from FILE when answering a
    `semantic-info` request, so edits not yet on disk are visible.

Example:
    loi semantic-info main.loi --kind hover --buffer /tmp/edit.loi --line 10 --column 5
"#;

const NEW_NAME: &str = r#"loi --new-name NAME — Replacement text for rename

USAGE:
    loi --new-name NAME

About:
    Provide the new symbol name for `lsp-info --kind rename`. Required by
    that request and accepted nowhere else.

Example:
    loi lsp-info main.loi --kind rename --line 10 --column 5 --new-name renamed
"#;

const OUTPUT: &str = r#"loi -o, --output PATH — Output path

USAGE:
    loi gen FILE -o out.c
    loi build FILE -o out
    loi clean FILE -o out

About:
    Set the output path for `gen`, `build` and `clean`. Without it, `build`
    writes ./a.out, `--emit obj` writes <stem>.o and `--emit lib` writes
    lib<stem>.a.

Example:
    loi build main.loi -o main
"#;

const EMIT: &str = r#"loi --emit KIND — Choose the build artifact

USAGE:
    loi build FILE --emit exe
    loi build FILE --emit obj
    loi build FILE --emit lib

About:
    `exe` (default) builds an executable, `obj` an object file and `lib` a
    static archive. Build-only.

Example:
    loi build math.loi --emit lib -o libmath.a
"#;

const EMIT_C: &str = r#"loi --emit-c FILE — Keep the generated C

USAGE:
    loi build FILE --emit-c FILE

About:
    Write the intermediate C source instead of letting it be discarded.
    Build-only; useful for inspecting output or compiling it separately.

Example:
    loi build main.loi --emit-c main.c
"#;

const EMIT_H: &str = r#"loi --emit-h FILE — Keep the generated header

USAGE:
    loi gen FILE --emit-h FILE
    loi build FILE --emit-h FILE

About:
    Write the C header with type declarations and flow prototypes for the
    generated translation unit.

Example:
    loi build math.loi --emit-h math.h
"#;

const SOURCE_MAP: &str = r#"loi --source-map FILE — Write a JSON Lines source map

USAGE:
    loi gen FILE --source-map FILE
    loi build FILE --source-map FILE

About:
    Map positions in the Loi source to positions in the generated C, for
    debuggers and editor tooling. One JSON object per line.

Example:
    loi build main.loi --source-map map.jsonl
"#;

const EMIT_IR: &str = r#"loi --emit-ir FILE — Write the draft IR

USAGE:
    loi gen FILE --emit-ir FILE

About:
    Emit the experimental textual IR used by `--emit-ir`. It is a draft
    format and is not an input to the build pipeline. Gen-only.

Example:
    loi gen main.loi --emit-ir main.ir
"#;

const EMIT_LLVM_IR: &str = r#"loi --emit-llvm-ir FILE — Write LLVM IR

USAGE:
    loi gen FILE --emit-llvm-ir FILE

About:
    Emit real LLVM textual IR for the supported subset. Gen-only; the build
    equivalent is `--backend llvm`.

Example:
    loi gen main.loi --emit-llvm-ir main.ll
"#;

const BACKEND: &str = r#"loi --backend BACKEND — Select the compiler backend

USAGE:
    loi build FILE --backend c
    loi build FILE --backend llvm
    loi build FILE --backend tcc
    loi build FILE --backend wasm
    loi build FILE --backend auto

About:
    `c` is the reference, regression and compatibility backend.
    `llvm` is preferred for new programs, is opt-in and supports single-file
    executables only; `wasm` is an alias for `llvm` targeting wasm32-wasi.
    `tcc` uses Tiny C Compiler for fast debug builds.
    `auto` (default) picks `tcc` for debug, `llvm` for release, `c` otherwise.
    `loi check` has no backend flag.

Example:
    loi build main.loi --backend llvm -o main-llvm
    loi build main.loi --backend tcc -g -o main
"#;

const DEBUG: &str = r#"loi -g, --debug — Compile with debug information

USAGE:
    loi build FILE -g
    loi build FILE --debug

About:
    Add debug information to the C build for gdb/lldb. Build-only; mutually
    exclusive with `--release`.

Example:
    loi build main.loi -g -o main
"#;

const RELEASE: &str = r#"loi --release — Compile with -O2

USAGE:
    loi build FILE --release

About:
    Optimize the C build with -O2. Build-only; mutually exclusive with
    `--debug`.

Example:
    loi build main.loi --release -o main
"#;

const REBUILD: &str = r#"loi --rebuild — Ignore the incremental stamp

USAGE:
    loi build FILE --rebuild

About:
    Force a full rebuild even when the source and stamp are unchanged, for
    example after an external dependency changed. Build-only.

Example:
    loi build main.loi --rebuild -o main
"#;

const ARENA_SIZE: &str = r#"loi --arena-size BYTES — First protect arena chunk

USAGE:
    loi build FILE --arena-size BYTES

About:
    Set the size of the first bump-arena chunk used by `protect`. The default
    is 67108864 bytes (64 MiB); the arena grows in larger chunks as needed.

Example:
    loi build main.loi --arena-size 134217728 -o main
"#;

const CC_FLAG: &str = r#"loi --cc-flag FLAG — Pass a flag to cc or ar

USAGE:
    loi build FILE --cc-flag FLAG [--cc-flag FLAG]...

About:
    Append one flag to the C compiler or archiver invocation. Repeat the
    option to pass several flags. Build-only; `CC` and `AR` may also contain
    arguments, split like a POSIX shell command line.

Example:
    loi build main.loi --cc-flag -Wall --cc-flag -Wextra -o main
"#;

const OBJ_DIR: &str = r#"loi --obj-dir DIR — Directory for intermediate objects

USAGE:
    loi build FILE... --obj-dir DIR -o out

About:
    Place objects and headers under DIR and force the multi-object pipeline
    even for a single source. A multi-file build requires `-o`.

Example:
    loi build src/*.loi --obj-dir build/objs -o main
"#;

const C_SOURCE: &str = r#"loi --c-source FILE — Link an explicit C shim

USAGE:
    loi build FILE --c-source FILE [--c-source FILE]...

About:
    Link a vendored C shim. Repeat for several shims. Valid for LLVM builds
    too; duplicate runtime helpers are detected and suppressed.

Example:
    loi build main.loi --c-source stdlib/process_shim.c -o main
"#;

const AUTO_C_SOURCE: &str = r#"loi --auto-c-source — Discover C shims from imports

USAGE:
    loi build FILE --auto-c-source

About:
    Discover shims from imported packages automatically. Rejected with
    `--emit obj` and by the LLVM backend; use explicit `--c-source` there.
    `loi make` uses this path through build.loi.

Example:
    loi build main.loi --auto-c-source -o main
"#;

const TIMINGS: &str = r#"loi --timings — Print build phase timings

USAGE:
    loi build FILE --timings
    loi make --timings

About:
    Print a breakdown of time spent in each build phase (resolve, check,
    monomorphize, codegen, compile, link). Useful for profiling and finding
    bottlenecks.

Example:
    loi build main.loi --timings -o main
"#;

const JOBS: &str = r#"loi --jobs, -j N — Parallel compilation jobs

USAGE:
    loi build FILE --jobs 4
    loi build FILE -j 4

About:
    Set the number of parallel jobs for compiling multiple object files.
    Defaults to the number of logical CPUs. Applies to multi-file builds
    with --obj-dir or multiple input files.

Example:
    loi build src/*.loi --obj-dir build/objs -j 8 -o main
"#;

const UNITY: &str = r#"loi --unity — Emit single translation unit

USAGE:
    loi build FILE --unity
    loi build FILE... --unity

About:
    Emit all code as a single C translation unit instead of one per input.
    Much faster for clean builds, but disables incremental recompilation.
    Best for small-to-medium projects or release builds.

Example:
    loi build main.loi --unity -o main
"#;

const EXPLAIN: &str = r#"loi --explain — Explain the incremental build decision

USAGE:
    loi build FILE --explain

About:
    Print whether the target was a cache hit, how many modules and objects
    were reused or recompiled, why each rebuilt module was invalidated,
    whether the linker ran, and which phases were skipped. Reads the build
    manifest next to the output.

Example:
    loi build main.loi --explain -o main
"#;

const GRAPH: &str = r#"loi --graph — Print the module dependency graph

USAGE:
    loi build FILE --graph

About:
    Print the resolved module graph as Graphviz DOT on stderr. Edges point
    from a module to the modules it imports. On a cache hit the graph is
    read from the build manifest; otherwise it comes from the real resolver.

Example:
    loi build main.loi --graph -o main 2> graph.dot
"#;

const FEATURE: &str = r#"loi --feature — Enable a @cfg feature

USAGE:
    loi build FILE --feature NAME [--feature NAME]...
    loi check FILE --feature NAME
    loi make --feature NAME

About:
    Enable one name for `@cfg(feature = "NAME")`. Repeatable. A declaration
    whose feature is not enabled is removed before name resolution, so its
    body and imports are not checked. The enabled set is part of the build
    cache fingerprint, so switching features rebuilds the affected objects.
    `loi make` passes the set to the build script and its child builds in
    LOI_FEATURES.

Example:
    loi build main.loi --feature network -o main
    loi make --feature network
"#;

const NO_DEFAULT_FEATURES: &str = r#"loi --no-default-features — Disable project default features

USAGE:
    loi build FILE --no-default-features
    loi make --no-default-features

About:
    Skip the default `@cfg` features declared in the project manifest
    (`loi.zon` or `loi.toml`: `features = ["network"]`). Only the names given
    with --feature stay enabled.

Example:
    loi build main.loi --no-default-features
"#;

const WHY: &str = r#"loi --why — Explain why one module rebuilt or was reused

USAGE:
    loi build FILE --why MODULE

About:
    Print the incremental decision for the first module whose name or path
    contains MODULE, including its direct dependencies and, when read from a
    previous manifest, the reason it was recompiled.

Example:
    loi build main.loi --why json
"#;
