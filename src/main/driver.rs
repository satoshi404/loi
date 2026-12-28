//! Command-line driver: installs the configuration and runs the selected mode.
//!
//! `mod.rs` only reads the arguments and calls `run`. Each mode lives in
//! `commands` or `build`; this file only dispatches.

use super::*;

/// Runs one invocation of the compiler from the raw process arguments.
pub(crate) fn run(raw_args: Vec<OsString>) {
    // `loi lsp` is a long-running stdio server, not a compiler mode that reads
    // a source file. Handle it before option parsing so it accepts --probe and
    // --stdio like a standalone language server.
    if raw_args.get(1).and_then(|arg| arg.to_str()) == Some("lsp") {
        if let Err(error) = loi::lsp_launcher::run_from(raw_args.into_iter().skip(2)) {
            eprintln!("loi lsp: {error}");
            process::exit(1);
        }
        return;
    }

    let mut options = Options::parse();
    install_cfg(&options);
    if run_project_mode(&options) {
        return;
    }

    // Project-local `stdlib/` directories still win because the resolver checks
    // them first; this only makes toolchain packages (`build`, `std`, ...)
    // available to standalone projects and editor checks that pass no roots.
    options.lib_dirs = with_toolchain_lib_dirs(&options.lib_dirs);

    // Single-file modes read the source from the first path.
    let primary_path = options.paths.first().expect("path should exist");
    let source = read_source(primary_path);
    let diagnostics = DiagnosticOptions {
        format: options.error_format,
        color: options.color,
    };

    if options.mode == "build"
        && run_llvm_or_check_backend(&options, primary_path, &source, diagnostics)
    {
        return;
    }
    dispatch_single_mode(&options, primary_path, &source, diagnostics);
}

/// Installs the active `@cfg` set and the environment children inherit.
fn install_cfg(options: &Options) {
    // One feature set per compiler process. `@cfg`, the checker, both backends
    // and the build cache read it through `attributes::active_cfg`.
    let no_default_features = options.no_default_features || env_flag("LOI_NO_DEFAULT_FEATURES");
    let features = resolve_features(options, no_default_features);
    let target = match options.target.as_deref() {
        Some(value) => match loi::attributes::Target::parse(value) {
            Some(t) => t,
            None => {
                eprintln!(
                    "loi: unknown target '{value}' (supported: wasm32-wasi, x86_64-pc-windows-msvc, x86_64-unknown-linux-gnu, aarch64-unknown-linux-gnu, aarch64-apple-darwin, x86_64-apple-darwin)"
                );
                process::exit(2);
            }
        },
        None => loi::attributes::Target::host(),
    };
    loi::attributes::install_cfg(
        loi::attributes::CfgSet::for_target(target.clone()).with_features(features.iter().cloned()),
    );
    // Every child build (`loi make`, `loi test`, `loi bind`) must compile with
    // the same set, so publish it through the environment it inherits.
    unsafe {
        env::set_var("LOI_FEATURES", features.join(","));
        env::set_var(
            "LOI_NO_DEFAULT_FEATURES",
            if no_default_features { "1" } else { "0" },
        );
    }
}

/// Reads the primary source file or exits with a CLI error.
fn read_source(path: &Path) -> String {
    match fs::read_to_string(path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("loi: {}: {error}", path.display());
            process::exit(1);
        }
    }
}

/// Runs a project-level mode. Returns `true` when the mode was handled.
fn run_project_mode(options: &Options) -> bool {
    if options.mode == "init" {
        init_project(&options.paths[0]);
        return true;
    }
    if options.mode == "make" {
        make_project();
        return true;
    }
    if options.mode == "test" {
        run_tests(&options.paths);
        return true;
    }
    if options.mode == "clean" {
        clean_source(options);
        return true;
    }
    if options.mode == "bind" {
        run_bind(options);
        return true;
    }
    if options.mode == "add" {
        run_add(options);
        return true;
    }
    if options.mode == "remove" {
        run_remove(options);
        return true;
    }
    if options.mode == "update" {
        run_update(options);
        return true;
    }
    if options.mode == "fetch" {
        run_fetch(options);
        return true;
    }
    if options.mode == "tree" {
        run_tree(options);
        return true;
    }
    false
}

/// Handles the LLVM branch of `loi build` and validates the backend target.
/// Returns `true` when the build was already handled and the driver must stop.
fn run_llvm_or_check_backend(
    options: &Options,
    primary_path: &Path,
    source: &str,
    diagnostics: DiagnosticOptions,
) -> bool {
    let requested_target = options.target.as_deref().map(str::to_string);
    let resolved_backend = match options.backend.as_deref() {
        Some("auto") => resolve_auto_backend(options, primary_path),
        Some("wasm") => "llvm".to_string(),
        Some(other) => other.to_string(),
        None => {
            if requested_target
                .as_deref()
                .is_some_and(|t| t.starts_with("wasm32"))
            {
                "llvm".to_string()
            } else {
                "c".to_string()
            }
        }
    };
    let cfg_target = loi::attributes::active_cfg().target.clone();
    let llvm_target = loi::LlvmTarget::from_target(&cfg_target);
    if resolved_backend == "llvm" {
        build_llvm_source(options, primary_path, source, diagnostics, llvm_target);
        return true;
    }
    if resolved_backend != "llvm" && cfg_target.is_wasm32() {
        eprintln!("loi: --target wasm32 is only supported with --backend llvm/wasm");
        process::exit(2);
    }
    // Cross-compiling via the C backend: we still emit correct C and honor
    // @cfg for the requested target, but do not drive a cross linker here.
    // The user can supply --cc-flag/CC for a cross toolchain.
    let _ = requested_target;
    if resolved_backend == "tcc" {
        if !command_available("tcc") {
            eprintln!("loi: 'tcc' not found; falling back to the C backend");
        } else {
            unsafe {
                std::env::set_var("CC", "tcc");
            }
        }
    }
    false
}

/// Runs the single-file modes selected by `options.mode`.
fn dispatch_single_mode(
    options: &Options,
    primary_path: &Path,
    source: &str,
    diagnostics: DiagnosticOptions,
) {
    match options.mode.as_str() {
        "lex" => lex(source, primary_path, diagnostics),
        "parse" => parse_source(source, primary_path, diagnostics),
        "fmt" => format_source(source, primary_path, diagnostics),
        "check" => check_source(source, primary_path, diagnostics, &options.lib_dirs),
        "complete" => complete_source(
            source,
            primary_path,
            options.line.expect("'--line' is required for 'complete'"),
            options
                .column
                .expect("'--column' is required for 'complete'"),
            &options.lib_dirs,
        ),
        "lsp-info" => lsp_info_source(
            source,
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
            source,
            primary_path,
            options.output.as_deref(),
            options.emit_h.as_deref(),
            options.source_map.as_deref(),
            options.emit_ir.as_deref(),
            options.emit_llvm_ir.as_deref(),
            diagnostics,
            &options.lib_dirs,
        ),
        "build" => run_c_build(options, primary_path, diagnostics),
        other => {
            eprintln!(
                "loi: unknown mode '{other}' (expected 'lex', 'parse', 'fmt', 'check', 'complete', 'lsp-info', 'semantic-info', 'gen', 'build', 'clean', 'init' or 'make')"
            );
            process::exit(2);
        }
    }
}

/// Runs the C11 build path for `loi build`.
fn run_c_build(options: &Options, primary_path: &Path, diagnostics: DiagnosticOptions) {
    let mut timings = Timings::new(options.timings);
    let jobs = options.jobs.unwrap_or_else(|| {
        std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(1)
    });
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
            explain: options.explain,
            graph: options.graph,
            why: options.why.as_deref(),
        },
        diagnostics,
        &mut timings,
    );
    timings.print();
}
