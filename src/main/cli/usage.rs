//! General usage text and help dispatch for the `loi` CLI.

use super::*;

pub(crate) const USAGE: &str = r#"loi — compiler for the Loi language

usage:
  loi <command> [options] [file.loi ...]

COMMANDS
  Inspect
    lex FILE                              print tokens
    parse FILE                            print the parsed AST
    fmt FILE                              print canonical Loi source
    check FILE                            check types, ownership and regions
    complete FILE --line N --column N     print completion candidates
    lsp-info FILE --kind K --line N --column N
                                          print a ready-to-use LSP result
    semantic-info FILE --kind K --line N --column N
                                          editor-facing info for unsaved buffers
    lsp [--probe] [--stdio]               serve an editor over LSP on stdio
                                          (--probe prints the protocol version)

  Generate and build
    gen FILE [-o OUT.c]                   emit C; use --emit-* for IR
    build FILE... [-o OUT]                compile and link (C11 by default)
    clean FILE [-o OUT]                   remove a previous build

  Projects
    loi init NAME                         create src/, build.loi and output/
    loi make                              compile and run build.loi from the cwd
    loi test [FILE...]                    run test_ flows (discovers tests/*.loi)

  Bindings
    loi bind generate [PKG...] [--check]  regenerate C bindings from metadata
    loi bind list [PKG...]                list discovered binding packages

  Help
    loi help [TOPIC]                      detailed help for a command or option

QUICK START
  loi check main.loi
  loi build main.loi -o main
  loi build main.loi --backend llvm -o main-llvm
  loi init demo && cd demo && loi make

COMMON OPTIONS
  -h, --help [TOPIC]                      show this help, or details for TOPIC
  -V, --version                           show the compiler version
      --stdlib-dir DIR                    add a logical-import root; repeatable
                                          (legacy alias: --lib-dir)
      --error-format human|short|json     diagnostic format (default: human)
      --color auto|always|never           colorize diagnostics (default: auto)

EDITOR INFO
  --line N, --column N                    1-based position (LSP line + 1,
                                          LSP character + 1)
  --kind K                                completion|hover|definition|signature|...
                                          for lsp-info and semantic-info
  --uri URI                               document URI for editor results
  --buffer FILE                           unsaved text for semantic-info
  --new-name NAME                         replacement text for rename

GENERATE AND BUILD
  -o, --output PATH                       output for gen, build and clean
  --emit exe|obj|lib                      artifact kind for build (default: exe)
  --emit-c FILE, --emit-h FILE            keep generated C / header (build)
  --source-map FILE                       JSON Lines source map (gen, build)
  --emit-ir FILE                          emit the draft IR (gen)
  --emit-llvm-ir FILE                     emit LLVM IR (gen)
  --backend c|llvm|wasm                   backend for build (default: c)
      --target TARGET                     target triple for build/check/gen (e.g. wasm32-wasi, x86_64-pc-windows-msvc)
  -g, --debug                             compile with debug info
  -O0..-O3, -Os, -Oz, -O LEVEL            optimization level (default: debug)
      --release                           compile with -O2
      --rebuild                           ignore the incremental stamp
      --arena-size BYTES                  first protect arena chunk
                                          (default 67108864 = 64 MiB)
      --cc-flag FLAG                      pass a flag to cc/ar; repeatable
      --obj-dir DIR                       put objects and headers in DIR;
                                          forces the multi-object pipeline
      --feature NAME                      enable a '@cfg(feature = "NAME")' name;
                                          repeatable (build, gen, check, make, test)
      --no-default-features               do not enable the project default
                                          features declared in loi.zon

  FFI (build only):
      --c-source FILE                     link an explicit vendored C shim;
                                          repeatable, also valid with LLVM
      --auto-c-source                     discover shims from imported packages;
                                          rejected by --emit obj and by LLVM

NOTES
  Without -o, --emit obj writes <stem>.o, --emit lib writes lib<stem>.a,
  and the default executable is ./a.out. gen, build and clean accept -o/--output.
  build invokes cc and ar; override them with CC/AR. Those values may contain
  arguments, split like a POSIX shell command line ('...', "..." and \ escapes).
  clean removes the named output, its stamp and retained generated C, without
  reading or checking the source. It does not need --stdlib-dir.
  The LLVM backend supports single-file executables only: explicit --c-source
  is accepted, but the other C-only build options are rejected with exit 2.
  'init' creates a project; 'make' takes no file and uses the local build.loi.\n  'test' runs test_ flows in tests/*.loi or *_test.loi.
  Run 'loi help <command|option>' (or 'loi --help <topic>') for details.
"#;

pub(crate) fn show_help(topic: Option<&str>) -> ! {
    let Some(topic) = topic else {
        println!("{USAGE}");
        process::exit(0);
    };
    match help_for_option(topic) {
        Some(text) => println!("{text}"),
        None => {
            eprintln!("loi: unknown help topic '{topic}'");
            eprintln!("Run 'loi --help' to list available topics.");
            process::exit(2);
        }
    }
    process::exit(0);
}
