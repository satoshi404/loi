//! Command-line driver for the Loi compiler.
//!
//! Reads the arguments, selects the command and delegates to the library
//! modules. The compiler logic lives in `src/lib.rs` and its modules.

use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{Duration, Instant};

use std::collections::{HashMap, HashSet};

use loi::modules::{ItemBinding, ModuleExport, ModuleView, ResolutionContext};
use loi::package::{Lockfile, PackageGraph, resolver::resolve};
use loi::{ColorChoice, ErrorFormat};

mod help;
#[cfg(test)]
mod testes;
mod cli;
mod commands;
mod build;
mod loading;

use help::help_for_option;
use cli::*;
use commands::*;
use build::*;
use loading::*;

fn main() {
    // `loi lsp` is a long-running stdio server, not a compiler mode that reads
    // a source file. Handle it before option parsing so it accepts --probe and
    // --stdio like a standalone language server.
    let raw_args = env::args_os().collect::<Vec<_>>();
    if raw_args.get(1).and_then(|arg| arg.to_str()) == Some("lsp") {
        if let Err(error) = loi::lsp_launcher::run_from(raw_args.into_iter().skip(2)) {
            eprintln!("loi lsp: {error}");
            process::exit(1);
        }
        return;
    }

    let mut options = Options::parse();

    // One feature set per compiler process. `@cfg`, the checker, both backends
    // and the build cache read it through `attributes::active_cfg`.
    let no_default_features = options.no_default_features || env_flag("LOI_NO_DEFAULT_FEATURES");
    let features = resolve_features(&options, no_default_features);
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
    if options.mode == "bind" {
        run_bind(&options);
        return;
    }
    if options.mode == "add" {
        run_add(&options);
        return;
    }
    if options.mode == "remove" {
        run_remove(&options);
        return;
    }
    if options.mode == "update" {
        run_update(&options);
        return;
    }
    if options.mode == "fetch" {
        run_fetch(&options);
        return;
    }
    if options.mode == "tree" {
        run_tree(&options);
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
            build_llvm_source(&options, primary_path, &source, diagnostics, llvm_target);
            return;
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
        other => {
            eprintln!(
                "loi: unknown mode '{other}' (expected 'lex', 'parse', 'fmt', 'check', 'complete', 'lsp-info', 'semantic-info', 'gen', 'build', 'clean', 'init' or 'make')"
            );
            process::exit(2);
        }
    }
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
        .arg(if name == "tcc" {
            "-version"
        } else {
            "--version"
        })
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
            Some(BuildProfile::Release) => {
                command.arg("--release");
            }
            Some(BuildProfile::Size) => {
                command.arg("--profile").arg("size");
            }
            _ => {}
        }
        let compile_start = std::time::Instant::now();
        let compile = command.output();
        let compile_time = compile_start.elapsed();
        let Ok(compile) = compile else {
            continue;
        };
        if !compile.status.success() {
            continue;
        }
        let run_start = std::time::Instant::now();
        let run = std::process::Command::new(&output).output();
        let run_time = run_start.elapsed();
        let Ok(run) = run else {
            continue;
        };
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

    let chosen = best
        .map(|(backend, _, _)| backend)
        .unwrap_or_else(|| "c".to_string());
    write_cached_backend(&key, &chosen);
    chosen
}
