//! Editor completion candidates derived from the source the user is typing.
//!
//! Completion works on tokens rather than a checked program: an editor asks
//! while the buffer is incomplete, so a parse error must not hide keywords and
//! names that are already valid. The result is deliberately simple: a label,
//! an LSP `CompletionItemKind` number and a short detail string. The language
//! server converts these objects into `textDocument/completion` responses.

use crate::ast::{
    Block, Direction, ElseBranch, Expr, ExprKind, FunctionDecl, Item, StmtKind, Type,
};
use crate::completion_context::CompletionContext;
use crate::token::{Token, TokenKind};
use std::collections::HashMap;

/// LSP `CompletionItemKind` values used by the compiler.
const KIND_FUNCTION: u8 = 3;
const KIND_FIELD: u8 = 5;
const KIND_VARIABLE: u8 = 5;
const KIND_CLASS: u8 = 7;
const KIND_MODULE: u8 = 8;
const KIND_PROPERTY: u8 = 10;
const KIND_ENUM: u8 = 12;
const KIND_KEYWORD: u8 = 14;
const KIND_ENUM_MEMBER: u8 = 20;
const KIND_TYPE_PARAMETER: u8 = 25;

mod keywords;
use keywords::KEYWORDS;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub kind: u8,
    pub detail: String,
}

struct Candidate {
    item: CompletionItem,
    line: Option<usize>,
    column: Option<usize>,
}

/// Return up to 50 completion items for the identifier at `line`/`column`.
/// Positions are 1-based, matching compiler diagnostics; the LSP bridge
/// subtracts one from each before calling this function.
pub fn completions(
    source: &str,
    filename: &str,
    line: usize,
    column: usize,
) -> Vec<CompletionItem> {
    let tokens = crate::tokenize(source, filename).unwrap_or_default();
    let prefix = word_prefix(source, line, column);

    // `@` starts a declaration attribute, not an ordinary identifier.
    if typing_attribute(source, line, column, &prefix) {
        return attribute_completions();
    }

    let context = CompletionContext::identify(&tokens, source, line, column);
    let mut candidates = Vec::new();

    // Always add keywords and intrinsics as fallback
    for keyword in KEYWORDS {
        push(
            &mut candidates,
            keyword,
            KIND_KEYWORD,
            "keyword",
            None,
            None,
        );
    }
    for intrinsic in crate::checker::intrinsic_names() {
        push(
            &mut candidates,
            intrinsic,
            KIND_FUNCTION,
            "intrinsic",
            None,
            None,
        );
    }

    // Context-specific completions
    match context {
        CompletionContext::NamespaceCompletion => {
            // Namespace completion is handled by semantic-info, not here
            // Fall through to scope completions for local declarations
        }
        CompletionContext::MemberCompletion => {
            // Member completion needs type information - handled by semantic-info
            // Fall through to scope completions
        }
        CompletionContext::TypeCompletion => {
            // Type completion needs type information - handled by semantic-info
            // Fall through to scope completions
        }
        CompletionContext::ImportCompletion => {
            // Import completion is handled by semantic-info
            // Fall through to scope completions
        }
        CompletionContext::FunctionArgumentCompletion => {
            // Function argument completion needs signature info - handled by semantic-info
            // Fall through to scope completions
        }
        CompletionContext::GenericCompletion => {
            // Generic completion needs type info - handled by semantic-info
            // Fall through to scope completions
        }
        CompletionContext::ScopeCompletion | CompletionContext::Unknown => {
            // Regular scope completion - collect from tokens
        }
    }

    // Collect local declarations from tokens (scope completion)
    for (index, token) in tokens.iter().enumerate() {
        let next = tokens.get(index + 1);
        let previous = index.checked_sub(1).and_then(|offset| tokens.get(offset));
        let position = (token.line, token.column);
        match token.kind {
            TokenKind::Flow => {
                if let Some(name) = next.filter(|token| token.kind == TokenKind::Identifier) {
                    push(
                        &mut candidates,
                        &name.lexeme,
                        KIND_FUNCTION,
                        "flow",
                        Some(position.0),
                        Some(position.1),
                    );
                }
            }
            TokenKind::Shape | TokenKind::Mark | TokenKind::Choice => {
                if let Some(name) = next.filter(|token| token.kind == TokenKind::Identifier) {
                    let (kind, detail) = match token.kind {
                        TokenKind::Shape => (KIND_CLASS, "shape"),
                        TokenKind::Mark => (KIND_ENUM, "mark"),
                        _ => (KIND_ENUM, "choice"),
                    };
                    push(
                        &mut candidates,
                        &name.lexeme,
                        kind,
                        detail,
                        Some(position.0),
                        Some(position.1),
                    );
                }
            }
            TokenKind::Opaque => {
                if let Some(name) = next.filter(|token| token.kind == TokenKind::Identifier) {
                    push(
                        &mut candidates,
                        &name.lexeme,
                        KIND_CLASS,
                        "opaque",
                        Some(position.0),
                        Some(position.1),
                    );
                }
            }
            TokenKind::Import => {
                if let Some(path) = next.filter(|token| token.kind == TokenKind::String) {
                    let alias = tokens
                        .get(index + 2)
                        .filter(|token| token.kind == TokenKind::As)
                        .and_then(|_| tokens.get(index + 3))
                        .filter(|token| token.kind == TokenKind::Identifier)
                        .map(|token| token.lexeme.clone())
                        .unwrap_or_else(|| module_stem(&path.lexeme));
                    push(
                        &mut candidates,
                        &alias,
                        KIND_MODULE,
                        "module",
                        Some(position.0),
                        Some(position.1),
                    );
                }
            }
            TokenKind::Mut => {
                if let Some(name) = next.filter(|token| token.kind == TokenKind::Identifier) {
                    push(
                        &mut candidates,
                        &name.lexeme,
                        KIND_VARIABLE,
                        "variable",
                        Some(name.line),
                        Some(name.column),
                    );
                }
            }
            TokenKind::Identifier => {
                // `<- x` / `-> x` / `<-> x` put the name after the marker;
                // `x <- value`, `x: T <- value` and `for x in` put it before.
                // A type name followed by `<-` is not a binding, so skip it
                // when the previous token is the annotation's colon.
                let follows_binding_marker = next.is_some_and(|token| {
                    matches!(
                        token.kind,
                        TokenKind::Colon | TokenKind::In | TokenKind::ArrowInOut
                    )
                }) || (next
                    .is_some_and(|token| token.kind == TokenKind::ArrowIn)
                    && !previous.is_some_and(|token| token.kind == TokenKind::Colon));
                if follows_binding_marker {
                    push(
                        &mut candidates,
                        &token.lexeme,
                        KIND_VARIABLE,
                        "variable",
                        Some(token.line),
                        Some(token.column),
                    );
                }
            }
            _ => {}
        }
    }

    // Filter by prefix and position
    candidates.retain(|candidate| {
        let declared_before = match (candidate.line, candidate.column) {
            (Some(declared_line), Some(declared_column)) => {
                declared_line < line || (declared_line == line && declared_column <= column)
            }
            _ => true,
        };
        declared_before && candidate.item.label.starts_with(&prefix)
    });

    // Keywords and intrinsics are inserted first; a local declaration with the
    // same spelling never hides the canonical word.
    let mut seen = std::collections::HashSet::new();
    candidates.retain(|candidate| seen.insert(candidate.item.label.clone()));
    candidates.sort_by(|left, right| {
        (left.item.kind, &left.item.label).cmp(&(right.item.kind, &right.item.label))
    });

    // Take top 50, but always include all keywords (they're canonical and few)
    let mut result = Vec::new();
    for candidate in candidates {
        if candidate.item.kind == KIND_KEYWORD {
            result.push(candidate.item);
        } else if result.len() < 50 {
            result.push(candidate.item);
        }
    }
    // If we have fewer than 50 non-keyword items, we can add more
    // Keywords are always included since there are only ~30 of them
    result
}

fn push(
    candidates: &mut Vec<Candidate>,
    label: &str,
    kind: u8,
    detail: &'static str,
    line: Option<usize>,
    column: Option<usize>,
) {
    candidates.push(Candidate {
        item: CompletionItem {
            label: label.to_string(),
            kind,
            detail: detail.to_string(),
        },
        line,
        column,
    });
}

fn module_stem(path: &str) -> String {
    let unquoted = path.trim_matches('"');
    let name = unquoted.rsplit('/').next().unwrap_or(unquoted);
    name.strip_suffix(".loi").unwrap_or(name).to_string()
}

fn word_prefix(source: &str, line: usize, column: usize) -> String {
    let Some(text) = source.lines().nth(line.saturating_sub(1)) else {
        return String::new();
    };
    let before = text
        .chars()
        .take(column.saturating_sub(1))
        .collect::<String>();
    before
        .chars()
        .rev()
        .take_while(|character| character.is_ascii_alphanumeric() || *character == '_')
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect()
}

/// Render the compact JSON array consumed by the LSP bridge.
pub fn to_json(items: &[CompletionItem]) -> String {
    let mut out = String::from("[");
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            out.push(',');
        }
        out.push_str("{\"label\":\"");
        out.push_str(&escape(&item.label));
        out.push_str("\",\"kind\":");
        out.push_str(&item.kind.to_string());
        out.push_str(",\"detail\":\"");
        out.push_str(&item.detail);
        out.push_str("\"}");
    }
    out.push(']');
    out
}

/// One scope visible at the cursor: value bindings and type parameters.
#[derive(Default)]
struct Scope {
    vars: HashMap<String, Type>,
    types: Vec<String>,
}

/// The text of `line` before `column` (both 1-based).
fn line_before_cursor(source: &str, line: usize, column: usize) -> String {
    let Some(text) = source.lines().nth(line.saturating_sub(1)) else {
        return String::new();
    };
    text.chars().take(column.saturating_sub(1)).collect()
}

/// Split the trailing identifier from `text`: `("ve", "p.")` for `p.ve`.
fn split_tail(text: &str) -> (String, &str) {
    let mut start = text.len();
    for (index, character) in text.char_indices().rev() {
        if character.is_ascii_alphanumeric() || character == '_' {
            start = index;
        } else {
            break;
        }
    }
    (text[start..].to_string(), &text[..start])
}

/// The identifiers before the cursor's `.`: `p.vel.` gives `["p", "vel"]`
/// and an empty prefix, `p.ve` gives `["p"]` and `"ve"`.
fn member_context(text: &str) -> Option<(Vec<String>, String)> {
    let (prefix, mut head) = split_tail(text);
    if !head.ends_with('.') || head.ends_with("..") {
        return None;
    }
    head = &head[..head.len() - 1];
    let mut chain = Vec::new();
    loop {
        let (name, rest) = split_tail(head);
        let first = name.chars().next()?;
        if !(first.is_ascii_alphabetic() || first == '_') {
            return None;
        }
        chain.push(name);
        if rest.ends_with('.') && !rest.ends_with("..") {
            head = &rest[..rest.len() - 1];
        } else {
            break;
        }
    }
    chain.reverse();
    Some((chain, prefix))
}

/// The prefix of a type annotation after a single `:`. `name::` is a
/// namespace separator, not a type position.
fn type_context(text: &str) -> Option<String> {
    let (prefix, head) = split_tail(text.trim_end());
    let head = head.trim_end();
    if !head.ends_with(':') || head.ends_with("::") {
        return None;
    }
    Some(prefix)
}

fn declaration<'a>(items: &[&'a Item], name: &str) -> Option<&'a Item> {
    items
        .iter()
        .copied()
        .find(|item| item.declared_name() == Some(name))
}

fn enclosing_function<'a>(items: &[&'a Item], line: usize) -> Option<&'a FunctionDecl> {
    items
        .iter()
        .filter_map(|item| match item {
            Item::Function(function)
                if function.body.open_line <= line && line <= function.body.close_line =>
            {
                Some(function)
            }
            _ => None,
        })
        .max_by_key(|function| function.body.open_line)
}

fn block_contains(block: &Block, line: usize) -> bool {
    block.open_line <= line && line <= block.close_line
}

/// Type text for a detail line, such as `pos: Vec2` or `data: [u8]`.
fn type_text(ty: &Type) -> String {
    match ty {
        Type::Named(name, _) => name.clone(),
        Type::Slice(inner, _) => format!("[{}]", type_text(inner)),
        Type::Array(array) => format!("[{}; N]", type_text(&array.element)),
        Type::Never(_) => "!".to_string(),
        Type::Generic(name, args, _) => format!(
            "{}<{}>",
            name,
            args.iter().map(type_text).collect::<Vec<_>>().join(", ")
        ),
        Type::Callback { .. } => "callback".to_string(),
    }
}

fn expr_type(items: &[&Item], scope: &Scope, expr: &Expr) -> Option<Type> {
    match &expr.kind {
        ExprKind::Ident(name) => {
            scope
                .vars
                .get(name)
                .cloned()
                .or_else(|| match declaration(items, name)? {
                    Item::Global(global) => global
                        .ty
                        .clone()
                        .or_else(|| expr_type(items, scope, &global.value)),
                    _ => None,
                })
        }
        ExprKind::InterfaceLiteral { name, .. } => Some(Type::named(name)),
        ExprKind::SliceLiteral {
            element_type,
            elements,
        } => {
            let element = element_type.clone().or_else(|| {
                elements
                    .first()
                    .and_then(|value| expr_type(items, scope, value))
            })?;
            Some(Type::slice(element))
        }
        ExprKind::ArrayLiteral { element_type, kind } => {
            let element = element_type.clone().or_else(|| match kind {
                crate::ast::ArrayLiteralKind::Repeated(value, _) => expr_type(items, scope, value),
                crate::ast::ArrayLiteralKind::Explicit(values) => values
                    .first()
                    .and_then(|value| expr_type(items, scope, value)),
            })?;
            Some(Type::array(
                element,
                Expr::new(ExprKind::Int("0".into()), expr.span),
            ))
        }
        ExprKind::Cast { ty, .. } => Some(ty.clone()),
        ExprKind::Member { base, field } => {
            let base = expr_type(items, scope, base)?;
            field_type(items, &base, field)
        }
        ExprKind::Index { base, .. } => match expr_type(items, scope, base)? {
            Type::Slice(element, _) => Some(*element),
            Type::Array(array) => Some(*array.element),
            _ => None,
        },
        ExprKind::Alloc { element_type, .. } => Some(Type::slice(element_type.clone())),
        ExprKind::Move(value) | ExprKind::Copy(value) | ExprKind::Comptime(value) => {
            expr_type(items, scope, value)
        }
        ExprKind::Unary { operand, .. } => expr_type(items, scope, operand),
        ExprKind::Binary { op, left, right } => match op {
            crate::ast::BinaryOp::Is
            | crate::ast::BinaryOp::Eq
            | crate::ast::BinaryOp::Neq
            | crate::ast::BinaryOp::Lt
            | crate::ast::BinaryOp::Lte
            | crate::ast::BinaryOp::Gt
            | crate::ast::BinaryOp::Gte
            | crate::ast::BinaryOp::And
            | crate::ast::BinaryOp::Or => Some(Type::named("bool")),
            _ => expr_type(items, scope, left).or_else(|| expr_type(items, scope, right)),
        },
        ExprKind::Call { callee, args, .. } => match &callee.kind {
            ExprKind::Ident(name) if name == "clone" => args
                .first()
                .and_then(|arg| expr_type(items, scope, &arg.value)),
            ExprKind::Ident(name) if name == "deref" => {
                match args
                    .first()
                    .and_then(|arg| expr_type(items, scope, &arg.value))?
                {
                    Type::Generic(name, args, _) if name == "ptr" => args.first().cloned(),
                    _ => None,
                }
            }
            _ => None,
        },
        ExprKind::Int(_) => Some(Type::named("i32")),
        ExprKind::Float(_) => Some(Type::named("f64")),
        ExprKind::Bool(_) => Some(Type::named("bool")),
        ExprKind::Char(_) => Some(Type::named("u8")),
        ExprKind::String(_) => Some(Type::slice(Type::named("u8"))),
        _ => None,
    }
}

/// The type of a field (or variant payload, or slice length) on `ty`.
fn field_type(items: &[&Item], ty: &Type, field: &str) -> Option<Type> {
    match ty {
        Type::Named(name, _) | Type::Generic(name, _, _) => match declaration(items, name)? {
            Item::Interface(shape) => shape
                .fields
                .iter()
                .find(|candidate| candidate.name == field)
                .map(|candidate| candidate.ty.clone()),
            Item::Choice(choice) => choice
                .variants
                .iter()
                .find(|candidate| candidate.name == field)
                .and_then(|candidate| candidate.ty.clone()),
            _ => None,
        },
        Type::Slice(_, _) | Type::Array(_) if field == "len" => Some(Type::named("u64")),
        _ => None,
    }
}

fn collect_stmt(
    items: &[&Item],
    stmt: &crate::ast::Stmt,
    line: usize,
    column: usize,
    scope: &mut Scope,
) {
    match &stmt.kind {
        StmtKind::Let {
            name, ty, value, ..
        } => {
            let ty = ty.clone().or_else(|| {
                value
                    .as_ref()
                    .and_then(|value| expr_type(items, scope, value))
            });
            if let Some(ty) = ty {
                scope.vars.insert(name.clone(), ty);
            }
        }
        StmtKind::ForRange {
            variable, start, ..
        } => {
            if let Some(ty) = expr_type(items, scope, start) {
                scope.vars.insert(variable.clone(), ty);
            }
        }
        StmtKind::ForEach {
            variable, iterable, ..
        } => {
            if let Some(element) = match expr_type(items, scope, iterable) {
                Some(Type::Slice(element, _)) => Some(*element),
                Some(Type::Array(array)) => Some(*array.element),
                _ => None,
            } {
                scope.vars.insert(variable.clone(), element);
            }
        }
        StmtKind::Guard {
            name,
            ty,
            value,
            body,
        } => {
            let ty = ty.clone().or_else(|| expr_type(items, scope, value));
            if let Some(ty) = ty {
                scope.vars.insert(name.clone(), ty);
            }
            if block_contains(body, line) {
                collect_block(items, body, line, column, scope);
            }
        }
        StmtKind::If {
            then_block,
            else_branch,
            ..
        } => {
            if block_contains(then_block, line) {
                collect_block(items, then_block, line, column, scope);
            }
            match else_branch {
                Some(ElseBranch::Block(block)) if block_contains(block, line) => {
                    collect_block(items, block, line, column, scope);
                }
                Some(ElseBranch::If(nested)) => {
                    if line >= nested.span.line {
                        collect_stmt(items, nested, line, column, scope);
                    }
                }
                _ => {}
            }
        }
        StmtKind::While { body, .. }
        | StmtKind::Protect(body)
        | StmtKind::Region(body)
        | StmtKind::Unsafe(body) => {
            if block_contains(body, line) {
                collect_block(items, body, line, column, scope);
            }
        }
        _ => {}
    }
}

fn collect_block(items: &[&Item], block: &Block, line: usize, column: usize, scope: &mut Scope) {
    for stmt in &block.statements {
        if stmt.span.line > line {
            break;
        }
        collect_stmt(items, stmt, line, column, scope);
    }
}

/// The bindings and type parameters visible at the cursor.
fn scope_at(items: &[&Item], line: usize, column: usize) -> Scope {
    let mut scope = Scope::default();
    for item in items {
        if let Item::Global(global) = *item {
            let ty = global
                .ty
                .clone()
                .or_else(|| expr_type(items, &scope, &global.value));
            if let Some(ty) = ty {
                scope.vars.insert(global.name.clone(), ty);
            }
        }
    }
    if let Some(function) = enclosing_function(items, line) {
        for param in &function.params {
            let ty = if param.variadic {
                Type::slice(param.ty.clone())
            } else {
                param.ty.clone()
            };
            scope.vars.insert(param.name.clone(), ty);
        }
        for param in &function.type_params {
            scope.types.push(param.name.clone());
        }
        collect_block(items, &function.body, line, column, &mut scope);
    }
    scope
}

fn item(label: impl Into<String>, kind: u8, detail: impl Into<String>) -> CompletionItem {
    CompletionItem {
        label: label.into(),
        kind,
        detail: detail.into(),
    }
}

/// Fields after `value.`, variants after a mark/choice name or value, and
/// `len` on slices and arrays. `None` means the cursor is not after a dot.
/// An empty list is still an answer: member completion must not fall back to
/// unrelated scope names when the receiver type is unknown.
pub fn member_completions(
    items: &[&Item],
    source: &str,
    line: usize,
    column: usize,
) -> Option<Vec<CompletionItem>> {
    let (chain, prefix) = member_context(&line_before_cursor(source, line, column))?;
    let scope = scope_at(items, line, column);
    let base = chain.first()?;
    let mut found = Vec::new();
    let ty = scope.vars.get(base).cloned();
    if let Some(ty) = ty {
        let mut ty = ty;
        for field in &chain[1..] {
            ty = field_type(items, &ty, field)?;
        }
        found = match &ty {
            Type::Named(name, _) | Type::Generic(name, _, _) => match declaration(items, name) {
                Some(Item::Interface(shape)) => shape
                    .fields
                    .iter()
                    .filter(|field| field.name.starts_with(&prefix))
                    .map(|field| {
                        item(
                            field.name.clone(),
                            KIND_FIELD,
                            format!("{}: {}", field.name, type_text(&field.ty)),
                        )
                    })
                    .collect(),
                Some(Item::Mark(mark)) => mark
                    .variants
                    .iter()
                    .filter(|variant| variant.name.starts_with(&prefix))
                    .map(|variant| {
                        item(
                            variant.name.clone(),
                            KIND_ENUM_MEMBER,
                            format!("mark variant {}", variant.name),
                        )
                    })
                    .collect(),
                Some(Item::Choice(choice)) => choice
                    .variants
                    .iter()
                    .filter(|variant| variant.name.starts_with(&prefix))
                    .map(|variant| {
                        item(
                            variant.name.clone(),
                            KIND_ENUM_MEMBER,
                            format!(
                                "{}: {}",
                                variant.name,
                                variant
                                    .ty
                                    .as_ref()
                                    .map(type_text)
                                    .unwrap_or_else(|| "nil".to_string())
                            ),
                        )
                    })
                    .collect(),
                _ => Vec::new(),
            },
            Type::Slice(_, _) | Type::Array(_) => {
                if "len".starts_with(&prefix) {
                    vec![item("len", KIND_PROPERTY, "len: u64")]
                } else {
                    Vec::new()
                }
            }
            _ => Vec::new(),
        };
    } else if chain.len() == 1 {
        // `Mark.Variant` and `Choice.Variant` name the type, not a value.
        if let Some(declared) = declaration(items, base) {
            found = match declared {
                Item::Mark(mark) => mark
                    .variants
                    .iter()
                    .filter(|variant| variant.name.starts_with(&prefix))
                    .map(|variant| {
                        item(
                            variant.name.clone(),
                            KIND_ENUM_MEMBER,
                            format!("mark variant {}", variant.name),
                        )
                    })
                    .collect(),
                Item::Choice(choice) => choice
                    .variants
                    .iter()
                    .filter(|variant| variant.name.starts_with(&prefix))
                    .map(|variant| {
                        item(
                            variant.name.clone(),
                            KIND_ENUM_MEMBER,
                            format!(
                                "{}: {}",
                                variant.name,
                                variant
                                    .ty
                                    .as_ref()
                                    .map(type_text)
                                    .unwrap_or_else(|| "nil".to_string())
                            ),
                        )
                    })
                    .collect(),
                _ => Vec::new(),
            };
        }
    }
    Some(found)
}

fn direction_marker(direction: Direction) -> &'static str {
    match direction {
        Direction::In => "<-",
        Direction::Out => "->",
        Direction::Inout => "<->",
    }
}

/// Parameters of the flow being called, offered at the start of an argument.
/// Loi arguments are positional (`SINTAXE.md` §7), so the label is the
/// parameter name and the detail carries its direction and type: the list
/// answers "what does this call expect here?". Items start at the argument the
/// cursor is in, so earlier parameters are not repeated. `None` means the
/// cursor is not at an empty argument slot of a known flow, and ordinary scope
/// completion has to run instead.
pub fn argument_completions(
    items: &[&Item],
    source: &str,
    line: usize,
    column: usize,
) -> Option<Vec<CompletionItem>> {
    let tokens = crate::tokenize(source, "completion.loi").unwrap_or_default();
    let before_cursor =
        |token: &Token| token.line < line || (token.line == line && token.column < column);
    let is_layout = |token: &Token| matches!(token.kind, TokenKind::Newline | TokenKind::Eof);

    // The innermost unmatched delimiter has to be the call's `(`; a cursor
    // inside a shape literal or a nested slice is not an argument slot.
    let mut open = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if is_layout(token) {
            continue;
        }
        if !before_cursor(token) {
            break;
        }
        match token.kind {
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => open.push(index),
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                open.pop();
            }
            _ => {}
        }
    }
    let paren = *open.last()?;
    if tokens[paren].kind != TokenKind::LParen {
        return None;
    }
    let callee = tokens[..paren]
        .iter()
        .rev()
        .find(|token| !is_layout(token))?;
    if callee.kind != TokenKind::Identifier {
        return None;
    }

    // Arguments already typed: only an empty slot (optionally after a `->` or
    // `<->` marker) gets the parameter list, so typing a value keeps normal
    // scope completion.
    let mut depth = 0usize;
    let mut argument = 0usize;
    let mut empty_slot = true;
    for token in &tokens[paren + 1..] {
        if !before_cursor(token) {
            break;
        }
        match token.kind {
            TokenKind::Newline | TokenKind::Eof => {}
            TokenKind::LParen | TokenKind::LBracket | TokenKind::LBrace => depth += 1,
            TokenKind::RParen | TokenKind::RBracket | TokenKind::RBrace => {
                depth = depth.checked_sub(1)?;
            }
            TokenKind::Comma if depth == 0 => {
                argument += 1;
                empty_slot = true;
            }
            TokenKind::Arrow | TokenKind::ArrowInOut if depth == 0 => {}
            _ if depth == 0 => empty_slot = false,
            _ => {}
        }
    }
    if !empty_slot {
        return None;
    }

    let Item::Function(function) = declaration(items, &callee.lexeme)? else {
        return None;
    };
    if function.params.is_empty() {
        return None;
    }
    // A variadic final parameter collects every trailing argument.
    let variadic = function.params.last().is_some_and(|param| param.variadic);
    let start = if argument < function.params.len() {
        argument
    } else if variadic {
        function.params.len() - 1
    } else {
        return Some(Vec::new());
    };

    let mut found = Vec::new();
    for param in &function.params[start..] {
        let ty = if param.variadic {
            Type::slice(param.ty.clone())
        } else {
            param.ty.clone()
        };
        let marker = if param.variadic {
            "..."
        } else {
            direction_marker(param.direction)
        };
        found.push(item(
            param.name.clone(),
            KIND_VARIABLE,
            format!("{marker} {}: {}", param.name, type_text(&ty)),
        ));
    }
    Some(found)
}

const PRIMITIVE_TYPES: &[&str] = &[
    "bool", "callback", "cstr", "f32", "f64", "i8", "i16", "i32", "i64", "ptr", "u8", "u16", "u32",
    "u64",
];

/// Value bindings visible at the cursor: parameters, `let`s, loop variables,
/// guards and globals (plus the enclosing flow's type parameters). The LSP
/// answers a semantic request first, so locals have to be part of that answer;
/// otherwise only module declarations would be offered.
pub fn scope_bindings(
    items: &[&Item],
    source: &str,
    line: usize,
    column: usize,
) -> Vec<CompletionItem> {
    let scope = scope_at(items, line, column);
    let (prefix, _) = split_tail(&line_before_cursor(source, line, column));
    let mut found = Vec::new();
    for (name, ty) in scope.vars {
        if name.starts_with(&prefix) {
            found.push(item(
                name.clone(),
                KIND_VARIABLE,
                format!("{name}: {}", type_text(&ty)),
            ));
        }
    }
    for name in scope.types {
        if name.starts_with(&prefix) {
            found.push(item(name, KIND_TYPE_PARAMETER, "type parameter"));
        }
    }
    found.sort_by(|left, right| left.label.cmp(&right.label));
    found
}

/// Types after `: `: primitives, declared shapes/marks/choices/opaques and
/// the enclosing flow's type parameters. `None` means this is not a type
/// position, so the caller keeps ordinary scope completion.
pub fn type_completions(
    items: &[&Item],
    source: &str,
    line: usize,
    column: usize,
) -> Option<Vec<CompletionItem>> {
    let prefix = type_context(&line_before_cursor(source, line, column))?;
    let mut found = Vec::new();
    for name in PRIMITIVE_TYPES {
        if name.starts_with(&prefix) {
            found.push(item(*name, KIND_KEYWORD, "type"));
        }
    }
    if let Some(function) = enclosing_function(items, line) {
        for param in &function.type_params {
            if param.name.starts_with(&prefix) {
                found.push(item(
                    param.name.clone(),
                    KIND_TYPE_PARAMETER,
                    "type parameter",
                ));
            }
        }
    }
    for candidate in items {
        let (kind, detail) = match candidate {
            Item::Interface(decl) => (KIND_CLASS, format!("shape {}", decl.name)),
            Item::Mark(decl) => (KIND_ENUM, format!("mark {}", decl.name)),
            Item::Choice(decl) => (KIND_ENUM, format!("choice {}", decl.name)),
            Item::Opaque(decl) => (KIND_CLASS, format!("opaque {}", decl.name)),
            _ => continue,
        };
        let name = candidate.declared_name().unwrap_or_default();
        if name.starts_with(&prefix) {
            found.push(item(name.to_string(), kind, detail));
        }
    }
    let mut seen = std::collections::HashSet::new();
    found.retain(|candidate| seen.insert(candidate.label.clone()));
    Some(found)
}

fn escape(text: &str) -> String {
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

/// True when the cursor sits just after an `@` that starts an attribute name.
fn typing_attribute(source: &str, line: usize, column: usize, prefix: &str) -> bool {
    let Some(text) = source.lines().nth(line.saturating_sub(1)) else {
        return false;
    };
    let chars: Vec<char> = text.chars().collect();
    let end = column.saturating_sub(1).min(chars.len());
    let start = end.saturating_sub(prefix.chars().count());
    start > 0 && chars[start - 1] == '@'
}

/// Completion items for `@`-prefixed declaration attributes.
fn attribute_completions() -> Vec<CompletionItem> {
    crate::attributes::ATTRIBUTE_NAMES
        .iter()
        .map(|name| CompletionItem {
            label: (*name).to_string(),
            kind: KIND_PROPERTY,
            detail: attribute_detail(name).to_string(),
        })
        .collect()
}

fn attribute_detail(name: &str) -> &'static str {
    match name {
        "inline" => "attribute: suggest inlining this flow",
        "noinline" => "attribute: prevent inlining this flow",
        "cold" => "attribute: mark a rarely executed flow",
        "deprecated" => "attribute: warn on use, optional message",
        "nodiscard" => "attribute: warn when the result is ignored",
        "export_name" => "attribute: rename the exported symbol",
        "calling_convention" => "attribute: \"C\", \"system\" or \"stdcall\"",
        "entry" => "attribute: console or windows_gui entry point",
        "cfg" => "attribute: os, arch, feature or target_env condition",
        "packed" => "attribute: remove shape padding",
        _ => "attribute",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn declarations(source: &str) -> Vec<Item> {
        let tokens = crate::tokenize(source, "main.loi").expect("tokenize");
        crate::parse(tokens).expect("parse").items
    }

    fn items_at(source: &str, line: usize, column: usize) -> Vec<CompletionItem> {
        let items = declarations(source);
        let declarations = items.iter().collect::<Vec<_>>();
        member_completions(&declarations, source, line, column).unwrap_or_default()
    }

    fn types_at(source: &str, line: usize, column: usize) -> Vec<CompletionItem> {
        let items = declarations(source);
        let declarations = items.iter().collect::<Vec<_>>();
        type_completions(&declarations, source, line, column).unwrap_or_default()
    }

    fn arguments_at(source: &str, line: usize, column: usize) -> Option<Vec<CompletionItem>> {
        let items = declarations(source);
        let declarations = items.iter().collect::<Vec<_>>();
        argument_completions(&declarations, source, line, column)
    }

    #[test]
    fn member_completion_lists_fields_of_the_receiver_shape() {
        let source = "shape Vec2 {\n    x: f64\n    y: f64\n}\n\nshape Particle {\n    pos: Vec2\n    mass: f64\n}\n\nflow main => i32 {\n    mut p: Particle\n    p.pos\n    => 0\n}\n";
        let items = items_at(source, 13, 7);
        let labels = items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>();
        assert!(labels.contains(&"pos"), "missing pos: {labels:?}");
        assert!(labels.contains(&"mass"), "missing mass: {labels:?}");
        assert!(
            !labels.contains(&"x"),
            "Vec2 leaked into Particle: {labels:?}"
        );
        assert!(
            !labels.contains(&"p"),
            "locals leaked into fields: {labels:?}"
        );
        assert_eq!(items[0].detail, "pos: Vec2");
    }

    #[test]
    fn member_completion_follows_nested_fields_and_prefixes() {
        let source = "shape Vec2 {\n    x: f64\n    y: f64\n}\n\nshape Particle {\n    pos: Vec2\n}\n\nflow main => i32 {\n    mut p: Particle\n    p.pos.x\n    p.pos.y\n    => 0\n}\n";
        let labels = items_at(source, 12, 11)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["x", "y"]);
        let labels = items_at(source, 13, 12)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["y"]);
    }

    #[test]
    fn member_completion_offers_len_for_slices_and_arrays() {
        let source = "flow main => i32 {\n    mut xs: [u8]\n    xs.len\n    => 0\n}\n";
        let items = items_at(source, 3, 8);
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "len");
        assert_eq!(items[0].detail, "len: u64");
    }

    #[test]
    fn member_completion_lists_mark_and_choice_variants() {
        let source = "mark Color [ Red, Green ]\nchoice Result [ Ok: i32, Err: i64 ]\n\nflow main => i32 {\n    Color.Red\n    mut r: Result\n    r.Ok\n    => 0\n}\n";
        let labels = items_at(source, 5, 11)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["Red", "Green"]);
        let labels = items_at(source, 7, 7)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["Ok", "Err"]);
    }

    #[test]
    fn type_completion_offers_primitives_and_declared_types() {
        let source =
            "shape Point {\n    x: i32\n}\n\nflow main => i32 {\n    mut p: Point\n    => 0\n}\n";
        let labels = types_at(source, 6, 12)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        for label in ["i32", "u8", "bool", "Point"] {
            assert!(
                labels.iter().any(|item| item == label),
                "missing {label}: {labels:?}"
            );
        }
        assert!(
            !labels.iter().any(|item| item == "flow"),
            "keyword in types: {labels:?}"
        );
    }

    #[test]
    fn type_completion_filters_by_prefix() {
        let source =
            "shape Point {\n    x: i32\n}\n\nflow main => i32 {\n    mut p: Point\n    => 0\n}\n";
        let labels = types_at(source, 6, 14)
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["Point"]);
    }

    #[test]
    fn ordinary_positions_are_not_member_or_type_completions() {
        let source = "flow main => i32 {\n    => pr\n}\n";
        let items = declarations(source);
        let declarations = items.iter().collect::<Vec<_>>();
        assert!(member_completions(&declarations, source, 2, 9).is_none());
        assert!(type_completions(&declarations, source, 2, 9).is_none());
    }

    #[test]
    fn argument_completion_lists_the_callee_parameters_with_name_and_type() {
        let source = "flow clamp\n    <- v: f64\n    <- lo: f64\n    <- hi: f64\n    => f64\n{\n    => v\n}\n\nflow main => i32 {\n    clamp(0, 0, 0)\n    => 0\n}\n";
        let items = arguments_at(source, 11, 11).expect("inside clamp(");
        let labels = items
            .iter()
            .map(|item| item.label.as_str())
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["v", "lo", "hi"]);
        assert_eq!(items[0].detail, "<- v: f64");
        assert_eq!(items[1].detail, "<- lo: f64");
    }

    #[test]
    fn argument_completion_starts_at_the_argument_under_the_cursor() {
        let source = "flow clamp\n    <- v: f64\n    <- lo: f64\n    <- hi: f64\n    => f64\n{\n    => v\n}\n\nflow main => i32 {\n    clamp(1.0, 0, 0)\n    => 0\n}\n";
        let labels = arguments_at(source, 11, 16)
            .expect("second argument")
            .into_iter()
            .map(|item| item.label)
            .collect::<Vec<_>>();
        assert_eq!(labels, vec!["lo", "hi"]);
    }

    #[test]
    fn argument_completion_shows_direction_markers_and_variadic_params() {
        let source = "flow bounce\n    <-> p: Particle\n    <- axis: u8\n{\n}\n\nflow log\n    <- fmt: [u8]\n    ... xs: i32\n{\n}\n\nflow main => i32 {\n    bounce(<-> 0, 0)\n    log([u8:], 1, 2)\n    => 0\n}\n";
        let items = arguments_at(source, 14, 16).expect("inside bounce(");
        assert_eq!(items[0].detail, "<-> p: Particle");
        let items = arguments_at(source, 15, 16).expect("inside log(");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].label, "xs");
        assert_eq!(items[0].detail, "... xs: [i32]");
    }

    #[test]
    fn argument_completion_ignores_positions_that_are_not_argument_slots() {
        let source = "shape Vec2 {\n    x: i32\n}\n\nflow world_new\n    <- count: u32\n    <- size: Vec2\n{\n}\n\nflow main => i32 {\n    world_new(1, Vec2 { x: 1 }, 1)\n    world_new(count, 1, 1)\n    => 0\n}\n";
        // Inside the shape literal, not in the call's argument list.
        assert!(arguments_at(source, 12, 25).is_none());
        // Typing a value keeps ordinary scope completion.
        assert!(arguments_at(source, 13, 20).is_none());
        // A call to a name that is not a flow has no parameter list.
        let source = "flow main => i32 {\n    print(1)\n    => 0\n}\n";
        assert!(arguments_at(source, 2, 11).is_none());
        // Too many positional arguments: no parameter to suggest.
        let source =
            "flow one\n    <- a: i32\n{\n}\n\nflow main => i32 {\n    one(1, 2)\n    => 0\n}\n";
        assert_eq!(arguments_at(source, 7, 11), Some(Vec::new()));
    }

    #[test]
    fn prefix_and_position_filter_candidates() {
        let source =
            "flow main => i32 {\n    mut alpha: i32 <- 1\n    mut beta: i32 <- 2\n    => alp\n}\n";
        let items = completions(source, "main.loi", 4, 11);
        assert!(items.iter().any(|item| item.label == "alpha"));
        assert!(!items.iter().any(|item| item.label == "beta"));
    }
}
