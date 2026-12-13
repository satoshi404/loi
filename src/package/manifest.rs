//! Project manifest (loi.zon) parsing and validation.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::package::error::{PackageError, PackageResult as Result};

/// The project manifest file.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct Manifest {
    /// Package name.
    pub name: String,
    /// Package version (semver).
    pub version: String,
    /// Package description.
    #[serde(default)]
    pub description: String,
    /// Package license.
    #[serde(default)]
    pub license: String,
    /// Package authors.
    #[serde(default)]
    pub authors: Vec<String>,
    /// Package homepage.
    #[serde(default)]
    pub homepage: String,
    /// Package repository.
    #[serde(default)]
    pub repository: String,
    /// Minimum Loi version required.
    #[serde(default)]
    pub loi_version: String,
    /// Default `@cfg(feature = "...")` names for this project. `loi build` and
    /// `loi make` enable them unless `--no-default-features` is passed.
    #[serde(default)]
    pub features: Vec<String>,
    /// Dependencies.
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    /// Development dependencies (not included in published packages).
    #[serde(default)]
    pub dev_dependencies: BTreeMap<String, DependencySpec>,
    /// Build dependencies (tools needed at build time).
    #[serde(default)]
    pub build_dependencies: BTreeMap<String, DependencySpec>,
    /// Target-specific dependencies.
    #[serde(default)]
    pub target: BTreeMap<String, TargetDependencies>,
    /// Package metadata for publishing.
    #[serde(default)]
    pub package: PackageMetadata,
    /// Workspace configuration.
    #[serde(default)]
    pub workspace: Option<WorkspaceConfig>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct TargetDependencies {
    #[serde(default)]
    pub dependencies: BTreeMap<String, DependencySpec>,
    #[serde(default)]
    pub dev_dependencies: BTreeMap<String, DependencySpec>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackageMetadata {
    /// Categories for package discovery.
    #[serde(default)]
    pub categories: Vec<String>,
    /// Keywords for package discovery.
    #[serde(default)]
    pub keywords: Vec<String>,
    /// Whether to publish this package.
    #[serde(default)]
    pub publish: bool,
    /// Excluded files from package.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Included files in package.
    #[serde(default)]
    pub include: Vec<String>,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct WorkspaceConfig {
    /// Member packages in the workspace.
    #[serde(default)]
    pub members: Vec<String>,
    /// Packages to exclude from workspace.
    #[serde(default)]
    pub exclude: Vec<String>,
    /// Default package for workspace commands.
    #[serde(default)]
    pub default_package: Option<String>,
}

/// A dependency specification.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(untagged)]
pub enum DependencySpec {
    /// Simple version requirement.
    Version(String),
    /// Detailed dependency specification.
    Detailed(DetailedDependency),
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DetailedDependency {
    /// Version requirement (semver, branch, tag, commit).
    #[serde(default)]
    pub version: Option<String>,
    /// Local path dependency.
    #[serde(default)]
    pub path: Option<String>,
    /// Git repository URL.
    #[serde(default)]
    pub git: Option<String>,
    /// Git branch.
    #[serde(default)]
    pub branch: Option<String>,
    /// Git tag.
    #[serde(default)]
    pub tag: Option<String>,
    /// Git commit (rev).
    #[serde(default)]
    pub rev: Option<String>,
    /// Subdirectory within the git repository.
    #[serde(default)]
    pub subdir: Option<String>,
    /// URL for direct download (tarball, etc).
    #[serde(default)]
    pub url: Option<String>,
    /// Expected integrity hash.
    #[serde(default)]
    pub integrity: Option<String>,
    /// Package name override (for git/url sources).
    #[serde(default)]
    pub package: Option<String>,
    /// Whether this is an optional dependency.
    #[serde(default)]
    pub optional: bool,
    /// Features to enable.
    #[serde(default)]
    pub features: Vec<String>,
    /// Default features disabled.
    #[serde(default = "default_true")]
    pub default_features: bool,
    /// Whether to use this dependency for build only.
    #[serde(default)]
    pub build: bool,
    /// Target platform restriction.
    #[serde(default)]
    pub target: Option<String>,
}

fn default_true() -> bool {
    true
}

impl Manifest {
    /// Read a manifest from a file.
    pub fn read(path: &Path) -> Result<Self> {
        let content = fs::read_to_string(path).map_err(|e| PackageError::Io {
            path: path.to_path_buf(),
            source: e,
        })?;

        let manifest: Manifest = if path.extension().and_then(|s| s.to_str()) == Some("toml") {
            toml::from_str(&content)?
        } else {
            // ZON format (similar to Zig's .zon)
            parse_zon(&content)?
        };

        manifest.validate()?;
        Ok(manifest)
    }

    /// Write the manifest to a file.
    pub fn write(&self, path: &Path) -> Result<()> {
        // Always write as TOML for now; ZON parser is not yet implemented.
        let content = toml::to_string_pretty(self)?;

        fs::write(path, content).map_err(|e| PackageError::Io {
            path: path.to_path_buf(),
            source: e,
        })
    }

    /// Convert to ZON format.
    pub fn to_zon(&self) -> String {
        let mut out = String::new();
        out.push_str(".{\n");

        if !self.name.is_empty() {
            out.push_str(&format!("    .name = \"{}\",\n", escape_string(&self.name)));
        }
        if !self.version.is_empty() {
            out.push_str(&format!(
                "    .version = \"{}\",\n",
                escape_string(&self.version)
            ));
        }
        if !self.description.is_empty() {
            out.push_str(&format!(
                "    .description = \"{}\",\n",
                escape_string(&self.description)
            ));
        }
        if !self.license.is_empty() {
            out.push_str(&format!(
                "    .license = \"{}\",\n",
                escape_string(&self.license)
            ));
        }
        if !self.authors.is_empty() {
            out.push_str("    .authors = .{");
            for (i, author) in self.authors.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!("\"{}\"", escape_string(author)));
            }
            out.push_str("},\n");
        }
        if !self.homepage.is_empty() {
            out.push_str(&format!(
                "    .homepage = \"{}\",\n",
                escape_string(&self.homepage)
            ));
        }
        if !self.repository.is_empty() {
            out.push_str(&format!(
                "    .repository = \"{}\",\n",
                escape_string(&self.repository)
            ));
        }
        if !self.loi_version.is_empty() {
            out.push_str(&format!(
                "    .loi_version = \"{}\",\n",
                escape_string(&self.loi_version)
            ));
        }
        if !self.features.is_empty() {
            out.push_str("    .features = .{");
            for (i, feature) in self.features.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!("\"{}\"", escape_string(feature)));
            }
            out.push_str("},\n");
        }

        if !self.dependencies.is_empty() {
            out.push_str("    .dependencies = .{\n");
            for (name, spec) in &self.dependencies {
                out.push_str(&format!("        .{} = {},\n", name, spec.to_zon()));
            }
            out.push_str("    },\n");
        }

        if !self.dev_dependencies.is_empty() {
            out.push_str("    .dev_dependencies = .{\n");
            for (name, spec) in &self.dev_dependencies {
                out.push_str(&format!("        .{} = {},\n", name, spec.to_zon()));
            }
            out.push_str("    },\n");
        }

        if !self.build_dependencies.is_empty() {
            out.push_str("    .build_dependencies = .{\n");
            for (name, spec) in &self.build_dependencies {
                out.push_str(&format!("        .{} = {},\n", name, spec.to_zon()));
            }
            out.push_str("    },\n");
        }

        if !self.target.is_empty() {
            out.push_str("    .target = .{\n");
            for (target, deps) in &self.target {
                out.push_str(&format!("        .{} = .{{\n", target));
                if !deps.dependencies.is_empty() {
                    out.push_str("            .dependencies = .{\n");
                    for (name, spec) in &deps.dependencies {
                        out.push_str(&format!("                .{} = {},\n", name, spec.to_zon()));
                    }
                    out.push_str("            },\n");
                }
                if !deps.dev_dependencies.is_empty() {
                    out.push_str("            .dev_dependencies = .{\n");
                    for (name, spec) in &deps.dev_dependencies {
                        out.push_str(&format!("                .{} = {},\n", name, spec.to_zon()));
                    }
                    out.push_str("            },\n");
                }
                out.push_str("        },\n");
            }
            out.push_str("    },\n");
        }

        if self.package.publish
            || !self.package.categories.is_empty()
            || !self.package.keywords.is_empty()
        {
            out.push_str("    .package = .{\n");
            if !self.package.categories.is_empty() {
                out.push_str("        .categories = .{");
                for (i, cat) in self.package.categories.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format!("\"{}\"", escape_string(cat)));
                }
                out.push_str("},\n");
            }
            if !self.package.keywords.is_empty() {
                out.push_str("        .keywords = .{");
                for (i, kw) in self.package.keywords.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format!("\"{}\"", escape_string(kw)));
                }
                out.push_str("},\n");
            }
            out.push_str(&format!("        .publish = {},\n", self.package.publish));
            if !self.package.exclude.is_empty() {
                out.push_str("        .exclude = .{");
                for (i, ex) in self.package.exclude.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format!("\"{}\"", escape_string(ex)));
                }
                out.push_str("},\n");
            }
            if !self.package.include.is_empty() {
                out.push_str("        .include = .{");
                for (i, inc) in self.package.include.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format!("\"{}\"", escape_string(inc)));
                }
                out.push_str("},\n");
            }
            out.push_str("    },\n");
        }

        if let Some(ws) = &self.workspace {
            out.push_str("    .workspace = .{\n");
            if !ws.members.is_empty() {
                out.push_str("        .members = .{");
                for (i, m) in ws.members.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format!("\"{}\"", escape_string(m)));
                }
                out.push_str("},\n");
            }
            if !ws.exclude.is_empty() {
                out.push_str("        .exclude = .{");
                for (i, ex) in ws.exclude.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&format!("\"{}\"", escape_string(ex)));
                }
                out.push_str("},\n");
            }
            if let Some(default) = &ws.default_package {
                out.push_str(&format!(
                    "        .default_package = \"{}\",\n",
                    escape_string(default)
                ));
            }
            out.push_str("    },\n");
        }

        out.push_str("}\n");
        out
    }

    /// Add a dependency.
    pub fn add_dependency(&mut self, name: &str, spec: DependencySpec) -> Result<()> {
        if self.dependencies.contains_key(name) {
            return Err(PackageError::InvalidManifest {
                message: format!("dependency '{}' already exists", name),
            });
        }
        self.dependencies.insert(name.to_string(), spec);
        Ok(())
    }

    /// Remove a dependency.
    pub fn remove_dependency(&mut self, name: &str) -> Result<()> {
        if self.dependencies.remove(name).is_none() {
            return Err(PackageError::DependencyNotFound {
                name: name.to_string(),
            });
        }
        Ok(())
    }

    /// Get all dependency names.
    pub fn dependency_names(&self) -> Vec<String> {
        self.dependencies.keys().cloned().collect()
    }

    /// Validate the manifest.
    pub fn validate(&self) -> Result<()> {
        if self.name.is_empty() {
            return Err(PackageError::InvalidManifest {
                message: "package name is required".to_string(),
            });
        }
        if !is_valid_package_name(&self.name) {
            return Err(PackageError::InvalidManifest {
                message: format!("invalid package name '{}'", self.name),
            });
        }
        if self.version.is_empty() {
            return Err(PackageError::InvalidManifest {
                message: "package version is required".to_string(),
            });
        }
        if !is_valid_version(&self.version) {
            return Err(PackageError::InvalidManifest {
                message: format!("invalid version '{}'", self.version),
            });
        }

        // Validate dependencies
        for (name, spec) in &self.dependencies {
            if !is_valid_package_name(name) {
                return Err(PackageError::InvalidManifest {
                    message: format!("invalid dependency name '{}'", name),
                });
            }
            spec.validate()?;
        }

        Ok(())
    }
}

impl DependencySpec {
    /// Convert to ZON format.
    pub fn to_zon(&self) -> String {
        match self {
            DependencySpec::Version(v) => format!("\"{}\"", escape_string(v)),
            DependencySpec::Detailed(d) => d.to_zon(),
        }
    }

    /// Validate the dependency specification.
    pub fn validate(&self) -> Result<()> {
        match self {
            DependencySpec::Version(v) => {
                if v.is_empty() {
                    return Err(PackageError::InvalidManifest {
                        message: "empty version requirement".to_string(),
                    });
                }
            }
            DependencySpec::Detailed(d) => d.validate()?,
        }
        Ok(())
    }

    /// Check if this is a local path dependency.
    pub fn is_local(&self) -> bool {
        match self {
            DependencySpec::Detailed(d) => d.path.is_some(),
            _ => false,
        }
    }

    /// Check if this is a git dependency.
    pub fn is_git(&self) -> bool {
        match self {
            DependencySpec::Detailed(d) => d.git.is_some(),
            _ => false,
        }
    }

    /// Check if this is a URL dependency.
    pub fn is_url(&self) -> bool {
        match self {
            DependencySpec::Detailed(d) => d.url.is_some(),
            _ => false,
        }
    }

    /// Get the source kind for this dependency.
    pub fn source_kind(&self) -> SourceKind {
        match self {
            DependencySpec::Version(_) => SourceKind::Registry,
            DependencySpec::Detailed(d) => {
                if d.path.is_some() {
                    SourceKind::Local
                } else if d.git.is_some() {
                    SourceKind::Git
                } else if d.url.is_some() {
                    SourceKind::Url
                } else {
                    SourceKind::Registry
                }
            }
        }
    }

    /// Get the version requirement for this dependency.
    pub fn version_req(&self) -> Option<String> {
        match self {
            DependencySpec::Version(v) => Some(v.clone()),
            DependencySpec::Detailed(d) => d.version.clone(),
        }
    }
}

impl DetailedDependency {
    pub fn to_zon(&self) -> String {
        let mut out = String::new();
        out.push_str(".{\n");

        if let Some(v) = &self.version {
            out.push_str(&format!("    .version = \"{}\",\n", escape_string(v)));
        }
        if let Some(p) = &self.path {
            out.push_str(&format!("    .path = \"{}\",\n", escape_string(p)));
        }
        if let Some(g) = &self.git {
            out.push_str(&format!("    .git = \"{}\",\n", escape_string(g)));
        }
        if let Some(b) = &self.branch {
            out.push_str(&format!("    .branch = \"{}\",\n", escape_string(b)));
        }
        if let Some(t) = &self.tag {
            out.push_str(&format!("    .tag = \"{}\",\n", escape_string(t)));
        }
        if let Some(r) = &self.rev {
            out.push_str(&format!("    .rev = \"{}\",\n", escape_string(r)));
        }
        if let Some(s) = &self.subdir {
            out.push_str(&format!("    .subdir = \"{}\",\n", escape_string(s)));
        }
        if let Some(u) = &self.url {
            out.push_str(&format!("    .url = \"{}\",\n", escape_string(u)));
        }
        if let Some(i) = &self.integrity {
            out.push_str(&format!("    .integrity = \"{}\",\n", escape_string(i)));
        }
        if let Some(p) = &self.package {
            out.push_str(&format!("    .package = \"{}\",\n", escape_string(p)));
        }
        if self.optional {
            out.push_str("    .optional = true,\n");
        }
        if !self.features.is_empty() {
            out.push_str("    .features = .{");
            for (i, f) in self.features.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push_str(&format!("\"{}\"", escape_string(f)));
            }
            out.push_str("},\n");
        }
        if !self.default_features {
            out.push_str("    .default_features = false,\n");
        }
        if self.build {
            out.push_str("    .build = true,\n");
        }
        if let Some(t) = &self.target {
            out.push_str(&format!("    .target = \"{}\",\n", escape_string(t)));
        }

        out.push_str("}");
        out
    }

    pub fn validate(&self) -> Result<()> {
        let mut sources = 0;
        if self.path.is_some() {
            sources += 1;
        }
        if self.git.is_some() {
            sources += 1;
        }
        if self.url.is_some() {
            sources += 1;
        }
        if self.version.is_some() && sources == 0 {
            sources += 1;
        }

        if sources > 1 {
            return Err(PackageError::InvalidManifest {
                message: "dependency must have exactly one source (path, git, url, or version)"
                    .to_string(),
            });
        }

        if sources == 0 {
            return Err(PackageError::InvalidManifest {
                message: "dependency must specify a source".to_string(),
            });
        }

        if let Some(git) = &self.git {
            if !is_valid_git_url(git) {
                return Err(PackageError::InvalidUrl {
                    url: git.clone(),
                    reason: "not a valid git URL".to_string(),
                });
            }
        }

        if let Some(url) = &self.url {
            if !is_valid_url(url) {
                return Err(PackageError::InvalidUrl {
                    url: url.clone(),
                    reason: "not a valid URL".to_string(),
                });
            }
        }

        // A path dependency is explicitly declared by the project owner and is
        // commonly a sibling directory (`../shared`), so `..` is valid here.
        // The path is resolved relative to the project root, never fetched from
        // the network.
        Ok(())
    }
}

/// Source kind for a dependency.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SourceKind {
    Local,
    Git,
    Url,
    Registry,
}

/// Escape a string for ZON output.
fn escape_string(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
        .replace('\t', "\\t")
}

/// Parse ZON format (simplified - similar to Zig's .zon).
fn parse_zon(content: &str) -> Result<Manifest> {
    // For now, we'll use TOML as the primary format and ZON as a secondary
    // A full ZON parser would be more complex
    toml::from_str(content).map_err(|e| e.into())
}

fn is_valid_package_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
        && name
            .chars()
            .next()
            .map(|c| c.is_ascii_alphabetic() || c == '_')
            .unwrap_or(false)
}

fn is_valid_version(version: &str) -> bool {
    // Basic semver validation
    semver::Version::parse(version).is_ok()
}

fn is_valid_git_url(url: &str) -> bool {
    url.starts_with("https://")
        || url.starts_with("http://")
        || url.starts_with("git@")
        || url.starts_with("ssh://")
        || url.starts_with("git://")
        // Local repositories keep the test suite off the public internet and
        // are a normal way to depend on a checkout during development.
        || url.starts_with("file://")
        || url.starts_with('/')
        || url.starts_with("./")
        || url.starts_with("../")
}

fn is_valid_url(url: &str) -> bool {
    url.starts_with("https://") || url.starts_with("http://")
}
