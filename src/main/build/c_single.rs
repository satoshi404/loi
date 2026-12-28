//! Single-file C11 build path: manifest fast hit, stages, codegen and link.

use super::*;

pub(crate) fn build_single_source(
    paths: &[PathBuf],
    output: Option<&Path>,
    kind: BuildKind,
    profile: Option<BuildProfile>,
    rebuild: bool,
    emit_c: Option<&Path>,
    emit_h: Option<&Path>,
    arena_size: Option<u64>,
    source_map: Option<&Path>,
    emit_ir: Option<&Path>,
    cli_cc_flags: &[String],
    cli_c_sources: &[PathBuf],
    auto_c_source: bool,
    lib_dirs: &[PathBuf],
    package_build_config: &loi::package::PackageBuildConfig,
    compiler: Tool,
    archiver: Option<Tool>,
    arena_flag: Option<String>,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
    explain: bool,
    graph: bool,
    why: Option<&str>,
) {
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
        package_build_config,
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
            package_build_config,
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
    let link_inputs = merge_package_link_inputs(bindings.link_inputs(), package_build_config);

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
