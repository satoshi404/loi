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
        build_single_source(
            paths,
            output,
            kind,
            profile,
            rebuild,
            emit_c,
            emit_h,
            arena_size,
            source_map,
            emit_ir,
            cli_cc_flags,
            cli_c_sources,
            auto_c_source,
            &lib_dirs,
            &package_build_config,
            compiler,
            archiver,
            arena_flag,
            diagnostics,
            timings,
            explain,
            graph,
            why,
        );
        return;
    }

    build_multi_source(
        paths,
        primary_path,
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
        cli_cc_flags,
        cli_c_sources,
        auto_c_source,
        &lib_dirs,
        &package_build_config,
        compiler,
        archiver,
        diagnostics,
        timings,
        jobs,
        explain,
        graph,
        why,
    );
}
