//! Completion context identification for semantic-aware editor intelligence.

use crate::token::{Token, TokenKind};

/// The semantic context at the cursor position.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionContext {
    /// Inside a namespace/module path: `std::mem::`
    NamespaceCompletion,
    /// After a dot: `value.`
    MemberCompletion,
    /// Inside a type annotation: `mut x: ` or `flow foo <- x: `
    TypeCompletion,
    /// Inside an import path: `import std::`
    ImportCompletion,
    /// Inside function arguments: `draw(renderer, `
    FunctionArgumentCompletion,
    /// Generic arguments: `Vec<`
    GenericCompletion,
    /// Regular scope completion (variables, functions, keywords)
    ScopeCompletion,
    /// Unknown/fallback context
    Unknown,
}

impl CompletionContext {
    /// Identify the completion context from tokens and source position.
    pub fn identify(tokens: &[Token], source: &str, line: usize, column: usize) -> Self {
        let source_line = source_line(source, line);
        let prefix = prefix_to_column(&source_line, column);

        // Check for import context first
        if let Some(_) = import_context(&prefix) {
            return CompletionContext::ImportCompletion;
        }

        // Check for qualified namespace path (alias:: or alias::segment::)
        if let Some(_) = qualified_at(&prefix, prefix.chars().count()) {
            return CompletionContext::NamespaceCompletion;
        }

        // Check for member access (value.)
        if prefix.ends_with('.') {
            // Make sure it's not a float literal like `1.0`
            if !is_float_literal(&prefix) {
                return CompletionContext::MemberCompletion;
            }
        }

        // Check for generic arguments (Type<) - BEFORE type annotation
        if prefix.ends_with('<') {
            return CompletionContext::GenericCompletion;
        }

        // Check for function arguments (inside parentheses after function name) - BEFORE type annotation
        if function_argument_context(&prefix) {
            return CompletionContext::FunctionArgumentCompletion;
        }

        // Check for type annotation (after `:` not followed by `<-` or `=`)
        if let Some(ctx) = type_annotation_context(tokens, source, line, column) {
            return ctx;
        }

        CompletionContext::ScopeCompletion
    }
}

/// Check if the prefix ends with a float literal pattern.
fn is_float_literal(prefix: &str) -> bool {
    // Simple check: ends with digit + `.` + digit
    let chars: Vec<char> = prefix.chars().collect();
    if chars.len() >= 3 {
        let n = chars.len();
        if chars[n - 1].is_ascii_digit() && chars[n - 2] == '.' && chars[n - 3].is_ascii_digit() {
            return true;
        }
    }
    false
}

/// Check if we're in a type annotation context.
fn type_annotation_context(
    tokens: &[Token],
    source: &str,
    line: usize,
    column: usize,
) -> Option<CompletionContext> {
    // Find the token at the cursor
    let token_idx = token_at(tokens, line, column)?;
    let token = &tokens[token_idx];

    // Look backwards for a colon that's not part of `::`
    let mut idx = token_idx;
    while let Some(prev_idx) = previous(tokens, idx) {
        let prev = &tokens[prev_idx];
        if prev.kind == TokenKind::Colon {
            // Check if it's `::` (two colons)
            if let Some(before_colon) = previous(tokens, prev_idx) {
                if tokens[before_colon].kind == TokenKind::Colon {
                    idx = before_colon;
                    continue;
                }
            }
            // Check if followed by `<-` or `=` (binding, not type)
            if let Some(next_idx) = next(tokens, prev_idx) {
                let next = &tokens[next_idx];
                if matches!(
                    next.kind,
                    TokenKind::ArrowIn | TokenKind::ArrowInOut | TokenKind::Assign
                ) {
                    return None;
                }
            }
            // This is a type annotation context
            return Some(CompletionContext::TypeCompletion);
        }
        idx = prev_idx;
    }
    None
}

/// Check if we're inside function call arguments.
fn function_argument_context(prefix: &str) -> bool {
    let mut paren_depth = 0;
    let mut in_function_call = false;

    for ch in prefix.chars() {
        match ch {
            '(' => {
                paren_depth += 1;
                if paren_depth == 1 {
                    // Check if there's an identifier before the `(`
                    // (simple heuristic: function call)
                    in_function_call = true;
                }
            }
            ')' => {
                if paren_depth > 0 {
                    paren_depth -= 1;
                    if paren_depth == 0 {
                        in_function_call = false;
                    }
                }
            }
            _ => {}
        }
    }

    in_function_call && paren_depth > 0
}

/// Find the token index at the given line/column.
fn token_at(tokens: &[Token], line: usize, column: usize) -> Option<usize> {
    tokens.iter().enumerate().find_map(|(index, token)| {
        if !meaningful(tokens, index) {
            return None;
        }
        if token.line != line {
            return None;
        }
        let end = token.column + token.lexeme.chars().count();
        (column >= token.column && column <= end).then_some(index)
    })
}

/// Get the previous meaningful token index.
fn previous(tokens: &[Token], index: usize) -> Option<usize> {
    index.checked_sub(1).and_then(|mut cursor| {
        while cursor > 0 && !meaningful(tokens, cursor) {
            cursor -= 1;
        }
        meaningful(tokens, cursor).then_some(cursor)
    })
}

/// Get the next meaningful token index.
fn next(tokens: &[Token], index: usize) -> Option<usize> {
    let mut cursor = index + 1;
    while cursor < tokens.len() && !meaningful(tokens, cursor) {
        cursor += 1;
    }
    meaningful(tokens, cursor).then_some(cursor)
}

fn meaningful(tokens: &[Token], index: usize) -> bool {
    index < tokens.len() && !matches!(tokens[index].kind, TokenKind::Newline | TokenKind::Eof)
}

/// Get the prefix up to the column on the given line.
fn prefix_to_column(line: &str, column: usize) -> String {
    let chars = line.chars().collect::<Vec<_>>();
    let end = column.saturating_sub(1).min(chars.len());
    chars[..end].iter().collect()
}

/// Check if text looks like an import statement context.
fn import_context(text: &str) -> Option<(Vec<String>, String)> {
    let trimmed = text.trim_start();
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
    Some((segments, name))
}

/// Find qualified name at exact column (for hover/definition).
fn qualified_at(text: &str, column: usize) -> Option<(String, String)> {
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

/// Return `(alias, prefix)` for `alias::prefix` immediately before the cursor.
fn qualified_before(text: &str) -> Option<(String, String)> {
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

fn word_before(text: &str) -> String {
    let chars = text.chars().collect::<Vec<_>>();
    let mut start = chars.len();
    while start > 0 && is_ident_char(chars[start - 1]) {
        start -= 1;
    }
    chars[start..].iter().collect()
}

fn is_ident_char(ch: char) -> bool {
    ch == '_' || ch.is_ascii_alphanumeric()
}

fn source_line(source: &str, line: usize) -> String {
    source
        .lines()
        .nth(line.saturating_sub(1))
        .unwrap_or("")
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tokenize;

    #[test]
    fn test_context_namespace() {
        let source = "import std\n\nflow main => i32 {\n    => std::me|\n}\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        let ctx = CompletionContext::identify(&tokens, source, 4, 14);
        assert_eq!(ctx, CompletionContext::NamespaceCompletion);
    }

    #[test]
    fn test_context_member() {
        // Use a source without the | marker; cursor is after the `.` in `p.`
        let source = "shape Point { x: i32, y: i32 }\n\nflow main => i32 {\n    mut p: Point\n    => p.\n}\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        // Line 5: "    => p." - cursor after `.` (position 9 in 1-based = column 10)
        let ctx = CompletionContext::identify(&tokens, source, 5, 10);
        assert_eq!(ctx, CompletionContext::MemberCompletion);
    }

    #[test]
    fn test_context_type() {
        let source = "flow main => i32 {\n    mut x: i|\n}\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        let ctx = CompletionContext::identify(&tokens, source, 2, 13);
        assert_eq!(ctx, CompletionContext::TypeCompletion);
    }

    #[test]
    fn test_context_import() {
        let source = "import std::me|\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        let ctx = CompletionContext::identify(&tokens, source, 1, 14);
        assert_eq!(ctx, CompletionContext::ImportCompletion);
    }

    #[test]
    fn test_context_generic() {
        // Use a source without the | marker; cursor after `<` in `Vec<`
        let source = "shape Vec<T> {}\n\nflow main => i32 {\n    mut v: Vec<\n}\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        // Line 4: "    mut v: Vec<" - cursor after `<`
        // The line: "    mut v: Vec<" - 15 chars (indices 0-14), `<` is at index 14
        // Column 16 (1-based) = after the `<`, prefix_to_column includes indices 0-14
        let ctx = CompletionContext::identify(&tokens, source, 4, 16);
        assert_eq!(ctx, CompletionContext::GenericCompletion);
    }

    #[test]
    fn test_context_function_arg() {
        // Use a source without the | marker; cursor inside parentheses after draw(
        let source = "flow draw <- r: Renderer => i32 {}\n\nflow main => i32 {\n    => draw(\n}\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        // Line 4: "    => draw(" - cursor after `(` (position 11 in 0-based = column 12 1-based)
        // The line has 12 chars: "    => draw(" (indices 0-11), `(` is at index 11
        // To be inside the parentheses, cursor should be at column 13 (past the `(`)
        let ctx = CompletionContext::identify(&tokens, source, 4, 13);
        assert_eq!(ctx, CompletionContext::FunctionArgumentCompletion);
    }

    #[test]
    fn test_context_scope() {
        // Use a source without the | marker; cursor at variable reference
        let source = "flow main => i32 {\n    mut x: i32 <- 1\n    => x\n}\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        // Line 3: "    => x" - cursor at x (position 9 in 1-based = column 10)
        let ctx = CompletionContext::identify(&tokens, source, 3, 10);
        assert_eq!(ctx, CompletionContext::ScopeCompletion);
    }

    #[test]
    fn test_not_float_literal() {
        let source = "flow main => i32 {\n    => 1.5 |\n}\n";
        let tokens = tokenize(source, "test.loi").unwrap();
        let ctx = CompletionContext::identify(&tokens, source, 2, 12);
        // Should not be member completion after float
        assert_eq!(ctx, CompletionContext::ScopeCompletion);
    }
}
