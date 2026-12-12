//! Package sources (local, git, URL, registry).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde::{Deserialize, Serialize};
use sha2::Digest;

use crate::package::cache::PackageCache;
use crate::package::error::{PackageError, PackageResult as Result};
use crate::package::manifest::DependencySpec;

/// A package source that can be fetched and installed.
pub trait Source: Send + Sync {
    /// Unique identifier for this source.
    fn id(&self) -> String;

    /// Fetch the source to the cache.
    fn fetch(&self, cache: &mut PackageCache) -> Result<FetchedPackage>;

    /// Verify the integrity of a fetched package.
    fn verify(&self, package: &FetchedPackage) -> Result<()>;

    /// Get the version constraint for this source.
    fn version_req(&self) -> Option<String>;

    /// Get the package name from the source.
    fn package_name(&self) -> Option<String>;
}

/// A fetched package ready for installation.
#[derive(Debug, Clone)]
pub struct FetchedPackage {
    /// The source directory in the cache.
    pub source_path: PathBuf,
    /// The resolved version.
    pub version: String,
    /// The package name.
    pub name: String,
    /// Source kind.
    pub source_kind: SourceKind,
    /// Source URL (for git/url).
    pub url: Option<String>,
    /// Git revision.
    pub rev: Option<String>,
    /// Git branch.
    pub branch: Option<String>,
    /// Git tag.
    pub tag: Option<String>,
    /// Subdirectory.
    pub subdir: Option<String>,
    /// Integrity hash.
    pub integrity: Option<String>,
    /// Dependencies declared in the package.
    pub dependencies: BTreeMap<String, DependencySpec>,
    /// Package metadata.
    pub description: String,
    pub license: String,
    pub repository: String,
    pub homepage: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    Local,
    Git,
    Url,
    Registry,
}

/// Local path source.
#[derive(Debug, Clone)]
pub struct LocalSource {
    path: PathBuf,
    name: Option<String>,
}

impl LocalSource {
    pub fn new(path: PathBuf) -> Self {
        Self { path, name: None }
    }

    pub fn with_name(mut self, name: String) -> Self {
        self.name = Some(name);
        self
    }
}

impl Source for LocalSource {
    fn id(&self) -> String {
        format!("local:{}", self.path.display())
    }

    fn fetch(&self, _cache: &mut PackageCache) -> Result<FetchedPackage> {
        let path = if self.path.is_absolute() {
            self.path.clone()
        } else {
            std::env::current_dir()?.join(&self.path)
        };

        if !path.exists() {
            return Err(PackageError::Source {
                message: format!("local path '{}' does not exist", path.display()),
            });
        }

        // Read the manifest if it exists
        let manifest_path = path.join("loi.zon");
        let manifest = if manifest_path.exists() {
            Some(crate::package::manifest::Manifest::read(&manifest_path)?)
        } else {
            None
        };

        let (name, version, dependencies) = match manifest {
            Some(m) => (m.name, m.version, m.dependencies),
            None => {
                // Use directory name as package name
                let name = self
                    .name
                    .clone()
                    .or_else(|| {
                        path.file_name()
                            .and_then(|n| n.to_str())
                            .map(|s| s.to_string())
                    })
                    .unwrap_or_else(|| "local".to_string());
                (name, "0.0.0".to_string(), BTreeMap::new())
            }
        };

        Ok(FetchedPackage {
            source_path: path,
            version,
            name,
            source_kind: SourceKind::Local,
            url: None,
            rev: None,
            branch: None,
            tag: None,
            subdir: None,
            integrity: None,
            dependencies,
            description: String::new(),
            license: String::new(),
            repository: String::new(),
            homepage: String::new(),
        })
    }

    fn verify(&self, _package: &FetchedPackage) -> Result<()> {
        Ok(())
    }

    fn version_req(&self) -> Option<String> {
        None
    }

    fn package_name(&self) -> Option<String> {
        self.name.clone()
    }
}

/// Git source.
#[derive(Debug, Clone)]
pub struct GitSource {
    url: String,
    rev: Option<String>,
    branch: Option<String>,
    tag: Option<String>,
    subdir: Option<String>,
    name: Option<String>,
}

impl GitSource {
    pub fn new(url: String) -> Self {
        Self {
            url,
            rev: None,
            branch: None,
            tag: None,
            subdir: None,
            name: None,
        }
    }

    pub fn with_rev(mut self, rev: String) -> Self {
        self.rev = Some(rev);
        self
    }

    pub fn with_branch(mut self, branch: String) -> Self {
        self.branch = Some(branch);
        self
    }

    pub fn with_tag(mut self, tag: String) -> Self {
        self.tag = Some(tag);
        self
    }

    pub fn with_subdir(mut self, subdir: String) -> Self {
        self.subdir = Some(subdir);
        self
    }

    pub fn with_name(mut self, name: String) -> Self {
        self.name = Some(name);
        self
    }

    fn read_package(&self, worktree_dir: &Path, rev: String) -> Result<FetchedPackage> {
        // Apply subdir if specified
        let source_path = if let Some(subdir) = &self.subdir {
            worktree_dir.join(subdir)
        } else {
            worktree_dir.to_path_buf()
        };

        // Read manifest
        let manifest_path = source_path.join("loi.zon");
        let manifest = if manifest_path.exists() {
            Some(crate::package::manifest::Manifest::read(&manifest_path)?)
        } else {
            None
        };

        let (name, version, dependencies) = match manifest {
            Some(m) => (m.name, m.version, m.dependencies),
            None => {
                let name = self
                    .name
                    .clone()
                    .or_else(|| infer_package_name_from_url(&self.url))
                    .unwrap_or_else(|| "git-package".to_string());
                (name, "0.0.0".to_string(), BTreeMap::new())
            }
        };

        // Compute integrity hash
        let integrity = compute_integrity(&source_path)?;

        Ok(FetchedPackage {
            source_path,
            version,
            name,
            source_kind: SourceKind::Git,
            url: Some(self.url.clone()),
            rev: Some(rev),
            branch: self.branch.clone(),
            tag: self.tag.clone(),
            subdir: self.subdir.clone(),
            integrity: Some(integrity),
            dependencies,
            description: String::new(),
            license: String::new(),
            repository: self.url.clone(),
            homepage: String::new(),
        })
    }
}

impl Source for GitSource {
    fn id(&self) -> String {
        format!("git:{}", self.url)
    }

    fn fetch(&self, cache: &mut PackageCache) -> Result<FetchedPackage> {
        let cache_dir = cache.git_cache_dir(&self.url);

        // Clone or update the repository
        if cache_dir.exists() {
            // Fetch latest
            let output = Command::new("git")
                .args([
                    "-C",
                    &cache_dir.to_string_lossy(),
                    "fetch",
                    "--all",
                    "--tags",
                    "--prune",
                ])
                .output()?;
            if !output.status.success() {
                return Err(PackageError::Git {
                    message: format!(
                        "git fetch failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ),
                });
            }
        } else {
            // Clone
            fs::create_dir_all(cache_dir.parent().unwrap())?;
            let output = Command::new("git")
                .args(["clone", "--mirror", &self.url, &cache_dir.to_string_lossy()])
                .output()?;
            if !output.status.success() {
                return Err(PackageError::Git {
                    message: format!(
                        "git clone failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ),
                });
            }
        }
        cache.record_git_repo(&self.url, &cache_dir);

        // Determine the revision to checkout
        let rev = if let Some(rev) = &self.rev {
            rev.clone()
        } else if let Some(tag) = &self.tag {
            // Resolve tag to commit
            let output = Command::new("git")
                .args([
                    "-C",
                    &cache_dir.to_string_lossy(),
                    "rev-parse",
                    &format!("refs/tags/{}", tag),
                ])
                .output()?;
            if !output.status.success() {
                return Err(PackageError::Git {
                    message: format!("tag '{}' not found", tag),
                });
            }
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        } else if let Some(branch) = &self.branch {
            // A mirror of a local repository keeps `refs/heads/<branch>`,
            // while a mirror of a remote keeps `refs/remotes/origin/<branch>`.
            // Accept both, then a bare name for older git versions.
            let mut found = None;
            for candidate in [
                format!("refs/remotes/origin/{branch}"),
                format!("refs/heads/{branch}"),
                branch.clone(),
            ] {
                let output = Command::new("git")
                    .args(["-C", &cache_dir.to_string_lossy(), "rev-parse", &candidate])
                    .output()?;
                if output.status.success() {
                    found = Some(String::from_utf8_lossy(&output.stdout).trim().to_string());
                    break;
                }
            }
            found.ok_or_else(|| PackageError::Git {
                message: format!("branch '{}' not found", branch),
            })?
        } else {
            // Default to HEAD of default branch
            let output = Command::new("git")
                .args(["-C", &cache_dir.to_string_lossy(), "rev-parse", "HEAD"])
                .output()?;
            if !output.status.success() {
                return Err(PackageError::Git {
                    message: "failed to resolve HEAD".to_string(),
                });
            }
            String::from_utf8_lossy(&output.stdout).trim().to_string()
        };

        // Create a worktree for the specific revision
        let worktree_dir = cache.worktree_dir(&self.url, &rev);
        if worktree_dir.exists() {
            // Verify it's the right revision
            let output = Command::new("git")
                .args(["-C", &worktree_dir.to_string_lossy(), "rev-parse", "HEAD"])
                .output()?;
            if output.status.success() {
                let current_rev = String::from_utf8_lossy(&output.stdout);
                let current_rev = current_rev.trim();
                if current_rev == rev {
                    return self.read_package(&worktree_dir, rev);
                }
            }
            // Remove stale worktree
            fs::remove_dir_all(&worktree_dir)?;
        }

        // Create new worktree
        let output = Command::new("git")
            .args([
                "-C",
                &cache_dir.to_string_lossy(),
                "worktree",
                "add",
                "--detach",
                &worktree_dir.to_string_lossy(),
                &rev,
            ])
            .output()?;
        if !output.status.success() {
            return Err(PackageError::Git {
                message: format!(
                    "git worktree add failed: {}",
                    String::from_utf8_lossy(&output.stderr)
                ),
            });
        }

        self.read_package(&worktree_dir, rev)
    }

    fn verify(&self, package: &FetchedPackage) -> Result<()> {
        if let Some(expected) = &self.rev {
            if package.rev.as_ref() != Some(expected) {
                return Err(PackageError::IntegrityCheckFailed {
                    package: package.name.clone(),
                    expected: expected.clone(),
                    actual: package.rev.clone().unwrap_or_default(),
                });
            }
        }
        Ok(())
    }

    fn version_req(&self) -> Option<String> {
        self.rev
            .clone()
            .or(self.branch.clone())
            .or(self.tag.clone())
    }

    fn package_name(&self) -> Option<String> {
        self.name.clone()
    }
}

fn infer_package_name_from_url(url: &str) -> Option<String> {
    url.trim_end_matches(".git")
        .split('/')
        .last()
        .map(|s| s.to_string())
}

fn compute_integrity(path: &Path) -> Result<String> {
    use base64::{Engine as _, engine::general_purpose};
    use sha2::{Digest, Sha256};

    let mut hasher = Sha256::new();
    hash_dir(path, &mut hasher)?;
    Ok(format!(
        "sha256-{}",
        general_purpose::STANDARD.encode(hasher.finalize())
    ))
}

fn hash_dir(path: &Path, hasher: &mut impl Digest) -> Result<()> {
    let mut entries: Vec<_> = fs::read_dir(path)?.filter_map(|e| e.ok()).collect();
    entries.sort_by_key(|e| e.file_name());

    for entry in entries {
        let entry_path = entry.path();
        let name = entry.file_name();
        let name_str = name.to_string_lossy();

        // Skip VCS and build directories
        if matches!(
            name_str.as_ref(),
            ".git" | "target" | "output" | ".loi" | "node_modules"
        ) {
            continue;
        }

        hasher.update(name_str.as_bytes());

        if entry_path.is_file() {
            let content = fs::read(&entry_path)?;
            hasher.update(&content);
        } else if entry_path.is_dir() {
            hash_dir(&entry_path, hasher)?;
        }
    }
    Ok(())
}

/// Registry source (for future package registry support).
#[derive(Debug, Clone)]
pub struct RegistrySource {
    name: String,
    version: String,
    registry_url: Option<String>,
}

impl RegistrySource {
    pub fn new(name: String, version: String) -> Self {
        Self {
            name,
            version,
            registry_url: None,
        }
    }
}

impl Source for RegistrySource {
    fn id(&self) -> String {
        format!("registry:{}@{}", self.name, self.version)
    }

    fn fetch(&self, _cache: &mut PackageCache) -> Result<FetchedPackage> {
        Err(PackageError::UnsupportedSource {
            source_type: "registry".to_string(),
        })
    }

    fn verify(&self, _package: &FetchedPackage) -> Result<()> {
        Ok(())
    }

    fn version_req(&self) -> Option<String> {
        Some(self.version.clone())
    }

    fn package_name(&self) -> Option<String> {
        Some(self.name.clone())
    }
}

/// URL source (for tarball downloads).
#[derive(Debug, Clone)]
pub struct UrlSource {
    url: String,
    integrity: Option<String>,
    name: Option<String>,
    subdir: Option<String>,
}

impl UrlSource {
    pub fn new(url: String) -> Self {
        Self {
            url,
            integrity: None,
            name: None,
            subdir: None,
        }
    }

    pub fn with_integrity(mut self, integrity: String) -> Self {
        self.integrity = Some(integrity);
        self
    }

    pub fn with_name(mut self, name: String) -> Self {
        self.name = Some(name);
        self
    }

    pub fn with_subdir(mut self, subdir: String) -> Self {
        self.subdir = Some(subdir);
        self
    }
}

impl Source for UrlSource {
    fn id(&self) -> String {
        format!("url:{}", self.url)
    }

    fn fetch(&self, cache: &mut PackageCache) -> Result<FetchedPackage> {
        let cache_dir = cache.url_cache_dir(&self.url);

        // Download if not cached
        if !cache_dir.exists() {
            fs::create_dir_all(&cache_dir)?;

            let output = Command::new("curl")
                .args([
                    "-L",
                    "-f",
                    "--retry",
                    "3",
                    "-o",
                    &cache_dir.join("package.tar.gz").to_string_lossy(),
                    &self.url,
                ])
                .output()?;
            if !output.status.success() {
                return Err(PackageError::Source {
                    message: format!(
                        "download failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ),
                });
            }

            // Extract
            let output = Command::new("tar")
                .args([
                    "-xzf",
                    &cache_dir.join("package.tar.gz").to_string_lossy(),
                    "-C",
                    &cache_dir.to_string_lossy(),
                ])
                .output()?;
            if !output.status.success() {
                return Err(PackageError::Source {
                    message: format!(
                        "extraction failed: {}",
                        String::from_utf8_lossy(&output.stderr)
                    ),
                });
            }
            cache.record_url_download(&self.url, &cache_dir, self.integrity.clone());
        }

        // Find the extracted directory
        let entries: Vec<_> = fs::read_dir(&cache_dir)?.filter_map(|e| e.ok()).collect();
        let source_path = entries
            .iter()
            .find(|e| e.path().is_dir())
            .map(|e| e.path())
            .ok_or_else(|| PackageError::Source {
                message: "no directory found in extracted archive".to_string(),
            })?;

        // Apply subdir
        let source_path = if let Some(subdir) = &self.subdir {
            source_path.join(subdir)
        } else {
            source_path
        };

        // Verify integrity if provided
        if let Some(expected) = &self.integrity {
            let actual = compute_integrity(&source_path)?;
            if actual != *expected {
                return Err(PackageError::IntegrityCheckFailed {
                    package: self.name.clone().unwrap_or_default(),
                    expected: expected.clone(),
                    actual,
                });
            }
        }

        // Read manifest
        let manifest_path = source_path.join("loi.zon");
        let manifest = if manifest_path.exists() {
            Some(crate::package::manifest::Manifest::read(&manifest_path)?)
        } else {
            None
        };

        let (name, version, dependencies) = match manifest {
            Some(m) => (m.name, m.version, m.dependencies),
            None => {
                let name = self
                    .name
                    .clone()
                    .unwrap_or_else(|| "url-package".to_string());
                (name, "0.0.0".to_string(), BTreeMap::new())
            }
        };

        let integrity = compute_integrity(&source_path).ok();

        Ok(FetchedPackage {
            source_path,
            version,
            name,
            source_kind: SourceKind::Url,
            url: Some(self.url.clone()),
            rev: None,
            branch: None,
            tag: None,
            subdir: self.subdir.clone(),
            integrity,
            dependencies,
            description: String::new(),
            license: String::new(),
            repository: String::new(),
            homepage: String::new(),
        })
    }

    fn verify(&self, package: &FetchedPackage) -> Result<()> {
        if let Some(expected) = &self.integrity {
            if package.integrity.as_ref() != Some(expected) {
                return Err(PackageError::IntegrityCheckFailed {
                    package: package.name.clone(),
                    expected: expected.clone(),
                    actual: package.integrity.clone().unwrap_or_default(),
                });
            }
        }
        Ok(())
    }

    fn version_req(&self) -> Option<String> {
        None
    }

    fn package_name(&self) -> Option<String> {
        self.name.clone()
    }
}

/// Create a source from a dependency specification.
pub fn source_from_spec(spec: &DependencySpec, name: &str) -> Result<Box<dyn Source>> {
    match spec {
        DependencySpec::Version(v) => {
            Ok(Box::new(RegistrySource::new(name.to_string(), v.clone())))
        }
        DependencySpec::Detailed(d) => {
            if let Some(path) = &d.path {
                Ok(Box::new(
                    LocalSource::new(PathBuf::from(path)).with_name(name.to_string()),
                ))
            } else if let Some(git) = &d.git {
                let mut source = GitSource::new(git.clone()).with_name(name.to_string());
                if let Some(rev) = &d.rev {
                    source = source.with_rev(rev.clone());
                }
                if let Some(branch) = &d.branch {
                    source = source.with_branch(branch.clone());
                }
                if let Some(tag) = &d.tag {
                    source = source.with_tag(tag.clone());
                }
                if let Some(subdir) = &d.subdir {
                    source = source.with_subdir(subdir.clone());
                }
                Ok(Box::new(source))
            } else if let Some(url) = &d.url {
                let mut source = UrlSource::new(url.clone()).with_name(name.to_string());
                if let Some(integrity) = &d.integrity {
                    source = source.with_integrity(integrity.clone());
                }
                if let Some(subdir) = &d.subdir {
                    source = source.with_subdir(subdir.clone());
                }
                Ok(Box::new(source))
            } else if let Some(version) = &d.version {
                Ok(Box::new(RegistrySource::new(
                    name.to_string(),
                    version.clone(),
                )))
            } else {
                Err(PackageError::InvalidManifest {
                    message: format!("dependency '{}' has no source", name),
                })
            }
        }
    }
}
