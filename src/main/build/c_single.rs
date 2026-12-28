//! Single-file C11 build path: manifest fast hit, stages, codegen and link.

use super::*;

/// Everything the single-file pipeline produces before writing and linking.
pub(crate) struct PreparedSingle {
    pub(crate) program: loi::Program,
    pub(crate) mono_program: loi::Program,
    pub(crate) c_source: String,
    pub(crate) fingerprints: Vec<ModuleFingerprint>,
    pub(crate) extern_flows: Vec<ExternFlow>,
    pub(crate) link_sources: Vec<PathBuf>,
    pub(crate) manifest_c_sources: Vec<(PathBuf, String)>,
    pub(crate) link_inputs: Vec<String>,
    pub(crate) fingerprint: String,
    pub(crate) invalidation: Invalidation,
}

/// Build paths and manifest state of one single-file build.
pub(crate) struct SinglePaths {
    pub(crate) output_path: PathBuf,
    pub(crate) manifest_path: PathBuf,
    pub(crate) stamp_path: PathBuf,
    pub(crate) old_manifest: Option<BuildManifest>,
}

/// Result of preparing the paths and initial config of a single build.
pub(crate) struct SingleBuildState {
    pub(crate) paths: SinglePaths,
    pub(crate) config: BuildConfig,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_single_source(
    paths: &[PathBuf],
    request: &BuildRequest<'_>,
    lib_dirs: &[PathBuf],
    package_build_config: &loi::package::PackageBuildConfig,
    compiler: Tool,
    archiver: Option<Tool>,
    arena_flag: Option<String>,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    let input_path = &paths[0];
    let source = read_build_source(input_path);
    let mut state = start_single_build(
        input_path,
        request,
        &compiler,
        archiver.as_ref(),
        lib_dirs,
        package_build_config,
    );
    if single_fast_path(
        state.paths.old_manifest.as_ref(),
        &state.config.config_hash,
        &state.paths.output_path,
        &state.paths.stamp_path,
        request,
        timings,
    ) {
        return;
    }

    timings.mark("manifest-check");
    let cache_dir = module_cache_dir(&state.paths.output_path);
    let prepared = prepare_single_program(
        &mut state.config,
        state.paths.old_manifest.as_ref(),
        &source,
        input_path,
        &state.paths.output_path,
        &cache_dir,
        request,
        &compiler,
        archiver.as_ref(),
        lib_dirs,
        package_build_config,
        diagnostics,
        timings,
    );
    report_single_real_build(
        &prepared,
        &state.config,
        &state.paths.output_path,
        &state.paths.stamp_path,
        request.explain,
        timings,
    );
    emit_and_compile_single(
        input_path,
        request,
        &prepared,
        &state.paths.output_path,
        &compiler,
        archiver.as_ref(),
        &state.config.cc_flags,
        arena_flag.as_deref(),
        diagnostics,
        timings,
    );
    write_single_manifest(
        &state.paths.stamp_path,
        &state.paths.manifest_path,
        &prepared,
        &state.paths.output_path,
        &state.config,
        request.emit_c,
    );
}

/// Resolve output paths, read the old manifest and compute the initial config.
pub(crate) fn start_single_build(
    input_path: &Path,
    request: &BuildRequest<'_>,
    compiler: &Tool,
    archiver: Option<&Tool>,
    lib_dirs: &[PathBuf],
    package_build_config: &loi::package::PackageBuildConfig,
) -> SingleBuildState {
    let output_path = resolve_single_output(
        input_path,
        request.kind,
        request.output,
        request.emit_c,
        request.emit_h,
    );
    let manifest_path = build_manifest_path(&output_path);
    let old_manifest = read_build_manifest(&manifest_path);
    let stamp_path = build_stamp_path(&output_path);
    let inputs = BuildConfigInputs::from_request(
        request,
        input_path,
        &output_path,
        compiler,
        archiver,
        lib_dirs,
        package_build_config,
    );
    let config = BuildConfig::from_manifest(old_manifest.as_ref(), &inputs);
    SingleBuildState {
        paths: SinglePaths {
            output_path,
            manifest_path,
            stamp_path,
            old_manifest,
        },
        config,
    }
}

pub(crate) fn read_build_source(input_path: &Path) -> String {
    match fs::read_to_string(input_path) {
        Ok(source) => source,
        Err(error) => {
            eprintln!("loi: {}: {error}", input_path.display());
            process::exit(1);
        }
    }
}

/// Output path of a single-file build, rejecting equal emit and build paths.
pub(crate) fn resolve_single_output(
    input_path: &Path,
    kind: BuildKind,
    output: Option<&Path>,
    emit_c: Option<&Path>,
    emit_h: Option<&Path>,
) -> PathBuf {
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
    output_path
}

/// Report a manifest cache hit without parsing anything.
pub(crate) fn single_fast_path(
    old_manifest: Option<&BuildManifest>,
    config_hash: &str,
    output_path: &Path,
    stamp_path: &Path,
    request: &BuildRequest<'_>,
    timings: &mut Timings,
) -> bool {
    let fast_hit = !request.rebuild
        && old_manifest.is_some_and(|manifest| {
            single_manifest_fast_hit(
                manifest,
                config_hash,
                output_path,
                stamp_path,
                request.emit_c,
                request.emit_h,
                request.emit_ir,
            )
        });
    if !fast_hit {
        return false;
    }
    let manifest = old_manifest.expect("fast hit needs a manifest");
    enter_single_fast_hit(
        manifest,
        output_path,
        request.explain,
        request.graph,
        request.why,
        timings,
    );
    true
}

/// Fast no-op: validate the manifest without parsing. Every recorded module is
/// read and hashed, but the lexer, parser, checker, codegen and toolchain are
/// all skipped.
pub(crate) fn single_manifest_fast_hit(
    manifest: &BuildManifest,
    config_hash: &str,
    output_path: &Path,
    stamp_path: &Path,
    emit_c: Option<&Path>,
    emit_h: Option<&Path>,
    emit_ir: Option<&Path>,
) -> bool {
    let mut required_outputs = vec![output_path.to_path_buf()];
    required_outputs.extend(emit_c.map(Path::to_path_buf));
    required_outputs.extend(emit_h.map(Path::to_path_buf));
    required_outputs.extend(emit_ir.map(Path::to_path_buf));
    if !manifest_fast_hit(manifest, config_hash, &required_outputs) {
        return false;
    }
    let expected = modules_target_fingerprint(&manifest.modules, config_hash, &manifest.c_sources);
    manifest.target_fingerprint == expected && stamp_matches(stamp_path, &expected, emit_c)
}

/// Print and record the timings of a manifest fast hit.
pub(crate) fn enter_single_fast_hit(
    manifest: &BuildManifest,
    output_path: &Path,
    explain: bool,
    graph: bool,
    why: Option<&str>,
    timings: &mut Timings,
) {
    let invalidation = compute_invalidation(Some(manifest), &manifest.modules, false);
    timings.record_cache_hit(&output_path.display().to_string(), true);
    for module in &manifest.modules {
        timings.record_module_cache_hit(&module.name, true);
    }
    timings.record_manifest(manifest.modules.len());
    timings.record_stage("check", 1, 0);
    timings.record_stage("monomorphize", 1, 0);
    timings.record_link(false);
    if explain {
        print_explain(manifest, &invalidation, true);
    }
    if graph || why.is_some() {
        print_module_graph(&manifest.modules);
    }
    if let Some(needle) = why {
        print_why(manifest, &invalidation, needle);
    }
    timings.mark("manifest-check");
    timings.finish("cache-hit");
}

/// Load, resolve, check, monomorphize and generate C for a single-file build.
#[allow(clippy::too_many_arguments)]
pub(crate) fn prepare_single_program(
    config: &mut BuildConfig,
    old_manifest: Option<&BuildManifest>,
    source: &str,
    input_path: &Path,
    output_path: &Path,
    cache_dir: &Path,
    request: &BuildRequest<'_>,
    compiler: &Tool,
    archiver: Option<&Tool>,
    lib_dirs: &[PathBuf],
    package_build_config: &loi::package::PackageBuildConfig,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) -> PreparedSingle {
    let inputs = BuildConfigInputs::from_request(
        request,
        input_path,
        output_path,
        compiler,
        archiver,
        lib_dirs,
        package_build_config,
    );
    let (program, primary, _loi_sources, fingerprints, parse_stats) = load_program_with_imports(
        source,
        input_path,
        diagnostics,
        lib_dirs,
        false,
        Some(cache_dir),
    );
    timings.record_stage("parse", parse_stats.hits, parse_stats.misses);
    timings.mark("resolve+check");
    // A real build discovers bindings from the modules that actually loaded,
    // not from the previous manifest. A new or changed package can therefore
    // invalidate every cached artifact.
    let discovered = resolve_bindings(&module_fingerprint_paths(&fingerprints), lib_dirs);
    config.refresh(discovered, &inputs);
    let config_changed =
        old_manifest.is_some_and(|manifest| manifest.config_hash != config.config_hash);
    let invalidation = compute_invalidation(old_manifest, &fingerprints, config_changed);
    if request.graph {
        print_module_graph(&fingerprints);
    }
    if let Some(needle) = request.why
        && let Some(manifest) = old_manifest
    {
        print_why(manifest, &invalidation, needle);
    }
    // Stage separation: expand once, then let the checker and the backend
    // consume the same expanded AST. The checker and monomorphizer results
    // live in content-keyed caches so a rebuild with identical sources but
    // different compiler flags (for example -O0 -> -O2) does not re-run
    // semantic analysis.
    let (mono_program, c_source) = generate_single_c(
        &program,
        &primary,
        source,
        &fingerprints,
        input_path,
        cache_dir,
        request.source_map,
        request.profile,
        diagnostics,
        timings,
    );
    let extern_flows = collect_extern_flows(source, input_path, lib_dirs);
    let link_sources = with_auto_c_sources(
        &config.c_sources,
        request.auto_c_source,
        &extern_flows,
        lib_dirs,
        diagnostics,
    );
    let manifest_c_sources = link_sources
        .iter()
        .filter_map(|path| hash_file_bytes(path).map(|hash| (path.clone(), hash)))
        .collect::<Vec<_>>();
    let link_inputs =
        merge_package_link_inputs(config.bindings.link_inputs(), package_build_config);
    let fingerprint =
        modules_target_fingerprint(&fingerprints, &config.config_hash, &manifest_c_sources);
    PreparedSingle {
        program,
        mono_program,
        c_source,
        fingerprints,
        extern_flows,
        link_sources,
        manifest_c_sources,
        link_inputs,
        fingerprint,
        invalidation,
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn generate_single_c(
    program: &loi::Program,
    primary: &loi::Program,
    source: &str,
    fingerprints: &[ModuleFingerprint],
    input_path: &Path,
    cache_dir: &Path,
    source_map: Option<&Path>,
    profile: Option<BuildProfile>,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) -> (loi::Program, String) {
    let expanded = expand_for_build(program, input_path, source, diagnostics);
    let semantic_key = semantic_stage_key(fingerprints);
    let check_diagnostics =
        check_stage_cached(cache_dir, &semantic_key, &expanded, primary, timings);
    report_diagnostics(input_path, source, &check_diagnostics, diagnostics);
    let (mono_program, _) = monomorphize_stage_cached(cache_dir, &semantic_key, &expanded, timings);
    let source_file = input_path.display().to_string();
    let c_source = match loi::generate_c_prepared(
        &mono_program,
        source_map,
        Some(&source_file),
        profile.is_none() || profile.map(|p| p.is_debug()).unwrap_or(true),
    ) {
        Ok(c_source) => c_source,
        Err(error) => {
            eprintln!("loi: {}: {error}", input_path.display());
            process::exit(1);
        }
    };
    timings.mark("codegen");
    (mono_program, c_source)
}

/// Emit the C file plus optional header and IR, then compile and link.
#[allow(clippy::too_many_arguments)]
pub(crate) fn emit_and_compile_single(
    input_path: &Path,
    request: &BuildRequest<'_>,
    prepared: &PreparedSingle,
    output_path: &Path,
    compiler: &Tool,
    archiver: Option<&Tool>,
    cc_flags: &[String],
    arena_flag: Option<&str>,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    let (c_path, temporary) = match request.emit_c {
        Some(emit_c) => (emit_c.to_path_buf(), false),
        None => (temporary_c_path(), true),
    };
    write_single_outputs(
        &prepared.c_source,
        &c_path,
        request.emit_h,
        &prepared.mono_program,
        request.emit_ir,
        &prepared.program,
        input_path,
    );
    let success = compile_single_output(
        request.kind,
        compiler,
        archiver,
        request.profile,
        cc_flags,
        arena_flag,
        output_path,
        &c_path,
        &prepared.link_sources,
        &prepared.link_inputs,
        &prepared.extern_flows,
        diagnostics,
        timings,
    );
    if !success {
        process::exit(1);
    }
    timings.finish("done");
    if temporary {
        let _ = fs::remove_file(&c_path);
    }
}

/// Record the cache state and print the explanation of a real rebuild.
pub(crate) fn report_single_real_build(
    prepared: &PreparedSingle,
    config: &BuildConfig,
    output_path: &Path,
    stamp_path: &Path,
    explain: bool,
    timings: &mut Timings,
) {
    // A real rebuild can be interrupted, so retire the stamp before touching
    // the output. A half-finished artifact never looks current.
    let _ = fs::remove_file(stamp_path);
    timings.record_cache_hit(&output_path.display().to_string(), false);
    for module in &prepared.fingerprints {
        timings.record_module_cache_hit(
            &module.name,
            !prepared
                .invalidation
                .recompiled_paths()
                .contains(&module.path),
        );
    }
    if explain {
        let report = BuildManifest {
            target: output_path.to_path_buf(),
            config_hash: config.config_hash.clone(),
            target_fingerprint: prepared.fingerprint.clone(),
            link_fingerprint: prepared.fingerprint.clone(),
            modules: prepared.fingerprints.clone(),
            objects: Vec::new(),
            c_sources: prepared.manifest_c_sources.clone(),
            bindings: binding_records(&config.bindings),
        };
        print_explain(&report, &prepared.invalidation, false);
    }
}

/// Write the generated C source plus the optional header and IR files.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_single_outputs(
    c_source: &str,
    c_path: &Path,
    emit_h: Option<&Path>,
    mono_program: &loi::Program,
    emit_ir: Option<&Path>,
    program: &loi::Program,
    input_path: &Path,
) {
    if let Err(error) = fs::write(c_path, c_source) {
        eprintln!("loi: {}: {error}", c_path.display());
        process::exit(1);
    }

    // Emit the header file if requested.
    if let Some(header_path) = emit_h {
        match loi::generate_header_prepared(mono_program, None, Some(header_path)) {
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
        match loi::generate_ir(program) {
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
}

/// Compile and link the generated C source for the requested output kind.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_single_output(
    kind: BuildKind,
    compiler: &Tool,
    archiver: Option<&Tool>,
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
) -> bool {
    let exe_link_context;
    let success = match kind {
        BuildKind::Exe => {
            exe_link_context = LinkContext {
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
        BuildKind::Object => {
            timings.mark("compile");
            compile_c(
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
            )
        }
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
    timings.record_link(kind != BuildKind::Object);
    timings.mark("link");
    success
}

/// Write the stamp and the build manifest of a single-file build.
#[allow(clippy::too_many_arguments)]
pub(crate) fn write_single_manifest(
    stamp_path: &Path,
    manifest_path: &Path,
    prepared: &PreparedSingle,
    output_path: &Path,
    config: &BuildConfig,
    emit_c: Option<&Path>,
) {
    let _ = write_atomic(stamp_path, &stamp_contents(&prepared.fingerprint, emit_c));
    let manifest = BuildManifest {
        target: output_path.to_path_buf(),
        config_hash: config.config_hash.clone(),
        target_fingerprint: prepared.fingerprint.clone(),
        link_fingerprint: prepared.fingerprint.clone(),
        modules: prepared.fingerprints.clone(),
        objects: Vec::new(),
        c_sources: prepared.manifest_c_sources.clone(),
        bindings: binding_records(&config.bindings),
    };
    let _ = write_build_manifest(manifest_path, &manifest);
}
