//! Package manager error types.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Errors that can occur in the package manager.
#[derive(Debug)]
pub enum PackageError {
    /// I/O error.
    Io { path: PathBuf, source: io::Error },
    /// JSON parsing error.
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    /// TOML parsing error.
    Toml {
        path: PathBuf,
        source: toml::de::Error,
    },
    /// Serialization error.
    Serialization { source: toml::ser::Error },
    /// Manifest validation error.
    InvalidManifest { message: String },
    /// Lockfile validation error.
    InvalidLockfile { message: String },
    /// Dependency not found.
    DependencyNotFound { name: String },
    /// Version conflict between dependencies.
    VersionConflict {
        package: String,
        required: String,
        found: String,
    },
    /// Cyclic dependency detected.
    CyclicDependency { cycle: Vec<String> },
    /// Git error.
    Git { message: String },
    /// Package source error.
    Source { message: String },
    /// Cache error.
    Cache { message: String },
    /// Integrity check failed.
    IntegrityCheckFailed {
        package: String,
        expected: String,
        actual: String,
    },
    /// Unsupported source type.
    UnsupportedSource { source_type: String },
    /// Path traversal attempt.
    PathTraversal { path: PathBuf },
    /// Invalid URL.
    InvalidUrl { url: String, reason: String },
}

impl fmt::Display for PackageError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PackageError::Io { path, source } => {
                write!(f, "I/O error at '{}': {}", path.display(), source)
            }
            PackageError::Json { path, source } => {
                write!(f, "JSON error in '{}': {}", path.display(), source)
            }
            PackageError::Toml { path, source } => {
                write!(f, "TOML error in '{}': {}", path.display(), source)
            }
            PackageError::Serialization { source } => {
                write!(f, "serialization error: {}", source)
            }
            PackageError::InvalidManifest { message } => {
                write!(f, "invalid manifest: {}", message)
            }
            PackageError::InvalidLockfile { message } => {
                write!(f, "invalid lockfile: {}", message)
            }
            PackageError::DependencyNotFound { name } => {
                write!(f, "dependency '{}' not found", name)
            }
            PackageError::VersionConflict {
                package,
                required,
                found,
            } => {
                write!(
                    f,
                    "version conflict for '{}': required {}, found {}",
                    package, required, found
                )
            }
            PackageError::CyclicDependency { cycle } => {
                write!(f, "cyclic dependency detected: {}", cycle.join(" -> "))
            }
            PackageError::Git { message } => {
                write!(f, "git error: {}", message)
            }
            PackageError::Source { message } => {
                write!(f, "source error: {}", message)
            }
            PackageError::Cache { message } => {
                write!(f, "cache error: {}", message)
            }
            PackageError::IntegrityCheckFailed {
                package,
                expected,
                actual,
            } => {
                write!(
                    f,
                    "integrity check failed for '{}': expected {}, got {}",
                    package, expected, actual
                )
            }
            PackageError::UnsupportedSource { source_type } => {
                write!(f, "unsupported source type: {}", source_type)
            }
            PackageError::PathTraversal { path } => {
                write!(f, "path traversal attempt: {}", path.display())
            }
            PackageError::InvalidUrl { url, reason } => {
                write!(f, "invalid URL '{}': {}", url, reason)
            }
        }
    }
}

impl std::error::Error for PackageError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            PackageError::Io { source, .. } => Some(source),
            PackageError::Json { source, .. } => Some(source),
            PackageError::Toml { source, .. } => Some(source),
            PackageError::Serialization { source } => Some(source),
            _ => None,
        }
    }
}

impl From<io::Error> for PackageError {
    fn from(err: io::Error) -> Self {
        PackageError::Io {
            path: PathBuf::new(),
            source: err,
        }
    }
}

impl From<serde_json::Error> for PackageError {
    fn from(err: serde_json::Error) -> Self {
        PackageError::Json {
            path: PathBuf::new(),
            source: err,
        }
    }
}

impl From<toml::de::Error> for PackageError {
    fn from(err: toml::de::Error) -> Self {
        PackageError::Toml {
            path: PathBuf::new(),
            source: err,
        }
    }
}

impl From<toml::ser::Error> for PackageError {
    fn from(err: toml::ser::Error) -> Self {
        PackageError::Serialization { source: err }
    }
}

/// Result type for package manager operations.
pub type PackageResult<T> = std::result::Result<T, PackageError>;
