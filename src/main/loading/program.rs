//! Checked program generation from loaded modules.

use super::*;

pub(crate) fn generate_checked_program(
    program: &loi::Program,
    primary: &loi::Program,
    path: &Path,
    source: &str,
    source_map_path: Option<&Path>,
    diagnostics: DiagnosticOptions,
    checked_arithmetic: bool,
) -> String {
    report_diagnostics(
        path,
        source,
        &loi::check_with_warnings_from(program, primary),
        diagnostics,
    );

    let source_file = path.display().to_string();
    match loi::generate_c_with_source(
        program,
        source_map_path,
        Some(&source_file),
        checked_arithmetic,
    ) {
        Ok(c_source) => c_source,
        Err(error) => {
            eprintln!("loi: {}: {error}", path.display());
            process::exit(1);
        }
    }
}

pub(crate) fn ensure_distinct_output(input: &Path, output: &Path) {
    if input == output {
        eprintln!(
            "loi: output path must differ from input '{}'",
            input.display()
        );
        process::exit(2);
    }
}
