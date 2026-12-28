//! Completion and lsp-info for editors.

use super::*;

/// Print completion candidates for a 1-based cursor position as compact JSON.
/// Completion runs on the raw source, so an unfinished buffer still yields
/// candidates and never emits compiler diagnostics into the editor's log. The
/// semantic pass uses the same loader, `ModuleView` scope and export index as
/// `check`, `build` and `semantic-info`; lexical candidates (keywords,
/// intrinsics and locals) are merged in as a fallback for incomplete code.
pub(crate) fn complete_source(source: &str, path: &Path, line: usize, column: usize, lib_dirs: &[PathBuf]) {
    let (lib_dirs, _package_build_config) = augment_lib_dirs_with_packages(lib_dirs, path);
    let lexical = loi::completions(source, &path.display().to_string(), line, column);
    let semantic = load_semantic_module(source, path, &lib_dirs);
    let declarations = visible_items(&semantic);
    if let Some(items) = context_completions(&declarations, source, line, column) {
        println!("{}", loi::completions_to_json(&items));
        return;
    }
    let prefix_line = prefix_to_column(source_line(source, line), column);
    let mut module_items = semantic_completions(
        &semantic.registry,
        semantic.primary,
        &semantic.views,
        &semantic.context,
        &prefix_line,
        path,
        &semantic.roots,
    );
    if import_context(&prefix_line).is_none() && qualified_before(&prefix_line).is_none() {
        let mut bindings = loi::scope_bindings(&declarations, source, line, column)
            .into_iter()
            .map(as_completion)
            .collect::<Vec<_>>();
        bindings.append(&mut module_items);
        module_items = bindings;
    }
    let mut seen = HashSet::new();
    let mut items = Vec::new();
    for item in module_items {
        if seen.insert(item.label.clone()) {
            items.push(item);
        }
    }
    for item in lexical {
        if !seen.insert(item.label.clone()) {
            continue;
        }
        items.push(SemanticCompletion {
            label: item.label.clone(),
            kind: item.kind,
            detail: item.detail,
            documentation: String::new(),
            insert_text: item.label,
            source: path.display().to_string(),
            signature: String::new(),
        });
    }
    items.sort_by(|left, right| (left.kind, &left.label).cmp(&(right.kind, &right.label)));
    // Truncate to 50, but prioritize keywords (kind 14) within the limit
    let mut truncated = Vec::new();
    let mut keyword_count = 0;
    for item in items {
        if item.kind == 14 && keyword_count < 35 {
            truncated.push(item);
            keyword_count += 1;
        } else if truncated.len() < 50 {
            truncated.push(item);
        }
    }
    let mut items = truncated;
    // The document path is not part of the answer, and leaving it in would make
    // identical buffers in different directories produce different JSON.
    let document = path.display().to_string();
    for item in &mut items {
        if item.source == document {
            item.source.clear();
        }
    }
    println!("{}", completion_summary_json(&items));
}

/// Print a ready-to-use LSP result for editor queries.
/// Like completion, this reads the raw buffer so an incomplete document still
/// answers editor requests without emitting compiler diagnostics.
pub(crate) fn lsp_info_source(
    source: &str,
    path: &Path,
    line: usize,
    column: usize,
    uri: &str,
    kind: loi::InfoKind,
    new_name: &str,
) {
    print!(
        "{}",
        loi::lsp_info_json(
            source,
            &path.display().to_string(),
            line,
            column,
            uri,
            kind,
            new_name
        )
    );
    let _ = std::io::stdout().flush();
}

#[derive(Clone, Debug)]
pub(crate) struct SemanticCompletion {
    pub(crate) label: String,
    pub(crate) kind: u8,
    pub(crate) detail: String,
    pub(crate) documentation: String,
    pub(crate) insert_text: String,
    pub(crate) source: String,
    pub(crate) signature: String,
}

pub(crate) fn json_escape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            character if character.is_control() => {
                out.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => out.push(character),
        }
    }
    out
}

pub(crate) fn json_string(value: &str) -> String {
    format!("\"{}\"", json_escape(value))
}

pub(crate) fn source_line(source: &str, line: usize) -> &str {
    source.lines().nth(line.saturating_sub(1)).unwrap_or("")
}

pub(crate) fn prefix_to_column(line: &str, column: usize) -> String {
    let chars = line.chars().collect::<Vec<_>>();
    let end = column.saturating_sub(1).min(chars.len());
    chars[..end].iter().collect()
}

pub(crate) fn is_ident_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

pub(crate) fn word_before(text: &str) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    let mut start = chars.len();
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    chars[start..].iter().collect()
}

/// Return `(alias, prefix)` for `alias::prefix` immediately before the cursor.
pub(crate) fn qualified_before(text: &str) -> Option<(String, String)> {
    if let Some(head) = text.strip_suffix("::") {
        let alias = word_before(head);
        if alias.is_empty() {
            return None;
        }
        return Some((alias, String::new()));
    }
    let item = word_before(text);
    if item.is_empty() {
        return None;
    }
    let head = &text[..text.len() - item.len()];
    let alias_head = head.strip_suffix("::")?;
    let alias = word_before(alias_head);
    if alias.is_empty() {
        return None;
    }
    Some((alias, item))
}

/// Like `qualified_before`, but resolves the full identifier under the cursor
/// instead of only the prefix typed so far.
pub(crate) fn qualified_at(text: &str, column: usize) -> Option<(String, String)> {
    let chars = text.chars().collect::<Vec<_>>();
    let index = column.saturating_sub(1).min(chars.len());
    let mut start = index;
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    let mut end = index;
    while end < chars.len() && is_ident_char(chars[end]) {
        end += 1;
    }
    if start == end {
        return qualified_before(text);
    }
    let name = chars[start..end].iter().collect::<String>();
    let byte_start = chars[..start].iter().map(|ch| ch.len_utf8()).sum::<usize>();
    let head = text.get(..byte_start)?;
    let alias_head = head.strip_suffix("::")?;
    let alias = word_before(alias_head);
    if alias.is_empty() {
        return None;
    }
    Some((alias, name))
}

/// Return the import base segments and current item prefix while the user is
/// typing `import pkg::`, `import pkg::pre`, or a grouped import.
pub(crate) fn import_context(text: &str) -> Option<(Vec<String>, String)> {
    let trimmed = text.trim_start();
    // `open import` is the explicit re-export form, but the completion engine
    // must read the same module path for both spellings.
    let trimmed = trimmed.strip_prefix("open ").unwrap_or(trimmed);
    let rest = trimmed.strip_prefix("import")?.trim_start();
    if let Some(open_brace) = rest.rfind('{') {
        let base = rest[..open_brace].trim().trim_end_matches("::");
        let inside = rest[open_brace + 1..].split('}').next().unwrap_or("");
        let last = inside.rsplit(',').next().unwrap_or("").trim();
        let name = last.split_whitespace().next().unwrap_or("").to_string();
        let segments = base
            .split("::")
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect::<Vec<_>>();
        if segments.is_empty() {
            return None;
        }
        return Some((segments, name));
    }
    let (base, name) = rest.rsplit_once("::")?;
    let name = name.split_whitespace().next().unwrap_or("").to_string();
    let segments = base
        .trim()
        .split("::")
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .map(str::to_string)
        .collect::<Vec<_>>();
    if segments.is_empty() {
        return None;
    }
    Some((segments, name))
}

/// Complete an unfinished import line by appending a placeholder segment. The
/// tolerant loader skips the import because that file does not exist, while the
/// rest of the module graph stays real.
pub(crate) fn patch_incomplete_imports(source: &str, path: &Path) -> String {
    if parse_source_program(source, path).is_ok() {
        return source.to_string();
    }
    let mut out = String::with_capacity(source.len() + 32);
    for segment in source.split_inclusive('\n') {
        let line = segment.trim_end_matches(['\n', '\r']);
        let trailing = &segment[line.len()..];
        let trimmed = line.trim_start();
        let is_import = trimmed.starts_with("import ") || trimmed.starts_with("open import ");
        if is_import && line.trim_end().ends_with("::") {
            out.push_str(line);
            out.push_str("__loi_editor_incomplete__");
            out.push_str(trailing);
        } else {
            out.push_str(segment);
        }
    }
    out
}

pub(crate) fn item_kind(item: &loi::Item) -> u8 {
    match item {
        loi::Item::Function(_) => 3,
        loi::Item::Global(_) => 5,
        loi::Item::Interface(_) | loi::Item::Opaque(_) => 7,
        loi::Item::Mark(_) | loi::Item::Choice(_) => 12,
        loi::Item::Import(_) => 8,
    }
}

pub(crate) fn doc_comments(source: &str, line: usize) -> String {
    let lines = source.lines().collect::<Vec<_>>();
    let end = line.saturating_sub(1).min(lines.len());
    let mut start = end;
    while start > 0 && lines[start - 1].trim_start().starts_with("///") {
        start -= 1;
    }
    let mut docs = Vec::new();
    for text in &lines[start..end] {
        if let Some(rest) = text.trim_start().strip_prefix("///") {
            docs.push(rest.trim().to_string());
        }
    }
    docs.join("\n")
}

pub(crate) fn type_text(ty: &loi::Type) -> String {
    loi::pretty::format_type(ty)
}

pub(crate) fn direction_text(direction: loi::Direction) -> &'static str {
    match direction {
        loi::Direction::In => "<-",
        loi::Direction::Out => "->",
        loi::Direction::Inout => "<->",
    }
}

pub(crate) fn function_detail(decl: &loi::FunctionDecl) -> (String, String, Vec<String>) {
    let visibility = if decl.visibility == loi::Visibility::Visible {
        "open"
    } else {
        "sealed"
    };
    let type_params = decl
        .type_params
        .iter()
        .map(|param| param.name.clone())
        .collect::<Vec<_>>()
        .join(", ");
    let suffix = if type_params.is_empty() {
        String::new()
    } else {
        format!("<{type_params}>")
    };
    let mut detail = format!("{visibility} flow {}{}", decl.name, suffix);
    let mut params = Vec::new();
    let mut signature_params = Vec::new();
    for param in &decl.params {
        let rendered = format!(
            "{} {}: {}{}",
            direction_text(param.direction),
            param.name,
            type_text(&param.ty),
            if param.variadic { "..." } else { "" }
        );
        detail.push('\n');
        detail.push_str("    ");
        detail.push_str(&rendered);
        params.push(rendered);
        signature_params.push(format!(
            "{} {}: {}",
            direction_text(param.direction),
            param.name,
            type_text(&param.ty)
        ));
    }
    let result = decl.return_type.as_ref().map(type_text);
    if let Some(result) = &result {
        detail.push_str("\n    => ");
        detail.push_str(result);
    }
    let signature = format!(
        "{}({}){}",
        decl.name,
        signature_params.join(", "),
        result
            .map(|value| format!(" => {value}"))
            .unwrap_or_default()
    );
    (detail, signature, params)
}

pub(crate) fn item_detail(item: &loi::Item) -> (String, String, Vec<String>) {
    match item {
        loi::Item::Function(decl) => function_detail(decl),
        _ => {
            let visibility = if item.visibility() == loi::Visibility::Visible {
                "open"
            } else {
                "sealed"
            };
            let name = item.declared_name().unwrap_or("");
            let detail = match item {
                loi::Item::Global(decl) => match &decl.ty {
                    Some(ty) => format!("{visibility} let {name}: {}", type_text(ty)),
                    None => format!("{visibility} let {name}"),
                },
                _ => format!("{visibility} {name}"),
            };
            (detail.clone(), detail, Vec::new())
        }
    }
}

pub(crate) fn lookup_export(
    primary: usize,
    views: &[ModuleView],
    context: &ResolutionContext,
    alias: &str,
    name: &str,
) -> Option<ModuleExport> {
    let target = *views.get(primary)?.aliases.get(alias)?;
    let mut candidates = context
        .exports
        .get(name)?
        .iter()
        .filter(|entry| entry.module == target && entry.visibility == loi::Visibility::Visible)
        .cloned()
        .collect::<Vec<_>>();
    candidates.sort_by_key(|entry| entry.owner);
    candidates.dedup_by(|a, b| a.owner == b.owner && a.name == b.name);
    candidates.into_iter().next()
}

/// Compact `loi complete` contract: full semantic items carry extra fields that
/// `semantic-info` needs, but the editor fallback only reads these three.
pub(crate) fn completion_summary_json(items: &[SemanticCompletion]) -> String {
    let mut out = String::from("[");
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"label\":");
        out.push_str(&json_string(&item.label));
        out.push_str(",\"kind\":");
        out.push_str(&item.kind.to_string());
        out.push_str(",\"detail\":");
        out.push_str(&json_string(&item.detail));
        out.push('}');
    }
    out.push(']');
    out
}

pub(crate) fn as_completion(item: loi::CompletionItem) -> SemanticCompletion {
    SemanticCompletion {
        label: item.label.clone(),
        kind: item.kind,
        detail: item.detail,
        documentation: String::new(),
        insert_text: item.label,
        source: String::new(),
        signature: String::new(),
    }
}

pub(crate) fn completion_json(items: &[SemanticCompletion]) -> String {
    let mut out = String::from("[");
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"label\":");
        out.push_str(&json_string(&item.label));
        out.push_str(",\"kind\":");
        out.push_str(&item.kind.to_string());
        out.push_str(",\"detail\":");
        out.push_str(&json_string(&item.detail));
        out.push_str(",\"documentation\":");
        out.push_str(&json_string(&item.documentation));
        out.push_str(",\"insertText\":");
        out.push_str(&json_string(&item.insert_text));
        out.push_str(",\"source\":");
        out.push_str(&json_string(&item.source));
        out.push_str(",\"signature\":");
        out.push_str(&json_string(&item.signature));
        out.push('}');
    }
    out.push(']');
    out
}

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

pub(crate) fn load_semantic_module(source: &str, path: &Path, lib_dirs: &[PathBuf]) -> SemanticModule {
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
