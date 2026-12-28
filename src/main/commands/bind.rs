//! `loi bind`: generate, verify and list FFI bindings.

use super::*;

/// `loi bind ...`: regenerate or verify the C bindings described by each
/// package's `bindings.json`.
pub(crate) fn run_bind(options: &Options) {
    let subcommand = options
        .paths
        .first()
        .map(|path| path.display().to_string())
        .unwrap_or_default();
    match subcommand.as_str() {
        "generate" | "gen" => bind_generate(&options.paths[1..], options.bind_check),
        "list" => bind_list(&options.paths[1..]),
        "verify" => bind_verify(&options.paths[1..]),
        "" => {
            eprintln!("loi: 'bind' requires 'generate', 'verify' or 'list'");
            process::exit(2);
        }
        other => {
            eprintln!(
                "loi: unknown 'bind' subcommand '{other}' (expected 'generate', 'verify' or 'list')"
            );
            process::exit(2);
        }
    }
}

pub(crate) fn bind_generate(targets: &[PathBuf], check: bool) {
    let manifests = match resolve_bind_targets(targets) {
        Ok(manifests) => manifests,
        Err(message) => {
            eprintln!("loi: {message}");
            process::exit(2);
        }
    };
    if manifests.is_empty() {
        eprintln!("loi: no bindings.json found");
        process::exit(2);
    }

    let script = match find_bindgen_script() {
        Ok(script) => script,
        Err(message) => {
            eprintln!("loi: {message}");
            process::exit(2);
        }
    };

    let mut stale = Vec::new();
    for manifest in manifests {
        let loaded = match loi::bindings::load_manifest(&manifest) {
            Ok(loaded) => loaded,
            Err(message) => {
                eprintln!("loi: {message}");
                process::exit(1);
            }
        };
        match generate_one(&loaded, &script, check) {
            Ok(mut outdated) => {
                let name = &loaded.package.package;
                if outdated.is_empty() {
                    if check {
                        eprintln!("loi: {name}: bindings are up to date");
                    } else {
                        eprintln!("loi: {name}: bindings generated");
                    }
                }
                stale.append(&mut outdated);
            }
            Err(message) => {
                eprintln!("loi: {}: {message}", display_path(&manifest));
                process::exit(1);
            }
        }
    }

    if !stale.is_empty() {
        for path in &stale {
            eprintln!("loi: {} is out of date", display_path(path));
        }
        eprintln!("loi: run 'loi bind generate' to regenerate");
        process::exit(1);
    }
}

/// `loi bind verify --strict`: ensure zero C shims exist and all bindings
/// regenerate reproducibly. Exits non-zero on any violation.
pub(crate) fn bind_verify(targets: &[PathBuf]) {
    let mut failures: Vec<String> = Vec::new();

    // Gate 1: zero *_shim.c anywhere in the repo.
    let shims = collect_shim_files(&std::env::current_dir().unwrap_or_default());
    if !shims.is_empty() {
        failures.push(format!(
            "zero-shim violation: {} *_shim.c file(s) still exist",
            shims.len()
        ));
        for shim in &shims {
            failures.push(format!("  {}", shim.display()));
        }
    }

    // Gate 2: every bindings.json regenerates reproducibly.
    let manifests = match resolve_bind_targets(targets) {
        Ok(manifests) => manifests,
        Err(message) => {
            eprintln!("loi: {message}");
            process::exit(2);
        }
    };
    if manifests.is_empty() {
        eprintln!("loi: no bindings.json found");
        return;
    }

    let script = match find_bindgen_script() {
        Ok(script) => script,
        Err(message) => {
            eprintln!("loi: {message}");
            process::exit(2);
        }
    };

    for manifest in manifests {
        let loaded = match loi::bindings::load_manifest(&manifest) {
            Ok(loaded) => loaded,
            Err(message) => {
                eprintln!("loi: {message}");
                process::exit(1);
            }
        };
        match generate_one(&loaded, &script, true) {
            Ok(outdated) => {
                if !outdated.is_empty() {
                    let name = &loaded.package.package;
                    failures.push(format!("{name}: bindings are out of date"));
                }
            }
            Err(message) => {
                failures.push(format!("{}: {message}", display_path(&manifest)));
            }
        }
    }

    if !failures.is_empty() {
        for f in &failures {
            eprintln!("loi bind verify --strict: {f}");
        }
        eprintln!("loi bind verify --strict: FAILED");
        process::exit(1);
    }
    eprintln!("loi bind verify --strict: OK (zero shims, all bindings reproducible)");
}

/// Recursively collect all `*_shim.c` files under `root`.
pub(crate) fn collect_shim_files(root: &Path) -> Vec<PathBuf> {
    let mut shims = Vec::new();
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                shims.extend(collect_shim_files(&path));
            } else if let Some(name) = path.file_name() {
                if name.to_string_lossy().ends_with("_shim.c") {
                    shims.push(path);
                }
            }
        }
    }
    shims
}

pub(crate) fn bind_list(targets: &[PathBuf]) {
    let manifests = match resolve_bind_targets(targets) {
        Ok(manifests) => manifests,
        Err(message) => {
            eprintln!("loi: {message}");
            process::exit(2);
        }
    };
    if manifests.is_empty() {
        eprintln!("loi: no bindings.json found");
        return;
    }
    for manifest in manifests {
        let loaded = match loi::bindings::load_manifest(&manifest) {
            Ok(loaded) => loaded,
            Err(message) => {
                eprintln!("loi: {message}");
                process::exit(1);
            }
        };
        let file = loaded.file.merged_for_target(&loi::bindings::target_key());
        let mut link = Vec::new();
        if let Some(kind) = file.link.kind {
            link.push(format!("{kind:?}").to_lowercase());
        }
        link.extend(file.link.libs.iter().map(|lib| format!("-l{lib}")));
        link.extend(file.link.archives.iter().cloned());
        link.extend(file.link.link_flags.iter().cloned());
        println!(
            "{}\t{}\t{}",
            loaded.package.package,
            display_path(&manifest),
            link.join(" ")
        );
    }
}
/// Packages named on the command line, or every package under the cwd.
pub(crate) fn resolve_bind_targets(targets: &[PathBuf]) -> Result<Vec<PathBuf>, String> {
    let cwd = env::current_dir().map_err(|error| error.to_string())?;
    let mut manifests = Vec::new();
    if targets.is_empty() {
        collect_bind_manifests(&cwd, &mut manifests)?;
    } else {
        for target in targets {
            let path = if target.is_absolute() {
                target.clone()
            } else {
                cwd.join(target)
            };
            if path.is_file() {
                if path.file_name().is_some_and(|name| name == "bindings.json") {
                    manifests.push(path);
                } else {
                    manifests.push(
                        path.parent()
                            .map(|parent| parent.join("bindings.json"))
                            .unwrap_or_else(|| PathBuf::from("bindings.json")),
                    );
                }
                continue;
            }
            if path.is_dir() {
                let manifest = path.join("bindings.json");
                if manifest.is_file() {
                    manifests.push(manifest);
                } else {
                    collect_bind_manifests(&path, &mut manifests)?;
                }
                continue;
            }
            // A bare package name: `loi bind generate raylib` finds the
            // vendored package without needing the full path.
            let vendored = cwd.join("vendor").join(target).join("bindings.json");
            if vendored.is_file() {
                manifests.push(vendored);
                continue;
            }
            return Err(format!(
                "'{}' is not a package (expected a directory, a .loi file or vendor/<name>)",
                target.display()
            ));
        }
    }
    manifests.sort();
    manifests.dedup_by(|a, b| canonical_key(a) == canonical_key(b));
    for manifest in &manifests {
        if !manifest.is_file() {
            return Err(format!("{}: not found", display_path(manifest)));
        }
    }
    Ok(manifests)
}

pub(crate) fn collect_bind_manifests(
    root: &Path,
    manifests: &mut Vec<PathBuf>,
) -> Result<(), String> {
    let entries = match fs::read_dir(root) {
        Ok(entries) => entries,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(error) => return Err(format!("{}: {error}", root.display())),
    };
    for entry in entries {
        let entry = entry.map_err(|error| format!("{}: {error}", root.display()))?;
        let path = entry.path();
        let Ok(file_type) = entry.file_type() else {
            continue;
        };
        if file_type.is_dir() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if matches!(
                name.as_ref(),
                "target" | ".git" | ".loi-cache" | "node_modules"
            ) {
                continue;
            }
            collect_bind_manifests(&path, manifests)?;
        } else if file_type.is_file() && entry.file_name().to_string_lossy() == "bindings.json" {
            manifests.push(path);
        }
    }
    Ok(())
}

pub(crate) fn find_bindgen_script() -> Result<PathBuf, String> {
    let mut candidates = Vec::new();
    if let Ok(value) = env::var("LOI_BINDGEN") {
        candidates.push(PathBuf::from(value));
    }
    if let Ok(cwd) = env::current_dir() {
        candidates.push(cwd.join("tools/bindgen/bindgen.py"));
    }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/bindgen/bindgen.py"));
    if let Ok(exe) = env::current_exe()
        && let Some(dir) = exe.parent()
    {
        candidates.push(dir.join("../tools/bindgen/bindgen.py"));
        candidates.push(dir.join("tools/bindgen/bindgen.py"));
    }
    for candidate in candidates {
        if candidate.is_file() {
            return Ok(candidate);
        }
    }
    Err("bindgen script not found; set LOI_BINDGEN to tools/bindgen/bindgen.py".to_string())
}

/// Real output paths of a package plus the sibling paths `--check` writes.
pub(crate) struct BindgenPaths {
    output: PathBuf,
    skipped: Option<PathBuf>,
    layout_check: Option<PathBuf>,
    symbol_check: Option<PathBuf>,
}

pub(crate) fn bindgen_paths(
    loaded: &loi::bindings::LoadedBindings,
    check: bool,
) -> (BindgenPaths, BindgenPaths) {
    let directory = &loaded.package.directory;
    let file = loaded.file.merged_for_target(&loi::bindings::target_key());
    let output_name = file
        .generated
        .loi
        .clone()
        .unwrap_or_else(|| format!("{}.loi", loaded.package.package));
    let output = package_path(directory, &output_name);
    let skipped = file
        .generated
        .skipped
        .as_deref()
        .map(|name| package_path(directory, name));
    let layout_check = file
        .generated
        .layout_check
        .as_deref()
        .map(|name| package_path(directory, name));
    let symbol_check = file
        .generated
        .symbol_check
        .as_deref()
        .map(|name| package_path(directory, name));
    let committed = BindgenPaths {
        output,
        skipped,
        layout_check,
        symbol_check,
    };

    // `--check` writes siblings of the real files. They share the package
    // directory, so --reproducible labels stay identical, and the comparison
    // covers the exact committed bytes.
    if !check {
        let target = BindgenPaths {
            output: committed.output.clone(),
            skipped: committed.skipped.clone(),
            layout_check: committed.layout_check.clone(),
            symbol_check: committed.symbol_check.clone(),
        };
        return (committed, target);
    }
    let target = BindgenPaths {
        output: check_sibling(&committed.output),
        skipped: committed.skipped.as_deref().map(check_sibling),
        layout_check: committed.layout_check.as_deref().map(check_sibling),
        symbol_check: committed.symbol_check.as_deref().map(check_sibling),
    };
    (committed, target)
}

pub(crate) fn bindgen_command(
    python: &str,
    script: &Path,
    manifest: &Path,
    target: &BindgenPaths,
) -> Command {
    let mut command = Command::new(python);
    command.arg(script);
    command.arg("--bindings").arg(manifest);
    command.arg("--output").arg(&target.output);
    if let Some(skipped) = &target.skipped {
        command.arg("--skipped").arg(skipped);
    }
    if let Some(layout_check) = &target.layout_check {
        command.arg("--layout-check").arg(layout_check);
    }
    if let Some(symbol_check) = &target.symbol_check {
        command.arg("--symbol-check").arg(symbol_check);
    }
    command.arg("--reproducible");
    command
}

pub(crate) fn generate_one(
    loaded: &loi::bindings::LoadedBindings,
    script: &Path,
    check: bool,
) -> Result<Vec<PathBuf>, String> {
    let (committed, target) = bindgen_paths(loaded, check);

    let python = env::var("PYTHON").unwrap_or_else(|_| "python3".to_string());
    let mut command = bindgen_command(&python, script, &loaded.package.manifest, &target);

    let run = command.output().map_err(|error| {
        format!("could not run '{python}': {error}; install Python 3 for bindgen")
    })?;
    if !run.status.success() {
        let stderr = String::from_utf8_lossy(&run.stderr);
        if check {
            remove_if_exists(&target.output);
            if let Some(skipped) = &target.skipped {
                remove_if_exists(skipped);
            }
            if let Some(layout_check) = &target.layout_check {
                remove_if_exists(layout_check);
            }
            if let Some(symbol_check) = &target.symbol_check {
                remove_if_exists(symbol_check);
            }
        }
        return Err(format!("bindgen failed\n{}", stderr.trim_end_matches('\n')));
    }

    if !check {
        let stderr = String::from_utf8_lossy(&run.stderr);
        if !stderr.trim().is_empty() {
            eprint!("{stderr}");
        }
        return Ok(Vec::new());
    }

    let mut stale = Vec::new();
    if file_differs(&committed.output, &target.output) {
        stale.push(committed.output.clone());
    }
    if let (Some(committed_path), Some(fresh)) = (&committed.skipped, &target.skipped)
        && file_differs(committed_path, fresh)
    {
        stale.push(committed_path.clone());
    }
    if let (Some(committed_path), Some(fresh)) = (&committed.layout_check, &target.layout_check)
        && file_differs(committed_path, fresh)
    {
        stale.push(committed_path.clone());
    }
    if let (Some(committed_path), Some(fresh)) = (&committed.symbol_check, &target.symbol_check)
        && file_differs(committed_path, fresh)
    {
        stale.push(committed_path.clone());
    }
    remove_if_exists(&target.output);
    if let Some(skipped) = &target.skipped {
        remove_if_exists(skipped);
    }
    Ok(stale)
}

pub(crate) fn file_differs(committed: &Path, fresh: &Path) -> bool {
    match (fs::read(committed), fs::read(fresh)) {
        (Ok(committed), Ok(fresh)) => committed != fresh,
        (Err(error), _) if error.kind() == std::io::ErrorKind::NotFound => true,
        (Err(_), _) => true,
        (_, Err(error)) if error.kind() == std::io::ErrorKind::NotFound => true,
        (_, Err(_)) => true,
    }
}

pub(crate) fn check_sibling(path: &Path) -> PathBuf {
    let name = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_else(|| "bindgen-output".to_string());
    path.with_file_name(format!(
        ".{name}.bind-check-{}-{}",
        process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|duration| duration.as_nanos())
            .unwrap_or(0)
    ))
}

pub(crate) fn remove_if_exists(path: &Path) {
    let _ = fs::remove_file(path);
}

pub(crate) fn package_path(directory: &Path, value: &str) -> PathBuf {
    let path = Path::new(value);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        directory.join(path)
    }
}

pub(crate) fn display_path(path: &Path) -> String {
    match env::current_dir() {
        Ok(cwd) => path
            .strip_prefix(&cwd)
            .unwrap_or(path)
            .display()
            .to_string(),
        Err(_) => path.display().to_string(),
    }
}
