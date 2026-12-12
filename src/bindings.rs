//! Package-level C binding metadata (`bindings.json`).
//!
//! A package that wraps a C library ships a `bindings.json` next to its `.loi`
//! module. The build discovers that file from the modules it resolved, applies
//! the include directories, defines and compiler flags to every generated C
//! translation unit, and adds the package's shims and link inputs to the final
//! link. Programs therefore import `vendor/sdl2/sdl2.loi` without repeating
//! `--c-source`, `--cc-flag -I...` or `--cc-flag -l...` by hand.
//!
//! The metadata is deliberately build-only: it is never imported by a Loi
//! program and does not change the public `.lmi` contract.
//!
//! # Schema
//!
//! ```json
//! {
//!   "schema": 1,
//!   "package": "raylib",
//!   "headers": ["include/raylib.h"],
//!   "include_dirs": ["include"],
//!   "defines": ["RAYLIB_STATIC"],
//!   "shim": "raylib_shim.c",
//!   "source": { "kind": "vendored" },
//!   "link": {
//!     "kind": "static",
//!     "lib_dirs": ["lib"],
//!     "libs": ["raylib"],
//!     "archives": ["lib/libraylib.a"],
//!     "link_flags": ["-lm"]
//!   }
//! }
//! ```
//!
//! Paths are relative to the directory that contains `bindings.json`.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

/// Newest `bindings.json` schema this compiler understands.
pub const SCHEMA_VERSION: u32 = 1;

const FNV_OFFSET: u64 = 0xcbf2_9ce4_8422_2325;
const FNV_PRIME: u64 = 0x0000_0100_0000_01b3;

fn fnv_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(FNV_PRIME);
    }
}

fn fnv_text(hash: &mut u64, text: &str) {
    fnv_bytes(hash, text.as_bytes());
    *hash ^= 0;
    *hash = hash.wrapping_mul(FNV_PRIME);
}

/// The host target key used for `targets` overrides, e.g. `linux-x86_64`.
pub fn target_key() -> String {
    format!("{}-{}", std::env::consts::OS, std::env::consts::ARCH)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum SourceKind {
    #[default]
    Vendored,
    System,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, Default)]
#[serde(rename_all = "lowercase")]
pub enum LinkKind {
    #[default]
    Shared,
    Static,
    System,
    None,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct SourceSpec {
    #[serde(default)]
    pub kind: SourceKind,
    #[serde(default)]
    pub pkg_config: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct LinkSpec {
    /// `shared`, `static`, `system` or `none`. `None` means the package is
    /// header-only and contributes no linker inputs.
    #[serde(default)]
    pub kind: Option<LinkKind>,
    /// Libraries passed as `-l<name>`.
    #[serde(default)]
    pub libs: Vec<String>,
    /// Directories passed as `-L<dir>`.
    #[serde(default)]
    pub lib_dirs: Vec<String>,
    /// Explicit archives (`.a`) or objects. These are passed to the linker as
    /// paths, after the generated objects, which is what makes a static
    /// archive link work without a system `-l` name.
    #[serde(default)]
    pub archives: Vec<String>,
    /// Extra linker arguments, forwarded verbatim after libraries/archives.
    #[serde(default)]
    pub link_flags: Vec<String>,
    /// Extra compiler flags applied while compiling this package's shims and
    /// the generated program.
    #[serde(default)]
    pub cc_flags: Vec<String>,
    /// Reserved for `pkg-config` discovery. The build currently applies the
    /// explicit fields above; `pkg-config` probing lands with system discovery.
    #[serde(default)]
    pub pkg_config: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct TargetSpec {
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub include_dirs: Vec<String>,
    #[serde(default)]
    pub defines: Vec<String>,
    #[serde(default)]
    pub clang_flags: Vec<String>,
    #[serde(default)]
    pub cc_flags: Vec<String>,
    #[serde(default)]
    pub shim: Option<String>,
    #[serde(default)]
    pub shims: Vec<String>,
    #[serde(default)]
    pub link: Option<LinkSpec>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct GeneratedSpec {
    #[serde(default)]
    pub loi: Option<String>,
    #[serde(default)]
    pub shim: Option<String>,
    #[serde(default)]
    pub skipped: Option<String>,
    #[serde(default)]
    pub layout_check: Option<String>,
    #[serde(default)]
    pub symbol_check: Option<String>,
}

#[derive(Debug, Clone, Deserialize, Default)]
pub struct ProvenanceSpec {
    #[serde(default)]
    pub headers_sha256: Option<String>,
    #[serde(default)]
    pub clang: Option<String>,
    #[serde(default)]
    pub bindgen: Option<u32>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct BindingsFile {
    #[serde(default = "default_schema")]
    pub schema: u32,
    #[serde(default)]
    pub package: Option<String>,
    #[serde(default)]
    pub module: Option<String>,
    /// Headers used to generate the bindings. Their contents are folded into
    /// the binding hash, so editing a header invalidates build artifacts.
    #[serde(default)]
    pub headers: Vec<String>,
    #[serde(default)]
    pub include_dirs: Vec<String>,
    #[serde(default)]
    pub defines: Vec<String>,
    /// Header-name prefixes the generator keeps. Regeneration metadata only.
    #[serde(default)]
    pub prefixes: Vec<String>,
    /// clang flags used by the generator. Build metadata only.
    #[serde(default)]
    pub clang_flags: Vec<String>,
    #[serde(default)]
    pub cc_flags: Vec<String>,
    #[serde(default)]
    pub source: SourceSpec,
    #[serde(default)]
    pub link: LinkSpec,
    /// The one generated C shim, if the package needs one.
    #[serde(default)]
    pub shim: Option<String>,
    /// Additional shims, for packages that split the surface.
    #[serde(default)]
    pub shims: Vec<String>,
    #[serde(default)]
    pub targets: BTreeMap<String, TargetSpec>,
    #[serde(default)]
    pub generated: GeneratedSpec,
    #[serde(default)]
    pub provenance: ProvenanceSpec,
    #[serde(default)]
    pub tests: Vec<String>,
}

fn default_schema() -> u32 {
    SCHEMA_VERSION
}

impl BindingsFile {
    /// Apply the host's `targets` overrides to a copy of the defaults. Broad
    /// OS keys are merged first, then the exact `<os>-<arch>` key.
    pub fn merged_for_target(&self, target_key: &str) -> Self {
        let mut merged = self.clone();
        let os = std::env::consts::OS;
        for key in [os, target_key] {
            let Some(target) = self.targets.get(key) else {
                continue;
            };
            merged.headers.extend(target.headers.iter().cloned());
            merged
                .include_dirs
                .extend(target.include_dirs.iter().cloned());
            merged.defines.extend(target.defines.iter().cloned());
            merged
                .clang_flags
                .extend(target.clang_flags.iter().cloned());
            merged.cc_flags.extend(target.cc_flags.iter().cloned());
            if let Some(shim) = &target.shim {
                merged.shim.get_or_insert_with(|| shim.clone());
            }
            merged.shims.extend(target.shims.iter().cloned());
            if let Some(extra) = &target.link {
                merge_link(&mut merged.link, extra);
            }
        }
        merged
    }
}

/// One discovered package, kept for the build manifest and diagnostics.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BindingPackage {
    /// The `bindings.json` that was read.
    pub manifest: PathBuf,
    /// The package directory all relative paths are anchored to.
    pub directory: PathBuf,
    /// Display name, from the metadata or the directory name.
    pub package: String,
    /// Content hash of the metadata and its referenced headers/shims.
    pub hash: String,
}

/// Merged binding configuration for one build.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct BindingSet {
    pub packages: Vec<BindingPackage>,
    pub include_dirs: Vec<PathBuf>,
    pub defines: Vec<String>,
    pub cc_flags: Vec<String>,
    pub lib_dirs: Vec<PathBuf>,
    pub libs: Vec<String>,
    pub archives: Vec<PathBuf>,
    pub link_flags: Vec<String>,
    /// C shims that must be compiled and linked with the program.
    pub shims: Vec<PathBuf>,
}

impl BindingSet {
    pub fn is_empty(&self) -> bool {
        self.packages.is_empty()
    }

    /// Flags for compiling generated C and the package shims. Link inputs are
    /// deliberately absent: a `-l` or an archive must follow the objects.
    pub fn compile_flags(&self) -> Vec<String> {
        let mut flags = Vec::new();
        for dir in &self.include_dirs {
            flags.push("-I".to_string());
            flags.push(dir.display().to_string());
        }
        for define in &self.defines {
            flags.push(format!("-D{define}"));
        }
        flags.extend(self.cc_flags.iter().cloned());
        flags
    }

    /// Linker inputs, in the order they must follow the generated objects.
    pub fn link_inputs(&self) -> Vec<String> {
        let mut inputs = Vec::new();
        for dir in &self.lib_dirs {
            inputs.push("-L".to_string());
            inputs.push(dir.display().to_string());
        }
        for lib in &self.libs {
            inputs.push(format!("-l{lib}"));
        }
        for archive in &self.archives {
            inputs.push(archive.display().to_string());
        }
        inputs.extend(self.link_flags.iter().cloned());
        inputs
    }

    /// A stable digest of the package metadata and the resolved flags. The
    /// build folds it into `config_hash`, so changing a `bindings.json` flag
    /// invalidates cached objects and re-runs the linker.
    pub fn digest(&self) -> String {
        if self.packages.is_empty() {
            return String::new();
        }
        let mut hash = FNV_OFFSET;
        for package in &self.packages {
            fnv_text(&mut hash, &package.manifest.display().to_string());
            fnv_text(&mut hash, &package.hash);
        }
        for flag in self.compile_flags() {
            fnv_text(&mut hash, &flag);
        }
        for input in self.link_inputs() {
            fnv_text(&mut hash, &input);
        }
        format!("{hash:016x}")
    }

    /// Discover every `bindings.json` reachable from the source modules that
    /// this build actually loaded.
    pub fn discover(modules: &[PathBuf], lib_dirs: &[PathBuf]) -> Result<Self, String> {
        let mut manifests: BTreeMap<PathBuf, PathBuf> = BTreeMap::new();
        for module in modules {
            for directory in candidate_directories(module, lib_dirs) {
                let manifest = directory.join("bindings.json");
                if manifest.is_file() {
                    let key = canonical(&manifest);
                    manifests.entry(key).or_insert(directory);
                }
            }
        }

        let mut set = BindingSet::default();
        for (manifest, directory) in manifests {
            let loaded = BindingPackage::load(&manifest, &directory)?;
            let target_key = target_key();
            set.apply(&loaded.file, &directory, &target_key)?;
            set.packages.push(loaded.package);
        }
        Ok(set)
    }

    fn apply(
        &mut self,
        file: &BindingsFile,
        directory: &Path,
        target_key: &str,
    ) -> Result<(), String> {
        let file = file.merged_for_target(target_key);
        for dir in &file.include_dirs {
            push_unique_path(&mut self.include_dirs, resolve(directory, dir));
        }
        for define in &file.defines {
            push_unique(&mut self.defines, define.clone());
        }
        if let Some(shim) = &file.shim {
            push_unique_path(&mut self.shims, resolve(directory, shim));
        }
        for shim in &file.shims {
            push_unique_path(&mut self.shims, resolve(directory, shim));
        }
        // Compiler flags have no path semantics; keep their declaration order.
        self.cc_flags.extend(file.cc_flags.iter().cloned());

        let kind = file.link.kind.unwrap_or_default();
        if kind != LinkKind::None {
            for dir in &file.link.lib_dirs {
                push_unique_path(&mut self.lib_dirs, resolve(directory, dir));
            }
            for lib in &file.link.libs {
                push_unique(&mut self.libs, lib.clone());
            }
            for archive in &file.link.archives {
                push_unique_path(&mut self.archives, resolve(directory, archive));
            }
            self.link_flags.extend(file.link.link_flags.iter().cloned());
            self.cc_flags.extend(file.link.cc_flags.iter().cloned());
        }
        Ok(())
    }
}

fn merge_link(base: &mut LinkSpec, extra: &LinkSpec) {
    if extra.kind.is_some() {
        base.kind = extra.kind;
    }
    base.libs.extend(extra.libs.iter().cloned());
    base.lib_dirs.extend(extra.lib_dirs.iter().cloned());
    base.archives.extend(extra.archives.iter().cloned());
    base.link_flags.extend(extra.link_flags.iter().cloned());
    base.cc_flags.extend(extra.cc_flags.iter().cloned());
    if extra.pkg_config.is_some() {
        base.pkg_config = extra.pkg_config.clone();
    }
}

/// Read one package manifest. `loi bind` uses this to regenerate the tracked
/// `.loi`, shim and skip report from the metadata.
pub fn load_manifest(manifest: &Path) -> Result<LoadedBindings, String> {
    let directory = manifest
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    BindingPackage::load(manifest, &directory)
}

impl BindingPackage {
    fn load(manifest: &Path, directory: &Path) -> Result<LoadedBindings, String> {
        let text = fs::read_to_string(manifest)
            .map_err(|error| format!("{}: {error}", manifest.display()))?;
        let file: BindingsFile = serde_json::from_str(&text).map_err(|error| {
            format!("{}: invalid bindings metadata: {error}", manifest.display())
        })?;
        if file.schema > SCHEMA_VERSION {
            return Err(format!(
                "{}: bindings schema {} is newer than this compiler supports ({SCHEMA_VERSION})",
                manifest.display(),
                file.schema
            ));
        }

        let mut hash = FNV_OFFSET;
        fnv_text(&mut hash, &text);
        let mut referenced = file.headers.clone();
        if let Some(shim) = &file.shim {
            referenced.push(shim.clone());
        }
        referenced.extend(file.shims.iter().cloned());
        for path in referenced {
            let path = resolve(directory, &path);
            if let Ok(bytes) = fs::read(&path) {
                fnv_text(&mut hash, &path.display().to_string());
                fnv_bytes(&mut hash, &bytes);
            }
        }

        let package = file
            .package
            .clone()
            .or_else(|| file.module.clone())
            .or_else(|| {
                directory
                    .file_name()
                    .and_then(|name| name.to_str())
                    .map(ToOwned::to_owned)
            })
            .unwrap_or_else(|| "binding".to_string());
        let record = BindingPackage {
            manifest: manifest.to_path_buf(),
            directory: directory.to_path_buf(),
            package,
            hash: format!("{hash:016x}"),
        };
        Ok(LoadedBindings {
            file,
            package: record,
        })
    }
}

/// A parsed `bindings.json` plus the record the build stores.
#[derive(Debug, Clone)]
pub struct LoadedBindings {
    pub file: BindingsFile,
    pub package: BindingPackage,
}

fn candidate_directories(module: &Path, lib_dirs: &[PathBuf]) -> Vec<PathBuf> {
    let mut directories = Vec::new();
    if let Some(parent) = module.parent() {
        push_unique_path(&mut directories, parent.to_path_buf());
    }
    if let Some(layout) = crate::imports::package_layout(module) {
        push_unique_path(&mut directories, layout.root.join(layout.name));
    }
    let absolute = canonical(module);
    for root in lib_dirs {
        let absolute_root = canonical(root);
        let Ok(rest) = absolute.strip_prefix(&absolute_root) else {
            continue;
        };
        let mut components = rest.components();
        let Some(first) = components.next() else {
            continue;
        };
        // A file directly in a library root is a flat module, not a package.
        if components.next().is_none() {
            continue;
        }
        push_unique_path(&mut directories, absolute_root.join(first));
        // A package may keep its modules under `src/` or `lib/` while shipping
        // `bindings.json` at its root. The root itself is therefore a binding
        // candidate whenever the module is nested.
        push_unique_path(&mut directories, absolute_root);
    }
    directories
}

fn resolve(directory: &Path, path: &str) -> PathBuf {
    let path = Path::new(path);
    let resolved = if path.is_absolute() {
        path.to_path_buf()
    } else {
        directory.join(path)
    };
    canonical(&resolved)
}

fn canonical(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

fn push_unique(values: &mut Vec<String>, value: String) {
    if !values.iter().any(|existing| existing == &value) {
        values.push(value);
    }
}

fn push_unique_path(values: &mut Vec<PathBuf>, value: PathBuf) {
    if !values.iter().any(|existing| existing == &value) {
        values.push(value);
    }
}
