//! Unity build: merge sources into one translation unit.

use super::*;

/// Unity build: merge all sources into a single translation unit for fast clean builds.
pub(crate) fn build_unity(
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
    // Augment lib_dirs with package manager library roots and build config
    // before loading modules: package imports must resolve during parsing.
    let (lib_dirs, package_build_config) = augment_lib_dirs_with_packages(lib_dirs, primary_path);

    // Load all modules into a single program
    let unity_output = output
        .map(Path::to_path_buf)
        .unwrap_or_else(|| kind.default_output(primary_path));
    let cache_dir = module_cache_dir(&unity_output);
    let mut registry = ModuleRegistry::default();
    registry.cache_dir = Some(cache_dir.clone());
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
            &lib_dirs,
            &mut registry,
            &mut Vec::new(),
            false,
        );
        if let Some(&id) = registry.by_path.get(&canonical_key(input_path)) {
            registry.roots.push(id);
        }
    }
    let fingerprints = compute_module_fingerprints(&registry.modules);
    write_module_interfaces(&cache_dir, &registry.modules, &fingerprints);
    timings.record_stage("parse", registry.parse_hits, registry.parse_misses);

    let bindings = resolve_bindings(&module_fingerprint_paths(&fingerprints), &lib_dirs);
    let cc_flags = merge_package_cc_flags(
        effective_cc_flags(cc_flags, &bindings),
        &package_build_config,
    );
    let c_sources = effective_c_sources(c_sources, &bindings);
    let link_inputs = merge_package_link_inputs(bindings.link_inputs(), &package_build_config);
    let (merged_items, _) = resolve_and_flatten(&registry, diagnostics);
    let merged = loi::Program {
        items: merged_items,
    };
    timings.mark("resolve+check");

    // Check the merged program
    let primary_source = fs::read_to_string(primary_path).unwrap_or_default();
    let primary_id = registry
        .by_path
        .get(&canonical_key(primary_path))
        .copied()
        .unwrap_or(0);
    let primary = loi::Program {
        items: registry.modules[primary_id].items.clone(),
    };
    let expanded = expand_for_build(&merged, primary_path, &primary_source, diagnostics);
    let semantic_key = semantic_stage_key(&fingerprints);
    let check_path = stage_cache_path(&cache_dir, "check", &semantic_key);
    let check_diagnostics = match read_stage_cache::<Vec<loi::Diagnostic>>(&check_path) {
        Some(diagnostics) => {
            timings.record_stage("check", 1, 0);
            diagnostics
        }
        None => {
            let diagnostics = loi::check_expanded_with_warnings_from(&expanded, &primary);
            timings.record_stage("check", 0, 1);
            if !diagnostics.iter().any(loi::Diagnostic::is_error) {
                write_stage_cache(&check_path, &diagnostics);
            }
            diagnostics
        }
    };
    report_diagnostics(
        primary_path,
        &primary_source,
        &check_diagnostics,
        diagnostics,
    );
    timings.mark("check");

    let mono_path = stage_cache_path(&cache_dir, "monomorphize", &semantic_key);
    let mono_program = match read_stage_cache::<MonoStageCache>(&mono_path) {
        Some(mut stage) => {
            loi::optimize::optimize_program(&mut stage.program);
            timings.record_stage("monomorphize", 1, 0);
            stage.program
        }
        None => {
            let (mut program, mono_errors, instances) = loi::monomorphize_with_instances(&expanded);
            if let Some(error) = mono_errors.first() {
                eprintln!(
                    "loi: {}:{}: {}",
                    error.span.line, error.span.column, error.message
                );
                process::exit(1);
            }
            loi::optimize::optimize_program(&mut program);
            write_stage_cache(
                &mono_path,
                &MonoStageCache {
                    program: program.clone(),
                    instances,
                },
            );
            timings.record_stage("monomorphize", 0, 1);
            program
        }
    };
    // Generate C for the whole program
    let c_source = match loi::generate_c_prepared(&mono_program, None, None, true) {
        Ok(c_source) => c_source,
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    };
    timings.mark("codegen");

    // Collect extern flows and link sources
    let extern_flows = collect_extern_flows(&all_sources, primary_path, &lib_dirs);
    let link_sources = with_auto_c_sources(
        &c_sources,
        auto_c_source,
        &extern_flows,
        &lib_dirs,
        diagnostics,
    );

    let output_path = unity_output;
    ensure_distinct_output(primary_path, &output_path);

    let compiler = Tool::from_env("CC", "cc");
    let archiver = (kind == BuildKind::Library).then(|| Tool::from_env("AR", "ar"));
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));

    // Write C source
    let c_path = temporary_c_path();
    if let Err(error) = fs::write(&c_path, &c_source) {
        eprintln!("loi: {}: {error}", c_path.display());
        process::exit(1);
    }

    // Compile and link
    timings.record_link(kind != BuildKind::Object);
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
                &cc_flags,
                arena_flag.as_deref(),
                &output_path,
                &c_path,
                &link_sources,
                false,
                &link_inputs,
                Some(&exe_link_context),
            )
        }
        BuildKind::Object => compile_c(
            &compiler,
            profile,
            &cc_flags,
            arena_flag.as_deref(),
            &output_path,
            &c_path,
            &[],
            true,
            &[],
            None,
        ),
        BuildKind::Library => build_library(
            &compiler,
            archiver
                .as_ref()
                .expect("archiver is configured for libraries"),
            profile,
            &cc_flags,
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
