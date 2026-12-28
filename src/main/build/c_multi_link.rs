//! Multi-object linking, manifest writing and explain output.

use super::*;

/// Link or archive the objects according to the requested build kind.
#[allow(clippy::too_many_arguments)]
pub(crate) fn link_multi_target(
    kind: BuildKind,
    link_reusable: bool,
    compiler: &Tool,
    archiver: Option<&Tool>,
    profile_flag: Option<&str>,
    arena_flag: Option<&str>,
    output_path: &Path,
    object_files: &[PathBuf],
    link_sources: &[PathBuf],
    cc_flags: &[String],
    link_inputs: &[String],
    extern_flows: &[ExternFlow],
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    match kind {
        BuildKind::Exe => {
            if link_reusable {
                timings.mark("link");
            } else {
                let mut command = compiler.command();
                command.arg("-std=c11");
                if let Some(flag) = profile_flag {
                    command.arg(flag);
                }
                if let Some(flag) = arena_flag {
                    command.arg(flag);
                }
                command.arg("-o").arg(output_path);
                for obj in object_files {
                    command.arg(obj);
                }
                for source in link_sources {
                    command.arg(source);
                }
                // Linker inputs (notably `-l` flags) must follow the objects.
                for flag in cc_flags {
                    command.arg(flag);
                }
                for input in link_inputs {
                    command.arg(input);
                }
                command.arg("-lm");
                let link_context = LinkContext {
                    extern_flows: extern_flows.to_vec(),
                    options: diagnostics,
                };
                if !run_c_link(compiler, &mut command, &link_context) {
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
            let Some(archiver) = archiver else {
                eprintln!("loi: archiver not configured");
                process::exit(1);
            };
            if link_reusable {
                timings.mark("link");
            } else {
                let archived = {
                    let mut command = archiver.command();
                    command.arg("rcs").arg(output_path);
                    for obj in object_files {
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
}

/// Decide whether the linker can be skipped, then link or archive the objects.
/// Returns the link fingerprint and whether the link was reused.
#[allow(clippy::too_many_arguments)]
pub(crate) fn link_multi_output(
    request: &BuildRequest<'_>,
    compiler: &Tool,
    archiver: Option<&Tool>,
    state: &MultiBuildState,
    all_objects: &[BuildObject],
    manifest_c_sources: &[(PathBuf, String)],
    jobs_count: usize,
    link_sources: &[PathBuf],
    link_inputs: &[String],
    extern_flows: &[ExternFlow],
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) -> (String, bool) {
    if request.kind == BuildKind::Library && !link_sources.is_empty() {
        eprintln!(
            "loi: {} is not supported by multi-file library builds",
            link_flag_names(&state.config.c_sources, request.auto_c_source)
        );
        process::exit(2);
    }

    let link_fp = link_fingerprint(
        request.kind,
        &state.config.config_hash,
        all_objects,
        manifest_c_sources,
        &state.output_path,
    );
    // The linker only needs to run when an object was recompiled or a link
    // input changed. A pure reuse build leaves the existing output in place.
    let link_reusable = !request.rebuild
        && jobs_count == 0
        && state
            .old_manifest
            .as_ref()
            .is_some_and(|manifest| manifest.link_fingerprint == link_fp)
        && (request.kind == BuildKind::Object || state.output_path.is_file());
    timings.record_link(!link_reusable && request.kind != BuildKind::Object);

    let profile_flag = request.profile.map(|p| p.cc_flag());
    let arena_flag = request
        .arena_size
        .map(|size| format!("-DLOI_ARENA_SIZE={size}"));
    let object_files = all_objects
        .iter()
        .map(|object| object.object_path.clone())
        .collect::<Vec<_>>();
    link_multi_target(
        request.kind,
        link_reusable,
        compiler,
        archiver,
        profile_flag.as_deref(),
        arena_flag.as_deref(),
        &state.output_path,
        &object_files,
        link_sources,
        &state.config.cc_flags,
        link_inputs,
        extern_flows,
        diagnostics,
        timings,
    );
    (link_fp, link_reusable)
}

/// Print the explain report and write the build manifest.
#[allow(clippy::too_many_arguments)]
pub(crate) fn finish_multi_build(
    state: &MultiBuildState,
    fingerprints: &[ModuleFingerprint],
    manifest_c_sources: &[(PathBuf, String)],
    link_fp: &str,
    all_objects: &[BuildObject],
    invalidation: &Invalidation,
    reused_objects: usize,
    jobs_count: usize,
    link_reusable: bool,
    explain: bool,
) {
    if explain {
        let report = BuildManifest {
            target: state.output_path.clone(),
            config_hash: state.config.config_hash.clone(),
            target_fingerprint: modules_target_fingerprint(
                fingerprints,
                &state.config.config_hash,
                manifest_c_sources,
            ),
            link_fingerprint: link_fp.to_string(),
            modules: fingerprints.to_vec(),
            objects: all_objects.to_vec(),
            c_sources: manifest_c_sources.to_vec(),
            bindings: binding_records(&state.config.bindings),
        };
        print_explain(&report, invalidation, false);
        eprintln!("  objects: {reused_objects} reused, {jobs_count} recompiled");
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
        modules_target_fingerprint(fingerprints, &state.config.config_hash, manifest_c_sources);
    let manifest = BuildManifest {
        target: state.output_path.clone(),
        config_hash: state.config.config_hash.clone(),
        target_fingerprint,
        link_fingerprint: link_fp.to_string(),
        modules: fingerprints.to_vec(),
        objects: all_objects.to_vec(),
        c_sources: manifest_c_sources.to_vec(),
        bindings: binding_records(&state.config.bindings),
    };
    let _ = write_build_manifest(&state.manifest_path, &manifest);
}

/// Link the objects, write the manifest and finish the build timings.
#[allow(clippy::too_many_arguments)]
pub(crate) fn link_and_finish_multi(
    request: &BuildRequest<'_>,
    compiler: &Tool,
    archiver: Option<&Tool>,
    state: &MultiBuildState,
    fingerprints: &[ModuleFingerprint],
    manifest_c_sources: &[(PathBuf, String)],
    all_objects: &[BuildObject],
    invalidation: &Invalidation,
    reused_objects: usize,
    jobs_count: usize,
    link_sources: &[PathBuf],
    link_inputs: &[String],
    extern_flows: &[ExternFlow],
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    let (link_fp, link_reusable) = link_multi_output(
        request,
        compiler,
        archiver,
        state,
        all_objects,
        manifest_c_sources,
        jobs_count,
        link_sources,
        link_inputs,
        extern_flows,
        diagnostics,
        timings,
    );
    finish_multi_build(
        state,
        fingerprints,
        manifest_c_sources,
        &link_fp,
        all_objects,
        invalidation,
        reused_objects,
        jobs_count,
        link_reusable,
        request.explain,
    );
    timings.finish("done");
}
