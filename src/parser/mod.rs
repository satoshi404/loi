//! Recursive-descent parser for Loi.
//!
//! The parser consumes the token stream produced by [`crate::lexer`] and
//! builds the AST from [`crate::ast`]. `Newline` tokens are separators between
//! statements, shape fields and call arguments.

use std::fmt;

use crate::ast::*;
use crate::token::{Token, TokenKind};

/// A syntax error with its source position.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParseError {
    pub message: String,
    pub line: usize,
    pub column: usize,
}

impl ParseError {
    fn new(message: impl Into<String>, line: usize, column: usize) -> Self {
        Self {
            message: message.into(),
            line,
            column,
        }
    }
}

impl fmt::Display for ParseError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}: {}", self.line, self.column, self.message)
    }
}

impl std::error::Error for ParseError {}

type ParseResult<T> = Result<T, ParseError>;

/// Parse a complete token stream into a [`Program`].
pub fn parse(tokens: Vec<Token>) -> ParseResult<Program> {
    Parser::new(tokens).parse_program()
}

pub struct Parser {
    tokens: Vec<Token>,
    position: usize,
    /// Tokens rewritten while splitting `>>` into two `>` closers. Backtracking
    /// from a failed type-argument attempt restores them so a later attempt
    /// sees the original stream.
    splits: Vec<(usize, Token)>,
}

/// Effect modifiers collected from a `flow` declaration header.
#[derive(Default)]
struct EffectModifiers {
    comptime: bool,
    comptime_protect: bool,
    pure: bool,
    io: bool,
    allocates: bool,
    protect: bool,
    unsafe_: bool,
    async_: bool,
}

impl Parser {
    pub fn new(mut tokens: Vec<Token>) -> Self {
        if tokens.last().map(|token| token.kind) != Some(TokenKind::Eof) {
            let (line, column) = tokens
                .last()
                .map(|token| (token.line, token.column + 1))
                .unwrap_or((1, 1));
            tokens.push(Token::new(TokenKind::Eof, String::new(), line, column));
        }

        Self {
            tokens,
            position: 0,
            splits: Vec::new(),
        }
    }

    pub fn parse_program(&mut self) -> ParseResult<Program> {
        let mut items = Vec::new();
        self.skip_newlines();

        while !self.at(TokenKind::Eof) {
            items.push(self.parse_item()?);
            self.skip_newlines();
        }

        Ok(Program { items })
    }

    // ------------------------------------------------------------------
    // Token helpers
    // ------------------------------------------------------------------
    fn current(&self) -> &Token {
        &self.tokens[self.position]
    }

    fn previous(&self) -> &Token {
        &self.tokens[self.position.saturating_sub(1)]
    }

    /// Extend `start` through the last token consumed so far.
    fn through_last(&self, start: Span) -> Span {
        let last = self.previous();
        start.with_end(last.line, last.column + last.lexeme.chars().count())
    }

    fn at(&self, kind: TokenKind) -> bool {
        self.current().kind == kind
    }

    fn peek_kind(&self, offset: usize) -> TokenKind {
        self.tokens
            .get(self.position + offset)
            .map(|token| token.kind)
            .unwrap_or(TokenKind::Eof)
    }

    fn advance(&mut self) -> Token {
        let token = self.current().clone();
        if self.position + 1 < self.tokens.len() {
            self.position += 1;
        }
        token
    }

    fn matches(&mut self, kind: TokenKind) -> bool {
        if self.at(kind) {
            self.advance();
            true
        } else {
            false
        }
    }

    fn expect(&mut self, kind: TokenKind, expected: &str) -> ParseResult<Token> {
        if self.at(kind) {
            Ok(self.advance())
        } else {
            Err(self.error_current(format!(
                "expected {expected}, found {}",
                self.describe_current()
            )))
        }
    }

    fn describe_current(&self) -> String {
        let token = self.current();
        if token.kind == TokenKind::Eof {
            "end of file".to_string()
        } else if token.kind == TokenKind::Newline {
            "end of line".to_string()
        } else {
            format!("'{}'", token.lexeme)
        }
    }

    fn error_current(&self, message: impl Into<String>) -> ParseError {
        let token = self.current();
        ParseError::new(message, token.line, token.column)
    }

    fn skip_newlines(&mut self) {
        while self.matches(TokenKind::Newline) {}
    }

    fn span_here(&self) -> Span {
        let token = self.current();
        Span::new(token.line, token.column).with_lexeme(&token.lexeme)
    }

    // ------------------------------------------------------------------
    // Items and types
    // ------------------------------------------------------------------
    fn parse_item(&mut self) -> ParseResult<Item> {
        // Declarative `@attributes` come first, one per line or stacked. They
        // must precede the visibility, effect modifiers and declaration head.
        let attributes = self.parse_attributes()?;
        self.skip_newlines();
        // Optional `with { ... }` attribute block. It comes before visibility
        // so the declaration itself can still start at `open`/`sealed`.
        let with_attrs = if self.matches(TokenKind::With) {
            Some(self.parse_with_block()?)
        } else {
            None
        };
        self.skip_newlines();

        let span = self.span_here();

        if self.at(TokenKind::Import) {
            return self.parse_item_import(span, attributes, with_attrs);
        }

        let visibility = self.parse_visibility();

        if self.at(TokenKind::With) {
            return Err(self.error_current(if with_attrs.is_some() {
                "only one with block is allowed per declaration"
            } else {
                "write 'with { ... }' before 'open' or 'sealed', not after"
            }));
        }

        if self.at(TokenKind::Import) {
            if visibility != Visibility::Visible {
                return Err(self.error_current(
                    "only 'open import' is valid; write 'import' for a private dependency",
                ));
            }
            return self.parse_import(span, true, attributes);
        }

        if self.has_effect_modifier() {
            let modifiers = self.parse_effect_modifiers(span)?;
            let mut decl = self.parse_function(visibility, span, attributes, with_attrs)?;
            self.apply_effect_modifiers(&mut decl, modifiers);
            return Ok(Item::Function(decl));
        }

        self.parse_declaration_item(visibility, span, attributes, with_attrs)
    }

    fn parse_item_import(
        &mut self,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<Item> {
        if with_attrs.is_some() {
            return Err(self.error_current("imports cannot carry with attributes"));
        }
        if !attributes.is_empty() {
            for attr in &attributes {
                if attr.name != "cfg" {
                    return Err(ParseError::new(
                        format!("'@{}' cannot be applied to import", attr.name),
                        attr.span.line,
                        attr.span.column,
                    ));
                }
            }
        }
        self.parse_import(span, false, attributes)
    }

    fn has_effect_modifier(&self) -> bool {
        self.at(TokenKind::Comptime)
            || self.at(TokenKind::Async)
            || self.at(TokenKind::Pure)
            || self.at(TokenKind::Io)
            || self.at(TokenKind::Alloc)
            || self.at(TokenKind::Protect)
            || self.at(TokenKind::Unsafe)
    }

    fn parse_effect_modifiers(&mut self, span: Span) -> ParseResult<EffectModifiers> {
        // Read the effect modifiers. Every iteration consumes exactly the
        // tokens belonging to one modifier and then re-examines the stream,
        // so an unknown or repeated modifier can never leave the parser on
        // the same token. Order is free: `protect unsafe flow` and
        // `unsafe protect flow` mean the same thing, while duplicate
        // modifiers and `pure` combined with an effect are diagnostics.
        let mut modifiers = EffectModifiers::default();
        loop {
            let token = self.current().clone();
            match token.kind {
                TokenKind::Comptime => self.mark_comptime(&token, &mut modifiers)?,
                TokenKind::Async => self.mark_effect(&token, &mut modifiers.async_, "async")?,
                TokenKind::Pure => self.mark_effect(&token, &mut modifiers.pure, "pure")?,
                TokenKind::Io => self.mark_effect(&token, &mut modifiers.io, "io")?,
                TokenKind::Alloc => self.mark_effect(&token, &mut modifiers.allocates, "alloc")?,
                TokenKind::Protect => self.mark_protect(&token, &mut modifiers)?,
                TokenKind::Unsafe => self.mark_effect(&token, &mut modifiers.unsafe_, "unsafe")?,
                _ => break,
            }
        }
        // `pure` promises no observable effects, so it cannot be combined
        // with an effect that performs or requires one.
        if modifiers.pure {
            let conflict = if modifiers.io {
                Some("io")
            } else if modifiers.allocates {
                Some("alloc")
            } else if modifiers.protect || modifiers.comptime_protect {
                Some("protect")
            } else if modifiers.unsafe_ {
                Some("unsafe")
            } else if modifiers.async_ {
                Some("async")
            } else {
                None
            };
            if let Some(effect) = conflict {
                return Err(ParseError::new(
                    format!("'pure' cannot be combined with '{effect}' on the same flow"),
                    span.line,
                    span.column,
                ));
            }
        }
        if !self.at(TokenKind::Flow) {
            return Err(self.error_current("expected 'flow' after effect modifier"));
        }
        Ok(modifiers)
    }

    fn mark_effect(&mut self, token: &Token, flag: &mut bool, name: &str) -> ParseResult<()> {
        if *flag {
            return Err(ParseError::new(
                format!("duplicate '{name}' modifier"),
                token.line,
                token.column,
            ));
        }
        self.advance();
        *flag = true;
        Ok(())
    }

    fn mark_protect(&mut self, token: &Token, modifiers: &mut EffectModifiers) -> ParseResult<()> {
        if modifiers.protect || modifiers.comptime_protect {
            return Err(ParseError::new(
                "duplicate 'protect' modifier",
                token.line,
                token.column,
            ));
        }
        self.advance();
        modifiers.protect = true;
        Ok(())
    }

    fn mark_comptime(&mut self, token: &Token, modifiers: &mut EffectModifiers) -> ParseResult<()> {
        self.advance();
        if self.at(TokenKind::Protect) {
            if modifiers.protect || modifiers.comptime_protect {
                return Err(ParseError::new(
                    "duplicate 'protect' modifier",
                    token.line,
                    token.column,
                ));
            }
            self.advance();
            modifiers.comptime_protect = true;
        } else if modifiers.comptime || modifiers.comptime_protect {
            return Err(ParseError::new(
                "duplicate 'comptime' modifier",
                token.line,
                token.column,
            ));
        } else {
            modifiers.comptime = true;
        }
        Ok(())
    }

    fn apply_effect_modifiers(&self, decl: &mut FunctionDecl, modifiers: EffectModifiers) {
        // `comptime protect` is a comptime-evaluable flow whose allocations
        // use a temporary arena, so it implies `comptime`.
        decl.comptime = modifiers.comptime || modifiers.comptime_protect;
        decl.comptime_protect = modifiers.comptime_protect;
        decl.pure = modifiers.pure;
        decl.io = modifiers.io;
        decl.allocates = modifiers.allocates;
        decl.protect = modifiers.protect;
        decl.unsafe_ = modifiers.unsafe_;
        decl.async_ = modifiers.async_;
    }

    fn parse_declaration_item(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<Item> {
        if self.at(TokenKind::Shape) {
            Ok(Item::Interface(self.parse_interface(
                visibility, span, attributes, with_attrs,
            )?))
        } else if self.at(TokenKind::Mark) {
            Ok(Item::Mark(
                self.parse_mark(visibility, span, attributes, with_attrs)?,
            ))
        } else if self.at(TokenKind::Choice) {
            Ok(Item::Choice(
                self.parse_choice(visibility, span, attributes, with_attrs)?,
            ))
        } else if self.at(TokenKind::Opaque) {
            Ok(Item::Opaque(
                self.parse_opaque(visibility, span, attributes, with_attrs)?,
            ))
        } else if self.at(TokenKind::Extern) {
            Ok(Item::Function(self.parse_extern_function(
                visibility, span, attributes, with_attrs,
            )?))
        } else if self.at(TokenKind::Flow) {
            Ok(Item::Function(self.parse_function(
                visibility, span, attributes, with_attrs,
            )?))
        } else if self.at(TokenKind::Mut)
            || (self.at(TokenKind::Identifier)
                && matches!(self.peek_kind(1), TokenKind::ArrowIn | TokenKind::Colon))
        {
            Ok(Item::Global(self.parse_flow_global(
                visibility, span, attributes, with_attrs,
            )?))
        } else {
            Err(self.error_current(format!(
                "expected 'import', 'open import', 'shape', 'mark', 'choice', 'opaque', 'extern flow', 'flow' or a global binding, found {}",
                self.describe_current()
            )))
        }
    }

    fn parse_import(
        &mut self,
        start: Span,
        public: bool,
        attributes: Vec<Attribute>,
    ) -> ParseResult<Item> {
        self.expect(TokenKind::Import, "'import'")?;
        let kind = if self.at(TokenKind::String) {
            let path = self.expect(TokenKind::String, "an import path string")?;
            let path_span = token_span(&path);
            let alias = if self.matches(TokenKind::As) {
                Some(self.parse_import_name("a module alias")?)
            } else {
                None
            };
            ImportKind::Path {
                span: path_span,
                path: path.lexeme,
                alias,
            }
        } else {
            self.parse_logical_import_kind()?
        };
        Ok(Item::Import(ImportDecl {
            span: self.through_last(start),
            public,
            kind,
            attributes,
        }))
    }

    fn parse_import_name(&mut self, expected: &str) -> ParseResult<ImportName> {
        let token = self.expect(TokenKind::Identifier, expected)?;
        Ok(ImportName {
            span: token_span(&token),
            name: token.lexeme,
        })
    }

    fn parse_logical_import_kind(&mut self) -> ParseResult<ImportKind> {
        // The lexer folds `a::b` into a single identifier when the characters
        // after `::` start an identifier. Split it back into namespace
        // segments here; only import paths have hierarchical meaning.
        let token = self.expect(TokenKind::Identifier, "an import path")?;
        let mut segments = split_qualified_identifier(&token);
        while self.at(TokenKind::Colon) && self.peek_kind(1) == TokenKind::Colon {
            if self.peek_kind(2) == TokenKind::LBrace {
                self.advance(); // ':'
                self.advance(); // ':'
                let items = self.parse_import_group_items()?;
                return Ok(ImportKind::Group {
                    base: segments,
                    items,
                });
            }
            self.advance(); // ':'
            self.advance(); // ':'
            let token = self.expect(TokenKind::Identifier, "an import path segment")?;
            segments.extend(split_qualified_identifier(&token));
        }
        let alias = if self.matches(TokenKind::As) {
            Some(self.parse_import_name("a module alias")?)
        } else {
            None
        };
        Ok(ImportKind::Logical { segments, alias })
    }

    fn parse_import_group_items(&mut self) -> ParseResult<Vec<ImportGroupItem>> {
        self.expect(TokenKind::LBrace, "'{' to open an import group")?;
        self.skip_newlines();
        let mut items = Vec::new();
        while !self.at(TokenKind::RBrace) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated import group"));
            }
            let name = self.parse_import_name("an import name")?;
            let alias = if self.matches(TokenKind::As) {
                Some(self.parse_import_name("a module alias")?)
            } else {
                None
            };
            items.push(ImportGroupItem { name, alias });
            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
                continue;
            }
            break;
        }
        self.expect(TokenKind::RBrace, "'}' to close an import group")?;
        if items.is_empty() {
            return Err(self.error_current("import group cannot be empty"));
        }
        Ok(items)
    }

    /// Parse the Flow-Syntax global form: `name <- value`, `mut name: T <- value`.
    fn parse_flow_global(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<GlobalDecl> {
        let mutable = self.matches(TokenKind::Mut);
        let name = self.parse_identifier("global name")?;

        let ty = if self.matches(TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };

        self.expect(TokenKind::ArrowIn, "'<-' (globals require an initializer)")?;
        let value = self.parse_expression()?;

        Ok(GlobalDecl {
            span,
            visibility,
            mutable,
            name,
            ty,
            value,
            attributes,
            with_attrs,
        })
    }

    fn parse_visibility(&mut self) -> Visibility {
        if self.matches(TokenKind::Open) {
            Visibility::Visible
        } else {
            // Sealed is the default (`SINTAXE.md`); `sealed` is accepted
            // explicitly but needs no state beyond the default.
            self.matches(TokenKind::Sealed);
            Visibility::Hidden
        }
    }

    fn parse_interface(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<InterfaceDecl> {
        if !self.matches(TokenKind::Shape) {
            self.expect(TokenKind::Shape, "'shape'")?;
        }
        let name = self.parse_identifier("shape name")?;
        let type_params = self.parse_type_params()?;

        // Shape bodies use braces in Flow Syntax. Brackets accepted for migration.
        let close = if self.matches(TokenKind::LBrace) {
            TokenKind::RBrace
        } else if self.matches(TokenKind::LBracket) {
            TokenKind::RBracket
        } else {
            return Err(self.error_current("expected '{' to open a shape body"));
        };
        self.skip_newlines();

        let mut fields = Vec::new();
        while !self.at(close) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated shape body"));
            }

            let field_span = self.span_here();
            let field_name = self.parse_identifier("field name")?;
            self.expect(TokenKind::Colon, "':'")?;
            let ty = self.parse_type()?;
            let default = if self.matches(TokenKind::Assign) {
                Some(self.parse_expression()?)
            } else {
                None
            };

            fields.push(FieldDecl {
                span: field_span,
                name: field_name,
                ty,
                default,
            });

            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
            }
        }

        let close_msg = if close == TokenKind::RBrace {
            "'}' to close a shape body"
        } else {
            "']' to close a shape body"
        };
        let close_token = self.expect(close, close_msg)?;
        Ok(InterfaceDecl {
            span,
            close_line: close_token.line,
            visibility,
            name,
            type_params,
            fields,
            attributes,
            with_attrs,
        })
    }

    /// `mark Name { A, B }` declares a payload-free tag set.
    fn parse_mark(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<MarkDecl> {
        self.expect(TokenKind::Mark, "'mark'")?;
        let name = self.parse_identifier("mark name")?;

        // Mark bodies use braces in Flow Syntax. Brackets accepted for migration.
        let close = if self.matches(TokenKind::LBrace) {
            TokenKind::RBrace
        } else if self.matches(TokenKind::LBracket) {
            TokenKind::RBracket
        } else {
            return Err(self.error_current("expected '{' to open a mark body"));
        };
        self.skip_newlines();

        let mut variants = Vec::new();
        while !self.at(close) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated mark body"));
            }
            let variant_span = self.span_here();
            let variant_name = self.parse_identifier("mark variant name")?;
            variants.push(MarkVariant {
                span: variant_span,
                name: variant_name,
            });
            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
            }
        }

        let close_msg = if close == TokenKind::RBrace {
            "'}' to close a mark body"
        } else {
            "']' to close a mark body"
        };
        let close_token = self.expect(close, close_msg)?;
        Ok(MarkDecl {
            span,
            close_line: close_token.line,
            visibility,
            name,
            variants,
            attributes,
            with_attrs,
        })
    }

    /// `choice Name { A: T, B: U }` declares a tagged union with one payload
    /// per variant.
    fn parse_choice(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<ChoiceDecl> {
        self.expect(TokenKind::Choice, "'choice'")?;
        let name = self.parse_identifier("choice name")?;
        // Generic choices use the same `<T: Bound>` header as shapes and flows.
        let type_params = self.parse_type_params()?;

        // Choice bodies use braces in Flow Syntax. Brackets accepted for migration.
        let close = if self.matches(TokenKind::LBrace) {
            TokenKind::RBrace
        } else if self.matches(TokenKind::LBracket) {
            TokenKind::RBracket
        } else {
            return Err(self.error_current("expected '{' to open a choice body"));
        };
        self.skip_newlines();

        let mut variants = Vec::new();
        while !self.at(close) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated choice body"));
            }
            let variant_span = self.span_here();
            let variant_name = self.parse_identifier("choice variant name")?;
            // A variant without `: Type` is payload-free (e.g. `None`).
            let ty = if self.matches(TokenKind::Colon) {
                Some(self.parse_type()?)
            } else {
                None
            };
            variants.push(ChoiceVariant {
                span: variant_span,
                name: variant_name,
                ty,
            });
            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
            }
        }

        let close_msg = if close == TokenKind::RBrace {
            "'}' to close a choice body"
        } else {
            "']' to close a choice body"
        };
        let close_token = self.expect(close, close_msg)?;
        Ok(ChoiceDecl {
            span,
            close_line: close_token.line,
            visibility,
            name,
            type_params,
            variants,
            attributes,
            with_attrs,
        })
    }

    /// `opaque Name` declares a foreign handle type.
    fn parse_opaque(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<OpaqueDecl> {
        self.expect(TokenKind::Opaque, "'opaque'")?;
        let name = self.parse_identifier("opaque type name")?;
        Ok(OpaqueDecl {
            span,
            visibility,
            name,
            attributes,
            with_attrs,
        })
    }

    fn parse_function(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<FunctionDecl> {
        if !self.matches(TokenKind::Flow) {
            self.expect(TokenKind::Flow, "'flow'")?;
        }
        let name = self.parse_identifier("function name")?;
        let type_params = self.parse_type_params()?;
        self.skip_newlines();

        let (params, return_type) = self.parse_signature(false)?;

        self.skip_newlines();
        let body = self.parse_block()?;

        Ok(FunctionDecl {
            span,
            visibility,
            name,
            type_params,
            comptime: false,
            comptime_protect: false,
            pure: false,
            io: false,
            protect: false,
            unsafe_: false,
            async_: false,
            allocates: false,
            params,
            return_type,
            body,
            external: false,
            link_name: None,
            attributes,
            with_attrs,
        })
    }

    /// `extern flow name [as c_symbol]` declares a C function. It has a
    /// signature but no Loi body.
    fn parse_extern_function(
        &mut self,
        visibility: Visibility,
        span: Span,
        attributes: Vec<Attribute>,
        with_attrs: Option<WithBlock>,
    ) -> ParseResult<FunctionDecl> {
        self.expect(TokenKind::Extern, "'extern'")?;
        self.expect(TokenKind::Flow, "'flow' after 'extern'")?;
        let name = self.parse_identifier("extern function name")?;
        let type_params = self.parse_type_params()?;
        let link_name = if self.matches(TokenKind::As) {
            Some(self.parse_identifier("C symbol name")?)
        } else {
            None
        };
        self.skip_newlines();

        let (params, return_type) = self.parse_signature(true)?;

        self.skip_newlines();
        if self.at(TokenKind::LBrace) {
            return Err(self.error_current("an extern flow declares no body"));
        }

        Ok(FunctionDecl {
            span,
            visibility,
            name,
            type_params,
            comptime: false,
            comptime_protect: false,
            pure: false,
            io: false,
            protect: false,
            unsafe_: false,
            async_: false,
            allocates: false,
            params,
            return_type,
            body: Block {
                statements: Vec::new(),
                open_line: span.line,
                close_line: span.line,
            },
            external: true,
            link_name,
            attributes,
            with_attrs,
        })
    }

    fn parse_signature(&mut self, external: bool) -> ParseResult<(Vec<Param>, Option<Type>)> {
        if self.at(TokenKind::LParen) {
            self.parse_inline_signature()
        } else {
            self.parse_flow_signature(external)
        }
    }

    /// Inline signature: `flow f(<- x: T) => R`.
    fn parse_inline_signature(&mut self) -> ParseResult<(Vec<Param>, Option<Type>)> {
        self.expect(TokenKind::LParen, "'('")?;
        self.skip_newlines();

        let mut params = Vec::new();
        if !self.at(TokenKind::RParen) {
            loop {
                params.push(self.parse_param()?);
                self.skip_newlines();

                if self.matches(TokenKind::Comma) {
                    self.skip_newlines();
                    if self.at(TokenKind::RParen) {
                        break;
                    }
                    continue;
                }
                if self.at(TokenKind::RParen) {
                    break;
                }

                return Err(self.error_current(format!(
                    "expected ',' or ')' in parameter list, found {}",
                    self.describe_current()
                )));
            }
        }

        self.expect(TokenKind::RParen, "')'")?;
        self.skip_newlines();
        let return_type = if self.matches(TokenKind::FatArrow) {
            Some(self.parse_type()?)
        } else {
            None
        };
        Ok((params, return_type))
    }

    /// Flow-Syntax signature clauses:
    ///
    /// ```loi
    /// flow add
    ///     <- a: i32
    ///     <- b: i32
    ///     => i32
    /// { ... }
    /// ```
    fn parse_flow_signature(&mut self, external: bool) -> ParseResult<(Vec<Param>, Option<Type>)> {
        let mut params = Vec::new();
        let mut return_type = None;

        loop {
            self.skip_newlines();
            match self.current().kind {
                TokenKind::LBrace => break,
                TokenKind::ArrowIn
                | TokenKind::Arrow
                | TokenKind::ArrowInOut
                | TokenKind::Ellipsis => {
                    if return_type.is_some() {
                        return Err(self.error_current(
                            "parameters must appear before the '=>' result clause",
                        ));
                    }
                    params.push(self.parse_param()?);
                }
                TokenKind::FatArrow => {
                    self.advance();
                    return_type = Some(self.parse_type()?);
                }
                _ if external => break,
                _ => {
                    let open = "{";
                    let _close = "}";
                    return Err(self.error_current(format!(
                        "expected a parameter clause, '=> Type' or '{open}', found {}",
                        self.describe_current()
                    )));
                }
            }
        }

        Ok((params, return_type))
    }

    fn parse_param(&mut self) -> ParseResult<Param> {
        let span = self.span_here();
        // `... xs: T` is an input parameter holding every trailing argument.
        // Its slice form is created by the checker and the backends; the source
        // spelling deliberately omits `<-` because there is nothing to pass out.
        let variadic = self.matches(TokenKind::Ellipsis);
        let direction = if variadic {
            Direction::In
        } else {
            match self.current().kind {
                TokenKind::ArrowIn => {
                    self.advance();
                    Direction::In
                }
                TokenKind::Arrow => {
                    self.advance();
                    Direction::Out
                }
                TokenKind::ArrowInOut => {
                    self.advance();
                    Direction::Inout
                }
                _ => {
                    return Err(self.error_current(format!(
                        "expected parameter direction '<-', '->', '<->' or '...', found {}",
                        self.describe_current()
                    )));
                }
            }
        };

        let name = self.parse_identifier("parameter name")?;
        self.expect(TokenKind::Colon, "':'")?;
        let ty = self.parse_type()?;

        // Optional `with { ... }` block on an extern flow parameter, e.g.
        // `<- xs: [i32] with { c_pass: "data" }`.
        let mut c_pass: Option<String> = None;
        if self.matches(TokenKind::LBrace) {
            // Reuse the with-block parser, then extract `c_pass`.
            let with = self.parse_with_block_inner()?;
            for attr in &with.attrs {
                if attr.key == "c_pass" {
                    if let WithValue::String(s) = &attr.value {
                        c_pass = Some(s.clone());
                    } else {
                        return Err(self.error_current("c_pass expects a string value".to_string()));
                    }
                }
            }
        }

        Ok(Param {
            span,
            direction,
            name,
            ty,
            variadic,
            c_pass,
        })
    }

    fn parse_type(&mut self) -> ParseResult<Type> {
        let start = self.span_here();
        if self.matches(TokenKind::LBracket) {
            // Could be a slice `[T]` or a fixed array `[T; N]`
            let element = self.parse_type()?;
            if self.matches(TokenKind::Semi) {
                // Fixed array: `[T; N]`
                let size = self.parse_expression()?;
                self.expect(TokenKind::RBracket, "']'")?;
                Ok(Type::Array(ArrayType {
                    element: Box::new(element),
                    size: Box::new(size),
                    span: self.through_last(start),
                }))
            } else {
                // Slice: `[T]`
                self.expect(TokenKind::RBracket, "']'")?;
                Ok(Type::Slice(Box::new(element), self.through_last(start)))
            }
        } else if self.matches(TokenKind::Bang) {
            Ok(Type::Never(self.through_last(start)))
        } else {
            let token = self.expect(TokenKind::Identifier, "type name")?;
            if token.lexeme == "callback" && self.at(TokenKind::LParen) {
                self.parse_callback_type(start)
            } else if self.at(TokenKind::Lt) {
                let args = self.parse_type_arguments()?;
                Ok(Type::Generic(token.lexeme, args, self.through_last(start)))
            } else {
                let span = Span::new(token.line, token.column).with_lexeme(&token.lexeme);
                Ok(Type::Named(token.lexeme, span))
            }
        }
    }

    /// Parse `callback(T, ...) => R` in type position. The `callback(flow)`
    /// expression is handled by the ordinary call parser; the `(` after the
    /// type name is what distinguishes a callback signature here.
    fn parse_callback_type(&mut self, start: Span) -> ParseResult<Type> {
        self.expect(TokenKind::LParen, "'('")?;
        self.skip_newlines();
        let mut params = Vec::new();
        if !self.at(TokenKind::RParen) {
            loop {
                params.push(self.parse_type()?);
                self.skip_newlines();
                if !self.matches(TokenKind::Comma) {
                    break;
                }
                self.skip_newlines();
            }
        }
        self.expect(TokenKind::RParen, "')'")?;
        let result = if self.matches(TokenKind::FatArrow) {
            self.skip_newlines();
            if self.at(TokenKind::Identifier) && self.current().lexeme == "void" {
                self.advance();
                None
            } else {
                Some(Box::new(self.parse_type()?))
            }
        } else {
            None
        };
        Ok(Type::Callback {
            params,
            result,
            span: self.through_last(start),
        })
    }

    /// Parse a comma-separated type argument list enclosed in `<` and `>`.
    ///
    /// The lexer turns `>>` into a single token; [`Parser::expect_type_close`]
    /// splits it so nested generics such as `Vec<Vec<i32>>` parse correctly.
    fn parse_type_arguments(&mut self) -> ParseResult<Vec<Type>> {
        self.expect(TokenKind::Lt, "'<'")?;
        self.skip_newlines();
        let mut args = Vec::new();
        loop {
            args.push(self.parse_type()?);
            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
                continue;
            }
            break;
        }
        self.expect_type_close()?;
        Ok(args)
    }

    fn expect_type_close(&mut self) -> ParseResult<()> {
        match self.current().kind {
            TokenKind::Gt => {
                self.advance();
                Ok(())
            }
            TokenKind::Shr => {
                // Consume one `>` from the `>>` token and leave the other in
                // place for the enclosing generic. Remember the original token
                // so a failed speculative parse can restore it.
                let original = self.tokens[self.position].clone();
                self.splits.push((self.position, original));
                let token = &mut self.tokens[self.position];
                token.kind = TokenKind::Gt;
                token.lexeme = ">".to_string();
                Ok(())
            }
            _ => Err(self.error_current(format!(
                "expected '>' to close type arguments, found {}",
                self.describe_current()
            ))),
        }
    }

    /// Undo a speculative parse, including `>>` tokens that `expect_type_close`
    /// split into two `>` tokens. Restoring only `position` leaves the token
    /// stream mutated and makes a later real parse of the same type fail.
    fn restore_speculation(&mut self, saved_position: usize, saved_splits: usize) {
        self.position = saved_position;
        while self.splits.len() > saved_splits {
            let (index, original) = self.splits.pop().expect("split token");
            self.tokens[index] = original;
        }
    }

    /// Try to parse `<...>` type arguments followed by `after`, backtracking
    /// when the `<` is really a comparison operator.
    fn try_parse_type_args(&mut self, after: TokenKind) -> Option<Vec<Type>> {
        if !self.at(TokenKind::Lt) {
            return None;
        }
        let saved = self.position;
        let saved_splits = self.splits.len();
        match self.parse_type_arguments() {
            Ok(args) if self.at(after) => Some(args),
            _ => {
                self.restore_speculation(saved, saved_splits);
                None
            }
        }
    }

    /// Parse `flow f<T, U>` or `flow f<T: Clone + Eq, U>` type parameters.
    /// Returns an empty list when the current token is not `<`.
    ///
    /// Constraint names (`Clone`, `Copy`, `Eq`, `Ord`) stay ordinary
    /// identifiers in the token stream; only this position gives them meaning.
    /// An unknown name is a parse error so a typo cannot silently be ignored.
    fn parse_type_params(&mut self) -> ParseResult<Vec<TypeParam>> {
        if !self.at(TokenKind::Lt) {
            return Ok(Vec::new());
        }
        self.advance();
        let mut params = Vec::new();
        loop {
            let start = self.span_here();
            let name = self.parse_identifier("type parameter name")?;
            let mut bounds = Vec::new();
            if self.matches(TokenKind::Colon) {
                loop {
                    let token = self.expect(TokenKind::Identifier, "constraint name")?;
                    let bound = match token.lexeme.as_str() {
                        "Clone" => TypeBound::Clone,
                        "Copy" => TypeBound::Copy,
                        "Eq" => TypeBound::Eq,
                        "Ord" => TypeBound::Ord,
                        other => {
                            return Err(ParseError::new(
                                format!(
                                    "unknown constraint '{other}' on type parameter '{name}'; expected Clone, Copy, Eq or Ord"
                                ),
                                token.line,
                                token.column,
                            ));
                        }
                    };
                    bounds.push(bound);
                    if self.matches(TokenKind::Plus) {
                        continue;
                    }
                    break;
                }
            }
            params.push(TypeParam {
                span: self.through_last(start),
                name,
                bounds,
            });
            if self.matches(TokenKind::Comma) {
                continue;
            }
            break;
        }
        self.expect_type_close()?;
        Ok(params)
    }

    /// Parse a `with { ... }` attribute block.
    /// Caller must have already consumed the `with` token.
    fn parse_with_block(&mut self) -> ParseResult<WithBlock> {
        let start_span = self.span_here();
        self.expect(TokenKind::LBrace, "'{'")?;
        self.skip_newlines();

        let mut attrs = Vec::new();
        while !self.at(TokenKind::RBrace) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated with block"));
            }

            let attr_span = self.span_here();
            let key = self.parse_identifier("attribute key")?;
            self.expect(TokenKind::Colon, "':'")?;

            let value = self.parse_with_value()?;
            attrs.push(WithAttr {
                span: attr_span,
                key,
                value,
            });

            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
            }
        }

        let close = self.expect(TokenKind::RBrace, "'}'")?;
        let end_span = Span::new(close.line, close.column)
            .with_end(close.line, close.column + close.lexeme.chars().count());
        Ok(WithBlock {
            span: start_span.with_end(end_span.end_line(), end_span.end_column()),
            attrs,
        })
    }

    /// Parse the contents of a `with` block, assuming the opening `{` has
    /// already been consumed. Used for parameter-level `with` blocks.
    fn parse_with_block_inner(&mut self) -> ParseResult<WithBlock> {
        let start_span = self.span_here();
        self.skip_newlines();

        let mut attrs = Vec::new();
        while !self.at(TokenKind::RBrace) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated with block"));
            }

            let attr_span = self.span_here();
            let key = self.parse_identifier("attribute key")?;
            self.expect(TokenKind::Colon, "':'")?;

            let value = self.parse_with_value()?;
            attrs.push(WithAttr {
                span: attr_span,
                key,
                value,
            });

            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
            }
        }

        let close = self.expect(TokenKind::RBrace, "'}'")?;
        let end_span = Span::new(close.line, close.column)
            .with_end(close.line, close.column + close.lexeme.chars().count());
        Ok(WithBlock {
            span: start_span.with_end(end_span.end_line(), end_span.end_column()),
            attrs,
        })
    }

    /// Parse a single attribute value in a `with` block.
    fn parse_with_value(&mut self) -> ParseResult<WithValue> {
        if self.matches(TokenKind::True) {
            return Ok(WithValue::Bool(true));
        }
        if self.matches(TokenKind::False) {
            return Ok(WithValue::Bool(false));
        }
        if self.at(TokenKind::Integer) {
            let token = self.expect(TokenKind::Integer, "integer")?;
            let value = token
                .lexeme
                .parse::<i64>()
                .map_err(|_| self.error_current("invalid integer literal"))?;
            return Ok(WithValue::Integer(value));
        }
        if self.at(TokenKind::String) {
            let token = self.expect(TokenKind::String, "string")?;
            return Ok(WithValue::String(token.lexeme));
        }
        // Identifier (keywords like `little`, `big`, or references to other attrs)
        let token = self.expect(TokenKind::Identifier, "attribute value")?;
        Ok(WithValue::Identifier(token.lexeme))
    }

    /// Parse a run of `@name` / `@name(args)` declaration attributes.
    ///
    /// Attributes are prefix-only: they must appear before the visibility and
    /// effect modifiers. The post-signature form is intentionally not accepted
    /// because an identifier after a return type is ambiguous with the start of
    /// the next declaration and with Flow-Syntax clauses.
    fn parse_attributes(&mut self) -> ParseResult<Vec<Attribute>> {
        let mut attributes = Vec::new();
        while self.at(TokenKind::At) {
            attributes.push(self.parse_attribute()?);
            self.skip_newlines();
        }
        Ok(attributes)
    }

    fn parse_attribute(&mut self) -> ParseResult<Attribute> {
        let at = self.expect(TokenKind::At, "'@'")?;
        let start = token_span(&at);
        let name = self.parse_identifier("attribute name")?;
        let mut args = Vec::new();
        if self.matches(TokenKind::LParen) {
            self.skip_newlines();
            if !self.at(TokenKind::RParen) {
                loop {
                    args.push(self.parse_attribute_arg()?);
                    self.skip_newlines();
                    if self.matches(TokenKind::Comma) {
                        self.skip_newlines();
                        if self.at(TokenKind::RParen) {
                            break;
                        }
                        continue;
                    }
                    break;
                }
            }
            self.expect(TokenKind::RParen, "')' to close an attribute argument list")?;
        }
        Ok(Attribute {
            name,
            args,
            span: self.through_last(start),
        })
    }

    fn parse_attribute_arg(&mut self) -> ParseResult<AttributeArg> {
        let span = self.span_here();
        let key = if self.at(TokenKind::Identifier) && self.peek_kind(1) == TokenKind::Assign {
            let key = self.parse_identifier("attribute argument name")?;
            self.expect(TokenKind::Assign, "'='")?;
            Some(key)
        } else {
            None
        };
        let value = self.parse_attribute_value()?;
        Ok(AttributeArg { span, key, value })
    }

    fn parse_attribute_value(&mut self) -> ParseResult<AttributeValue> {
        if self.at(TokenKind::String) {
            let token = self.expect(TokenKind::String, "a string")?;
            return Ok(AttributeValue::String(token.lexeme));
        }
        if self.matches(TokenKind::True) {
            return Ok(AttributeValue::Bool(true));
        }
        if self.matches(TokenKind::False) {
            return Ok(AttributeValue::Bool(false));
        }
        let negative = self.matches(TokenKind::Minus);
        if self.at(TokenKind::Integer) {
            let token = self.expect(TokenKind::Integer, "an integer")?;
            let magnitude = token
                .lexeme
                .parse::<i64>()
                .map_err(|_| self.error_current("invalid integer literal in attribute"))?;
            let value = if negative { -magnitude } else { magnitude };
            return Ok(AttributeValue::Integer(value));
        }
        if negative {
            return Err(self.error_current("expected an integer after '-' in attribute"));
        }
        let token = self.expect(TokenKind::Identifier, "an attribute value")?;
        Ok(AttributeValue::Identifier(token.lexeme))
    }

    fn parse_identifier(&mut self, expected: &str) -> ParseResult<String> {
        Ok(self.expect(TokenKind::Identifier, expected)?.lexeme)
    }

    // ------------------------------------------------------------------
    // Statements
    // ------------------------------------------------------------------
    fn parse_block(&mut self) -> ParseResult<Block> {
        let open = self.expect(TokenKind::LBrace, "'{'")?;
        self.skip_newlines();

        let mut statements = Vec::new();
        while !self.at(TokenKind::RBrace) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated block"));
            }

            statements.push(self.parse_statement()?);

            if !self.at(TokenKind::RBrace)
                && !self.at(TokenKind::Newline)
                && !self.at(TokenKind::Eof)
            {
                return Err(self.error_current(format!(
                    "expected newline or '}}' after statement, found {}",
                    self.describe_current()
                )));
            }
            self.skip_newlines();
        }

        let close = self.expect(TokenKind::RBrace, "'}'")?;
        Ok(Block {
            statements,
            open_line: open.line,
            close_line: close.line,
        })
    }

    fn parse_statement(&mut self) -> ParseResult<Stmt> {
        let span = self.span_here();
        match self.current().kind {
            TokenKind::Mut => self.parse_flow_binding(span),
            TokenKind::Identifier
                if matches!(self.peek_kind(1), TokenKind::ArrowIn | TokenKind::Colon) =>
            {
                self.parse_flow_binding(span)
            }
            TokenKind::Protect => {
                self.advance();
                self.skip_newlines();
                Ok(Stmt::new(StmtKind::Protect(self.parse_block()?), span))
            }
            TokenKind::Region => {
                self.advance();
                self.skip_newlines();
                Ok(Stmt::new(StmtKind::Region(self.parse_block()?), span))
            }
            TokenKind::Unsafe => {
                self.advance();
                self.skip_newlines();
                Ok(Stmt::new(StmtKind::Unsafe(self.parse_block()?), span))
            }
            TokenKind::Guard => self.parse_guard(span),
            TokenKind::Splice => {
                self.advance();
                let value = self.parse_expression()?;
                Ok(Stmt::new(StmtKind::Splice(value), span))
            }
            TokenKind::If => self.parse_if(span),
            TokenKind::While => self.parse_while(span),
            TokenKind::For => self.parse_for(span),
            TokenKind::FatArrow => {
                self.advance();
                if self.at(TokenKind::Newline)
                    || self.at(TokenKind::RBrace)
                    || self.at(TokenKind::Eof)
                {
                    Ok(Stmt::new(StmtKind::Return(None), span))
                } else {
                    Ok(Stmt::new(
                        StmtKind::Return(Some(self.parse_expression()?)),
                        span,
                    ))
                }
            }
            TokenKind::Continue => {
                self.advance();
                Ok(Stmt::new(StmtKind::Continue, span))
            }
            TokenKind::Break => {
                self.advance();
                Ok(Stmt::new(StmtKind::Break, span))
            }
            _ => self.parse_expression_or_assignment(span),
        }
    }

    /// `guard name[: Type] <- value { ... }`: a resource binding whose release
    /// flow is inserted by the checker and backend on every exit path.
    fn parse_guard(&mut self, span: Span) -> ParseResult<Stmt> {
        self.expect(TokenKind::Guard, "'guard'")?;
        let name = self.parse_identifier("resource name")?;
        let ty = if self.matches(TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };
        if !self.matches(TokenKind::ArrowIn) {
            return Err(
                self.error_current("a guard binding needs an initializer (`guard x <- value`)")
            );
        }
        let value = self.parse_expression()?;
        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(Stmt::new(
            StmtKind::Guard {
                name,
                ty,
                value,
                body,
            },
            span,
        ))
    }

    /// Flow-Syntax binding: `x <- v`, `mut x: T <- v`, or `mut x: T`.
    fn parse_flow_binding(&mut self, span: Span) -> ParseResult<Stmt> {
        let mutable = self.matches(TokenKind::Mut);
        let name = self.parse_identifier("variable name")?;

        let ty = if self.matches(TokenKind::Colon) {
            Some(self.parse_type()?)
        } else {
            None
        };

        let value = if self.matches(TokenKind::ArrowIn) {
            Some(self.parse_expression()?)
        } else {
            None
        };

        if ty.is_none() && value.is_none() {
            return Err(
                self.error_current("a binding needs a type or an initializer (`name <- value`)")
            );
        }

        Ok(Stmt::new(
            StmtKind::Let {
                mutable,
                name,
                ty,
                value,
            },
            span,
        ))
    }

    fn parse_if(&mut self, span: Span) -> ParseResult<Stmt> {
        self.expect(TokenKind::If, "'if'")?;
        let condition = self.parse_expression()?;
        self.skip_newlines();
        let then_block = self.parse_block()?;

        // Only consume the newline before `else`; otherwise leave it as the
        // separator for the next statement.
        let saved = self.position;
        self.skip_newlines();
        let else_branch = if self.matches(TokenKind::Else) {
            self.skip_newlines();
            if self.at(TokenKind::If) {
                let inner_span = self.span_here();
                Some(ElseBranch::If(Box::new(self.parse_if(inner_span)?)))
            } else {
                Some(ElseBranch::Block(self.parse_block()?))
            }
        } else {
            self.position = saved;
            None
        };

        Ok(Stmt::new(
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            },
            span,
        ))
    }

    fn parse_while(&mut self, span: Span) -> ParseResult<Stmt> {
        self.expect(TokenKind::While, "'while'")?;
        let condition = self.parse_expression()?;
        self.skip_newlines();
        let body = self.parse_block()?;
        Ok(Stmt::new(StmtKind::While { condition, body }, span))
    }

    fn parse_for(&mut self, span: Span) -> ParseResult<Stmt> {
        self.expect(TokenKind::For, "'for'")?;

        if matches!(
            self.current().kind,
            TokenKind::ArrowIn | TokenKind::ArrowInOut
        ) {
            let direction = self.parse_for_direction()?;
            let variable = self.parse_identifier("loop variable")?;
            self.expect(TokenKind::In, "'in'")?;
            let iterable = self.parse_expression()?;
            self.skip_newlines();
            let body = self.parse_block()?;

            Ok(Stmt::new(
                StmtKind::ForEach {
                    index: None,
                    direction,
                    variable,
                    iterable,
                    body,
                },
                span,
            ))
        } else {
            let first = self.parse_identifier("loop variable")?;
            if self.at(TokenKind::Comma) {
                // `for index, <- item in items`: bind the element index next
                // to the element itself.
                self.advance();
                let direction = if matches!(
                    self.current().kind,
                    TokenKind::ArrowIn | TokenKind::ArrowInOut
                ) {
                    self.parse_for_direction()?
                } else {
                    return Err(self.error_current(format!(
                        "expected '<-' or '<->' after the index binding, found {}",
                        self.describe_current()
                    )));
                };
                let variable = self.parse_identifier("loop variable")?;
                self.expect(TokenKind::In, "'in'")?;
                let iterable = self.parse_expression()?;
                self.skip_newlines();
                let body = self.parse_block()?;

                Ok(Stmt::new(
                    StmtKind::ForEach {
                        index: Some(first),
                        direction,
                        variable,
                        iterable,
                        body,
                    },
                    span,
                ))
            } else {
                self.expect(TokenKind::In, "'in'")?;
                let start = self.parse_expression()?;
                self.expect(TokenKind::DotDot, "'..'")?;
                let end = self.parse_expression()?;
                self.skip_newlines();
                let body = self.parse_block()?;

                Ok(Stmt::new(
                    StmtKind::ForRange {
                        variable: first,
                        start,
                        end,
                        body,
                    },
                    span,
                ))
            }
        }
    }

    fn parse_for_direction(&mut self) -> ParseResult<Direction> {
        if self.matches(TokenKind::ArrowIn) {
            Ok(Direction::In)
        } else {
            self.expect(TokenKind::ArrowInOut, "'<->'")?;
            Ok(Direction::Inout)
        }
    }

    fn parse_expression_or_assignment(&mut self, span: Span) -> ParseResult<Stmt> {
        let target = self.parse_expression()?;

        let op = match self.current().kind {
            TokenKind::Assign => Some(AssignOp::Assign),
            TokenKind::PlusEq => Some(AssignOp::Add),
            TokenKind::MinusEq => Some(AssignOp::Sub),
            TokenKind::StarEq => Some(AssignOp::Mul),
            TokenKind::SlashEq => Some(AssignOp::Div),
            TokenKind::PercentEq => Some(AssignOp::Mod),
            TokenKind::AmpEq => Some(AssignOp::BitAnd),
            TokenKind::PipeEq => Some(AssignOp::BitOr),
            TokenKind::CaretEq => Some(AssignOp::BitXor),
            TokenKind::ShlEq => Some(AssignOp::Shl),
            TokenKind::ShrEq => Some(AssignOp::Shr),
            _ => None,
        };

        if let Some(op) = op {
            self.advance();
            let value = self.parse_expression()?;
            Ok(Stmt::new(StmtKind::Assign { target, op, value }, span))
        } else {
            Ok(Stmt::new(StmtKind::Expr(target), span))
        }
    }

    // ------------------------------------------------------------------
    // Expressions
    // ------------------------------------------------------------------
    fn parse_expression(&mut self) -> ParseResult<Expr> {
        self.parse_or()
    }

    fn parse_or(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_and()?;
        while self.matches(TokenKind::Or) {
            let span = expr.span;
            let right = self.parse_and()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::Or,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_and(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_comparison()?;
        while self.matches(TokenKind::And) {
            let span = expr.span;
            let right = self.parse_comparison()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::And,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_comparison(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_bitor()?;
        loop {
            let op = match self.current().kind {
                TokenKind::EqEq => BinaryOp::Eq,
                TokenKind::Neq => BinaryOp::Neq,
                TokenKind::Is => BinaryOp::Is,
                TokenKind::Lt => BinaryOp::Lt,
                TokenKind::Lte => BinaryOp::Lte,
                TokenKind::Gt => BinaryOp::Gt,
                TokenKind::Gte => BinaryOp::Gte,
                _ => break,
            };
            self.advance();
            let span = expr.span;
            let right = self.parse_bitor()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_bitor(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_bitxor()?;
        while self.matches(TokenKind::Pipe) {
            let span = expr.span;
            let right = self.parse_bitxor()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::BitOr,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_bitxor(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_bitand()?;
        while self.matches(TokenKind::Caret) {
            let span = expr.span;
            let right = self.parse_bitand()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::BitXor,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_bitand(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_shift()?;
        while self.matches(TokenKind::Amp) {
            let span = expr.span;
            let right = self.parse_shift()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op: BinaryOp::BitAnd,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_shift(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_additive()?;
        loop {
            let op = match self.current().kind {
                TokenKind::Shl => BinaryOp::Shl,
                TokenKind::Shr => BinaryOp::Shr,
                _ => break,
            };
            self.advance();
            let span = expr.span;
            let right = self.parse_additive()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_additive(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_multiplicative()?;
        loop {
            let op = match self.current().kind {
                TokenKind::Plus => BinaryOp::Add,
                TokenKind::Minus => BinaryOp::Sub,
                _ => break,
            };
            self.advance();
            let span = expr.span;
            let right = self.parse_multiplicative()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_multiplicative(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_cast()?;
        loop {
            let op = match self.current().kind {
                TokenKind::Star => BinaryOp::Mul,
                TokenKind::Slash => BinaryOp::Div,
                TokenKind::Percent => BinaryOp::Mod,
                _ => break,
            };
            self.advance();
            let span = expr.span;
            let right = self.parse_cast()?;
            expr = Expr::new(
                ExprKind::Binary {
                    op,
                    left: Box::new(expr),
                    right: Box::new(right),
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_cast(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_unary()?;
        while self.matches(TokenKind::As) {
            let span = expr.span;
            let ty = self.parse_type()?;
            expr = Expr::new(
                ExprKind::Cast {
                    expr: Box::new(expr),
                    ty,
                },
                span,
            );
            expr.span = self.through_last(expr.span);
        }
        Ok(expr)
    }

    fn parse_unary(&mut self) -> ParseResult<Expr> {
        let build = |this: &Self, op, operand, span: Span| {
            let mut expr = Expr::new(
                ExprKind::Unary {
                    op,
                    operand: Box::new(operand),
                },
                span,
            );
            expr.span = this.through_last(span);
            expr
        };
        if self.at(TokenKind::Await) {
            let span = self.span_here();
            self.advance();
            let operand = self.parse_unary()?;
            let mut expr = Expr::new(ExprKind::Await(Box::new(operand)), span);
            expr.span = self.through_last(span);
            Ok(expr)
        } else if self.at(TokenKind::Minus) {
            let span = self.span_here();
            self.advance();
            let operand = self.parse_unary()?;
            Ok(build(self, UnaryOp::Neg, operand, span))
        } else if self.at(TokenKind::Not) {
            let span = self.span_here();
            self.advance();
            let operand = self.parse_unary()?;
            Ok(build(self, UnaryOp::Not, operand, span))
        } else if self.at(TokenKind::Tilde) {
            let span = self.span_here();
            self.advance();
            let operand = self.parse_unary()?;
            Ok(build(self, UnaryOp::BitNot, operand, span))
        } else {
            self.parse_postfix()
        }
    }

    fn parse_postfix(&mut self) -> ParseResult<Expr> {
        let mut expr = self.parse_primary()?;

        loop {
            if self.at(TokenKind::Lt) {
                let span = expr.span;
                if let Some(type_args) = self.try_parse_type_args(TokenKind::LParen) {
                    let args = self.parse_call_args()?;
                    expr = Expr::new(
                        ExprKind::Call {
                            callee: Box::new(expr),
                            type_args,
                            args,
                        },
                        span,
                    );
                    expr.span = self.through_last(expr.span);
                    continue;
                }
            }
            if self.at(TokenKind::LParen) {
                let span = expr.span;
                let args = self.parse_call_args()?;
                expr = Expr::new(
                    ExprKind::Call {
                        callee: Box::new(expr),
                        type_args: Vec::new(),
                        args,
                    },
                    span,
                );
                expr.span = self.through_last(expr.span);
            } else if self.matches(TokenKind::Dot) {
                let span = expr.span;
                let field = self.parse_identifier("field name")?;
                expr = Expr::new(
                    ExprKind::Member {
                        base: Box::new(expr),
                        field,
                    },
                    span,
                );
                expr.span = self.through_last(expr.span);
            } else if self.matches(TokenKind::LBracket) {
                let span = expr.span;
                let index = self.parse_expression()?;
                self.expect(TokenKind::RBracket, "']'")?;
                expr = Expr::new(
                    ExprKind::Index {
                        base: Box::new(expr),
                        index: Box::new(index),
                    },
                    span,
                );
                expr.span = self.through_last(expr.span);
            } else {
                break;
            }
        }

        Ok(expr)
    }

    fn parse_primary(&mut self) -> ParseResult<Expr> {
        let token = self.current().clone();
        let span = self.span_here();

        match token.kind {
            TokenKind::Integer => {
                self.advance();
                Ok(Expr::new(ExprKind::Int(token.lexeme), span))
            }
            TokenKind::Float => {
                self.advance();
                Ok(Expr::new(ExprKind::Float(token.lexeme), span))
            }
            TokenKind::String => {
                self.advance();
                Ok(Expr::new(ExprKind::String(token.lexeme), span))
            }
            TokenKind::Char => {
                self.advance();
                let value: u8 = token
                    .lexeme
                    .parse()
                    .expect("char lexeme is a decimal byte value");
                Ok(Expr::new(ExprKind::Char(value), span))
            }
            TokenKind::True => {
                self.advance();
                Ok(Expr::new(ExprKind::Bool(true), span))
            }
            TokenKind::Quote => {
                self.advance();
                let block = self.parse_block()?;
                Ok(Expr::new(ExprKind::Quote(block), self.through_last(span)))
            }
            TokenKind::Unquote => {
                self.advance();
                self.expect(TokenKind::LParen, "'('")?;
                let value = self.parse_expression()?;
                self.expect(TokenKind::RParen, "')'")?;
                Ok(Expr::new(
                    ExprKind::Unquote(Box::new(value)),
                    self.through_last(span),
                ))
            }
            TokenKind::False => {
                self.advance();
                Ok(Expr::new(ExprKind::Bool(false), span))
            }
            TokenKind::Identifier => self.parse_identifier_expr(token, span),
            TokenKind::LParen => {
                self.advance();
                let mut expr = self.parse_expression()?;
                self.expect(TokenKind::RParen, "')'")?;
                expr.span = self.through_last(span);
                Ok(expr)
            }
            TokenKind::Give => {
                self.advance();
                self.expect(TokenKind::LParen, "'('")?;
                let value = self.parse_expression()?;
                self.expect(TokenKind::RParen, "')'")?;
                Ok(Expr::new(
                    ExprKind::Move(Box::new(value)),
                    self.through_last(span),
                ))
            }
            TokenKind::Clone => {
                self.advance();
                self.expect(TokenKind::LParen, "'('")?;
                let value = self.parse_expression()?;
                self.expect(TokenKind::RParen, "')'")?;
                Ok(Expr::new(
                    ExprKind::Copy(Box::new(value)),
                    self.through_last(span),
                ))
            }
            TokenKind::Alloc => self.parse_alloc(span),
            TokenKind::Comptime => {
                self.advance();
                let inner = self.parse_unary()?;
                Ok(Expr::new(
                    ExprKind::Comptime(Box::new(inner)),
                    self.through_last(span),
                ))
            }
            TokenKind::LBracket => self.parse_slice_literal(span),
            _ => Err(self.error_current(format!(
                "expected expression, found {}",
                self.describe_current()
            ))),
        }
    }

    fn parse_identifier_expr(&mut self, token: Token, span: Span) -> ParseResult<Expr> {
        self.advance();
        // `Name<T, ...>.Variant` is a choice variant reference. The
        // `GenericType` node keeps the type arguments for the
        // monomorphizer; `parse_postfix` attaches the `.Variant`.
        let mut generic_type = false;
        let type_args = if self.at(TokenKind::Lt) {
            if let Some(args) = self.try_parse_type_args(TokenKind::LBrace) {
                args
            } else if let Some(args) = self.try_parse_type_args(TokenKind::LBracket) {
                args
            } else if let Some(args) = self.try_parse_type_args(TokenKind::Dot) {
                generic_type = true;
                args
            } else {
                Vec::new()
            }
        } else {
            Vec::new()
        };
        if generic_type {
            return Ok(Expr::new(
                ExprKind::GenericType {
                    name: token.lexeme,
                    type_args,
                },
                self.through_last(span),
            ));
        }
        let brace_literal = self.at(TokenKind::LBrace)
            && self.brace_looks_like_shape_literal(&token.lexeme);
        let bracket_literal = !brace_literal
            && self.at(TokenKind::LBracket)
            && self.bracket_looks_like_shape_literal();
        if brace_literal || bracket_literal {
            self.parse_interface_literal(token.lexeme, type_args, span)
        } else if type_args.is_empty() {
            Ok(Expr::new(ExprKind::Ident(token.lexeme), span))
        } else {
            Err(self.error_current(
                "type arguments are only valid on a function call, shape literal or choice variant",
            ))
        }
    }

    /// Legacy bracket shape literals (`Name[...]`) are accepted during migration.
    fn bracket_looks_like_shape_literal(&self) -> bool {
        if !self.at(TokenKind::LBracket) {
            return false;
        }
        if self.peek_kind(1) == TokenKind::RBracket {
            return true;
        }
        let mut depth = 0usize;
        let mut index = self.position;
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                TokenKind::LBracket | TokenKind::LBrace | TokenKind::LParen => depth += 1,
                TokenKind::RBracket | TokenKind::RBrace | TokenKind::RParen => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                    if depth == 0 {
                        return false;
                    }
                }
                TokenKind::Colon if depth == 1 => return true,
                TokenKind::Comma if depth == 1 => return false,
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
        false
    }

    /// Does the `{` at the current position start a shape literal
    /// (`Name { field: value }`) rather than a block?
    ///
    /// A field initializer `ident:` at depth 1 is a strong signal. Empty `{}`
    /// is treated as a shape literal only for uppercase/type-like names to avoid
    /// eating `if cond {}` blocks. A block that starts with a typed binding
    /// (`x: T <- ...`) is not a shape literal; see `binding_after_colon`.
    fn brace_looks_like_shape_literal(&self, name: &str) -> bool {
        if !self.at(TokenKind::LBrace) {
            return false;
        }
        if self.peek_kind(1) == TokenKind::RBrace {
            return name
                .chars()
                .next()
                .is_some_and(|ch| ch.is_ascii_uppercase());
        }

        // First significant token at depth 1 decides: shape literal fields are
        // `ident: expr`, while blocks start with statements/keywords.
        let mut depth = 0usize;
        let mut index = self.position;
        let mut saw_open = false;
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                TokenKind::LBracket | TokenKind::LBrace | TokenKind::LParen => {
                    depth += 1;
                    if depth == 1 {
                        saw_open = true;
                    }
                }
                TokenKind::RBracket | TokenKind::RBrace | TokenKind::RParen => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                    if depth == 0 {
                        return false;
                    }
                }
                TokenKind::Newline if depth == 1 => {}
                TokenKind::Identifier if depth == 1 && saw_open => {
                    let mut j = index + 1;
                    while matches!(self.tokens.get(j).map(|t| t.kind), Some(TokenKind::Newline)) {
                        j += 1;
                    }
                    if !matches!(self.tokens.get(j).map(|t| t.kind), Some(TokenKind::Colon)) {
                        return false;
                    }
                    return !self.binding_after_colon(j + 1);
                }
                _ if depth == 1 && saw_open => return false,
                TokenKind::Eof => return false,
                _ => {}
            }
            index += 1;
        }
        false
    }

    /// Whether the tokens after a `name: Type` prefix end in a binding arrow
    /// (`<-`) before the field or line ends. A typed binding starts with the
    /// same `ident:` shape as a shape-literal field, but the arrow separates
    /// them. Angle brackets stay at depth 0 because generic type arguments are
    /// not delimited here.
    fn binding_after_colon(&self, start: usize) -> bool {
        let mut depth = 0usize;
        let mut index = start;
        while let Some(token) = self.tokens.get(index) {
            match token.kind {
                TokenKind::LBracket | TokenKind::LBrace | TokenKind::LParen => depth += 1,
                TokenKind::RBracket | TokenKind::RBrace | TokenKind::RParen => {
                    if depth == 0 {
                        return false;
                    }
                    depth -= 1;
                }
                TokenKind::ArrowIn if depth == 0 => return true,
                TokenKind::Newline | TokenKind::Comma | TokenKind::Eof if depth == 0 => {
                    return false;
                }
                _ => {}
            }
            index += 1;
        }
        false
    }

    /// Parse `[a, b]`, `[T: a, b]`, `[T:]`, `[value; N]`, or `[T: a, b, c]` (array).
    fn parse_slice_literal(&mut self, span: Span) -> ParseResult<Expr> {
        self.expect(TokenKind::LBracket, "'['")?;

        if let Some(expr) = self.try_parse_repeated_literal(span) {
            return Ok(expr);
        }
        if let Some(expr) = self.try_parse_explicit_array_literal(span)? {
            return Ok(expr);
        }

        // Explicit form `[T: a, b]` or `[T:]`.
        let saved = self.position;
        let saved_splits = self.splits.len();
        let typed = match self.parse_type() {
            Ok(element_type) if self.matches(TokenKind::Colon) => Some(element_type),
            _ => None,
        };
        if let Some(element_type) = typed {
            let elements = self.parse_element_list(TokenKind::RBracket, "slice literal")?;
            return Ok(Expr::new(
                ExprKind::SliceLiteral {
                    element_type: Some(element_type),
                    elements,
                },
                self.through_last(span),
            ));
        }
        self.restore_speculation(saved, saved_splits);

        let elements = self.parse_element_list(TokenKind::RBracket, "slice literal")?;
        Ok(Expr::new(
            ExprKind::SliceLiteral {
                element_type: None,
                elements,
            },
            self.through_last(span),
        ))
    }

    /// `[value; N]` (repeated) is tried speculatively. A failed attempt must
    /// restore the token stream and fall through to the other literal forms:
    /// `[u8; 5: 1, 2, 3, 4, 5]` starts like a repeated literal but continues
    /// with `:` instead of `]`, and must not become a hard error.
    fn try_parse_repeated_literal(&mut self, span: Span) -> Option<Expr> {
        let after_bracket = self.position;
        let after_bracket_splits = self.splits.len();
        if let Ok(value) = self.parse_expression() {
            if self.matches(TokenKind::Semi) {
                let size_attempt = self.parse_expression().and_then(|size| {
                    self.expect(TokenKind::RBracket, "']'")?;
                    Ok(size)
                });
                if let Ok(size) = size_attempt {
                    return Some(Expr::new(
                        ExprKind::ArrayLiteral {
                            element_type: None,
                            kind: ArrayLiteralKind::Repeated(Box::new(value), Box::new(size)),
                        },
                        self.through_last(span),
                    ));
                }
            }
        }
        self.restore_speculation(after_bracket, after_bracket_splits);
        None
    }

    /// Explicit fixed array `[T; N: a, b, c]`: the element type and the
    /// constant length are part of the literal, and the number of elements
    /// must match the length exactly.
    fn try_parse_explicit_array_literal(&mut self, span: Span) -> ParseResult<Option<Expr>> {
        let saved = self.position;
        let saved_splits = self.splits.len();
        let explicit_array = match self.parse_type() {
            Ok(element_type) if self.matches(TokenKind::Semi) => match self.parse_expression() {
                Ok(size) if self.matches(TokenKind::Colon) => Some((element_type, size)),
                _ => None,
            },
            _ => None,
        };
        let Some((element, size)) = explicit_array else {
            self.restore_speculation(saved, saved_splits);
            return Ok(None);
        };
        let size_span = size.span;
        let elements = self.parse_element_list(TokenKind::RBracket, "array literal")?;
        if let Some(expected_size) = const_int(&size) {
            if expected_size < 0 {
                return Err(ParseError::new(
                    "array length cannot be negative",
                    size_span.line,
                    size_span.column,
                ));
            }
            let expected = expected_size as usize;
            if elements.len() != expected {
                return Err(self.error_current(format!(
                    "array literal has {} elements, but array type requires {}",
                    elements.len(),
                    expected
                )));
            }
        }
        let array_type = Type::Array(ArrayType {
            element: Box::new(element),
            size: Box::new(size),
            span: size_span,
        });
        Ok(Some(Expr::new(
            ExprKind::ArrayLiteral {
                element_type: Some(array_type),
                kind: ArrayLiteralKind::Explicit(elements),
            },
            self.through_last(span),
        )))
    }

    /// Parse a comma/newline-separated element list up to `close`.
    fn parse_element_list(&mut self, close: TokenKind, what: &str) -> ParseResult<Vec<Expr>> {
        self.skip_newlines();
        let mut elements = Vec::new();

        while !self.at(close) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current(format!("unterminated {what}")));
            }

            elements.push(self.parse_expression()?);
            let had_newline = self.at(TokenKind::Newline);
            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
            } else if !self.at(close) && !had_newline {
                return Err(self.error_current(format!(
                    "expected ',' or the closing delimiter in {what}, found {}",
                    self.describe_current()
                )));
            }
        }

        self.expect(close, "the closing delimiter")?;
        Ok(elements)
    }

    fn parse_interface_literal(
        &mut self,
        name: String,
        type_args: Vec<Type>,
        span: Span,
    ) -> ParseResult<Expr> {
        // Shape literals use braces in Flow Syntax. Brackets accepted for migration.
        let close = if self.matches(TokenKind::LBrace) {
            TokenKind::RBrace
        } else if self.matches(TokenKind::LBracket) {
            TokenKind::RBracket
        } else {
            return Err(self.error_current("expected '{' to open a shape literal"));
        };
        self.skip_newlines();

        let mut fields = Vec::new();
        while !self.at(close) {
            if self.at(TokenKind::Eof) {
                return Err(self.error_current("unterminated shape literal"));
            }

            let field_name = self.parse_identifier("field name")?;
            self.expect(TokenKind::Colon, "':'")?;
            let value = self.parse_expression()?;
            fields.push(FieldInit {
                name: field_name,
                value,
            });

            self.skip_newlines();
            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
            }
        }

        let close_msg = if close == TokenKind::RBrace {
            "'}' to close a shape literal"
        } else {
            "']' to close a shape literal"
        };
        self.expect(close, close_msg)?;
        Ok(Expr::new(
            ExprKind::InterfaceLiteral {
                name,
                type_args,
                fields,
            },
            self.through_last(span),
        ))
    }

    fn parse_call_args(&mut self) -> ParseResult<Vec<CallArg>> {
        self.expect(TokenKind::LParen, "'('")?;
        self.parse_call_args_inner()
    }

    fn parse_call_args_inner(&mut self) -> ParseResult<Vec<CallArg>> {
        self.skip_newlines();
        let mut args = Vec::new();

        if self.matches(TokenKind::RParen) {
            return Ok(args);
        }

        loop {
            let direction = match self.current().kind {
                TokenKind::ArrowIn => {
                    self.advance();
                    Direction::In
                }
                TokenKind::Arrow => {
                    self.advance();
                    Direction::Out
                }
                TokenKind::ArrowInOut => {
                    self.advance();
                    Direction::Inout
                }
                _ => Direction::In,
            };

            let value = self.parse_expression()?;
            args.push(CallArg { direction, value });

            let had_newline = self.at(TokenKind::Newline);
            self.skip_newlines();

            if self.matches(TokenKind::Comma) {
                self.skip_newlines();
                if self.at(TokenKind::RParen) {
                    break;
                }
                continue;
            }

            if self.at(TokenKind::RParen) {
                break;
            }

            if had_newline {
                continue;
            }

            return Err(self.error_current(format!(
                "expected ',' or ')' in argument list, found {}",
                self.describe_current()
            )));
        }

        self.expect(TokenKind::RParen, "')'")?;
        Ok(args)
    }

    fn parse_alloc(&mut self, span: Span) -> ParseResult<Expr> {
        self.expect(TokenKind::Alloc, "'alloc'")?;
        self.expect(TokenKind::LParen, "'('")?;
        self.expect(TokenKind::Arrow, "'->'")?;
        let target = self.parse_expression()?;
        self.expect(TokenKind::Comma, "','")?;
        let element_type = self.parse_type()?;
        self.expect(TokenKind::Comma, "','")?;
        let count = self.parse_expression()?;
        self.expect(TokenKind::RParen, "')'")?;

        Ok(Expr::new(
            ExprKind::Alloc {
                target: Box::new(target),
                element_type,
                count: Box::new(count),
            },
            self.through_last(span),
        ))
    }
}

fn token_span(token: &Token) -> Span {
    Span::new(token.line, token.column).with_lexeme(&token.lexeme)
}

fn split_qualified_identifier(token: &Token) -> Vec<ImportName> {
    let mut segments = Vec::new();
    let mut column = token.column;
    for part in token.lexeme.split("::") {
        if part.is_empty() {
            column += 2;
            continue;
        }
        segments.push(ImportName {
            span: Span::new(token.line, column).with_end_column(column + part.chars().count()),
            name: part.to_string(),
        });
        column += part.chars().count() + 2;
    }
    segments
}

/// Evaluate an integer expression made only of literals, unary negation and
/// the arithmetic operators. Results beyond `i128` are saturated, which keeps
/// them outside the range of every supported integer type. Division or
/// remainder by a constant zero returns `None`; the checker reports that
/// separately at the operator. Any non-constant expression returns `None`.
fn const_int(expr: &Expr) -> Option<i128> {
    match &expr.kind {
        ExprKind::Int(text) => parse_integer_literal(text),
        ExprKind::Unary {
            op: UnaryOp::Neg,
            operand,
        } => Some(const_int(operand)?.saturating_neg()),
        ExprKind::Binary { op, left, right } => {
            let left = const_int(left)?;
            let right = const_int(right)?;
            match op {
                BinaryOp::Add => Some(left.checked_add(right).unwrap_or(if right >= 0 {
                    i128::MAX
                } else {
                    i128::MIN
                })),
                BinaryOp::Sub => Some(left.checked_sub(right).unwrap_or(if right < 0 {
                    i128::MAX
                } else {
                    i128::MIN
                })),
                BinaryOp::Mul => Some(left.checked_mul(right).unwrap_or(
                    if (left < 0) ^ (right < 0) {
                        i128::MIN
                    } else {
                        i128::MAX
                    },
                )),
                BinaryOp::Div => {
                    if right == 0 {
                        None
                    } else {
                        Some(
                            left.checked_div(right)
                                .unwrap_or(if (left < 0) ^ (right < 0) {
                                    i128::MIN
                                } else {
                                    i128::MAX
                                }),
                        )
                    }
                }
                BinaryOp::Mod => {
                    if right == 0 {
                        None
                    } else {
                        // The only overflow is `i128::MIN % -1`, whose value is
                        // mathematically zero.
                        Some(left.checked_rem(right).unwrap_or(0))
                    }
                }
                BinaryOp::BitAnd => Some(left & right),
                BinaryOp::BitOr => Some(left | right),
                BinaryOp::BitXor => Some(left ^ right),
                BinaryOp::Shl => {
                    if !(0..128).contains(&right) {
                        None
                    } else {
                        Some(left.wrapping_shl(right as u32))
                    }
                }
                BinaryOp::Shr => {
                    if !(0..128).contains(&right) {
                        None
                    } else {
                        Some(left.wrapping_shr(right as u32))
                    }
                }
                _ => None,
            }
        }
        _ => None,
    }
}
