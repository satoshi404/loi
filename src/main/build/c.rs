//! C11 backend build driver.

use super::*;

pub(crate) struct CBuildSetup {
    pub(crate) lib_dirs: Vec<PathBuf>,
    pub(crate) package_build_config: loi::package::PackageBuildConfig,
    pub(crate) compiler: Tool,
    pub(crate) archiver: Option<Tool>,
    pub(crate) arena_flag: Option<String>,
}

pub(crate) fn check_c_source_combination(
    kind: BuildKind,
    c_sources: &[PathBuf],
    auto_c_source: bool,
) {
    if (!c_sources.is_empty() || auto_c_source) && kind == BuildKind::Object {
        eprintln!(
            "loi: {} cannot be combined with '--emit obj'",
            link_flag_names(c_sources, auto_c_source)
        );
        process::exit(2);
    }
}

pub(crate) fn prepare_c_build(
    kind: BuildKind,
    lib_dirs: &[PathBuf],
    primary_path: &Path,
    arena_size: Option<u64>,
) -> CBuildSetup {
    // Augment lib_dirs with package manager library roots
    let (lib_dirs, package_build_config) = augment_lib_dirs_with_packages(lib_dirs, primary_path);

    let compiler = Tool::from_env("CC", "cc");
    let archiver = (kind == BuildKind::Library).then(|| Tool::from_env("AR", "ar"));
    let arena_flag = arena_size.map(|size| format!("-DLOI_ARENA_SIZE={size}"));
    CBuildSetup {
        lib_dirs,
        package_build_config,
        compiler,
        archiver,
        arena_flag,
    }
}

pub(crate) fn run_unity_c_build(
    paths: &[PathBuf],
    primary_path: &Path,
    request: &BuildRequest<'_>,
    lib_dirs: &[PathBuf],
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    timings.mark("resolve+check");
    build_unity(
        paths,
        primary_path,
        request.output,
        request.kind,
        request.profile,
        request.cc_flags,
        request.c_sources,
        request.auto_c_source,
        request.arena_size,
        lib_dirs,
        diagnostics,
        timings,
    );
}

pub(crate) fn build_source(
    paths: &[PathBuf],
    primary_path: &Path,
    request: BuildRequest<'_>,
    diagnostics: DiagnosticOptions,
    timings: &mut Timings,
) {
    // Keep the command-line spellings available after a branch shadows them
    // with the effective (CLI + package metadata) lists.
    let cli_cc_flags = request.cc_flags;
    let cli_c_sources = request.c_sources;

    check_c_source_combination(request.kind, request.c_sources, request.auto_c_source);

    // Augment lib_dirs with package manager library roots and resolve tools.
    let CBuildSetup {
        lib_dirs,
        package_build_config,
        compiler,
        archiver,
        arena_flag,
    } = prepare_c_build(
        request.kind,
        request.lib_dirs,
        primary_path,
        request.arena_size,
    );

    // Unity build: emit single C file for all inputs (fast clean builds, no incremental)
    if request.unity && paths.len() > 1 {
        run_unity_c_build(
            paths,
            primary_path,
            &request,
            &lib_dirs,
            diagnostics,
            timings,
        );
        return;
    }

    if paths.len() == 1 && request.obj_dir.is_none() {
        build_single_source(
            paths,
            request.output,
            request.kind,
            request.profile,
            request.rebuild,
            request.emit_c,
            request.emit_h,
            request.arena_size,
            request.source_map,
            request.emit_ir,
            cli_cc_flags,
            cli_c_sources,
            request.auto_c_source,
            &lib_dirs,
            &package_build_config,
            compiler,
            archiver,
            arena_flag,
            diagnostics,
            timings,
            request.explain,
            request.graph,
            request.why,
        );
        return;
    }

    build_multi_source(
        paths,
        primary_path,
        request.output,
        request.obj_dir,
        request.kind,
        request.profile,
        request.rebuild,
        request.emit_c,
        request.emit_h,
        request.arena_size,
        request.source_map,
        request.emit_ir,
        cli_cc_flags,
        cli_c_sources,
        request.auto_c_source,
        &lib_dirs,
        &package_build_config,
        compiler,
        archiver,
        diagnostics,
        timings,
        request.jobs,
        request.explain,
        request.graph,
        request.why,
    );
}
