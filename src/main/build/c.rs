//! C11 backend build driver.

use super::*;

pub(crate) fn build_source(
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
        explain,
        graph,
        why,
    } = request;

    // Keep the command-line spellings available after a branch shadows them
    // with the effective (CLI + package metadata) lists.
    let cli_cc_flags = cc_flags;
    let cli_c_sources = c_sources;

    if (!c_sources.is_empty() || auto_c_source) && kind == BuildKind::Object {
        eprintln!(
            "loi: {} cannot be combined with '--emit obj'",
            link_flag_names(c_sources, auto_c_source)
        );
        process::exit(2);
    }

    // Augment lib_dirs with package manager library roots
    let (lib_dirs, package_build_config) = augment_lib_dirs_with_packages(lib_dirs, primary_path);

    let compiler = Tool::from_env("CC", "cc");
    let archiver = (kind == BuildKind::Library).then(|| Tool::from_env("AR", "ar"));
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));

    // Unity build: emit single C file for all inputs (fast clean builds, no incremental)
    if unity && paths.len() > 1 {
        timings.mark("resolve+check");
        return build_unity(
            paths,
            primary_path,
            output,
            kind,
            profile,
            cc_flags,
            c_sources,
            auto_c_source,
            arena_size,
            &lib_dirs,
            diagnostics,
            timings,
        );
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

        let manifest_path = build_manifest_path(&output_path);
        let old_manifest = read_build_manifest(&manifest_path);
        // The fast path reaches binding metadata through the module paths the
        // previous manifest recorded, so it never parses a source file.
        let mut bindings = resolve_manifest_bindings(old_manifest.as_ref(), &lib_dirs);
        let mut cc_flags = merge_package_cc_flags(
            effective_cc_flags(cli_cc_flags, &bindings),
            &package_build_config,
        );
        let mut c_sources = effective_c_sources(cli_c_sources, &bindings);
        let mut binding_digest = bindings.digest();
        let mut config_hash = build_config_hash(
            input_path,
            &output_path,
            None,
            &compiler,
            archiver.as_ref(),
            kind,
            profile,
            &cc_flags,
            arena_size,
            &lib_dirs,
            auto_c_source,
            &c_sources,
            emit_c,
            emit_h,
            emit_ir,
            source_map,
            &binding_digest,
        );
        let stamp_path = build_stamp_path(&output_path);

        // Fast no-op: validate the manifest without parsing. Every recorded
        // module is read and hashed, but the lexer, parser, checker, codegen
        // and toolchain are all skipped.
        let mut required_outputs = vec![output_path.clone()];
        required_outputs.extend(emit_c.map(Path::to_path_buf));
        required_outputs.extend(emit_h.map(Path::to_path_buf));
        required_outputs.extend(emit_ir.map(Path::to_path_buf));
        let fast_hit = !rebuild
            && old_manifest.as_ref().is_some_and(|manifest| {
                if !manifest_fast_hit(manifest, &config_hash, &required_outputs) {
                    return false;
                }
                let expected = modules_target_fingerprint(
                    &manifest.modules,
                    &config_hash,
                    &manifest.c_sources,
                );
                manifest.target_fingerprint == expected
                    && stamp_matches(&stamp_path, &expected, emit_c)
            });
        if fast_hit {
            let manifest = old_manifest.as_ref().expect("fast hit needs a manifest");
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
            return;
        }

        timings.mark("manifest-check");
        let cache_dir = module_cache_dir(&output_path);
        let (program, primary, _loi_sources, fingerprints, parse_stats) = load_program_with_imports(
            &source,
            input_path,
            diagnostics,
            &lib_dirs,
            false,
            Some(&cache_dir),
        );
        timings.record_stage("parse", parse_stats.hits, parse_stats.misses);
        timings.mark("resolve+check");
        // A real build discovers bindings from the modules that actually
        // loaded, not from the previous manifest. A new or changed package can
        // therefore invalidate every cached artifact.
        let discovered = resolve_bindings(&module_fingerprint_paths(&fingerprints), &lib_dirs);
        if discovered != bindings {
            bindings = discovered;
            cc_flags = merge_package_cc_flags(
                effective_cc_flags(cli_cc_flags, &bindings),
                &package_build_config,
            );
            c_sources = effective_c_sources(cli_c_sources, &bindings);
            binding_digest = bindings.digest();
            config_hash = build_config_hash(
                input_path,
                &output_path,
                None,
                &compiler,
                archiver.as_ref(),
                kind,
                profile,
                &cc_flags,
                arena_size,
                &lib_dirs,
                auto_c_source,
                &c_sources,
                emit_c,
                emit_h,
                emit_ir,
                source_map,
                &binding_digest,
            );
        }
        let config_changed = old_manifest
            .as_ref()
            .is_some_and(|manifest| manifest.config_hash != config_hash);
        let invalidation =
            compute_invalidation(old_manifest.as_ref(), &fingerprints, config_changed);
        if graph {
            print_module_graph(&fingerprints);
        }
        if let Some(needle) = why
            && let Some(manifest) = &old_manifest
        {
            print_why(manifest, &invalidation, needle);
        }
        // Stage separation: expand once, then let the checker and the backend
        // consume the same expanded AST. The checker and monomorphizer results
        // live in content-keyed caches so a rebuild with identical sources but
        // different compiler flags (for example -O0 -> -O2) does not re-run
        // semantic analysis.
        let expanded = expand_for_build(&program, input_path, &source, diagnostics);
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
        report_diagnostics(input_path, &source, &check_diagnostics, diagnostics);
        let mono_path = stage_cache_path(&cache_dir, "monomorphize", &semantic_key);
        let mono_program = match read_stage_cache::<MonoStageCache>(&mono_path) {
            Some(mut stage) => {
                loi::optimize::optimize_program(&mut stage.program);
                timings.record_stage("monomorphize", 1, 0);
                stage.program
            }
            None => {
                let (mut program, mono_errors, instances) =
                    loi::monomorphize::monomorphize_with_instances(&expanded);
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
        let extern_flows = collect_extern_flows(&source, input_path, &lib_dirs);
        let link_sources = with_auto_c_sources(
            &c_sources,
            auto_c_source,
            &extern_flows,
            &lib_dirs,
            diagnostics,
        );
        let manifest_c_sources = link_sources
            .iter()
            .filter_map(|path| hash_file_bytes(path).map(|hash| (path.clone(), hash)))
            .collect::<Vec<_>>();
        let link_inputs = merge_package_link_inputs(bindings.link_inputs(), &package_build_config);

        let fingerprint =
            modules_target_fingerprint(&fingerprints, &config_hash, &manifest_c_sources);
        // A real rebuild can be interrupted, so retire the stamp before
        // touching the output. A half-finished artifact never looks current.
        let _ = fs::remove_file(&stamp_path);
        timings.record_cache_hit(&output_path.display().to_string(), false);
        for module in &fingerprints {
            timings.record_module_cache_hit(
                &module.name,
                !invalidation.recompiled_paths().contains(&module.path),
            );
        }
        if explain {
            let report = BuildManifest {
                target: output_path.clone(),
                config_hash: config_hash.clone(),
                target_fingerprint: fingerprint.clone(),
                link_fingerprint: fingerprint.clone(),
                modules: fingerprints.clone(),
                objects: Vec::new(),
                c_sources: manifest_c_sources.clone(),
                bindings: binding_records(&bindings),
            };
            print_explain(&report, &invalidation, false);
        }

        let (c_path, temporary) = match emit_c {
            Some(emit_c) => (emit_c.to_path_buf(), false),
            None => (temporary_c_path(), true),
        };

        if let Err(error) = fs::write(&c_path, &c_source) {
            eprintln!("loi: {}: {error}", c_path.display());
            process::exit(1);
        }

        // Emit the header file if requested.
        if let Some(header_path) = emit_h {
            match loi::generate_header_prepared(&mono_program, None, Some(header_path)) {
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
            BuildKind::Object => {
                timings.mark("compile");
                compile_c(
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
                )
            }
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
        timings.record_link(kind != BuildKind::Object);
        timings.mark("link");
        if !success {
            process::exit(1);
        }

        timings.finish("done");
        if temporary {
            let _ = fs::remove_file(&c_path);
        }

        let _ = write_atomic(&stamp_path, &stamp_contents(&fingerprint, emit_c));
        let manifest = BuildManifest {
            target: output_path,
            config_hash,
            target_fingerprint: fingerprint.clone(),
            link_fingerprint: fingerprint,
            modules: fingerprints,
            objects: Vec::new(),
            c_sources: manifest_c_sources,
            bindings: binding_records(&bindings),
        };
        let _ = write_build_manifest(&manifest_path, &manifest);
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

    let output_path = output
        .map(Path::to_path_buf)
        .expect("multi-file build requires '-o OUTPUT'");
    ensure_distinct_output(primary_path, &output_path);
    let cache_dir = module_cache_dir(&output_path);
    let manifest_path = multi_build_manifest_path(primary_path, Some(&output_path), obj_dir);
    let old_manifest = read_build_manifest(&manifest_path);
    let mut bindings = resolve_manifest_bindings(old_manifest.as_ref(), &lib_dirs);
    let mut cc_flags = merge_package_cc_flags(
        effective_cc_flags(cli_cc_flags, &bindings),
        &package_build_config,
    );
    let mut c_sources = effective_c_sources(cli_c_sources, &bindings);
    let mut binding_digest = bindings.digest();
    let mut config_hash = build_config_hash(
        primary_path,
        &output_path,
        obj_dir,
        &compiler,
        archiver.as_ref(),
        kind,
        profile,
        &cc_flags,
        arena_size,
        &lib_dirs,
        auto_c_source,
        &c_sources,
        emit_c,
        emit_h,
        emit_ir,
        source_map,
        &binding_digest,
    );

    let mut required_outputs = Vec::new();
    match kind {
        BuildKind::Exe | BuildKind::Library => required_outputs.push(output_path.clone()),
        BuildKind::Object => {
            if let Some(manifest) = &old_manifest {
                required_outputs.extend(
                    manifest
                        .objects
                        .iter()
                        .map(|object| object.object_path.clone()),
                );
            }
        }
    }
    required_outputs.extend(emit_h.map(Path::to_path_buf));
    required_outputs.extend(emit_ir.map(Path::to_path_buf));
    let fast_hit = !rebuild
        && old_manifest.as_ref().is_some_and(|manifest| {
            if !manifest_fast_hit(manifest, &config_hash, &required_outputs) {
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
                modules_target_fingerprint(&manifest.modules, &config_hash, &manifest.c_sources);
            manifest.target_fingerprint == expected
        });
    if fast_hit {
        let manifest = old_manifest.as_ref().expect("fast hit needs a manifest");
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
        if explain {
            print_explain(manifest, &invalidation, true);
            eprintln!("  objects: {} reused, 0 recompiled", manifest.objects.len());
            eprintln!("  linker: skipped (objects and link inputs unchanged)");
        }
        if graph || why.is_some() {
            print_module_graph(&manifest.modules);
        }
        if let Some(needle) = why {
            print_why(manifest, &invalidation, needle);
        }
        timings.finish("cache-hit");
        return;
    }

    // Only now, after the manifest fast path has failed, do we pay for module
    // loading. A no-op multi-object build therefore performs no lexing, no
    // parsing, no `.lmi` reads and no semantic analysis.
    let mut object_stems: HashMap<String, usize> = HashMap::new();
    let mut registry = ModuleRegistry::default();
    registry.cache_dir = Some(cache_dir.clone());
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
            &lib_dirs,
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
    write_module_interfaces(&cache_dir, &registry.modules, &fingerprints);
    timings.record_stage("parse", registry.parse_hits, registry.parse_misses);

    // Bindings are resolved again now that the real module set is known. A
    // changed package changes `config_hash`, which invalidates every object.
    let discovered = resolve_bindings(&module_fingerprint_paths(&fingerprints), &lib_dirs);
    if discovered != bindings {
        bindings = discovered;
        cc_flags = merge_package_cc_flags(
            effective_cc_flags(cli_cc_flags, &bindings),
            &package_build_config,
        );
        c_sources = effective_c_sources(cli_c_sources, &bindings);
        binding_digest = bindings.digest();
        config_hash = build_config_hash(
            primary_path,
            &output_path,
            obj_dir,
            &compiler,
            archiver.as_ref(),
            kind,
            profile,
            &cc_flags,
            arena_size,
            &lib_dirs,
            auto_c_source,
            &c_sources,
            emit_c,
            emit_h,
            emit_ir,
            source_map,
            &binding_digest,
        );
    }
    let config_changed = old_manifest
        .as_ref()
        .is_some_and(|manifest| manifest.config_hash != config_hash);
    let invalidation = compute_invalidation(old_manifest.as_ref(), &fingerprints, config_changed);
    // Retire the manifest before any artifact is rebuilt. If the build is
    // interrupted, the next invocation cannot treat the old state as current.
    let _ = fs::remove_file(&manifest_path);
    if graph {
        print_module_graph(&fingerprints);
    }
    if let Some(needle) = why
        && let Some(manifest) = &old_manifest
    {
        print_why(manifest, &invalidation, needle);
    }
    timings.mark("manifest-check");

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
    let mono_path = stage_cache_path(&cache_dir, "monomorphize", &semantic_key);
    let (mono_program, instance_bases) = match read_stage_cache::<MonoStageCache>(&mono_path) {
        Some(mut stage) => {
            loi::optimize::optimize_program(&mut stage.program);
            timings.record_stage("monomorphize", 1, 0);
            (stage.program, stage.instances)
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
                    instances: instances.clone(),
                },
            );
            timings.record_stage("monomorphize", 0, 1);
            (program, instances)
        }
    };

    let extern_flows = collect_extern_flows_from_units(&units, &lib_dirs);
    let link_sources = with_auto_c_sources(
        &c_sources,
        auto_c_source,
        &extern_flows,
        &lib_dirs,
        diagnostics,
    );
    let manifest_c_sources = link_sources
        .iter()
        .filter_map(|path| hash_file_bytes(path).map(|hash| (path.clone(), hash)))
        .collect::<Vec<_>>();
    let link_inputs = merge_package_link_inputs(bindings.link_inputs(), &package_build_config);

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
    let mut all_objects: Vec<BuildObject> = Vec::new();
    let mut reused_objects = 0usize;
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
    let old_objects = old_manifest
        .as_ref()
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
        for (instance, base) in &instance_bases {
            if defined.contains(base) {
                unit_defined.insert(instance.clone());
            }
        }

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

        let key = unit_key(input_path, &root_module_keys[index]);
        let fingerprint = unit_fingerprint(
            &config_hash,
            input_path,
            &root_module_keys[index],
            &root_owned_keys[index],
            &unit_instance_names[index],
            &fingerprints,
        );
        all_objects.push(BuildObject {
            key: key.clone(),
            object_path: object_path.clone(),
            fingerprint: fingerprint.clone(),
        });
        // Reuse the object when its unit fingerprint and path are unchanged and
        // the artifact is still on disk. The C source is not regenerated.
        let reuse = !rebuild
            && old_objects.get(&key).is_some_and(|old| {
                old.fingerprint == fingerprint
                    && old.object_path == object_path
                    && object_path.is_file()
            });
        if reuse {
            reused_objects += 1;
            if !header_path.is_file() {
                ensure_distinct_output(input_path, &header_path);
                match loi::generate_header_prepared(
                    &mono_program,
                    None,
                    Some(header_path.as_path()),
                ) {
                    Ok(header) => {
                        let _ = fs::write(&header_path, &header);
                    }
                    Err(error) => {
                        eprintln!("loi: {}: {error}", input_path.display());
                        process::exit(1);
                    }
                }
            }
            continue;
        }

        let c_source =
            match loi::generate_c_subset_prepared(&mono_program, source_map, &unit_defined) {
                Ok(c_source) => c_source,
                Err(error) => {
                    eprintln!("loi: {}: {error}", input_path.display());
                    process::exit(1);
                }
            };
        let c_path = temporary_c_path();

        ensure_distinct_output(input_path, &header_path);
        match loi::generate_header_prepared(&mono_program, None, Some(header_path.as_path())) {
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
    let object_files = all_objects
        .iter()
        .map(|object| object.object_path.clone())
        .collect::<Vec<_>>();

    let compile_dur = compile_start.elapsed();
    if timings.enabled {
        timings.phases.push(("compile".to_string(), compile_dur));
    }

    if kind == BuildKind::Library && !link_sources.is_empty() {
        eprintln!(
            "loi: {} is not supported by multi-file library builds",
            link_flag_names(&c_sources, auto_c_source)
        );
        process::exit(2);
    }

    let link_fp = link_fingerprint(
        kind,
        &config_hash,
        &all_objects,
        &manifest_c_sources,
        &output_path,
    );
    // The linker only needs to run when an object was recompiled or a link
    // input changed. A pure reuse build leaves the existing output in place.
    let link_reusable = !rebuild
        && jobs_list.is_empty()
        && old_manifest
            .as_ref()
            .is_some_and(|manifest| manifest.link_fingerprint == link_fp)
        && (kind == BuildKind::Object || output_path.is_file());
    timings.record_link(!link_reusable && kind != BuildKind::Object);

    match kind {
        BuildKind::Exe => {
            let output_path = output
                .map(Path::to_path_buf)
                .expect("multi-file exe requires -o");
            ensure_distinct_output(primary_path, &output_path);
            if link_reusable {
                timings.mark("link");
            } else {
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
                for flag in &cc_flags {
                    command.arg(flag);
                }
                for input in &link_inputs {
                    command.arg(input);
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
            if link_reusable {
                timings.mark("link");
            } else {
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
    }
    if explain {
        let report = BuildManifest {
            target: output_path.clone(),
            config_hash: config_hash.clone(),
            target_fingerprint: modules_target_fingerprint(
                &fingerprints,
                &config_hash,
                &manifest_c_sources,
            ),
            link_fingerprint: link_fp.clone(),
            modules: fingerprints.clone(),
            objects: all_objects.clone(),
            c_sources: manifest_c_sources.clone(),
            bindings: binding_records(&bindings),
        };
        print_explain(&report, &invalidation, false);
        eprintln!(
            "  objects: {reused_objects} reused, {} recompiled",
            jobs_list.len()
        );
        eprintln!(
            "  linker: {}",
            if link_reusable {
                "skipped (objects and link inputs unchanged)"
            } else {
                "ran"
            }
        );
    }
    let target_fingerprint =
        modules_target_fingerprint(&fingerprints, &config_hash, &manifest_c_sources);
    let manifest = BuildManifest {
        target: output_path,
        config_hash,
        target_fingerprint,
        link_fingerprint: link_fp,
        modules: fingerprints,
        objects: all_objects,
        c_sources: manifest_c_sources,
        bindings: binding_records(&bindings),
    };
    let _ = write_build_manifest(&manifest_path, &manifest);
    timings.finish("done");
}
