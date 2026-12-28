//! Multi-object registry loading, program preparation and job planning.

use super::*;

/// Loaded registry plus root ownership, module keys and fingerprints.
pub(crate) type LoadedMultiRegistry = (
    ModuleRegistry,
    Vec<(PathBuf, HashSet<usize>, String)>,
    Vec<PathBuf>,
    Vec<ModuleFingerprint>,
);

/// Loaded registry plus invalidation result.
pub(crate) type LoadedMultiProgram = (
    ModuleRegistry,
    Vec<(PathBuf, HashSet<usize>, String)>,
    Vec<PathBuf>,
    Vec<ModuleFingerprint>,
    Invalidation,
);

/// Monomorphized program, translation units and instance base map.
pub(crate) type PreparedMultiProgram = (
    loi::Program,
    Vec<(PathBuf, HashSet<String>, String)>,
    HashMap<String, String>,
);

/// Extern flows, link sources, manifest C sources and link inputs.
pub(crate) type MultiLinkInputs = (
    Vec<ExternFlow>,
    Vec<PathBuf>,
    Vec<(PathBuf, String)>,
    Vec<String>,
);

/// Sorted module keys, owned keys and instance names per unit.
pub(crate) type MultiUnitIdentity = (Vec<Vec<PathBuf>>, Vec<Vec<PathBuf>>, Vec<Vec<String>>);

/// Load every multi-object input module once, tracking ownership per root.
pub(crate) fn load_multi_registry(
    paths: &[PathBuf],
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
    cache_dir: &Path,
    timings: &mut Timings,
) -> LoadedMultiRegistry {
    let mut registry = ModuleRegistry::default();
    registry.cache_dir = Some(cache_dir.to_path_buf());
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
    let module_keys = registry
        .modules
        .iter()
        .map(|module| canonical_key(&module.path))
        .collect::<Vec<_>>();
    let fingerprints = compute_module_fingerprints(&registry.modules);
    write_module_interfaces(cache_dir, &registry.modules, &fingerprints);
    timings.record_stage("parse", registry.parse_hits, registry.parse_misses);
    (registry, roots, module_keys, fingerprints)
}

/// Load modules after a fast-path miss, refresh bindings and compute
/// invalidation. Retires the old manifest before any artifact is rebuilt.
#[allow(clippy::too_many_arguments)]
pub(crate) fn load_and_refresh_multi(
    state: &mut MultiBuildState,
    primary_path: &Path,
    paths: &[PathBuf],
    request: &BuildRequest<'_>,
    compiler: &Tool,
    archiver: Option<&Tool>,
    lib_dirs: &[PathBuf],
    package_build_config: &loi::package::PackageBuildConfig,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) -> LoadedMultiProgram {
    // Only now, after the manifest fast path has failed, do we pay for module
    // loading. A no-op multi-object build therefore performs no lexing, no
    // parsing, no `.lmi` reads and no semantic analysis.
    let (registry, roots, module_keys, fingerprints) =
        load_multi_registry(paths, diagnostics, lib_dirs, &state.cache_dir, timings);
    let inputs = BuildConfigInputs::from_request(
        request,
        primary_path,
        &state.output_path,
        compiler,
        archiver,
        lib_dirs,
        package_build_config,
    );
    // Bindings are resolved again now that the real module set is known. A
    // changed package changes `config_hash`, which invalidates every object.
    let discovered = resolve_bindings(&module_fingerprint_paths(&fingerprints), lib_dirs);
    state.config.refresh(discovered, &inputs);
    let config_changed = state
        .old_manifest
        .as_ref()
        .is_some_and(|manifest| manifest.config_hash != state.config.config_hash);
    let invalidation =
        compute_invalidation(state.old_manifest.as_ref(), &fingerprints, config_changed);
    // Retire the manifest before any artifact is rebuilt. If the build is
    // interrupted, the next invocation cannot treat the old state as current.
    let _ = fs::remove_file(&state.manifest_path);
    if request.graph {
        print_module_graph(&fingerprints);
    }
    if let Some(needle) = request.why
        && let Some(manifest) = &state.old_manifest
    {
        print_why(manifest, &invalidation, needle);
    }
    timings.mark("manifest-check");
    (registry, roots, module_keys, fingerprints, invalidation)
}

/// Resolve, check and monomorphize the merged multi-object program.
pub(crate) fn prepare_multi_program(
    registry: &ModuleRegistry,
    roots: &[(PathBuf, HashSet<usize>, String)],
    primary_path: &Path,
    fingerprints: &[ModuleFingerprint],
    cache_dir: &Path,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) -> PreparedMultiProgram {
    let (merged_items, names_by_module) = resolve_and_flatten(registry, diagnostics);
    let mut units: Vec<(PathBuf, HashSet<String>, String)> = Vec::new();
    for (input_path, owned, source) in roots {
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
    let expanded = expand_for_build(&merged, primary_path, primary_source, diagnostics);
    let semantic_key = semantic_stage_key(fingerprints);
    let check_diagnostics =
        check_stage_cached(cache_dir, &semantic_key, &expanded, &primary, timings);
    timings.mark("resolve+check");
    report_diagnostics(
        primary_path,
        primary_source,
        &check_diagnostics,
        diagnostics,
    );
    // Monomorphization creates declarations such as `ident__i32` after the
    // per-module name lists above are built. Map each instance back to its
    // template so the translation unit owning the template also defines the
    // instance; otherwise multi-object links see undefined symbols.
    let (mono_program, instance_bases) =
        monomorphize_stage_cached(cache_dir, &semantic_key, &expanded, timings);
    (mono_program, units, instance_bases)
}

/// Collect extern flows and link inputs for the merged multi-object build.
pub(crate) fn prepare_multi_links(
    config: &BuildConfig,
    package_build_config: &loi::package::PackageBuildConfig,
    units: &[(PathBuf, HashSet<String>, String)],
    lib_dirs: &[PathBuf],
    auto_c_source: bool,
    diagnostics: DiagnosticOptions,
) -> MultiLinkInputs {
    let extern_flows = collect_extern_flows_from_units(units, lib_dirs);
    let link_sources = with_auto_c_sources(
        &config.c_sources,
        auto_c_source,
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
    (extern_flows, link_sources, manifest_c_sources, link_inputs)
}

/// Compute the sorted module keys and instance names of every translation unit.
pub(crate) fn multi_unit_identity(
    registry: &ModuleRegistry,
    roots: &[(PathBuf, HashSet<usize>, String)],
    units: &[(PathBuf, HashSet<String>, String)],
    module_keys: &[PathBuf],
    instance_bases: &HashMap<String, String>,
) -> MultiUnitIdentity {
    // One unit only observes the modules in its own import closure. An
    // unrelated module's interface may add a prototype to the generated C, but
    // the unit never calls it, so the existing object stays semantically valid.
    let module_deps = (0..registry.modules.len())
        .map(|id| module_dependency_ids(&registry.modules, id))
        .collect::<Vec<_>>();
    let unit_module_ids = roots
        .iter()
        .map(|(_, owned, _)| {
            let mut closure = owned.clone();
            let mut pending = owned.iter().copied().collect::<Vec<_>>();
            while let Some(id) = pending.pop() {
                for dep in &module_deps[id] {
                    if closure.insert(*dep) {
                        pending.push(*dep);
                    }
                }
            }
            let mut ids = closure.into_iter().collect::<Vec<_>>();
            ids.sort_by_key(|id| module_keys[*id].clone());
            ids
        })
        .collect::<Vec<_>>();
    let root_module_keys = unit_module_ids
        .iter()
        .map(|ids| {
            ids.iter()
                .map(|id| module_keys[*id].clone())
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    let root_owned_keys = roots
        .iter()
        .map(|(_, owned, _)| {
            let mut keys = owned
                .iter()
                .map(|id| module_keys[*id].clone())
                .collect::<Vec<_>>();
            keys.sort();
            keys
        })
        .collect::<Vec<_>>();
    let unit_instance_names = units
        .iter()
        .map(|(_, defined, _)| {
            let mut names = instance_bases
                .iter()
                .filter(|entry| defined.contains(entry.1.as_str()))
                .map(|(instance, _)| instance.clone())
                .collect::<Vec<_>>();
            names.sort();
            names
        })
        .collect::<Vec<_>>();
    (root_module_keys, root_owned_keys, unit_instance_names)
}

/// Plan the object paths of one translation unit.
pub(crate) fn multi_object_paths(
    input_path: &Path,
    obj_dir: Option<&Path>,
    object_stems: &mut HashMap<String, usize>,
) -> (PathBuf, PathBuf) {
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
    match obj_dir {
        Some(dir) => (dir.join(format!("{stem}.o")), dir.join(format!("{stem}.h"))),
        None => (
            input_path.with_extension("o"),
            input_path.with_extension("h"),
        ),
    }
}

/// Regenerate the header of a reused object when the header is missing.
pub(crate) fn ensure_reused_header(
    input_path: &Path,
    header_path: &Path,
    mono_program: &loi::Program,
) {
    if !header_path.is_file() {
        ensure_distinct_output(input_path, header_path);
        match loi::generate_header_prepared(mono_program, None, Some(header_path)) {
            Ok(header) => {
                let _ = fs::write(header_path, &header);
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        }
    }
}

/// Generate the C source and header of one translation unit.
pub(crate) fn generate_multi_job(
    input_path: &Path,
    unit_defined: &HashSet<String>,
    mono_program: &loi::Program,
    source_map: Option<&Path>,
    object_path: PathBuf,
    header_path: PathBuf,
) -> CompileJob {
    let c_source = match loi::generate_c_subset_prepared(mono_program, source_map, unit_defined) {
        Ok(c_source) => c_source,
        Err(error) => {
            eprintln!("loi: {}: {error}", input_path.display());
            process::exit(1);
        }
    };
    let c_path = temporary_c_path();

    ensure_distinct_output(input_path, &header_path);
    match loi::generate_header_prepared(mono_program, None, Some(header_path.as_path())) {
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

    CompileJob {
        input_path: input_path.to_path_buf(),
        c_source,
        object_path,
        header_path,
        c_path,
    }
}

/// Plan the compilation jobs and reuse the objects whose unit is unchanged.
pub(crate) fn prepare_multi_jobs(
    inputs: &MultiJobInputs<'_>,
) -> (Vec<CompileJob>, Vec<BuildObject>, usize) {
    let MultiJobInputs {
        registry,
        roots,
        units,
        module_keys,
        instance_bases,
        old_manifest,
        request,
        mono_program,
        config_hash,
        fingerprints,
    } = inputs;
    let mut object_stems: HashMap<String, usize> = HashMap::new();
    let mut jobs_list: Vec<CompileJob> = Vec::new();
    let mut all_objects: Vec<BuildObject> = Vec::new();
    let mut reused_objects = 0usize;
    let (root_module_keys, root_owned_keys, unit_instance_names) =
        multi_unit_identity(registry, roots, units, module_keys, instance_bases);
    let old_objects = old_manifest
        .map(|manifest| {
            manifest
                .objects
                .iter()
                .map(|object| (object.key.clone(), object.clone()))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    for (index, (input_path, defined, _source)) in units.iter().enumerate() {
        let mut unit_defined = defined.clone();
        for (instance, base) in instance_bases.iter() {
            if defined.contains(base) {
                unit_defined.insert(instance.clone());
            }
        }

        let (object_path, header_path) =
            multi_object_paths(input_path, request.obj_dir, &mut object_stems);
        ensure_distinct_output(input_path, &object_path);

        let key = unit_key(input_path, &root_module_keys[index]);
        let fingerprint = unit_fingerprint(
            config_hash,
            input_path,
            &root_module_keys[index],
            &root_owned_keys[index],
            &unit_instance_names[index],
            fingerprints,
        );
        all_objects.push(BuildObject {
            key: key.clone(),
            object_path: object_path.clone(),
            fingerprint: fingerprint.clone(),
        });
        // Reuse the object when its unit fingerprint and path are unchanged and
        // the artifact is still on disk. The C source is not regenerated.
        let reuse = !request.rebuild
            && old_objects.get(&key).is_some_and(|old| {
                old.fingerprint == fingerprint
                    && old.object_path == object_path
                    && object_path.is_file()
            });
        if reuse {
            reused_objects += 1;
            ensure_reused_header(input_path, &header_path, mono_program);
            continue;
        }
        jobs_list.push(generate_multi_job(
            input_path,
            &unit_defined,
            mono_program,
            request.source_map,
            object_path,
            header_path,
        ));
    }
    (jobs_list, all_objects, reused_objects)
}

/// Compile one chunk of jobs on a worker thread and report each result.
pub(crate) fn compile_multi_chunk(
    chunk: Vec<CompileJob>,
    compiler: Tool,
    cc_flags: Vec<String>,
    profile_flag: Option<&str>,
    arena_flag: Option<String>,
    tx: std::sync::mpsc::Sender<Result<PathBuf, String>>,
) {
    for job in chunk {
        // Write C source
        if let Err(error) = fs::write(&job.c_path, &job.c_source) {
            let _ = tx.send(Err(format!("loi: {}: {error}", job.c_path.display())));
            return;
        }

        // Compile
        let mut command = compiler.command();
        command.arg("-std=c11");
        if let Some(flag) = profile_flag {
            command.arg(flag);
        }
        if let Some(flag) = &arena_flag {
            command.arg(flag);
        }
        for flag in &cc_flags {
            command.arg(flag);
        }
        command
            .arg("-c")
            .arg("-o")
            .arg(&job.object_path)
            .arg(&job.c_path);
        if !run_tool(&compiler, "C compiler", &mut command) {
            let _ = tx.send(Err(format!(
                "loi: failed to compile {}",
                job.input_path.display()
            )));
            return;
        }
        let _ = fs::remove_file(&job.c_path);
        let _ = tx.send(Ok(job.object_path));
    }
}

/// Run the planned compilation jobs in parallel and record the object timings.
#[allow(clippy::too_many_arguments)]
pub(crate) fn compile_multi_jobs(
    jobs_list: &[CompileJob],
    compiler: &Tool,
    cc_flags: &[String],
    profile: Option<BuildProfile>,
    arena_size: Option<u64>,
    jobs: usize,
    reused_objects: usize,
    timings: &mut Timings,
) {
    let compile_start = Instant::now();
    use std::sync::mpsc;
    let (tx, rx) = mpsc::channel();
    let jobs_count = jobs;
    let profile_flag = profile.map(|p| p.cc_flag());
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));

    // Split jobs into chunks for each thread
    let mut handles = Vec::new();
    if !jobs_list.is_empty() {
        let chunk_size = (jobs_list.len() + jobs_count - 1) / jobs_count.max(1);
        for chunk in jobs_list.chunks(chunk_size) {
            let chunk: Vec<CompileJob> = chunk
                .iter()
                .map(|j| CompileJob {
                    input_path: j.input_path.clone(),
                    c_source: j.c_source.clone(),
                    object_path: j.object_path.clone(),
                    header_path: j.header_path.clone(),
                    c_path: j.c_path.clone(),
                })
                .collect();
            let compiler = compiler.clone();
            let cc_flags = cc_flags.to_vec();
            let arena_flag = arena_flag.clone();
            let tx = tx.clone();
            handles.push(std::thread::spawn(move || {
                compile_multi_chunk(chunk, compiler, cc_flags, profile_flag, arena_flag, tx);
            }));
        }
    }
    drop(tx);

    let mut failed = false;
    for result in rx {
        if let Err(e) = result {
            eprintln!("{e}");
            failed = true;
        }
    }
    for h in handles {
        let _ = h.join();
    }
    if failed {
        process::exit(1);
    }
    // Objects are linked in unit order, which is stable across runs.
    timings.record_objects(jobs_list.len(), reused_objects);
    let compile_dur = compile_start.elapsed();
    if timings.enabled {
        timings.phases.push(("compile".to_string(), compile_dur));
    }
}
