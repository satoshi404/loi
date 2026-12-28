//! Command-line options and their parser.

use super::*;

pub(crate) struct Options {
    pub(crate) mode: String,
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) output: Option<PathBuf>,
    pub(crate) obj_dir: Option<PathBuf>,
    pub(crate) build_kind: BuildKind,
    pub(crate) profile: Option<BuildProfile>,
    pub(crate) rebuild: bool,
    pub(crate) emit_c: Option<PathBuf>,
    pub(crate) emit_h: Option<PathBuf>,
    pub(crate) arena_size: Option<u64>,
    pub(crate) source_map: Option<PathBuf>,
    pub(crate) emit_ir: Option<PathBuf>,
    pub(crate) emit_llvm_ir: Option<PathBuf>,
    pub(crate) backend: Option<String>,
    pub(crate) target: Option<String>,
    pub(crate) cc_flags: Vec<String>,
    pub(crate) c_sources: Vec<PathBuf>,
    pub(crate) auto_c_source: bool,
    pub(crate) lib_dirs: Vec<PathBuf>,
    pub(crate) error_format: ErrorFormat,
    pub(crate) color: ColorChoice,
    pub(crate) line: Option<usize>,
    pub(crate) column: Option<usize>,
    pub(crate) kind: Option<String>,
    pub(crate) uri: Option<String>,
    pub(crate) new_name: Option<String>,
    pub(crate) buffer: Option<PathBuf>,
    pub(crate) timings: bool,
    pub(crate) jobs: Option<usize>,
    pub(crate) unity: bool,
    pub(crate) explain: bool,
    pub(crate) graph: bool,
    pub(crate) why: Option<String>,
    pub(crate) bind_check: bool,
    pub(crate) clean_packages: bool,
    /// Enabled `@cfg(feature = "...")` names from `--feature`.
    pub(crate) features: Vec<String>,
    /// Disables the project default features declared in the manifest.
    pub(crate) no_default_features: bool,
    // Add command flags
    pub(crate) add_path: Option<String>,
    pub(crate) add_git: Option<String>,
    pub(crate) add_branch: Option<String>,
    pub(crate) add_tag: Option<String>,
    pub(crate) add_rev: Option<String>,
    pub(crate) add_subdir: Option<String>,
    pub(crate) add_build: bool,
}

struct ParseState {
    paths: Vec<PathBuf>,
    output: Option<PathBuf>,
    obj_dir: Option<PathBuf>,
    build_kind: Option<BuildKind>,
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
    explain: bool,
    graph: bool,
    why: Option<String>,
    bind_check: bool,
    clean_packages: bool,
    features: Vec<String>,
    no_default_features: bool,
    add_path: Option<String>,
    add_git: Option<String>,
    add_branch: Option<String>,
    add_tag: Option<String>,
    add_rev: Option<String>,
    add_subdir: Option<String>,
    add_build: bool,
}

impl ParseState {
    fn new() -> Self {
        Self {
            paths: Vec::new(),
            output: None,
            obj_dir: None,
            build_kind: None,
            profile: None,
            rebuild: false,
            emit_c: None,
            emit_h: None,
            arena_size: None,
            source_map: None,
            emit_ir: None,
            emit_llvm_ir: None,
            backend: None,
            target: None,
            cc_flags: Vec::new(),
            c_sources: Vec::new(),
            auto_c_source: false,
            lib_dirs: Vec::new(),
            error_format: ErrorFormat::Human,
            color: ColorChoice::default(),
            line: None,
            column: None,
            kind: None,
            uri: None,
            new_name: None,
            buffer: None,
            timings: false,
            jobs: None,
            unity: false,
            explain: false,
            graph: false,
            why: None,
            bind_check: false,
            clean_packages: false,
            features: Vec::new(),
            no_default_features: false,
            add_path: None,
            add_git: None,
            add_branch: None,
            add_tag: None,
            add_rev: None,
            add_subdir: None,
            add_build: false,
        }
    }

    fn into_options(self, mode: String) -> Options {
        Options {
            mode,
            paths: self.paths,
            output: self.output,
            obj_dir: self.obj_dir,
            build_kind: self.build_kind.unwrap_or(BuildKind::Exe),
            profile: self.profile,
            rebuild: self.rebuild,
            emit_c: self.emit_c,
            emit_h: self.emit_h,
            arena_size: self.arena_size,
            source_map: self.source_map,
            emit_ir: self.emit_ir,
            emit_llvm_ir: self.emit_llvm_ir,
            backend: self.backend,
            target: self.target,
            cc_flags: self.cc_flags,
            c_sources: self.c_sources,
            auto_c_source: self.auto_c_source,
            lib_dirs: self.lib_dirs,
            error_format: self.error_format,
            color: self.color,
            line: self.line,
            column: self.column,
            kind: self.kind,
            uri: self.uri,
            new_name: self.new_name,
            buffer: self.buffer,
            timings: self.timings,
            jobs: self.jobs,
            unity: self.unity,
            explain: self.explain,
            graph: self.graph,
            why: self.why,
            bind_check: self.bind_check,
            clean_packages: self.clean_packages,
            features: self.features,
            no_default_features: self.no_default_features,
            add_path: self.add_path,
            add_git: self.add_git,
            add_branch: self.add_branch,
            add_tag: self.add_tag,
            add_rev: self.add_rev,
            add_subdir: self.add_subdir,
            add_build: self.add_build,
        }
    }
}

impl Options {
    pub(crate) fn parse() -> Self {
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

        let takes_no_path = matches!(
            args.first().map(String::as_str),
            Some("make" | "test" | "fetch" | "update" | "tree")
        );
        if args.len() < 2 && !takes_no_path {
            eprintln!("{USAGE}");
            process::exit(2);
        }

        let mode = args[0].clone();
        let mut state = ParseState::new();
        let mut index = 1;

        while index < args.len() {
            if !parse_option(&mut state, &args, &mut index) {
                let other = args[index].as_str();
                if other.starts_with('-') {
                    eprintln!("loi: unknown option '{other}'");
                    process::exit(2);
                }
                state.paths.push(PathBuf::from(other));
            }
            index += 1;
        }

        validate(&state, &mode);
        state.into_options(mode)
    }
}

fn validate(st: &ParseState, mode: &str) {
    validate_paths_and_mode(st, mode);
    validate_option_modes_a(st, mode);
    validate_option_modes_b(st, mode);
    validate_kind_mode(st, mode);
    validate_multi_output(st, mode);
}

fn parse_output_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "-o" | "--output" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '{}' requires a path", args[*index - 1]);
                process::exit(2);
            };
            if st.output.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: output path specified more than once");
                process::exit(2);
            }
        }
        "--obj-dir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--obj-dir' requires a path");
                process::exit(2);
            };
            if st.obj_dir.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: object directory specified more than once");
                process::exit(2);
            }
        }
        "--emit" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit' requires 'exe', 'obj' or 'lib'");
                process::exit(2);
            };
            let Some(emit_kind) = BuildKind::parse(value) else {
                eprintln!(
                    "loi: unknown emit kind '{value}' (expected 'exe', 'obj' or 'lib')"
                );
                process::exit(2);
            };
            if st.build_kind.replace(emit_kind).is_some() {
                eprintln!("loi: emit kind specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

fn parse_profile_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "-g" | "--debug" => {
            if st.profile.replace(BuildProfile::Debug).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "--release" => {
            if st.profile.replace(BuildProfile::Release).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "--profile" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!(
                    "loi: '--profile' requires a level (debug, release, size, o0..o3, os, oz)"
                );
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
            if st.profile.replace(parsed).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O" | "--opt" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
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
            if st.profile.replace(parsed).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "--rebuild" => st.rebuild = true,
        _ => return false,
    }
    true
}

fn parse_profile_shorthand(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "-O0" => {
            if st.profile.replace(BuildProfile::O0).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O1" => {
            if st.profile.replace(BuildProfile::O1).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O2" => {
            if st.profile.replace(BuildProfile::O2).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-O3" => {
            if st.profile.replace(BuildProfile::O3).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-Os" => {
            if st.profile.replace(BuildProfile::Os).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        "-Oz" => {
            if st.profile.replace(BuildProfile::Oz).is_some() {
                eprintln!("loi: build profile specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

fn parse_emit_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--emit-c" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-c' requires a path");
                process::exit(2);
            };
            if st.emit_c.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: generated C path specified more than once");
                process::exit(2);
            }
        }
        "--emit-h" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-h' requires a path");
                process::exit(2);
            };
            if st.emit_h.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: header path specified more than once");
                process::exit(2);
            }
        }
        "--arena-size" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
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
            if st.arena_size.replace(parsed).is_some() {
                eprintln!("loi: arena size specified more than once");
                process::exit(2);
            }
        }
        "--source-map" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--source-map' requires a path");
                process::exit(2);
            };
            if st.source_map.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: source map path specified more than once");
                process::exit(2);
            }
        }
        "--emit-ir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-ir' requires a path");
                process::exit(2);
            };
            if st.emit_ir.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: IR output path specified more than once");
                process::exit(2);
            }
        }
        "--emit-llvm-ir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--emit-llvm-ir' requires a path");
                process::exit(2);
            };
            if st.emit_llvm_ir.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: LLVM IR output path specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

fn parse_backend_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--backend" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--backend' requires 'c', 'llvm', 'wasm' or 'tcc'");
                process::exit(2);
            };
            if value != "c"
                && value != "llvm"
                && value != "tcc"
                && value != "auto"
                && value != "wasm"
            {
                eprintln!(
                    "loi: unknown backend '{value}' (expected 'c', 'llvm', 'wasm', 'tcc' or 'auto')"
                );
                process::exit(2);
            }
            if st.backend.replace(value.clone()).is_some() {
                eprintln!("loi: backend specified more than once");
                process::exit(2);
            }
        }
        "--target" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--target' requires a value (e.g. wasm32-wasi)");
                process::exit(2);
            };
            if st.target.replace(value.clone()).is_some() {
                eprintln!("loi: target specified more than once");
                process::exit(2);
            }
        }
        // TODO(asm): evoluir o backend x86-64 e reabilitar `--emit-asm`;
        // o rascunho atual não gera código executável.
        "--emit-asm" => {
            eprintln!(
                "loi: '--emit-asm' is disabled: the x86-64 assembly backend is an unfinished draft and does not generate runnable code; use 'loi gen' or '--emit-c' and compile the result with cc"
            );
            process::exit(2);
        }
        "--cc-flag" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--cc-flag' requires a value");
                process::exit(2);
            };
            st.cc_flags.push(value.clone());
        }
        "--c-source" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--c-source' requires a path");
                process::exit(2);
            };
            st.c_sources.push(PathBuf::from(value));
        }
        "--auto-c-source" => {
            if st.auto_c_source {
                eprintln!("loi: '--auto-c-source' specified more than once");
                process::exit(2);
            }
            st.auto_c_source = true;
        }
        _ => return false,
    }
    true
}

fn parse_build_tool_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--check" => {
            st.bind_check = true;
        }
        // `--strict` is accepted for `loi bind verify --strict`; verify is
        // always strict.
        "--strict" => {}

        "--feature" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--feature' requires a name");
                process::exit(2);
            };
            if value.is_empty() {
                eprintln!("loi: '--feature' requires a non-empty name");
                process::exit(2);
            }
            st.features.push(value.clone());
        }
        "--no-default-features" => {
            if st.no_default_features {
                eprintln!("loi: '--no-default-features' specified more than once");
                process::exit(2);
            }
            st.no_default_features = true;
        }
        "--timings" => {
            st.timings = true;
        }
        "--explain" => {
            st.explain = true;
        }
        "--graph" => {
            st.graph = true;
        }
        "--why" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--why' requires a module name");
                process::exit(2);
            };
            if st.why.replace(value.clone()).is_some() {
                eprintln!("loi: '--why' specified more than once");
                process::exit(2);
            }
        }
        "--unity" => {
            st.unity = true;
        }
        "--jobs" | "-j" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--jobs' requires a number");
                process::exit(2);
            };
            let parsed = value.parse::<usize>().unwrap_or(0);
            if parsed == 0 {
                eprintln!("loi: invalid --jobs value '{value}'");
                process::exit(2);
            }
            st.jobs = Some(parsed);
        }
        "--lib-dir" | "--stdlib-dir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--lib-dir' requires a path");
                process::exit(2);
            };
            let dir = PathBuf::from(value);
            if !dir.is_dir() {
                eprintln!("loi: '--lib-dir' is not a directory: {}", dir.display());
                process::exit(2);
            }
            st.lib_dirs.push(dir);
        }
        _ => return false,
    }
    true
}

fn parse_package_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--path" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--path' requires a value");
                process::exit(2);
            };
            if st.add_path.replace(value.clone()).is_some() {
                eprintln!("loi: '--path' specified more than once");
                process::exit(2);
            }
        }
        "--git" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--git' requires a value");
                process::exit(2);
            };
            if st.add_git.replace(value.clone()).is_some() {
                eprintln!("loi: '--git' specified more than once");
                process::exit(2);
            }
        }
        "--branch" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--branch' requires a value");
                process::exit(2);
            };
            if st.add_branch.replace(value.clone()).is_some() {
                eprintln!("loi: '--branch' specified more than once");
                process::exit(2);
            }
        }
        "--tag" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--tag' requires a value");
                process::exit(2);
            };
            if st.add_tag.replace(value.clone()).is_some() {
                eprintln!("loi: '--tag' specified more than once");
                process::exit(2);
            }
        }
        "--rev" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--rev' requires a value");
                process::exit(2);
            };
            if st.add_rev.replace(value.clone()).is_some() {
                eprintln!("loi: '--rev' specified more than once");
                process::exit(2);
            }
        }
        "--subdir" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--subdir' requires a value");
                process::exit(2);
            };
            if st.add_subdir.replace(value.clone()).is_some() {
                eprintln!("loi: '--subdir' specified more than once");
                process::exit(2);
            }
        }
        "--build" => {
            if st.add_build {
                eprintln!("loi: '--build' specified more than once");
                process::exit(2);
            }
            st.add_build = true;
        }
        "--packages" => {
            if st.clean_packages {
                eprintln!("loi: '--packages' specified more than once");
                process::exit(2);
            }
            st.clean_packages = true;
        }
        _ => return false,
    }
    true
}

fn parse_editor_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--line" | "--column" => {
            let flag = args[*index].clone();
            *index += 1;
            let Some(value) = args.get(*index) else {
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
            let slot = if flag == "--line" {
                &mut st.line
            } else {
                &mut st.column
            };
            if slot.replace(parsed).is_some() {
                eprintln!("loi: '{flag}' specified more than once");
                process::exit(2);
            }
        }
        "--kind" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--kind' requires an LSP info kind");
                process::exit(2);
            };
            if value != "completion" && loi::InfoKind::parse(value).is_none() {
                eprintln!(
                    "loi: unknown info kind '{value}' (expected completion, hover, definition, signature, references, prepareRename, rename, documentSymbol, semanticTokens, inlayHint or foldingRange)"
                );
                process::exit(2);
            }
            if st.kind.replace(value.clone()).is_some() {
                eprintln!("loi: '--kind' specified more than once");
                process::exit(2);
            }
        }
        "--uri" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--uri' requires a document URI");
                process::exit(2);
            };
            if st.uri.replace(value.clone()).is_some() {
                eprintln!("loi: '--uri' specified more than once");
                process::exit(2);
            }
        }
        "--buffer" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--buffer' requires a path");
                process::exit(2);
            };
            if st.buffer.replace(PathBuf::from(value)).is_some() {
                eprintln!("loi: '--buffer' specified more than once");
                process::exit(2);
            }
        }
        "--new-name" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--new-name' requires a name");
                process::exit(2);
            };
            if st.new_name.replace(value.clone()).is_some() {
                eprintln!("loi: '--new-name' specified more than once");
                process::exit(2);
            }
        }
        _ => return false,
    }
    true
}

fn parse_color_options(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    match args[*index].as_str() {
        "--error-format" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--error-format' requires 'human', 'short' or 'json'");
                process::exit(2);
            };
            let Some(parsed) = ErrorFormat::parse(value) else {
                eprintln!(
                    "loi: unknown error format '{value}' (expected 'human', 'short' or 'json')"
                );
                process::exit(2);
            };
            st.error_format = parsed;
        }
        value if value.starts_with("--error-format=") => {
            let value = &value["--error-format=".len()..];
            let Some(parsed) = ErrorFormat::parse(value) else {
                eprintln!(
                    "loi: unknown error format '{value}' (expected 'human', 'short' or 'json')"
                );
                process::exit(2);
            };
            st.error_format = parsed;
        }
        "--color" => {
            *index += 1;
            let Some(value) = args.get(*index) else {
                eprintln!("loi: '--color' requires 'auto', 'always' or 'never'");
                process::exit(2);
            };
            let Some(parsed) = ColorChoice::parse(value) else {
                eprintln!(
                    "loi: unknown color choice '{value}' (expected 'auto', 'always' or 'never')"
                );
                process::exit(2);
            };
            st.color = parsed;
        }
        value if value.starts_with("--color=") => {
            let value = &value["--color=".len()..];
            let Some(parsed) = ColorChoice::parse(value) else {
                eprintln!(
                    "loi: unknown color choice '{value}' (expected 'auto', 'always' or 'never')"
                );
                process::exit(2);
            };
            st.color = parsed;
        }
        _ => return false,
    }
    true
}

fn parse_option(st: &mut ParseState, args: &[String], index: &mut usize) -> bool {
    if parse_output_options(st, args, index) {
        return true;
    }
    if parse_profile_options(st, args, index) {
        return true;
    }
    if parse_profile_shorthand(st, args, index) {
        return true;
    }
    if parse_emit_options(st, args, index) {
        return true;
    }
    if parse_backend_options(st, args, index) {
        return true;
    }
    if parse_build_tool_options(st, args, index) {
        return true;
    }
    if parse_package_options(st, args, index) {
        return true;
    }
    if parse_editor_options(st, args, index) {
        return true;
    }
    if parse_color_options(st, args, index) {
        return true;
    }
    false
}

fn validate_paths_and_mode(st: &ParseState, mode: &str) {
        let project_command = matches!(
            mode,
            "make" | "fetch" | "update" | "tree" | "remove" | "add"
        );
        if st.paths.is_empty() && !project_command && !(mode == "clean" && st.clean_packages) {
            eprintln!("loi: no input file specified");
            process::exit(2);
        }
        if mode == "make" && !st.paths.is_empty() {
            eprintln!("loi: 'make' does not accept input files");
            process::exit(2);
        }
        if mode == "init" && st.paths.len() != 1 {
            eprintln!("loi: 'init' requires exactly one project name");
            process::exit(2);
        }
        if matches!(mode, "remove" | "add") && st.paths.is_empty() {
            eprintln!("loi: '{}' requires a package name", mode);
            process::exit(2);
        }
        if mode == "remove" && st.paths.len() != 1 {
            eprintln!("loi: 'remove' accepts exactly one package name");
            process::exit(2);
        }

        // Single-file modes only use the first path. `bind` takes a subcommand
        // plus any number of package names.
        if !matches!(
            mode,
            "build" | "test" | "bind" | "update" | "fetch" | "tree"
        ) && st.paths.len() > 1
        {
            eprintln!("loi: '{}' accepts only one input file", mode);
            process::exit(2);
        }
}

fn validate_option_modes_a(st: &ParseState, mode: &str) {
        if st.bind_check && mode != "bind" {
            eprintln!("loi: '--check' is only supported by 'bind generate'");
            process::exit(2);
        }
        if st.clean_packages && mode != "clean" {
            eprintln!("loi: '--packages' is only supported by 'clean'");
            process::exit(2);
        }
        if (!st.features.is_empty() || st.no_default_features)
            && !matches!(mode, "build" | "gen" | "check" | "make" | "test")
        {
            eprintln!(
                "loi: '--feature' and '--no-default-features' are only supported by 'build', 'gen', 'check', 'make' and 'test'"
            );
            process::exit(2);
        }

        if st.output.is_some() && !matches!(mode, "gen" | "build" | "clean") {
            eprintln!("loi: '-o' is only supported by 'gen', 'build' and 'clean'");
            process::exit(2);
        }
        if st.obj_dir.is_some() && mode != "build" {
            eprintln!("loi: '--obj-dir' is only supported by 'build'");
            process::exit(2);
        }
        if st.build_kind.is_some() && mode != "build" {
            eprintln!("loi: '--emit' is only supported by 'build'");
            process::exit(2);
        }
        if st.profile.is_some() && mode != "build" {
            eprintln!("loi: '--debug' and '--release' are only supported by 'build'");
            process::exit(2);
        }
        if st.rebuild && mode != "build" {
            eprintln!("loi: '--rebuild' is only supported by 'build'");
            process::exit(2);
        }
        if (st.explain || st.graph || st.why.is_some()) && mode != "build" {
            eprintln!("loi: '--explain', '--graph' and '--why' are only supported by 'build'");
            process::exit(2);
        }
        if st.emit_c.is_some() && mode != "build" {
            eprintln!("loi: '--emit-c' is only supported by 'build'");
            process::exit(2);
        }
        if st.emit_h.is_some() && !matches!(mode, "gen" | "build") {
            eprintln!("loi: '--emit-h' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if st.arena_size.is_some() && mode != "build" {
            eprintln!("loi: '--arena-size' is only supported by 'build'");
            process::exit(2);
        }
        if st.emit_ir.is_some() && !matches!(mode, "gen" | "build") {
            eprintln!("loi: '--emit-ir' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if st.emit_llvm_ir.is_some() && mode != "gen" {
            eprintln!("loi: '--emit-llvm-ir' is only supported by 'gen'");
            process::exit(2);
        }
        if st.backend.is_some() && mode != "build" {
            eprintln!("loi: '--backend' is only supported by 'build'");
            process::exit(2);
        }
}

fn validate_option_modes_b(st: &ParseState, mode: &str) {
        if st.target.is_some() && !matches!(mode, "build" | "check" | "gen") {
            eprintln!("loi: '--target' is only supported by 'build', 'check' and 'gen'");
            process::exit(2);
        }
        if st.source_map.is_some() && !matches!(mode, "gen" | "build") {
            eprintln!("loi: '--source-map' is only supported by 'gen' and 'build'");
            process::exit(2);
        }
        if !st.cc_flags.is_empty() && mode != "build" {
            eprintln!("loi: '--cc-flag' is only supported by 'build'");
            process::exit(2);
        }
        if !st.c_sources.is_empty() && mode != "build" {
            eprintln!("loi: '--c-source' is only supported by 'build'");
            process::exit(2);
        }
        if st.auto_c_source && mode != "build" {
            eprintln!("loi: '--auto-c-source' is only supported by 'build'");
            process::exit(2);
        }
        if !st.lib_dirs.is_empty()
            && !matches!(
                mode,
                "check" | "gen" | "build" | "complete" | "semantic-info"
            )
        {
            eprintln!(
                "loi: '--lib-dir' is only supported by 'check', 'gen', 'build', 'complete' and 'semantic-info'"
            );
            process::exit(2);
        }
        if (st.line.is_some() || st.column.is_some())
            && !matches!(mode, "complete" | "lsp-info" | "semantic-info")
        {
            eprintln!(
                "loi: '--line' and '--column' are only supported by 'complete', 'lsp-info' and 'semantic-info'"
            );
            process::exit(2);
        }
}

fn validate_kind_mode(st: &ParseState, mode: &str) {
        if mode == "complete" && (st.line.is_none() || st.column.is_none()) {
            eprintln!("loi: 'complete' requires both '--line' and '--column'");
            process::exit(2);
        }
        if st.kind.is_some() && !matches!(mode, "lsp-info" | "semantic-info") {
            eprintln!("loi: '--kind' is only supported by 'lsp-info' and 'semantic-info'");
            process::exit(2);
        }
        if st.uri.is_some() && !matches!(mode, "lsp-info" | "semantic-info") {
            eprintln!("loi: '--uri' is only supported by 'lsp-info' and 'semantic-info'");
            process::exit(2);
        }
        if st.buffer.is_some() && mode != "semantic-info" {
            eprintln!("loi: '--buffer' is only supported by 'semantic-info'");
            process::exit(2);
        }
        if st.new_name.is_some() && mode != "lsp-info" {
            eprintln!("loi: '--new-name' is only supported by 'lsp-info'");
            process::exit(2);
        }
        if matches!(mode, "lsp-info" | "semantic-info") {
            let Some(kind_value) = st.kind.as_deref() else {
                eprintln!("loi: '{mode}' requires '--kind'");
                process::exit(2);
            };
            if mode == "semantic-info" && kind_value == "completion" {
                if st.line.is_none() || st.column.is_none() {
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
                if needs_position && (st.line.is_none() || st.column.is_none()) {
                    eprintln!(
                        "loi: '{mode} --kind {kind_value}' requires both '--line' and '--column'"
                    );
                    process::exit(2);
                }
                if matches!(parsed_kind, loi::InfoKind::Rename) && st.new_name.is_none() {
                    eprintln!("loi: '{mode} --kind rename' requires '--new-name'");
                    process::exit(2);
                }
            }
        }
}

fn validate_multi_output(st: &ParseState, mode: &str) {
        // Multi-object builds (several inputs or an explicit object directory)
        // need an explicit output name instead of defaulting to ./a.out.
        if mode == "build" && st.output.is_none() && (st.paths.len() > 1 || st.obj_dir.is_some()) {
            eprintln!("loi: multi-file build requires '-o OUTPUT'");
            process::exit(2);
        }
}
