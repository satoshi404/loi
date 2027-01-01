//! Module name resolution and visibility enforcement.
//!
//! The driver loads each source file as a module and flattens the items into
//! one program. This pass runs on each module's own items *before*
//! monomorphization: it resolves `module::item` references, rejects references
//! to `sealed` declarations from another module, and gives declarations that
//! exist in more than one module a qualified internal name such as `a::helper`.
//! Unique names stay untouched, so single-module programs keep their existing
//! C symbols. The checker, monomorphizer and backend therefore see one global
//! namespace, but one with distinct names for cross-module collisions.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::checker::is_intrinsic_name;
use crate::diagnostic::Diagnostic;
use crate::types::release_flow_name_for;

/// Where a declaration was declared, for sealed-reference diagnostics.
#[derive(Debug, Clone)]
pub struct ModuleExport {
    /// Module whose export namespace contains this entry. A package root gets
    /// entries for every `open` declaration it re-exports with `open import`.
    pub module: usize,
    /// Module that actually declares the item. Re-exports do not create a new
    /// declaration, so mangling and C symbols stay tied to the owner.
    pub owner: usize,
    pub name: String,
    pub visibility: Visibility,
    pub span: Span,
    /// Named result of a flow, used to check the release call a `guard`
    /// synthesizes from an initializer's type.
    pub return_type: Option<String>,
}

/// One item bound by `import module::item [as name]`.
#[derive(Debug, Clone)]
pub struct ItemBinding {
    /// Module whose export table contains the item (the imported parent).
    pub module: usize,
    /// Source name of the item in that module.
    pub item: String,
    /// Span of the item or alias lexeme, for diagnostics.
    pub span: Span,
}

/// The names a module can use in qualified references. Every module can refer
/// to itself by its own name; imports add the aliases written in that file.
///
/// `open` holds the modules whose public items are visible without
/// qualification: the module itself plus every `open import` reachable through
/// `open import`s. `items` holds the names bound by explicit item imports, which
/// are visible without qualification but expose no namespace.
#[derive(Debug, Clone)]
pub struct ModuleView {
    pub name: String,
    pub aliases: HashMap<String, usize>,
    pub open: HashSet<usize>,
    pub items: HashMap<String, ItemBinding>,
}

/// All declarations, keyed by their source name. Several modules may contribute
/// the same name; the resolver gives each contribution a qualified internal
/// name so the rest of the compiler sees a unique namespace.
#[derive(Debug, Clone, Default)]
pub struct ResolutionContext {
    pub exports: HashMap<String, Vec<ModuleExport>>,
}

struct Resolver<'a> {
    module: usize,
    views: &'a [ModuleView],
    context: &'a ResolutionContext,
    diagnostics: Vec<Diagnostic>,
    /// Local bindings, innermost scope last. A parameter or `let` shadows a
    /// declaration with the same name, so it must never be resolved (or
    /// mangled) as a module export.
    scopes: Vec<HashSet<String>>,
}

impl Resolver<'_> {
    /// Names owned by the compiler or by the C entry point cannot be mangled.
    /// A duplicate `main` is a genuine program error and stays a checker error.
    fn is_reserved(name: &str) -> bool {
        name == "main" || is_intrinsic_name(name)
    }

    /// The internal name a declaration from `module` contributes. Only names
    /// declared in several modules need a qualifier; unique names keep their
    /// source spelling and therefore their existing C symbols.
    fn declared_name(&self, name: &str, module: usize) -> String {
        let shared = self.context.exports.get(name).is_some_and(|entries| {
            entries
                .iter()
                .map(|entry| entry.owner)
                .collect::<HashSet<_>>()
                .len()
                > 1
        });
        if shared && !Self::is_reserved(name) {
            format!("{}::{}", self.views[module].name, name)
        } else {
            name.to_string()
        }
    }

    fn is_local(&self, name: &str) -> bool {
        self.scopes.iter().rev().any(|scope| scope.contains(name))
    }

    /// Report an exported name that the importing module did not import. The
    /// help spells out the qualified form and the `open import` escape, so the
    /// fix is mechanical rather than a search through the other module.
    fn not_in_scope(&mut self, name: &str, span: Span, entries: &[ModuleExport]) {
        let mut suggestions = Vec::new();
        for entry in entries {
            if entry.visibility != Visibility::Visible {
                continue;
            }
            for (alias, target) in &self.views[self.module].aliases {
                if *target == entry.module && alias != &self.views[self.module].name {
                    suggestions.push(format!("{alias}::{name}"));
                }
            }
        }
        suggestions.sort();
        suggestions.dedup();
        let mut diagnostic = Diagnostic::from_error(
            format!(
                "'{name}' is not in scope in module '{}'",
                self.views[self.module].name
            ),
            span,
        )
        .with_label("name declared elsewhere but not imported here");
        if suggestions.is_empty() {
            diagnostic = diagnostic.with_help(
                "import the module that declares it, or bind it with `import module::name`",
            );
        } else {
            diagnostic = diagnostic.with_help(format!(
                "qualify it as {} (or `open import` the module to use it unqualified)",
                suggestions.join(" or ")
            ));
        }
        self.diagnostics.push(diagnostic);
    }

    fn check_sealed(&mut self, declaration: &ModuleExport, alias: Option<&str>, span: Span) {
        if declaration.visibility == Visibility::Hidden && declaration.owner != self.module {
            let message = match alias {
                Some(alias) => format!(
                    "item '{}' is sealed in module '{alias}' and cannot be used here",
                    declaration.name
                ),
                None => format!(
                    "'{}' is sealed in module '{}' and cannot be used from module '{}'",
                    declaration.name,
                    self.views[declaration.owner].name,
                    self.views[self.module].name
                ),
            };
            self.diagnostics.push(
                Diagnostic::from_error(message, span)
                    .with_label("sealed item used here")
                    .with_secondary(declaration.span, "sealed here"),
            );
        }
    }

    /// Resolve one reference. Qualified names select a module; unqualified
    /// names bind to the current module first, then to a unique declaration
    /// elsewhere. An unqualified name shared by several other modules is
    /// ambiguous and must be qualified by the caller.
    fn name(&mut self, name: &str, span: Span) -> String {
        // The lexer folds `fmt::(` into the intrinsic token `fmt::`. It is a
        // call spelling, not a module path, so no import alias is required.
        if name == "fmt::" {
            return name.to_string();
        }
        if let Some((alias, item)) = name.split_once("::") {
            if item.contains("::") {
                self.diagnostics.push(
                    Diagnostic::from_error(
                        format!("nested module path '{name}' is not supported; use one 'module::item' level"),
                        span,
                    )
                    .with_label("unsupported qualified name"),
                );
                return item.rsplit("::").next().unwrap_or(item).to_string();
            }
            if let Some(binding) = self.views[self.module].items.get(alias).cloned() {
                self.diagnostics.push(
                    Diagnostic::from_error(
                        format!("'{alias}' is an imported item, not a module namespace"),
                        span,
                    )
                    .with_label("item import used in a qualified reference")
                    .with_help(format!(
                        "call '{alias}' directly, or import the module '{}' to write '{}::{item}'",
                        self.views[binding.module].name, self.views[binding.module].name
                    )),
                );
                return item.to_string();
            }
            let Some(&target) = self.views[self.module].aliases.get(alias) else {
                self.diagnostics.push(
                    Diagnostic::from_error(format!("unknown module '{alias}'"), span)
                        .with_label("no module with this name is imported here")
                        .with_help(format!("add an `import \"...\" as {alias}` declaration")),
                );
                return item.to_string();
            };
            let candidates = self
                .context
                .exports
                .get(item)
                .into_iter()
                .flatten()
                .filter(|entry| entry.module == target)
                .cloned()
                .collect::<Vec<_>>();
            let Some(declaration) = candidates.first() else {
                self.diagnostics.push(
                    Diagnostic::from_error(format!("module '{alias}' has no item '{item}'"), span)
                        .with_label("unknown item in this module"),
                );
                return item.to_string();
            };
            let owners = candidates
                .iter()
                .map(|entry| entry.owner)
                .collect::<HashSet<_>>();
            if owners.len() > 1 {
                self.diagnostics.push(
                    Diagnostic::from_error(
                        format!("module '{alias}' has ambiguous item '{item}'"),
                        span,
                    )
                    .with_label("several declarations are re-exported under this name"),
                );
            }
            self.check_sealed(declaration, Some(alias), span);
            return self.declared_name(item, declaration.owner);
        }

        // A local parameter or `let` shadows any declaration with this name.
        if self.is_local(name) {
            return name.to_string();
        }
        // Explicit `import module::name [as alias]` binds exactly this name.
        // The local name is not an export of any module, so this lookup cannot
        // go through `exports[name]`.
        if let Some(binding) = self.views[self.module].items.get(name).cloned()
            && let Some(entries) = self.context.exports.get(&binding.item)
        {
            let visible = entries
                .iter()
                .filter(|entry| {
                    entry.module == binding.module && entry.visibility == Visibility::Visible
                })
                .cloned()
                .collect::<Vec<_>>();
            if let Some(declaration) = visible.first() {
                self.check_sealed(declaration, None, span);
                return self.declared_name(&binding.item, declaration.owner);
            }
        }
        let Some(entries) = self.context.exports.get(name) else {
            return name.to_string();
        };
        if entries.iter().any(|entry| entry.owner == self.module) {
            return self.declared_name(name, self.module);
        }
        // Only modules the file opened contribute unqualified names.
        let open = self.views[self.module].open.clone();
        let mut candidates = entries
            .iter()
            .filter(|entry| open.contains(&entry.module))
            .cloned()
            .collect::<Vec<_>>();
        candidates.sort_by_key(|entry| entry.owner);
        candidates.dedup_by_key(|entry| entry.owner);
        if candidates.len() == 1 {
            let declaration = candidates[0].clone();
            self.check_sealed(&declaration, None, span);
            return self.declared_name(name, declaration.owner);
        }
        if candidates.len() > 1 {
            let names = candidates
                .iter()
                .map(|entry| format!("{}::{}", self.views[entry.owner].name, name))
                .collect::<Vec<_>>()
                .join(", ");
            self.diagnostics.push(
                Diagnostic::from_error(
                    format!("ambiguous name '{name}'; qualify it as one of {names}"),
                    span,
                )
                .with_label("name declared in several imported modules")
                .with_help("write module::item to choose a declaration"),
            );
            return self.declared_name(name, candidates[0].owner);
        }
        self.not_in_scope(name, span, entries);
        name.to_string()
    }

    fn ty(&mut self, ty: &mut Type) {
        match ty {
            Type::Named(name, span) => {
                let resolved = self.name(name, *span);
                *name = resolved;
            }
            Type::Never(_) => {}
            Type::Generic(name, args, span) => {
                // `ptr<T>` is a builtin type, not a user generic declaration.
                if name != "ptr" {
                    let resolved = self.name(name, *span);
                    *name = resolved;
                }
                for arg in args {
                    self.ty(arg);
                }
            }
            Type::Slice(element, _) => self.ty(element),
            Type::Array(array) => {
                self.ty(&mut array.element);
            }
            Type::Callback { params, result, .. } => {
                for param in params {
                    self.ty(param);
                }
                if let Some(result) = result {
                    self.ty(result);
                }
            }
        }
    }

    fn expr(&mut self, expr: &mut Expr) {
        match &mut expr.kind {
            ExprKind::Ident(name) => {
                let resolved = self.name(name, expr.span);
                *name = resolved;
            }
            ExprKind::Await(inner) => self.expr(inner),
            ExprKind::GenericType { name, type_args } => {
                for ty in type_args {
                    self.ty(ty);
                }
                let resolved = self.name(name, expr.span);
                *name = resolved;
            }
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                if let Some(element_type) = element_type {
                    self.ty(element_type);
                }
                for element in elements {
                    self.expr(element);
                }
            }
            ExprKind::InterfaceLiteral {
                name,
                type_args,
                fields,
            } => {
                let resolved = self.name(name, expr.span);
                *name = resolved;
                for arg in type_args {
                    self.ty(arg);
                }
                for field in fields {
                    self.expr(&mut field.value);
                }
            }
            ExprKind::Unary { operand, .. } => self.expr(operand),
            ExprKind::Binary { left, right, .. } => {
                self.expr(left);
                self.expr(right);
            }
            ExprKind::Cast { expr: inner, ty } => {
                self.expr(inner);
                self.ty(ty);
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                self.expr(callee);
                for arg in type_args {
                    self.ty(arg);
                }
                for arg in args {
                    self.expr(&mut arg.value);
                }
            }
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                self.expr(target);
                self.ty(element_type);
                self.expr(count);
            }
            ExprKind::Move(value) | ExprKind::Copy(value) | ExprKind::Comptime(value) => {
                self.expr(value)
            }
            ExprKind::Member { base, .. } => self.expr(base),
            ExprKind::Index { base, index } => {
                self.expr(base);
                self.expr(index);
            }
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => self.expr(value),
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.expr(element);
                    }
                }
            },
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::String(_) => {}
            ExprKind::Quote(block) => {
                for statement in &mut block.statements {
                    self.stmt(statement);
                }
            }
            ExprKind::Unquote(inner) => self.expr(inner),
        }
    }

    fn block(&mut self, block: &mut Block) {
        self.scopes.push(HashSet::new());
        for statement in &mut block.statements {
            self.stmt(statement);
        }
        self.scopes.pop();
    }

    fn stmt(&mut self, statement: &mut Stmt) {
        match &mut statement.kind {
            StmtKind::Let {
                name, ty, value, ..
            } => {
                if let Some(ty) = ty {
                    self.ty(ty);
                }
                if let Some(value) = value {
                    self.expr(value);
                }
                // Bind after the initializer, so `x <- x` still reads the outer x.
                let name = name.clone();
                if let Some(scope) = self.scopes.last_mut() {
                    scope.insert(name);
                }
            }
            StmtKind::Assign { target, value, .. } => {
                self.expr(target);
                self.expr(value);
            }
            StmtKind::Expr(expr) => self.expr(expr),
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                self.expr(condition);
                self.block(then_block);
                match else_branch {
                    Some(ElseBranch::Block(block)) => self.block(block),
                    Some(ElseBranch::If(inner)) => self.stmt(inner),
                    None => {}
                }
            }
            StmtKind::While { condition, body } => {
                self.expr(condition);
                self.block(body);
            }
            StmtKind::ForRange {
                variable,
                start,
                end,
                body,
            } => {
                self.expr(start);
                self.expr(end);
                self.scopes.push(HashSet::from([variable.clone()]));
                self.block(body);
                self.scopes.pop();
            }
            StmtKind::ForEach {
                index,
                variable,
                iterable,
                body,
                ..
            } => {
                self.expr(iterable);
                let mut scope = HashSet::from([variable.clone()]);
                if let Some(index) = index {
                    scope.insert(index.clone());
                }
                self.scopes.push(scope);
                self.block(body);
                self.scopes.pop();
            }
            StmtKind::Protect(block) => self.block(block),
            StmtKind::Region(block) => self.block(block),
            StmtKind::Unsafe(block) => self.block(block),
            StmtKind::Guard {
                name,
                ty,
                value,
                body,
            } => {
                if let Some(ty) = ty {
                    self.ty(ty);
                }
                // The release flow inherits the namespace written on the
                // constructor, so capture that spelling before resolution
                // rewrites `process::spawn` into the internal item name.
                let called = match &value.kind {
                    ExprKind::Call { callee, .. } => match &callee.kind {
                        ExprKind::Ident(name) => Some(name.clone()),
                        _ => None,
                    },
                    _ => None,
                };
                self.expr(value);
                let guarded = name.clone();
                // `guard` inserts a call to the convention-named release flow.
                // Resolve that implicit name too, so a sealed flow in another
                // module cannot be called through a guard. A qualified
                // constructor (`process::spawn_args`) synthesizes a qualified
                // release (`process::spawn_args_release`-style name), so the
                // implicit call obeys the same namespace as the explicit one.
                let release = if let Some(Type::Named(shape, span)) = ty.as_ref() {
                    Some((release_flow_name_for(shape), *span))
                } else if let ExprKind::InterfaceLiteral { name, .. } = &value.kind {
                    Some((release_flow_name_for(name), value.span))
                } else if let Some(callee) = called
                    && let ExprKind::Call { .. } = &value.kind
                {
                    let (qualifier, base) = match callee.rsplit_once("::") {
                        Some((qualifier, base)) => (Some(qualifier), base),
                        None => (None, callee.as_str()),
                    };
                    let base = base.to_string();
                    self.context.exports.get(&base).and_then(|entries| {
                        entries.iter().find_map(|entry| {
                            entry.return_type.as_ref().map(|shape| {
                                let release = release_flow_name_for(shape);
                                let name = match qualifier {
                                    Some(qualifier) => format!("{qualifier}::{release}"),
                                    None => release,
                                };
                                (name, value.span)
                            })
                        })
                    })
                } else {
                    None
                };
                if let Some((release, span)) = release {
                    self.name(&release, span);
                }
                self.scopes.push(HashSet::from([guarded]));
                self.block(body);
                self.scopes.pop();
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.expr(value);
                }
            }
            StmtKind::Continue | StmtKind::Break => {}
            StmtKind::Splice(expr) => self.expr(expr),
        }
    }

    fn item(&mut self, item: &mut Item) {
        let source_name = item.declared_name().unwrap_or("").to_string();
        match item {
            Item::Import(_) => {}
            Item::Interface(decl) => {
                for field in &mut decl.fields {
                    self.ty(&mut field.ty);
                    if let Some(default) = &mut field.default {
                        self.expr(default);
                    }
                }
                decl.name = self.declared_name(&source_name, self.module);
            }
            Item::Mark(decl) => {
                decl.name = self.declared_name(&source_name, self.module);
            }
            Item::Opaque(decl) => {
                decl.name = self.declared_name(&source_name, self.module);
            }
            Item::Choice(decl) => {
                for variant in &mut decl.variants {
                    if let Some(ty) = &mut variant.ty {
                        self.ty(ty);
                    }
                }
                decl.name = self.declared_name(&source_name, self.module);
            }
            Item::Global(decl) => {
                if let Some(ty) = &mut decl.ty {
                    self.ty(ty);
                }
                self.expr(&mut decl.value);
                decl.name = self.declared_name(&source_name, self.module);
            }
            Item::Function(decl) => {
                self.scopes.push(HashSet::new());
                for param in &mut decl.params {
                    self.ty(&mut param.ty);
                }
                if let Some(scope) = self.scopes.last_mut() {
                    for param in &decl.params {
                        scope.insert(param.name.clone());
                    }
                }
                if let Some(return_type) = &mut decl.return_type {
                    self.ty(return_type);
                }
                self.block(&mut decl.body);
                self.scopes.pop();
                decl.name = self.declared_name(&source_name, self.module);
            }
        }
    }
}

/// Rewrite every reference in `items` and return the resolution diagnostics.
/// `items` must all belong to the module at index `module`.
pub fn resolve_items(
    items: &mut [Item],
    module: usize,
    views: &[ModuleView],
    context: &ResolutionContext,
) -> Vec<Diagnostic> {
    let mut resolver = Resolver {
        module,
        views,
        context,
        diagnostics: Vec::new(),
        scopes: vec![HashSet::new()],
    };
    // Validated by the driver, which knows the module path and can name the
    // file it expected (see `resolve_and_flatten`).
    for item in items {
        resolver.item(item);
    }
    resolver.diagnostics
}

// ---------------------------------------------------------------------------
// Compiled module interfaces (`.lmi`)
// ---------------------------------------------------------------------------
//
// An `.lmi` file is the build system's persistent compiled interface for one
// module. It carries the parsed declaration AST plus the module fingerprints
// computed from the real resolver. The loader can therefore rebuild the
// program from interfaces instead of lexing and parsing unchanged source
// files. The envelope is versioned and self-checking; a stale, corrupted or
// ABI-incompatible file is rejected and the caller falls back to source.

use std::fmt;
use std::io;
use std::path::Path;

use serde::{Deserialize, Serialize};

/// Human-readable format tag stored in every `.lmi` file.
pub const LMI_FORMAT: &str = "loi-lmi";
/// Current on-disk interface schema version. Bump when the payload changes.
///
/// Version 2 adds `public_items`: the declarations visible to other modules.
/// Readers still accept version 1 and derive the public view from `items`.
pub const LMI_VERSION: u32 = 2;
/// Oldest payload version this compiler can still read.
pub const LMI_MIN_SUPPORTED_VERSION: u32 = 1;
/// Current compiler ABI compatibility version. Bump on layout/ABI changes.
pub const LMI_ABI_VERSION: u32 = 1;

/// One module interface this interface depends on.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct InterfaceDependency {
    pub path: String,
    pub interface_hash: String,
}

/// Parsed module snapshot and its fingerprint metadata.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ModuleInterface {
    pub format: String,
    pub version: u32,
    pub abi: String,
    /// Module name (usually the file stem).
    pub module: String,
    /// Hash of the exact source text this snapshot was parsed from.
    pub source_hash: String,
    /// Hash of the public declarations.
    pub interface_hash: String,
    /// Transitive public surface hash (this interface plus dependencies).
    pub surface_hash: String,
    /// Direct dependencies, sorted by path for determinism.
    pub dependencies: Vec<InterfaceDependency>,
    /// Public declaration names, sorted for determinism.
    pub public_names: Vec<String>,
    /// The interface another module may consume: public declarations only.
    ///
    /// Private implementations are deliberately absent. Public bodies are
    /// retained because generic/comptime declarations must be instantiated by
    /// their consumers; every private item stays in `items` for the owner's
    /// parse cache and code generation.
    #[serde(default)]
    pub public_items: Vec<Item>,
    /// Every top-level item in the module, including private declarations.
    /// Consumers only observe public ones; the implementation items let the
    /// parse cache reconstruct the same program without reading source text.
    pub items: Vec<Item>,
}

impl ModuleInterface {
    pub fn new(
        module: impl Into<String>,
        source_hash: impl Into<String>,
        interface_hash: impl Into<String>,
        surface_hash: impl Into<String>,
        dependencies: Vec<InterfaceDependency>,
        items: Vec<Item>,
    ) -> Self {
        let module = module.into();
        let mut dependencies = dependencies;
        dependencies.sort_by(|left, right| left.path.cmp(&right.path));
        let public_items = public_interface_items(&items);
        let mut public_names = public_declared_names(&public_items);
        public_names.sort();
        public_names.dedup();
        Self {
            format: LMI_FORMAT.to_string(),
            version: LMI_VERSION,
            abi: interface_abi(),
            module,
            source_hash: source_hash.into(),
            interface_hash: interface_hash.into(),
            surface_hash: surface_hash.into(),
            dependencies,
            public_names,
            public_items,
            items,
        }
    }
}

/// Why an `.lmi` file cannot be consumed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InterfaceError {
    /// The file could not be read or written.
    Io(String),
    /// Envelope or JSON payload is malformed.
    Corrupt(String),
    /// The file was produced by an incompatible schema version.
    Version { found: u32, expected: u32 },
    /// The file targets a different ABI (architecture, pointer width, ...).
    Abi { found: String, expected: String },
    /// The integrity checksum does not match the payload.
    Integrity,
    /// The file belongs to a different module name.
    ModuleMismatch { found: String, expected: String },
    /// The source text changed since this interface was emitted.
    SourceChanged,
}

impl fmt::Display for InterfaceError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(message) => write!(f, "interface I/O error: {message}"),
            Self::Corrupt(message) => write!(f, "corrupt interface: {message}"),
            Self::Version { found, expected } => write!(
                f,
                "interface version {found} is incompatible (compiler expects {expected})"
            ),
            Self::Abi { found, expected } => write!(
                f,
                "interface ABI '{found}' is incompatible (compiler expects '{expected}')"
            ),
            Self::Integrity => write!(f, "interface integrity check failed"),
            Self::ModuleMismatch { found, expected } => write!(
                f,
                "interface belongs to module '{found}', expected '{expected}'"
            ),
            Self::SourceChanged => write!(f, "source changed since interface was emitted"),
        }
    }
}

impl std::error::Error for InterfaceError {}

impl From<io::Error> for InterfaceError {
    fn from(error: io::Error) -> Self {
        Self::Io(error.to_string())
    }
}

impl From<serde_json::Error> for InterfaceError {
    fn from(error: serde_json::Error) -> Self {
        Self::Corrupt(error.to_string())
    }
}

/// The ABI identity that an interface must match to be usable.
pub fn interface_abi() -> String {
    format!(
        "v{LMI_ABI_VERSION}:{}-{}-{}-{}",
        std::env::consts::ARCH,
        std::env::consts::OS,
        std::mem::size_of::<usize>() * 8,
        if cfg!(target_endian = "little") {
            "le"
        } else {
            "be"
        }
    )
}

/// The declarations other modules may consume.
///
/// Private functions, globals and types are removed entirely, so their bodies
/// never leak into a consumer's interface. Public declarations keep their
/// bodies: generic and `comptime` flows are instantiated/evaluated by callers.
pub fn public_interface_items(items: &[Item]) -> Vec<Item> {
    items
        .iter()
        .filter(|item| item.visibility() == Visibility::Visible)
        .cloned()
        .collect()
}

/// Public declaration names in an item list. Imports declare no name.
pub fn public_declared_names(items: &[Item]) -> Vec<String> {
    items
        .iter()
        .filter(|item| item.visibility() == Visibility::Visible)
        .filter_map(|item| item.declared_name())
        .map(str::to_string)
        .collect()
}

fn lmi_hash(bytes: &[u8]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Encode an interface as its versioned, checksummed on-disk envelope.
pub fn encode_module_interface(interface: &ModuleInterface) -> Result<String, InterfaceError> {
    let payload = serde_json::to_string(interface)?;
    let integrity = lmi_hash(payload.as_bytes());
    Ok(format!(
        "{LMI_FORMAT}/{version}\n{integrity}\n{payload}",
        version = interface.version
    ))
}

/// Decode an interface envelope, validating version, ABI, and integrity.
///
/// Version 1 files are still accepted: their public view is derived from the
/// full item list. New files are written with [`LMI_VERSION`].
pub fn decode_module_interface(text: &str) -> Result<ModuleInterface, InterfaceError> {
    let (header, rest) = text
        .split_once('\n')
        .ok_or_else(|| InterfaceError::Corrupt("missing envelope header".to_string()))?;
    let (tag, header_version) = header.rsplit_once('/').ok_or_else(|| {
        InterfaceError::Corrupt(format!("unexpected interface header '{header}'"))
    })?;
    if tag != LMI_FORMAT {
        return Err(InterfaceError::Corrupt(format!(
            "unexpected interface header '{header}'"
        )));
    }
    let found_version = header_version
        .parse::<u32>()
        .map_err(|_| InterfaceError::Corrupt(format!("unexpected interface header '{header}'")))?;
    if !(LMI_MIN_SUPPORTED_VERSION..=LMI_VERSION).contains(&found_version) {
        return Err(InterfaceError::Version {
            found: found_version,
            expected: LMI_VERSION,
        });
    }
    let (integrity, payload) = rest
        .split_once('\n')
        .ok_or_else(|| InterfaceError::Corrupt("missing integrity line".to_string()))?;
    if integrity != lmi_hash(payload.as_bytes()) {
        return Err(InterfaceError::Integrity);
    }
    let mut interface: ModuleInterface = serde_json::from_str(payload)?;
    if interface.format != LMI_FORMAT {
        return Err(InterfaceError::Corrupt(format!(
            "unexpected payload format '{}'",
            interface.format
        )));
    }
    if interface.version != found_version {
        return Err(InterfaceError::Corrupt(format!(
            "envelope version {found_version} disagrees with payload version {}",
            interface.version
        )));
    }
    // Version 1 had no public view; derive it from the full snapshot. Also
    // heal a version 2 payload whose public view is absent or empty.
    if interface.version < 2 || interface.public_items.is_empty() {
        interface.public_items = public_interface_items(&interface.items);
    }
    let mut public_names = public_declared_names(&interface.public_items);
    public_names.sort();
    public_names.dedup();
    interface.public_names = public_names;
    let expected_abi = interface_abi();
    if interface.abi != expected_abi {
        return Err(InterfaceError::Abi {
            found: interface.abi,
            expected: expected_abi,
        });
    }
    Ok(interface)
}

/// Write an interface atomically (temporary file plus rename).
pub fn write_module_interface(
    path: &Path,
    interface: &ModuleInterface,
) -> Result<(), InterfaceError> {
    let encoded = encode_module_interface(interface)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)?;
    }
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(format!(".tmp.{}", std::process::id()));
    let temporary = std::path::PathBuf::from(temporary);
    std::fs::write(&temporary, encoded)?;
    if let Err(error) = std::fs::rename(&temporary, path) {
        let _ = std::fs::remove_file(&temporary);
        return Err(error.into());
    }
    Ok(())
}

/// Read and validate an interface from disk.
pub fn read_module_interface(path: &Path) -> Result<ModuleInterface, InterfaceError> {
    let text = std::fs::read_to_string(path)?;
    decode_module_interface(&text)
}

/// Read an interface only when it still describes `source_hash` of `module`.
///
/// This is the cache-facing entry point: a source edit, rename, incompatible
/// schema or corrupt file is a miss, never a hard error.
pub fn read_cached_module_interface(
    path: &Path,
    module: &str,
    source_hash: &str,
) -> Result<ModuleInterface, InterfaceError> {
    let interface = read_module_interface(path)?;
    if interface.module != module {
        return Err(InterfaceError::ModuleMismatch {
            found: interface.module,
            expected: module.to_string(),
        });
    }
    if interface.source_hash != source_hash {
        return Err(InterfaceError::SourceChanged);
    }
    Ok(interface)
}

/// Hash source text exactly as the build cache does (FNV-1a, hex).
pub fn hash_interface_source(text: &str) -> String {
    lmi_hash(text.as_bytes())
}
