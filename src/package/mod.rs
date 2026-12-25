//! Loi Package Manager — core infrastructure.
//!
//! This module provides the package management subsystem for Loi, handling
//! dependency resolution, lockfile management, Git sources, and local packages.
//! It integrates with the existing module resolver and build graph without
//! replacing them.

pub mod cache;
pub mod error;
pub mod graph;
pub mod lock;
pub mod manifest;
pub mod resolver;
pub mod source;

pub use cache::PackageCache;
pub use error::{PackageError, PackageResult};
pub use graph::PackageGraph;
pub use lock::Lockfile;
pub use manifest::Manifest;
pub use resolver::{ResolvedPackage, resolve};

use std::collections::HashMap;
use std::path::{Path, PathBuf};

/// A fully resolved package ready for the build system.
#[derive(Debug, Clone)]
pub struct ResolvedDependency {
    pub name: String,
    pub package: ResolvedPackage,
    pub dependencies: Vec<String>,
}

/// The package manager context, holding caches and configuration.
#[derive(Debug)]
pub struct PackageManager {
    pub cache: cache::PackageCache,
    root: PathBuf,
    lockfile_path: PathBuf,
    manifest_path: PathBuf,
}

impl PackageManager {
    /// Create a new package manager for the project at `root`.
    pub fn new(root: &Path) -> PackageResult<Self> {
        let manifest_path = root.join("loi.zon");
        let lockfile_path = root.join("loi.lock");
        let cache_dir = root.join(".loi").join("packages");

        let cache = cache::PackageCache::new(&cache_dir)?;

        Ok(Self {
            cache,
            root: root.to_path_buf(),
            lockfile_path,
            manifest_path,
        })
    }

    /// The project root containing `loi.zon` and `loi.lock`.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Load or create the manifest.
    pub fn load_manifest(&self) -> PackageResult<Manifest> {
        if self.manifest_path.exists() {
            Manifest::read(&self.manifest_path)
        } else {
            Ok(Manifest::default())
        }
    }

    /// Save the manifest.
    pub fn save_manifest(&self, manifest: &Manifest) -> PackageResult<()> {
        manifest.write(&self.manifest_path)
    }

    /// Load or create the lockfile.
    pub fn load_lockfile(&self) -> PackageResult<Lockfile> {
        if self.lockfile_path.exists() {
            Lockfile::read(&self.lockfile_path)
        } else {
            let manifest = self.load_manifest()?;
            Ok(Lockfile::new(&manifest.name, &manifest.version))
        }
    }

    /// Save the lockfile atomically.
    pub fn save_lockfile(&self, lockfile: &Lockfile) -> PackageResult<()> {
        lockfile.write(&self.lockfile_path)
    }

    /// Fetch all dependencies, updating the lockfile.
    pub fn fetch(
        &mut self,
        manifest: &Manifest,
        lockfile: &mut Lockfile,
    ) -> PackageResult<HashMap<String, ResolvedPackage>> {
        // Resolve the dependency graph
        let mut graph = PackageGraph::from_manifest(manifest)?;
        let resolved = resolve(&mut graph, &mut self.cache, lockfile, &self.root)?;

        // Update lockfile with resolved versions
        lockfile.version = lockfile.version.max(1);
        lockfile.root = manifest.name.clone();
        lockfile.root_version = manifest.version.clone();
        for (name, package) in &resolved {
            lockfile.add_package(name, package);
        }

        self.save_lockfile(lockfile)?;

        Ok(resolved)
    }

    /// Get the library roots for the resolved dependencies.
    ///
    /// A package may expose modules at its root (`<name>.loi` or `<name>/`),
    /// under `src/`, or under `lib/`. All existing layouts are offered to the
    /// import resolver; the resolver still decides which one actually contains
    /// the requested package.
    pub fn library_roots(&self, resolved: &HashMap<String, ResolvedPackage>) -> Vec<PathBuf> {
        let mut roots = Vec::new();
        let mut push = |path: PathBuf| {
            if path.is_dir() && !roots.contains(&path) {
                roots.push(path);
            }
        };
        for package in resolved.values() {
            let base = &package.install_path;
            push(base.clone());
            push(base.join("src"));
            push(base.join("lib"));
        }
        roots
    }

    /// Get the build configuration contributions from dependencies.
    /// These will be merged into BuildTarget configurations.
    pub fn build_config(&self, resolved: &HashMap<String, ResolvedPackage>) -> PackageBuildConfig {
        let mut config = PackageBuildConfig::default();
        for package in resolved.values() {
            config.merge(package);
        }
        config
    }

    /// Add a new dependency to the manifest.
    pub fn add_dependency(
        &self,
        manifest: &mut Manifest,
        name: &str,
        spec: crate::package::manifest::DependencySpec,
    ) -> PackageResult<()> {
        manifest.add_dependency(name, spec)
    }

    /// Remove a dependency from the manifest.
    pub fn remove_dependency(&self, manifest: &mut Manifest, name: &str) -> PackageResult<()> {
        manifest.remove_dependency(name)
    }

    /// Update dependencies to their latest allowed versions.
    pub fn update(
        &mut self,
        manifest: &Manifest,
        lockfile: &mut Lockfile,
    ) -> PackageResult<HashMap<String, ResolvedPackage>> {
        // Re-resolve all dependencies, ignoring lockfile versions for non-pinned deps
        let mut graph = PackageGraph::from_manifest(manifest)?;
        let resolved = resolve(&mut graph, &mut self.cache, lockfile, &self.root)?;

        lockfile.version = lockfile.version.max(1);
        lockfile.root = manifest.name.clone();
        lockfile.root_version = manifest.version.clone();
        for (name, package) in &resolved {
            lockfile.add_package(name, package);
        }

        self.save_lockfile(lockfile)?;

        Ok(resolved)
    }

    /// Get the dependency tree for display.
    pub fn tree(&self, manifest: &Manifest, lockfile: &Lockfile) -> String {
        let graph = PackageGraph::from_manifest(manifest).ok();
        format_tree(&graph, lockfile, "", true)
    }
}

/// Build configuration contributions from a package.
#[derive(Debug, Default, Clone)]
pub struct PackageBuildConfig {
    pub include_dirs: Vec<PathBuf>,
    pub defines: Vec<(String, String)>,
    pub libs: Vec<String>,
    pub lib_dirs: Vec<PathBuf>,
    pub archives: Vec<PathBuf>,
    pub cc_flags: Vec<String>,
    pub link_flags: Vec<String>,
}

impl PackageBuildConfig {
    pub fn merge(&mut self, other: &ResolvedPackage) {
        self.include_dirs.extend(other.include_dirs.iter().cloned());
        self.defines.extend(other.defines.iter().cloned());
        self.libs.extend(other.libs.iter().cloned());
        self.lib_dirs.extend(other.lib_dirs.iter().cloned());
        self.archives.extend(other.archives.iter().cloned());
        self.cc_flags.extend(other.cc_flags.iter().cloned());
        self.link_flags.extend(other.link_flags.iter().cloned());
    }
}

fn format_tree(
    graph: &Option<PackageGraph>,
    lockfile: &Lockfile,
    prefix: &str,
    _is_last: bool,
) -> String {
    let mut result = String::new();

    if let Some(graph) = graph {
        let roots = graph.root_dependencies();
        for (i, dep) in roots.iter().enumerate() {
            let is_last_dep = i == roots.len() - 1;
            format_tree_node(dep, lockfile, prefix, is_last_dep, &mut result);
        }
    }

    result
}

fn format_tree_node(
    name: &str,
    lockfile: &Lockfile,
    prefix: &str,
    last: bool,
    result: &mut String,
) {
    let connector = if last { "└── " } else { "├── " };
    match lockfile.packages.get(name) {
        Some(package) => {
            result.push_str(&format!(
                "{prefix}{connector}{name} ({})\n",
                package.version
            ));
            let child_prefix = format!("{prefix}{}", if last { "    " } else { "│   " });
            let children = package.dependencies.iter().cloned().collect::<Vec<_>>();
            for (index, child) in children.iter().enumerate() {
                format_tree_node(
                    child,
                    lockfile,
                    &child_prefix,
                    index + 1 == children.len(),
                    result,
                );
            }
        }
        None => {
            result.push_str(&format!("{prefix}{connector} {name} (not resolved)\n"));
        }
    }
}
