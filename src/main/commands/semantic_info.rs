//! `loi semantic-info`: semantic details for an editor position.

use super::*;
use loi::imports::module_file;
use std::path::PathBuf;

#[allow(clippy::too_many_arguments)]
pub(crate) fn semantic_info_source(
    path: &Path,
    buffer: Option<&Path>,
    line: usize,
    column: usize,
    uri: &str,
    kind: &str,
    new_name: &str,
    lib_dirs: &[PathBuf],
) {
    let source = read_info_source(path, buffer);
    let parsed = if kind == "completion" {
        None
    } else {
        Some(loi::InfoKind::parse(kind).unwrap_or(loi::InfoKind::Hover))
    };
    if parsed.is_some_and(|value| {
        !matches!(
            value,
            loi::InfoKind::Hover | loi::InfoKind::Definition | loi::InfoKind::Signature
        )
    }) {
        lsp_info_source(&source, path, line, column, uri, parsed.unwrap(), new_name);
        return;
    }

    let semantic = load_semantic_module(&source, path, lib_dirs);
    let prefix_line = prefix_to_column(source_line(&source, line), column);

    if kind == "completion" {
        print_semantic_completions(&semantic, &source, line, column, &prefix_line, path);
        return;
    }

    let info_kind = parsed.unwrap();
    let call_prefix = prefix_line
        .rfind('(')
        .map(|index| prefix_line[..index].to_string());
    let full_line = source_line(&source, line);
    
    // First, check if we're on an import statement for go-to-definition
    if info_kind == loi::InfoKind::Definition {
        if let Some(location) = resolve_import_definition(
            &semantic,
            &source,
            line,
            column,
            &semantic.roots,
        ) {
            println!("{}", location);
            return;
        }
    }
    
    let qualified = qualified_at(full_line, column)
        .or_else(|| qualified_at(&prefix_line, column))
        .or_else(|| qualified_before(&prefix_line))
        .or_else(|| call_prefix.as_deref().and_then(qualified_before));
    let export = qualified.as_ref().and_then(|(alias, name)| {
        lookup_export(
            semantic.primary,
            &semantic.views,
            &semantic.context,
            alias,
            name,
        )
    });
    let Some(export) = export else {
        lsp_info_source(&source, path, line, column, uri, info_kind, new_name);
        return;
    };
    let owner = &semantic.registry.modules[export.owner];
    let Some(item) = owner
        .items
        .iter()
        .find(|item| item.declared_name() == Some(export.name.as_str()))
    else {
        lsp_info_source(&source, path, line, column, uri, info_kind, new_name);
        return;
    };
    print_item_info(
        info_kind,
        &export.name,
        item,
        owner,
        line,
        column,
        &prefix_line,
    );
}

/// Source of the query buffer, or of the file on disk when no buffer is given.
pub(crate) fn read_info_source(path: &Path, buffer: Option<&Path>) -> String {
    match buffer {
        Some(buffer) => match fs::read_to_string(buffer) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", buffer.display());
                process::exit(1);
            }
        },
        None => match fs::read_to_string(path) {
            Ok(source) => source,
            Err(error) => {
                eprintln!("loi: {}: {error}", path.display());
                process::exit(1);
            }
        },
    }
}

/// Print completion candidates as JSON.
pub(crate) fn print_semantic_completions(
    semantic: &SemanticModule,
    source: &str,
    line: usize,
    column: usize,
    prefix_line: &str,
    path: &Path,
) {
    let declarations = visible_items(semantic);
    if let Some(items) = context_completions(&declarations, source, line, column) {
        let items = items.into_iter().map(as_completion).collect::<Vec<_>>();
        println!("{}", completion_json(&items));
        return;
    }
    let mut items = semantic_completions(
        &semantic.registry,
        semantic.primary,
        &semantic.views,
        &semantic.context,
        prefix_line,
        path,
        &semantic.roots,
    );
    if import_context(prefix_line).is_none() && qualified_before(prefix_line).is_none() {
        let mut bindings = loi::scope_bindings(&declarations, source, line, column)
            .into_iter()
            .map(as_completion)
            .collect::<Vec<_>>();
        bindings.append(&mut items);
        items = bindings;
    }
    println!("{}", completion_json(&items));
}

/// Print hover, definition or signature JSON for one resolved item.
pub(crate) fn print_item_info(
    info_kind: loi::InfoKind,
    export_name: &str,
    item: &loi::Item,
    owner: &LoadedModule,
    line: usize,
    column: usize,
    prefix_line: &str,
) {
    let (detail, signature, params) = item_detail(item);
    let docs = doc_comments(&owner.source, item.span().line);
    match info_kind {
        loi::InfoKind::Hover => {
            let mut value = format!("**{export_name}**\n\n```loi\n{detail}\n```");
            if !docs.is_empty() {
                value.push_str("\n\n");
                value.push_str(&docs);
            }
            let start_line = line.saturating_sub(1);
            let start_col = column.saturating_sub(1);
            println!(
                "{{\"contents\":{{\"kind\":\"markdown\",\"value\":{}}},\"range\":{{\"start\":{{\"line\":{start_line},\"character\":{start_col}}},\"end\":{{\"line\":{start_line},\"character\":{start_col}}}}}}}",
                json_string(&value)
            );
        }
        loi::InfoKind::Definition => {
            println!("{}", location_json(&owner.path, item.span()));
        }
        loi::InfoKind::Signature => {
            let active = active_argument(prefix_line);
            let mut parameters = String::from("[");
            for (index, param) in params.iter().enumerate() {
                if index > 0 {
                    parameters.push(',');
                }
                parameters.push_str("{\"label\":");
                parameters.push_str(&json_string(param));
                parameters.push('}');
            }
            parameters.push(']');
            if docs.is_empty() {
                println!(
                    "{{\"signatures\":[{{\"label\":{},\"parameters\":{}}}],\"activeSignature\":0,\"activeParameter\":{active}}}",
                    json_string(&signature),
                    parameters
                );
            } else {
                println!(
                    "{{\"signatures\":[{{\"label\":{},\"documentation\":{},\"parameters\":{}}}],\"activeSignature\":0,\"activeParameter\":{active}}}",
                    json_string(&signature),
                    json_string(&docs),
                    parameters
                );
            }
        }
        _ => unreachable!(),
    }
}

/// Try to resolve an import statement at the given position to its target module file.
/// Returns an LSP location JSON if the cursor is on an import statement that can be resolved.
fn resolve_import_definition(
    semantic: &SemanticModule,
    source: &str,
    line: usize,
    column: usize,
    roots: &[PathBuf],
) -> Option<String> {
    let line_text = source_line(source, line);
    let trimmed = line_text.trim_start();
    
    // Check if this line is an import statement
    let is_import = trimmed.starts_with("import ") || trimmed.starts_with("open import ");
    if !is_import {
        return None;
    }
    
    // Extract the import path/alias after "import" or "open import"
    let after_import = if let Some(rest) = trimmed.strip_prefix("open import ") {
        rest
    } else if let Some(rest) = trimmed.strip_prefix("import ") {
        rest
    } else {
        return None;
    };
    
    // Check if the cursor is within the import path
    let import_start_col = line_text.len() - trimmed.len() + 
        (if trimmed.starts_with("open import ") { "open import ".len() } else { "import ".len() });
    
    if column < import_start_col {
        return None;
    }
    
    // Parse the import to get the alias or path
    // For path imports: import "path/to/file.loi" [as alias]
    // For logical imports: import std::foo [as alias]
    // For grouped: import std::{foo, bar}
    
    // First, try to find an alias (after "as")
    let parts: Vec<&str> = after_import.split_whitespace().collect();
    let alias = parts.iter().position(|p| *p == "as").and_then(|idx| parts.get(idx + 1).copied());
    
    let primary_view = semantic.views.get(semantic.primary)?;
    
    // If there's an alias, look it up in the module's aliases
    if let Some(alias) = alias {
        if let Some(&target_module) = primary_view.aliases.get(alias) {
            if let Some(target) = semantic.registry.modules.get(target_module) {
                return Some(location_json(&target.path, loi::Span { line: 1, column: 1, end_line: None, end_column: None }));
            }
        }
    }
    
    // If no alias or alias not found, try to resolve the import path directly
    // Check for path-based import: import "path"
    if let Some(path_start) = after_import.find('"') {
        let path_end = after_import[path_start + 1..].find('"')?;
        let import_path = &after_import[path_start + 1..path_start + 1 + path_end];
        
        // Resolve relative to the primary module's directory
        let primary_module = &semantic.registry.modules[semantic.primary];
        let current_dir = primary_module.path.parent().unwrap_or_else(|| std::path::Path::new("."));
        
        let resolved_path = current_dir.join(import_path);
        if resolved_path.is_file() {
            return Some(location_json(&resolved_path, loi::Span { line: 1, column: 1, end_line: None, end_column: None }));
        }
    }
    
    // Check for logical import: import std::foo
    // Extract the first segment (package name)
    let first_segment = after_import.split("::").next()?.split_whitespace().next()?;
    if !first_segment.is_empty() && !first_segment.starts_with('{') && !first_segment.starts_with('"') {
        // Try to find the module file
        if let Some(current_file) = roots.first() {
            let current_dir = current_file.parent().unwrap_or_else(|| std::path::Path::new("."));
            if let Some(module_path) = module_file(current_dir, first_segment, roots) {
                return Some(location_json(&module_path, loi::Span { line: 1, column: 1, end_line: None, end_column: None }));
            }
        }
    }
    
    None
}
