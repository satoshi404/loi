//! `loi gen`: emit C, headers and intermediate files.

use super::*;

#[allow(clippy::too_many_arguments)]
pub(crate) fn gen_source(
    source: &str,
    path: &Path,
    output: Option<&Path>,
    emit_h: Option<&Path>,
    source_map: Option<&Path>,
    emit_ir: Option<&Path>,
    emit_llvm_ir: Option<&Path>,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
) {
    let (program, primary, _sources, _fingerprints, _stats) =
        load_program_with_imports(source, path, diagnostics, lib_dirs, false, None);
    let c_source = generate_checked_program(
        &program,
        &primary,
        path,
        source,
        source_map,
        diagnostics,
        true,
    );
    match output {
        Some(output) => {
            ensure_distinct_output(path, output);
            if let Err(error) = fs::write(output, c_source) {
                eprintln!("loi: {}: {error}", output.display());
                process::exit(1);
            }
        }
        None => print!("{c_source}"),
    }
    if let Some(header_path) = emit_h {
        ensure_distinct_output(path, header_path);
        match loi::generate_header_named(&program, None, Some(header_path)) {
            Ok(header) => {
                if let Err(error) = fs::write(header_path, header) {
                    eprintln!("loi: {}: {error}", header_path.display());
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        }
    }
    if let Some(ir_path) = emit_ir {
        match loi::generate_ir(&program) {
            Ok(ir) => {
                if let Err(error) = fs::write(ir_path, ir) {
                    eprintln!("loi: {}: {error}", ir_path.display());
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        }
    }
    if let Some(ir_path) = emit_llvm_ir {
        ensure_distinct_output(path, ir_path);
        let source_file = path.display().to_string();
        let target = loi::LlvmTarget::from_target(&loi::attributes::active_cfg().target);
        match loi::generate_llvm_ir_with_source_target(
            &program,
            &std::collections::HashSet::new(),
            Some(&source_file),
            true,
            target,
        ) {
            Ok(ir) => {
                if let Err(error) = fs::write(ir_path, ir) {
                    eprintln!("loi: {}: {error}", ir_path.display());
                    process::exit(1);
                }
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        }
    }
}
