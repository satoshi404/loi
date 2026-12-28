//! Diagnostic options and reporting for the CLI.

use super::*;

#[derive(Clone, Copy)]
pub(crate) struct DiagnosticOptions {
    pub(crate) format: ErrorFormat,
    pub(crate) color: ColorChoice,
}

/// Render a single frontend error and stop, using the same format and colors
/// as checker diagnostics.
pub(crate) fn report_one_diagnostic(
    path: &Path,
    source: &str,
    diagnostic: loi::Diagnostic,
    options: DiagnosticOptions,
) -> ! {
    let color = options.color.resolve();
    let rendered = loi::diagnostic::render_all(
        &[diagnostic],
        source,
        &path.display().to_string(),
        options.format,
        color,
    );
    eprint!("{rendered}");
    process::exit(1);
}

pub(crate) fn report_diagnostics(
    path: &Path,
    source: &str,
    diagnostics: &[loi::Diagnostic],
    options: DiagnosticOptions,
) {
    // A clean JSON check is still a structured result (`[]`), so clients do not
    // have to special-case empty stderr. Human and short formats stay silent.
    if diagnostics.is_empty() && options.format != loi::ErrorFormat::Json {
        return;
    }

    // Warnings are still printed (the LSP reads stderr for structured
    // diagnostics), but only errors make the compiler exit unsuccessfully.
    let has_errors = diagnostics.iter().any(|diagnostic| diagnostic.is_error());
    let color = options.color.resolve();
    let rendered = loi::diagnostic::render_all(
        diagnostics,
        source,
        &path.display().to_string(),
        options.format,
        color,
    );
    eprint!("{rendered}");
    if has_errors {
        process::exit(1);
    }
}
