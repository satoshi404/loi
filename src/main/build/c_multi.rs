//! Multi-object C11 build path: one translation unit per input and link.

use super::*;

/// One translation unit waiting to be compiled.
pub(crate) struct CompileJob {
    pub(crate) input_path: PathBuf,
    pub(crate) c_source: String,
    pub(crate) object_path: PathBuf,
    pub(crate) header_path: PathBuf,
    pub(crate) c_path: PathBuf,
}

/// Paths and configuration of one multi-object build.
pub(crate) struct MultiBuildState {
    pub(crate) output_path: PathBuf,
    pub(crate) manifest_path: PathBuf,
    pub(crate) cache_dir: PathBuf,
    pub(crate) old_manifest: Option<BuildManifest>,
    pub(crate) config: BuildConfig,
}

/// Inputs needed to plan the per-unit compilation jobs.
pub(crate) struct MultiJobInputs<'a> {
    pub(crate) registry: &'a ModuleRegistry,
    pub(crate) roots: &'a [(PathBuf, HashSet<usize>, String)],
    pub(crate) units: &'a [(PathBuf, HashSet<String>, String)],
    pub(crate) module_keys: &'a [PathBuf],
    pub(crate) instance_bases: &'a HashMap<String, String>,
    pub(crate) old_manifest: Option<&'a BuildManifest>,
    pub(crate) request: &'a BuildRequest<'a>,
    pub(crate) mono_program: &'a loi::Program,
    pub(crate) config_hash: &'a str,
    pub(crate) fingerprints: &'a [ModuleFingerprint],
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_multi_source(
    paths: &[PathBuf],
    primary_path: &Path,
    request: &BuildRequest<'_>,
    lib_dirs: &[PathBuf],
    package_build_config: &loi::package::PackageBuildConfig,
    compiler: Tool,
    archiver: Option<Tool>,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    let Some(mut state) = start_multi_build(
        primary_path,
        request,
        &compiler,
        archiver.as_ref(),
        lib_dirs,
        package_build_config,
        timings,
    ) else {
        return;
    };

    let (registry, roots, module_keys, fingerprints, invalidation) = load_and_refresh_multi(
        &mut state,
        primary_path,
        paths,
        request,
        &compiler,
        archiver.as_ref(),
        lib_dirs,
        package_build_config,
        diagnostics,
        timings,
    );

    let (mono_program, units, instance_bases) = prepare_multi_program(
        &registry,
        &roots,
        primary_path,
        &fingerprints,
        &state.cache_dir,
        diagnostics,
        timings,
    );
    let (extern_flows, link_sources, manifest_c_sources, link_inputs) = prepare_multi_links(
        &state.config,
        package_build_config,
        &units,
        lib_dirs,
        request.auto_c_source,
        diagnostics,
    );

    timings.mark("codegen");

    // Prepare compilation jobs
    let (jobs_list, all_objects, reused_objects) = prepare_multi_jobs(&MultiJobInputs {
        registry: &registry,
        roots: &roots,
        units: &units,
        module_keys: &module_keys,
        instance_bases: &instance_bases,
        old_manifest: state.old_manifest.as_ref(),
        request,
        mono_program: &mono_program,
        config_hash: &state.config.config_hash,
        fingerprints: &fingerprints,
    });
    compile_multi_jobs(
        &jobs_list,
        &compiler,
        &state.config.cc_flags,
        request.profile,
        request.arena_size,
        request.jobs,
        reused_objects,
        timings,
    );
    link_and_finish_multi(
        request,
        &compiler,
        archiver.as_ref(),
        &state,
        &fingerprints,
        &manifest_c_sources,
        &all_objects,
        &invalidation,
        reused_objects,
        jobs_list.len(),
        &link_sources,
        &link_inputs,
        &extern_flows,
        diagnostics,
        timings,
    );
}

/// Create the output directory and paths, read the old manifest and return the
/// initial build state, or `None` on a manifest fast hit.
#[allow(clippy::too_many_arguments)]
pub(crate) fn start_multi_build(
    primary_path: &Path,
    request: &BuildRequest<'_>,
    compiler: &Tool,
    archiver: Option<&Tool>,
    lib_dirs: &[PathBuf],
    package_build_config: &loi::package::PackageBuildConfig,
    timings: &mut Timings,
) -> Option<MultiBuildState> {
    if let Some(dir) = request.obj_dir
        && let Err(error) = fs::create_dir_all(dir)
    {
        eprintln!("loi: {}: {error}", dir.display());
        process::exit(1);
    }

    let output_path = request
        .output
        .map(Path::to_path_buf)
        .expect("multi-file build requires '-o OUTPUT'");
    ensure_distinct_output(primary_path, &output_path);
    let cache_dir = module_cache_dir(&output_path);
    let manifest_path =
        multi_build_manifest_path(primary_path, Some(&output_path), request.obj_dir);
    let old_manifest = read_build_manifest(&manifest_path);
    let inputs = BuildConfigInputs::from_request(
        request,
        primary_path,
        &output_path,
        compiler,
        archiver,
        lib_dirs,
        package_build_config,
    );
    let config = BuildConfig::from_manifest(old_manifest.as_ref(), &inputs);
    if multi_fast_path(
        old_manifest.as_ref(),
        &output_path,
        request,
        &config.config_hash,
        timings,
    ) {
        return None;
    }
    Some(MultiBuildState {
        output_path,
        manifest_path,
        cache_dir,
        old_manifest,
        config,
    })
}

/// Report and return true on a manifest fast hit without parsing anything.
pub(crate) fn multi_fast_path(
    old_manifest: Option<&BuildManifest>,
    output_path: &Path,
    request: &BuildRequest<'_>,
    config_hash: &str,
    timings: &mut Timings,
) -> bool {
    let mut required_outputs = Vec::new();
    match request.kind {
        BuildKind::Exe | BuildKind::Library => required_outputs.push(output_path.to_path_buf()),
        BuildKind::Object => {
            if let Some(manifest) = old_manifest {
                required_outputs.extend(
                    manifest
                        .objects
                        .iter()
                        .map(|object| object.object_path.clone()),
                );
            }
        }
    }
    required_outputs.extend(request.emit_h.map(Path::to_path_buf));
    required_outputs.extend(request.emit_ir.map(Path::to_path_buf));
    let fast_hit = !request.rebuild
        && old_manifest.is_some_and(|manifest| {
            if !manifest_fast_hit(manifest, config_hash, &required_outputs) {
                return false;
            }
            if manifest.objects.is_empty()
                || !manifest
                    .objects
                    .iter()
                    .all(|object| object.object_path.is_file())
            {
                return false;
            }
            let expected =
                modules_target_fingerprint(&manifest.modules, config_hash, &manifest.c_sources);
            manifest.target_fingerprint == expected
        });
    if !fast_hit {
        return false;
    }
    let manifest = old_manifest.expect("fast hit needs a manifest");
    let invalidation = compute_invalidation(Some(manifest), &manifest.modules, false);
    timings.mark("manifest-check");
    timings.record_cache_hit(&output_path.display().to_string(), true);
    for module in &manifest.modules {
        timings.record_module_cache_hit(&module.name, true);
    }
    timings.record_manifest(manifest.modules.len());
    timings.record_stage("check", 1, 0);
    timings.record_stage("monomorphize", 1, 0);
    timings.record_objects(0, manifest.objects.len());
    timings.record_link(false);
    if request.explain {
        print_explain(manifest, &invalidation, true);
        eprintln!("  objects: {} reused, 0 recompiled", manifest.objects.len());
        eprintln!("  linker: skipped (objects and link inputs unchanged)");
    }
    if request.graph || request.why.is_some() {
        print_module_graph(&manifest.modules);
    }
    if let Some(needle) = request.why {
        print_why(manifest, &invalidation, needle);
    }
    timings.finish("cache-hit");
    true
}
