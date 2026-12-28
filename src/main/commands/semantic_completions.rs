//! Semantic completions shared by editors.
//!
//! Loads one tolerant view of the buffer through the compiler module loader so
//! completion and `semantic-info` see the same scope, aliases and bindings.

use super::*;

/// Library roots supplied by the editor plus the compiler installation root.
/// This keeps semantic queries independent of the document's directory while
/// still using the resolver's ordinary root precedence.
pub(crate) fn semantic_lib_dirs(lib_dirs: &[PathBuf]) -> Vec<PathBuf> {
    with_toolchain_lib_dirs(lib_dirs)
}

/// One tolerant load of an editor buffer through the compiler's own module
/// loader and resolver. Completion and `semantic-info` share this, so both see
/// exactly the scope, aliases, reexports and item bindings the checker sees.
pub(crate) struct SemanticModule {
    pub(crate) registry: ModuleRegistry,
    pub(crate) views: Vec<ModuleView>,
    pub(crate) context: ResolutionContext,
    pub(crate) primary: usize,
    pub(crate) roots: Vec<PathBuf>,
}

pub(crate) fn load_semantic_module(
    source: &str,
    path: &Path,
    lib_dirs: &[PathBuf],
) -> SemanticModule {
    let roots = semantic_lib_dirs(lib_dirs);
    let (lib_dirs, _package_build_config) = augment_lib_dirs_with_packages(lib_dirs, path);
    let patched = patch_incomplete_imports(source, path);
    let diagnostics = DiagnosticOptions {
        format: ErrorFormat::Human,
        color: ColorChoice::Never,
    };
    let mut registry = ModuleRegistry::default();
    let primary = load_module(
        &patched,
        path,
        diagnostics,
        &lib_dirs,
        &mut registry,
        &mut Vec::new(),
        true,
    );
    let (views, context) = build_resolution_context(&registry);
    SemanticModule {
        registry,
        views,
        context,
        primary,
        roots,
    }
}

/// Declarations a completion request may see: the current module first, then
/// every module it `open`-imports (where the nearest declaration wins).
pub(crate) fn visible_items(semantic: &SemanticModule) -> Vec<&loi::Item> {
    let mut items = semantic.registry.modules[semantic.primary]
        .items
        .iter()
        .collect::<Vec<_>>();
    let mut open = semantic.views[semantic.primary]
        .open
        .iter()
        .copied()
        .filter(|module| *module != semantic.primary)
        .collect::<Vec<_>>();
    open.sort_unstable();
    for module in open {
        items.extend(
            semantic.registry.modules[module]
                .items
                .iter()
                .filter(|item| item.visibility() == loi::ast::Visibility::Visible),
        );
    }
    items
}

/// Completion for a semantic position: fields after `.`, variants of a mark or
/// choice, `len` on slices, type names after `:`, and the parameters of the
/// flow whose call the cursor is in. `None` means the position is an ordinary
/// expression, handled by `semantic_completions`.
pub(crate) fn context_completions(
    declarations: &[&loi::Item],
    source: &str,
    line: usize,
    column: usize,
) -> Option<Vec<loi::CompletionItem>> {
    if let Some(items) = loi::member_completions(declarations, source, line, column) {
        return Some(items);
    }
    if let Some(items) = loi::type_completions(declarations, source, line, column) {
        return Some(items);
    }
    loi::argument_completions(declarations, source, line, column)
}

pub(crate) fn package_completions(
    path: &Path,
    segments: &[String],
    prefix: &str,
    lib_dirs: &[PathBuf],
) -> Vec<SemanticCompletion> {
    let Some(root) = loi::imports::library_root(path, &segments[0], lib_dirs) else {
        return Vec::new();
    };
    let mut dir = root.join(&segments[0]);
    for segment in &segments[1..] {
        dir.push(segment);
    }
    let mut items = Vec::new();
    let Ok(entries) = fs::read_dir(&dir) else {
        return items;
    };
    for entry in entries.flatten() {
        let file = entry.path();
        if !file.is_file() || file.extension().and_then(|ext| ext.to_str()) != Some("loi") {
            continue;
        }
        let Some(name) = file.file_stem().and_then(|stem| stem.to_str()) else {
            continue;
        };
        if !name.starts_with(prefix) {
            continue;
        }
        items.push(SemanticCompletion {
            label: name.to_string(),
            kind: 8,
            detail: "module".to_string(),
            documentation: String::new(),
            insert_text: name.to_string(),
            source: file.display().to_string(),
            signature: String::new(),
        });
    }
    items.sort_by(|a, b| a.label.cmp(&b.label));
    items
}

/// Complete `import module::` by loading the module the resolver finds and by
/// listing its visible exports. No module or function table is hardcoded.
pub(crate) fn module_completions(
    path: &Path,
    segments: &[String],
    prefix: &str,
    lib_dirs: &[PathBuf],
) -> Vec<SemanticCompletion> {
    let file = if segments.len() == 1 {
        loi::imports::module_file(path, &segments[0], lib_dirs)
    } else {
        loi::imports::logical_module_file(path, segments, lib_dirs)
    };
    let Some(file) = file else {
        return Vec::new();
    };
    let Ok(source) = fs::read_to_string(&file) else {
        return Vec::new();
    };
    let diagnostics = DiagnosticOptions {
        format: ErrorFormat::Human,
        color: ColorChoice::Never,
    };
    let mut registry = ModuleRegistry::default();
    let module = load_module(
        &source,
        &file,
        diagnostics,
        lib_dirs,
        &mut registry,
        &mut Vec::new(),
        true,
    );
    let (_, context) = build_resolution_context(&registry);
    export_completions(&registry, &context, module, prefix)
}

/// Build editor items from everything a module exports visibly.
pub(crate) fn export_completions(
    registry: &ModuleRegistry,
    context: &ResolutionContext,
    target: usize,
    prefix: &str,
) -> Vec<SemanticCompletion> {
    let mut names = context
        .exports
        .values()
        .flatten()
        .filter(|entry| entry.module == target && entry.visibility == loi::Visibility::Visible)
        .map(|entry| entry.name.clone())
        .collect::<Vec<_>>();
    names.sort();
    names.dedup();
    let mut items = Vec::new();
    for name in names {
        if !name.starts_with(prefix) {
            continue;
        }
        let export = context
            .exports
            .get(&name)
            .into_iter()
            .flatten()
            .filter(|entry| entry.module == target && entry.visibility == loi::Visibility::Visible)
            .min_by_key(|entry| entry.owner);
        let Some(export) = export else {
            continue;
        };
        let Some(item) = registry.modules.get(export.owner).and_then(|module| {
            module
                .items
                .iter()
                .find(|item| item.declared_name() == Some(&name))
        }) else {
            continue;
        };
        items.push(semantic_completion(registry, export.owner, &name, item));
    }
    items
}

/// Build one editor item from a declaration the resolver found.
pub(crate) fn semantic_completion(
    registry: &ModuleRegistry,
    owner: usize,
    label: &str,
    item: &loi::Item,
) -> SemanticCompletion {
    let module = &registry.modules[owner];
    let (detail, signature, _) = item_detail(item);
    SemanticCompletion {
        label: label.to_string(),
        kind: item_kind(item),
        detail,
        documentation: doc_comments(&module.source, item.span().line),
        insert_text: label.to_string(),
        source: module.path.display().to_string(),
        signature,
    }
}

/// Complete an unqualified name from the module's own scope: its declarations,
/// the items it imported explicitly, and the visible exports of the modules it
/// `open`ed. A plain `import module` never contributes unqualified names.
pub(crate) fn scope_completions(
    registry: &ModuleRegistry,
    views: &[ModuleView],
    context: &ResolutionContext,
    primary: usize,
    prefix: &str,
) -> Vec<SemanticCompletion> {
    let Some(view) = views.get(primary) else {
        return Vec::new();
    };
    let mut wanted: Vec<(String, usize, String)> = Vec::new();
    let mut seen = HashSet::new();
    for (local, name, parent, _) in &registry.modules[primary].imported_items {
        if !seen.insert(local.clone()) {
            continue;
        }
        let owner = context
            .exports
            .get(name)
            .into_iter()
            .flatten()
            .find(|entry| entry.module == *parent && entry.visibility == loi::Visibility::Visible)
            .map(|entry| entry.owner);
        if let Some(owner) = owner {
            wanted.push((local.clone(), owner, name.clone()));
        }
    }
    for item in &registry.modules[primary].items {
        if let Some(name) = item.declared_name()
            && seen.insert(name.to_string())
        {
            wanted.push((name.to_string(), primary, name.to_string()));
        }
    }
    let mut open = view
        .open
        .iter()
        .copied()
        .filter(|owner| *owner != primary)
        .collect::<Vec<_>>();
    open.sort_unstable();
    for owner in open {
        for item in &registry.modules[owner].items {
            if item.visibility() != loi::Visibility::Visible {
                continue;
            }
            if let Some(name) = item.declared_name()
                && seen.insert(name.to_string())
            {
                wanted.push((name.to_string(), owner, name.to_string()));
            }
        }
    }
    let mut items = Vec::new();
    for (label, owner, name) in wanted {
        if !label.starts_with(prefix) {
            continue;
        }
        let Some(item) = registry.modules.get(owner).and_then(|module| {
            module
                .items
                .iter()
                .find(|item| item.declared_name() == Some(name.as_str()))
        }) else {
            continue;
        };
        items.push(semantic_completion(registry, owner, &label, item));
    }
    items
}

pub(crate) fn semantic_completions(
    registry: &ModuleRegistry,
    primary: usize,
    views: &[ModuleView],
    context: &ResolutionContext,
    prefix_line: &str,
    path: &Path,
    lib_dirs: &[PathBuf],
) -> Vec<SemanticCompletion> {
    if let Some((segments, name)) = import_context(prefix_line) {
        let items = package_completions(path, &segments, &name, lib_dirs);
        if !items.is_empty() {
            return items;
        }
        return module_completions(path, &segments, &name, lib_dirs);
    }
    let Some((alias, name_prefix)) = qualified_before(prefix_line) else {
        let prefix = word_before(prefix_line);
        return scope_completions(registry, views, context, primary, &prefix);
    };
    let Some(target) = views.get(primary).and_then(|view| view.aliases.get(&alias)) else {
        return Vec::new();
    };
    export_completions(registry, context, *target, &name_prefix)
}

pub(crate) fn active_argument(text: &str) -> usize {
    let mut depth = 0usize;
    let mut active = 0usize;
    for ch in text.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            ',' if depth == 1 => active += 1,
            _ => {}
        }
    }
    active
}

pub(crate) fn location_json(path: &Path, span: loi::Span) -> String {
    let uri = format!("file://{}", path.display());
    let line = span.line.saturating_sub(1);
    let character = span.column.saturating_sub(1);
    format!(
        "{{\"uri\":{},\"range\":{{\"start\":{{\"line\":{line},\"character\":{character}}},\"end\":{{\"line\":{line},\"character\":{character}}}}}}}",
        json_string(&uri)
    )
}
