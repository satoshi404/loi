//! Library directories, features and package roots for a build.

use super::*;

/// Locate the toolchain standard-library root. `LOI_TOOLCHAIN_STDLIB` wins;
/// `LOI_TOOLCHAIN_LIB` is kept as a compatibility alias. Otherwise look beside
/// the running compiler and finally at the compile-time manifest directory,
/// which keeps `cargo test` and local builds working.
/// Explicit library roots followed by the compiler installation's `stdlib/`.
///
/// The toolchain root is a fallback, never a replacement: the resolver checks
/// the importing file's ancestors first, then the roots in this list, so a
/// project-local `stdlib/` and `--stdlib-dir` always win. Environment aliases
/// are honored for editors and CI, followed by the standard library shipped
/// beside the running compiler (or the checkout used for `cargo test`).
pub(crate) fn with_toolchain_lib_dirs(lib_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut roots = lib_dirs.to_vec();
    let mut push = |candidate: PathBuf| {
        if candidate.is_dir() && !roots.contains(&candidate) {
            roots.push(candidate);
        }
    };
    for key in [
        "LOI_STDLIB_DIR",
        "LOI_LIB_DIR",
        "LOI_TOOLCHAIN_STDLIB",
        "LOI_TOOLCHAIN_LIB",
    ] {
        if let Ok(dir) = env::var(key)
            && !dir.is_empty()
        {
            push(PathBuf::from(dir));
        }
    }
    if let Ok(exe) = env::current_exe() {
        for ancestor in exe.ancestors() {
            let candidate = ancestor.join("stdlib");
            if candidate.join("std.loi").is_file() || candidate.join("build.loi").is_file() {
                push(candidate);
            }
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    if manifest.join("std.loi").is_file() {
        push(manifest);
    }
    roots
}

pub(crate) fn toolchain_lib_dir() -> Option<PathBuf> {
    for key in ["LOI_TOOLCHAIN_STDLIB", "LOI_TOOLCHAIN_LIB"] {
        if let Some(value) = env::var_os(key) {
            let path = PathBuf::from(value);
            if path.is_dir() {
                return Some(path);
            }
        }
    }
    let exe = env::current_exe().ok()?;
    for ancestor in exe.ancestors() {
        let candidate = ancestor.join("stdlib");
        if candidate.join("build.loi").is_file() {
            return Some(candidate);
        }
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    manifest.join("build.loi").is_file().then_some(manifest)
}

/// Compile `build.loi` with this compiler, then execute it with the variables
/// the Loi runner needs. Build semantics live in `stdlib/build.loi`; this driver
/// only locates files, forwards environment variables and relays exit codes.
/// Feature names for `@cfg(feature = "...")` in this process.
///
/// Defaults come from `features = ["..."]` in the project manifest (`loi.zon`
/// or `loi.toml`). `--no-default-features` drops them. `--feature` names are
/// added, and so are the names in `LOI_FEATURES`, which `loi make` sets for the
/// child builds that `build.loi` starts.
pub(crate) fn resolve_features(options: &Options, no_default: bool) -> Vec<String> {
    let mut features = Vec::new();
    if !no_default {
        features.extend(project_default_features());
    }
    features.extend(options.features.iter().cloned());
    if let Ok(value) = env::var("LOI_FEATURES") {
        for part in value.split(',') {
            let part = part.trim();
            if !part.is_empty() {
                features.push(part.to_string());
            }
        }
    }
    features.sort();
    features.dedup();
    features
}

pub(crate) fn env_flag(name: &str) -> bool {
    match env::var(name) {
        Ok(value) => !value.is_empty() && value != "0",
        Err(_) => false,
    }
}

/// Read the project default features from the manifest in the working
/// directory. A missing or invalid manifest contributes nothing.
pub(crate) fn project_default_features() -> Vec<String> {
    for name in ["loi.zon", "loi.toml"] {
        let path = Path::new(name);
        if !path.is_file() {
            continue;
        }
        match loi::package::Manifest::read(path) {
            Ok(manifest) => return manifest.features,
            Err(_) => return Vec::new(),
        }
    }
    Vec::new()
}
/// Augment lib_dirs with package manager library roots and return build config.
pub(crate) fn augment_lib_dirs_with_packages(
    lib_dirs: &[PathBuf],
    primary_path: &Path,
) -> (Vec<PathBuf>, loi::package::PackageBuildConfig) {
    let mut dirs = lib_dirs.to_vec();
    let project_root = find_project_root(primary_path);

    // A project without a manifest has no package dependencies. Treating the
    // default manifest as real would create a lockfile beside unrelated source.
    if !project_root.join("loi.zon").is_file() {
        return (dirs, loi::package::PackageBuildConfig::default());
    }

    let fail = |error: loi::package::PackageError| -> ! {
        eprintln!("loi: package resolution failed: {error}");
        process::exit(1);
    };

    let mut pkg_manager = match loi::package::PackageManager::new(&project_root) {
        Ok(pm) => pm,
        Err(error) => fail(error),
    };
    let manifest = match pkg_manager.load_manifest() {
        Ok(m) => m,
        Err(error) => fail(error),
    };
    let mut lockfile = match pkg_manager.load_lockfile() {
        Ok(l) => l,
        Err(error) => {
            eprintln!(
                "loi: ignoring unreadable {} and resolving again: {error}",
                project_root.join("loi.lock").display()
            );
            Lockfile::new(&manifest.name, &manifest.version)
        }
    };

    let mut graph = match PackageGraph::from_manifest(&manifest) {
        Ok(g) => g,
        Err(error) => fail(error),
    };
    let resolved = match resolve(
        &mut graph,
        &mut pkg_manager.cache,
        &mut lockfile,
        &project_root,
    ) {
        Ok(r) => r,
        Err(error) => fail(error),
    };
    lockfile.root = manifest.name.clone();
    lockfile.root_version = manifest.version.clone();
    if let Err(error) = pkg_manager.save_lockfile(&lockfile) {
        eprintln!("loi: could not update loi.lock: {error}");
    }

    let build_config = pkg_manager.build_config(&resolved);
    refresh_package_mod_links(&project_root, &resolved);
    for root in pkg_manager.library_roots(&resolved) {
        if root.is_dir() && !dirs.contains(&root) {
            dirs.push(root);
        }
    }
    (dirs, build_config)
}

/// Keep `.loi/packages/mods/<name>` pointing at each resolved package root.
///
/// `build::package::git` selects a package by name and needs a stable path.
/// The resolver's install paths include versions and hashes, so a small
/// per-project link directory is the stable name the Loi API documents.
pub(crate) fn refresh_package_mod_links(
    project_root: &Path,
    resolved: &std::collections::HashMap<String, loi::package::ResolvedPackage>,
) {
    let mods = project_root.join(".loi").join("packages").join("mods");
    if fs::create_dir_all(&mods).is_err() {
        return;
    }

    if let Ok(entries) = fs::read_dir(&mods) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let name = name.to_string_lossy();
            if !resolved.contains_key(name.as_ref()) {
                let path = entry.path();
                if fs::remove_file(&path).is_err() {
                    let _ = fs::remove_dir_all(&path);
                }
            }
        }
    }

    for (name, package) in resolved {
        let link = mods.join(name);
        let target = &package.install_path;
        let same = fs::read_link(&link)
            .ok()
            .and_then(|existing| {
                let existing = fs::canonicalize(existing).ok()?;
                let target = fs::canonicalize(target).ok()?;
                Some(existing == target)
            })
            .unwrap_or(false);
        if same {
            continue;
        }
        if fs::symlink_metadata(&link).is_ok() {
            if fs::remove_file(&link).is_err() {
                let _ = fs::remove_dir_all(&link);
            }
        }
        #[cfg(unix)]
        {
            let _ = std::os::unix::fs::symlink(target, &link);
        }
        #[cfg(windows)]
        {
            let _ = std::os::windows::fs::symlink_dir(target, &link);
        }
    }
}

/// Find the project root by looking for loi.zon or .git directory.
pub(crate) fn find_project_root(path: &Path) -> PathBuf {
    let mut dir = path.parent().unwrap_or_else(|| Path::new("."));
    loop {
        if dir.join("loi.zon").is_file() || dir.join(".git").is_dir() {
            return dir.to_path_buf();
        }
        let Some(parent) = dir.parent() else {
            break;
        };
        if parent == dir {
            break;
        }
        dir = parent;
    }
    Path::new(".").to_path_buf()
}
