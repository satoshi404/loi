//! Package cache management.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::SystemTime;

use crate::package::error::{PackageError, PackageResult as Result};

/// Package cache for storing fetched packages.
#[derive(Debug)]
pub struct PackageCache {
    root: PathBuf,
    git_dir: PathBuf,
    url_dir: PathBuf,
    worktrees_dir: PathBuf,
    index: CacheIndex,
}

#[derive(Debug, Default, serde::Serialize, serde::Deserialize)]
struct CacheIndex {
    packages: HashMap<String, CachedPackageInfo>,
    git_repos: HashMap<String, GitRepoInfo>,
    url_downloads: HashMap<String, UrlDownloadInfo>,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct CachedPackageInfo {
    name: String,
    version: String,
    source_kind: String,
    source_id: String,
    install_path: PathBuf,
    integrity: Option<String>,
    fetched_at: u64,
    last_used: u64,
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct GitRepoInfo {
    url: String,
    mirror_path: PathBuf,
    last_fetched: u64,
    refs: HashMap<String, String>, // ref -> commit
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
struct UrlDownloadInfo {
    url: String,
    cache_path: PathBuf,
    integrity: Option<String>,
    downloaded_at: u64,
}

impl PackageCache {
    /// Create a new package cache at the given directory.
    pub fn new(root: &Path) -> Result<Self> {
        fs::create_dir_all(root)?;

        let git_dir = root.join("git");
        let url_dir = root.join("url");
        let worktrees_dir = root.join("worktrees");
        let index_path = root.join("index.json");

        fs::create_dir_all(&git_dir)?;
        fs::create_dir_all(&url_dir)?;
        fs::create_dir_all(&worktrees_dir)?;

        let index = if index_path.exists() {
            let content = fs::read_to_string(&index_path)?;
            serde_json::from_str(&content).unwrap_or_default()
        } else {
            CacheIndex::default()
        };

        Ok(Self {
            root: root.to_path_buf(),
            git_dir,
            url_dir,
            worktrees_dir,
            index,
        })
    }

    /// Get the git cache directory for a URL.
    pub fn git_cache_dir(&self, url: &str) -> PathBuf {
        let hash = hash_url(url);
        self.git_dir.join(hash)
    }

    /// Get the worktree directory for a URL and revision.
    pub fn worktree_dir(&self, url: &str, rev: &str) -> PathBuf {
        let url_hash = hash_url(url);
        let rev_short = &rev[..rev.len().min(12)];
        self.worktrees_dir
            .join(format!("{}-{}", url_hash, rev_short))
    }

    /// Get the URL cache directory for a URL.
    pub fn url_cache_dir(&self, url: &str) -> PathBuf {
        let hash = hash_url(url);
        self.url_dir.join(hash)
    }

    /// Get the install directory for a package.
    pub fn install_dir(&self, name: &str, version: &str) -> PathBuf {
        self.root
            .join("installed")
            .join(format!("{}-{}", name, version))
    }

    /// Record a fetched package in the index.
    pub fn record_package(
        &mut self,
        name: &str,
        version: &str,
        source_kind: &str,
        source_id: &str,
        install_path: &Path,
        integrity: Option<String>,
    ) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let info = CachedPackageInfo {
            name: name.to_string(),
            version: version.to_string(),
            source_kind: source_kind.to_string(),
            source_id: source_id.to_string(),
            install_path: install_path.to_path_buf(),
            integrity,
            fetched_at: now,
            last_used: now,
        };

        self.index
            .packages
            .insert(format!("{}@{}", name, version), info);
    }

    /// Record a git repository.
    pub fn record_git_repo(&mut self, url: &str, mirror_path: &Path) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let info = GitRepoInfo {
            url: url.to_string(),
            mirror_path: mirror_path.to_path_buf(),
            last_fetched: now,
            refs: HashMap::new(),
        };

        self.index.git_repos.insert(url.to_string(), info);
    }

    /// Record a URL download.
    pub fn record_url_download(&mut self, url: &str, cache_path: &Path, integrity: Option<String>) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        let info = UrlDownloadInfo {
            url: url.to_string(),
            cache_path: cache_path.to_path_buf(),
            integrity,
            downloaded_at: now,
        };

        self.index.url_downloads.insert(url.to_string(), info);
    }

    /// Get the installed package path if it exists and is valid.
    pub fn get_installed(&self, name: &str, version: &str) -> Option<PathBuf> {
        let key = format!("{}@{}", name, version);
        if let Some(info) = self.index.packages.get(&key)
            && info.install_path.exists()
        {
            return Some(info.install_path.clone());
        }
        // The index is a convenience, not the source of truth: a package
        // installed by an older process (or after a partial index write) is
        // still reusable when its deterministic directory exists.
        let fallback = self.install_dir(name, version);
        fallback.is_dir().then_some(fallback)
    }

    /// Get the integrity hash of an installed package.
    pub fn get_installed_integrity(&self, name: &str, version: &str) -> Option<String> {
        let key = format!("{}@{}", name, version);
        self.index
            .packages
            .get(&key)
            .and_then(|info| info.integrity.clone())
    }

    /// Check if a package is already installed with the correct integrity.
    pub fn is_installed(&self, name: &str, version: &str, integrity: Option<&str>) -> bool {
        if let Some(info) = self.index.packages.get(&format!("{}@{}", name, version)) {
            if !info.install_path.exists() {
                return false;
            }
            if let Some(expected) = integrity {
                return info.integrity.as_deref() == Some(expected);
            }
            true
        } else {
            false
        }
    }

    /// Mark a package as used (update last_used timestamp).
    pub fn mark_used(&mut self, name: &str, version: &str) {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();

        if let Some(info) = self
            .index
            .packages
            .get_mut(&format!("{}@{}", name, version))
        {
            info.last_used = now;
        }
    }

    /// Remove a package from the cache.
    pub fn remove(&mut self, name: &str, version: &str) -> bool {
        let key = format!("{}@{}", name, version);
        if self.index.packages.remove(&key).is_some() {
            // Also remove the install directory if it exists
            let install_path = self.install_dir(name, version);
            let _ = fs::remove_dir_all(&install_path);
            true
        } else {
            false
        }
    }

    /// Clean unused packages older than the given duration.
    pub fn clean_unused(&mut self, max_age: std::time::Duration) -> Result<usize> {
        let now = SystemTime::now()
            .duration_since(SystemTime::UNIX_EPOCH)
            .unwrap_or_default()
            .as_secs();
        let cutoff = now.saturating_sub(max_age.as_secs());

        let to_remove: Vec<_> = self
            .index
            .packages
            .iter()
            .filter(|(_, info)| info.last_used < cutoff)
            .map(|(k, _)| k.clone())
            .collect();

        for key in &to_remove {
            self.index.packages.remove(key);
            // Parse name and version from key
            if let Some(at_pos) = key.rfind('@') {
                let name = &key[..at_pos];
                let version = &key[at_pos + 1..];
                let install_path = self.install_dir(name, version);
                let _ = fs::remove_dir_all(&install_path);
            }
        }

        self.save_index()?;
        Ok(to_remove.len())
    }

    /// Save the cache index to disk.
    fn save_index(&self) -> Result<()> {
        let index_path = self.root.join("index.json");
        let content = serde_json::to_string_pretty(&self.index)?;
        fs::write(&index_path, content).map_err(|e| PackageError::Io {
            path: index_path,
            source: e,
        })
    }

    /// Get cache statistics.
    pub fn stats(&self) -> CacheStats {
        let mut total_size = 0;
        let mut package_count = 0;

        for info in self.index.packages.values() {
            if info.install_path.exists() {
                package_count += 1;
                total_size += dir_size(&info.install_path).unwrap_or(0);
            }
        }

        for info in self.index.git_repos.values() {
            if info.mirror_path.exists() {
                total_size += dir_size(&info.mirror_path).unwrap_or(0);
            }
        }

        for info in self.index.url_downloads.values() {
            if info.cache_path.exists() {
                total_size += dir_size(&info.cache_path).unwrap_or(0);
            }
        }

        CacheStats {
            package_count,
            git_repo_count: self.index.git_repos.len(),
            url_download_count: self.index.url_downloads.len(),
            total_size_bytes: total_size,
        }
    }
}

#[derive(Debug, Clone)]
pub struct CacheStats {
    pub package_count: usize,
    pub git_repo_count: usize,
    pub url_download_count: usize,
    pub total_size_bytes: u64,
}

fn hash_url(url: &str) -> String {
    use sha2::{Digest, Sha256};
    let mut hasher = Sha256::new();
    hasher.update(url.as_bytes());
    format!("{:x}", hasher.finalize())[..16].to_string()
}

fn dir_size(path: &Path) -> Result<u64> {
    let mut size = 0;
    if path.is_file() {
        size += fs::metadata(path)?.len();
    } else if path.is_dir() {
        for entry in fs::read_dir(path)? {
            let entry = entry?;
            size += dir_size(&entry.path())?;
        }
    }
    Ok(size)
}

/// Drop implementation to save index on drop.
impl Drop for PackageCache {
    fn drop(&mut self) {
        let _ = self.save_index();
    }
}
