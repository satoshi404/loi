use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use std::collections::{HashMap, HashSet};

use loi::modules::{ItemBinding, ModuleExport, ModuleView, ResolutionContext};
use loi::{ColorChoice, ErrorFormat};

mod help;

use help::help_for_option;

const USAGE: &str = r#"loi — compiler for the Loi language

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

  Generate and build
    gen FILE [-o OUT.c]                   emit C; use --emit-* for IR
    build FILE... [-o OUT]                compile and link (C11 by default)
    clean FILE [-o OUT]                   remove a previous build

  Projects
    loi init NAME                         create src/, build.loi and output/
    loi make                              compile and run build.loi from the cwd
    loi test [FILE...]                    run test_ flows (discovers tests/*.loi)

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
      --target TARGET                     target for LLVM backend (e.g. wasm32-wasi)
  -g, --debug                             compile with debug info
  -O0..-O3, -Os, -Oz, -O LEVEL            optimization level (default: debug)
      --release                           compile with -O2
      --rebuild                           ignore the incremental stamp
      --arena-size BYTES                  first protect arena chunk
                                          (default 67108864 = 64 MiB)
      --cc-flag FLAG                      pass a flag to cc/ar; repeatable
      --obj-dir DIR                       put objects and headers in DIR;
                                          forces the multi-object pipeline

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

fn show_help(topic: Option<&str>) -> ! {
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




fn main() {
    let mut options = Options::parse();

    if options.mode == "init" {
        init_project(&options.paths[0]);
        return;
    }
    if options.mode == "make" {
        make_project();
        return;
    }
    if options.mode == "test" {
        run_tests(&options.paths);
        return;
    }
    if options.mode == "clean" {
        clean_source(&options);
        return;
    }

    // Project-local `stdlib/` directories still win because the resolver checks
    // them first; this only makes toolchain packages (`build`, `std`, ...)
    // available to standalone projects and editor checks that pass no roots.
    options.lib_dirs = with_toolchain_lib_dirs(&options.lib_dirs);

    // Single-file modes read the source from the first path.
    let primary_path = options.paths.first().expect("path should exist");
    let source = match fs::read_to_string(primary_path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("loi: {}: {error}", primary_path.display());
            process::exit(1);
        }
    };
    let diagnostics = DiagnosticOptions {
        format: options.error_format,
        color: options.color,
    };

    if options.mode == "build" {
        let requested_target = options.target.as_deref().map(str::to_string);
        let resolved_backend = match options.backend.as_deref() {
            Some("auto") => resolve_auto_backend(&options, primary_path),
            Some("wasm") => "llvm".to_string(),
            Some(other) => other.to_string(),
            None => if requested_target.as_deref().is_some_and(|t| t.starts_with("wasm32")) { "llvm".to_string() } else { "c".to_string() },
        };
        let llvm_target = match requested_target.as_deref() {
            Some("wasm32-wasi") | Some("wasm32") | Some("wasi") => loi::LlvmTarget::Wasm32Wasi,
            Some(other) => {
                eprintln!("loi: unknown target '{other}' (supported: wasm32-wasi)");
                process::exit(2);
            }
            None => loi::LlvmTarget::Native,
        };
        if resolved_backend == "llvm" {
            build_llvm_source(&options, primary_path, &source, diagnostics, llvm_target);
            return;
        }
        if resolved_backend != "llvm" && llvm_target != loi::LlvmTarget::Native {
            eprintln!("loi: --target is only supported with --backend llvm/wasm");
            process::exit(2);
        }
        if resolved_backend == "tcc" {
            if !command_available("tcc") {
                eprintln!("loi: 'tcc' not found; falling back to the C backend");
            } else {
                unsafe {
                    std::env::set_var("CC", "tcc");
                }
            }
        }
    }

    match options.mode.as_str() {
        "lex" => lex(&source, primary_path, diagnostics),
        "parse" => parse_source(&source, primary_path, diagnostics),
        "fmt" => format_source(&source, primary_path, diagnostics),
        "check" => check_source(&source, primary_path, diagnostics, &options.lib_dirs),
        "complete" => complete_source(
            &source,
            primary_path,
            options.line.expect("'--line' is required for 'complete'"),
            options
                .column
                .expect("'--column' is required for 'complete'"),
            &options.lib_dirs,
        ),
        "lsp-info" => lsp_info_source(
            &source,
            primary_path,
            options.line.unwrap_or(1),
            options.column.unwrap_or(1),
            options.uri.as_deref().unwrap_or(""),
            options
                .kind
                .as_deref()
                .and_then(loi::InfoKind::parse)
                .expect("'--kind' is validated for 'lsp-info'"),
            options.new_name.as_deref().unwrap_or(""),
        ),
        "semantic-info" => semantic_info_source(
            primary_path,
            options.buffer.as_deref(),
            options.line.unwrap_or(1),
            options.column.unwrap_or(1),
            options.uri.as_deref().unwrap_or(""),
            options.kind.as_deref().expect("'--kind' is required"),
            options.new_name.as_deref().unwrap_or(""),
            &options.lib_dirs,
        ),
        "gen" => gen_source(
            &source,
            primary_path,
            options.output.as_deref(),
            options.emit_h.as_deref(),
            options.source_map.as_deref(),
            options.emit_ir.as_deref(),
            options.emit_llvm_ir.as_deref(),
            diagnostics,
            &options.lib_dirs,
        ),
        "build" => {
            let mut timings = Timings::new(options.timings);
            let jobs = options.jobs.unwrap_or_else(|| std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1));
            build_source(
                &options.paths,
                primary_path,
                BuildRequest {
                    output: options.output.as_deref(),
                    obj_dir: options.obj_dir.as_deref(),
                    kind: options.build_kind,
                    profile: options.profile,
                    rebuild: options.rebuild,
                    emit_c: options.emit_c.as_deref(),
                    emit_h: options.emit_h.as_deref(),
                    arena_size: options.arena_size,
                    source_map: options.source_map.as_deref(),
                    emit_ir: options.emit_ir.as_deref(),
                    cc_flags: &options.cc_flags,
                    c_sources: &options.c_sources,
                    auto_c_source: options.auto_c_source,
                    lib_dirs: &options.lib_dirs,
                    jobs,
                    unity: options.unity,
                },
                diagnostics,
                &mut timings,
            );
            timings.print();
        },
        other => {
            eprintln!(
                "loi: unknown mode '{other}' (expected 'lex', 'parse', 'fmt', 'check', 'complete', 'lsp-info', 'semantic-info', 'gen', 'build', 'clean', 'init' or 'make')"
            );
            process::exit(2);
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BuildKind {
    Exe,
    Object,
    Library,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BuildProfile {
    Debug,
    O0,
    O1,
    O2,
    O3,
    Release,
    Os,
    Oz,
    Size,
}

impl BuildProfile {
    fn cc_flag(self) -> &'static str {
        match self {
            Self::Debug | Self::O0 => "-O0",
            Self::O1 => "-O1",
            Self::O2 | Self::Release => "-O2",
            Self::O3 => "-O3",
            Self::Os | Self::Size => "-Os",
            Self::Oz => "-Oz",
        }
    }

    fn is_debug(self) -> bool {
        matches!(self, Self::Debug | Self::O0)
    }
}

impl BuildKind {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "exe" => Some(Self::Exe),
            "obj" | "object" => Some(Self::Object),
            "lib" | "library" => Some(Self::Library),
            _ => None,
        }
    }

    fn default_output(self, input: &Path) -> PathBuf {
        if self == Self::Exe {
            return PathBuf::from("a.out");
        }

        let stem = input
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("output");
        match self {
            Self::Exe => unreachable!(),
            Self::Object => PathBuf::from(format!("{stem}.o")),
            Self::Library => PathBuf::from(format!("lib{stem}.a")),
        }
    }
}

/// An external tool such as the C compiler, optionally preceded by extra
/// arguments taken from `CC`/`AR` (for example `ccache cc`).
#[derive(Clone)]
struct Tool {
    program: OsString,
    args: Vec<OsString>,
}

impl Tool {
    fn from_env(variable: &str, default: &str) -> Self {
        match env::var(variable) {
            Ok(value) => match parse_tool(&value) {
                Some(tool) => tool,
                None => {
                    eprintln!("loi: environment variable {variable} is empty");
                    process::exit(2);
                }
            },
            Err(env::VarError::NotPresent) => Self {
                program: OsString::from(default),
                args: Vec::new(),
            },
            Err(env::VarError::NotUnicode(value)) => Self {
                program: value,
                args: Vec::new(),
            },
        }
    }

    fn command(&self) -> Command {
        let mut command = Command::new(&self.program);
        command.args(&self.args);
        command
    }
}

/// Splits a tool value with POSIX-shell-like rules: whitespace separates
/// arguments, single quotes are literal, double quotes allow backslash
/// escapes, and a backslash escapes the next character outside quotes.
/// Returns `None` when the value contains no tokens.
fn parse_tool(value: &str) -> Option<Tool> {
    let mut tokens = Vec::new();
    let mut current = String::new();
    let mut started = false;
    let mut chars = value.chars();

    while let Some(ch) = chars.next() {
        match ch {
            '\'' => {
                started = true;
                for inner in chars.by_ref() {
                    if inner == '\'' {
                        break;
                    }
                    current.push(inner);
                }
            }
            '"' => {
                started = true;
                while let Some(inner) = chars.next() {
                    match inner {
                        '"' => break,
                        '\\' => {
                            if let Some(escaped) = chars.next() {
                                current.push(escaped);
                            }
                        }
                        _ => current.push(inner),
                    }
                }
            }
            '\\' => {
                started = true;
                if let Some(escaped) = chars.next() {
                    current.push(escaped);
                }
            }
            ch if ch.is_whitespace() => {
                if started {
                    tokens.push(OsString::from(std::mem::take(&mut current)));
                    started = false;
                }
            }
            _ => {
                started = true;
                current.push(ch);
            }
        }
    }

    if started {
        tokens.push(OsString::from(current));
    }

    let mut tokens = tokens.into_iter();
    let program = tokens.next()?;
    if program.is_empty() {
        return None;
    }
    Some(Tool {
        program,
        args: tokens.collect(),
    })
}

struct Options {
    mode: String,
    paths: Vec<PathBuf>,
    output: Option<PathBuf>,
    obj_dir: Option<PathBuf>,
    build_kind: BuildKind,
    profile: Option<BuildProfile>,
    rebuild: bool,
    emit_c: Option<PathBuf>,
    emit_h: Option<PathBuf>,
    arena_size: Option<u64>,
    source_map: Option<PathBuf>,
    emit_ir: Option<PathBuf>,
    emit_llvm_ir: Option<PathBuf>,
    backend: Option<String>,
    target: Option<String>,
    cc_flags: Vec<String>,
    c_sources: Vec<PathBuf>,
    auto_c_source: bool,
    lib_dirs: Vec<PathBuf>,
    error_format: ErrorFormat,
    color: ColorChoice,
    line: Option<usize>,
    column: Option<usize>,
    kind: Option<String>,
    uri: Option<String>,
    new_name: Option<String>,
    buffer: Option<PathBuf>,
    timings: bool,
    jobs: Option<usize>,
    unity: bool,
}

impl Options {
    fn parse() -> Self {
        let args = env::args().skip(1).collect::<Vec<_>>();

        match args.first().map(String::as_str) {
            Some("-h" | "--help") => show_help(args.get(1).map(String::as_str)),
            Some("help") => show_help(args.get(1).map(String::as_str)),
            Some("-V" | "--version") => {
                println!("loi {}", env!("CARGO_PKG_VERSION"));
                process::exit(0);
            }
            _ => {}
        }

        if args.len() < 2 && args.first().map(String::as_str) != Some("make")
            && args.first().map(String::as_str) != Some("test")
        {
            eprintln!("{USAGE}");
            process::exit(2);
        }

        let mode = args[0].clone();
        let mut paths = Vec::new();
        let mut output = None;
        let mut obj_dir = None;
        let mut build_kind = None;
        let mut profile = None;
        let mut rebuild = false;
        let mut emit_c = None;
        let mut emit_h = None;
        let mut arena_size = None;
        let mut source_map = None;
        let mut emit_ir = None;
        let mut emit_llvm_ir = None;
        let mut backend = None;
        let mut target = None;
        let mut cc_flags = Vec::new();
        let mut c_sources = Vec::new();
        let mut auto_c_source = false;
        let mut lib_dirs = Vec::new();
        let mut error_format = ErrorFormat::Human;
        let mut color = ColorChoice::default();
        let mut line = None;
        let mut column = None;
        let mut kind = None;
        let mut uri = None;
        let mut new_name = None;
        let mut buffer = None;
        let mut timings = false;
        let mut jobs = None;
        let mut unity = false;
        let mut index = 1;

        while index < args.len() {
            match args[index].as_str() {
                "-o" | "--output" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '{}' requires a path", args[index - 1]);
                        process::exit(2);
                    };
                    if output.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: output path specified more than once");
                        process::exit(2);
                    }
                }
                "--obj-dir" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--obj-dir' requires a path");
                        process::exit(2);
                    };
                    if obj_dir.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: object directory specified more than once");
                        process::exit(2);
                    }
                }
                "--emit" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--emit' requires 'exe', 'obj' or 'lib'");
                        process::exit(2);
                    };
                    let Some(kind) = BuildKind::parse(value) else {
                        eprintln!(
                            "loi: unknown emit kind '{value}' (expected 'exe', 'obj' or 'lib')"
                        );
                        process::exit(2);
                    };
                    if build_kind.replace(kind).is_some() {
                        eprintln!("loi: emit kind specified more than once");
                        process::exit(2);
                    }
                }
                "-g" | "--debug" => {
                    if profile.replace(BuildProfile::Debug).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "--release" => {
                    if profile.replace(BuildProfile::Release).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "--profile" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--profile' requires a level (debug, release, size, o0..o3, os, oz)");
                        process::exit(2);
                    };
                    let parsed = match value.as_str() {
                        "debug" => BuildProfile::Debug,
                        "release" => BuildProfile::Release,
                        "size" => BuildProfile::Size,
                        "o0" | "0" => BuildProfile::O0,
                        "o1" | "1" => BuildProfile::O1,
                        "o2" | "2" => BuildProfile::O2,
                        "o3" | "3" => BuildProfile::O3,
                        "os" => BuildProfile::Os,
                        "oz" => BuildProfile::Oz,
                        _ => {
                            eprintln!("loi: unknown profile '{value}'");
                            process::exit(2);
                        }
                    };
                    if profile.replace(parsed).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "-O" | "--opt" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '-O' requires a level (0,1,2,3,s,z)");
                        process::exit(2);
                    };
                    let parsed = match value.as_str() {
                        "0" => BuildProfile::O0,
                        "1" => BuildProfile::O1,
                        "2" => BuildProfile::O2,
                        "3" => BuildProfile::O3,
                        "s" => BuildProfile::Os,
                        "z" => BuildProfile::Oz,
                        _ => {
                            eprintln!("loi: unknown optimization level '{value}'");
                            process::exit(2);
                        }
                    };
                    if profile.replace(parsed).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "-O0" => {
                    if profile.replace(BuildProfile::O0).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "-O1" => {
                    if profile.replace(BuildProfile::O1).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "-O2" => {
                    if profile.replace(BuildProfile::O2).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "-O3" => {
                    if profile.replace(BuildProfile::O3).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "-Os" => {
                    if profile.replace(BuildProfile::Os).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "-Oz" => {
                    if profile.replace(BuildProfile::Oz).is_some() {
                        eprintln!("loi: build profile specified more than once");
                        process::exit(2);
                    }
                }
                "--rebuild" => rebuild = true,
                "--emit-c" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--emit-c' requires a path");
                        process::exit(2);
                    };
                    if emit_c.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: generated C path specified more than once");
                        process::exit(2);
                    }
                }
                "--emit-h" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--emit-h' requires a path");
                        process::exit(2);
                    };
                    if emit_h.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: header path specified more than once");
                        process::exit(2);
                    }
                }
                "--arena-size" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--arena-size' requires a value");
                        process::exit(2);
                    };
                    let parsed: u64 = match value.parse() {
                        Ok(v) => v,
                        Err(_) => {
                            eprintln!("loi: invalid arena size '{value}'");
                            process::exit(2);
                        }
                    };
                    if arena_size.replace(parsed).is_some() {
                        eprintln!("loi: arena size specified more than once");
                        process::exit(2);
                    }
                }
                "--source-map" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--source-map' requires a path");
                        process::exit(2);
                    };
                    if source_map.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: source map path specified more than once");
                        process::exit(2);
                    }
                }
                "--emit-ir" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--emit-ir' requires a path");
                        process::exit(2);
                    };
                    if emit_ir.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: IR output path specified more than once");
                        process::exit(2);
                    }
                }
                "--emit-llvm-ir" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--emit-llvm-ir' requires a path");
                        process::exit(2);
                    };
                    if emit_llvm_ir.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: LLVM IR output path specified more than once");
                        process::exit(2);
                    }
                }
                "--backend" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--backend' requires 'c', 'llvm', 'wasm' or 'tcc'");
                        process::exit(2);
                    };
                    if value != "c" && value != "llvm" && value != "tcc" && value != "auto" && value != "wasm" {
                        eprintln!("loi: unknown backend '{value}' (expected 'c', 'llvm', 'wasm', 'tcc' or 'auto')");
                        process::exit(2);
                    }
                    if backend.replace(value.clone()).is_some() {
                        eprintln!("loi: backend specified more than once");
                        process::exit(2);
                    }
                }
                "--target" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--target' requires a value (e.g. wasm32-wasi)");
                        process::exit(2);
                    };
                    if target.replace(value.clone()).is_some() {
                        eprintln!("loi: target specified more than once");
                        process::exit(2);
                    }
                }
                "--emit-asm" => {
                    eprintln!(
                        "loi: '--emit-asm' is disabled: the x86-64 assembly backend is an unfinished draft and does not generate runnable code; use 'loi gen' or '--emit-c' and compile the result with cc"
                    );
                    process::exit(2);
                }
                "--cc-flag" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--cc-flag' requires a value");
                        process::exit(2);
                    };
                    cc_flags.push(value.clone());
                }
                "--c-source" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--c-source' requires a path");
                        process::exit(2);
                    };
                    c_sources.push(PathBuf::from(value));
                }
                "--auto-c-source" => {
                    if auto_c_source {
                        eprintln!("loi: '--auto-c-source' specified more than once");
                        process::exit(2);
                    }
                    auto_c_source = true;
                }
                "--timings" => {
                    timings = true;
                }
                "--unity" => {
                    unity = true;
                }
                "--jobs" | "-j" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--jobs' requires a number");
                        process::exit(2);
                    };
                    let parsed = value.parse::<usize>().unwrap_or(0);
                    if parsed == 0 {
                        eprintln!("loi: invalid --jobs value '{value}'");
                        process::exit(2);
                    }
                    jobs = Some(parsed);
                }
                "--lib-dir" | "--stdlib-dir" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--lib-dir' requires a path");
                        process::exit(2);
                    };
                    let dir = PathBuf::from(value);
                    if !dir.is_dir() {
                        eprintln!("loi: '--lib-dir' is not a directory: {}", dir.display());
                        process::exit(2);
                    }
                    lib_dirs.push(dir);
                }
                "--line" | "--column" => {
                    let flag = args[index].clone();
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '{flag}' requires a positive integer");
                        process::exit(2);
                    };
                    let Ok(parsed) = value.parse::<usize>() else {
                        eprintln!("loi: '{flag}' requires a positive integer, got '{value}'");
                        process::exit(2);
                    };
                    if parsed == 0 {
                        eprintln!("loi: '{flag}' must be at least 1");
                        process::exit(2);
                    }
                    let target = if flag == "--line" {
                        &mut line
                    } else {
                        &mut column
                    };
                    if target.replace(parsed).is_some() {
                        eprintln!("loi: '{flag}' specified more than once");
                        process::exit(2);
                    }
                }
                "--kind" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--kind' requires an LSP info kind");
                        process::exit(2);
                    };
                    if value != "completion" && loi::InfoKind::parse(value).is_none() {
                        eprintln!(
                            "loi: unknown info kind '{value}' (expected completion, hover, definition, signature, references, prepareRename, rename, documentSymbol, semanticTokens, inlayHint or foldingRange)"
                        );
                        process::exit(2);
                    }
                    if kind.replace(value.clone()).is_some() {
                        eprintln!("loi: '--kind' specified more than once");
                        process::exit(2);
                    }
                }
                "--uri" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--uri' requires a document URI");
                        process::exit(2);
                    };
                    if uri.replace(value.clone()).is_some() {
                        eprintln!("loi: '--uri' specified more than once");
                        process::exit(2);
                    }
                }
                "--buffer" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--buffer' requires a path");
                        process::exit(2);
                    };
                    if buffer.replace(PathBuf::from(value)).is_some() {
                        eprintln!("loi: '--buffer' specified more than once");
                        process::exit(2);
                    }
                }
                "--new-name" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--new-name' requires a name");
                        process::exit(2);
                    };
                    if new_name.replace(value.clone()).is_some() {
                        eprintln!("loi: '--new-name' specified more than once");
                        process::exit(2);
                    }
                }
                "--error-format" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--error-format' requires 'human', 'short' or 'json'");
                        process::exit(2);
                    };
                    let Some(parsed) = ErrorFormat::parse(value) else {
                        eprintln!(
                            "loi: unknown error format '{value}' (expected 'human', 'short' or 'json')"
                        );
                        process::exit(2);
                    };
                    error_format = parsed;
                }
                value if value.starts_with("--error-format=") => {
                    let value = &value["--error-format=".len()..];
                    let Some(parsed) = ErrorFormat::parse(value) else {
                        eprintln!(
                            "loi: unknown error format '{value}' (expected 'human', 'short' or 'json')"
                        );
                        process::exit(2);
                    };
                    error_format = parsed;
                }
                "--color" => {
                    index += 1;
                    let Some(value) = args.get(index) else {
                        eprintln!("loi: '--color' requires 'auto', 'always' or 'never'");
                        process::exit(2);
                    };
                    let Some(parsed) = ColorChoice::parse(value) else {
                        eprintln!(
                            "loi: unknown color choice '{value}' (expected 'auto', 'always' or 'never')"
                        );
                        process::exit(2);
                    };
                    color = parsed;
                }
                value if value.starts_with("--color=") => {
                    let value = &value["--color=".len()..];
                    let Some(parsed) = ColorChoice::parse(value) else {
                        eprintln!(
                            "loi: unknown color choice '{value}' (expected 'auto', 'always' or 'never')"
                        );
                        process::exit(2);
                    };
                    color = parsed;
                }
                other if other.starts_with('-') => {
                    eprintln!("loi: unknown option '{other}'");
                    process::exit(2);
                }
                other => {
                    paths.push(PathBuf::from(other));
                }
            }
            index += 1;
        }

        if paths.is_empty() && mode != "make" && mode != "test" {
            eprintln!("loi: no input file specified");
            process::exit(2);
        }
        if mode == "make" && !paths.is_empty() {
            eprintln!("loi: 'make' does not accept input files");
            process::exit(2);
        }
        if mode == "init" && paths.len() != 1 {
            eprintln!("loi: 'init' requires exactly one project name");
            process::exit(2);
        }

        // Single-file modes only use the first path.
        if !matches!(mode.as_str(), "build" | "test") && paths.len() > 1 {
            eprintln!("loi: '{}' accepts only one input file", mode);
            process::exit(2);
        }

        if output.is_some() && !matches!(mode.as_str(), "gen" | "build" | "clean") {
            eprintln!("loi: '-o' is only supported by 'gen', 'build' and 'clean'");
            process::exit(2);
        }
        if obj_dir.is_some() && mode != "build" {
            eprintln!("loi: '--obj-dir' is only supported by 'build'");
            process::exit(2);
        }
        if build_kind.is_some() && mode != "build" {
            eprintln!("loi: '--emit' is only supported by 'build'");
            process::exit(2);
        }
        if profile.is_some() && mode != "build" {
            eprintln!("loi: '--debug' and '--release' are only supported by 'build'");
            process::exit(2);
        }
        if rebuild && mode != "build" {
            eprintln!("loi: '--rebuild' is only supported by 'build'");
            process::exit(2);
        }
        if emit_c.is_some() && mode != "build" {
            eprintln!("loi: '--emit-c' is only supported by 'build'");
            process::exit(2);
        }
        if emit_h.is_some() && !matches!(mode.as_str(), "gen" | "build") {
            eprintln!("loi: '--emit-h' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if arena_size.is_some() && mode != "build" {
            eprintln!("loi: '--arena-size' is only supported by 'build'");
            process::exit(2);
        }
        if emit_ir.is_some() && !matches!(mode.as_str(), "gen" | "build") {
            eprintln!("loi: '--emit-ir' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if emit_llvm_ir.is_some() && mode != "gen" {
            eprintln!("loi: '--emit-llvm-ir' is only supported by 'gen'");
            process::exit(2);
        }
        if backend.is_some() && mode != "build" {
            eprintln!("loi: '--backend' is only supported by 'build'");
            process::exit(2);
        }
        if target.is_some() && mode != "build" {
            eprintln!("loi: '--target' is only supported by 'build'");
            process::exit(2);
        }
        if source_map.is_some() && !matches!(mode.as_str(), "gen" | "build") {
            eprintln!("loi: '--source-map' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if !cc_flags.is_empty() && mode != "build" {
            eprintln!("loi: '--cc-flag' is only supported by 'build'");
            process::exit(2);
        }
        if !c_sources.is_empty() && mode != "build" {
            eprintln!("loi: '--c-source' is only supported by 'build'");
            process::exit(2);
        }
        if auto_c_source && mode != "build" {
            eprintln!("loi: '--auto-c-source' is only supported by 'build'");
            process::exit(2);
        }
        if !lib_dirs.is_empty()
            && !matches!(
                mode.as_str(),
                "check" | "gen" | "build" | "complete" | "semantic-info"
            )
        {
            eprintln!(
                "loi: '--lib-dir' is only supported by 'check', 'gen', 'build', 'complete' and 'semantic-info'"
            );
            process::exit(2);
        }
        if (line.is_some() || column.is_some())
            && !matches!(mode.as_str(), "complete" | "lsp-info" | "semantic-info")
        {
            eprintln!(
                "loi: '--line' and '--column' are only supported by 'complete', 'lsp-info' and 'semantic-info'"
            );
            process::exit(2);
        }
        if mode == "complete" && (line.is_none() || column.is_none()) {
            eprintln!("loi: 'complete' requires both '--line' and '--column'");
            process::exit(2);
        }
        if kind.is_some() && !matches!(mode.as_str(), "lsp-info" | "semantic-info") {
            eprintln!("loi: '--kind' is only supported by 'lsp-info' and 'semantic-info'");
            process::exit(2);
        }
        if uri.is_some() && !matches!(mode.as_str(), "lsp-info" | "semantic-info") {
            eprintln!("loi: '--uri' is only supported by 'lsp-info' and 'semantic-info'");
            process::exit(2);
        }
        if buffer.is_some() && mode != "semantic-info" {
            eprintln!("loi: '--buffer' is only supported by 'semantic-info'");
            process::exit(2);
        }
        if new_name.is_some() && mode != "lsp-info" {
            eprintln!("loi: '--new-name' is only supported by 'lsp-info'");
            process::exit(2);
        }
        if matches!(mode.as_str(), "lsp-info" | "semantic-info") {
            let Some(kind_value) = kind.as_deref() else {
                eprintln!("loi: '{mode}' requires '--kind'");
                process::exit(2);
            };
            if mode == "semantic-info" && kind_value == "completion" {
                if line.is_none() || column.is_none() {
                    eprintln!(
                        "loi: 'semantic-info --kind completion' requires both '--line' and '--column'"
                    );
                    process::exit(2);
                }
            } else {
                let parsed_kind = loi::InfoKind::parse(kind_value).unwrap_or(loi::InfoKind::Hover);
                let needs_position = !matches!(
                    parsed_kind,
                    loi::InfoKind::DocumentSymbol
                        | loi::InfoKind::SemanticTokens
                        | loi::InfoKind::FoldingRange
                        | loi::InfoKind::InlayHint
                        | loi::InfoKind::CodeLens
                );
                if needs_position && (line.is_none() || column.is_none()) {
                    eprintln!(
                        "loi: '{mode} --kind {kind_value}' requires both '--line' and '--column'"
                    );
                    process::exit(2);
                }
                if matches!(parsed_kind, loi::InfoKind::Rename) && new_name.is_none() {
                    eprintln!("loi: '{mode} --kind rename' requires '--new-name'");
                    process::exit(2);
                }
            }
        }

        // Multi-object builds (several inputs or an explicit object directory)
        // need an explicit output name instead of defaulting to ./a.out.
        if mode == "build" && output.is_none() && (paths.len() > 1 || obj_dir.is_some()) {
            eprintln!("loi: multi-file build requires '-o OUTPUT'");
            process::exit(2);
        }

        Self {
            mode,
            paths,
            output,
            obj_dir,
            build_kind: build_kind.unwrap_or(BuildKind::Exe),
            profile,
            rebuild,
            emit_c,
            emit_h,
            arena_size,
            source_map,
            emit_ir,
            emit_llvm_ir,
            backend,
            target,
            cc_flags,
            c_sources,
            auto_c_source,
            lib_dirs,
            error_format,
            color,
            line,
            column,
            kind,
            uri,
            new_name,
            buffer,
            timings,
            jobs,
            unity,
        }
    }
}

fn invalid_project_name(value: &Path) -> ! {
    eprintln!(
        "loi: invalid project name '{}' (use letters, digits, '-' or '_', starting with a letter or '_')",
        value.display()
    );
    process::exit(2);
}

fn write_generated(path: &Path, contents: &[u8]) {
    if let Err(error) = fs::write(path, contents) {
        eprintln!("loi: {}: {error}", path.display());
        process::exit(1);
    }
}

/// Create the deterministic project layout used by `loi make`.
fn init_project(path: &Path) {
    let Some(name) = path.to_str() else {
        invalid_project_name(path);
    };
    let valid = name
        .chars()
        .next()
        .is_some_and(|first| first.is_ascii_alphabetic() || first == '_')
        && name
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_');
    if !valid {
        invalid_project_name(path);
    }

    let project = Path::new(name);
    match fs::symlink_metadata(project) {
        Ok(_) => {
            eprintln!("loi: project directory '{name}' already exists");
            process::exit(2);
        }
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            eprintln!("loi: {name}: {error}");
            process::exit(1);
        }
    }

    for dir in [project.join("src"), project.join("output/objects")] {
        if let Err(error) = fs::create_dir_all(&dir) {
            eprintln!("loi: {}: {error}", dir.display());
            process::exit(1);
        }
    }

    let main = format!(
        "// Generated by `loi init {name}`.\n\
         open flow main\n\
             => i32\n\
         {{\n\
             print(\"hello, {name}\\n\")\n\
             => 0\n\
         }}\n"
    );
    let build_script = format!(
        r#"// Generated by `loi init`.
// `loi make` compiles and runs this file. The declarative plan below drives the
// build; `LOI_BUILD_TARGET`, `LOI_BUILD_PROFILE` and `LOI_BUILD_REBUILD`
// override it without editing this file.
open import build::model
import build::runner

open flow main
    => i32
{{
    protect {{
        mut project: model::Project
        model::project("{name}", -> project)
        mut app: u64
        model::executable(<-> project, "{name}", -> app)
        model::add_source(<-> project, app, "src/main.loi")
        model::default_target(<-> project, "{name}")
        => runner::make(<-> project)
    }}
}}
"#
    );
    let config = format!(
        "# Generated by `loi init {name}`. Informational snapshot: the build.loi plan is authoritative.\n\
         name={name}\n\
         target=exe\n\
         profile=debug\n\
         source=src/main.loi\n"
    );

    write_generated(&project.join("src/main.loi"), main.as_bytes());
    write_generated(&project.join("build.loi"), build_script.as_bytes());
    write_generated(&project.join(".gitignore"), b"/output/\n");
    write_generated(&project.join("output/config.txt"), config.as_bytes());
    write_generated(&project.join("output/objects/.gitkeep"), b"");

    println!("loi: created project '{name}'");
}

/// Locate the toolchain standard-library root. `LOI_TOOLCHAIN_STDLIB` wins;
/// `LOI_TOOLCHAIN_LIB` is kept as a compatibility alias. Otherwise look beside
/// the running compiler and finally at the compile-time manifest directory,
/// which keeps `cargo test` and local builds working.
/// Explicit library roots followed by the compiler installation's `stdlib/`.
///
/// The toolchain root is a fallback, never a replacement: the resolver checks
/// the importing file's ancestors first, then the roots in this list, so a
/// project-local `stdlib/` and `--stdlib-dir` always win. Environment aliases
/// are honored for editors and CI, followed by the standard library shipped
/// beside the running compiler (or the checkout used for `cargo test`).
fn with_toolchain_lib_dirs(lib_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = lib_dirs.to_vec();
    let mut push = |candidate: PathBuf| {
        if candidate.is_dir() && !roots.contains(&candidate) {
            roots.push(candidate);
        }
    };
    for key in [
        "LOI_STDLIB_DIR",
        "LOI_LIB_DIR",
        "LOI_TOOLCHAIN_STDLIB",
        "LOI_TOOLCHAIN_LIB",
    ] {
        if let Ok(dir) = env::var(key)
            && !dir.is_empty()
        {
            push(PathBuf::from(dir));
        }
    }
    if let Ok(exe) = env::current_exe() {
        for ancestor in exe.ancestors() {
            let candidate = ancestor.join("stdlib");
            if candidate.join("std.loi").is_file() || candidate.join("build.loi").is_file() {
                push(candidate);
            }
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    if manifest.join("std.loi").is_file() {
        push(manifest);
    }
    roots
}

fn toolchain_lib_dir() -> Option<PathBuf> {
    for key in ["LOI_TOOLCHAIN_STDLIB", "LOI_TOOLCHAIN_LIB"] {
        if let Some(value) = env::var_os(key) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    let exe = env::current_exe().ok()?;
    for ancestor in exe.ancestors() {
        let candidate = ancestor.join("stdlib");
        if candidate.join("build.loi").is_file() {
            return Some(candidate);
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    manifest.join("build.loi").is_file().then_some(manifest)
}

/// Compile `build.loi` with this compiler, then execute it with the variables
/// the Loi runner needs. Build semantics live in `stdlib/build.loi`; this driver
/// only locates files, forwards environment variables and relays exit codes.
fn make_project() {
    let script = Path::new("build.loi");
    if !script.is_file() {
        eprintln!("loi: no build.loi in the current directory (run 'loi init NAME')");
        process::exit(2);
    }

    let Some(lib_dir) = toolchain_lib_dir() else {
        eprintln!(
            "loi: could not locate stdlib/build.loi; set LOI_TOOLCHAIN_STDLIB to the standard-library directory"
        );
        process::exit(2);
    };
    let process_shim = lib_dir.join("process_shim.c");
    if !process_shim.is_file() {
        eprintln!("loi: missing toolchain shim '{}'", process_shim.display());
        process::exit(2);
    }
    let Ok(self_path) = env::current_exe() else {
        eprintln!("loi: could not locate the running compiler");
        process::exit(1);
    };
    for dir in [Path::new("output"), Path::new("output/objects")] {
        if let Err(error) = fs::create_dir_all(dir) {
            eprintln!("loi: {}: {error}", dir.display());
            process::exit(1);
        }
    }

    // Cache the compiled build runner so `loi make` does not recompile
    // build.loi on every invocation when nothing relevant changed.
    let cache_dir = Path::new(".loi");
    let _ = fs::create_dir_all(cache_dir);
    let runner = cache_dir.join("make-runner");
    let key_file = cache_dir.join("make-runner.key");

    fn metadata_key(path: &Path) -> String {
        match fs::metadata(path) {
            Ok(m) => {
                let mtime = m.modified()
                    .ok()
                    .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                    .map(|d| d.as_nanos())
                    .unwrap_or(0);
                format!("{}:{}:{}:{}", path.display(), m.len(), mtime, m.is_file())
            }
            Err(_) => format!("{}:missing", path.display()),
        }
    }

    fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
        if let Ok(entries) = fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
                if path.is_dir() {
                    // skip build artifacts / VCS / cache
                    if name == ".git" || name == ".loi" || name == "output" || name == "target" || name == "node_modules" {
                        continue;
                    }
                    collect_files(&path, out);
                } else {
                    out.push(path);
                }
            }
        }
    }

    // Include the entry script, the compiler, the shim, every .loi file in the
    // project (so imported build helpers invalidate the cache) and every file
    // in the stdlib directory.
    let mut files = vec![script.to_path_buf(), self_path.clone(), process_shim.clone()];
    let mut project_loi = Vec::new();
    collect_files(Path::new("."), &mut project_loi);
    for p in project_loi {
        if p.extension().and_then(|e| e.to_str()) == Some("loi") {
            files.push(p);
        }
    }
    let mut stdlib_files = Vec::new();
    collect_files(&lib_dir, &mut stdlib_files);
    files.extend(stdlib_files);

    files.sort();
    files.dedup();
    let key = files
        .iter()
        .map(|p| metadata_key(p))
        .collect::<Vec<_>>()
        .join("|");

    let needs_compile = match fs::read_to_string(&key_file) {
        Ok(old) if old.trim() == key && runner.is_file() => false,
        _ => true,
    };

    if needs_compile {
        let mut compile_cmd = Command::new(&self_path);
        compile_cmd
            .arg("build")
            .arg(script)
            .arg("-o")
            .arg(&runner)
            .arg("--debug")
            .arg("--auto-c-source")
            .arg("--lib-dir")
            .arg(&lib_dir);
        if command_available("tcc") {
            compile_cmd.arg("--backend").arg("tcc");
        }
        let compile_status = compile_cmd.status();
        match compile_status {
            Ok(status) if status.success() => {}
            Ok(status) => {
                process::exit(status.code().unwrap_or(1));
            }
            Err(error) => {
                eprintln!("loi: failed to run '{}': {error}", self_path.display());
                process::exit(1);
            }
        }
        let _ = fs::write(&key_file, &key);
    }

    let run_status = Command::new(&runner)
        .env("LOI_SELF", &self_path)
        .env("LOI_TOOLCHAIN_STDLIB", &lib_dir)
        // Compatibility alias for older `build.loi` scripts.
        .env("LOI_TOOLCHAIN_LIB", &lib_dir)
        .status();
    let code = match run_status {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("loi: failed to run '{}': {error}", runner.display());
            1
        }
    };
    process::exit(code);
}

fn run_tests(paths: &[PathBuf]) {
    let self_path = env::current_exe().unwrap_or_else(|_| PathBuf::from("loi"));
    let lib_dir = toolchain_lib_dir();

    // Discover test files when none are given.
    let mut files: Vec<PathBuf> = paths.to_vec();
    if files.is_empty() {
        // Recursively collect *.loi under tests/ (any depth).
        fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        walk(&p, out);
                    } else if p.extension().and_then(|e| e.to_str()) == Some("loi") {
                        out.push(p);
                    }
                }
            }
        }
        if std::path::Path::new("tests").is_dir() {
            walk(std::path::Path::new("tests"), &mut files);
        }
        if files.is_empty() {
            // Recursively collect *_test.loi anywhere in cwd.
            fn walk_test(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
                if let Ok(entries) = fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.is_dir() {
                            // Skip the tests/ dir already handled and hidden dirs.
                            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                            if name.starts_with('.') {
                                continue;
                            }
                            walk_test(&p, out);
                        } else if let Some(name) = p.file_name().and_then(|n| n.to_str())
                            && name.ends_with("_test.loi")
                        {
                            out.push(p);
                        }
                    }
                }
            }
            walk_test(std::path::Path::new("."), &mut files);
        }
    }
    files.sort();
    if files.is_empty() {
        eprintln!("loi: no test files found (expected tests/*.loi or *_test.loi)");
        process::exit(2);
    }

    let mut total = 0usize;
    let mut failed = 0usize;
    for file in &files {
        let source = match fs::read_to_string(file) {
            Ok(s) => s,
            Err(error) => {
                eprintln!("loi: {}: {error}", file.display());
                failed += 1;
                continue;
            }
        };
        let tokens = loi::tokenize(&source, &file.display().to_string()).unwrap_or_default();
        let program = loi::parser::parse(tokens).ok();
        let mut test_names: Vec<String> = Vec::new();
        if let Some(program) = program {
            for item in &program.items {
                if let loi::ast::Item::Function(f) = item
                    && f.name.starts_with("test_")
                    && f.params.is_empty()
                {
                    test_names.push(f.name.clone());
                }
            }
        }
        if test_names.is_empty() {
            println!("{}: no test_ flows found", file.display());
            continue;
        }

        // Build a harness that calls each test flow.
        let dir = std::env::temp_dir().join(format!(
            "loi-test-{}-{}",
            std::process::id(),
            file.file_stem().and_then(|s| s.to_str()).unwrap_or("t")
        ));
        let _ = fs::remove_dir_all(&dir);
        let _ = fs::create_dir_all(&dir);
        let harness = dir.join("harness.loi");
        let abs = file
            .canonicalize()
            .unwrap_or_else(|_| file.clone());
        let mut content = String::new();
        // Built-in assertion helpers available to every test_ flow without imports.
        content.push_str("open flow assert\n    <- condition: bool\n    => i32\n{\n    if not condition {\n        print(\"assertion failed\\n\")\n        => 1\n    }\n    => 0\n}\n\n");
        // Embed the test file's source so the assertion helpers above are in
        // the same module scope as the test_ flows.
        content.push_str(&source);
        content.push_str("\n\n");
        content.push_str("open flow main\n    => i32\n{\n    mut failures: i32 <- 0\n");
        for name in &test_names {
            content.push_str(&format!("    mut r_{}: i32\n", name));
            content.push_str(&format!("    unsafe {{ r_{} = {}() }}\n", name, name));
            content.push_str(&format!(
                "    if r_{} != 0 {{\n        print(\"test {} ... FAILED\\n\")\n        failures = failures + 1\n    }} else {{\n        print(\"test {} ... ok\\n\")\n    }}\n",
                name, name, name
            ));
        }
        content.push_str("    => failures\n}\n");
        let _ = fs::write(&harness, content);

        let out = dir.join("test_bin");
        let mut cmd = Command::new(&self_path);
        cmd.arg("build")
            .arg(&harness)
            .arg("-o")
            .arg(&out)
            .arg("--debug")
            .arg("--auto-c-source");
        if let Some(ref ld) = lib_dir {
            cmd.arg("--lib-dir").arg(ld);
        }
        let build = cmd.output();
        match build {
            Ok(result) if result.status.success() => {}
            Ok(result) => {
                eprintln!(
                    "loi test: build failed for {}: {}",
                    file.display(),
                    String::from_utf8_lossy(&result.stderr)
                );
                failed += 1;
                total += test_names.len();
                let _ = fs::remove_dir_all(&dir);
                continue;
            }
            Err(error) => {
                eprintln!("loi test: could not run compiler: {error}");
                failed += 1;
                total += test_names.len();
                let _ = fs::remove_dir_all(&dir);
                continue;
            }
        }

        let run = Command::new(&out).output();
        match run {
            Ok(result) => {
                print!("{}", String::from_utf8_lossy(&result.stdout));
                let code = result.status.code().unwrap_or(1);
                if code != 0 {
                    failed += code as usize;
                }
                total += test_names.len();
            }
            Err(error) => {
                eprintln!("loi test: could not run {}: {error}", out.display());
                failed += test_names.len();
                total += test_names.len();
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    println!();
    if failed == 0 {
        println!("test result: ok. {} passed; 0 failed", total);
    } else {
        println!("test result: FAILED. {} passed; {} failed", total.saturating_sub(failed), failed);
        process::exit(1);
    }
}

fn lex(source: &str, path: &Path, diagnostics: DiagnosticOptions) {
    match loi::tokenize(source, &path.display().to_string()) {
        Ok(tokens) => {
            for token in &tokens {
                if token.kind == loi::TokenKind::Newline {
                    println!("{}:{} newline", token.line, token.column);
                } else {
                    println!(
                        "{}:{} {} '{}'",
                        token.line,
                        token.column,
                        token.kind.name(),
                        token.lexeme
                    );
                }
            }
        }
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(
                error.message,
                frontend_span(error.line, error.column, Some(error.end_column)),
            ),
            diagnostics,
        ),
    }
}

fn parse_source(source: &str, path: &Path, diagnostics: DiagnosticOptions) {
    let program = load_program(source, path, diagnostics);
    println!("{program:#?}");
}

fn format_source(source: &str, path: &Path, diagnostics: DiagnosticOptions) {
    let filename = path.display().to_string();
    let (tokens, comments) = match loi::tokenize_with_comments(source, &filename) {
        Ok(parts) => parts,
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(
                error.message,
                frontend_span(error.line, error.column, Some(error.end_column)),
            ),
            diagnostics,
        ),
    };
    let program = match loi::parse(tokens) {
        Ok(program) => program,
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(error.message, loi::Span::new(error.line, error.column)),
            diagnostics,
        ),
    };
    print!("{}", loi::format_program_with_comments(&program, &comments));
}

fn check_source(source: &str, path: &Path, diagnostics: DiagnosticOptions, lib_dirs: &[PathBuf]) {
    let (program, primary, _sources) = load_program_with_imports(source, path, diagnostics, lib_dirs, false);
    report_diagnostics(
        path,
        source,
        &loi::check_with_warnings_from(&program, &primary),
        diagnostics,
    );
}

/// Print completion candidates for a 1-based cursor position as compact JSON.
/// Completion runs on the raw source, so an unfinished buffer still yields
/// candidates and never emits compiler diagnostics into the editor's log. The
/// semantic pass uses the same loader, `ModuleView` scope and export index as
/// `check`, `build` and `semantic-info`; lexical candidates (keywords,
/// intrinsics and locals) are merged in as a fallback for incomplete code.
fn complete_source(source: &str, path: &Path, line: usize, column: usize, lib_dirs: &[PathBuf]) {
    let lexical = loi::completions(source, &path.display().to_string(), line, column);
    let semantic = load_semantic_module(source, path, lib_dirs);
    let prefix_line = prefix_to_column(source_line(source, line), column);
    let module_items = semantic_completions(
        &semantic.registry,
        semantic.primary,
        &semantic.views,
        &semantic.context,
        &prefix_line,
        path,
        &semantic.roots,
    );
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for item in module_items {
        if seen.insert(item.label.clone()) {
            items.push(item);
        }
    }
    for item in lexical {
        if !seen.insert(item.label.clone()) {
            continue;
        }
        items.push(SemanticCompletion {
            label: item.label.clone(),
            kind: item.kind,
            detail: item.detail.to_string(),
            documentation: String::new(),
            insert_text: item.label,
            source: path.display().to_string(),
            signature: String::new(),
        });
    }
    items.sort_by(|left, right| (left.kind, &left.label).cmp(&(right.kind, &right.label)));
    items.truncate(50);
    // The document path is not part of the answer, and leaving it in would make
    // identical buffers in different directories produce different JSON.
    let document = path.display().to_string();
    for item in &mut items {
        if item.source == document {
            item.source.clear();
        }
    }
    println!("{}", completion_summary_json(&items));
}

/// Print a ready-to-use LSP result for editor queries.
/// Like completion, this reads the raw buffer so an incomplete document still
/// answers editor requests without emitting compiler diagnostics.
fn lsp_info_source(
    source: &str,
    path: &Path,
    line: usize,
    column: usize,
    uri: &str,
    kind: loi::InfoKind,
    new_name: &str,
) {
    print!(
        "{}",
        loi::lsp_info_json(
            source,
            &path.display().to_string(),
            line,
            column,
            uri,
            kind,
            new_name
        )
    );
    let _ = std::io::stdout().flush();
}

#[derive(Clone)]
struct SemanticCompletion {
    label: String,
    kind: u8,
    detail: String,
    documentation: String,
    insert_text: String,
    source: String,
    signature: String,
}

fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if character.is_control() => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }
    out
}

fn json_string(value: &str) -> String {
    format!("\"{}\"", json_escape(value))
}

fn source_line(source: &str, line: usize) -> &str {
    source.lines().nth(line.saturating_sub(1)).unwrap_or("")
}

fn prefix_to_column(line: &str, column: usize) -> String {
    let chars = line.chars().collect::<Vec<_>>();
    let end = column.saturating_sub(1).min(chars.len());
    chars[..end].iter().collect()
}

fn is_ident_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

fn word_before(text: &str) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    let mut start = chars.len();
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    chars[start..].iter().collect()
}

/// Return `(alias, prefix)` for `alias::prefix` immediately before the cursor.
fn qualified_before(text: &str) -> Option<(String, String)> {
    if let Some(head) = text.strip_suffix("::") {
        let alias = word_before(head);
        if alias.is_empty() {
            return None;
        }
        return Some((alias, String::new()));
    }
    let item = word_before(text);
    if item.is_empty() {
        return None;
    }
    let head = &text[..text.len() - item.len()];
    let alias_head = head.strip_suffix("::")?;
    let alias = word_before(alias_head);
    if alias.is_empty() {
        return None;
    }
    Some((alias, item))
}

/// Like `qualified_before`, but resolves the full identifier under the cursor
/// instead of only the prefix typed so far.
fn qualified_at(text: &str, column: usize) -> Option<(String, String)> {
    let chars = text.chars().collect::<Vec<_>>();
    let index = column.saturating_sub(1).min(chars.len());
    let mut start = index;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    if start == end {
        return qualified_before(text);
    }
    let name = chars[start..end].iter().collect::<String>();
    let byte_start = chars[..start].iter().map(|ch| ch.len_utf8()).sum::<usize>();
    let head = text.get(..byte_start)?;
    let alias_head = head.strip_suffix("::")?;
    let alias = word_before(alias_head);
    if alias.is_empty() {
        return None;
    }
    Some((alias, name))
}

/// Return the import base segments and current item prefix while the user is
/// typing `import pkg::`, `import pkg::pre`, or a grouped import.
fn import_context(text: &str) -> Option<(Vec<String>, String)> {
    let trimmed = text.trim_start();
    // `open import` is the explicit re-export form, but the completion engine
    // must read the same module path for both spellings.
    let trimmed = trimmed.strip_prefix("open ").unwrap_or(trimmed);
    let rest = trimmed.strip_prefix("import")?.trim_start();
    if let Some(open_brace) = rest.rfind('{') {
        let base = rest[..open_brace].trim().trim_end_matches("::");
        let inside = rest[open_brace + 1..].split('}').next().unwrap_or("");
        let last = inside.rsplit(',').next().unwrap_or("").trim();
        let name = last.split_whitespace().next().unwrap_or("").to_string();
        let segments = base
            .split("::")
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        if segments.is_empty() {
            return None;
        }
        return Some((segments, name));
    }
    let (base, name) = rest.rsplit_once("::")?;
    let name = name.split_whitespace().next().unwrap_or("").to_string();
    let segments = base
        .trim()
        .split("::")
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if segments.is_empty() {
        return None;
    }
    Some((segments, name))
}

/// Complete an unfinished import line by appending a placeholder segment. The
/// tolerant loader skips the import because that file does not exist, while the
/// rest of the module graph stays real.
fn patch_incomplete_imports(source: &str, path: &Path) -> String {
    if parse_source_program(source, path).is_ok() {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len() + 32);
    for segment in source.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\n', '\r']);
        let trailing = &segment[line.len()..];
        let trimmed = line.trim_start();
        let is_import = trimmed.starts_with("import ") || trimmed.starts_with("open import ");
        if is_import && line.trim_end().ends_with("::") {
            out.push_str(line);
            out.push_str("__loi_editor_incomplete__");
            out.push_str(trailing);
        } else {
            out.push_str(segment);
        }
    }
    out
}

fn item_kind(item: &loi::Item) -> u8 {
    match item {
        loi::Item::Function(_) => 3,
        loi::Item::Global(_) => 5,
        loi::Item::Interface(_) | loi::Item::Opaque(_) => 7,
        loi::Item::Mark(_) | loi::Item::Choice(_) => 12,
        loi::Item::Import(_) => 8,
    }
}

fn doc_comments(source: &str, line: usize) -> String {
    let lines = source.lines().collect::<Vec<_>>();
    let end = line.saturating_sub(1).min(lines.len());
    let mut start = end;
    while start > 0 && lines[start - 1].trim_start().starts_with("///") {
        start -= 1;
    }
    let mut docs = Vec::new();
    for text in &lines[start..end] {
        if let Some(rest) = text.trim_start().strip_prefix("///") {
            docs.push(rest.trim().to_string());
        }
    }
    docs.join("\n")
}

fn type_text(ty: &loi::Type) -> String {
    loi::pretty::format_type(ty)
}

fn direction_text(direction: loi::Direction) -> &'static str {
    match direction {
        loi::Direction::In => "<-",
        loi::Direction::Out => "->",
        loi::Direction::Inout => "<->",
    }
}

fn function_detail(decl: &loi::FunctionDecl) -> (String, String, Vec<String>) {
    let visibility = if decl.visibility == loi::Visibility::Visible {
        "open"
    } else {
        "sealed"
    };
    let type_params = decl
        .type_params
        .iter()
        .map(|param| param.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    let suffix = if type_params.is_empty() {
        String::new()
    } else {
        format!("<{type_params}>")
    };
    let mut detail = format!("{visibility} flow {}{}", decl.name, suffix);
    let mut params = Vec::new();
    let mut signature_params = Vec::new();
    for param in &decl.params {
        let rendered = format!(
            "{} {}: {}{}",
            direction_text(param.direction),
            param.name,
            type_text(&param.ty),
            if param.variadic { "..." } else { "" }
        );
        detail.push('\n');
        detail.push_str("    ");
        detail.push_str(&rendered);
        params.push(rendered);
        signature_params.push(format!(
            "{} {}: {}",
            direction_text(param.direction),
            param.name,
            type_text(&param.ty)
        ));
    }
    let result = decl.return_type.as_ref().map(type_text);
    if let Some(result) = &result {
        detail.push_str("\n    => ");
        detail.push_str(result);
    }
    let signature = format!(
        "{}({}){}",
        decl.name,
        signature_params.join(", "),
        result
            .map(|value| format!(" => {value}"))
            .unwrap_or_default()
    );
    (detail, signature, params)
}

fn item_detail(item: &loi::Item) -> (String, String, Vec<String>) {
    match item {
        loi::Item::Function(decl) => function_detail(decl),
        _ => {
            let visibility = if item.visibility() == loi::Visibility::Visible {
                "open"
            } else {
                "sealed"
            };
            let name = item.declared_name().unwrap_or("");
            let detail = match item {
                loi::Item::Global(decl) => match &decl.ty {
                    Some(ty) => format!("{visibility} let {name}: {}", type_text(ty)),
                    None => format!("{visibility} let {name}"),
                },
                _ => format!("{visibility} {name}"),
            };
            (detail.clone(), detail, Vec::new())
        }
    }
}

fn lookup_export(
    primary: usize,
    views: &[ModuleView],
    context: &ResolutionContext,
    alias: &str,
    name: &str,
) -> Option<ModuleExport> {
    let target = *views.get(primary)?.aliases.get(alias)?;
    let mut candidates = context
        .exports
        .get(name)?
        .iter()
        .filter(|entry| entry.module == target && entry.visibility == loi::Visibility::Visible)
        .cloned()
        .collect::<Vec<_>>();
    candidates.sort_by_key(|entry| entry.owner);
    candidates.dedup_by(|a, b| a.owner == b.owner && a.name == b.name);
    candidates.into_iter().next()
}

/// Compact `loi complete` contract: full semantic items carry extra fields that
/// `semantic-info` needs, but the editor fallback only reads these three.
fn completion_summary_json(items: &[SemanticCompletion]) -> String {
    let mut out = String::from("[");
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"label\":");
        out.push_str(&json_string(&item.label));
        out.push_str(",\"kind\":");
        out.push_str(&item.kind.to_string());
        out.push_str(",\"detail\":");
        out.push_str(&json_string(&item.detail));
        out.push('}');
    }
    out.push(']');
    out
}

fn completion_json(items: &[SemanticCompletion]) -> String {
    let mut out = String::from("[");
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"label\":");
        out.push_str(&json_string(&item.label));
        out.push_str(",\"kind\":");
        out.push_str(&item.kind.to_string());
        out.push_str(",\"detail\":");
        out.push_str(&json_string(&item.detail));
        out.push_str(",\"documentation\":");
        out.push_str(&json_string(&item.documentation));
        out.push_str(",\"insertText\":");
        out.push_str(&json_string(&item.insert_text));
        out.push_str(",\"source\":");
        out.push_str(&json_string(&item.source));
        out.push_str(",\"signature\":");
        out.push_str(&json_string(&item.signature));
        out.push('}');
    }
    out.push(']');
    out
}

/// Library roots supplied by the editor plus the compiler installation root.
/// This keeps semantic queries independent of the document's directory while
/// still using the resolver's ordinary root precedence.
fn semantic_lib_dirs(lib_dirs: &[PathBuf]) -> Vec<PathBuf> {
    with_toolchain_lib_dirs(lib_dirs)
}

/// One tolerant load of an editor buffer through the compiler's own module
/// loader and resolver. Completion and `semantic-info` share this, so both see
/// exactly the scope, aliases, reexports and item bindings the checker sees.
struct SemanticModule {
    registry: ModuleRegistry,
    views: Vec<ModuleView>,
    context: ResolutionContext,
    primary: usize,
    roots: Vec<PathBuf>,
}

fn load_semantic_module(source: &str, path: &Path, lib_dirs: &[PathBuf]) -> SemanticModule {
    let roots = semantic_lib_dirs(lib_dirs);
    let patched = patch_incomplete_imports(source, path);
    let diagnostics = DiagnosticOptions {
        format: ErrorFormat::Human,
        color: ColorChoice::Never,
    };
    let mut registry = ModuleRegistry::default();
    let primary = load_module(
        &patched,
        path,
        diagnostics,
        &roots,
        &mut registry,
        &mut Vec::new(),
        true,
    );
    let (views, context) = build_resolution_context(&registry);
    SemanticModule {
        registry,
        views,
        context,
        primary,
        roots,
    }
}

fn package_completions(
    path: &Path,
    segments: &[String],
    prefix: &str,
    lib_dirs: &[PathBuf],
) -> Vec<SemanticCompletion> {
    let Some(root) = loi::imports::library_root(path, &segments[0], lib_dirs) else {
        return Vec::new();
    };
    let mut dir = root.join(&segments[0]);
    for segment in &segments[1..] {
        dir.push(segment);
    }
    let mut items = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return items;
    };
    for entry in entries.flatten() {
        let file = entry.path();
        if !file.is_file() || file.extension().and_then(|ext| ext.to_str()) != Some("loi") {
            continue;
        }
        let Some(name) = file.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !name.starts_with(prefix) {
            continue;
        }
        items.push(SemanticCompletion {
            label: name.to_string(),
            kind: 8,
            detail: "module".to_string(),
            documentation: String::new(),
            insert_text: name.to_string(),
            source: file.display().to_string(),
            signature: String::new(),
        });
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

/// Complete `import module::` by loading the module the resolver finds and by
/// listing its visible exports. No module or function table is hardcoded.
fn module_completions(
    path: &Path,
    segments: &[String],
    prefix: &str,
    lib_dirs: &[PathBuf],
) -> Vec<SemanticCompletion> {
    let file = if segments.len() == 1 {
        loi::imports::module_file(path, &segments[0], lib_dirs)
    } else {
        loi::imports::logical_module_file(path, segments, lib_dirs)
    };
    let Some(file) = file else {
        return Vec::new();
    };
    let Ok(source) = fs::read_to_string(&file) else {
        return Vec::new();
    };
    let diagnostics = DiagnosticOptions {
        format: ErrorFormat::Human,
        color: ColorChoice::Never,
    };
    let mut registry = ModuleRegistry::default();
    let module = load_module(
        &source,
        &file,
        diagnostics,
        lib_dirs,
        &mut registry,
        &mut Vec::new(),
        true,
    );
    let (_, context) = build_resolution_context(&registry);
    export_completions(&registry, &context, module, prefix)
}

/// Build editor items from everything a module exports visibly.
fn export_completions(
    registry: &ModuleRegistry,
    context: &ResolutionContext,
    target: usize,
    prefix: &str,
) -> Vec<SemanticCompletion> {
    let mut names = context
        .exports
        .values()
        .flatten()
        .filter(|entry| entry.module == target && entry.visibility == loi::Visibility::Visible)
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    let mut items = Vec::new();
    for name in names {
        if !name.starts_with(prefix) {
            continue;
        }
        let export = context
            .exports
            .get(&name)
            .into_iter()
            .flatten()
            .filter(|entry| entry.module == target && entry.visibility == loi::Visibility::Visible)
            .min_by_key(|entry| entry.owner);
        let Some(export) = export else {
            continue;
        };
        let Some(item) = registry.modules.get(export.owner).and_then(|module| {
            module
                .items
                .iter()
                .find(|item| item.declared_name() == Some(&name))
        }) else {
            continue;
        };
        items.push(semantic_completion(registry, export.owner, &name, item));
    }
    items
}

/// Build one editor item from a declaration the resolver found.
fn semantic_completion(
    registry: &ModuleRegistry,
    owner: usize,
    label: &str,
    item: &loi::Item,
) -> SemanticCompletion {
    let module = &registry.modules[owner];
    let (detail, signature, _) = item_detail(item);
    SemanticCompletion {
        label: label.to_string(),
        kind: item_kind(item),
        detail,
        documentation: doc_comments(&module.source, item.span().line),
        insert_text: label.to_string(),
        source: module.path.display().to_string(),
        signature,
    }
}

/// Complete an unqualified name from the module's own scope: its declarations,
/// the items it imported explicitly, and the visible exports of the modules it
/// `open`ed. A plain `import module` never contributes unqualified names.
fn scope_completions(
    registry: &ModuleRegistry,
    views: &[ModuleView],
    context: &ResolutionContext,
    primary: usize,
    prefix: &str,
) -> Vec<SemanticCompletion> {
    let Some(view) = views.get(primary) else {
        return Vec::new();
    };
    let mut wanted: Vec<(String, usize, String)> = Vec::new();
    let mut seen = HashSet::new();
    for (local, name, parent, _) in &registry.modules[primary].imported_items {
        if !seen.insert(local.clone()) {
            continue;
        }
        let owner = context
            .exports
            .get(name)
            .into_iter()
            .flatten()
            .find(|entry| entry.module == *parent && entry.visibility == loi::Visibility::Visible)
            .map(|entry| entry.owner);
        if let Some(owner) = owner {
            wanted.push((local.clone(), owner, name.clone()));
        }
    }
    for item in &registry.modules[primary].items {
        if let Some(name) = item.declared_name()
            && seen.insert(name.to_string())
        {
            wanted.push((name.to_string(), primary, name.to_string()));
        }
    }
    let mut open = view
        .open
        .iter()
        .copied()
        .filter(|owner| *owner != primary)
        .collect::<Vec<_>>();
    open.sort_unstable();
    for owner in open {
        for item in &registry.modules[owner].items {
            if item.visibility() != loi::Visibility::Visible {
                continue;
            }
            if let Some(name) = item.declared_name()
                && seen.insert(name.to_string())
            {
                wanted.push((name.to_string(), owner, name.to_string()));
            }
        }
    }
    let mut items = Vec::new();
    for (label, owner, name) in wanted {
        if !label.starts_with(prefix) {
            continue;
        }
        let Some(item) = registry.modules.get(owner).and_then(|module| {
            module
                .items
                .iter()
                .find(|item| item.declared_name() == Some(name.as_str()))
        }) else {
            continue;
        };
        items.push(semantic_completion(registry, owner, &label, item));
    }
    items
}

fn semantic_completions(
    registry: &ModuleRegistry,
    primary: usize,
    views: &[ModuleView],
    context: &ResolutionContext,
    prefix_line: &str,
    path: &Path,
    lib_dirs: &[PathBuf],
) -> Vec<SemanticCompletion> {
    if let Some((segments, name)) = import_context(prefix_line) {
        let items = package_completions(path, &segments, &name, lib_dirs);
        if !items.is_empty() {
            return items;
        }
        return module_completions(path, &segments, &name, lib_dirs);
    }
    let Some((alias, name_prefix)) = qualified_before(prefix_line) else {
        let prefix = word_before(prefix_line);
        return scope_completions(registry, views, context, primary, &prefix);
    };
    let Some(target) = views.get(primary).and_then(|view| view.aliases.get(&alias)) else {
        return Vec::new();
    };
    export_completions(registry, context, *target, &name_prefix)
}

fn active_argument(text: &str) -> usize {
    let mut depth = 0usize;
    let mut active = 0usize;
    for ch in text.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 1 => active += 1,
            _ => {}
        }
    }
    active
}

fn location_json(path: &Path, span: loi::Span) -> String {
    let uri = format!("file://{}", path.display());
    let line = span.line.saturating_sub(1);
    let character = span.column.saturating_sub(1);
    format!(
        "{{\"uri\":{},\"range\":{{\"start\":{{\"line\":{line},\"character\":{character}}},\"end\":{{\"line\":{line},\"character\":{character}}}}}}}",
        json_string(&uri)
    )
}

#[allow(clippy::too_many_arguments)]
fn semantic_info_source(
    path: &Path,
    buffer: Option<&Path>,
    line: usize,
    column: usize,
    uri: &str,
    kind: &str,
    new_name: &str,
    lib_dirs: &[PathBuf],
) {
    let source = match buffer {
        Some(buffer) => match fs::read_to_string(buffer) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", buffer.display());
                process::exit(1);
            }
        },
        None => match fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        },
    };
    let parsed = if kind == "completion" {
        None
    } else {
        Some(loi::InfoKind::parse(kind).unwrap_or(loi::InfoKind::Hover))
    };
    if parsed.is_some_and(|value| {
        !matches!(
            value,
            loi::InfoKind::Hover | loi::InfoKind::Definition | loi::InfoKind::Signature
        )
    }) {
        lsp_info_source(&source, path, line, column, uri, parsed.unwrap(), new_name);
        return;
    }

    let semantic = load_semantic_module(&source, path, lib_dirs);
    let prefix_line = prefix_to_column(source_line(&source, line), column);

    if kind == "completion" {
        let items = semantic_completions(
            &semantic.registry,
            semantic.primary,
            &semantic.views,
            &semantic.context,
            &prefix_line,
            path,
            &semantic.roots,
        );
        println!("{}", completion_json(&items));
        return;
    }

    let info_kind = parsed.unwrap();
    let call_prefix = prefix_line
        .rfind('(')
        .map(|index| prefix_line[..index].to_string());
    let full_line = source_line(&source, line);
    let qualified = qualified_at(full_line, column)
        .or_else(|| qualified_at(&prefix_line, column))
        .or_else(|| qualified_before(&prefix_line))
        .or_else(|| call_prefix.as_deref().and_then(qualified_before));
    let export = qualified.as_ref().and_then(|(alias, name)| {
        lookup_export(
            semantic.primary,
            &semantic.views,
            &semantic.context,
            alias,
            name,
        )
    });
    let Some(export) = export else {
        lsp_info_source(&source, path, line, column, uri, info_kind, new_name);
        return;
    };
    let owner = &semantic.registry.modules[export.owner];
    let Some(item) = owner
        .items
        .iter()
        .find(|item| item.declared_name() == Some(export.name.as_str()))
    else {
        lsp_info_source(&source, path, line, column, uri, info_kind, new_name);
        return;
    };
    let (detail, signature, params) = item_detail(item);
    let docs = doc_comments(&owner.source, item.span().line);
    match info_kind {
        loi::InfoKind::Hover => {
            let mut value = format!("**{}**\n\n```loi\n{detail}\n```", export.name);
            if !docs.is_empty() {
                value.push_str("\n\n");
                value.push_str(&docs);
            }
            let start_line = line.saturating_sub(1);
            let start_col = column.saturating_sub(1);
            println!(
                "{{\"contents\":{{\"kind\":\"markdown\",\"value\":{}}},\"range\":{{\"start\":{{\"line\":{start_line},\"character\":{start_col}}},\"end\":{{\"line\":{start_line},\"character\":{start_col}}}}}}}",
                json_string(&value)
            );
        }
        loi::InfoKind::Definition => {
            println!("{}", location_json(&owner.path, item.span()));
        }
        loi::InfoKind::Signature => {
            let active = active_argument(&prefix_line);
            let mut parameters = String::from("[");
            for (index, param) in params.iter().enumerate() {
                if index > 0 {
                    parameters.push(',');
                }
                parameters.push_str("{\"label\":");
                parameters.push_str(&json_string(param));
                parameters.push('}');
            }
            parameters.push(']');
            if docs.is_empty() {
                println!(
                    "{{\"signatures\":[{{\"label\":{},\"parameters\":{}}}],\"activeSignature\":0,\"activeParameter\":{active}}}",
                    json_string(&signature),
                    parameters
                );
            } else {
                println!(
                    "{{\"signatures\":[{{\"label\":{},\"documentation\":{},\"parameters\":{}}}],\"activeSignature\":0,\"activeParameter\":{active}}}",
                    json_string(&signature),
                    json_string(&docs),
                    parameters
                );
            }
        }
        _ => unreachable!(),
    }
}

#[allow(clippy::too_many_arguments)]
fn gen_source(
    source: &str,
    path: &Path,
    output: Option<&Path>,
    emit_h: Option<&Path>,
    source_map: Option<&Path>,
    emit_ir: Option<&Path>,
    emit_llvm_ir: Option<&Path>,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
) {
    let (program, primary, _sources) = load_program_with_imports(source, path, diagnostics, lib_dirs, false);
    let c_source =
        generate_checked_program(&program, &primary, path, source, source_map, diagnostics, true);
    match output {
        Some(output) => {
            ensure_distinct_output(path, output);
            if let Err(error) = fs::write(output, c_source) {
                eprintln!("loi: {}: {error}", output.display());
                process::exit(1);
            }
        }
        None => print!("{c_source}"),
    }
    if let Some(header_path) = emit_h {
        ensure_distinct_output(path, header_path);
        match loi::generate_header_named(&program, None, Some(header_path)) {
            Ok(header) => {
                if let Err(error) = fs::write(header_path, header) {
                    eprintln!("loi: {}: {error}", header_path.display());
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        }
    }
    if let Some(ir_path) = emit_ir {
        match loi::generate_ir(&program) {
            Ok(ir) => {
                if let Err(error) = fs::write(ir_path, ir) {
                    eprintln!("loi: {}: {error}", ir_path.display());
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        }
    }
    if let Some(ir_path) = emit_llvm_ir {
        ensure_distinct_output(path, ir_path);
        let source_file = path.display().to_string();
        match loi::generate_llvm_ir_with_source(
            &program,
            &std::collections::HashSet::new(),
            Some(&source_file),
            true,
        ) {
            Ok(ir) => {
                if let Err(error) = fs::write(ir_path, ir) {
                    eprintln!("loi: {}: {error}", ir_path.display());
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        }
    }
}

struct BuildRequest<'a> {
    output: Option<&'a Path>,
    obj_dir: Option<&'a Path>,
    kind: BuildKind,
    profile: Option<BuildProfile>,
    rebuild: bool,
    emit_c: Option<&'a Path>,
    emit_h: Option<&'a Path>,
    arena_size: Option<u64>,
    source_map: Option<&'a Path>,
    emit_ir: Option<&'a Path>,
    cc_flags: &'a [String],
    c_sources: &'a [PathBuf],
    auto_c_source: bool,
    lib_dirs: &'a [PathBuf],
    jobs: usize,
    unity: bool,
}

/// Simple timing collector for --timings flag.
struct Timings {
    enabled: bool,
    phases: Vec<(String, Duration)>,
    cache_hits: Vec<(String, bool)>,  // (target, hit)
    last: Instant,
}

impl Timings {
    fn new(enabled: bool) -> Self {
        Self { enabled, phases: Vec::new(), cache_hits: Vec::new(), last: Instant::now() }
    }
    fn mark(&mut self, name: &str) {
        if !self.enabled { return; }
        let now = Instant::now();
        self.phases.push((name.to_string(), now - self.last));
        self.last = now;
    }
    fn finish(&mut self, name: &str) {
        if !self.enabled { return; }
        let now = Instant::now();
        self.phases.push((name.to_string(), now - self.last));
        self.last = now;
    }
    fn record_cache_hit(&mut self, target: &str, hit: bool) {
        if !self.enabled { return; }
        self.cache_hits.push((target.to_string(), hit));
    }
    fn print(&self) {
        if !self.enabled { return; }
        let total: Duration = self.phases.iter().map(|(_, d)| *d).sum();
        eprintln!("
=== Build Timings ===");
        for (name, dur) in &self.phases {
            let pct = if total.as_nanos() > 0 { dur.as_nanos() as f64 / total.as_nanos() as f64 * 100.0 } else { 0.0 };
            eprintln!("  {:>25}: {:>8.3}s ({:5.1}%)", name, dur.as_secs_f64(), pct);
        }
        eprintln!("  {:>25}: {:>8.3}s (100.0%)", "TOTAL", total.as_secs_f64());
        if !self.cache_hits.is_empty() {
            eprintln!();
            eprintln!("=== Cache Hits ===");
            for (target, hit) in &self.cache_hits {
                eprintln!("  {}: {}", target, if *hit { "HIT" } else { "MISS" });
            }
            let hits = self.cache_hits.iter().filter(|(_, h)| *h).count();
            let total_cache = self.cache_hits.len();
            eprintln!("  Cache hit rate: {}/{} ({:.1}%)", hits, total_cache, hits as f64 / total_cache as f64 * 100.0);
        }
    }
}


/// Unity build: merge all sources into a single translation unit for fast clean builds.
fn build_unity(
    paths: &[PathBuf],
    primary_path: &Path,
    output: Option<&Path>,
    kind: BuildKind,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    c_sources: &[PathBuf],
    auto_c_source: bool,
    arena_size: Option<u64>,
    lib_dirs: &[PathBuf],
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    // Load all modules into a single program
    let mut registry = ModuleRegistry::default();
    let mut all_sources = String::new();
    for input_path in paths {
        let source = match fs::read_to_string(input_path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        };
        all_sources.push_str(&source);
        all_sources.push_str("\n");
        load_module(
            &source,
            input_path,
            diagnostics,
            lib_dirs,
            &mut registry,
            &mut Vec::new(),
            false,
        );
        if let Some(&id) = registry.by_path.get(&canonical_key(input_path)) {
            registry.roots.push(id);
        }
    }
    let (merged_items, _) = resolve_and_flatten(&registry, diagnostics);
    let mut merged = loi::Program { items: merged_items };
    loi::monomorphize::monomorphize(&mut merged);
    loi::optimize::optimize_program(&mut merged);
    timings.mark("resolve+check");

    // Check the merged program
    let primary_source = fs::read_to_string(primary_path).unwrap_or_default();
    let primary_id = registry.by_path.get(&canonical_key(primary_path)).copied().unwrap_or(0);
    let primary = loi::Program { items: registry.modules[primary_id].items.clone() };
    report_diagnostics(
        primary_path,
        &primary_source,
        &loi::check_with_warnings_from(&merged, &primary),
        diagnostics,
    );
    timings.mark("check");

    // Generate C for the whole program
    let c_source = match loi::generate_c(&merged, None) {
        Ok(c_source) => c_source,
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    };
    timings.mark("codegen");

    // Collect extern flows and link sources
    let extern_flows = collect_extern_flows(&all_sources, primary_path, lib_dirs);
    let link_sources = with_auto_c_sources(c_sources, auto_c_source, &extern_flows, lib_dirs, diagnostics);

    let output_path = output.map(Path::to_path_buf).unwrap_or_else(|| kind.default_output(primary_path));
    ensure_distinct_output(primary_path, &output_path);

    let compiler = Tool::from_env("CC", "cc");
    let archiver = (kind == BuildKind::Library).then(|| Tool::from_env("AR", "ar"));
    let profile_flag = profile.map(|p| p.cc_flag());
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));

    // Write C source
    let c_path = temporary_c_path();
    if let Err(error) = fs::write(&c_path, &c_source) {
        eprintln!("loi: {}: {error}", c_path.display());
        process::exit(1);
    }

    // Compile and link
    timings.mark("compile+link");
    let success = match kind {
        BuildKind::Exe => {
            let exe_link_context = LinkContext {
                extern_flows: extern_flows.clone(),
                options: diagnostics,
            };
            compile_c(
                &compiler,
                profile,
                cc_flags,
                arena_flag.as_deref(),
                &output_path,
                &c_path,
                &link_sources,
                false,
                Some(&exe_link_context),
            )
        }
        BuildKind::Object => compile_c(
            &compiler,
            profile,
            cc_flags,
            arena_flag.as_deref(),
            &output_path,
            &c_path,
            &[],
            true,
            None,
        ),
        BuildKind::Library => build_library(
            &compiler,
            archiver.as_ref().expect("archiver is configured for libraries"),
            profile,
            cc_flags,
            arena_flag.as_deref(),
            &output_path,
            &c_path,
            &link_sources,
        ),
    };
    if !success {
        process::exit(1);
    }
    let _ = fs::remove_file(&c_path);
    timings.record_cache_hit(&output_path.display().to_string(), false);
    timings.finish("done");
}


fn clean_source(options: &Options) {
    let primary_path = options.paths.first().expect("path should exist");

    // Single-file: use stamp-based cleaning (only remove default artifacts
    // that have a stamp, plus any explicit -o output).
    if options.paths.len() == 1 {
        let targets = match options.output.as_deref() {
            Some(output) => {
                ensure_distinct_output(primary_path, output);
                vec![output.to_path_buf()]
            }
            None => [BuildKind::Exe, BuildKind::Object, BuildKind::Library]
                .into_iter()
                .map(|kind| kind.default_output(primary_path))
                .filter(|output| build_stamp_path(output).is_file())
                .collect(),
        };

        for output in targets {
            let stamp = build_stamp_path(&output);
            if let Some(retained_c) = stamp_retained_c(&stamp)
                && retained_c.as_path() != primary_path
                && retained_c != output
            {
                remove_build_artifact(&retained_c);
            }
            remove_build_artifact(&output);
            remove_build_artifact(&stamp);
        }
        return;
    }

    // Multi-file: remove object files next to each source, plus the explicit
    // -o output if given.
    let mut targets = Vec::new();
    if let Some(output) = options.output.as_deref() {
        ensure_distinct_output(primary_path, output);
        targets.push(output.to_path_buf());
    }
    for input_path in &options.paths {
        let object_path = input_path.with_extension("o");
        if object_path.is_file() {
            targets.push(object_path);
        }
    }

    for target in targets {
        remove_build_artifact(&target);
    }
}

fn remove_build_artifact(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            eprintln!("loi: {}: {error}", path.display());
            process::exit(1);
        }
    }
}

/// Compile the scalar subset through textual LLVM IR. This path is opt-in:
/// `build --backend llvm` stays separate from the C11 production pipeline and
/// deliberately shares neither its incremental stamp nor its C-only options.
fn build_llvm_source(
    options: &Options,
    input_path: &Path,
    source: &str,
    diagnostics: DiagnosticOptions,
    target: loi::LlvmTarget,
) {
    // Use multi-object pipeline for multiple files or when --obj-dir is specified.
    if options.paths.len() > 1 || options.obj_dir.is_some() {
        build_llvm_multifile(options, input_path, diagnostics, target);
        return;
    }

    let reject = |message: &str| -> ! {
        eprintln!("loi: LLVM backend {message}");
        process::exit(2);
    };

    if options.build_kind != BuildKind::Exe {
        reject("supports only executable builds");
    }
    if options.emit_c.is_some() {
        reject("does not support '--emit-c'");
    }
    if options.emit_h.is_some() {
        reject("does not support '--emit-h'");
    }
    if options.emit_ir.is_some() {
        reject("does not support '--emit-ir'");
    }
    if options.emit_llvm_ir.is_some() {
        reject("does not support '--emit-llvm-ir'");
    }
    if options.arena_size.is_some() {
        reject("does not support '--arena-size'");
    }
    if options.source_map.is_some() {
        reject("does not support '--source-map'");
    }
    let (program, primary, _sources) =
        load_program_with_imports(source, input_path, diagnostics, &options.lib_dirs, false);
    report_diagnostics(
        input_path,
        source,
        &loi::check_with_warnings_from(&program, &primary),
        diagnostics,
    );
    let extern_flows = collect_extern_flows(source, input_path, &options.lib_dirs);
    let link_sources = with_auto_c_sources(
        &options.c_sources,
        options.auto_c_source,
        &extern_flows,
        &options.lib_dirs,
        diagnostics,
    );
    let provided_symbols = loi::helper_symbols_in_c_sources(&link_sources);
    let source_file = input_path.display().to_string();
    let ir = match loi::generate_llvm_ir_with_source_target(
        &program,
        &provided_symbols,
        Some(&source_file),
        options.profile.is_none() || options.profile.map(|p| p.is_debug()).unwrap_or(true),
        target,
    ) {
        Ok(ir) => ir,
        Err(error) => {
            eprintln!("loi: {}: {error}", input_path.display());
            process::exit(1);
        }
    };

    let output_path = options
        .output
        .clone()
        .unwrap_or_else(|| BuildKind::Exe.default_output(input_path));
    ensure_distinct_output(input_path, &output_path);

    let ir_path = temporary_path("ll");
    if let Err(error) = fs::write(&ir_path, ir) {
        eprintln!("loi: {}: {error}", ir_path.display());
        process::exit(1);
    }

    let compiler = Tool::from_env("CC", "clang");
    let mut command = compiler.command();
    command.arg("-Wno-override-module");
    if target == loi::LlvmTarget::Native {
        command.arg("-std=c11");
        command.arg("-D_GNU_SOURCE");
        command.arg("-D_DEFAULT_SOURCE");
        command.arg("-I/usr/lib/gcc/x86_64-linux-gnu/13/include");
        command.arg("-I").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/tools/bindgen/include"));
        command.arg("-I").arg(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/sokol"));
        command.arg("-include").arg("string.h");
        command.arg("-include").arg("stddef.h");
        command.arg("-include").arg("stdbool.h");
    } else {
        command.arg("--target=wasm32-wasi");
        if let Ok(sysroot) = std::env::var("WASI_SYSROOT") {
            command.arg(format!("--sysroot={sysroot}"));
        }
        command.arg("-std=c11");
    }
    if let Some(profile) = options.profile {
        command.arg(profile.cc_flag());
    }
    command.arg("-x").arg("ir").arg(&ir_path);
    // Reset the input language so user-supplied object or source files in
    // --cc-flag are not parsed as LLVM IR.
    command.arg("-x").arg("none");
    for source in &link_sources {
        command.arg(source);
    }
    let has_sokol = link_sources.iter().any(|p| {
        p.to_string_lossy().to_lowercase().contains("sokol")
    });
    if has_sokol && target == loi::LlvmTarget::Native {
        command.arg("-DSOKOL_IMPL");
        command.arg("-D_POSIX_C_SOURCE=199309L");
        command.arg("-DSOKOL_GLCORE");
    }
    command.arg("-o").arg(&output_path);
    for flag in &options.cc_flags {
        command.arg(flag);
    }
    if target == loi::LlvmTarget::Native {
        command.arg("-lm");
    }
    let success = run_tool(&compiler, "LLVM compiler", &mut command);
    let _ = fs::remove_file(&ir_path);
    if !success {
        process::exit(1);
    }
}

/// Multi-file LLVM build: check the merged program once, then emit one
/// LLVM IR module per input, compile each to an object file, and link.
fn build_llvm_multifile(options: &Options, primary_path: &Path, diagnostics: DiagnosticOptions, target: loi::LlvmTarget) {
    let reject = |message: &str| -> ! {
        eprintln!("loi: LLVM backend {message}");
        process::exit(2);
    };

    // Multi-file restrictions (some may be lifted in the future).
    if options.build_kind != BuildKind::Exe {
        reject("supports only executable builds");
    }
    if options.emit_c.is_some() {
        reject("does not support '--emit-c'");
    }
    if options.emit_h.is_some() {
        reject("does not support '--emit-h'");
    }
    if options.emit_ir.is_some() {
        reject("does not support '--emit-ir'");
    }
    if options.emit_llvm_ir.is_some() {
        reject("does not support '--emit-llvm-ir'");
    }
    if options.arena_size.is_some() {
        reject("does not support '--arena-size'");
    }
    if options.source_map.is_some() {
        reject("does not support '--source-map'");
    }
    if options.auto_c_source {
        reject("does not support '--auto-c-source'");
    }

    let obj_dir = options.obj_dir.clone().unwrap_or_else(|| {
        // Create a temporary object directory for this build.
        std::env::temp_dir().join(format!(
            "loi-llvm-obj-{}-{}",
            std::process::id(),
            std::fs::read_dir(std::env::temp_dir())
                .map(|mut d| d.next().is_some() as usize)
                .unwrap_or(0)
        ))
    });

    if let Err(error) = fs::create_dir_all(&obj_dir) {
        eprintln!("loi: {}: {error}", obj_dir.display());
        process::exit(1);
    }

    // Phase 1: Load all modules and track ownership per input file.
    let mut registry = ModuleRegistry::default();
    let mut seen_inputs = HashSet::new();
    let mut roots: Vec<(PathBuf, HashSet<usize>, String)> = Vec::new();
    for input_path in &options.paths {
        if !seen_inputs.insert(canonical_key(input_path)) {
            continue;
        }
        let source = match fs::read_to_string(input_path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        };
        let before = registry.modules.len();
        load_module(
            &source,
            input_path,
            diagnostics,
            &options.lib_dirs,
            &mut registry,
            &mut Vec::new(),
            false,
        );
        if let Some(&id) = registry.by_path.get(&canonical_key(input_path)) {
            registry.roots.push(id);
        }
        let owned = (before..registry.modules.len()).collect::<HashSet<usize>>();
        roots.push((input_path.clone(), owned, source));
    }

    let (merged_items, names_by_module) = resolve_and_flatten(&registry, diagnostics);
    let mut units: Vec<(PathBuf, HashSet<String>, String)> = Vec::new();
    for (input_path, owned, source) in &roots {
        let defined = owned
            .iter()
            .filter_map(|id| names_by_module.get(id))
            .flatten()
            .cloned()
            .collect();
        units.push((input_path.clone(), defined, source.clone()));
    }
    let merged = loi::Program {
        items: merged_items,
    };
    // Monomorphization creates declarations such as `ident__i32` after the
    // per-module name lists above are built. Map each instance back to its
    // template so the translation unit owning the template also defines the
    // instance; otherwise multi-object links see undefined symbols.
    let (_, _, instance_bases) = loi::monomorphize_with_instances(&merged);
    let primary_source = units
        .iter()
        .find(|(input, _, _)| input == primary_path)
        .map(|(_, _, source)| source.as_str())
        .unwrap_or("");
    let primary_id = registry
        .by_path
        .get(&canonical_key(primary_path))
        .copied()
        .unwrap_or(0);
    let primary = loi::Program {
        items: registry.modules[primary_id].items.clone(),
    };
    report_diagnostics(
        primary_path,
        primary_source,
        &loi::check_with_warnings_from(&merged, &primary),
        diagnostics,
    );

    let extern_flows = collect_extern_flows_from_units(&units, &options.lib_dirs);
    let link_sources = with_auto_c_sources(
        &options.c_sources,
        false, // auto_c_source is rejected above
        &extern_flows,
        &options.lib_dirs,
        diagnostics,
    );

    let compiler = Tool::from_env("CC", "clang");
    let mut object_files = Vec::new();
    let mut object_stems: HashMap<String, usize> = HashMap::new();

    // Emit IR and compile objects. Independent units are compiled in parallel.
    struct LlvmJob {
        input_path: PathBuf,
        object_path: PathBuf,
        ir_path: PathBuf,
    }
    let mut jobs: Vec<LlvmJob> = Vec::new();
    for (input_path, defined, _source) in &units {
        let mut unit_defined = defined.clone();
        for (instance, base) in &instance_bases {
            if defined.contains(base) {
                unit_defined.insert(instance.clone());
            }
        }
        let provided_symbols = loi::helper_symbols_in_c_sources(&options.c_sources);
        let ir = match loi::generate_llvm_ir_with_subset(
            &merged,
            &provided_symbols,
            Some(&unit_defined),
            Some(&input_path.display().to_string()),
            options.profile != Some(BuildProfile::Release),
            target,
        ) {
            Ok(ir) => ir,
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        };

        let base_stem = input_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("output")
            .to_string();
        let stem = {
            let count = object_stems.entry(base_stem.clone()).or_insert(0);
            let chosen = if *count == 0 {
                base_stem
            } else {
                format!("{base_stem}-{}", *count + 1)
            };
            *count += 1;
            chosen
        };
        let object_path = obj_dir.join(format!("{stem}.o"));
        ensure_distinct_output(input_path, &object_path);

        let ir_path = temporary_path("ll");
        if let Err(error) = fs::write(&ir_path, ir) {
            eprintln!("loi: {}: {error}", ir_path.display());
            process::exit(1);
        }
        jobs.push(LlvmJob { input_path: input_path.clone(), object_path, ir_path });
    }

    let profile = options.profile;
    let jobs_n = std::thread::available_parallelism().map(|n| n.get()).unwrap_or(1).max(1);
    let mut handles = Vec::new();
    for chunk in jobs.chunks((jobs.len() + jobs_n - 1) / jobs_n.max(1)) {
        let chunk: Vec<LlvmJob> = chunk.iter().map(|j| LlvmJob { input_path: j.input_path.clone(), object_path: j.object_path.clone(), ir_path: j.ir_path.clone() }).collect();
        let compiler = compiler.clone();
        handles.push(std::thread::spawn(move || {
            for job in chunk {
                let mut command = compiler.command();
                command.arg("-Wno-override-module");
                if target == loi::LlvmTarget::Native {
                    command.arg("-std=c11");
                } else {
                    command.arg("--target=wasm32-wasi");
                    if let Ok(sysroot) = std::env::var("WASI_SYSROOT") { command.arg(format!("--sysroot={sysroot}")); }
                }
                if let Some(profile) = profile {
                    command.arg(profile.cc_flag());
                }
                command
                    .arg("-c")
                    .arg("-x")
                    .arg("ir")
                    .arg("-o")
                    .arg(&job.object_path)
                    .arg(&job.ir_path);
                if !run_tool(&compiler, "LLVM compiler", &mut command) {
                    let _ = fs::remove_file(&job.ir_path);
                    return Err(job.input_path);
                }
                let _ = fs::remove_file(&job.ir_path);
            }
            Ok(())
        }));
    }
    let mut failed = false;
    for h in handles {
        match h.join() {
            Ok(Ok(())) => {}
            Ok(Err(path)) => { eprintln!("loi: failed to compile {}", path.display()); failed = true; }
            Err(_) => { eprintln!("loi: compiler worker panicked"); failed = true; }
        }
    }
    if failed { process::exit(1); }
    for job in &jobs {
        object_files.push(job.object_path.clone());
    }

    // Link the object files.
    let output_path = options
        .output
        .clone()
        .unwrap_or_else(|| BuildKind::Exe.default_output(primary_path));
    ensure_distinct_output(primary_path, &output_path);

    let mut command = compiler.command();
    if target != loi::LlvmTarget::Native {
        command.arg("--target=wasm32-wasi");
        if let Ok(sysroot) = std::env::var("WASI_SYSROOT") { command.arg(format!("--sysroot={sysroot}")); }
    }
    if let Some(profile) = options.profile {
        command.arg(profile.cc_flag());
    }
    for flag in &options.cc_flags {
        command.arg(flag);
    }
    for obj in &object_files {
        command.arg(obj);
    }
    for source in &link_sources {
        command.arg(source);
    }
    command.arg("-o").arg(&output_path);
    if target == loi::LlvmTarget::Native {
        command.arg("-lm");
    }
    let success = run_tool(&compiler, "LLVM linker", &mut command);

    // Clean up temporary object directory if we created it.
    if options.obj_dir.is_none() {
        let _ = fs::remove_dir_all(&obj_dir);
    }

    if !success {
        process::exit(1);
    }
}

fn build_source(
    paths: &[PathBuf],
    primary_path: &Path,
    request: BuildRequest<'_>,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    let BuildRequest {
        output,
        obj_dir,
        kind,
        profile,
        rebuild,
        emit_c,
        emit_h,
        arena_size,
        source_map,
        emit_ir,
        cc_flags,
        c_sources,
        auto_c_source,
        lib_dirs,
        jobs,
        unity,
    } = request;

    if (!c_sources.is_empty() || auto_c_source) && kind == BuildKind::Object {
        eprintln!(
            "loi: {} cannot be combined with '--emit obj'",
            link_flag_names(c_sources, auto_c_source)
        );
        process::exit(2);
    }

    let compiler = Tool::from_env("CC", "cc");
    let archiver = (kind == BuildKind::Library).then(|| Tool::from_env("AR", "ar"));
    let profile_flag = profile.map(|p| p.cc_flag());
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));

    // Single-file build with retain/rebuild support uses the stamp-based
    // incremental logic. An explicit object directory opts into the
    // multi-object pipeline even for one source, so build scripts get the same
    // path for one file and many files.
    timings.mark("resolve+check");

    // Unity build: emit single C file for all inputs (fast clean builds, no incremental)
    if unity && paths.len() > 1 {
        return build_unity(paths, primary_path, output, kind, profile, cc_flags, c_sources, auto_c_source, arena_size, lib_dirs, diagnostics, timings);
    }

    if paths.len() == 1 && obj_dir.is_none() {
        let input_path = &paths[0];
        let source = match fs::read_to_string(input_path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        };

        let (program, primary, loi_sources) =
            load_program_with_imports(&source, input_path, diagnostics, lib_dirs, false);
        let c_source = generate_checked_program(
            &program,
            &primary,
            input_path,
            &source,
            source_map,
            diagnostics,
            profile.is_none() || profile.map(|p| p.is_debug()).unwrap_or(true),
        );
        let extern_flows = collect_extern_flows(&source, input_path, lib_dirs);
        let link_sources = with_auto_c_sources(
            c_sources,
            auto_c_source,
            &extern_flows,
            lib_dirs,
            diagnostics,
        );
        let output_path = output
            .map(Path::to_path_buf)
            .unwrap_or_else(|| kind.default_output(input_path));
        ensure_distinct_output(input_path, &output_path);
        if let Some(emit_c) = emit_c {
            ensure_distinct_output(input_path, emit_c);
            if emit_c == output_path {
                eprintln!(
                    "loi: generated C path and build output must differ ('{}')",
                    output_path.display()
                );
                process::exit(2);
            }
        }
        if let Some(emit_h) = emit_h {
            ensure_distinct_output(input_path, emit_h);
            if emit_h == output_path {
                eprintln!(
                    "loi: header path and build output must differ ('{}')",
                    output_path.display()
                );
                process::exit(2);
            }
        }

        let fingerprint = build_fingerprint(
            &loi_sources,
            &compiler,
            archiver.as_ref(),
            kind,
            profile,
            cc_flags,
            &link_sources,
            arena_size,
        );
        let stamp_path = build_stamp_path(&output_path);
        let retained_c_exists = match emit_c {
            Some(emit_c) => emit_c.is_file(),
            None => true,
        };
        let up_to_date = !rebuild
            && output_path.is_file()
            && retained_c_exists
            && stamp_matches(&stamp_path, &fingerprint, emit_c);

        timings.record_cache_hit(&output_path.display().to_string(), up_to_date);

        let (c_path, temporary) = match emit_c {
            Some(emit_c) => (emit_c.to_path_buf(), false),
            None => (temporary_c_path(), true),
        };

        if (!temporary || !up_to_date)
            && let Err(error) = fs::write(&c_path, &c_source)
        {
            eprintln!("loi: {}: {error}", c_path.display());
            process::exit(1);
        }

        // Emit the header file if requested.
        if let Some(header_path) = emit_h {
            match loi::generate_header_named(&program, None, Some(header_path)) {
                Ok(header) => {
                    if let Err(error) = fs::write(header_path, &header) {
                        eprintln!("loi: {}: {error}", header_path.display());
                        process::exit(1);
                    }
                }
                Err(error) => {
                    eprintln!("loi: {}: {error}", input_path.display());
                    process::exit(1);
                }
            }
        }

        // Emit IR if requested.
        if let Some(ir_path) = emit_ir {
            match loi::generate_ir(&program) {
                Ok(ir) => {
                    if let Err(error) = fs::write(ir_path, ir) {
                        eprintln!("loi: {}: {error}", ir_path.display());
                        process::exit(1);
                    }
                }
                Err(error) => {
                    eprintln!("loi: {}: {error}", input_path.display());
                    process::exit(1);
                }
            }
        }

        if up_to_date {
            return;
        }

        let exe_link_context;
        let success = match kind {
            BuildKind::Exe => {
                exe_link_context = LinkContext {
                    extern_flows: extern_flows.clone(),
                    options: diagnostics,
                };
                compile_c(
                    &compiler,
                    profile,
                    cc_flags,
                    arena_flag.as_deref(),
                    &output_path,
                    &c_path,
                    &link_sources,
                    false,
                    Some(&exe_link_context),
                )
            }
            BuildKind::Object => {
                timings.mark("compile");
                compile_c(
                    &compiler,
                    profile,
                    cc_flags,
                    arena_flag.as_deref(),
                    &output_path,
                    &c_path,
                    &[],
                    true,
                    None,
                )
            }
            BuildKind::Library => build_library(
                &compiler,
                archiver
                    .as_ref()
                    .expect("archiver is configured for libraries"),
                profile,
                cc_flags,
                arena_flag.as_deref(),
                &output_path,
                &c_path,
                &link_sources,
            ),
        };
        timings.mark("link");
        if !success {
            process::exit(1);
        }

        timings.finish("done");
        if temporary {
            let _ = fs::remove_file(&c_path);
        }

        let _ = fs::write(&stamp_path, stamp_contents(&fingerprint, emit_c));
        return;
    }

    // ------------------------------------------------------------------
    // Multi-object build: check the merged program once, then compile one
    // translation unit per input (with imported items folded into the first
    // unit that pulls them in) and link the objects.
    // ------------------------------------------------------------------

    if let Some(dir) = obj_dir
        && let Err(error) = fs::create_dir_all(dir)
    {
        eprintln!("loi: {}: {error}", dir.display());
        process::exit(1);
    }
    let mut object_stems: HashMap<String, usize> = HashMap::new();

    let mut registry = ModuleRegistry::default();
    let mut seen_inputs = HashSet::new();
    let mut roots: Vec<(PathBuf, HashSet<usize>, String)> = Vec::new();
    for input_path in paths {
        if !seen_inputs.insert(canonical_key(input_path)) {
            continue;
        }
        let source = match fs::read_to_string(input_path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        };
        let before = registry.modules.len();
        load_module(
            &source,
            input_path,
            diagnostics,
            lib_dirs,
            &mut registry,
            &mut Vec::new(),
            false,
        );
        // Only the unit that first loaded a module defines its symbols. Later
        // roots see the same module as an external prototype, as before.
        if let Some(&id) = registry.by_path.get(&canonical_key(input_path)) {
            registry.roots.push(id);
        }
        let owned = (before..registry.modules.len()).collect::<HashSet<usize>>();
        roots.push((input_path.clone(), owned, source));
    }
    let (merged_items, names_by_module) = resolve_and_flatten(&registry, diagnostics);
    let mut units: Vec<(PathBuf, HashSet<String>, String)> = Vec::new();
    for (input_path, owned, source) in &roots {
        let defined = owned
            .iter()
            .filter_map(|id| names_by_module.get(id))
            .flatten()
            .cloned()
            .collect();
        units.push((input_path.clone(), defined, source.clone()));
    }
    let merged = loi::Program {
        items: merged_items,
    };
    // Monomorphization creates declarations such as `ident__i32` after the
    // per-module name lists above are built. Map each instance back to its
    // template so the translation unit owning the template also defines the
    // instance; otherwise multi-object links see undefined symbols.
    let (_, _, instance_bases) = loi::monomorphize_with_instances(&merged);
    let primary_source = units
        .iter()
        .find(|(input, _, _)| input == primary_path)
        .map(|(_, _, source)| source.as_str())
        .unwrap_or("");
    let primary_id = registry
        .by_path
        .get(&canonical_key(primary_path))
        .copied()
        .unwrap_or(0);
    let primary = loi::Program {
        items: registry.modules[primary_id].items.clone(),
    };
    timings.mark("resolve+check");
    report_diagnostics(
        primary_path,
        primary_source,
        &loi::check_with_warnings_from(&merged, &primary),
        diagnostics,
    );

    let extern_flows = collect_extern_flows_from_units(&units, lib_dirs);
    let link_sources = with_auto_c_sources(
        c_sources,
        auto_c_source,
        &extern_flows,
        lib_dirs,
        diagnostics,
    );

    timings.mark("codegen");
    
    // Prepare compilation jobs
    struct CompileJob {
        input_path: PathBuf,
        c_source: String,
        object_path: PathBuf,
        header_path: PathBuf,
        c_path: PathBuf,
    }
    let mut jobs_list: Vec<CompileJob> = Vec::new();
    for (input_path, defined, _source) in &units {
        let mut unit_defined = defined.clone();
        for (instance, base) in &instance_bases {
            if defined.contains(base) {
                unit_defined.insert(instance.clone());
            }
        }
        let c_source = match loi::generate_c_subset(&merged, source_map, &unit_defined) {
            Ok(c_source) => c_source,
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        };

        let base_stem = input_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("output")
            .to_string();
        let stem = match obj_dir {
            Some(_) => {
                let count = object_stems.entry(base_stem.clone()).or_insert(0);
                let chosen = if *count == 0 {
                    base_stem
                } else {
                    format!("{base_stem}-{}", *count + 1)
                };
                *count += 1;
                chosen
            }
            None => base_stem,
        };
        let (object_path, header_path) = match obj_dir {
            Some(dir) => (dir.join(format!("{stem}.o")), dir.join(format!("{stem}.h"))),
            None => (
                input_path.with_extension("o"),
                input_path.with_extension("h"),
            ),
        };
        ensure_distinct_output(input_path, &object_path);

        let c_path = temporary_c_path();

        ensure_distinct_output(input_path, &header_path);
        match loi::generate_header_named(&merged, None, Some(header_path.as_path())) {
            Ok(header) => {
                if let Err(error) = fs::write(&header_path, &header) {
                    eprintln!("loi: {}: {error}", header_path.display());
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        }

        jobs_list.push(CompileJob {
            input_path: input_path.clone(),
            c_source,
            object_path,
            header_path,
            c_path,
        });
    }

    // Run compilation in parallel
    let compile_start = Instant::now();
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    let jobs_count = jobs;
    let profile_flag = profile.map(|p| p.cc_flag());
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));
    
    // Split jobs into chunks for each thread
    let chunk_size = (jobs_list.len() + jobs_count - 1) / jobs_count.max(1);
    let mut handles = Vec::new();
    for chunk in jobs_list.chunks(chunk_size) {
        let chunk: Vec<CompileJob> = chunk.iter().map(|j| CompileJob {
            input_path: j.input_path.clone(),
            c_source: j.c_source.clone(),
            object_path: j.object_path.clone(),
            header_path: j.header_path.clone(),
            c_path: j.c_path.clone(),
        }).collect();
        let compiler = compiler.clone();
        let cc_flags = cc_flags.to_vec();
        let profile_flag = profile_flag.clone();
        let arena_flag = arena_flag.clone();
        let tx = tx.clone();
        handles.push(std::thread::spawn(move || {
            for job in chunk {
                // Write C source
                if let Err(error) = fs::write(&job.c_path, &job.c_source) {
                    let _ = tx.send(Err(format!("loi: {}: {error}", job.c_path.display())));
                    return;
                }
                
                // Compile
                let mut command = compiler.command();
                command.arg("-std=c11");
                if let Some(flag) = &profile_flag {
                    command.arg(flag);
                }
                if let Some(flag) = &arena_flag {
                    command.arg(flag);
                }
                for flag in &cc_flags {
                    command.arg(flag);
                }
                command.arg("-c").arg("-o").arg(&job.object_path).arg(&job.c_path);
                if !run_tool(&compiler, "C compiler", &mut command) {
                    let _ = tx.send(Err(format!("loi: failed to compile {}", job.input_path.display())));
                    return;
                }
                let _ = fs::remove_file(&job.c_path);
                let _ = tx.send(Ok(job.object_path));
            }
        }));
    }
    drop(tx);
    
    let mut object_files = Vec::new();
    let mut failed = false;
    for result in rx {
        match result {
            Ok(obj) => object_files.push(obj),
            Err(e) => { eprintln!("{e}"); failed = true; }
        }
    }
    for h in handles {
        let _ = h.join();
    }
    if failed {
        process::exit(1);
    }

    let compile_dur = compile_start.elapsed();
    if timings.enabled {
        timings.phases.push(("compile".to_string(), compile_dur));
    }

    if kind == BuildKind::Library && !link_sources.is_empty() {
        eprintln!(
            "loi: {} is not supported by multi-file library builds",
            link_flag_names(c_sources, auto_c_source)
        );
        process::exit(2);
    }

    match kind {
        BuildKind::Exe => {
            let output_path = output
                .map(Path::to_path_buf)
                .expect("multi-file exe requires -o");
            ensure_distinct_output(primary_path, &output_path);

            let mut command = compiler.command();
            command.arg("-std=c11");
            if let Some(flag) = &profile_flag {
                command.arg(flag);
            }
            if let Some(flag) = &arena_flag {
                command.arg(flag);
            }
            command.arg("-o").arg(&output_path);
            for obj in &object_files {
                command.arg(obj);
            }
            for source in &link_sources {
                command.arg(source);
            }
            // Linker inputs (notably `-l` flags) must follow the objects.
            for flag in cc_flags {
                command.arg(flag);
            }
            command.arg("-lm");
            let link_context = LinkContext {
                extern_flows: extern_flows.clone(),
                options: diagnostics,
            };
            if !run_c_link(&compiler, &mut command, &link_context) {
                process::exit(1);
            }
            timings.mark("link");
        }
        BuildKind::Object => {
            // One object per input was written to the object directory (or
            // beside its source when --obj-dir was not given).
        }
        BuildKind::Library => {
            let output_path = output
                .map(Path::to_path_buf)
                .expect("multi-file lib requires -o");
            ensure_distinct_output(primary_path, &output_path);
            let Some(archiver) = archiver.as_ref() else {
                eprintln!("loi: archiver not configured");
                process::exit(1);
            };
            let archived = {
                let mut command = archiver.command();
                command.arg("rcs").arg(&output_path);
                for obj in &object_files {
                    command.arg(obj);
                }
                run_tool(archiver, "archiver", &mut command)
            };
            if !archived {
                process::exit(1);
            }
            timings.mark("link");
        }
    }
    timings.finish("done");
}

/// An `extern flow` declaration emitted by the C backend as a foreign symbol.
#[derive(Clone)]
struct ExternFlow {
    c_symbol: String,
    display_name: String,
    file: String,
    source: String,
    span: loi::Span,
    help: String,
}

/// The data needed to translate linker undefined-symbol errors back into
/// diagnostics on Loi `extern flow` declarations.
struct LinkContext {
    extern_flows: Vec<ExternFlow>,
    options: DiagnosticOptions,
}

/// Collect every `extern flow` in `source` and in the files it imports,
/// keeping the source text and file name of each declaration so diagnostics can
/// point at the right file even when it was imported.
fn collect_extern_flows(source: &str, path: &Path, lib_dirs: &[PathBuf]) -> Vec<ExternFlow> {
    let mut visited = HashSet::new();
    let mut found = Vec::new();
    collect_extern_flows_from(source, path, lib_dirs, &mut visited, &mut found);
    found
}

fn collect_extern_flows_from_units(
    units: &[(PathBuf, HashSet<String>, String)],
    lib_dirs: &[PathBuf],
) -> Vec<ExternFlow> {
    let mut visited = HashSet::new();
    let mut found = Vec::new();
    for (path, _, source) in units {
        collect_extern_flows_from(source, path, lib_dirs, &mut visited, &mut found);
    }
    found
}

fn collect_extern_flows_from(
    source: &str,
    path: &Path,
    lib_dirs: &[PathBuf],
    visited: &mut HashSet<PathBuf>,
    found: &mut Vec<ExternFlow>,
) {
    if !visited.insert(canonical_key(path)) {
        return;
    }
    let Ok(program) = parse_source_program(source, path) else {
        return;
    };
    for item in program.items {
        if let loi::Item::Import(import) = &item {
            // Use the same file resolution as the loader so a logical import
            // cannot hide an `extern flow` from the linker diagnostic.
            if let Ok(targets) = loi::imports::resolve_import_with(import, path, lib_dirs) {
                for target in targets {
                    if let Ok(child_source) = fs::read_to_string(&target.path) {
                        collect_extern_flows_from(
                            &child_source,
                            &target.path,
                            lib_dirs,
                            visited,
                            found,
                        );
                    }
                }
            }
            continue;
        }
        let loi::Item::Function(decl) = &item else {
            continue;
        };
        if !decl.external {
            continue;
        }
        let c_symbol = decl.link_name.clone().unwrap_or_else(|| decl.name.clone());
        // Library bindings spell their foreign flows with a `loi_` prefix to
        // avoid clashing with C names. Show the Loi-facing name to the user.
        let display_name = decl
            .name
            .strip_prefix("loi_")
            .unwrap_or(&decl.name)
            .to_string();
        let help = shim_help(path, &c_symbol)
            .unwrap_or_else(|| "pass the C file that defines it with --c-source FILE".to_string());
        found.push(ExternFlow {
            c_symbol,
            display_name,
            file: path.display().to_string(),
            source: source.to_string(),
            span: decl.span,
            help,
        });
    }
}

/// Find the C shim that defines an `extern flow`'s symbol.
///
/// A flat library keeps `<stem>_shim.c` beside its Loi source. A package keeps
/// its shim at the package root, which may be an ancestor of the file that
/// declares the extern. Both are explicit filesystem conventions: there is no
/// global search path, and a candidate must actually define the C symbol.
fn shim_help(path: &Path, c_symbol: &str) -> Option<String> {
    let mut adjacent = path.file_stem()?.to_os_string();
    adjacent.push("_shim.c");
    let adjacent = path.with_file_name(adjacent);
    let mut fallback = None;
    if adjacent.is_file() {
        if shim_defines(&adjacent, c_symbol) {
            return Some(shim_hint(&adjacent));
        }
        fallback = Some(adjacent);
    }
    for dir in path.ancestors().skip(1) {
        let Ok(entries) = fs::read_dir(dir) else {
            continue;
        };
        let mut candidates = entries
            .filter_map(|entry| entry.ok().map(|entry| entry.path()))
            .filter(|candidate| {
                candidate
                    .file_name()
                    .and_then(|name| name.to_str())
                    .is_some_and(|name| name.ends_with("_shim.c"))
            })
            .collect::<Vec<_>>();
        candidates.sort();
        for candidate in candidates {
            if shim_defines(&candidate, c_symbol) {
                return Some(shim_hint(&candidate));
            }
        }
    }
    fallback.map(|shim| shim_hint(&shim))
}

fn shim_defines(path: &Path, c_symbol: &str) -> bool {
    fs::read_to_string(path).is_ok_and(|source| c_defines_function(&source, c_symbol))
}

/// True when `source` contains a C function definition for `symbol`.
///
/// Inactive preprocessor branches and `#define` lines are blanked first, then
/// comments and string/character literals. The remaining scan is deliberately
/// small: it recognises `name(...) <decorations> { ... }`, where decorations are
/// attributes or qualifiers between the parameter list and the body. It is
/// enough for vendored shims and conservative enough not to select a shim from
/// prose, a macro or disabled code.
fn c_defines_function(source: &str, symbol: &str) -> bool {
    let sanitized = blank_c_comments_and_literals(&active_c_source(source));
    let bytes = sanitized.as_bytes();
    let needle = symbol.as_bytes();
    if needle.is_empty() {
        return false;
    }
    let mut index = 0;
    while index + needle.len() <= bytes.len() {
        let before_ok = index == 0 || !is_c_ident_byte(bytes[index - 1]);
        let after = index + needle.len();
        let after_ok = after == bytes.len() || !is_c_ident_byte(bytes[after]);
        if before_ok && after_ok && &bytes[index..after] == needle {
            let mut cursor = after;
            skip_c_whitespace(bytes, &mut cursor);
            if skip_c_parens(bytes, &mut cursor) {
                skip_c_decorations(bytes, &mut cursor);
                if bytes.get(cursor) == Some(&b'{') {
                    return true;
                }
            }
        }
        index += 1;
    }
    false
}

fn is_c_ident_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}

fn skip_c_whitespace(bytes: &[u8], cursor: &mut usize) {
    while bytes.get(*cursor).is_some_and(u8::is_ascii_whitespace) {
        *cursor += 1;
    }
}

/// Skip a balanced parenthesised group, leaving `cursor` after the `)`.
fn skip_c_parens(bytes: &[u8], cursor: &mut usize) -> bool {
    if bytes.get(*cursor) != Some(&b'(') {
        return false;
    }
    let mut depth = 0usize;
    while *cursor < bytes.len() {
        match bytes[*cursor] {
            b'(' => depth += 1,
            b')' => {
                depth -= 1;
                if depth == 0 {
                    *cursor += 1;
                    return true;
                }
            }
            _ => {}
        }
        *cursor += 1;
    }
    false
}

/// Skip a balanced `[[...]]` C attribute, leaving `cursor` after `]]`.
fn skip_c_attributes(bytes: &[u8], cursor: &mut usize) -> bool {
    if bytes.get(*cursor) != Some(&b'[') {
        return false;
    }
    let mut depth = 0usize;
    while let Some(byte) = bytes.get(*cursor) {
        match byte {
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    *cursor += 1;
                    return true;
                }
            }
            _ => {}
        }
        *cursor += 1;
    }
    false
}

/// Skip attributes and qualifiers between `)` and `{`.
///
/// An identifier followed by a balanced group (`__attribute__((weak))`) or a
/// `[[...]]` attribute is treated as a decoration; a few known qualifiers are
/// accepted without one. Unknown bare identifiers stop the scan so a later
/// block is not mistaken for this function's body.
fn skip_c_decorations(bytes: &[u8], cursor: &mut usize) {
    loop {
        skip_c_whitespace(bytes, cursor);
        if bytes.get(*cursor) == Some(&b'{') {
            return;
        }
        if bytes.get(*cursor) == Some(&b'[') {
            if !skip_c_attributes(bytes, cursor) {
                return;
            }
            continue;
        }
        let start = *cursor;
        if !bytes
            .get(start)
            .is_some_and(|byte| byte.is_ascii_alphabetic() || *byte == b'_')
        {
            return;
        }
        while bytes
            .get(*cursor)
            .is_some_and(|byte| is_c_ident_byte(*byte))
        {
            *cursor += 1;
        }
        let mut probe = *cursor;
        skip_c_whitespace(bytes, &mut probe);
        if bytes.get(probe) == Some(&b'(') {
            *cursor = probe;
            if !skip_c_parens(bytes, cursor) {
                *cursor = start;
                return;
            }
            continue;
        }
        let qualifier = &bytes[start..*cursor];
        if matches!(
            qualifier,
            b"const"
                | b"volatile"
                | b"restrict"
                | b"noexcept"
                | b"throw"
                | b"_Noreturn"
                | b"__cdecl"
                | b"__stdcall"
                | b"__fastcall"
        ) {
            continue;
        }
        *cursor = start;
        return;
    }
}

/// Blank preprocessor lines that cannot contribute a definition.
///
/// `#define` lines are hidden so a function-like macro name is not mistaken for
/// a C function. `#if 0` branches (with nested conditionals and `#else`) are
/// hidden; other conditional branches are kept conservatively because the
/// scanner does not evaluate arbitrary preprocessor expressions.
fn active_c_source(source: &str) -> String {
    #[derive(Clone, Copy)]
    struct CondState {
        parent: bool,
        branch: bool,
        taken: bool,
    }

    fn condition_after(keyword: &str, directive: &str) -> bool {
        let expression = directive
            .strip_prefix(keyword)
            .unwrap_or("")
            .split("//")
            .next()
            .unwrap_or("")
            .trim();
        !expression.is_empty() && expression != "0" && expression != "false"
    }

    let mut out = String::with_capacity(source.len());
    let mut stack: Vec<CondState> = Vec::new();
    let mut active = true;
    for line in source.split_inclusive('\n') {
        let directive = line.trim_start().strip_prefix('#').map(str::trim_start);
        let keyword = directive.and_then(|text| text.split_whitespace().next());
        match keyword {
            Some("if") | Some("ifdef") | Some("ifndef") => {
                let condition = match keyword {
                    Some("if") => directive.is_some_and(|text| condition_after("if", text)),
                    _ => true,
                };
                let branch = active && condition;
                stack.push(CondState {
                    parent: active,
                    branch,
                    taken: branch,
                });
                active = branch;
                out.push_str(&blank_c_line(line));
            }
            Some("elif") => {
                if let Some(state) = stack.last_mut() {
                    let condition = directive.is_some_and(|text| condition_after("elif", text));
                    let branch = state.parent && !state.taken && condition;
                    state.branch = branch;
                    state.taken |= branch;
                    active = state.parent && state.branch;
                }
                out.push_str(&blank_c_line(line));
            }
            Some("else") => {
                if let Some(state) = stack.last_mut() {
                    state.branch = state.parent && !state.taken;
                    state.taken = true;
                    active = state.parent && state.branch;
                }
                out.push_str(&blank_c_line(line));
            }
            Some("endif") => {
                stack.pop();
                active = stack
                    .last()
                    .is_none_or(|state| state.parent && state.branch);
                out.push_str(&blank_c_line(line));
            }
            Some("define") if active => out.push_str(&blank_c_line(line)),
            _ if !active => out.push_str(&blank_c_line(line)),
            _ => out.push_str(line),
        }
    }
    out
}

fn blank_c_line(line: &str) -> String {
    line.chars()
        .map(|c| if c == '\n' { '\n' } else { ' ' })
        .collect()
}

fn blank_c_comments_and_literals(source: &str) -> String {
    let bytes = source.as_bytes();
    let mut out = String::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        match bytes[index] {
            b'/' if bytes.get(index + 1) == Some(&b'/') => {
                out.push_str("  ");
                index += 2;
                while index < bytes.len() && bytes[index] != b'\n' {
                    out.push(' ');
                    index += 1;
                }
            }
            b'/' if bytes.get(index + 1) == Some(&b'*') => {
                out.push_str("  ");
                index += 2;
                while index + 1 < bytes.len() && !(bytes[index] == b'*' && bytes[index + 1] == b'/')
                {
                    out.push(if bytes[index] == b'\n' { '\n' } else { ' ' });
                    index += 1;
                }
                if index + 1 < bytes.len() {
                    out.push_str("  ");
                    index += 2;
                }
            }
            quote @ (b'"' | b'\'') => {
                out.push(' ');
                index += 1;
                while index < bytes.len() {
                    if bytes[index] == b'\\' {
                        out.push_str("  ");
                        index += 2;
                        continue;
                    }
                    if bytes[index] == quote {
                        out.push(' ');
                        index += 1;
                        break;
                    }
                    out.push(if bytes[index] == b'\n' { '\n' } else { ' ' });
                    index += 1;
                }
            }
            byte => {
                out.push(byte as char);
                index += 1;
            }
        }
    }
    out
}

fn shim_hint(path: &Path) -> String {
    format!(
        "this library ships a C shim: build with --c-source {}",
        path.display()
    )
}

/// Name every CLI flag that requested C sources, in a stable order.
fn link_flag_names(c_sources: &[PathBuf], auto: bool) -> String {
    let mut flags = Vec::new();
    if !c_sources.is_empty() {
        flags.push("'--c-source'");
    }
    if auto {
        flags.push("'--auto-c-source'");
    }
    flags.join(" and ")
}

/// Add shim files discovered from imported packages to explicit `--c-source`
/// inputs. Explicit order is preserved and discovered files are deduplicated by
/// canonical path so the same shim is never compiled twice. The first defining
/// candidate wins for one declaring file (adjacent before package root), but
/// two different packages claiming the same C symbol are an ambiguity error
/// instead of a linker duplicate-symbol failure.
fn with_auto_c_sources(
    explicit: &[PathBuf],
    auto: bool,
    extern_flows: &[ExternFlow],
    lib_dirs: &[PathBuf],
    options: DiagnosticOptions,
) -> Vec<PathBuf> {
    let mut sources = Vec::new();
    let mut seen = HashSet::new();
    for source in explicit {
        let key = canonical_key(source);
        if seen.insert(key) {
            sources.push(source.clone());
        }
    }
    if auto {
        let mut discovered = Vec::new();
        let mut chosen: HashMap<String, PathBuf> = HashMap::new();
        for flow in extern_flows {
            let declaring_file = Path::new(&flow.file);
            let mut selected = None;
            for candidate in loi::imports::shim_candidates_with(declaring_file, lib_dirs) {
                if candidate.is_file() && shim_defines(&candidate, &flow.c_symbol) {
                    selected = Some(candidate);
                    break;
                }
            }
            let Some(candidate) = selected else {
                continue;
            };
            if let Some(existing) = chosen.get(&flow.c_symbol) {
                if canonical_key(existing) != canonical_key(&candidate) {
                    let candidates = [
                        existing.display().to_string(),
                        candidate.display().to_string(),
                    ]
                    .join(", ");
                    let diagnostic = loi::Diagnostic::from_error(
                        format!(
                            "ambiguous C shim for extern flow '{}' (C symbol '{}')",
                            flow.display_name, flow.c_symbol
                        ),
                        flow.span,
                    )
                    .with_label("two imported packages define this symbol")
                    .with_help(format!(
                        "candidates: {candidates}; import one package or pass --c-source FILE explicitly"
                    ));
                    report_one_diagnostic(Path::new(&flow.file), &flow.source, diagnostic, options);
                }
            } else {
                chosen.insert(flow.c_symbol.clone(), candidate.clone());
            }
            discovered.push(candidate);
        }
        discovered.sort();
        for candidate in discovered {
            let key = canonical_key(&candidate);
            if seen.insert(key) {
                sources.push(candidate);
            }
        }
    }
    sources
}

/// The symbol named by a linker "undefined reference"/"undefined symbol" line.
fn undefined_symbol(line: &str) -> Option<&str> {
    if let Some((_, rest)) = line.split_once("undefined reference to `") {
        return rest.split_once('\'').map(|(symbol, _)| symbol);
    }
    if let Some((_, rest)) = line.split_once("undefined symbol: ") {
        return rest
            .split_whitespace()
            .next()
            .map(|symbol| symbol.trim_start_matches('_'));
    }
    None
}

/// Turn undefined foreign symbols into source diagnostics, then print the
/// remaining linker output verbatim. Unknown symbols keep the raw behavior.
fn report_link_failure(stderr: &str, context: &LinkContext) {
    let mut sourced = Vec::new();
    let mut remaining = Vec::new();
    let mut mapped_symbols = HashSet::new();
    for line in stderr.lines() {
        let flow = undefined_symbol(line).and_then(|symbol| {
            context
                .extern_flows
                .iter()
                .find(|flow| flow.c_symbol == symbol)
        });
        if let Some(flow) = flow {
            if !mapped_symbols.insert(flow.c_symbol.as_str()) {
                continue;
            }
            let diagnostic = loi::Diagnostic::error(
                format!(
                    "extern flow '{}' (C symbol '{}') is not defined by any linked C source",
                    flow.display_name, flow.c_symbol
                ),
                flow.span,
            )
            .with_help(flow.help.clone());
            sourced.push(loi::diagnostic::SourcedDiagnostic {
                diagnostic,
                source: flow.source.clone(),
                file: flow.file.clone(),
            });
        } else {
            remaining.push(line);
        }
    }

    if sourced.is_empty() {
        eprint!("{stderr}");
        return;
    }
    eprint!(
        "{}",
        loi::diagnostic::render_sourced(
            &sourced,
            context.options.format,
            context.options.color.resolve()
        )
    );
    if !remaining.is_empty() {
        eprintln!("{}", remaining.join("\n"));
    }
}

/// Run the linker with captured output so undefined `extern flow` symbols can
/// be explained at their Loi declaration instead of surfacing as raw `ld` text.
fn run_c_link(compiler: &Tool, command: &mut Command, context: &LinkContext) -> bool {
    use std::io::Write as _;

    match command.output() {
        Ok(output) => {
            let _ = std::io::stdout().write_all(&output.stdout);
            if output.status.success() {
                let _ = std::io::stderr().write_all(&output.stderr);
                true
            } else {
                report_link_failure(&String::from_utf8_lossy(&output.stderr), context);
                false
            }
        }
        Err(error) => {
            eprintln!(
                "loi: failed to run C compiler/linker '{}': {error}",
                compiler.program.to_string_lossy()
            );
            false
        }
    }
}

fn run_tool(tool: &Tool, description: &str, command: &mut Command) -> bool {
    match command.status() {
        Ok(status) if status.success() => true,
        Ok(_) => false,
        Err(error) => {
            eprintln!(
                "loi: failed to run {description} '{}': {error}",
                tool.program.to_string_lossy()
            );
            false
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn build_fingerprint(
    loi_sources: &[(PathBuf, String)],
    compiler: &Tool,
    archiver: Option<&Tool>,
    kind: BuildKind,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    c_sources: &[PathBuf],
    arena_size: Option<u64>,
) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, env!("CARGO_PKG_VERSION").as_bytes());
    mix_tool(&mut hash, compiler);
    mix(
        &mut hash,
        &[match kind {
            BuildKind::Exe => 0,
            BuildKind::Object => 1,
            BuildKind::Library => 2,
        }],
    );
    mix(
        &mut hash,
        &[match profile {
            None => 0,
            Some(BuildProfile::Debug) => 1,
            Some(BuildProfile::O0) => 2,
            Some(BuildProfile::O1) => 3,
            Some(BuildProfile::O2) => 4,
            Some(BuildProfile::Release) => 5,
            Some(BuildProfile::O3) => 6,
            Some(BuildProfile::Os) => 7,
            Some(BuildProfile::Size) => 8,
            Some(BuildProfile::Oz) => 9,
        }],
    );
    for flag in cc_flags {
        mix(&mut hash, flag.as_bytes());
    }
    for source in c_sources {
        mix(&mut hash, source.to_string_lossy().as_bytes());
        if let Ok(contents) = fs::read(source) {
            mix(&mut hash, &contents);
        }
    }
    if let Some(size) = arena_size {
        mix(&mut hash, &size.to_le_bytes());
    }
    if let Some(archiver) = archiver {
        mix_tool(&mut hash, archiver);
    }
    // Hash Loi source files directly for deterministic, source-level fingerprints.
    // Sort by path for determinism.
    let mut sorted_sources = loi_sources.to_vec();
    sorted_sources.sort_by_key(|(path, _)| path.clone());
    for (path, source) in sorted_sources {
        mix(&mut hash, path.to_string_lossy().as_bytes());
        mix(&mut hash, source.as_bytes());
    }
    format!("{hash:016x}")
}

fn mix_tool(hash: &mut u64, tool: &Tool) {
    mix(hash, tool.program.to_string_lossy().as_bytes());
    mix(hash, &(tool.args.len() as u64).to_le_bytes());
    for arg in &tool.args {
        mix(hash, arg.to_string_lossy().as_bytes());
    }
}

fn mix(hash: &mut u64, bytes: &[u8]) {
    *hash ^= bytes.len() as u64;
    *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
}

fn build_stamp_path(output: &Path) -> PathBuf {
    let mut path = output.as_os_str().to_os_string();
    path.push(".loi-stamp");
    PathBuf::from(path)
}

fn stamp_matches(path: &Path, fingerprint: &str, retained_c: Option<&Path>) -> bool {
    let Ok(stamp) = fs::read_to_string(path) else {
        return false;
    };
    let mut lines = stamp.lines();
    if lines.next().map(str::trim) != Some(fingerprint) {
        return false;
    }
    let recorded = lines
        .find_map(|line| line.strip_prefix("emit-c="))
        .and_then(decode_stamp_path);
    recorded.as_deref() == retained_c
}

fn stamp_contents(fingerprint: &str, retained_c: Option<&Path>) -> String {
    let mut stamp = format!("{fingerprint}\n");
    if let Some(retained_c) = retained_c {
        stamp.push_str("emit-c=");
        stamp.push_str(&encode_stamp_path(retained_c));
        stamp.push('\n');
    }
    stamp
}

fn stamp_retained_c(path: &Path) -> Option<PathBuf> {
    let stamp = fs::read_to_string(path).ok()?;
    stamp
        .lines()
        .find_map(|line| line.strip_prefix("emit-c="))
        .and_then(decode_stamp_path)
}

/// Percent-encodes the characters that would break the line-oriented stamp
/// Percent-encodes the characters that would break the line-oriented stamp
/// format. Other characters (including non-ASCII UTF-8) are kept verbatim.
fn encode_stamp_path(path: &Path) -> String {
    let mut encoded = String::new();
    for ch in path.to_string_lossy().chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            '\n' => encoded.push_str("%0A"),
            '\r' => encoded.push_str("%0D"),
            _ => encoded.push(ch),
        }
    }
    encoded
}

fn decode_stamp_path(text: &str) -> Option<PathBuf> {
    let mut decoded = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            decoded.push(ch);
            continue;
        }
        let hi = chars.next()?;
        let lo = chars.next()?;
        let byte = u8::from_str_radix(&format!("{hi}{lo}"), 16).ok()?;
        decoded.push(match byte {
            b'%' => '%',
            0x0A => '\n',
            0x0D => '\r',
            _ => return None,
        });
    }
    Some(PathBuf::from(decoded))
}

#[allow(clippy::too_many_arguments)]
fn compile_c(
    compiler: &Tool,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    arena_flag: Option<&str>,
    output: &Path,
    c_path: &Path,
    c_sources: &[PathBuf],
    object_only: bool,
    link_context: Option<&LinkContext>,
) -> bool {
    if object_only && !c_sources.is_empty() {
        eprintln!("loi: '--c-source' cannot be combined with '--emit obj'");
        return false;
    }
    let mut command = compiler.command();
    command.arg("-std=c11");
    if let Some(profile) = profile {
        command.arg(profile.cc_flag());
    }
    if let Some(flag) = arena_flag {
        command.arg(flag);
    }
    if object_only {
        for flag in cc_flags {
            command.arg(flag);
        }
        command.arg("-c");
    }
    command.arg("-o").arg(output).arg(c_path);
    if !object_only {
        for source in c_sources {
            command.arg(source);
        }
        // Linker inputs (notably `-l` flags) must follow the objects that
        // reference them, so forward extra compiler flags here.
        for flag in cc_flags {
            command.arg(flag);
        }
        // Link with the math library so intrinsics such as `sqrt` resolve.
        command.arg("-lm");
    }
    match link_context {
        Some(context) if !object_only => run_c_link(compiler, &mut command, context),
        _ => run_tool(compiler, "C compiler", &mut command),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_library(
    compiler: &Tool,
    archiver: &Tool,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    arena_flag: Option<&str>,
    output: &Path,
    c_path: &Path,
    c_sources: &[PathBuf],
) -> bool {
    let object = temporary_object_path();
    let compiled = compile_c(
        compiler,
        profile,
        cc_flags,
        arena_flag,
        &object,
        c_path,
        &[],
        true,
        None,
    );
    let mut extra_objects = Vec::new();
    let mut extras_ok = true;
    if compiled {
        for source in c_sources {
            let extra = temporary_object_path();
            let ok = compile_c(
                compiler,
                profile,
                cc_flags,
                arena_flag,
                &extra,
                source,
                &[],
                true,
                None,
            );
            if ok {
                extra_objects.push(extra);
            } else {
                extras_ok = false;
                break;
            }
        }
    }
    let archived = if compiled && extras_ok {
        let mut command = archiver.command();
        command
            .arg("rcs")
            .arg(output)
            .arg(&object)
            .args(&extra_objects);
        run_tool(archiver, "archiver", &mut command)
    } else {
        false
    };
    let _ = fs::remove_file(&object);
    for extra in extra_objects {
        let _ = fs::remove_file(extra);
    }
    compiled && extras_ok && archived
}

fn temporary_object_path() -> PathBuf {
    temporary_path("o")
}

fn load_program(source: &str, path: &Path, diagnostics: DiagnosticOptions) -> loi::Program {
    match parse_source_program(source, path) {
        Ok(program) => program,
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(
                error.message,
                frontend_span(error.line, error.column, error.end_column),
            ),
            diagnostics,
        ),
    }
}

/// A frontend span with an exact end for lex errors. Parser errors keep the
/// line-scan fallback used by the human renderer until they carry their own end.
fn frontend_span(line: usize, column: usize, end_column: Option<usize>) -> loi::Span {
    let span = loi::Span::new(line, column);
    match end_column {
        Some(end) => span.with_end_column(end),
        None => span,
    }
}

/// The position and message of the first lexer or parser error in one file.
/// Kept small because it is the `Err` type of the frontend pipeline.
struct FrontendError {
    message: String,
    line: usize,
    column: usize,
    end_column: Option<usize>,
}

/// Lex and parse one file, keeping the source position of the first frontend
/// error so the CLI can render it like every checker diagnostic.
fn parse_source_program(source: &str, path: &Path) -> Result<loi::Program, FrontendError> {
    let tokens =
        loi::tokenize(source, &path.display().to_string()).map_err(|error| FrontendError {
            message: error.message,
            line: error.line,
            column: error.column,
            end_column: Some(error.end_column),
        })?;
    loi::parse(tokens).map_err(|error| FrontendError {
        message: error.message,
        line: error.line,
        column: error.column,
        end_column: None,
    })
}

fn canonical_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// One loaded source file. Imports keep their aliases so the resolver can
/// tell which module a qualified name refers to.
struct LoadedModule {
    name: String,
    path: PathBuf,
    source: String,
    items: Vec<loi::Item>,
    /// `(alias, module id, re-exports its public items)` for each module import.
    imports: Vec<(String, usize, bool)>,
    /// `(local name, item, parent module id, span)` for `import module::item`.
    imported_items: Vec<(String, String, usize, loi::Span)>,
}

#[derive(Default)]
struct ModuleRegistry {
    modules: Vec<LoadedModule>,
    by_path: HashMap<PathBuf, usize>,
    /// Modules named directly on the command line. `loi build a.loi b.loi`
    /// compiles them as one unit, so they see each other's declarations
    /// without imports; anything reached through an import stays namespaced.
    roots: Vec<usize>,
}

fn module_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("module")
        .to_string()
}

/// Keep only import declarations for a tolerant parse of a half-typed buffer.
/// Line numbers are preserved so diagnostics and editor positions still line up,
/// and the declarations themselves are parsed by the real parser below.
fn import_only_source(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_group = false;
    for segment in source.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start();
        let keep =
            in_group || trimmed.starts_with("import ") || trimmed.starts_with("open import ");
        if keep {
            out.push_str(segment);
            let opens = line.matches('{').count();
            let closes = line.matches('}').count();
            if opens > closes {
                in_group = true;
            } else if closes >= opens {
                in_group = false;
            }
        } else if segment.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// Parse one file and recursively load its imports, registering each file once
/// by canonical path. `stack` holds the files currently being expanded, so a
/// re-import from an ancestor is reported as a cycle rather than deduplicated.
fn load_module(
    source: &str,
    path: &Path,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
    registry: &mut ModuleRegistry,
    stack: &mut Vec<PathBuf>,
    tolerant: bool,
) -> usize {
    let key = canonical_key(path);
    if let Some(&id) = registry.by_path.get(&key) {
        return id;
    }
    let program = if tolerant {
        parse_source_program(source, path).unwrap_or_else(|_| {
            let imports = import_only_source(source);
            parse_source_program(&imports, path).unwrap_or(loi::Program { items: Vec::new() })
        })
    } else {
        load_program(source, path, diagnostics)
    };
    let id = registry.modules.len();
    registry.by_path.insert(key.clone(), id);
    registry.modules.push(LoadedModule {
        name: module_name(path),
        path: path.to_path_buf(),
        source: source.to_string(),
        items: program.items,
        imports: Vec::new(),
        imported_items: Vec::new(),
    });

    let imports = registry.modules[id]
        .items
        .iter()
        .filter_map(|item| match item {
            loi::Item::Import(decl) => Some(decl.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut aliases = HashMap::new();
    aliases.insert(module_name(path), id);
    for import in imports {
        let targets = match loi::imports::resolve_import_with(&import, path, lib_dirs) {
            Ok(targets) => targets,
            Err(error) => {
                if tolerant {
                    continue;
                }
                report_one_diagnostic(path, source, error.into_diagnostic(), diagnostics)
            }
        };
        for target in targets {
            // `open import` re-exports a module surface; a single item has no
            // surface of its own to re-export, so the combination is rejected
            // instead of inventing a partial module.
            if let loi::imports::ImportTarget::Item(item) = &target.target
                && target.public
            {
                if !tolerant {
                    report_one_diagnostic(
                        path,
                        source,
                        loi::Diagnostic::from_error(
                            format!("`open import` cannot re-export the single item '{item}'"),
                            target.declaration_span,
                        )
                        .with_label("item import marked `open`")
                        .with_help("import the module instead: `import module`"),
                        diagnostics,
                    );
                }
                continue;
            }
            let child = target.path;
            let child_key = canonical_key(&child);
            if stack.contains(&child_key) {
                if tolerant {
                    continue;
                }
                report_one_diagnostic(
                    path,
                    source,
                    loi::Diagnostic::from_error(
                        format!("import cycle detected while loading '{}'", child.display()),
                        target.declaration_span,
                    )
                    .with_label("this import returns to a file already being loaded"),
                    diagnostics,
                );
            }
            let child_source = match fs::read_to_string(&child) {
                Ok(source) => source,
                Err(error) => {
                    if tolerant {
                        continue;
                    }
                    eprintln!("loi: {}: {error}", child.display());
                    process::exit(1);
                }
            };
            stack.push(key.clone());
            let module = load_module(
                &child_source,
                &child,
                diagnostics,
                lib_dirs,
                registry,
                stack,
                tolerant,
            );
            stack.pop();
            match target.target {
                loi::imports::ImportTarget::Module => {
                    if let Some(&existing) = aliases.get(&target.alias)
                        && existing != module
                        && !tolerant
                    {
                        report_one_diagnostic(
                            path,
                            source,
                            loi::Diagnostic::from_error(
                                format!("duplicate module alias '{}'", target.alias),
                                target.alias_span,
                            )
                            .with_label("this alias is already bound in this module"),
                            diagnostics,
                        );
                    }
                    aliases.insert(target.alias.clone(), module);
                    registry.modules[id]
                        .imports
                        .push((target.alias, module, target.public));
                }
                loi::imports::ImportTarget::Item(item) => {
                    // An item binding is a local name, so it must not collide
                    // with a module alias or with another item import.
                    let clashes = aliases.contains_key(&target.alias)
                        || registry.modules[id]
                            .imported_items
                            .iter()
                            .any(|(name, ..)| name == &target.alias);
                    if clashes && !tolerant {
                        report_one_diagnostic(
                            path,
                            source,
                            loi::Diagnostic::from_error(
                                format!("duplicate import name '{}'", target.alias),
                                target.alias_span,
                            )
                            .with_label("this name is already bound in this module")
                            .with_help(format!(
                                "bind the item under another name: `as {}",
                                target.alias
                            )),
                            diagnostics,
                        );
                    }
                    registry.modules[id].imported_items.push((
                        target.alias,
                        item,
                        module,
                        target.alias_span,
                    ));
                }
            }
        }
    }
    id
}

/// Build the alias table for each module and the global declaration index used
/// by the resolver. Duplicate declaration names are kept so the checker can
/// report them; sealed checks only apply when a name has a single declaration.
fn build_resolution_context(registry: &ModuleRegistry) -> (Vec<ModuleView>, ResolutionContext) {
    let mut views = registry
        .modules
        .iter()
        .map(|module| ModuleView {
            name: module.name.clone(),
            aliases: HashMap::new(),
            open: HashSet::new(),
            items: HashMap::new(),
        })
        .collect::<Vec<_>>();
    for (id, module) in registry.modules.iter().enumerate() {
        views[id].aliases.insert(module.name.clone(), id);
        for (alias, target, _) in &module.imports {
            views[id].aliases.insert(alias.clone(), *target);
        }
    }

    // Direct declarations are the only definitions. Re-exports add lookup
    // entries to the importing module without creating a second declaration or
    // changing the C symbol owned by the defining module.
    let mut direct: Vec<Vec<ModuleExport>> = vec![Vec::new(); registry.modules.len()];
    for (id, module) in registry.modules.iter().enumerate() {
        for item in &module.items {
            if let Some(name) = item.declared_name() {
                direct[id].push(ModuleExport {
                    module: id,
                    owner: id,
                    name: name.to_string(),
                    visibility: item.visibility(),
                    span: item.span(),
                    return_type: match item {
                        loi::Item::Function(decl) => match decl.return_type.as_ref() {
                            Some(loi::ast::Type::Named(name, _)) => {
                                Some(name.rsplit("::").next().unwrap_or(name).to_string())
                            }
                            _ => None,
                        },
                        _ => None,
                    },
                });
            }
        }
    }

    // Follow `open import` transitively so a package root can re-export another
    // package root while keeping the defining file as the single owner.
    let mut reexports: Vec<HashSet<usize>> = vec![HashSet::new(); registry.modules.len()];
    for (id, module) in registry.modules.iter().enumerate() {
        let mut reachable = HashSet::new();
        let mut work = module
            .imports
            .iter()
            .filter(|(_, _, public)| *public)
            .map(|(_, target, _)| *target)
            .collect::<Vec<_>>();
        while let Some(target) = work.pop() {
            if target == id || !reachable.insert(target) {
                continue;
            }
            for (_, nested, public) in &registry.modules[target].imports {
                if *public {
                    work.push(*nested);
                }
            }
        }
        reexports[id] = reachable;
    }

    // Unqualified visibility: the module itself plus everything it re-exports
    // through `open import`, transitively. Explicit item imports add one local
    // name each and never a namespace. Files listed together on the command
    // line are one compilation unit and see each other.
    for (id, module) in registry.modules.iter().enumerate() {
        views[id].open = reexports[id].clone();
        views[id].open.insert(id);
        if registry.roots.contains(&id) {
            views[id].open.extend(registry.roots.iter().copied());
        }
        for (local, item, parent, span) in &module.imported_items {
            views[id].items.insert(
                local.clone(),
                ItemBinding {
                    module: *parent,
                    item: item.clone(),
                    span: *span,
                },
            );
        }
    }

    let mut context = ResolutionContext::default();
    for (id, entries) in direct.iter().enumerate() {
        for export in entries {
            context
                .exports
                .entry(export.name.clone())
                .or_default()
                .push(export.clone());
        }
        for owner in &reexports[id] {
            for export in &direct[*owner] {
                if export.visibility == loi::ast::Visibility::Visible {
                    context
                        .exports
                        .entry(export.name.clone())
                        .or_default()
                        .push(ModuleExport {
                            module: id,
                            owner: *owner,
                            name: export.name.clone(),
                            visibility: export.visibility,
                            span: export.span,
                            return_type: export.return_type.clone(),
                        });
                }
            }
        }
    }
    (views, context)
}

/// Resolve every module's references and flatten the items into the single
/// program the checker and backend consume. Also returns the names each module
/// contributes, which multi-file builds use to decide what to define.
fn resolve_and_flatten(
    registry: &ModuleRegistry,
    diagnostics: DiagnosticOptions,
) -> (Vec<loi::Item>, HashMap<usize, Vec<String>>) {
    let (views, context) = build_resolution_context(registry);
    let mut items = Vec::new();
    let mut names = HashMap::new();
    for (id, module) in registry.modules.iter().enumerate() {
        let mut module_items = module.items.clone();
        // An item import must name a public item of the module that was loaded
        // for it. This check lives here because only the registry knows the
        // paths, so the diagnostic can name the file it expected.
        let mut binding_errors = Vec::new();
        for (_local, item, parent, span) in &module.imported_items {
            let declared = context.exports.get(item).is_some_and(|entries| {
                entries.iter().any(|entry| {
                    entry.module == *parent && entry.visibility == loi::ast::Visibility::Visible
                })
            });
            if declared {
                continue;
            }
            let parent_name = &registry.modules[*parent].name;
            let expected = registry.modules[*parent]
                .path
                .with_extension("")
                .join(format!("{item}.loi"));
            binding_errors.push(
                loi::Diagnostic::from_error(
                    format!("unknown module '{parent_name}::{item}'"),
                    *span,
                )
                .with_label(format!("expected file '{}'", expected.display()))
                .with_help(format!(
                    "there is no module file and module '{parent_name}' has no public item '{item}'"
                )),
            );
        }
        if !binding_errors.is_empty() {
            report_diagnostics(&module.path, &module.source, &binding_errors, diagnostics);
        }
        // Report every resolution error in the module, not just the first: a
        // missing import usually hides several unresolved names at once.
        let errors = loi::modules::resolve_items(&mut module_items, id, &views, &context);
        if !errors.is_empty() {
            report_diagnostics(&module.path, &module.source, &errors, diagnostics);
        }
        for item in module_items {
            if let loi::Item::Import(_) = item {
                continue;
            }
            if let Some(name) = item.declared_name() {
                names
                    .entry(id)
                    .or_insert_with(Vec::new)
                    .push(name.to_string());
            }
            items.push(item);
        }
    }
    (items, names)
}

/// Load a source file together with everything it imports. The first program
/// is the flattened unit the checker and backend consume; the second is the
/// primary file's own AST, which is the only source lint warnings may quote.
/// Also returns the source files (path, content) for fingerprinting.
fn load_program_with_imports(
    source: &str,
    path: &Path,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
    tolerant: bool,
) -> (loi::Program, loi::Program, Vec<(PathBuf, String)>) {
    let mut registry = ModuleRegistry::default();
    let primary_id = load_module(
        source,
        path,
        diagnostics,
        lib_dirs,
        &mut registry,
        &mut Vec::new(),
        tolerant,
    );
    let (items, _) = resolve_and_flatten(&registry, diagnostics);
    let primary = loi::Program {
        items: registry.modules[primary_id].items.clone(),
    };
    // Collect source files from the registry for fingerprinting
    let sources: Vec<(PathBuf, String)> = registry
        .modules
        .iter()
        .map(|m| (m.path.clone(), m.source.clone()))
        .collect();
    (loi::Program { items }, primary, sources)
}

fn generate_checked_program(
    program: &loi::Program,
    primary: &loi::Program,
    path: &Path,
    source: &str,
    source_map_path: Option<&Path>,
    diagnostics: DiagnosticOptions,
    checked_arithmetic: bool,
) -> String {
    report_diagnostics(
        path,
        source,
        &loi::check_with_warnings_from(program, primary),
        diagnostics,
    );

    let source_file = path.display().to_string();
    match loi::generate_c_with_source(
        program,
        source_map_path,
        Some(&source_file),
        checked_arithmetic,
    ) {
        Ok(c_source) => c_source,
        Err(error) => {
            eprintln!("loi: {}: {error}", path.display());
            process::exit(1);
        }
    }
}

fn ensure_distinct_output(input: &Path, output: &Path) {
    if input == output {
        eprintln!(
            "loi: output path must differ from input '{}'",
            input.display()
        );
        process::exit(2);
    }
}

#[derive(Clone, Copy)]
struct DiagnosticOptions {
    format: ErrorFormat,
    color: ColorChoice,
}

/// Render a single frontend error and stop, using the same format and colors
/// as checker diagnostics.
fn report_one_diagnostic(
    path: &Path,
    source: &str,
    diagnostic: loi::Diagnostic,
    options: DiagnosticOptions,
) -> ! {
    let color = options.color.resolve();
    let rendered = loi::diagnostic::render_all(
        &[diagnostic],
        source,
        &path.display().to_string(),
        options.format,
        color,
    );
    eprint!("{rendered}");
    process::exit(1);
}

fn report_diagnostics(
    path: &Path,
    source: &str,
    diagnostics: &[loi::Diagnostic],
    options: DiagnosticOptions,
) {
    // A clean JSON check is still a structured result (`[]`), so clients do not
    // have to special-case empty stderr. Human and short formats stay silent.
    if diagnostics.is_empty() && options.format != loi::ErrorFormat::Json {
        return;
    }

    // Warnings are still printed (the LSP reads stderr for structured
    // diagnostics), but only errors make the compiler exit unsuccessfully.
    let has_errors = diagnostics.iter().any(|diagnostic| diagnostic.is_error());
    let color = options.color.resolve();
    let rendered = loi::diagnostic::render_all(
        diagnostics,
        source,
        &path.display().to_string(),
        options.format,
        color,
    );
    eprint!("{rendered}");
    if has_errors {
        process::exit(1);
    }
}

fn temporary_c_path() -> PathBuf {
    temporary_path("c")
}

fn temporary_path(extension: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    env::temp_dir().join(format!("loi-build-{}-{nanos}.{extension}", process::id()))
}

#[cfg(test)]
mod tests {
    use super::{decode_stamp_path, encode_stamp_path, parse_tool};
    use std::path::Path;

    fn parts(value: &str) -> Option<(String, Vec<String>)> {
        parse_tool(value).map(|tool| {
            (
                tool.program.to_string_lossy().into_owned(),
                tool.args
                    .iter()
                    .map(|arg| arg.to_string_lossy().into_owned())
                    .collect(),
            )
        })
    }

    #[test]
    fn tool_value_without_arguments() {
        assert_eq!(parts("cc"), Some(("cc".to_string(), vec![])));
    }

    #[test]
    fn tool_value_splits_whitespace_arguments() {
        assert_eq!(
            parts("ccache  cc\t-O2"),
            Some((
                "ccache".to_string(),
                vec!["cc".to_string(), "-O2".to_string()]
            ))
        );
    }

    #[test]
    fn tool_value_honours_quotes_and_escapes() {
        assert_eq!(
            parts(r#""/opt/my cc/bin/cc" -D'NAME=a b' -I/some\ path"#),
            Some((
                "/opt/my cc/bin/cc".to_string(),
                vec!["-DNAME=a b".to_string(), "-I/some path".to_string(),]
            ))
        );
        assert_eq!(
            parts(r#""cc" -DNAME="a b""#),
            Some(("cc".to_string(), vec!["-DNAME=a b".to_string()]))
        );
    }

    #[test]
    fn empty_tool_value_is_rejected() {
        assert_eq!(parts(""), None);
        assert_eq!(parts("   \t "), None);
        assert_eq!(parts("''"), None);
    }

    #[test]
    fn stamp_paths_round_trip_through_encoding() {
        for path in [
            "generated.c",
            "with space/generated.c",
            "percent%name.c",
            "line\nbreak.c",
            "carriage\rreturn.c",
            "unicode-ção.c",
        ] {
            let encoded = encode_stamp_path(Path::new(path));
            assert!(!encoded.contains('\n'), "{encoded}");
            assert!(!encoded.contains('\r'), "{encoded}");
            assert_eq!(
                decode_stamp_path(&encoded).as_deref(),
                Some(Path::new(path)),
                "round trip failed for {path:?}"
            );
        }
    }

    #[test]
    fn stamp_path_decoding_rejects_unknown_escapes() {
        assert_eq!(decode_stamp_path("%0B"), None);
        assert_eq!(decode_stamp_path("%2"), None);
    }
}

fn available_backends() -> Vec<&'static str> {
    let mut backends = Vec::new();
    if command_available("clang") {
        backends.push("llvm");
    }
    if command_available("tcc") {
        backends.push("tcc");
    }
    backends.push("c");
    backends
}

fn command_available(name: &str) -> bool {
    std::process::Command::new(name)
        .arg(if name == "tcc" { "-version" } else { "--version" })
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn auto_backend_cache_path() -> std::path::PathBuf {
    let mut path = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    path.push(".loi");
    let _ = std::fs::create_dir_all(&path);
    path.push("backend-cache");
    path
}

fn read_cached_backend(key: &str) -> Option<String> {
    let path = auto_backend_cache_path();
    let content = std::fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let mut parts = line.splitn(2, '=');
        if let (Some(stored_key), Some(backend)) = (parts.next(), parts.next())
            && stored_key == key
        {
            return Some(backend.to_string());
        }
    }
    None
}

fn write_cached_backend(key: &str, backend: &str) {
    let path = auto_backend_cache_path();
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = content
        .lines()
        .filter(|line| !line.starts_with(&format!("{key}=")))
        .map(str::to_string)
        .collect();
    lines.push(format!("{key}={backend}"));
    let _ = std::fs::write(path, lines.join("\n") + "\n");
}

fn resolve_auto_backend(options: &Options, primary_path: &std::path::Path) -> String {
    let available = available_backends();
    let profile = match options.profile {
        Some(BuildProfile::Release) => "release",
        Some(BuildProfile::Size) => "size",
        _ => "debug",
    };
    // Prefer tcc for fast debug builds if available, otherwise llvm for release, c as fallback.
    if profile == "debug" && available.contains(&"tcc") {
        return "tcc".to_string();
    }
    if profile != "debug" && available.contains(&"llvm") {
        return "llvm".to_string();
    }
    if available.contains(&"c") {
        return "c".to_string();
    }

    let key_input = format!(
        "{}\n{}\n{}",
        std::fs::read_to_string(primary_path).unwrap_or_default(),
        profile,
        available.join(",")
    );
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key_input.hash(&mut hasher);
    let key = format!("{:x}", hasher.finish());

    if let Some(cached) = read_cached_backend(&key) {
        return cached;
    }

    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("loi"));
    let mut best: Option<(String, std::time::Duration, std::time::Duration)> = None;
    for backend in &available {
        let unique = format!(
            "{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            backend
        );
        let dir = std::env::temp_dir().join(format!("loi-auto-{unique}"));
        let _ = std::fs::create_dir_all(&dir);
        let output = dir.join("out");
        let mut command = std::process::Command::new(&exe);
        command
            .arg("build")
            .arg(primary_path)
            .arg("--backend")
            .arg(backend)
            .arg("-o")
            .arg(&output);
        match options.profile {
            Some(BuildProfile::Release) => { command.arg("--release"); }
            Some(BuildProfile::Size) => { command.arg("--profile").arg("size"); }
            _ => {}
        }
        let compile_start = std::time::Instant::now();
        let compile = command.output();
        let compile_time = compile_start.elapsed();
        let Ok(compile) = compile else { continue; };
        if !compile.status.success() {
            continue;
        }
        let run_start = std::time::Instant::now();
        let run = std::process::Command::new(&output).output();
        let run_time = run_start.elapsed();
        let Ok(run) = run else { continue; };
        if !run.status.success() {
            continue;
        }
        let candidate = (backend.to_string(), compile_time, run_time);
        match &best {
            Some((_, _, best_run)) if run_time >= *best_run => {}
            _ => best = Some(candidate),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    let chosen = best.map(|(backend, _, _)| backend).unwrap_or_else(|| "c".to_string());
    write_cached_backend(&key, &chosen);
    chosen
}
