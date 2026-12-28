//! `loi semantic-info`: semantic details for an editor position.

use super::*;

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
    let source = match buffer {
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
    };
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
        let declarations = visible_items(&semantic);
        if let Some(items) = context_completions(&declarations, &source, line, column) {
            let items = items.into_iter().map(as_completion).collect::<Vec<_>>();
            println!("{}", completion_json(&items));
            return;
        }
        let mut items = semantic_completions(
            &semantic.registry,
            semantic.primary,
            &semantic.views,
            &semantic.context,
            &prefix_line,
            path,
            &semantic.roots,
        );
        if import_context(&prefix_line).is_none() && qualified_before(&prefix_line).is_none() {
            let mut bindings = loi::scope_bindings(&declarations, &source, line, column)
                .into_iter()
                .map(as_completion)
                .collect::<Vec<_>>();
            bindings.append(&mut items);
            items = bindings;
        }
        println!("{}", completion_json(&items));
        return;
    }

    let info_kind = parsed.unwrap();
    let call_prefix = prefix_line
        .rfind('(')
        .map(|index| prefix_line[..index].to_string());
    let full_line = source_line(&source, line);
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
    let (detail, signature, params) = item_detail(item);
    let docs = doc_comments(&owner.source, item.span().line);
    match info_kind {
        loi::InfoKind::Hover => {
            let mut value = format!("**{}**\n\n```loi\n{detail}\n```", export.name);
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
            let active = active_argument(&prefix_line);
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
