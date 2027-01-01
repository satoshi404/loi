//! Abstract syntax tree for Loi.
//!
//! The AST mirrors the declarations, statements and expressions described in
//! `SINTAXE.md`. Every statement and expression carries a start [`Span`] so
//! later passes can report precise diagnostics.

use serde::{Deserialize, Serialize};

/// A 1-based source position.
///
/// `end_column` is the 1-based column just past the token when the parser
/// knows it. Diagnostics use it to underline exactly the token instead of
/// guessing the extent from the source line.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub struct Span {
    pub line: usize,
    pub column: usize,
    pub end_line: Option<usize>,
    pub end_column: Option<usize>,
}

impl Span {
    pub fn new(line: usize, column: usize) -> Self {
        Self {
            line,
            column,
            end_line: None,
            end_column: None,
        }
    }

    pub fn with_end(mut self, end_line: usize, end_column: usize) -> Self {
        self.end_line = Some(end_line);
        self.end_column = Some(end_column);
        self
    }

    pub fn with_end_column(mut self, end_column: usize) -> Self {
        self.end_line.get_or_insert(self.line);
        self.end_column = Some(end_column);
        self
    }

    /// Attach the length of `lexeme` as this span's end position.
    pub fn with_lexeme(mut self, lexeme: &str) -> Self {
        self.end_line = Some(self.line);
        self.end_column = Some(self.column + lexeme.chars().count());
        self
    }

    pub fn end_line(&self) -> usize {
        self.end_line.unwrap_or(self.line)
    }

    pub fn end_column(&self) -> usize {
        self.end_column.unwrap_or(self.column)
    }
}

/// Visibility of a declaration. `Hidden` is the default (`SINTAXE.md`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Visibility {
    #[default]
    Hidden,
    Visible,
}

/// Parameter and call-argument direction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum Direction {
    #[default]
    In,
    Out,
    Inout,
}

/// A Loi type. Slices are written `[T]` and generic instantiations `Name<T>`.
///
/// Every variant carries the span of the complete type text (including the
/// brackets of a slice and the `<...>` of a generic). Diagnostics use that span
/// instead of falling back to the enclosing statement.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub enum Type {
    Named(String, Span),
    Slice(Box<Type>, Span),
    /// Fixed-size array `[T; N]`.
    Array(ArrayType),
    /// The never type `!`.
    Never(Span),
    /// A generic instantiation such as `Vec<i32>`. It is resolved to a
    /// `Named` type by monomorphization before type checking.
    Generic(String, Vec<Type>, Span),
    /// A C callback signature such as `callback(i32) => void`. A plain
    /// `callback` remains a `Named` type and resolves to the fixed ABI.
    Callback {
        params: Vec<Type>,
        /// `None` means `=> void`.
        result: Option<Box<Type>>,
        span: Span,
    },
}

impl Type {
    /// A named type without a source span, for synthesized types and tests.
    pub fn named(name: impl Into<String>) -> Self {
        Self::Named(name.into(), Span::default())
    }

    /// A slice type without an explicit source span.
    pub fn slice(element: Type) -> Self {
        let span = element.span();
        Self::Slice(Box::new(element), span)
    }

    /// A fixed-size array type without an explicit source span.
    pub fn array(element: Type, size: Expr) -> Self {
        let span = element.span();
        Self::Array(ArrayType {
            element: Box::new(element),
            size: Box::new(size),
            span,
        })
    }

    /// A generic type without a source span, for synthesized types and tests.
    pub fn generic(name: impl Into<String>, args: Vec<Type>) -> Self {
        Self::Generic(name.into(), args, Span::default())
    }

    /// The source extent of this type.
    pub fn span(&self) -> Span {
        match self {
            Self::Named(_, span) | Self::Slice(_, span) | Self::Generic(_, _, span) => *span,
            Self::Never(span) => *span,
            Self::Callback { span, .. } => *span,
            Self::Array(array) => array.span,
        }
    }
}

/// Spans are diagnostic metadata, not part of a type's meaning: two types are
/// equal when their names and structure match, regardless of where they were
/// written. This keeps AST assertions focused on syntax.
impl PartialEq for Type {
    fn eq(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Named(left, _), Self::Named(right, _)) => left == right,
            (Self::Slice(left, _), Self::Slice(right, _)) => left == right,
            (Self::Array(left), Self::Array(right)) => left == right,
            (Self::Generic(left_name, left_args, _), Self::Generic(right_name, right_args, _)) => {
                left_name == right_name && left_args == right_args
            }
            (
                Self::Callback {
                    params: left_params,
                    result: left_result,
                    ..
                },
                Self::Callback {
                    params: right_params,
                    result: right_result,
                    ..
                },
            ) => left_params == right_params && left_result == right_result,
            _ => false,
        }
    }
}

impl Eq for Type {}

/// A constraint written on a generic type parameter, for example the `Clone`
/// in `flow f<T: Clone + Eq>`.
///
/// Constraint names are not global keywords: they are ordinary identifiers
/// recognized only in bound position by the parser. This keeps the canonical
/// keyword set unchanged while giving diagnostics a closed vocabulary.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum TypeBound {
    /// `clone(value)` works for the type. Every Loi type is cloneable after
    /// deep clone was added, including shapes containing slices.
    Clone,
    /// The type may be copied implicitly (no `give`/`clone` needed): numbers,
    /// bool, marks, opaque handles and `cstr`.
    Copy,
    /// The type supports `==` and `!=`: numbers, bool, marks, `cstr`, opaque
    /// handles, shapes, choices and slices whose elements support `Eq`.
    Eq,
    /// The type supports `<`, `<=`, `>` and `>=`: numbers, bool, marks, `cstr`,
    /// shapes, choices and slices whose elements support `Ord`. Opaque handles
    /// and callbacks have no meaningful order.
    Ord,
}

impl std::fmt::Display for TypeBound {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Clone => write!(f, "Clone"),
            Self::Copy => write!(f, "Copy"),
            Self::Eq => write!(f, "Eq"),
            Self::Ord => write!(f, "Ord"),
        }
    }
}

/// One parameter of a generic shape or flow, including its constraints.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct TypeParam {
    pub span: Span,
    pub name: String,
    pub bounds: Vec<TypeBound>,
}

/// One argument of a declaration attribute.
///
/// `@cfg(os = "windows")` uses a named argument (`key = value`), while
/// `@deprecated("use x")` and `@entry(console)` use a positional value. A bare
/// value may be a string, an integer, a boolean or an identifier such as
/// `windows_gui`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum AttributeValue {
    String(String),
    Integer(i64),
    Bool(bool),
    Identifier(String),
}

impl std::fmt::Display for AttributeValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::String(value) => write!(f, "\"{value}\""),
            Self::Integer(value) => write!(f, "{value}"),
            Self::Bool(value) => write!(f, "{value}"),
            Self::Identifier(value) => write!(f, "{value}"),
        }
    }
}

/// A single argument of a declaration attribute, with its own source span.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AttributeArg {
    pub span: Span,
    /// `Some` for `key = value`; `None` for a positional value.
    pub key: Option<String>,
    pub value: AttributeValue,
}

/// A declarative attribute written before a declaration, e.g. `@inline` or
/// `@deprecated("use x")`.
///
/// Attributes carry semantic metadata that affects ABI, code generation,
/// conditional compilation, diagnostics and build configuration. They are
/// distinct from `with { ... }`, which holds structural properties such as
/// layout and alignment.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Attribute {
    pub name: String,
    pub args: Vec<AttributeArg>,
    pub span: Span,
}

impl Attribute {
    /// The first positional argument, whatever its value kind.
    pub fn positional(&self) -> Option<&AttributeValue> {
        self.args
            .iter()
            .find(|arg| arg.key.is_none())
            .map(|arg| &arg.value)
    }

    /// The value of the named argument `key`.
    pub fn named(&self, key: &str) -> Option<&AttributeValue> {
        self.args
            .iter()
            .find(|arg| arg.key.as_deref() == Some(key))
            .map(|arg| &arg.value)
    }
}

/// A complete source file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub items: Vec<Item>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum Item {
    Import(ImportDecl),
    Interface(InterfaceDecl),
    /// `mark Name [ A, B ]`: a finite set of payload-free tags.
    Mark(MarkDecl),
    /// `choice Name [ A: T, B: U ]`: a tagged union with one payload per
    /// variant.
    Choice(ChoiceDecl),
    Opaque(OpaqueDecl),
    Global(GlobalDecl),
    Function(FunctionDecl),
}

impl Item {
    /// The name a declaration contributes to the program namespace.
    ///
    /// `import` declarations carry no name; they are resolved by the driver
    /// before semantic analysis.
    pub fn declared_name(&self) -> Option<&str> {
        match self {
            Item::Import(_) => None,
            Item::Interface(decl) => Some(&decl.name),
            Item::Mark(decl) => Some(&decl.name),
            Item::Choice(decl) => Some(&decl.name),
            Item::Opaque(decl) => Some(&decl.name),
            Item::Global(decl) => Some(&decl.name),
            Item::Function(decl) => Some(&decl.name),
        }
    }

    /// The start of the declaration, for diagnostics about references to it.
    pub fn span(&self) -> Span {
        match self {
            Item::Import(decl) => decl.span,
            Item::Interface(decl) => decl.span,
            Item::Mark(decl) => decl.span,
            Item::Choice(decl) => decl.span,
            Item::Opaque(decl) => decl.span,
            Item::Global(decl) => decl.span,
            Item::Function(decl) => decl.span,
        }
    }

    /// How other modules may refer to this declaration. Imports are not
    /// declarations and have no visibility.
    pub fn visibility(&self) -> Visibility {
        match self {
            Item::Import(_) => Visibility::Hidden,
            Item::Interface(decl) => decl.visibility,
            Item::Mark(decl) => decl.visibility,
            Item::Choice(decl) => decl.visibility,
            Item::Opaque(decl) => decl.visibility,
            Item::Global(decl) => decl.visibility,
            Item::Function(decl) => decl.visibility,
        }
    }
}

/// A name or alias in an import, with the span of its own lexeme.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportName {
    pub span: Span,
    pub name: String,
}

/// One item inside a grouped import: `fmt`, or `fmt as f`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportGroupItem {
    pub name: ImportName,
    pub alias: Option<ImportName>,
}

/// Import form.
///
/// - `Path`: legacy/explicit file path import, e.g. `import "stdlib/std.loi"`.
/// - `Logical`: logical namespace path, e.g. `import std::fmt`.
/// - `Group`: grouped logical import, e.g. `import std::{fmt, vec as v}`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImportKind {
    Path {
        span: Span,
        path: String,
        alias: Option<ImportName>,
    },
    Logical {
        segments: Vec<ImportName>,
        alias: Option<ImportName>,
    },
    Group {
        base: Vec<ImportName>,
        items: Vec<ImportGroupItem>,
    },
}

/// `import "path.loi" [as name]` loads another source file into the
/// compilation unit and binds it under `alias`, or its file stem when absent.
/// `open import ...` additionally re-exports that module's `open`
/// declarations through this module, so package roots can expose them without
/// copying declarations. Logical and grouped forms are parsed by the frontend;
/// resolution support is staged by the module resolver.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImportDecl {
    /// Span of the whole declaration, from `import`/`open` to the last token.
    pub span: Span,
    pub public: bool,
    pub kind: ImportKind,
    /// Declarative `@attributes` written before the import. Only `@cfg` is
    /// meaningful on imports (it gates resolution/loading).
    pub attributes: Vec<Attribute>,
}

/// A top-level `let`/`var` declaration. Globals are initialized once, before
/// any function runs, and their initializers must be constant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct GlobalDecl {
    pub span: Span,
    pub visibility: Visibility,
    pub mutable: bool,
    pub name: String,
    pub ty: Option<Type>,
    pub value: Expr,
    /// Declarative `@attributes` written before the declaration.
    pub attributes: Vec<Attribute>,
    /// Optional `with { ... }` attribute block.
    pub with_attrs: Option<WithBlock>,
}

/// A fixed-size array type `[T; N]`.
#[derive(Debug, Clone, Eq, Serialize, Deserialize)]
pub struct ArrayType {
    pub element: Box<Type>,
    pub size: Box<Expr>,
    pub span: Span,
}

impl PartialEq for ArrayType {
    fn eq(&self, other: &Self) -> bool {
        // The length is part of an array's type: `[u8; 4]` and `[u8; 8]` are
        // different types. Spans are diagnostic metadata, so the size
        // expressions are compared without them.
        self.element == other.element
            && (self.size == other.size || expr_eq_ignoring_spans(&self.size, &other.size))
    }
}

/// Compare two expressions without looking at their source spans.
///
/// Array lengths are only allowed to be constant expressions, and parsing the
/// same `[T; N]` in two places must yield equal types even when the two
/// occurrences sit on different lines. This covers the expression forms the
/// parser accepts in a length (literals, names, unary/binary arithmetic,
/// casts, calls and member/index paths); anything else falls back to being
/// unequal, which is conservative rather than silently wrong.
fn expr_eq_ignoring_spans(left: &Expr, right: &Expr) -> bool {
    match (&left.kind, &right.kind) {
        (ExprKind::Int(a), ExprKind::Int(b)) => a == b,
        (ExprKind::Float(a), ExprKind::Float(b)) => a == b,
        (ExprKind::Bool(a), ExprKind::Bool(b)) => a == b,
        (ExprKind::Ident(a), ExprKind::Ident(b)) => a == b,
        (
            ExprKind::Unary {
                op: left_op,
                operand: left_operand,
            },
            ExprKind::Unary {
                op: right_op,
                operand: right_operand,
            },
        ) => left_op == right_op && expr_eq_ignoring_spans(left_operand, right_operand),
        (
            ExprKind::Binary {
                op: left_op,
                left: left_left,
                right: left_right,
            },
            ExprKind::Binary {
                op: right_op,
                left: right_left,
                right: right_right,
            },
        ) => {
            left_op == right_op
                && expr_eq_ignoring_spans(left_left, right_left)
                && expr_eq_ignoring_spans(left_right, right_right)
        }
        (
            ExprKind::Cast {
                expr: left_expr,
                ty: left_ty,
            },
            ExprKind::Cast {
                expr: right_expr,
                ty: right_ty,
            },
        ) => expr_eq_ignoring_spans(left_expr, right_expr) && left_ty == right_ty,
        (
            ExprKind::Call { callee: lc, type_args: lt, args: la },
            ExprKind::Call { callee: rc, type_args: rt, args: ra },
        ) => call_eq_ignoring_spans(lc, lt, la, rc, rt, ra),
        (
            ExprKind::Member {
                base: left_base,
                field: left_field,
            },
            ExprKind::Member {
                base: right_base,
                field: right_field,
            },
        ) => left_field == right_field && expr_eq_ignoring_spans(left_base, right_base),
        (
            ExprKind::GenericType {
                name: left_name,
                type_args: left_args,
            },
            ExprKind::GenericType {
                name: right_name,
                type_args: right_args,
            },
        ) => left_name == right_name && left_args == right_args,
        (ExprKind::Await(left), ExprKind::Await(right)) => expr_eq_ignoring_spans(left, right),
        (
            ExprKind::Index {
                base: left_base,
                index: left_index,
            },
            ExprKind::Index {
                base: right_base,
                index: right_index,
            },
        ) => {
            expr_eq_ignoring_spans(left_base, right_base)
                && expr_eq_ignoring_spans(left_index, right_index)
        }
        (ExprKind::Comptime(left_inner), ExprKind::Comptime(right_inner)) => {
            expr_eq_ignoring_spans(left_inner, right_inner)
        }
        _ => false,
    }
}

fn call_eq_ignoring_spans(
    lc: &Expr,
    lt: &[Type],
    la: &[CallArg],
    rc: &Expr,
    rt: &[Type],
    ra: &[CallArg],
) -> bool {
    lt == rt
        && la.len() == ra.len()
        && expr_eq_ignoring_spans(lc, rc)
        && la
            .iter()
            .zip(ra.iter())
            .all(|(a, b)| a.direction == b.direction && expr_eq_ignoring_spans(&a.value, &b.value))
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterfaceDecl {
    pub span: Span,
    /// Source line of the closing `]`, used to place trailing comments.
    pub close_line: usize,
    pub visibility: Visibility,
    pub name: String,
    /// Type parameters declared as `shape Name<T, U>`, optionally bounded
    /// (`shape Name<T: Copy>`).
    pub type_params: Vec<TypeParam>,
    pub fields: Vec<FieldDecl>,
    /// Declarative `@attributes` written before the declaration.
    pub attributes: Vec<Attribute>,
    /// Optional `with { ... }` attribute block.
    pub with_attrs: Option<WithBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldDecl {
    pub span: Span,
    pub name: String,
    pub ty: Type,
    pub default: Option<Expr>,
}

/// `mark Name [ A, B ]` declares a finite set of payload-free tags. A mark is
/// a scalar: it can be bound, copied, passed to flows and compared with
/// `==`/`!=`. Variants are referenced as `Name.Variant`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkDecl {
    pub span: Span,
    /// Source line of the closing `]`, used to place trailing comments.
    pub close_line: usize,
    pub visibility: Visibility,
    pub name: String,
    pub variants: Vec<MarkVariant>,
    /// Declarative `@attributes` written before the declaration.
    pub attributes: Vec<Attribute>,
    /// Optional `with { ... }` attribute block.
    pub with_attrs: Option<WithBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MarkVariant {
    pub span: Span,
    pub name: String,
}

/// `choice Name<T> { A: T, B }` declares a tagged union. A variant may carry
/// one payload (`A: T`) or no payload (`B`). A value is built with
/// `Name.Variant(value)` or `Name.Variant` (payload-free), tested with
/// `value is Name.Variant`, and read with `value.Variant` (checked at runtime).
///
/// `type_params` is empty for non-generic choices. Generic choices are
/// monomorphized before type checking, like generic shapes and flows.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceDecl {
    pub span: Span,
    /// Source line of the closing `]`, used to place trailing comments.
    pub close_line: usize,
    pub visibility: Visibility,
    pub name: String,
    /// Type parameters declared as `choice Name<T, U>`. `serde(default)` keeps
    /// cached ASTs written before generic choices readable.
    #[serde(default)]
    pub type_params: Vec<TypeParam>,
    pub variants: Vec<ChoiceVariant>,
    /// Declarative `@attributes` written before the declaration.
    pub attributes: Vec<Attribute>,
    /// Optional `with { ... }` attribute block.
    pub with_attrs: Option<WithBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ChoiceVariant {
    pub span: Span,
    pub name: String,
    /// `None` for a payload-free variant such as `Nil`. `serde(default)` keeps
    /// cached ASTs written before unit variants readable as payload variants.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ty: Option<Type>,
}

/// A foreign handle. `opaque Name` is a distinct, copyable scalar that the
/// backend represents as an opaque pointer (`void *`). It cannot be
/// dereferenced, indexed or inspected; it only moves across the FFI boundary.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct OpaqueDecl {
    pub span: Span,
    pub visibility: Visibility,
    pub name: String,
    /// Declarative `@attributes` written before the declaration.
    pub attributes: Vec<Attribute>,
    /// Optional `with { ... }` attribute block.
    pub with_attrs: Option<WithBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FunctionDecl {
    pub span: Span,
    pub visibility: Visibility,
    pub name: String,
    /// Type parameters declared as `flow name<T, U>`, optionally bounded
    /// (`flow name<T: Clone + Eq>`).
    pub type_params: Vec<TypeParam>,
    /// True for `comptime flow`: the body must be pure and is evaluated at
    /// compile time when called from a constant context.
    pub comptime: bool,
    /// True for `comptime protect flow`: runs at compile time with a temporary arena.
    pub comptime_protect: bool,
    /// True for `pure flow`: the body is side-effect-free (no alloc, io,
    /// or mutable global state) and may be reordered/cached by backends.
    pub pure: bool,
    /// True for `io flow`: performs I/O.
    pub io: bool,
    /// True for `protect flow`: uses the caller's protect region for allocations.
    pub protect: bool,
    /// True for `unsafe flow`: requires explicit unsafe block at call site.
    pub unsafe_: bool,
    /// True for `async flow`: calls return `Task<T>` and run on a thread.
    #[serde(default)]
    pub async_: bool,
    /// True for `alloc flow`: allocates memory (legacy, implied by protect).
    pub allocates: bool,
    pub params: Vec<Param>,
    pub return_type: Option<Type>,
    pub body: Block,
    /// True for `extern flow`: the declaration has no Loi body and resolves to
    /// a C symbol at link time.
    pub external: bool,
    /// Optional C symbol for an `extern flow ... as <symbol>` declaration.
    /// `None` means the Loi name is the C symbol.
    pub link_name: Option<String>,
    /// Declarative `@attributes` written before the declaration.
    pub attributes: Vec<Attribute>,
    /// Optional `with { ... }` attribute block.
    pub with_attrs: Option<WithBlock>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Param {
    pub span: Span,
    pub direction: Direction,
    pub name: String,
    pub ty: Type,
    /// True for `... name: T`. The declared type is the element type; the flow
    /// sees the collected arguments as a `[]T` slice.
    pub variadic: bool,
    /// ABI hint for `extern flow` slice parameters: `"data"` passes the slice
    /// buffer pointer (`T *`) instead of the full `LoiSlice`. Only valid on
    /// `extern flow` slice parameters.
    pub c_pass: Option<String>,
}

/// A `with { ... }` attribute block attached to a declaration.
/// Contains key-value pairs for configuration like alignment, inlining, etc.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithBlock {
    pub span: Span,
    pub attrs: Vec<WithAttr>,
}

impl WithBlock {
    /// Return the boolean value of `key`, if present with a boolean value.
    pub fn bool_attr(&self, key: &str) -> Option<bool> {
        self.attrs
            .iter()
            .find_map(|attr| match (&*attr.key, &attr.value) {
                (name, WithValue::Bool(value)) if name == key => Some(*value),
                _ => None,
            })
    }

    /// Return the integer value of `key`, if present with an integer value.
    pub fn int_attr(&self, key: &str) -> Option<i64> {
        self.attrs
            .iter()
            .find_map(|attr| match (&*attr.key, &attr.value) {
                (name, WithValue::Integer(value)) if name == key => Some(*value),
                _ => None,
            })
    }
}

/// A single attribute inside a `with { }` block: `key: value`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct WithAttr {
    pub span: Span,
    pub key: String,
    pub value: WithValue,
}

/// Value of a `with` attribute.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum WithValue {
    Bool(bool),
    Integer(i64),
    String(String),
    Identifier(String), // for references to other attrs or keywords like `little`, `true`
}

impl std::fmt::Display for WithValue {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WithValue::Bool(b) => write!(f, "{b}"),
            WithValue::Integer(n) => write!(f, "{n}"),
            WithValue::String(s) => write!(f, "\"{s}\""),
            WithValue::Identifier(id) => write!(f, "{id}"),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Block {
    pub statements: Vec<Stmt>,
    /// Source line of the opening `{`, used to anchor comments.
    pub open_line: usize,
    /// Source line of the closing `}`, used to anchor comments.
    pub close_line: usize,
}

/// A statement together with its starting source position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stmt {
    pub kind: StmtKind,
    pub span: Span,
}

impl Stmt {
    pub fn new(kind: StmtKind, span: Span) -> Self {
        Self { kind, span }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum StmtKind {
    Let {
        mutable: bool,
        name: String,
        ty: Option<Type>,
        value: Option<Expr>,
    },
    Assign {
        target: Expr,
        op: AssignOp,
        value: Expr,
    },
    Expr(Expr),
    If {
        condition: Expr,
        then_block: Block,
        else_branch: Option<ElseBranch>,
    },
    While {
        condition: Expr,
        body: Block,
    },
    ForRange {
        variable: String,
        start: Expr,
        end: Expr,
        body: Block,
    },
    ForEach {
        /// Optional index binding: `for i, <- item in items`.
        index: Option<String>,
        direction: Direction,
        variable: String,
        iterable: Expr,
        body: Block,
    },
    Protect(Block),
    /// A named memory region with the same cleanup semantics as `protect`.
    Region(Block),
    /// An explicit unsafe block: low-level operations that bypass ordinary
    /// safety checks are only allowed here (and inside `protect`).
    Unsafe(Block),
    /// A linear resource binding with a compiler-inserted release on every
    /// exit path: `guard f <- file_open() { ... }`.
    Guard {
        name: String,
        ty: Option<Type>,
        value: Expr,
        body: Block,
    },
    /// `splice expr`: insert the statements of a comptime `Code` value here.
    Splice(Expr),
    Return(Option<Expr>),
    Continue,
    Break,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ElseBranch {
    Block(Block),
    If(Box<Stmt>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum AssignOp {
    Assign,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    BitAnd,
    BitOr,
    BitXor,
    Shl,
    Shr,
}

/// An expression together with its starting source position.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Expr {
    pub kind: ExprKind,
    pub span: Span,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ArrayLiteralKind {
    /// `[value; N]` - repeated value
    Repeated(Box<Expr>, Box<Expr>),
    /// `[T: a, b, c]` - explicit elements with count matching type
    Explicit(Vec<Expr>),
}

impl Expr {
    pub fn new(kind: ExprKind, span: Span) -> Self {
        Self { kind, span }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum ExprKind {
    Int(String),
    Float(String),
    Bool(bool),
    /// A string literal. The stored text is already unescaped; its runtime
    /// type is `[u8]` and its length is the number of UTF-8 bytes.
    String(String),
    /// A character literal `'n'`. The stored value is the byte (a `u8`).
    Char(u8),
    Ident(String),
    /// `Name<T, ...>` in expression position, used only as the base of a
    /// choice variant reference such as `Option<i32>.Some`. The monomorphizer
    /// resolves it to the concrete instantiated choice name before checking.
    GenericType {
        name: String,
        type_args: Vec<Type>,
    },
    /// `[a, b, c]` (inferred), `[T: a, b, c]` (explicit) or `[T:]` (empty).
    SliceLiteral {
        element_type: Option<Type>,
        elements: Vec<Expr>,
    },
    /// `[T; N]` - fixed-size array literal. Either repeated `[value; N]` or
    /// explicit `[T: a, b, c]` with exact count.
    ArrayLiteral {
        element_type: Option<Type>,
        kind: ArrayLiteralKind,
    },
    InterfaceLiteral {
        name: String,
        type_args: Vec<Type>,
        fields: Vec<FieldInit>,
    },
    Unary {
        op: UnaryOp,
        operand: Box<Expr>,
    },
    Binary {
        op: BinaryOp,
        left: Box<Expr>,
        right: Box<Expr>,
    },
    Cast {
        expr: Box<Expr>,
        ty: Type,
    },
    Call {
        callee: Box<Expr>,
        type_args: Vec<Type>,
        args: Vec<CallArg>,
    },
    Alloc {
        target: Box<Expr>,
        element_type: Type,
        count: Box<Expr>,
    },
    Move(Box<Expr>),
    Copy(Box<Expr>),
    Member {
        base: Box<Expr>,
        field: String,
    },
    Index {
        base: Box<Expr>,
        index: Box<Expr>,
    },
    /// `comptime expr`: force compile-time evaluation.
    Comptime(Box<Expr>),
    /// `quote { ... }`: a comptime value holding a block of Loi statements.
    Quote(Block),
    /// `unquote(expr)`: splice a comptime value into an enclosing `quote`.
    Unquote(Box<Expr>),
    /// `await expr`: wait for a `Task<T>` and produce its result `T`.
    Await(Box<Expr>),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FieldInit {
    pub name: String,
    pub value: Expr,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CallArg {
    pub direction: Direction,
    pub value: Expr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum UnaryOp {
    Neg,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum BinaryOp {
    Or,
    And,
    /// `is`: tests which variant a `choice` value holds.
    Is,
    Eq,
    Neq,
    Lt,
    Lte,
    Gt,
    Gte,
    BitOr,
    BitXor,
    BitAnd,
    Shl,
    Shr,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
}

/// Parse an integer literal text into an `i128`.
///
/// Supports decimal, hexadecimal (`0x`/`0X`) and binary (`0b`/`0B`) prefixes.
/// Underscores are ignored. Returns `None` for an invalid or overflowing literal
/// so callers can report it as out of range instead of silently saturating.
pub fn parse_integer_literal(text: &str) -> Option<i128> {
    let text = text.replace('_', "");
    let (radix, digits) = if let Some(rest) = text.strip_prefix("0x").or(text.strip_prefix("0X")) {
        (16, rest)
    } else if let Some(rest) = text.strip_prefix("0b").or(text.strip_prefix("0B")) {
        (2, rest)
    } else {
        (10, text.as_str())
    };
    i128::from_str_radix(digits, radix).ok()
}
