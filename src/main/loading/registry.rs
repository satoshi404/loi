//! Module registry and interface cache files.

use super::*;

pub(crate) fn load_program(
    source: &str,
    path: &Path,
    diagnostics: DiagnosticOptions,
) -> loi::Program {
    match parse_source_program(source, path) {
        Ok(program) => program,
        Err(error) => report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(
                error.message,
                frontend_span(error.line, error.column, error.end_column),
            ),
            diagnostics,
        ),
    }
}

/// A frontend span with an exact end for lex errors. Parser errors keep the
/// line-scan fallback used by the human renderer until they carry their own end.
pub(crate) fn frontend_span(line: usize, column: usize, end_column: Option<usize>) -> loi::Span {
    let span = loi::Span::new(line, column);
    match end_column {
        Some(end) => span.with_end_column(end),
        None => span,
    }
}

/// The position and message of the first lexer or parser error in one file.
/// Kept small because it is the `Err` type of the frontend pipeline.
pub(crate) struct FrontendError {
    pub(crate) message: String,
    pub(crate) line: usize,
    pub(crate) column: usize,
    pub(crate) end_column: Option<usize>,
}

/// Lex and parse one file, keeping the source position of the first frontend
/// error so the CLI can render it like every checker diagnostic.
pub(crate) fn parse_source_program(
    source: &str,
    path: &Path,
) -> Result<loi::Program, FrontendError> {
    let tokens =
        loi::tokenize(source, &path.display().to_string()).map_err(|error| FrontendError {
            message: error.message,
            line: error.line,
            column: error.column,
            end_column: Some(error.end_column),
        })?;
    loi::parse(tokens).map_err(|error| FrontendError {
        message: error.message,
        line: error.line,
        column: error.column,
        end_column: None,
    })
}

pub(crate) fn canonical_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

/// One loaded source file. Imports keep their aliases so the resolver can
/// tell which module a qualified name refers to.
pub(crate) struct LoadedModule {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) source: String,
    pub(crate) items: Vec<loi::Item>,
    /// `(alias, module id, re-exports its public items)` for each module import.
    pub(crate) imports: Vec<(String, usize, bool)>,
    /// `(local name, item, parent module id, span)` for `import module::item`.
    pub(crate) imported_items: Vec<(String, String, usize, loi::Span)>,
}

#[derive(Default)]
pub(crate) struct ModuleRegistry {
    pub(crate) modules: Vec<LoadedModule>,
    pub(crate) by_path: HashMap<PathBuf, usize>,
    /// Modules named directly on the command line. `loi build a.loi b.loi`
    /// compiles them as one unit, so they see each other's declarations
    /// without imports; anything reached through an import stays namespaced.
    pub(crate) roots: Vec<usize>,
    /// Persistent interface-cache directory for build invocations.
    pub(crate) cache_dir: Option<PathBuf>,
    /// Number of modules reconstructed from `.lmi` instead of parsed.
    pub(crate) parse_hits: usize,
    /// Number of modules that required a real lex/parse.
    pub(crate) parse_misses: usize,
}

pub(crate) fn module_name(path: &Path) -> String {
    path.file_stem()
        .and_then(|stem| stem.to_str())
        .unwrap_or("module")
        .to_string()
}

/// Cache directory that belongs to one build output. Keeping it next to the
/// manifest means `loi clean` removes it with the rest of the target artifacts
/// and two different outputs never share stale interfaces.
pub(crate) fn module_cache_dir(output: &Path) -> PathBuf {
    let mut path = output.as_os_str().to_os_string();
    path.push(".loi-cache");
    PathBuf::from(path)
}

/// One content-addressed `.lmi` path per canonical module path.
pub(crate) fn module_interface_cache_path(cache_dir: &Path, module_path: &Path) -> PathBuf {
    let key = hash_text(&canonical_key(module_path).to_string_lossy());
    cache_dir.join("lmi").join(format!("{key}.lmi"))
}

/// Persist every loaded module's compiled interface after fingerprints are
/// known. A failure to write the cache never fails the build: the next run
/// simply parses source again.
pub(crate) fn write_module_interfaces(
    cache_dir: &Path,
    modules: &[LoadedModule],
    fingerprints: &[ModuleFingerprint],
) {
    let by_path = fingerprints
        .iter()
        .map(|fingerprint| (canonical_key(&fingerprint.path), fingerprint))
        .collect::<HashMap<_, _>>();
    for module in modules {
        let Some(fingerprint) = by_path.get(&canonical_key(&module.path)) else {
            continue;
        };
        let dependencies = fingerprint
            .direct_deps
            .iter()
            .filter_map(|dep| {
                let fingerprint = by_path.get(&canonical_key(dep))?;
                Some(loi::modules::InterfaceDependency {
                    path: dep.to_string_lossy().to_string(),
                    interface_hash: fingerprint.interface_hash.clone(),
                })
            })
            .collect();
        let interface = loi::modules::ModuleInterface::new(
            module.name.clone(),
            fingerprint.source_hash.clone(),
            fingerprint.interface_hash.clone(),
            fingerprint.surface_hash.clone(),
            dependencies,
            module.items.clone(),
        );
        let path = module_interface_cache_path(cache_dir, &module.path);
        let _ = loi::modules::write_module_interface(&path, &interface);
    }
}
