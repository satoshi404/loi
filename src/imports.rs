//! Deterministic import-to-file resolution.
//!
//! The loader and the linker's `extern flow` collector both use this module, so
//! a path import and a logical import cannot disagree about which file they
//! name. Logical paths are anchored to the nearest `stdlib/` directory found by
//! walking ancestors of the *importing file*: no implicit cwd lookup, manifest,
//! download or generated table. Callers may add explicit library roots, checked
//! after those ancestors in a fixed order, so a compiler installation can ship
//! its own `stdlib/` without making resolution depend on the process cwd.
//! `src/modules.rs` remains the only resolver of qualified names and
//! visibility; this module only chooses source files and local module names.

use std::fs;
use std::path::{Path, PathBuf};

use crate::ast::{ImportDecl, ImportGroupItem, ImportKind, ImportName, Span};
use crate::diagnostic::Diagnostic;

/// What an import declaration binds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ImportTarget {
    /// The whole file becomes a module namespace under `alias`.
    Module,
    /// Only `item` from the file at `path` is bound, under `alias`.
    Item(String),
}

/// One source file to load for an import declaration.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedImport {
    pub path: PathBuf,
    /// Local name bound by this import: a module alias, or the local name of an
    /// explicitly imported item.
    pub alias: String,
    /// Span of the alias lexeme, or of the name it replaces.
    pub alias_span: Span,
    /// Span of the whole import declaration.
    pub declaration_span: Span,
    /// `open import` re-exports the imported module's public items.
    pub public: bool,
    /// Whether this binds a namespace or a single item.
    pub target: ImportTarget,
}

/// Failure to map an import declaration to a source file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveError {
    UnknownPackage {
        name: String,
        span: Span,
        searched: Vec<PathBuf>,
    },
    UnknownModule {
        path: String,
        span: Span,
        file: PathBuf,
    },
}

impl ResolveError {
    pub fn into_diagnostic(self) -> Diagnostic {
        match self {
            Self::UnknownPackage {
                name,
                span,
                searched,
            } => {
                let searched = searched
                    .iter()
                    .map(|path| path.display().to_string())
                    .collect::<Vec<_>>()
                    .join(", ");
                Diagnostic::from_error(format!("unknown package '{name}'"), span)
                    .with_label(format!(
                        "expected 'stdlib/{name}.loi' or 'stdlib/{name}/' near the importing file"
                    ))
                    .with_help(format!(
                        "logical imports resolve from the nearest stdlib/ directory next to the importing file; searched: {searched}"
                    ))
            }
            Self::UnknownModule { path, span, file } => {
                Diagnostic::from_error(format!("unknown module '{path}'"), span)
                    .with_label(format!("expected file '{}'", file.display()))
                    .with_help("add the module file or use an explicit path import")
            }
        }
    }
}

/// Map one import declaration to every source file it loads.
///
/// A path import loads one file. A logical import loads either a package root
/// (`import std` → `stdlib/std.loi`) or one narrow module file; a grouped import
/// loads one file per item. Aliases are explicit overrides of the last path
/// segment.
///
/// A logical import whose module file does not exist falls back to importing a
/// single public item of its parent module: `import std::str::trim` with no
/// `stdlib/std/str/trim.loi` binds `trim`, not a namespace. The file form always
/// wins, so adding a module file never silently retargets an existing import of
/// an item with the same spelling.
pub fn resolve_import(
    import: &ImportDecl,
    from: &Path,
) -> Result<Vec<ResolvedImport>, ResolveError> {
    resolve_import_with(import, from, &[])
}

/// [`resolve_import`] with extra library roots checked after the ancestors of
/// `from`. Roots are directories that contain `<package>.loi` or `<package>/`,
/// and are tried in the order given. Project-local `stdlib/` directories always
/// win, so adding a root can never shadow declarations already visible to the
/// importing file. Nothing is searched implicitly.
pub fn resolve_import_with(
    import: &ImportDecl,
    from: &Path,
    extra_roots: &[PathBuf],
) -> Result<Vec<ResolvedImport>, ResolveError> {
    match &import.kind {
        ImportKind::Path { span, path, alias } => {
            let file = resolve_path(from, path);
            let (alias, alias_span) = match alias {
                Some(name) => (name.name.clone(), name.span),
                None => (module_name(&file), *span),
            };
            Ok(vec![resolved(
                import,
                file,
                alias,
                alias_span,
                ImportTarget::Module,
            )])
        }
        ImportKind::Logical { segments, alias } => {
            let (root, segments) = resolve_logical_root(from, segments, extra_roots)?;
            if segments.len() == 1 {
                let package = &segments[0];
                let flat = root.join(format!("{}.loi", package.name));
                let packaged = root.join(&package.name).join(format!("{}.loi", package.name));
                let file = if packaged.is_file() {
                    packaged
                } else {
                    require_file(&flat, package.name.clone(), package.span)?;
                    flat
                };
                let (alias, alias_span) = match alias {
                    Some(name) => (name.name.clone(), name.span),
                    None => (package.name.clone(), package.span),
                };
                return Ok(vec![resolved(
                    import,
                    file,
                    alias,
                    alias_span,
                    ImportTarget::Module,
                )]);
            }
            let last = segments.last().expect("logical import has segments");
            let file = logical_file(&root, &segments);
            if file.is_file() {
                let (alias, alias_span) = match alias {
                    Some(name) => (name.name.clone(), name.span),
                    None => (last.name.clone(), last.span),
                };
                return Ok(vec![resolved(
                    import,
                    file,
                    alias,
                    alias_span,
                    ImportTarget::Module,
                )]);
            }
            // No module file: import one public item of the parent module.
            // The parent must exist, otherwise this is a plain unknown path.
            let parent = logical_file(&root, &segments[..segments.len() - 1]);
            if !parent.is_file() {
                return Err(ResolveError::UnknownModule {
                    path: qualified(&segments),
                    span: last.span,
                    file,
                });
            }
            let item = last.name.clone();
            let (alias, alias_span) = match alias {
                Some(name) => (name.name.clone(), name.span),
                None => (item.clone(), last.span),
            };
            Ok(vec![resolved(
                import,
                parent,
                alias,
                alias_span,
                ImportTarget::Item(item),
            )])
        }
        ImportKind::Group { base, items } => {
            let (root, base) = resolve_logical_root(from, base, extra_roots)?;
            let mut resolved_imports = Vec::with_capacity(items.len());
            for item in items {
                let file = group_item_file(&root, &base, item);
                let (alias, alias_span) = match &item.alias {
                    Some(name) => (name.name.clone(), name.span),
                    None => (item.name.name.clone(), item.name.span),
                };
                if file.is_file() {
                    resolved_imports.push(resolved(
                        import,
                        file,
                        alias,
                        alias_span,
                        ImportTarget::Module,
                    ));
                    continue;
                }
                let parent = logical_file(&root, &base);
                if !parent.is_file() {
                    return Err(ResolveError::UnknownModule {
                        path: group_item_path(&base, item),
                        span: item.name.span,
                        file,
                    });
                }
                resolved_imports.push(resolved(
                    import,
                    parent,
                    alias,
                    alias_span,
                    ImportTarget::Item(item.name.name.clone()),
                ));
            }
            Ok(resolved_imports)
        }
    }
}

fn resolved(
    import: &ImportDecl,
    path: PathBuf,
    alias: String,
    alias_span: Span,
    target: ImportTarget,
) -> ResolvedImport {
    ResolvedImport {
        path,
        alias,
        alias_span,
        declaration_span: import.span,
        public: import.public,
        target,
    }
}

fn resolve_path(from: &Path, requested: &str) -> PathBuf {
    let path = Path::new(requested);
    if path.is_absolute() {
        path.to_path_buf()
    } else {
        // Keep the importing file's spelling for path imports so existing
        // diagnostics still point at `stdlib/os/time.loi`, not an absolute path.
        let joined = from.parent().unwrap_or_else(|| Path::new(".")).join(path);
        normalize_path(&joined)
    }
}

/// Normalize a filesystem path by collapsing `.` and `..` components without
/// requiring the file to exist (unlike `canonicalize`). This is needed on
/// Windows where `os error 3` occurs when opening paths that contain `..`.
fn normalize_path(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut components: Vec<Component<'_>> = Vec::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match components.last() {
                Some(Component::Normal(_)) => {
                    components.pop();
                }
                // Can't go above a root/prefix; keep leading `..` for relative paths.
                Some(Component::RootDir | Component::Prefix(_)) | Some(Component::CurDir) => {}
                Some(Component::ParentDir) | None => components.push(component),
            },
            other => components.push(other),
        }
    }

    let mut result = PathBuf::new();
    for component in components {
        result.push(component.as_os_str());
    }
    if result.as_os_str().is_empty() {
        result.push(".");
    }
    result
}

/// The nearest `stdlib/<package>` layout containing a source file.
///
/// This is the filesystem counterpart of logical import resolution: native
/// dependencies are discovered from the same package layout the loader uses,
/// never from the process cwd or an unrelated ancestor directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackageLayout {
    /// The `lib` directory, e.g. `/repo/lib`.
    pub root: PathBuf,
    /// The package directory immediately below `root`, e.g. `os`.
    pub name: String,
}

/// Find the `stdlib/<package>` layout containing `path`, if any.
pub fn package_layout(path: &Path) -> Option<PackageLayout> {
    let absolute = absolute_path(path);
    let mut dir = absolute.parent()?;
    loop {
        let lib = dir.join("stdlib");
        if let Ok(rest) = absolute.strip_prefix(&lib) {
            let mut components = rest.components();
            let package = components.next()?;
            // A file directly inside `stdlib/` is a flat module, not a package.
            if components.next().is_some()
                && let Some(name) = package.as_os_str().to_str()
            {
                return Some(PackageLayout {
                    root: lib,
                    name: name.to_string(),
                });
            }
        }
        let parent = dir.parent()?;
        if parent == dir {
            return None;
        }
        dir = parent;
    }
}

/// C source files that may provide an `extern flow` declared in `path`.
///
/// The shim beside the declaring module wins; a package-root shim and the
/// single manual wrapper `ffi_wrap.c` are the fallback. Candidates outside the
/// nearest `stdlib/<package>` layout are not considered, so selecting a target
/// can never depend on unrelated files.
pub fn shim_candidates(path: &Path) -> Vec<PathBuf> {
    shim_candidates_with(path, &[])
}

/// [`shim_candidates`] with explicit library roots, mirroring
/// [`resolve_import_with`]. A declaring file under an extra root contributes
/// that root's `<package>_shim.c` even when the directory is not named `lib`.
pub fn shim_candidates_with(path: &Path, extra_roots: &[PathBuf]) -> Vec<PathBuf> {
    let mut candidates = Vec::new();
    let mut push = |candidate: PathBuf| {
        let key = fs::canonicalize(&candidate).unwrap_or_else(|_| candidate.clone());
        let duplicate = candidates.iter().any(|existing: &PathBuf| {
            fs::canonicalize(existing).unwrap_or_else(|_| existing.clone()) == key
        });
        if !duplicate {
            candidates.push(candidate);
        }
    };
    if let Some(stem) = path.file_stem().and_then(|stem| stem.to_str()) {
        push(path.with_file_name(format!("{stem}_shim.c")));
    }
    if let Some(parent) = path.parent() {
        push(parent.join("ffi_wrap.c"));
    }
    if let Some(layout) = package_layout(path) {
        push(layout.root.join(format!("{}_shim.c", layout.name)));
        push(layout.root.join("ffi_wrap.c"));
    }
    let absolute = absolute_path(path);
    for root in extra_roots {
        let Ok(rest) = absolute.strip_prefix(absolute_path(root)) else {
            continue;
        };
        push(root.join("ffi_wrap.c"));
        let mut components = rest.components();
        let Some(package) = components.next() else {
            continue;
        };
        // A file directly inside the root is a flat module, not a package.
        if components.next().is_none() {
            continue;
        }
        if let Some(name) = package.as_os_str().to_str() {
            push(root.join(format!("{name}_shim.c")));
        }
    }
    candidates
}

fn absolute_path(path: &Path) -> PathBuf {
    let absolute = fs::canonicalize(path).unwrap_or_else(|_| {
        if path.is_absolute() {
            path.to_path_buf()
        } else {
            std::env::current_dir().unwrap_or_default().join(path)
        }
    });
    // Windows canonicalization returns an extended-length path (`\\?\C:\...`).
    // MinGW `cc` parses those backslashes as escapes and cannot open the file, so
    // shim candidates must keep the plain spelling before reaching the linker.
    strip_verbatim_prefix(absolute)
}

fn strip_verbatim_prefix(path: PathBuf) -> PathBuf {
    let text = path.as_os_str().to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{rest}"));
    }
    if let Some(rest) = text.strip_prefix(r"\\?\") {
        return PathBuf::from(rest);
    }
    path
}

/// Absolute directory containing the importing file, independent of cwd.
fn absolute_dir(from: &Path) -> PathBuf {
    let absolute = absolute_path(from);
    absolute.parent().unwrap_or(&absolute).to_path_buf()
}

/// The library root a logical import would use, without requiring a particular
/// module to exist. Editor queries use it to enumerate the modules of a package
/// through the same resolver that loads imports.
pub fn library_root(from: &Path, package: &str, extra_roots: &[PathBuf]) -> Option<PathBuf> {
    find_library_root(
        from,
        &ImportName {
            span: Span::default(),
            name: package.to_string(),
        },
        extra_roots,
    )
    .ok()
}

/// Locate a single module file by its logical name. Editor completions use it
/// for an unfinished `import module::` line; it follows the same ancestor and
/// extra-root search as `library_root`, but does not require a package
/// directory with that name.
pub fn module_file(from: &Path, name: &str, extra_roots: &[PathBuf]) -> Option<PathBuf> {
    let file = format!("{name}.loi");
    let mut dir = absolute_dir(from);
    loop {
        let lib = dir.join("stdlib");
        for candidate in [lib.join(&file), lib.join("std").join(&file)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
        let Some(parent) = dir.parent() else {
            break;
        };
        if parent == dir {
            break;
        }
        dir = parent.to_path_buf();
    }
    for root in extra_roots {
        for candidate in [root.join(&file), root.join("std").join(&file)] {
            if candidate.is_file() {
                return Some(candidate);
            }
        }
    }
    None
}

/// Resolve a logical import path such as `std::convert` to its module file.
/// This is the file form of the path built by `logical_file`, exposed for
/// editor completions on an unfinished `import std::convert::` line.
pub fn logical_module_file(
    from: &Path,
    segments: &[String],
    extra_roots: &[PathBuf],
) -> Option<PathBuf> {
    let first = segments.first()?;
    let root = find_library_root(
        from,
        &ImportName {
            span: Span::default(),
            name: first.clone(),
        },
        extra_roots,
    )
    .ok()?;
    let mut file = root.join(first);
    for segment in &segments[1..segments.len() - 1] {
        file.push(segment);
    }
    file.push(format!("{}.loi", segments.last()?));
    file.is_file().then_some(file)
}

fn find_library_root(
    from: &Path,
    package: &ImportName,
    extra_roots: &[PathBuf],
) -> Result<PathBuf, ResolveError> {
    let mut searched = Vec::new();
    let mut dir = absolute_dir(from);
    loop {
        // Nearest directory wins. Within the same directory prefer stdlib/
        // over vendor/ so names never silently resolve to vendor when a
        // stdlib package exists at the same level.
        for subdir in ["stdlib", "vendor"] {
            let lib = dir.join(subdir);
            searched.push(lib.clone());
            if has_package(&lib, &package.name) {
                return Ok(lib);
            }
        }
        let Some(parent) = dir.parent() else {
            break;
        };
        if parent == dir {
            break;
        }
        dir = parent.to_path_buf();
    }
    for root in extra_roots {
        if !searched.contains(root) {
            searched.push(root.clone());
        }
        if has_package(root, &package.name) {
            return Ok(root.clone());
        }
    }
    Err(ResolveError::UnknownPackage {
        name: package.name.clone(),
        span: package.span,
        searched,
    })
}

fn has_package(root: &Path, package: &str) -> bool {
    root.join(format!("{package}.loi")).is_file() || root.join(package).is_dir()
}

/// Resolve a logical import, supporting the explicit `vendor::pkg::...` root form.
///
/// - `import vendor::raylib as Raylib` is treated as package `raylib` inside the
///   nearest `vendor/` root (so `vendor/` becomes a logical root, as requested).
/// - `import std::fmt` / `import core::mem` keep the existing meaning: package is
///   the first segment inside `stdlib/` (or `vendor/` as a fallback root).
///
/// When a name exists in both stdlib and vendor at the same level, stdlib wins.
fn resolve_logical_root(
    from: &Path,
    segments: &[ImportName],
    extra_roots: &[PathBuf],
) -> Result<(PathBuf, Vec<ImportName>), ResolveError> {
    if segments.len() >= 2 && segments[0].name == "vendor" {
        // Explicit vendor root: `vendor::<pkg>` -> look for <pkg> inside vendor/ dirs.
        let pkg = &segments[1];
        let mut searched = Vec::new();
        let mut dir = absolute_dir(from);
        loop {
            let lib = dir.join("vendor");
            searched.push(lib.clone());
            if has_package(&lib, &pkg.name) {
                return Ok((lib, segments[1..].to_vec()));
            }
            let Some(parent) = dir.parent() else {
                break;
            };
            if parent == dir {
                break;
            }
            dir = parent.to_path_buf();
        }
        return Err(ResolveError::UnknownPackage {
            name: pkg.name.clone(),
            span: pkg.span,
            searched,
        });
    }
    if segments.len() >= 2 && segments[0].name == "stdlib" {
        // Explicit stdlib root alias.
        let pkg = &segments[1];
        let mut searched = Vec::new();
        let mut dir = absolute_dir(from);
        loop {
            let lib = dir.join("stdlib");
            searched.push(lib.clone());
            if has_package(&lib, &pkg.name) {
                return Ok((lib, segments[1..].to_vec()));
            }
            let Some(parent) = dir.parent() else {
                break;
            };
            if parent == dir {
                break;
            }
            dir = parent.to_path_buf();
        }
        // fall back to extra roots
        for root in extra_roots {
            if !searched.contains(root) {
                searched.push(root.clone());
            }
            if has_package(root, &pkg.name) {
                return Ok((root.clone(), segments[1..].to_vec()));
            }
        }
        return Err(ResolveError::UnknownPackage {
            name: pkg.name.clone(),
            span: pkg.span,
            searched,
        });
    }
    let root = find_library_root(from, &segments[0], extra_roots)?;
    Ok((root, segments.to_vec()))
}

fn logical_file(root: &Path, segments: &[ImportName]) -> PathBuf {
    // A single segment is the package root file (`stdlib/<pkg>.loi`). It may
    // also be a package directory (`vendor/<pkg>/<pkg>.loi`). A flat file
    // takes precedence over a package directory.
    if segments.len() == 1 {
        let name = &segments[0].name;
        let flat = root.join(format!("{name}.loi"));
        if flat.is_file() {
            return flat;
        }
        let packaged = root.join(name).join(format!("{name}.loi"));
        if packaged.is_file() {
            return packaged;
        }
        return flat;
    }
    let mut file = root.join(&segments[0].name);
    let last = segments.len() - 1;
    for segment in &segments[1..last] {
        file.push(&segment.name);
    }
    file.push(format!("{}.loi", segments[last].name));
    file
}

fn group_item_file(root: &Path, base: &[ImportName], item: &ImportGroupItem) -> PathBuf {
    let mut file = root.join(&base[0].name);
    for segment in &base[1..] {
        file.push(&segment.name);
    }
    file.push(format!("{}.loi", item.name.name));
    file
}

fn qualified(segments: &[ImportName]) -> String {
    segments
        .iter()
        .map(|segment| segment.name.as_str())
        .collect::<Vec<_>>()
        .join("::")
}

fn group_item_path(base: &[ImportName], item: &ImportGroupItem) -> String {
    format!("{}::{}", qualified(base), item.name.name)
}

fn require_file(file: &Path, name: String, span: Span) -> Result<(), ResolveError> {
    if file.is_file() {
        Ok(())
    } else {
        Err(ResolveError::UnknownModule {
            path: name,
            span,
            file: file.to_path_buf(),
        })
    }
}

fn module_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("module")
        .to_string()
}
