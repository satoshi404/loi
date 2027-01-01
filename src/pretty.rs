//! Stable pretty-printer for the Loi AST.
//!
//! Formatting is deliberately simple: four-space indentation, one declaration
//! or statement per line, and expressions printed with the minimum parentheses
//! needed to preserve the AST. [`format_program_with_comments`] reattaches the
//! `//` comments recovered by the lexer, anchored to the source lines of the
//! declarations and statements they surround.

use std::collections::BTreeMap;
use std::collections::HashMap;

use crate::ast::*;
use crate::lexer::Comment;

const PREC_OR: u8 = 1;
const PREC_AND: u8 = 2;
const PREC_COMPARE: u8 = 3;
const PREC_BIT_OR: u8 = 4;
const PREC_BIT_XOR: u8 = 5;
const PREC_BIT_AND: u8 = 6;
const PREC_SHIFT: u8 = 7;
const PREC_ADD: u8 = 8;
const PREC_MUL: u8 = 9;
const PREC_CAST: u8 = 10;
const PREC_UNARY: u8 = 11;
const PREC_POSTFIX: u8 = 12;
const PREC_ATOM: u8 = 13;

/// Format a complete program as canonical Loi source.
pub fn format_program(program: &Program) -> String {
    PrettyPrinter::new().format(program)
}

/// Format a complete program while preserving `//` comments.
///
/// `comments` must be the list returned by [`crate::tokenize_with_comments`]
/// for the same source that produced `program`.
pub fn format_program_with_comments(program: &Program, comments: &[Comment]) -> String {
    PrettyPrinter::with_comments(comments.to_vec()).format(program)
}

/// Format a single expression.
pub fn format_expr(expr: &Expr) -> String {
    expr_str(expr, 0)
}

fn format_with_value(value: &WithValue) -> String {
    match value {
        WithValue::Bool(value) => value.to_string(),
        WithValue::Integer(value) => value.to_string(),
        WithValue::String(value) => format!("\"{}\"", escape_string(value)),
        WithValue::Identifier(value) => value.clone(),
    }
}

fn format_attribute(attr: &Attribute) -> String {
    format!("@{}{}", attr.name, format_attribute_args(&attr.args))
}

fn format_attribute_args(args: &[AttributeArg]) -> String {
    if args.is_empty() {
        return String::new();
    }
    let parts = args
        .iter()
        .map(|arg| match &arg.key {
            Some(key) => format!("{key} = {}", arg.value),
            None => arg.value.to_string(),
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("({parts})")
}

/// Format a type using Flow Syntax (`[T]`).
pub fn format_type(ty: &Type) -> String {
    match ty {
        Type::Named(name, _) => name.clone(),
        Type::Never(_) => "!".to_string(),
        Type::Array(array) => format!(
            "[{}; {}]",
            format_type(&array.element),
            expr_to_string(&array.size)
        ),
        Type::Slice(element, _) => format!("[{}]", format_type(element)),
        Type::Generic(name, args, _) => format!(
            "{name}<{}>",
            args.iter().map(format_type).collect::<Vec<_>>().join(", ")
        ),
        Type::Callback { params, result, .. } => {
            let params = params
                .iter()
                .map(format_type)
                .collect::<Vec<_>>()
                .join(", ");
            match result {
                Some(result) => format!("callback({params}) => {}", format_type(result)),
                None => format!("callback({params})"),
            }
        }
    }
}

/// Convert an expression to a string for display purposes.
fn expr_to_string(expr: &Expr) -> String {
    match &expr.kind {
        ExprKind::Int(text) => text.clone(),
        ExprKind::Float(text) => text.clone(),
        ExprKind::Binary { op, left, right } => {
            format!(
                "({} {:?} {})",
                expr_to_string(left),
                op,
                expr_to_string(right)
            )
        }
        ExprKind::Unary { op, operand } => {
            format!("{:?}{}", op, expr_to_string(operand))
        }
        _ => format!("<expr:{}>", expr.span.line),
    }
}

fn format_type_params(params: &[TypeParam]) -> String {
    if params.is_empty() {
        return String::new();
    }
    let rendered = params
        .iter()
        .map(|param| {
            if param.bounds.is_empty() {
                param.name.clone()
            } else {
                let bounds = param
                    .bounds
                    .iter()
                    .map(|bound| bound.to_string())
                    .collect::<Vec<_>>()
                    .join(" + ");
                format!("{}: {}", param.name, bounds)
            }
        })
        .collect::<Vec<_>>()
        .join(", ");
    format!("<{rendered}>")
}

fn format_type_args(args: &[Type]) -> String {
    if args.is_empty() {
        String::new()
    } else {
        format!(
            "<{}>",
            args.iter().map(format_type).collect::<Vec<_>>().join(", ")
        )
    }
}

struct PrettyPrinter {
    output: String,
    indent: usize,
    /// Comments that occupied a line of their own, in source order.
    standalone: Vec<Comment>,
    next_standalone: usize,
    /// Comments that followed code on their source line, in source order.
    trailing: Vec<Comment>,
    /// Byte offset of the newline ending the last output line anchored to each
    /// source line. A trailing comment is inserted there, after the last token
    /// that source line produced, rather than after the first one.
    line_ends: HashMap<usize, usize>,
}

impl PrettyPrinter {
    fn new() -> Self {
        Self::with_comments(Vec::new())
    }

    fn with_comments(comments: Vec<Comment>) -> Self {
        let mut standalone = Vec::new();
        let mut trailing = Vec::new();
        for comment in comments {
            if comment.trailing {
                trailing.push(comment);
            } else {
                standalone.push(comment);
            }
        }
        Self {
            output: String::new(),
            indent: 0,
            standalone,
            next_standalone: 0,
            trailing,
            line_ends: HashMap::new(),
        }
    }

    fn format(mut self, program: &Program) -> String {
        for (index, item) in program.items.iter().enumerate() {
            if index > 0 {
                self.output.push('\n');
            }
            self.item(item);
        }
        self.flush_remaining_comments();
        self.attach_trailing_comments();
        self.output
    }

    fn line(&mut self, text: impl AsRef<str>) {
        for _ in 0..self.indent {
            self.output.push_str("    ");
        }
        self.output.push_str(text.as_ref());
        self.output.push('\n');
    }

    /// Emit a line anchored to `source_line`.
    ///
    /// Standalone comments before that source line are printed first. A
    /// trailing comment is attached later, once every output line for that
    /// source line is known, so it follows the last token instead of the first.
    fn line_at(&mut self, source_line: usize, text: impl AsRef<str>) {
        self.flush_comments_before(source_line);
        self.line(text);
        self.anchor(source_line);
    }

    /// Remember that the current output line came from `source_line`.
    fn anchor(&mut self, source_line: usize) {
        if self.output.ends_with('\n') {
            self.line_ends.insert(source_line, self.output.len() - 1);
        }
    }

    fn flush_comments_before(&mut self, source_line: usize) {
        while let Some(comment) = self.standalone.get(self.next_standalone) {
            if comment.line >= source_line {
                break;
            }
            let text = comment.text.clone();
            self.next_standalone += 1;
            self.line(text);
        }
    }

    fn flush_remaining_comments(&mut self) {
        while let Some(comment) = self.standalone.get(self.next_standalone) {
            let text = comment.text.clone();
            self.next_standalone += 1;
            self.line(text);
        }
    }

    /// Insert each trailing comment after the last output line anchored to its
    /// source line. Insertions run from the end of the buffer so earlier byte
    /// offsets stay valid; several comments on one line keep their source order.
    fn attach_trailing_comments(&mut self) {
        let mut insertions: BTreeMap<usize, Vec<String>> = BTreeMap::new();
        let mut orphans = Vec::new();
        for comment in &self.trailing {
            match self.line_ends.get(&comment.line) {
                Some(&position) => insertions
                    .entry(position)
                    .or_default()
                    .push(format!(" {}", comment.text)),
                None => orphans.push(comment.text.clone()),
            }
        }
        for (position, texts) in insertions.into_iter().rev() {
            self.output.insert_str(position, &texts.concat());
        }
        for text in orphans {
            self.line(text);
        }
    }

    fn item(&mut self, item: &Item) {
        let declarations: &[Attribute] = match item {
            Item::Interface(decl) => &decl.attributes,
            Item::Mark(decl) => &decl.attributes,
            Item::Choice(decl) => &decl.attributes,
            Item::Opaque(decl) => &decl.attributes,
            Item::Global(decl) => &decl.attributes,
            Item::Function(decl) => &decl.attributes,
            Item::Import(_) => &[],
        };
        for attr in declarations {
            let args = format_attribute_args(&attr.args);
            self.line_at(attr.span.line, format!("@{}{args}", attr.name));
        }
        let with_attrs = match item {
            Item::Interface(decl) => decl.with_attrs.as_ref(),
            Item::Mark(decl) => decl.with_attrs.as_ref(),
            Item::Choice(decl) => decl.with_attrs.as_ref(),
            Item::Opaque(decl) => decl.with_attrs.as_ref(),
            Item::Global(decl) => decl.with_attrs.as_ref(),
            Item::Function(decl) => decl.with_attrs.as_ref(),
            Item::Import(_) => None,
        };
        if let Some(attrs) = with_attrs {
            self.with_block(attrs);
        }
        match item {
            Item::Import(import) => {
                for attr in &import.attributes {
                    self.line_at(import.span.line, &format_attribute(attr));
                }
                let prefix = if import.public { "open " } else { "" };
                let rendered = match &import.kind {
                    ImportKind::Path { path, alias, .. } => {
                        let alias = alias
                            .as_ref()
                            .map(|name| format!(" as {}", name.name))
                            .unwrap_or_default();
                        format!("{prefix}import \"{}\"{alias}", escape_string(path))
                    }
                    ImportKind::Logical { segments, alias } => {
                        let alias = alias
                            .as_ref()
                            .map(|name| format!(" as {}", name.name))
                            .unwrap_or_default();
                        let path = segments
                            .iter()
                            .map(|segment| segment.name.as_str())
                            .collect::<Vec<_>>()
                            .join("::");
                        format!("{prefix}import {path}{alias}")
                    }
                    ImportKind::Group { base, items } => {
                        let base = base
                            .iter()
                            .map(|segment| segment.name.as_str())
                            .collect::<Vec<_>>()
                            .join("::");
                        let mut parts = Vec::with_capacity(items.len());
                        for item in items {
                            if let Some(alias) = &item.alias {
                                parts.push(format!("{} as {}", item.name.name, alias.name));
                            } else {
                                parts.push(item.name.name.clone());
                            }
                        }
                        format!("{prefix}import {base}::{{{}}}", parts.join(", "))
                    }
                };
                self.line_at(import.span.line, rendered)
            }
            Item::Interface(interface) => self.interface(interface),
            Item::Mark(mark) => self.mark(mark),
            Item::Choice(choice) => self.choice(choice),
            Item::Opaque(opaque) => self.opaque(opaque),
            Item::Global(global) => self.global(global),
            Item::Function(function) => self.function(function),
        }
    }

    fn with_block(&mut self, attrs: &WithBlock) {
        if attrs.attrs.is_empty() {
            self.line_at(attrs.span.line, "with {}");
            return;
        }
        self.line_at(attrs.span.line, "with {");
        self.indent += 1;
        for attr in &attrs.attrs {
            self.line_at(
                attr.span.line,
                format!("{}: {}", attr.key, format_with_value(&attr.value)),
            );
        }
        self.indent -= 1;
        self.line("}");
    }

    fn global(&mut self, global: &GlobalDecl) {
        let mutable = if global.mutable { "mut " } else { "" };
        let ty = global
            .ty
            .as_ref()
            .map(|ty| format!(": {}", format_type(ty)))
            .unwrap_or_default();
        self.line_at(
            global.span.line,
            format!(
                "{}{}{}{} <- {}",
                visibility_prefix(global.visibility),
                mutable,
                global.name,
                ty,
                format_expr(&global.value)
            ),
        );
    }

    fn mark(&mut self, mark: &MarkDecl) {
        let prefix = visibility_prefix(mark.visibility);
        let inner = mark
            .variants
            .iter()
            .map(|variant| variant.name.clone())
            .collect::<Vec<_>>()
            .join(", ");
        let header = if mark.variants.is_empty() {
            format!("{prefix}mark {} {{}}", mark.name)
        } else {
            format!("{prefix}mark {} {{ {inner} }}", mark.name)
        };

        if header.len() <= 100 {
            self.line_at(mark.span.line, header);
            // A trailing comment after `}` belongs to this single output line
            // even when the closing brace was on another source line.
            self.anchor(mark.close_line);
        } else {
            self.line_at(mark.span.line, format!("{prefix}mark {} {{", mark.name));
            self.indent += 1;
            for variant in &mark.variants {
                self.line_at(variant.span.line, &variant.name);
            }
            self.indent -= 1;
            self.line_at(mark.close_line, "}");
        }
    }

    fn choice(&mut self, choice: &ChoiceDecl) {
        let prefix = visibility_prefix(choice.visibility);
        let type_params = format_type_params(&choice.type_params);
        let inner = choice
            .variants
            .iter()
            .map(format_choice_variant)
            .collect::<Vec<_>>()
            .join(", ");
        let header = if choice.variants.is_empty() {
            format!("{prefix}choice {}{type_params} {{}}", choice.name)
        } else {
            format!("{prefix}choice {}{type_params} {{ {inner} }}", choice.name)
        };

        if header.len() <= 100 {
            self.line_at(choice.span.line, header);
            self.anchor(choice.close_line);
        } else {
            self.line_at(
                choice.span.line,
                format!("{prefix}choice {}{type_params} {{", choice.name),
            );
            self.indent += 1;
            for variant in &choice.variants {
                self.line_at(variant.span.line, format_choice_variant(variant));
            }
            self.indent -= 1;
            self.line_at(choice.close_line, "}");
        }
    }

    fn opaque(&mut self, opaque: &OpaqueDecl) {
        self.line_at(
            opaque.span.line,
            format!(
                "{}opaque {}",
                visibility_prefix(opaque.visibility),
                opaque.name
            ),
        );
    }

    fn interface(&mut self, interface: &InterfaceDecl) {
        let type_params = format_type_params(&interface.type_params);
        if interface.fields.is_empty() {
            self.line_at(
                interface.span.line,
                format!(
                    "{}shape {}{} {{}}",
                    visibility_prefix(interface.visibility),
                    interface.name,
                    type_params
                ),
            );
            // An empty shape prints its braces on the header line, so a
            // comment after `}` on a later source line still belongs there.
            self.anchor(interface.close_line);
            self.flush_comments_before(interface.close_line);
            return;
        }

        self.line_at(
            interface.span.line,
            format!(
                "{}shape {}{} {{",
                visibility_prefix(interface.visibility),
                interface.name,
                type_params
            ),
        );
        self.indent += 1;
        for field in &interface.fields {
            let mut text = format!("{}: {}", field.name, format_type(&field.ty));
            if let Some(default) = &field.default {
                text.push_str(" = ");
                text.push_str(&format_expr(default));
            }
            self.line_at(field.span.line, text);
        }
        self.flush_comments_before(interface.close_line);
        self.indent -= 1;
        self.line_at(interface.close_line, "}");
    }

    fn function(&mut self, function: &FunctionDecl) {
        let prefix = if function.external { "extern " } else { "" };
        // Keep every effect modifier in the formatted source. Dropping one
        // changes the meaning of the declaration and breaks parse/format/parse.
        let mut modifiers = String::new();
        if function.async_ {
            modifiers.push_str("async ");
        }
        if function.comptime_protect {
            modifiers.push_str("comptime protect ");
        } else if function.comptime {
            modifiers.push_str("comptime ");
        }
        if function.pure {
            modifiers.push_str("pure ");
        }
        if function.io {
            modifiers.push_str("io ");
        }
        if function.allocates {
            modifiers.push_str("alloc ");
        }
        if function.protect {
            modifiers.push_str("protect ");
        }
        if function.unsafe_ {
            modifiers.push_str("unsafe ");
        }
        let type_params = format_type_params(&function.type_params);
        let link_name = function
            .link_name
            .as_ref()
            .map(|symbol| format!(" as {symbol}"))
            .unwrap_or_default();
        let header = format!(
            "{}{prefix}{modifiers}flow {}{type_params}{link_name}",
            visibility_prefix(function.visibility),
            function.name
        );

        if function.external {
            self.extern_function(&header, function);
            return;
        }

        if function.params.is_empty() && function.return_type.is_none() {
            self.line_at(function.span.line, format!("{header} {{"));
            self.indent += 1;
            self.statements(&function.body);
            self.indent -= 1;
            self.line_at(function.body.close_line, "}");
            return;
        }

        self.line_at(function.span.line, header);
        self.indent += 1;
        for param in &function.params {
            self.line_at(param.span.line, param_text(param));
        }
        if let Some(return_type) = &function.return_type {
            self.line_at(
                return_type.span().line,
                format!("=> {}", format_type(return_type)),
            );
        }
        self.indent -= 1;
        self.line_at(function.body.open_line, "{");
        self.indent += 1;
        self.statements(&function.body);
        self.indent -= 1;
        self.line_at(function.body.close_line, "}");
    }

    fn extern_function(&mut self, header: &str, function: &FunctionDecl) {
        if function.params.is_empty() && function.return_type.is_none() {
            self.line_at(function.span.line, header);
            return;
        }

        self.line_at(function.span.line, header);
        self.indent += 1;
        for param in &function.params {
            self.line_at(param.span.line, param_text(param));
        }
        if let Some(return_type) = &function.return_type {
            self.line_at(
                return_type.span().line,
                format!("=> {}", format_type(return_type)),
            );
        }
        self.indent -= 1;
    }

    fn statements(&mut self, block: &Block) {
        for statement in &block.statements {
            self.statement(statement);
        }
        self.flush_comments_before(block.close_line);
    }

    fn statement(&mut self, statement: &Stmt) {
        let source_line = statement.span.line;
        match &statement.kind {
            StmtKind::Let {
                mutable,
                name,
                ty,
                value,
            } => {
                let mut text = if *mutable {
                    format!("mut {name}")
                } else {
                    name.clone()
                };
                if let Some(ty) = ty {
                    text.push_str(": ");
                    text.push_str(&format_type(ty));
                }
                if let Some(value) = value {
                    text.push_str(" <- ");
                    text.push_str(&format_expr(value));
                }
                self.line_at(source_line, text);
            }
            StmtKind::Assign { target, op, value } => {
                self.line_at(
                    source_line,
                    format!(
                        "{} {} {}",
                        format_expr(target),
                        assign_op_name(*op),
                        format_expr(value)
                    ),
                );
            }
            StmtKind::Expr(expr) => self.line_at(source_line, format_expr(expr)),
            StmtKind::Splice(expr) => {
                self.line_at(source_line, format!("splice {}", format_expr(expr)))
            }
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => self.if_statement(condition, then_block, else_branch, "", source_line),
            StmtKind::While { condition, body } => {
                self.line_at(source_line, format!("while {} {{", expr_str(condition, 0)));
                self.indent += 1;
                self.statements(body);
                self.indent -= 1;
                self.line_at(body.close_line, "}");
            }
            StmtKind::ForRange {
                variable,
                start,
                end,
                body,
            } => {
                self.line_at(
                    source_line,
                    format!(
                        "for {} in {}..{} {{",
                        variable,
                        expr_str(start, 0),
                        expr_str(end, 0)
                    ),
                );
                self.indent += 1;
                self.statements(body);
                self.indent -= 1;
                self.line_at(body.close_line, "}");
            }
            StmtKind::ForEach {
                index,
                direction,
                variable,
                iterable,
                body,
            } => {
                let binding = match index {
                    Some(index) => format!("{index}, {}", direction_glyph(*direction)),
                    None => direction_glyph(*direction).to_string(),
                };
                self.line_at(
                    source_line,
                    format!(
                        "for {} {} in {} {{",
                        binding,
                        variable,
                        expr_str(iterable, 0)
                    ),
                );
                self.indent += 1;
                self.statements(body);
                self.indent -= 1;
                self.line_at(body.close_line, "}");
            }
            StmtKind::Protect(body) => {
                self.line_at(source_line, "protect {");
                self.indent += 1;
                self.statements(body);
                self.indent -= 1;
                self.line_at(body.close_line, "}");
            }
            StmtKind::Region(body) => {
                self.line_at(source_line, "region {");
                self.indent += 1;
                self.statements(body);
                self.indent -= 1;
                self.line_at(body.close_line, "}");
            }
            StmtKind::Unsafe(body) => {
                self.line_at(source_line, "unsafe {");
                self.indent += 1;
                self.statements(body);
                self.indent -= 1;
                self.line_at(body.close_line, "}");
            }
            StmtKind::Guard {
                name,
                ty,
                value,
                body,
            } => {
                let mut text = format!("guard {name}");
                if let Some(ty) = ty {
                    text.push_str(": ");
                    text.push_str(&format_type(ty));
                }
                text.push_str(" <- ");
                text.push_str(&format_expr(value));
                text.push_str(" {");
                self.line_at(source_line, text);
                self.indent += 1;
                self.statements(body);
                self.indent -= 1;
                self.line_at(body.close_line, "}");
            }
            StmtKind::Return(value) => {
                let text = match value {
                    Some(value) => format!("=> {}", format_expr(value)),
                    None => "=>".to_string(),
                };
                self.line_at(source_line, text);
            }
            StmtKind::Continue => self.line_at(source_line, "continue"),
            StmtKind::Break => self.line_at(source_line, "break"),
        }
    }

    fn if_statement(
        &mut self,
        condition: &Expr,
        then_block: &Block,
        else_branch: &Option<ElseBranch>,
        prefix: &str,
        source_line: usize,
    ) {
        self.line_at(
            source_line,
            format!("{}if {} {{", prefix, expr_str(condition, 0)),
        );
        self.indent += 1;
        self.statements(then_block);
        self.indent -= 1;

        match else_branch {
            None => self.line_at(then_block.close_line, "}"),
            Some(ElseBranch::Block(block)) => {
                self.line_at(then_block.close_line, "} else {");
                self.indent += 1;
                self.statements(block);
                self.indent -= 1;
                self.line_at(block.close_line, "}");
            }
            Some(ElseBranch::If(inner)) => {
                if let StmtKind::If {
                    condition,
                    then_block,
                    else_branch,
                } = &inner.as_ref().kind
                {
                    self.if_statement(
                        condition,
                        then_block,
                        else_branch,
                        "} else ",
                        then_block.close_line,
                    );
                }
            }
        }
    }
}

fn escape_string(text: &str) -> String {
    let mut escaped = String::new();
    for ch in text.chars() {
        match ch {
            '\\' => escaped.push_str("\\\\"),
            '"' => escaped.push_str("\\\""),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            '\0' => escaped.push_str("\\0"),
            other if (other as u32) < 0x20 || other == '\u{7f}' => {
                escaped.push_str(&format!("\\x{:02x}", other as u32));
            }
            other => escaped.push(other),
        }
    }
    escaped
}

fn escape_char(byte: u8) -> String {
    match byte {
        b'\\' => "\\\\".to_string(),
        b'\'' => "\\'".to_string(),
        b'\n' => "\\n".to_string(),
        b'\r' => "\\r".to_string(),
        b'\t' => "\\t".to_string(),
        b'\0' => "\\0".to_string(),
        other if other < 0x20 || other == 0x7f => format!("\\x{:02x}", other),
        other => other.to_string(),
    }
}

fn visibility_prefix(visibility: Visibility) -> &'static str {
    match visibility {
        Visibility::Visible => "open ",
        Visibility::Hidden => "",
    }
}

fn direction_glyph(direction: Direction) -> &'static str {
    match direction {
        Direction::In => "<-",
        Direction::Out => "->",
        Direction::Inout => "<->",
    }
}

fn param_text(param: &Param) -> String {
    if param.variadic {
        format!("... {}: {}", param.name, format_type(&param.ty))
    } else {
        format!(
            "{} {}: {}",
            direction_glyph(param.direction),
            param.name,
            format_type(&param.ty)
        )
    }
}

fn assign_op_name(op: AssignOp) -> &'static str {
    match op {
        AssignOp::Assign => "=",
        AssignOp::Add => "+=",
        AssignOp::Sub => "-=",
        AssignOp::Mul => "*=",
        AssignOp::Div => "/=",
        AssignOp::Mod => "%=",
        AssignOp::BitAnd => "&=",
        AssignOp::BitOr => "|=",
        AssignOp::BitXor => "^=",
        AssignOp::Shl => "<<=",
        AssignOp::Shr => ">>=",
    }
}

fn binary_op_name(op: BinaryOp) -> &'static str {
    match op {
        BinaryOp::Or => "or",
        BinaryOp::And => "and",
        BinaryOp::Is => "is",
        BinaryOp::Eq => "==",
        BinaryOp::Neq => "!=",
        BinaryOp::Lt => "<",
        BinaryOp::Lte => "<=",
        BinaryOp::Gt => ">",
        BinaryOp::Gte => ">=",
        BinaryOp::BitOr => "|",
        BinaryOp::BitXor => "^",
        BinaryOp::BitAnd => "&",
        BinaryOp::Shl => "<<",
        BinaryOp::Shr => ">>",
        BinaryOp::Add => "+",
        BinaryOp::Sub => "-",
        BinaryOp::Mul => "*",
        BinaryOp::Div => "/",
        BinaryOp::Mod => "%",
    }
}

fn binary_op_precedence(op: BinaryOp) -> u8 {
    match op {
        BinaryOp::Or => PREC_OR,
        BinaryOp::And => PREC_AND,
        BinaryOp::Is
        | BinaryOp::Eq
        | BinaryOp::Neq
        | BinaryOp::Lt
        | BinaryOp::Lte
        | BinaryOp::Gt
        | BinaryOp::Gte => PREC_COMPARE,
        BinaryOp::BitOr => PREC_BIT_OR,
        BinaryOp::BitXor => PREC_BIT_XOR,
        BinaryOp::BitAnd => PREC_BIT_AND,
        BinaryOp::Shl | BinaryOp::Shr => PREC_SHIFT,
        BinaryOp::Add | BinaryOp::Sub => PREC_ADD,
        BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod => PREC_MUL,
    }
}

fn parenthesize(text: String, precedence: u8, parent_precedence: u8) -> String {
    if precedence < parent_precedence {
        format!("({text})")
    } else {
        text
    }
}

fn expr_str(expr: &Expr, parent_precedence: u8) -> String {
    match &expr.kind {
        ExprKind::Int(text) | ExprKind::Float(text) | ExprKind::Ident(text) => text.clone(),
        ExprKind::String(text) => format!("\"{}\"", escape_string(text)),
        ExprKind::Bool(value) => value.to_string(),
        ExprKind::Char(value) => format!("'{}'", escape_char(*value)),
        ExprKind::SliceLiteral {
            element_type,
            elements,
        } => {
            let elements = elements
                .iter()
                .map(|element| expr_str(element, 0))
                .collect::<Vec<_>>()
                .join(", ");
            match element_type {
                Some(ty) => {
                    if elements.is_empty() {
                        format!("[{}:]", format_type(ty))
                    } else {
                        format!("[{}: {elements}]", format_type(ty))
                    }
                }
                None => format!("[{elements}]"),
            }
        }
        ExprKind::InterfaceLiteral {
            name,
            type_args,
            fields,
        } => {
            let name = format!("{name}{}", format_type_args(type_args));
            if fields.is_empty() {
                format!("{name}{{}}")
            } else {
                let fields = fields
                    .iter()
                    .map(|field| format!("{}: {}", field.name, expr_str(&field.value, 0)))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{name} {{ {fields} }}")
            }
        }
        ExprKind::Unary { op, operand } => {
            let text = match op {
                UnaryOp::Neg => format!("-{}", expr_str(operand, PREC_UNARY)),
                UnaryOp::Not => format!("not {}", expr_str(operand, PREC_UNARY)),
                UnaryOp::BitNot => format!("~{}", expr_str(operand, PREC_UNARY)),
            };
            parenthesize(text, PREC_UNARY, parent_precedence)
        }
        ExprKind::Binary { op, left, right } => {
            let precedence = binary_op_precedence(*op);
            let text = format!(
                "{} {} {}",
                expr_str(left, precedence),
                binary_op_name(*op),
                expr_str(right, precedence + 1)
            );
            parenthesize(text, precedence, parent_precedence)
        }
        ExprKind::Cast { expr, ty } => {
            let text = format!("{} as {}", expr_str(expr, PREC_CAST + 1), format_type(ty));
            parenthesize(text, PREC_CAST, parent_precedence)
        }
        ExprKind::Call {
            callee,
            type_args,
            args,
        } => {
            let args = args
                .iter()
                .map(|arg| {
                    let value = expr_str(&arg.value, 0);
                    match arg.direction {
                        Direction::In => value,
                        Direction::Out => format!("-> {value}"),
                        Direction::Inout => format!("<-> {value}"),
                    }
                })
                .collect::<Vec<_>>()
                .join(", ");
            let text = format!(
                "{}{}({})",
                expr_str(callee, PREC_POSTFIX),
                format_type_args(type_args),
                args
            );
            parenthesize(text, PREC_POSTFIX, parent_precedence)
        }
        ExprKind::Alloc {
            target,
            element_type,
            count,
        } => {
            let text = format!(
                "alloc(-> {}, {}, {})",
                expr_str(target, 0),
                format_type(element_type),
                expr_str(count, 0)
            );
            parenthesize(text, PREC_ATOM, parent_precedence)
        }
        ExprKind::Move(value) => {
            let text = format!("give({})", expr_str(value, 0));
            parenthesize(text, PREC_ATOM, parent_precedence)
        }
        ExprKind::Copy(value) => {
            let text = format!("clone({})", expr_str(value, 0));
            parenthesize(text, PREC_ATOM, parent_precedence)
        }
        ExprKind::ArrayLiteral { element_type, kind } => {
            let text = match kind {
                ArrayLiteralKind::Repeated(value, size) => {
                    format!("[{}; {}]", expr_str(value, 0), expr_to_string(size))
                }
                ArrayLiteralKind::Explicit(elements) => {
                    let elements = elements
                        .iter()
                        .map(|element| expr_str(element, 0))
                        .collect::<Vec<_>>()
                        .join(", ");
                    match element_type {
                        Some(Type::Array(array)) => format!(
                            "[{}; {}: {}]",
                            format_type(&array.element),
                            expr_to_string(&array.size),
                            elements
                        ),
                        Some(element_type) => {
                            format!("[{}: {}]", format_type(element_type), elements)
                        }
                        None => format!("[{elements}]"),
                    }
                }
            };
            parenthesize(text, PREC_ATOM, parent_precedence)
        }
        ExprKind::Member { base, field } => {
            let text = format!("{}.{}", expr_str(base, PREC_POSTFIX), field);
            parenthesize(text, PREC_POSTFIX, parent_precedence)
        }
        ExprKind::GenericType { name, type_args } => {
            let args = type_args
                .iter()
                .map(format_type)
                .collect::<Vec<_>>()
                .join(", ");
            let text = format!("{name}<{args}>");
            parenthesize(text, PREC_ATOM, parent_precedence)
        }
        ExprKind::Index { base, index } => {
            let text = format!("{}[{}]", expr_str(base, PREC_POSTFIX), expr_str(index, 0));
            parenthesize(text, PREC_POSTFIX, parent_precedence)
        }
        ExprKind::Comptime(inner) => {
            let text = format!("comptime {}", expr_str(inner, PREC_UNARY));
            parenthesize(text, PREC_UNARY, parent_precedence)
        }
        ExprKind::Quote(block) => {
            let text = quote_block_string(block);
            parenthesize(text, PREC_ATOM, parent_precedence)
        }
        ExprKind::Unquote(inner) => parenthesize(format!("unquote({})", expr_str(inner, 0)), PREC_ATOM, parent_precedence),
        ExprKind::Await(inner) => parenthesize(format!("await {}", expr_str(inner, PREC_UNARY)), PREC_UNARY, parent_precedence),
    }
}

/// Render one choice variant: `Name: Type` or `Name` for a payload-free variant.
fn format_choice_variant(variant: &ChoiceVariant) -> String {
    match &variant.ty {
        Some(ty) => format!("{}: {}", variant.name, format_type(ty)),
        None => variant.name.clone(),
    }
}

/// Render a quoted block on its own lines for `format_expr`.
fn quote_block_string(block: &Block) -> String {
    let mut printer = PrettyPrinter::new();
    printer.statements(block);
    let body = printer.output.trim_end_matches('\n');
    let indented = body
        .lines()
        .map(|line| format!("    {line}"))
        .collect::<Vec<_>>()
        .join("\n");
    if indented.is_empty() {
        "quote {\n}".to_string()
    } else {
        format!("quote {{\n{indented}\n}}")
    }
}
