//! `loi make`: build the current project.

use super::*;

pub(crate) fn make_project() {
    let script = Path::new("build.loi");
    if !script.is_file() {
        eprintln!("loi: no build.loi in the current directory (run 'loi init NAME')");
        process::exit(2);
    }

    let Some(lib_dir) = toolchain_lib_dir() else {
        eprintln!(
            "loi: could not locate stdlib/build.loi; set LOI_TOOLCHAIN_STDLIB to the standard-library directory"
        );
        process::exit(2);
    };
    // TODO(bug): `process_shim.c` foi removido na migração zero-shim; `loi make`
    // ainda procura esse arquivo e falha. Apontar para `ffi_wrap.c` quando a
    // refatoração permitir mudar lógica.
    let process_shim = lib_dir.join("process_shim.c");
    if !process_shim.is_file() {
        eprintln!("loi: missing toolchain shim '{}'", process_shim.display());
        process::exit(2);
    }
    let Ok(self_path) = env::current_exe() else {
        eprintln!("loi: could not locate the running compiler");
        process::exit(1);
    };
    for dir in [Path::new("output"), Path::new("output/objects")] {
        if let Err(error) = fs::create_dir_all(dir) {
            eprintln!("loi: {}: {error}", dir.display());
            process::exit(1);
        }
    }

    // Cache the compiled build runner so `loi make` does not recompile
    // build.loi on every invocation when nothing relevant changed.
    let cache_dir = Path::new(".loi");
    let _ = fs::create_dir_all(cache_dir);
    let runner = cache_dir.join("make-runner");
    let key_file = cache_dir.join("make-runner.key");

    let key = make_runner_key(script, &self_path, &process_shim, &lib_dir);
    let needs_compile = match fs::read_to_string(&key_file) {
        Ok(old) if old.trim() == key && runner.is_file() => false,
        _ => true,
    };

    if needs_compile {
        compile_make_runner(&self_path, script, &lib_dir, &runner, &key_file, &key);
    }

    let run_status = Command::new(&runner)
        .env("LOI_SELF", &self_path)
        .env("LOI_TOOLCHAIN_STDLIB", &lib_dir)
        // Compatibility alias for older `build.loi` scripts.
        .env("LOI_TOOLCHAIN_LIB", &lib_dir)
        .status();
    let code = match run_status {
        Ok(status) => status.code().unwrap_or(1),
        Err(error) => {
            eprintln!("loi: failed to run '{}': {error}", runner.display());
            1
        }
    };
    process::exit(code);
}

pub(crate) fn metadata_key(path: &Path) -> String {
    match fs::metadata(path) {
        Ok(m) => {
            let mtime = m
                .modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            format!("{}:{}:{}:{}", path.display(), m.len(), mtime, m.is_file())
        }
        Err(_) => format!("{}:missing", path.display()),
    }
}

pub(crate) fn collect_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("");
            if path.is_dir() {
                // skip build artifacts / VCS / cache
                if name == ".git"
                    || name == ".loi"
                    || name == "output"
                    || name == "target"
                    || name == "node_modules"
                {
                    continue;
                }
                collect_files(&path, out);
            } else {
                out.push(path);
            }
        }
    }
}

/// Fingerprint every input that can change the compiled build runner.
pub(crate) fn make_runner_key(
    script: &Path,
    self_path: &Path,
    process_shim: &Path,
    lib_dir: &Path,
) -> String {
    // Include the entry script, the compiler, the shim, every .loi file in the
    // project (so imported build helpers invalidate the cache) and every file
    // in the stdlib directory.
    let mut files = vec![
        script.to_path_buf(),
        self_path.to_path_buf(),
        process_shim.to_path_buf(),
    ];
    let mut project_loi = Vec::new();
    collect_files(Path::new("."), &mut project_loi);
    for p in project_loi {
        if p.extension().and_then(|e| e.to_str()) == Some("loi") {
            files.push(p);
        }
    }
    let mut stdlib_files = Vec::new();
    collect_files(lib_dir, &mut stdlib_files);
    files.extend(stdlib_files);

    files.sort();
    files.dedup();
    files
        .iter()
        .map(|p| metadata_key(p))
        .collect::<Vec<_>>()
        .join("|")
}

pub(crate) fn compile_make_runner(
    self_path: &Path,
    script: &Path,
    lib_dir: &Path,
    runner: &Path,
    key_file: &Path,
    key: &str,
) {
    let mut compile_cmd = Command::new(self_path);
    compile_cmd
        .arg("build")
        .arg(script)
        .arg("-o")
        .arg(runner)
        .arg("--debug")
        .arg("--auto-c-source")
        .arg("--lib-dir")
        .arg(lib_dir);
    if command_available("tcc") {
        compile_cmd.arg("--backend").arg("tcc");
    }
    let compile_status = compile_cmd.status();
    match compile_status {
        Ok(status) if status.success() => {}
        Ok(status) => {
            process::exit(status.code().unwrap_or(1));
        }
        Err(error) => {
            eprintln!("loi: failed to run '{}': {error}", self_path.display());
            process::exit(1);
        }
    }
    let _ = fs::write(key_file, key);
}
