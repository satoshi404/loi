//! LLVM backend driver (paused, see AGENTS.md).

use super::*;

/// Compile the scalar subset through textual LLVM IR. This path is opt-in:
/// `build --backend llvm` stays separate from the C11 production pipeline and
/// deliberately shares neither its incremental stamp nor its C-only options.
pub(crate) fn build_llvm_source(
    options: &Options,
    input_path: &Path,
    source: &str,
    diagnostics: DiagnosticOptions,
    target: loi::LlvmTarget,
) {
    // Use multi-object pipeline for multiple files or when --obj-dir is specified.
    if options.paths.len() > 1 || options.obj_dir.is_some() {
        build_llvm_multifile(options, input_path, diagnostics, target);
        return;
    }

    let reject = |message: &str| -> ! {
        eprintln!("loi: LLVM backend {message}");
        process::exit(2);
    };

    if options.build_kind != BuildKind::Exe {
        reject("supports only executable builds");
    }
    if options.emit_c.is_some() {
        reject("does not support '--emit-c'");
    }
    if options.emit_h.is_some() {
        reject("does not support '--emit-h'");
    }
    if options.emit_ir.is_some() {
        reject("does not support '--emit-ir'");
    }
    if options.emit_llvm_ir.is_some() {
        reject("does not support '--emit-llvm-ir'");
    }
    if options.arena_size.is_some() {
        reject("does not support '--arena-size'");
    }
    if options.source_map.is_some() {
        reject("does not support '--source-map'");
    }
    if options.auto_c_source {
        reject("does not support '--auto-c-source'");
    }
    // The LLVM backend shares the same persistent module interfaces as the C11
    // backend: the frontend stages are backend-independent.
    let (lib_dirs, package_build_config) =
        augment_lib_dirs_with_packages(&options.lib_dirs, input_path);
    let output_path = options
        .output
        .clone()
        .unwrap_or_else(|| BuildKind::Exe.default_output(input_path));
    let cache_dir = module_cache_dir(&output_path);
    let (program, primary, _sources, fingerprints, _stats) = load_program_with_imports(
        source,
        input_path,
        diagnostics,
        &lib_dirs,
        false,
        Some(&cache_dir),
    );
    report_diagnostics(
        input_path,
        source,
        &loi::check_with_warnings_from(&program, &primary),
        diagnostics,
    );
    let bindings = resolve_bindings(&module_fingerprint_paths(&fingerprints), &lib_dirs);
    let cc_flags = merge_package_cc_flags(
        effective_cc_flags(&options.cc_flags, &bindings),
        &package_build_config,
    );
    let c_sources = effective_c_sources(&options.c_sources, &bindings);
    let link_inputs = merge_package_link_inputs(bindings.link_inputs(), &package_build_config);
    let extern_flows = collect_extern_flows(source, input_path, &lib_dirs);
    let link_sources = with_auto_c_sources(
        &c_sources,
        options.auto_c_source,
        &extern_flows,
        &lib_dirs,
        diagnostics,
    );
    let provided_symbols = loi::helper_symbols_in_c_sources(&link_sources);
    let source_file = input_path.display().to_string();
    let ir = match loi::generate_llvm_ir_with_source_target(
        &program,
        &provided_symbols,
        Some(&source_file),
        options.profile.is_none() || options.profile.map(|p| p.is_debug()).unwrap_or(true),
        target.clone(),
    ) {
        Ok(ir) => ir,
        Err(error) => {
            eprintln!("loi: {}: {error}", input_path.display());
            process::exit(1);
        }
    };

    ensure_distinct_output(input_path, &output_path);

    let ir_path = temporary_path("ll");
    if let Err(error) = fs::write(&ir_path, ir) {
        eprintln!("loi: {}: {error}", ir_path.display());
        process::exit(1);
    }

    let compiler = Tool::from_env("CC", "clang");
    let mut command = compiler.command();
    command.arg("-Wno-override-module");
    if target.is_native() {
        command.arg("-std=c11");
        command.arg("-D_GNU_SOURCE");
        command.arg("-D_DEFAULT_SOURCE");
        command.arg("-I/usr/lib/gcc/x86_64-linux-gnu/13/include");
        command.arg("-I").arg(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tools/bindgen/include"
        ));
        command
            .arg("-I")
            .arg(concat!(env!("CARGO_MANIFEST_DIR"), "/vendor/sokol"));
        command.arg("-include").arg("string.h");
        command.arg("-include").arg("stddef.h");
        command.arg("-include").arg("stdbool.h");
    } else {
        if let Some(triple) = target.triple() {
            command.arg(format!("--target={triple}"));
        }
        if target.is_wasm32() {
            if let Ok(sysroot) = std::env::var("WASI_SYSROOT") {
                command.arg(format!("--sysroot={sysroot}"));
            }
        }
        command.arg("-std=c11");
    }
    if let Some(profile) = options.profile {
        command.arg(profile.cc_flag());
    }
    command.arg("-x").arg("ir").arg(&ir_path);
    // Reset the input language so user-supplied object or source files in
    // --cc-flag are not parsed as LLVM IR.
    command.arg("-x").arg("none");
    for source in &link_sources {
        command.arg(source);
    }
    let has_sokol = link_sources
        .iter()
        .any(|p| p.to_string_lossy().to_lowercase().contains("sokol"));
    if has_sokol && target.is_native() {
        command.arg("-DSOKOL_IMPL");
        command.arg("-D_POSIX_C_SOURCE=199309L");
        command.arg("-DSOKOL_GLCORE");
    }
    command.arg("-o").arg(&output_path);
    for flag in &cc_flags {
        command.arg(flag);
    }
    for input in &link_inputs {
        command.arg(input);
    }
    if target.is_native() {
        command.arg("-lm");
    }
    let success = run_tool(&compiler, "LLVM compiler", &mut command);
    let _ = fs::remove_file(&ir_path);
    if !success {
        process::exit(1);
    }
}

/// Multi-file LLVM build: check the merged program once, then emit one
/// LLVM IR module per input, compile each to an object file, and link.
pub(crate) fn build_llvm_multifile(
    options: &Options,
    primary_path: &Path,
    diagnostics: DiagnosticOptions,
    target: loi::LlvmTarget,
) {
    let reject = |message: &str| -> ! {
        eprintln!("loi: LLVM backend {message}");
        process::exit(2);
    };

    // Multi-file restrictions (some may be lifted in the future).
    if options.build_kind != BuildKind::Exe {
        reject("supports only executable builds");
    }
    if options.emit_c.is_some() {
        reject("does not support '--emit-c'");
    }
    if options.emit_h.is_some() {
        reject("does not support '--emit-h'");
    }
    if options.emit_ir.is_some() {
        reject("does not support '--emit-ir'");
    }
    if options.emit_llvm_ir.is_some() {
        reject("does not support '--emit-llvm-ir'");
    }
    if options.arena_size.is_some() {
        reject("does not support '--arena-size'");
    }
    if options.source_map.is_some() {
        reject("does not support '--source-map'");
    }
    if options.auto_c_source {
        reject("does not support '--auto-c-source'");
    }

    let (lib_dirs, package_build_config) =
        augment_lib_dirs_with_packages(&options.lib_dirs, primary_path);

    let obj_dir = options.obj_dir.clone().unwrap_or_else(|| {
        // Create a temporary object directory for this build.
        std::env::temp_dir().join(format!(
            "loi-llvm-obj-{}-{}",
            std::process::id(),
            std::fs::read_dir(std::env::temp_dir())
                .map(|mut d| d.next().is_some() as usize)
                .unwrap_or(0)
        ))
    });

    if let Err(error) = fs::create_dir_all(&obj_dir) {
        eprintln!("loi: {}: {error}", obj_dir.display());
        process::exit(1);
    }

    // Phase 1: Load all modules and track ownership per input file.
    let cache_dir = obj_dir.join(".loi-cache");
    let mut registry = ModuleRegistry::default();
    registry.cache_dir = Some(cache_dir.clone());
    let mut seen_inputs = HashSet::new();
    let mut roots: Vec<(PathBuf, HashSet<usize>, String)> = Vec::new();
    for input_path in &options.paths {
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
        if let Some(&id) = registry.by_path.get(&canonical_key(input_path)) {
            registry.roots.push(id);
        }
        let owned = (before..registry.modules.len()).collect::<HashSet<usize>>();
        roots.push((input_path.clone(), owned, source));
    }
    let fingerprints = compute_module_fingerprints(&registry.modules);
    write_module_interfaces(&cache_dir, &registry.modules, &fingerprints);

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
    // Monomorphization creates declarations such as `ident__i32` after the
    // per-module name lists above are built. Map each instance back to its
    // template so the translation unit owning the template also defines the
    // instance; otherwise multi-object links see undefined symbols.
    let (_, _, instance_bases) = loi::monomorphize_with_instances(&merged);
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
    report_diagnostics(
        primary_path,
        primary_source,
        &loi::check_with_warnings_from(&merged, &primary),
        diagnostics,
    );

    let bindings = resolve_bindings(&module_fingerprint_paths(&fingerprints), &lib_dirs);
    let cc_flags = merge_package_cc_flags(
        effective_cc_flags(&options.cc_flags, &bindings),
        &package_build_config,
    );
    let c_sources = effective_c_sources(&options.c_sources, &bindings);
    let link_inputs = merge_package_link_inputs(bindings.link_inputs(), &package_build_config);
    let extern_flows = collect_extern_flows_from_units(&units, &lib_dirs);
    let link_sources = with_auto_c_sources(
        &c_sources,
        false, // auto_c_source is rejected above
        &extern_flows,
        &lib_dirs,
        diagnostics,
    );

    let compiler = Tool::from_env("CC", "clang");
    let mut object_files = Vec::new();
    let mut object_stems: HashMap<String, usize> = HashMap::new();

    // Emit IR and compile objects. Independent units are compiled in parallel.
    struct LlvmJob {
        input_path: PathBuf,
        object_path: PathBuf,
        ir_path: PathBuf,
    }
    let mut jobs: Vec<LlvmJob> = Vec::new();
    for (input_path, defined, _source) in &units {
        let mut unit_defined = defined.clone();
        for (instance, base) in &instance_bases {
            if defined.contains(base) {
                unit_defined.insert(instance.clone());
            }
        }
        let provided_symbols = loi::helper_symbols_in_c_sources(&link_sources);
        let ir = match loi::generate_llvm_ir_with_subset(
            &merged,
            &provided_symbols,
            Some(&unit_defined),
            Some(&input_path.display().to_string()),
            options.profile != Some(BuildProfile::Release),
            target.clone(),
        ) {
            Ok(ir) => ir,
            Err(error) => {
                eprintln!("loi: {}: {error}", input_path.display());
                process::exit(1);
            }
        };

        let base_stem = input_path
            .file_stem()
            .and_then(|stem| stem.to_str())
            .filter(|stem| !stem.is_empty())
            .unwrap_or("output")
            .to_string();
        let stem = {
            let count = object_stems.entry(base_stem.clone()).or_insert(0);
            let chosen = if *count == 0 {
                base_stem
            } else {
                format!("{base_stem}-{}", *count + 1)
            };
            *count += 1;
            chosen
        };
        let object_path = obj_dir.join(format!("{stem}.o"));
        ensure_distinct_output(input_path, &object_path);

        let ir_path = temporary_path("ll");
        if let Err(error) = fs::write(&ir_path, ir) {
            eprintln!("loi: {}: {error}", ir_path.display());
            process::exit(1);
        }
        jobs.push(LlvmJob {
            input_path: input_path.clone(),
            object_path,
            ir_path,
        });
    }

    let profile = options.profile;
    let jobs_n = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(1)
        .max(1);
    let mut handles = Vec::new();
    for chunk in jobs.chunks((jobs.len() + jobs_n - 1) / jobs_n.max(1)) {
        let chunk: Vec<LlvmJob> = chunk
            .iter()
            .map(|j| LlvmJob {
                input_path: j.input_path.clone(),
                object_path: j.object_path.clone(),
                ir_path: j.ir_path.clone(),
            })
            .collect();
        let compiler = compiler.clone();
        let target = target.clone();
        handles.push(std::thread::spawn(move || {
            for job in chunk {
                let mut command = compiler.command();
                command.arg("-Wno-override-module");
                if target.is_native() {
                    command.arg("-std=c11");
                } else {
                    if let Some(triple) = target.triple() {
                        command.arg(format!("--target={triple}"));
                    }
                    if target.is_wasm32() {
                        if let Ok(sysroot) = std::env::var("WASI_SYSROOT") {
                            command.arg(format!("--sysroot={sysroot}"));
                        }
                    }
                }
                if let Some(profile) = profile {
                    command.arg(profile.cc_flag());
                }
                command
                    .arg("-c")
                    .arg("-x")
                    .arg("ir")
                    .arg("-o")
                    .arg(&job.object_path)
                    .arg(&job.ir_path);
                if !run_tool(&compiler, "LLVM compiler", &mut command) {
                    let _ = fs::remove_file(&job.ir_path);
                    return Err(job.input_path);
                }
                let _ = fs::remove_file(&job.ir_path);
            }
            Ok(())
        }));
    }
    let mut failed = false;
    for h in handles {
        match h.join() {
            Ok(Ok(())) => {}
            Ok(Err(path)) => {
                eprintln!("loi: failed to compile {}", path.display());
                failed = true;
            }
            Err(_) => {
                eprintln!("loi: compiler worker panicked");
                failed = true;
            }
        }
    }
    if failed {
        process::exit(1);
    }
    for job in &jobs {
        object_files.push(job.object_path.clone());
    }

    // Link the object files.
    let output_path = options
        .output
        .clone()
        .unwrap_or_else(|| BuildKind::Exe.default_output(primary_path));
    ensure_distinct_output(primary_path, &output_path);

    let mut command = compiler.command();
    if !target.is_native() {
        if let Some(triple) = target.triple() {
            command.arg(format!("--target={triple}"));
        }
        if target.is_wasm32() {
            if let Ok(sysroot) = std::env::var("WASI_SYSROOT") {
                command.arg(format!("--sysroot={sysroot}"));
            }
        }
    }
    if let Some(profile) = options.profile {
        command.arg(profile.cc_flag());
    }
    for flag in &cc_flags {
        command.arg(flag);
    }
    for obj in &object_files {
        command.arg(obj);
    }
    for source in &link_sources {
        command.arg(source);
    }
    // Package metadata contributes `-L`, `-l`, explicit archives and extra
    // link flags after the objects, so static archives resolve.
    for input in &link_inputs {
        command.arg(input);
    }
    command.arg("-o").arg(&output_path);
    if target.is_native() {
        command.arg("-lm");
    }
    let success = run_tool(&compiler, "LLVM linker", &mut command);

    // Clean up temporary object directory if we created it.
    if options.obj_dir.is_none() {
        let _ = fs::remove_dir_all(&obj_dir);
    }

    if !success {
        process::exit(1);
    }
}
