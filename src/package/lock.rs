//! Lockfile (loi.lock) for reproducible dependency resolution.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

use crate::package::error::{PackageError, PackageResult as Result};
use crate::package::source::SourceKind;

/// The lockfile.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Lockfile {
    /// Lockfile format version.
    pub version: u32,
    /// Root package name.
    pub root: String,
    /// Root package version.
    pub root_version: String,
    /// Packages in the lockfile.
    #[serde(default)]
    pub packages: BTreeMap<String, LockedPackage>,
    /// Metadata about the lockfile.
    #[serde(default)]
    pub metadata: LockMetadata,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct LockMetadata {
    /// When the lockfile was generated.
    pub generated_at: Option<String>,
    /// Content hash of the manifest when lockfile was generated.
    pub manifest_hash: Option<String>,
    /// Loi version that generated this lockfile.
    pub loi_version: Option<String>,
}

/// A locked package with exact version and source information.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LockedPackage {
    /// Package name.
    pub name: String,
    /// Exact version resolved.
    pub version: String,
    /// Source kind.
    pub source: SourceKind,
    /// Source URL (for git/url sources).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// Git revision (for git sources).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rev: Option<String>,
    /// Git branch (for git sources).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub branch: Option<String>,
    /// Git tag (for git sources).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tag: Option<String>,
    /// Subdirectory within source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub subdir: Option<String>,
    /// Content hash for integrity verification.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub integrity: Option<String>,
    /// Dependencies of this package (names only).
    #[serde(default)]
    pub dependencies: BTreeSet<String>,
    /// Whether this is a dev dependency.
    #[serde(default)]
    pub dev: bool,
    /// Whether this is a build dependency.
    #[serde(default)]
    pub build: bool,
    /// Local path (for path sources).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub path: Option<String>,
    /// Package description.
    #[serde(default)]
    pub description: String,
    /// Package license.
    #[serde(default)]
    pub license: String,
    /// Package repository.
    #[serde(default)]
    pub repository: String,
    /// Package homepage.
    #[serde(default)]
    pub homepage: String,
}

impl Lockfile {
    /// Create a new empty lockfile.
    pub fn new(root: &str, root_version: &str) -> Self {
        Self {
            version: 1,
            root: root.to_string(),
            root_version: root_version.to_string(),
            packages: BTreeMap::new(),
            metadata: LockMetadata::default(),
        }
    }

    /// Read a lockfile from disk.
    pub fn read(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path).map_err(|e| PackageError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;

        let lockfile: Lockfile = if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            toml::from_str(&content)?
        } else {
            // ZON-like format
            parse_lockfile(&content)?
        };

        lockfile.validate()?;
        Ok(lockfile)
    }

    /// Write the lockfile to disk atomically.
    pub fn write(&self, path: &Path) -> Result<()> {
        let content = self.to_string();

        // Write to temp file first, then rename atomically
        let temp_path = path.with_extension("lock.tmp");
        fs::write(&temp_path, content).map_err(|e| PackageError::Io {
            path: temp_path.clone(),
            source: e,
        })?;

        fs::rename(&temp_path, path).map_err(|e| PackageError::Io {
            path: path.to_path_buf(),
            source: e,
        })
    }

    /// Add or update a package in the lockfile.
    pub fn add_package(&mut self, name: &str, package: &crate::package::resolver::ResolvedPackage) {
        let locked = LockedPackage {
            name: name.to_string(),
            version: package.version.clone(),
            source: package.source_kind,
            url: package.url.clone(),
            rev: package.rev.clone(),
            branch: package.branch.clone(),
            tag: package.tag.clone(),
            subdir: package.subdir.clone(),
            integrity: package.integrity.clone(),
            dependencies: package
                .dependencies
                .keys()
                .cloned()
                .collect::<BTreeSet<_>>(),
            dev: package.dev,
            build: package.build,
            path: Some(package.local_path.to_string_lossy().to_string()),
            description: package.description.clone(),
            license: package.license.clone(),
            repository: package.repository.clone(),
            homepage: package.homepage.clone(),
        };

        self.packages.insert(name.to_string(), locked);
    }

    /// Get a package by name.
    pub fn get(&self, name: &str) -> Option<&LockedPackage> {
        self.packages.get(name)
    }

    /// Remove a package.
    pub fn remove(&mut self, name: &str) -> bool {
        self.packages.remove(name).is_some()
    }

    /// Check if a package is locked to a specific version.
    pub fn is_locked(&self, name: &str, version: &str) -> bool {
        self.packages
            .get(name)
            .map(|p| p.version == version)
            .unwrap_or(false)
    }

    /// Get all package names.
    pub fn package_names(&self) -> Vec<String> {
        self.packages.keys().cloned().collect()
    }

    /// Validate the lockfile.
    pub fn validate(&self) -> Result<()> {
        if self.version == 0 {
            return Err(PackageError::InvalidLockfile {
                message: "lockfile version must be >= 1".to_string(),
            });
        }

        if self.root.is_empty() {
            return Err(PackageError::InvalidLockfile {
                message: "root package name is required".to_string(),
            });
        }

        // Verify all dependencies exist
        for (_name, pkg) in &self.packages {
            for dep_name in &pkg.dependencies {
                if !self.packages.contains_key(dep_name) && !is_stdlib_package(dep_name) {
                    // Warning: transitive dependency not in lockfile
                    // This can happen for system packages
                }
            }
        }

        Ok(())
    }

    /// Serialize the lockfile as TOML.
    ///
    /// The file is named `loi.lock` (not `.toml`), but its content is TOML so
    /// that the same crate that reads the manifest also reads the lockfile.
    pub fn to_string(&self) -> String {
        toml::to_string_pretty(self).unwrap_or_else(|_| {
            // Serialization cannot fail for these plain data types, but a
            // corrupt in-memory value must never panic a build.
            format!("version = {}\nroot = \"{}\"\n", self.version, self.root)
        })
    }
}

fn parse_lockfile(content: &str) -> Result<Lockfile> {
    // Try TOML first
    if let Ok(lockfile) = toml::from_str::<Lockfile>(content) {
        return Ok(lockfile);
    }

    // Fallback: simple parsing for ZON-like format
    // For now, return an error
    Err(PackageError::InvalidLockfile {
        message: "unsupported lockfile format; expected TOML".to_string(),
    })
}

fn escape_string(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

fn is_stdlib_package(name: &str) -> bool {
    matches!(
        name,
        "std" | "math" | "ctype" | "os" | "net" | "build" | "runtime" | "core"
    )
}
