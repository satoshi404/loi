//! `loi clean`: remove generated build artifacts.

use super::*;

pub(crate) fn clean_source(options: &Options) {
    if options.clean_packages {
        let packages = env::current_dir()
            .unwrap_or_else(|_| PathBuf::from("."))
            .join(".loi")
            .join("packages");
        match fs::remove_dir_all(&packages) {
            Ok(()) => println!("loi: removed {}", packages.display()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                println!("loi: no package cache at {}", packages.display())
            }
            Err(error) => {
                eprintln!("loi: {}: {error}", packages.display());
                process::exit(1);
            }
        }
        if options.paths.is_empty() {
            return;
        }
    }
    let Some(primary_path) = options.paths.first() else {
        eprintln!("loi: 'clean' requires a source file or '--packages'");
        process::exit(2);
    };

    // Single-file: use stamp-based cleaning (only remove default artifacts
    // that have a stamp, plus any explicit -o output).
    if options.paths.len() == 1 {
        let targets = match options.output.as_deref() {
            Some(output) => {
                ensure_distinct_output(primary_path, output);
                vec![output.to_path_buf()]
            }
            None => [BuildKind::Exe, BuildKind::Object, BuildKind::Library]
                .into_iter()
                .map(|kind| kind.default_output(primary_path))
                .filter(|output| build_stamp_path(output).is_file())
                .collect(),
        };

        for output in targets {
            let stamp = build_stamp_path(&output);
            if let Some(retained_c) = stamp_retained_c(&stamp)
                && retained_c.as_path() != primary_path
                && retained_c != output
            {
                remove_build_artifact(&retained_c);
            }
            remove_build_artifact(&output);
            remove_build_artifact(&stamp);
            remove_build_artifact(&build_manifest_path(&output));
        }
        return;
    }

    // Multi-file: remove object files next to each source, plus the explicit
    // -o output if given.
    let mut targets = Vec::new();
    if let Some(output) = options.output.as_deref() {
        ensure_distinct_output(primary_path, output);
        targets.push(output.to_path_buf());
    }
    for input_path in &options.paths {
        let object_path = input_path.with_extension("o");
        if object_path.is_file() {
            targets.push(object_path);
        }
    }

    for target in targets {
        remove_build_artifact(&target);
    }
    remove_build_artifact(&multi_build_manifest_path(
        primary_path,
        options.output.as_deref(),
        options.obj_dir.as_deref(),
    ));
}
pub(crate) fn remove_build_artifact(path: &Path) {
    match fs::remove_file(path) {
        Ok(()) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            eprintln!("loi: {}: {error}", path.display());
            process::exit(1);
        }
    }
}
