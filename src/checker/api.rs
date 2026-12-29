use super::*;

pub(crate) fn is_callback_void(ty: &Type) -> bool {
    matches!(ty, Type::Named(name, _) if name == "void")
}

/// Check a complete program, returning every diagnostic found.
pub fn check(program: &Program) -> Vec<Diagnostic> {
    let program = match crate::expand::expand_program(program) {
        Ok(program) => program,
        Err(errors) => return errors,
    };
    check_expanded(&program)
}

/// Check a program that has already been expanded.
///
/// Stage-separated drivers expand once, then hand the same expanded AST to the
/// checker and the backend instead of repeating the expansion pass.
pub fn check_expanded(program: &Program) -> Vec<Diagnostic> {
    // `@cfg` declarations that do not match the host target are removed before
    // name resolution, so their bodies never produce unknown-name or type
    // errors on this target.
    let filtered = crate::attributes::filter_program(program, crate::attributes::active_cfg());
    let program = &filtered;
    let (program, mono_errors, source_names) = crate::monomorphize::monomorphize_for_check(program);
    let has_mono_errors = !mono_errors.is_empty();
    let mut diagnostics = mono_errors
        .into_iter()
        .map(|error| Diagnostic::from_error(error.message, error.span))
        .collect::<Vec<_>>();
    if has_mono_errors {
        // Generic errors (missing arguments, recursion limits, name
        // collisions) leave the program partly rewritten. Checking it would
        // only add cascades about unknown generated names. Bound diagnostics
        // already carry source spelling from the monomorphizer; rewriting all
        // mono errors here would hide the generated name in collision reports.
        return diagnostics;
    }
    for error in crate::const_eval::validate_comptime_functions(&program) {
        diagnostics.push(Diagnostic::from_error(error.message, error.span));
    }
    for error in crate::const_eval::check_comptime_expressions(&program) {
        diagnostics.push(Diagnostic::from_error(error.message, error.span));
    }
    let mut checker = Checker::new();
    checker.collect_names(&program);
    checker.resolve_interfaces(&program);
    checker.resolve_marks_and_choices(&program);
    checker.check_interface_value_cycles(&program);
    checker.resolve_functions(&program);
    checker.analyze_flow_summaries(&program);
    checker.check_interface_defaults(&program);
    checker.declare_globals(&program);
    checker.check_functions(&program);
    checker.check_all_with_attrs(&program);
    checker.check_all_attributes(&program);
    diagnostics.extend(checker.diagnostics);
    diagnostics.extend(crate::attributes::usage_warnings(&program));
    show_source_names(&mut diagnostics, &source_names);
    diagnostics
}

/// Check a program and also attach source-level warnings from that program.
pub fn check_with_warnings(program: &Program) -> Vec<Diagnostic> {
    check_with_warnings_from(program, program)
}

/// Check `program` and attach warnings from `warning_program`.
///
/// Warnings are computed from the unflattened AST of one source file, so their
/// spans and names match the text the user wrote and imported modules cannot
/// report warnings against the wrong file. They are intended for the CLI and
/// editor tooling; `check` keeps returning errors only for embedders that rely
/// on that shape.
pub fn check_with_warnings_from(program: &Program, warning_program: &Program) -> Vec<Diagnostic> {
    let errors = check(program);
    attach_warnings(errors, warning_program)
}

/// Like [`check_with_warnings_from`], but `program` is already expanded.
pub fn check_expanded_with_warnings_from(
    program: &Program,
    warning_program: &Program,
) -> Vec<Diagnostic> {
    let errors = check_expanded(program);
    attach_warnings(errors, warning_program)
}

fn attach_warnings(errors: Vec<Diagnostic>, warning_program: &Program) -> Vec<Diagnostic> {
    // Do not pile style warnings on top of a program that already has errors:
    // unused bindings in broken code are usually a consequence of the error.
    if errors.iter().any(|diagnostic| diagnostic.is_error()) {
        return errors;
    }
    // Lint the expanded form so spliced statements count as uses and bindings.
    let lint_program =
        crate::expand::expand_program(warning_program).unwrap_or_else(|_| warning_program.clone());
    let mut diagnostics = crate::lint::warnings(&lint_program);
    diagnostics.extend(errors);
    diagnostics
}

/// Replace monomorphized identifiers in diagnostics with the spelling the user
/// wrote. Generated C symbols stay mangled; only messages are rewritten.
fn show_source_names(
    diagnostics: &mut [Diagnostic],
    source_names: &std::collections::HashMap<String, String>,
) {
    if source_names.is_empty() {
        return;
    }
    // Longest first so `Vec__i32__i64` is not split into `Vec<i32>__i64`.
    let mut names = source_names.iter().collect::<Vec<_>>();
    names.sort_by_key(|entry| std::cmp::Reverse(entry.0.len()));
    for diagnostic in diagnostics {
        let rewrite = |text: &str| {
            let mut text = text.to_string();
            for (mangled, source) in &names {
                text = replace_identifier(&text, mangled, source);
            }
            text
        };
        diagnostic.message = rewrite(&diagnostic.message);
        if let Some(label) = &diagnostic.label {
            diagnostic.label = Some(rewrite(label));
        }
        for secondary in &mut diagnostic.secondary {
            secondary.label = rewrite(&secondary.label);
        }
        if let Some(help) = &diagnostic.help {
            diagnostic.help = Some(rewrite(help));
        }
        if let Some(note) = &diagnostic.note {
            diagnostic.note = Some(rewrite(note));
        }
    }
}

fn replace_identifier(text: &str, needle: &str, replacement: &str) -> String {
    let bytes = text.as_bytes();
    let mut result = String::with_capacity(text.len());
    let mut index = 0;
    while index < text.len() {
        if text[index..].starts_with(needle) {
            let before = index == 0 || !is_identifier_byte(bytes[index - 1]);
            let end = index + needle.len();
            let after = end == text.len() || !is_identifier_byte(bytes[end]);
            if before && after {
                result.push_str(replacement);
                index = end;
                continue;
            }
        }
        let character = text[index..].chars().next().expect("valid char boundary");
        result.push(character);
        index += character.len_utf8();
    }
    result
}

fn is_identifier_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'_'
}
