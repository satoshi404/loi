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

pub(crate) struct ParseState {
    pub(crate) paths: Vec<PathBuf>,
    pub(crate) output: Option<PathBuf>,
    pub(crate) obj_dir: Option<PathBuf>,
    pub(crate) build_kind: Option<BuildKind>,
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
    pub(crate) features: Vec<String>,
    pub(crate) no_default_features: bool,
    pub(crate) add_path: Option<String>,
    pub(crate) add_git: Option<String>,
    pub(crate) add_branch: Option<String>,
    pub(crate) add_tag: Option<String>,
    pub(crate) add_rev: Option<String>,
    pub(crate) add_subdir: Option<String>,
    pub(crate) add_build: bool,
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
