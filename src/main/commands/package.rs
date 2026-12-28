//! `loi add`, `remove`, `update`, `fetch` and `tree`.

use super::*;

/// `loi add <package>`: add a dependency to the project's loi.zon and update the lockfile.
pub(crate) fn run_add(options: &Options) {
    if options.paths.is_empty() {
        eprintln!("loi: 'add' requires a package name or URL");
        eprintln!(
            "Usage: loi add <name> [--path PATH] [--git URL] [--branch BRANCH] [--tag TAG] [--rev REV] [--subdir SUBDIR] [--build]"
        );
        process::exit(2);
    }

    let name = options.paths[0].to_string_lossy().to_string();

    // Build the dependency spec from parsed options
    let spec = if options.add_path.is_some() || options.add_git.is_some() {
        loi::package::manifest::DependencySpec::Detailed(
            loi::package::manifest::DetailedDependency {
                path: options.add_path.clone(),
                git: options.add_git.clone(),
                branch: options.add_branch.clone(),
                tag: options.add_tag.clone(),
                rev: options.add_rev.clone(),
                subdir: options.add_subdir.clone(),
                version: None,
                url: None,
                integrity: None,
                package: None,
                optional: false,
                features: Vec::new(),
                default_features: true,
                build: options.add_build,
                target: None,
            },
        )
    } else {
        loi::package::manifest::DependencySpec::Version("*".to_string())
    };

    let project_root = env::current_dir().expect("cwd should exist");
    let mut pkg_manager = match loi::package::PackageManager::new(&project_root) {
        Ok(pm) => pm,
        Err(e) => {
            eprintln!("loi: {e}");
            process::exit(1);
        }
    };

    let mut manifest = match pkg_manager.load_manifest() {
        Ok(m) => m,
        Err(e) => {
            eprintln!("loi: {e}");
            process::exit(1);
        }
    };

    if manifest.dependencies.contains_key(&name) {
        eprintln!("loi: dependency '{name}' already exists");
        process::exit(1);
    }

    if let Err(e) = manifest.add_dependency(&name, spec) {
        eprintln!("loi: {e}");
        process::exit(1);
    }

    if let Err(e) = pkg_manager.save_manifest(&manifest) {
        eprintln!("loi: {e}");
        process::exit(1);
    }

    let mut lockfile = match pkg_manager.load_lockfile() {
        Ok(l) => l,
        Err(_) => loi::package::Lockfile::new(&manifest.name, &manifest.version),
    };

    match pkg_manager.fetch(&manifest, &mut lockfile) {
        Ok(_) => {}
        Err(error) => {
            // Do not leave a manifest entry pointing at a source that cannot be
            // resolved: restore the previous manifest and report the failure.
            let _ = manifest.remove_dependency(&name);
            let _ = pkg_manager.save_manifest(&manifest);
            eprintln!("loi: {error}");
            process::exit(1);
        }
    }

    if let Err(e) = pkg_manager.save_lockfile(&lockfile) {
        eprintln!("loi: {e}");
        process::exit(1);
    }

    println!("loi: added dependency '{name}' to loi.zon");
    println!("loi: run 'loi make' to build");
}

/// Open the package manager for the current project, failing with a clear
/// message when no manifest exists.
pub(crate) fn current_package_manager() -> (PathBuf, loi::package::PackageManager) {
    let root = env::current_dir().expect("cwd should exist");
    if !root.join("loi.zon").is_file() {
        eprintln!("loi: no loi.zon in the current directory (run 'loi init NAME')");
        process::exit(2);
    }
    let manager = match loi::package::PackageManager::new(&root) {
        Ok(manager) => manager,
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    };
    (root, manager)
}

pub(crate) fn load_project_manifest(
    manager: &loi::package::PackageManager,
) -> loi::package::Manifest {
    match manager.load_manifest() {
        Ok(manifest) => manifest,
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    }
}

pub(crate) fn save_project_manifest(
    manager: &loi::package::PackageManager,
    manifest: &loi::package::Manifest,
) {
    if let Err(error) = manager.save_manifest(manifest) {
        eprintln!("loi: {error}");
        process::exit(1);
    }
}

/// `loi fetch`: resolve every dependency and write `loi.lock` without building.
pub(crate) fn run_fetch(_options: &Options) {
    let (_root, mut manager) = current_package_manager();
    let manifest = load_project_manifest(&manager);
    let mut lockfile = match manager.load_lockfile() {
        Ok(lockfile) => lockfile,
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    };
    match manager.fetch(&manifest, &mut lockfile) {
        Ok(resolved) => {
            println!("loi: fetched {} package(s)", resolved.len());
        }
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    }
}

/// `loi update [PKG...]`: discard locked versions for the selected packages and
/// resolve them again. With no names, every dependency is refreshed.
pub(crate) fn run_update(options: &Options) {
    let (_root, mut manager) = current_package_manager();
    let manifest = load_project_manifest(&manager);
    let mut lockfile = match manager.load_lockfile() {
        Ok(lockfile) => lockfile,
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    };

    if options.paths.is_empty() {
        lockfile.packages.clear();
    } else {
        for path in &options.paths {
            let name = path.to_string_lossy().to_string();
            let declared = manifest.dependencies.contains_key(&name)
                || manifest.dev_dependencies.contains_key(&name)
                || manifest.build_dependencies.contains_key(&name)
                || lockfile.packages.contains_key(&name);
            if !declared {
                eprintln!("loi: dependency '{name}' is not declared in loi.zon or loi.lock");
                process::exit(1);
            }
            lockfile.remove(&name);
        }
    }

    match manager.fetch(&manifest, &mut lockfile) {
        Ok(resolved) => println!("loi: updated {} package(s)", resolved.len()),
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    }
}

/// `loi remove <name>`: drop a dependency from the manifest, the lockfile and
/// the local install cache.
pub(crate) fn run_remove(options: &Options) {
    let name = options.paths[0].to_string_lossy().to_string();
    let (_root, mut manager) = current_package_manager();
    let mut manifest = load_project_manifest(&manager);

    let removed = manifest.dependencies.remove(&name).is_some()
        || manifest.dev_dependencies.remove(&name).is_some()
        || manifest.build_dependencies.remove(&name).is_some();
    if !removed {
        eprintln!("loi: dependency '{name}' is not declared in loi.zon");
        process::exit(1);
    }
    save_project_manifest(&manager, &manifest);

    let mut lockfile = manager
        .load_lockfile()
        .unwrap_or_else(|_| loi::package::Lockfile::new(&manifest.name, &manifest.version));
    let removed_entry = lockfile.packages.remove(&name);
    if let Some(locked) = &removed_entry {
        manager.cache.remove(&locked.name, &locked.version);
    }
    if let Err(error) = manager.save_lockfile(&lockfile) {
        eprintln!("loi: {error}");
        process::exit(1);
    }

    // Re-resolve so dependencies that were only reachable through the removed
    // package disappear from the lockfile as well.
    match manager.fetch(&manifest, &mut lockfile) {
        Ok(_) => {}
        Err(error) => {
            eprintln!("loi: removed '{name}' from loi.zon but could not refresh loi.lock: {error}");
            process::exit(1);
        }
    }
    println!("loi: removed dependency '{name}'");
}

/// `loi tree`: print the locked dependency graph.
pub(crate) fn run_tree(_options: &Options) {
    let (_root, manager) = current_package_manager();
    let manifest = load_project_manifest(&manager);
    let lockfile = manager
        .load_lockfile()
        .unwrap_or_else(|_| loi::package::Lockfile::new(&manifest.name, &manifest.version));

    println!("{} {}", manifest.name, manifest.version);
    let roots = match loi::package::PackageGraph::from_manifest(&manifest) {
        Ok(graph) => graph.root_dependencies(),
        Err(error) => {
            eprintln!("loi: {error}");
            process::exit(1);
        }
    };
    let mut visited = std::collections::HashSet::new();
    for (index, name) in roots.iter().enumerate() {
        let last = index + 1 == roots.len();
        print_package_tree(name, &lockfile, "", last, &mut visited);
    }
}

pub(crate) fn print_package_tree(
    name: &str,
    lockfile: &loi::package::Lockfile,
    prefix: &str,
    last: bool,
    visited: &mut std::collections::HashSet<String>,
) {
    let connector = if last { "└── " } else { "├── " };
    match lockfile.packages.get(name) {
        Some(package) => {
            let repeated = !visited.insert(name.to_string());
            println!("{prefix}{connector}{name} {}", package.version);
            if repeated {
                return;
            }
            let children = package.dependencies.iter().cloned().collect::<Vec<_>>();
            let child_prefix = format!("{prefix}{}", if last { "    " } else { "│   " });
            for (index, child) in children.iter().enumerate() {
                let child_last = index + 1 == children.len();
                print_package_tree(child, lockfile, &child_prefix, child_last, visited);
            }
        }
        None => println!("{prefix}{connector}{name} (not fetched)"),
    }
}
