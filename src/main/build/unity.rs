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
    let (registry, all_sources, fingerprints) =
        load_unity_registry(paths, diagnostics, &lib_dirs, &cache_dir, timings);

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
    let expanded = check_unity_program(
        &registry,
        &merged,
        &fingerprints,
        primary_path,
        &cache_dir,
        diagnostics,
        timings,
    );
    let semantic_key = semantic_stage_key(&fingerprints);
    let (mono_program, _) =
        monomorphize_stage_cached(&cache_dir, &semantic_key, &expanded, timings);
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

    let (compiler, archiver, arena_flag) = unity_tools(kind, arena_size);

    // Write C source
    let c_path = write_unity_source(&c_source);

    compile_unity_output(
        &compiler,
        archiver.as_ref(),
        kind,
        profile,
        &cc_flags,
        arena_flag.as_deref(),
        &output_path,
        &c_path,
        &link_sources,
        &link_inputs,
        &extern_flows,
        diagnostics,
        timings,
    );
    let _ = fs::remove_file(&c_path);
    timings.record_cache_hit(&output_path.display().to_string(), false);
    timings.finish("done");
}

/// Resolve the C compiler, optional archiver and arena define for a build.
pub(crate) fn unity_tools(
    kind: BuildKind,
    arena_size: Option<u64>,
) -> (Tool, Option<Tool>, Option<String>) {
    let compiler = Tool::from_env("CC", "cc");
    let archiver = (kind == BuildKind::Library).then(|| Tool::from_env("AR", "ar"));
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));
    (compiler, archiver, arena_flag)
}

/// Write the generated unity C source to a temporary file.
pub(crate) fn write_unity_source(c_source: &str) -> PathBuf {
    let c_path = temporary_c_path();
    if let Err(error) = fs::write(&c_path, c_source) {
        eprintln!("loi: {}: {error}", c_path.display());
        process::exit(1);
    }
    c_path
}

/// Expand and check the merged unity program, reporting diagnostics.
pub(crate) fn check_unity_program(
    registry: &ModuleRegistry,
    merged: &loi::Program,
    fingerprints: &[ModuleFingerprint],
    primary_path: &Path,
    cache_dir: &Path,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) -> loi::Program {
    let primary_source = fs::read_to_string(primary_path).unwrap_or_default();
    let primary_id = registry
        .by_path
        .get(&canonical_key(primary_path))
        .copied()
        .unwrap_or(0);
    let primary = loi::Program {
        items: registry.modules[primary_id].items.clone(),
    };
    let expanded = expand_for_build(merged, primary_path, &primary_source, diagnostics);
    let semantic_key = semantic_stage_key(fingerprints);
    let check_diagnostics =
        check_stage_cached(cache_dir, &semantic_key, &expanded, &primary, timings);
    report_diagnostics(
        primary_path,
        &primary_source,
        &check_diagnostics,
        diagnostics,
    );
    timings.mark("check");
    expanded
}

/// Load every source of a unity build into one registry.
pub(crate) fn load_unity_registry(
    paths: &[PathBuf],
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
    cache_dir: &Path,
    timings: &mut Timings,
) -> (ModuleRegistry, String, Vec<ModuleFingerprint>) {
    let mut registry = ModuleRegistry::default();
    registry.cache_dir = Some(cache_dir.to_path_buf());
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
        all_sources.push('\n');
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
    let fingerprints = compute_module_fingerprints(&registry.modules);
    write_module_interfaces(cache_dir, &registry.modules, &fingerprints);
    timings.record_stage("parse", registry.parse_hits, registry.parse_misses);
    (registry, all_sources, fingerprints)
}

/// Compile the generated unity C source to the requested output kind.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_unity_output(
    compiler: &Tool,
    archiver: Option<&Tool>,
    kind: BuildKind,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    arena_flag: Option<&str>,
    output_path: &Path,
    c_path: &Path,
    link_sources: &[PathBuf],
    link_inputs: &[String],
    extern_flows: &[ExternFlow],
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    timings.record_link(kind != BuildKind::Object);
    timings.mark("compile+link");
    let success = match kind {
        BuildKind::Exe => {
            let exe_link_context = LinkContext {
                extern_flows: extern_flows.to_vec(),
                options: diagnostics,
            };
            compile_c(
                compiler,
                profile,
                cc_flags,
                arena_flag,
                output_path,
                c_path,
                link_sources,
                false,
                link_inputs,
                Some(&exe_link_context),
            )
        }
        BuildKind::Object => compile_c(
            compiler,
            profile,
            cc_flags,
            arena_flag,
            output_path,
            c_path,
            &[],
            true,
            &[],
            None,
        ),
        BuildKind::Library => build_library(
            compiler,
            archiver.expect("archiver is configured for libraries"),
            profile,
            cc_flags,
            arena_flag,
            output_path,
            c_path,
            link_sources,
        ),
    };
    if !success {
        process::exit(1);
    }
}
