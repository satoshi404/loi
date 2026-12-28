//! Single-file modes: lex, parse, fmt and check.

use super::*;

pub(crate) fn lex(source: &str, path: &Path, diagnostics: DiagnosticOptions) {
    match loi::tokenize(source, &path.display().to_string()) {
        Ok(tokens) => {
            for token in &tokens {
                if token.kind == loi::TokenKind::Newline {
                    println!("{}:{} newline", token.line, token.column);
                } else {
                    println!(
                        "{}:{} {} '{}'",
                        token.line,
                        token.column,
                        token.kind.name(),
                        token.lexeme
                    );
                }
            }
        }
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(
                error.message,
                frontend_span(error.line, error.column, Some(error.end_column)),
            ),
            diagnostics,
        ),
    }
}

pub(crate) fn parse_source(source: &str, path: &Path, diagnostics: DiagnosticOptions) {
    let program = load_program(source, path, diagnostics);
    println!("{program:#?}");
}

pub(crate) fn format_source(source: &str, path: &Path, diagnostics: DiagnosticOptions) {
    let filename = path.display().to_string();
    let (tokens, comments) = match loi::tokenize_with_comments(source, &filename) {
        Ok(parts) => parts,
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(
                error.message,
                frontend_span(error.line, error.column, Some(error.end_column)),
            ),
            diagnostics,
        ),
    };
    let program = match loi::parse(tokens) {
        Ok(program) => program,
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(error.message, loi::Span::new(error.line, error.column)),
            diagnostics,
        ),
    };
    print!("{}", loi::format_program_with_comments(&program, &comments));
}

pub(crate) fn check_source(
    source: &str,
    path: &Path,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
) {
    let (lib_dirs, _package_build_config) = augment_lib_dirs_with_packages(lib_dirs, path);
    let (program, primary, _sources, _fingerprints, _stats) =
        load_program_with_imports(source, path, diagnostics, &lib_dirs, false, None);
    report_diagnostics(
        path,
        source,
        &loi::check_with_warnings_from(&program, &primary),
        diagnostics,
    );
}
