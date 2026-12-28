//! Loading modules, resolving imports and flattening.

use super::*;

/// Expand once for the build pipeline. Expansion errors are reported against
/// the primary file and stop the build like any other frontend error.
pub(crate) fn expand_for_build(
    program: &loi::Program,
    path: &Path,
    source: &str,
    diagnostics: DiagnosticOptions,
) -> loi::Program {
    match loi::expand::expand_program(program) {
        Ok(program) => program,
        Err(errors) => {
            report_diagnostics(path, source, &errors, diagnostics);
            process::exit(1);
        }
    }
}

/// Keep only import declarations for a tolerant parse of a half-typed buffer.
/// Line numbers are preserved so diagnostics and editor positions still line up,
/// and the declarations themselves are parsed by the real parser below.
pub(crate) fn import_only_source(source: &str) -> String {
    let mut out = String::with_capacity(source.len());
    let mut in_group = false;
    for segment in source.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\n', '\r']);
        let trimmed = line.trim_start();
        let keep =
            in_group || trimmed.starts_with("import ") || trimmed.starts_with("open import ");
        if keep {
            out.push_str(segment);
            let opens = line.matches('{').count();
            let closes = line.matches('}').count();
            if opens > closes {
                in_group = true;
            } else if closes >= opens {
                in_group = false;
            }
        } else if segment.ends_with('\n') {
            out.push('\n');
        }
    }
    out
}

/// Parse one file and recursively load its imports, registering each file once
/// by canonical path. `stack` holds the files currently being expanded, so a
/// re-import from an ancestor is reported as a cycle rather than deduplicated.
pub(crate) fn load_module(
    source: &str,
    path: &Path,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
    registry: &mut ModuleRegistry,
    stack: &mut Vec<PathBuf>,
    tolerant: bool,
) -> usize {
    let key = canonical_key(path);
    if let Some(&id) = registry.by_path.get(&key) {
        return id;
    }
    let id = register_module(source, path, diagnostics, registry, tolerant);

    let imports = registry.modules[id]
        .items
        .iter()
        .filter_map(|item| match item {
            loi::Item::Import(decl) => Some(decl.clone()),
            _ => None,
        })
        .collect::<Vec<_>>();
    let mut aliases = HashMap::new();
    aliases.insert(module_name(path), id);
    for import in imports {
        if loi::attributes::cfg_is_definitely_inactive(
            &import.attributes,
            loi::attributes::active_cfg(),
        ) {
            continue;
        }
        let targets = match loi::imports::resolve_import_with(&import, path, lib_dirs) {
            Ok(targets) => targets,
            Err(error) => {
                if tolerant {
                    continue;
                }
                report_one_diagnostic(path, source, error.into_diagnostic(), diagnostics)
            }
        };
        for target in targets {
            resolve_import_edge(
                path,
                source,
                diagnostics,
                lib_dirs,
                registry,
                &key,
                id,
                target,
                &mut aliases,
                stack,
                tolerant,
            );
        }
    }
    id
}

/// Parse a module once and register it in the registry, reusing the persistent
/// module interface cache when possible. `tolerant` marks an editor buffer.
pub(crate) fn register_module(
    source: &str,
    path: &Path,
    diagnostics: DiagnosticOptions,
    registry: &mut ModuleRegistry,
    tolerant: bool,
) -> usize {
    let key = canonical_key(path);
    let name = module_name(path);
    let source_hash = hash_text(source);
    // The persistent parser cache is only valid for real build inputs: a
    // tolerant editor buffer is half-typed and must never seed it.
    let cached_items = if tolerant {
        None
    } else {
        registry.cache_dir.as_ref().and_then(|cache_dir| {
            let interface_path = module_interface_cache_path(cache_dir, path);
            loi::modules::read_cached_module_interface(&interface_path, &name, &source_hash)
                .ok()
                .map(|interface| interface.items)
        })
    };
    let from_interface = cached_items.is_some();
    let items = match cached_items {
        Some(items) => items,
        None => {
            let program = if tolerant {
                parse_source_program(source, path).unwrap_or_else(|_| {
                    let imports = import_only_source(source);
                    parse_source_program(&imports, path)
                        .unwrap_or(loi::Program { items: Vec::new() })
                })
            } else {
                load_program(source, path, diagnostics)
            };
            program.items
        }
    };
    if from_interface {
        registry.parse_hits += 1;
    } else {
        registry.parse_misses += 1;
    }
    let id = registry.modules.len();
    registry.by_path.insert(key, id);
    registry.modules.push(LoadedModule {
        name,
        path: path.to_path_buf(),
        source: source.to_string(),
        items,
        imports: Vec::new(),
        imported_items: Vec::new(),
    });
    id
}

/// Load the child file of one resolved import and bind it in the importer.
#[allow(clippy::too_many_arguments)]
pub(crate) fn resolve_import_edge(
    path: &Path,
    source: &str,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
    registry: &mut ModuleRegistry,
    key: &Path,
    id: usize,
    target: loi::imports::ResolvedImport,
    aliases: &mut HashMap<String, usize>,
    stack: &mut Vec<PathBuf>,
    tolerant: bool,
) {
    // `open import` re-exports a module surface; a single item has no
    // surface of its own to re-export, so the combination is rejected
    // instead of inventing a partial module.
    if let loi::imports::ImportTarget::Item(item) = &target.target
        && target.public
    {
        if !tolerant {
            report_one_diagnostic(
                path,
                source,
                loi::Diagnostic::from_error(
                    format!("`open import` cannot re-export the single item '{item}'"),
                    target.declaration_span,
                )
                .with_label("item import marked `open`")
                .with_help("import the module instead: `import module`"),
                diagnostics,
            );
        }
        return;
    }
    let child = target.path.clone();
    let child_key = canonical_key(&child);
    if stack.contains(&child_key) {
        if tolerant {
            return;
        }
        report_one_diagnostic(
            path,
            source,
            loi::Diagnostic::from_error(
                format!("import cycle detected while loading '{}'", child.display()),
                target.declaration_span,
            )
            .with_label("this import returns to a file already being loaded"),
            diagnostics,
        );
    }
    let child_source = match fs::read_to_string(&child) {
        Ok(source) => source,
        Err(error) => {
            if tolerant {
                return;
            }
            eprintln!("loi: {}: {error}", child.display());
            process::exit(1);
        }
    };
    stack.push(key.to_path_buf());
    let module = load_module(
        &child_source,
        &child,
        diagnostics,
        lib_dirs,
        registry,
        stack,
        tolerant,
    );
    stack.pop();
    register_import_target(
        path,
        source,
        diagnostics,
        registry,
        id,
        target,
        module,
        aliases,
        tolerant,
    );
}

/// Bind a loaded import under its alias in the importing module.
#[allow(clippy::too_many_arguments)]
pub(crate) fn register_import_target(
    path: &Path,
    source: &str,
    diagnostics: DiagnosticOptions,
    registry: &mut ModuleRegistry,
    id: usize,
    target: loi::imports::ResolvedImport,
    module: usize,
    aliases: &mut HashMap<String, usize>,
    tolerant: bool,
) {
    match target.target {
        loi::imports::ImportTarget::Module => {
            if let Some(&existing) = aliases.get(&target.alias)
                && existing != module
                && !tolerant
            {
                report_one_diagnostic(
                    path,
                    source,
                    loi::Diagnostic::from_error(
                        format!("duplicate module alias '{}'", target.alias),
                        target.alias_span,
                    )
                    .with_label("this alias is already bound in this module"),
                    diagnostics,
                );
            }
            aliases.insert(target.alias.clone(), module);
            registry.modules[id]
                .imports
                .push((target.alias, module, target.public));
        }
        loi::imports::ImportTarget::Item(item) => {
            // An item binding is a local name, so it must not collide
            // with a module alias or with another item import.
            let clashes = aliases.contains_key(&target.alias)
                || registry.modules[id]
                    .imported_items
                    .iter()
                    .any(|(name, ..)| name == &target.alias);
            if clashes && !tolerant {
                report_one_diagnostic(
                    path,
                    source,
                    loi::Diagnostic::from_error(
                        format!("duplicate import name '{}'", target.alias),
                        target.alias_span,
                    )
                    .with_label("this name is already bound in this module")
                    .with_help(format!(
                        "bind the item under another name: `as {}",
                        target.alias
                    )),
                    diagnostics,
                );
            }
            registry.modules[id].imported_items.push((
                target.alias,
                item,
                module,
                target.alias_span,
            ));
        }
    }
}

/// Build the alias table for each module and the global declaration index used
/// by the resolver. Duplicate declaration names are kept so the checker can
/// report them; sealed checks only apply when a name has a single declaration.
pub(crate) fn build_resolution_context(
    registry: &ModuleRegistry,
) -> (Vec<ModuleView>, ResolutionContext) {
    let mut views = initial_module_views(registry);
    let direct = direct_module_exports(registry);
    let reexports = module_reexports(registry);

    // Unqualified visibility: the module itself plus everything it re-exports
    // through `open import`, transitively. Explicit item imports add one local
    // name each and never a namespace. Files listed together on the command
    // line are one compilation unit and see each other.
    for (id, module) in registry.modules.iter().enumerate() {
        views[id].open = reexports[id].clone();
        views[id].open.insert(id);
        if registry.roots.contains(&id) {
            views[id].open.extend(registry.roots.iter().copied());
        }
        for (local, item, parent, span) in &module.imported_items {
            views[id].items.insert(
                local.clone(),
                ItemBinding {
                    module: *parent,
                    item: item.clone(),
                    span: *span,
                },
            );
        }
    }

    let mut context = ResolutionContext::default();
    for (id, entries) in direct.iter().enumerate() {
        for export in entries {
            context
                .exports
                .entry(export.name.clone())
                .or_default()
                .push(export.clone());
        }
        for owner in &reexports[id] {
            for export in &direct[*owner] {
                if export.visibility == loi::ast::Visibility::Visible {
                    context
                        .exports
                        .entry(export.name.clone())
                        .or_default()
                        .push(ModuleExport {
                            module: id,
                            owner: *owner,
                            name: export.name.clone(),
                            visibility: export.visibility,
                            span: export.span,
                            return_type: export.return_type.clone(),
                        });
                }
            }
        }
    }
    (views, context)
}

/// Create one empty view per module with its local and import aliases bound.
pub(crate) fn initial_module_views(registry: &ModuleRegistry) -> Vec<ModuleView> {
    let mut views = registry
        .modules
        .iter()
        .map(|module| ModuleView {
            name: module.name.clone(),
            aliases: HashMap::new(),
            open: HashSet::new(),
            items: HashMap::new(),
        })
        .collect::<Vec<_>>();
    for (id, module) in registry.modules.iter().enumerate() {
        views[id].aliases.insert(module.name.clone(), id);
        for (alias, target, _) in &module.imports {
            views[id].aliases.insert(alias.clone(), *target);
        }
    }
    views
}

/// Direct declarations are the only definitions. Re-exports add lookup
/// entries to the importing module without creating a second declaration or
/// changing the C symbol owned by the defining module.
pub(crate) fn direct_module_exports(registry: &ModuleRegistry) -> Vec<Vec<ModuleExport>> {
    let mut direct: Vec<Vec<ModuleExport>> = vec![Vec::new(); registry.modules.len()];
    for (id, module) in registry.modules.iter().enumerate() {
        for item in &module.items {
            if let Some(name) = item.declared_name() {
                direct[id].push(ModuleExport {
                    module: id,
                    owner: id,
                    name: name.to_string(),
                    visibility: item.visibility(),
                    span: item.span(),
                    return_type: match item {
                        loi::Item::Function(decl) => match decl.return_type.as_ref() {
                            Some(loi::ast::Type::Named(name, _)) => {
                                Some(name.rsplit("::").next().unwrap_or(name).to_string())
                            }
                            _ => None,
                        },
                        _ => None,
                    },
                });
            }
        }
    }
    direct
}

/// Follow `open import` transitively so a package root can re-export another
/// package root while keeping the defining file as the single owner.
pub(crate) fn module_reexports(registry: &ModuleRegistry) -> Vec<HashSet<usize>> {
    let mut reexports: Vec<HashSet<usize>> = vec![HashSet::new(); registry.modules.len()];
    for (id, module) in registry.modules.iter().enumerate() {
        let mut reachable = HashSet::new();
        let mut work = module
            .imports
            .iter()
            .filter(|(_, _, public)| *public)
            .map(|(_, target, _)| *target)
            .collect::<Vec<_>>();
        while let Some(target) = work.pop() {
            if target == id || !reachable.insert(target) {
                continue;
            }
            for (_, nested, public) in &registry.modules[target].imports {
                if *public {
                    work.push(*nested);
                }
            }
        }
        reexports[id] = reachable;
    }
    reexports
}

/// Resolve every module's references and flatten the items into the single
/// program the checker and backend consume. Also returns the names each module
/// contributes, which multi-file builds use to decide what to define.
pub(crate) fn resolve_and_flatten(
    registry: &ModuleRegistry,
    diagnostics: DiagnosticOptions,
) -> (Vec<loi::Item>, HashMap<usize, Vec<String>>) {
    let (views, context) = build_resolution_context(registry);
    // The resolution context already encodes the real import graph. Once it is
    // built, every module can be resolved independently: no module mutates
    // another module's items or the shared tables. A scoped thread pool gives
    // deterministic output because results are collected back in registry
    // order, regardless of completion order.
    let resolved = std::thread::scope(|scope| {
        let handles = registry
            .modules
            .iter()
            .enumerate()
            .map(|(id, module)| {
                let views = &views;
                let context = &context;
                scope.spawn(move || {
                    let mut module_items = module.items.clone();
                    // An item import must name a public item of the module that
                    // was loaded for it. This check lives here because only the
                    // registry knows the paths, so the diagnostic can name the
                    // file it expected.
                    let mut binding_errors = Vec::new();
                    for (_local, item, parent, span) in &module.imported_items {
                        let declared = context.exports.get(item).is_some_and(|entries| {
                            entries.iter().any(|entry| {
                                entry.module == *parent
                                    && entry.visibility == loi::ast::Visibility::Visible
                            })
                        });
                        if declared {
                            continue;
                        }
                        let parent_name = &registry.modules[*parent].name;
                        let expected = registry.modules[*parent]
                            .path
                            .with_extension("")
                            .join(format!("{item}.loi"));
                        binding_errors.push(
                            loi::Diagnostic::from_error(
                                format!("unknown module '{parent_name}::{item}'"),
                                *span,
                            )
                            .with_label(format!("expected file '{}'", expected.display()))
                            .with_help(format!(
                                "there is no module file and module '{parent_name}' has no public item '{item}'"
                            )),
                        );
                    }
                    // Report every resolution error in the module, not just the
                    // first: a missing import usually hides several unresolved
                    // names at once.
                    let errors =
                        loi::modules::resolve_items(&mut module_items, id, views, context);
                    (id, binding_errors, errors, module_items)
                })
            })
            .collect::<Vec<_>>();
        handles
            .into_iter()
            .map(|handle| handle.join().expect("module resolver thread panicked"))
            .collect::<Vec<_>>()
    });

    let mut items = Vec::new();
    let mut names = HashMap::new();
    for (id, binding_errors, errors, module_items) in resolved {
        let module = &registry.modules[id];
        if !binding_errors.is_empty() {
            report_diagnostics(&module.path, &module.source, &binding_errors, diagnostics);
        }
        if !errors.is_empty() {
            report_diagnostics(&module.path, &module.source, &errors, diagnostics);
        }
        for item in module_items {
            if let loi::Item::Import(_) = item {
                continue;
            }
            if let Some(name) = item.declared_name() {
                names
                    .entry(id)
                    .or_insert_with(Vec::new)
                    .push(name.to_string());
            }
            items.push(item);
        }
    }
    (items, names)
}

/// Load a source file together with everything it imports. The first program
/// is the flattened unit the checker and backend consume; the second is the
/// primary file's own AST, which is the only source lint warnings may quote.
/// Also returns the source files (path, content) and per-module fingerprints.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ParseStats {
    pub(crate) hits: usize,
    pub(crate) misses: usize,
}

pub(crate) fn load_program_with_imports(
    source: &str,
    path: &Path,
    diagnostics: DiagnosticOptions,
    lib_dirs: &[PathBuf],
    tolerant: bool,
    cache_dir: Option<&Path>,
) -> (
    loi::Program,
    loi::Program,
    Vec<(PathBuf, String)>,
    Vec<ModuleFingerprint>,
    ParseStats,
) {
    let mut registry = ModuleRegistry::default();
    registry.cache_dir = cache_dir.map(Path::to_path_buf);
    let primary_id = load_module(
        source,
        path,
        diagnostics,
        lib_dirs,
        &mut registry,
        &mut Vec::new(),
        tolerant,
    );
    // Fingerprints must see the module's own declarations and imports before
    // flattening removes imports and mangles shared names.
    let fingerprints = compute_module_fingerprints(&registry.modules);
    if let Some(cache_dir) = cache_dir {
        write_module_interfaces(cache_dir, &registry.modules, &fingerprints);
    }
    let stats = ParseStats {
        hits: registry.parse_hits,
        misses: registry.parse_misses,
    };
    let (items, _) = resolve_and_flatten(&registry, diagnostics);
    let primary = loi::Program {
        items: registry.modules[primary_id].items.clone(),
    };
    // Collect source files from the registry for fingerprinting
    let sources: Vec<(PathBuf, String)> = registry
        .modules
        .iter()
        .map(|m| (m.path.clone(), m.source.clone()))
        .collect();
    (
        loi::Program { items },
        primary,
        sources,
        fingerprints,
        stats,
    )
}
