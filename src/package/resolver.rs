//! Dependency resolution.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use semver::{Version, VersionReq};

use crate::package::cache::PackageCache;
use crate::package::error::{PackageError, PackageResult as Result};
use crate::package::graph::PackageGraph;
use crate::package::lock::{LockedPackage, Lockfile};
use crate::package::manifest::{DependencySpec, DetailedDependency, Manifest};
use crate::package::source::{SourceKind, source_from_spec};

/// A fully resolved package.
#[derive(Debug, Clone)]
pub struct ResolvedPackage {
    pub name: String,
    pub version: String,
    pub source_kind: SourceKind,
    pub url: Option<String>,
    pub rev: Option<String>,
    pub branch: Option<String>,
    pub tag: Option<String>,
    pub subdir: Option<String>,
    pub integrity: Option<String>,
    pub local_path: PathBuf,
    pub install_path: PathBuf,
    pub dependencies: HashMap<String, DependencySpec>,
    pub dev: bool,
    pub build: bool,
    pub description: String,
    pub license: String,
    pub repository: String,
    pub homepage: String,
    pub include_dirs: Vec<PathBuf>,
    pub defines: Vec<(String, String)>,
    pub libs: Vec<String>,
    pub lib_dirs: Vec<PathBuf>,
    pub archives: Vec<PathBuf>,
    pub cc_flags: Vec<String>,
    pub link_flags: Vec<String>,
}

/// Resolve all dependencies in the graph.
///
/// Resolution walks the manifest graph and mutates it with the dependencies
/// discovered inside each package manifest. Transitive specs therefore become
/// visible to the resolver, the tree command and cycle detection without a
/// second dependency graph.
///
/// `root_dir` is the directory containing the declaring project's `loi.zon`.
/// Relative path dependencies are resolved against the package that declares
/// them, never against the shell's working directory.
pub fn resolve(
    graph: &mut PackageGraph,
    cache: &mut PackageCache,
    lockfile: &mut Lockfile,
    root_dir: &Path,
) -> Result<HashMap<String, ResolvedPackage>> {
    let mut resolved = HashMap::new();
    let mut visiting: Vec<String> = Vec::new();
    let mut visited = HashSet::new();

    let roots = graph.root_dependencies();
    for root in roots {
        let spec = graph
            .get_spec(&root)
            .cloned()
            .ok_or_else(|| PackageError::DependencyNotFound { name: root.clone() })?;
        resolve_package(
            &root,
            &spec,
            root_dir,
            graph,
            cache,
            lockfile,
            &mut resolved,
            &mut visiting,
            &mut visited,
        )?;
    }

    // Drop lock entries that are no longer reachable. Removing a dependency
    // from `loi.zon` (or a transitive dependency disappearing from a new
    // package version) must not leave a stale entry behind that the next
    // build would happily resurrect.
    lockfile
        .packages
        .retain(|name, _| resolved.contains_key(name));

    Ok(resolved)
}

#[allow(clippy::too_many_arguments)]
fn resolve_package(
    name: &str,
    spec: &DependencySpec,
    base_dir: &Path,
    graph: &mut PackageGraph,
    cache: &mut PackageCache,
    lockfile: &mut Lockfile,
    resolved: &mut HashMap<String, ResolvedPackage>,
    visiting: &mut Vec<String>,
    visited: &mut HashSet<String>,
) -> Result<()> {
    if visiting.iter().any(|entry| entry == name) {
        let mut cycle = visiting.clone();
        cycle.push(name.to_string());
        return Err(PackageError::CyclicDependency { cycle });
    }
    if let Some(existing) = resolved.get(name) {
        check_spec_against_resolved(name, spec, base_dir, existing)?;
        return Ok(());
    }
    if visited.contains(name) {
        return Ok(());
    }

    visiting.push(name.to_string());
    let result = resolve_one(
        name, spec, base_dir, graph, cache, lockfile, resolved, visiting, visited,
    );
    visiting.pop();
    if result.is_ok() {
        visited.insert(name.to_string());
    }
    result
}

#[allow(clippy::too_many_arguments)]
fn resolve_one(
    name: &str,
    spec: &DependencySpec,
    base_dir: &Path,
    graph: &mut PackageGraph,
    cache: &mut PackageCache,
    lockfile: &mut Lockfile,
    resolved: &mut HashMap<String, ResolvedPackage>,
    visiting: &mut Vec<String>,
    visited: &mut HashSet<String>,
) -> Result<()> {
    // Normalise a relative path dependency against the package that declared
    // it before it reaches a source. The raw spec stays in the graph so the
    // tree keeps showing what the manifest says.
    let local_spec = resolve_spec_paths(spec, base_dir);

    // A complete lockfile entry lets a build reuse the cache without touching
    // the network. Local packages are never copied: their path is the source of
    // truth, so editing a path dependency is observed on the next build.
    if let Some(locked) = lockfile.get(name).cloned()
        && satisfies_spec(&locked.version, &local_spec)?
        && locked_matches_spec(&locked, &local_spec, base_dir)?
    {
        let install_path = match locked.source {
            SourceKind::Local => locked.path.clone().map(PathBuf::from),
            _ => cache.get_installed(name, &locked.version),
        };
        let cache_matches = locked.source == SourceKind::Local
            || locked.integrity.is_none()
            || locked.integrity == cache.get_installed_integrity(name, &locked.version);
        if let Some(install_path) = install_path
            && install_path.is_dir()
            && cache_matches
        {
            let local_path = locked.path.clone().map(PathBuf::from).unwrap_or_default();
            let child_base = if local_path.is_dir() {
                local_path.clone()
            } else {
                install_path.clone()
            };
            // The declared dependencies of the locked package are read from its
            // manifest whenever the source tree is available. This keeps local
            // path packages editable (adding or removing a dependency is seen on
            // the next build) and lets `loi update <transitive>` resolve the
            // requested package without re-fetching every parent.
            let manifest_deps = if child_base.join("loi.zon").is_file() {
                Some(Manifest::read(&child_base.join("loi.zon"))?.dependencies)
            } else {
                None
            };
            let dep_specs: Vec<(String, DependencySpec)> = match manifest_deps {
                Some(deps) => deps.into_iter().collect(),
                None => {
                    let mut specs = Vec::new();
                    for dep_name in &locked.dependencies {
                        let Some(dep_spec) = graph
                            .get_spec(dep_name)
                            .cloned()
                            .or_else(|| lockfile.get(dep_name).map(spec_from_locked))
                        else {
                            // No manifest and no lock entry: resolving this as
                            // a registry package would silently replace the
                            // real source.
                            return Err(PackageError::InvalidLockfile {
                                message: format!(
                                    "lockfile is missing dependency '{}' of '{}'; run 'loi update'",
                                    dep_name, name
                                ),
                            });
                        };
                        specs.push((dep_name.clone(), dep_spec));
                    }
                    specs
                }
            };
            let mut deps = HashMap::new();
            for (dep_name, dep_spec) in dep_specs {
                deps.insert(dep_name.clone(), dep_spec.clone());
                graph.add_transitive_dependency(&dep_name, dep_spec.clone());
                graph.add_edge(name, &dep_name);
                resolve_package(
                    &dep_name,
                    &dep_spec,
                    &child_base,
                    graph,
                    cache,
                    lockfile,
                    resolved,
                    visiting,
                    visited,
                )?;
            }

            resolved.insert(
                name.to_string(),
                ResolvedPackage {
                    name: name.to_string(),
                    version: locked.version.clone(),
                    source_kind: locked.source,
                    url: locked.url.clone(),
                    rev: locked.rev.clone(),
                    branch: locked.branch.clone(),
                    tag: locked.tag.clone(),
                    subdir: locked.subdir.clone(),
                    integrity: locked.integrity.clone(),
                    local_path,
                    install_path,
                    dependencies: deps,
                    dev: locked.dev,
                    build: locked.build,
                    description: locked.description.clone(),
                    license: locked.license.clone(),
                    repository: locked.repository.clone(),
                    homepage: locked.homepage.clone(),
                    include_dirs: Vec::new(),
                    defines: Vec::new(),
                    libs: Vec::new(),
                    lib_dirs: Vec::new(),
                    archives: Vec::new(),
                    cc_flags: Vec::new(),
                    link_flags: Vec::new(),
                },
            );
            return Ok(());
        }
    }

    // Fetch the source and read its manifest.
    let source = source_from_spec(&local_spec, name)?;
    let fetched = source.fetch(cache)?;
    source.verify(&fetched)?;

    if let Some(constraint) = local_spec.version_req()
        && !satisfies_spec(&fetched.version, &local_spec)?
    {
        return Err(PackageError::VersionConflict {
            package: name.to_string(),
            required: constraint,
            found: fetched.version.clone(),
        });
    }

    // Path dependencies stay where they are. Remote packages are installed
    // into the content-addressed cache directory.
    let install_path = if fetched.source_kind == SourceKind::Local {
        fetched.source_path.clone()
    } else {
        let install_path = cache.install_dir(&fetched.name, &fetched.version);
        let installed_integrity = cache.get_installed_integrity(&fetched.name, &fetched.version);
        let needs_copy = !install_path.is_dir()
            || (fetched.integrity.is_some() && installed_integrity != fetched.integrity);
        if needs_copy {
            // A package at the same version can still change when a git ref
            // moves. Replace the old tree instead of keeping stale sources.
            if install_path.exists() {
                fs::remove_dir_all(&install_path)?;
            }
            fs::create_dir_all(&install_path)?;
            copy_dir(&fetched.source_path, &install_path)?;
        }
        cache.record_package(
            &fetched.name,
            &fetched.version,
            &format!("{:?}", fetched.source_kind),
            &source.id(),
            &install_path,
            fetched.integrity.clone(),
        );
        install_path
    };

    // Merge the package's own dependencies into the shared graph, then resolve
    // them. A dependency declared by both the root and a package keeps the
    // root's spec because `add_transitive_dependency` is insert-only.
    let deps: HashMap<String, DependencySpec> = fetched
        .dependencies
        .iter()
        .map(|(dep_name, dep_spec)| (dep_name.clone(), dep_spec.clone()))
        .collect();
    for (dep_name, dep_spec) in &fetched.dependencies {
        graph.add_transitive_dependency(dep_name, dep_spec.clone());
        graph.add_edge(name, dep_name);
    }
    for dep_name in deps.keys() {
        let dep_spec = graph
            .get_spec(dep_name)
            .cloned()
            .unwrap_or_else(|| deps[dep_name].clone());
        resolve_package(
            dep_name,
            &dep_spec,
            &fetched.source_path,
            graph,
            cache,
            lockfile,
            resolved,
            visiting,
            visited,
        )?;
    }

    let package = ResolvedPackage {
        name: fetched.name.clone(),
        version: fetched.version.clone(),
        source_kind: fetched.source_kind,
        url: fetched.url,
        rev: fetched.rev,
        branch: fetched.branch,
        tag: fetched.tag,
        subdir: fetched.subdir,
        integrity: fetched.integrity,
        local_path: fetched.source_path,
        install_path,
        dependencies: deps,
        dev: false,
        build: false,
        description: fetched.description,
        license: fetched.license,
        repository: fetched.repository,
        homepage: fetched.homepage,
        include_dirs: Vec::new(),
        defines: Vec::new(),
        libs: Vec::new(),
        lib_dirs: Vec::new(),
        archives: Vec::new(),
        cc_flags: Vec::new(),
        link_flags: Vec::new(),
    };

    resolved.insert(name.to_string(), package);
    Ok(())
}

/// Rewrite relative path dependencies against the declaring package.
fn resolve_spec_paths(spec: &DependencySpec, base_dir: &Path) -> DependencySpec {
    match spec {
        DependencySpec::Detailed(detail) => match &detail.path {
            Some(path) if !Path::new(path).is_absolute() => {
                let mut detail = detail.clone();
                detail.path = Some(resolve_path(base_dir, path).to_string_lossy().to_string());
                DependencySpec::Detailed(detail)
            }
            _ => spec.clone(),
        },
        _ => spec.clone(),
    }
}

fn resolve_path(base_dir: &Path, path: &str) -> PathBuf {
    if Path::new(path).is_absolute() {
        PathBuf::from(path)
    } else {
        base_dir.join(path)
    }
}

/// Build a dependency spec from a lock entry. This is only used when the
/// declaring manifest was not read in this run (the lockfile fast path), so the
/// resolved source keeps matching the locked source.
fn spec_from_locked(locked: &LockedPackage) -> DependencySpec {
    DependencySpec::Detailed(DetailedDependency {
        version: None,
        path: locked.path.clone(),
        git: match locked.source {
            SourceKind::Git => locked.url.clone(),
            _ => None,
        },
        branch: locked.branch.clone(),
        tag: locked.tag.clone(),
        rev: locked.rev.clone(),
        subdir: locked.subdir.clone(),
        url: match locked.source {
            SourceKind::Url => locked.url.clone(),
            _ => None,
        },
        integrity: locked.integrity.clone(),
        package: Some(locked.name.clone()),
        optional: false,
        features: Vec::new(),
        default_features: true,
        build: locked.build,
        target: None,
    })
}

/// Check that a second declaration of an already resolved package agrees with
/// the version and source that were selected first.
fn check_spec_against_resolved(
    name: &str,
    spec: &DependencySpec,
    base_dir: &Path,
    existing: &ResolvedPackage,
) -> Result<()> {
    let conflict = |required: String, found: String| PackageError::VersionConflict {
        package: name.to_string(),
        required,
        found,
    };
    if !satisfies_spec(&existing.version, spec)? {
        return Err(conflict(
            format!("{:?}", spec),
            format!("{} ({:?})", existing.version, existing.source_kind),
        ));
    }
    if let DependencySpec::Detailed(detail) = spec {
        if let Some(path) = &detail.path {
            let expected = canonical(&resolve_path(base_dir, path));
            let actual = canonical(&existing.local_path);
            if existing.source_kind != SourceKind::Local || expected != actual {
                return Err(conflict(
                    format!("path {}", expected.display()),
                    format!(
                        "{:?} {}",
                        existing.source_kind,
                        existing.install_path.display()
                    ),
                ));
            }
        }
        if let Some(git) = &detail.git
            && (existing.source_kind != SourceKind::Git
                || existing.url.as_deref() != Some(git.as_str()))
        {
            return Err(conflict(
                format!("git {git}"),
                format!(
                    "{:?} {}",
                    existing.source_kind,
                    existing.url.clone().unwrap_or_default()
                ),
            ));
        }
        if let Some(url) = &detail.url
            && (existing.source_kind != SourceKind::Url
                || existing.url.as_deref() != Some(url.as_str()))
        {
            return Err(conflict(
                format!("url {url}"),
                format!(
                    "{:?} {}",
                    existing.source_kind,
                    existing.url.clone().unwrap_or_default()
                ),
            ));
        }
        if let Some(rev) = &detail.rev
            && existing.rev.as_deref() != Some(rev.as_str())
        {
            return Err(conflict(
                format!("rev {rev}"),
                existing.rev.clone().unwrap_or_default(),
            ));
        }
        if let Some(branch) = &detail.branch
            && existing.branch.as_deref() != Some(branch.as_str())
        {
            return Err(conflict(
                format!("branch {branch}"),
                existing.branch.clone().unwrap_or_default(),
            ));
        }
        if let Some(tag) = &detail.tag
            && existing.tag.as_deref() != Some(tag.as_str())
        {
            return Err(conflict(
                format!("tag {tag}"),
                existing.tag.clone().unwrap_or_default(),
            ));
        }
    }
    Ok(())
}

/// True when a lock entry still describes the source the manifest asks for.
/// A version match alone is not enough: changing `branch`, `git`, `path` or
/// `subdir` must invalidate the entry so the next build observes the edit.
fn locked_matches_spec(
    locked: &LockedPackage,
    spec: &DependencySpec,
    base_dir: &Path,
) -> Result<bool> {
    let DependencySpec::Detailed(detail) = spec else {
        return Ok(true);
    };
    if detail.path.is_some() && locked.source != SourceKind::Local {
        return Ok(false);
    }
    if detail.git.is_some() && locked.source != SourceKind::Git {
        return Ok(false);
    }
    if detail.url.is_some() && locked.source != SourceKind::Url {
        return Ok(false);
    }
    if let Some(path) = &detail.path {
        let expected = canonical(&resolve_path(base_dir, path));
        let actual = locked
            .path
            .as_ref()
            .map(|path| canonical(Path::new(path)))
            .unwrap_or_default();
        if expected != actual {
            return Ok(false);
        }
    }
    if let Some(git) = &detail.git
        && locked.url.as_deref() != Some(git.as_str())
    {
        return Ok(false);
    }
    if let Some(url) = &detail.url
        && locked.url.as_deref() != Some(url.as_str())
    {
        return Ok(false);
    }
    if let Some(rev) = &detail.rev
        && locked.rev.as_deref() != Some(rev.as_str())
    {
        return Ok(false);
    }
    if let Some(branch) = &detail.branch
        && locked.branch.as_deref() != Some(branch.as_str())
    {
        return Ok(false);
    }
    if let Some(tag) = &detail.tag
        && locked.tag.as_deref() != Some(tag.as_str())
    {
        return Ok(false);
    }
    if let Some(subdir) = &detail.subdir
        && locked.subdir.as_deref() != Some(subdir.as_str())
    {
        return Ok(false);
    }
    Ok(true)
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn satisfies_spec(version: &str, spec: &DependencySpec) -> Result<bool> {
    match spec {
        DependencySpec::Version(v) => {
            let req = VersionReq::parse(v).map_err(|e| PackageError::InvalidManifest {
                message: format!("invalid version requirement '{}': {}", v, e),
            })?;
            let ver = Version::parse(version).map_err(|e| PackageError::InvalidManifest {
                message: format!("invalid version '{}': {}", version, e),
            })?;
            Ok(req.matches(&ver))
        }
        DependencySpec::Detailed(d) => {
            if let Some(v) = &d.version {
                let req = VersionReq::parse(v).map_err(|e| PackageError::InvalidManifest {
                    message: format!("invalid version requirement '{}': {}", v, e),
                })?;
                let ver = Version::parse(version).map_err(|e| PackageError::InvalidManifest {
                    message: format!("invalid version '{}': {}", version, e),
                })?;
                Ok(req.matches(&ver))
            } else {
                Ok(true)
            }
        }
    }
}

fn copy_dir(src: &Path, dst: &Path) -> Result<()> {
    if !src.exists() {
        return Err(PackageError::Source {
            message: format!("source directory '{}' does not exist", src.display()),
        });
    }

    for entry in fs::read_dir(src)? {
        let entry = entry?;
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());

        if src_path.is_dir() {
            fs::create_dir_all(&dst_path)?;
            copy_dir(&src_path, &dst_path)?;
        } else {
            fs::copy(&src_path, &dst_path)?;
        }
    }
    Ok(())
}
