//! Cached check and monomorphize stages shared by the C build paths.

use super::*;

/// Run the checker on the expanded program, reusing the cached diagnostics for
/// the same semantic key. Diagnostic errors are cached too.
pub(crate) fn check_stage_cached(
    cache_dir: &Path,
    semantic_key: &str,
    expanded: &loi::Program,
    primary: &loi::Program,
    timings: &mut Timings,
) -> Vec<loi::Diagnostic> {
    let check_path = stage_cache_path(cache_dir, "check", semantic_key);
    match read_stage_cache::<Vec<loi::Diagnostic>>(&check_path) {
        Some(diagnostics) => {
            timings.record_stage("check", 1, 0);
            diagnostics
        }
        None => {
            let diagnostics = loi::check_expanded_with_warnings_from(expanded, primary);
            timings.record_stage("check", 0, 1);
            if !diagnostics.iter().any(loi::Diagnostic::is_error) {
                write_stage_cache(&check_path, &diagnostics);
            }
            diagnostics
        }
    }
}

/// Monomorphize the expanded program, reusing the cached program and instance
/// map for the same semantic key.
pub(crate) fn monomorphize_stage_cached(
    cache_dir: &Path,
    semantic_key: &str,
    expanded: &loi::Program,
    timings: &mut Timings,
) -> (loi::Program, HashMap<String, String>) {
    let mono_path = stage_cache_path(cache_dir, "monomorphize", semantic_key);
    match read_stage_cache::<MonoStageCache>(&mono_path) {
        Some(mut stage) => {
            loi::optimize::optimize_program(&mut stage.program);
            timings.record_stage("monomorphize", 1, 0);
            (stage.program, stage.instances)
        }
        None => {
            let (mut program, mono_errors, instances) = loi::monomorphize_with_instances(expanded);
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
    }
}
