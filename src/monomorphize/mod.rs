//! Monomorphization of generic shapes and flows.
//!
//! Generic declarations (`shape Vec<T>`, `flow push<T>`) are templates. This
//! pass removes them from the program and replaces every explicit
//! instantiation with a concrete declaration whose name is derived from the
//! template and its type arguments, for example `Vec<i32>` becomes
//! `Vec__i32`. The type checker and the backends therefore never see a type
//! parameter: `ast::Type::Generic` only exists between parsing and this pass.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::types::{self, CallbackSig, ComparisonCaps, ComparisonEnv, Ty};

mod error;
pub use error::MonoError;

/// Maximum nesting of generic instantiations. A template such as
/// `flow f<T> { => f<Vec<T>>(...) }` would otherwise generate types forever.
const MAX_INSTANTIATION_DEPTH: usize = 64;

/// Instantiate every generic declaration used by `program`.
///
/// The returned program contains no `ast::Type::Generic`, no type parameters
/// and no generic templates.
pub fn monomorphize(program: &Program) -> (Program, Vec<MonoError>) {
    let (program, errors, _, _) = run(program, false);
    (program, errors)
}

/// Like [`monomorphize`], but also reports which template declared each
/// generated instance. Multi-object builds use the map to give the generated
/// declarations to the translation unit that owns the template.
pub fn monomorphize_with_instances(
    program: &Program,
) -> (Program, Vec<MonoError>, HashMap<String, String>) {
    let (program, errors, _, instances) = run(program, false);
    (program, errors, instances)
}

/// Like [`monomorphize`], but also instantiates templates that the program
/// never uses so the checker can validate their bodies.
///
/// An unused template is validated once with `i32` substituted for every
/// parameter. `i32` satisfies all three constraints (`Clone`, `Copy`, `Eq`), so
/// this remains a smoke test for name, type and ownership errors rather than a
/// proof that the body works for every type. Real uses are still checked with
/// their actual type arguments, and declared bounds are validated here too.
/// The extra declarations are only used by the checker; code generation calls
/// [`monomorphize`] and never sees them.
pub fn monomorphize_for_check(
    program: &Program,
) -> (Program, Vec<MonoError>, HashMap<String, String>) {
    let (program, errors, requested, _) = run(program, true);
    (program, errors, requested)
}

fn run(
    program: &Program,
    validate_unused_templates: bool,
) -> (
    Program,
    Vec<MonoError>,
    HashMap<String, String>,
    HashMap<String, String>,
) {
    let mut pass = Monomorphizer {
        interfaces: HashMap::new(),
        functions: HashMap::new(),
        choice_templates: HashMap::new(),
        named_interfaces: HashSet::new(),
        named_functions: HashSet::new(),
        marks: HashSet::new(),
        choices: HashSet::new(),
        opaques: HashSet::new(),
        shape_fields: HashMap::new(),
        choice_payloads: HashMap::new(),
        requested: HashMap::new(),
        instance_bases: HashMap::new(),
        instantiated: HashSet::new(),
        queue: Vec::new(),
        generated: Vec::new(),
        errors: Vec::new(),
        current_depth: 0,
        depth_error_reported: false,
    };

    for item in &program.items {
        match item {
            Item::Interface(decl) if !decl.type_params.is_empty() => {
                pass.interfaces.insert(decl.name.clone(), decl);
            }
            Item::Function(decl) if !decl.type_params.is_empty() => {
                pass.functions.insert(decl.name.clone(), decl);
            }
            Item::Choice(decl) if !decl.type_params.is_empty() => {
                pass.choice_templates.insert(decl.name.clone(), decl);
            }
            Item::Interface(decl) => {
                pass.named_interfaces.insert(decl.name.clone());
                pass.shape_fields.insert(
                    decl.name.clone(),
                    decl.fields.iter().map(|field| field.ty.clone()).collect(),
                );
            }
            Item::Function(decl) => {
                pass.named_functions.insert(decl.name.clone());
            }
            Item::Mark(decl) => {
                pass.marks.insert(decl.name.clone());
            }
            Item::Choice(decl) => {
                pass.choices.insert(decl.name.clone());
                // Unit variants carry no payload, so they contribute nothing
                // to the structural comparison rule.
                pass.choice_payloads.insert(
                    decl.name.clone(),
                    decl.variants
                        .iter()
                        .filter_map(|variant| variant.ty.clone())
                        .collect(),
                );
            }
            Item::Opaque(decl) => {
                pass.opaques.insert(decl.name.clone());
            }
            _ => {}
        }
    }

    let mut items = Vec::new();
    let empty = HashMap::new();
    for item in &program.items {
        match item {
            Item::Interface(decl) if !decl.type_params.is_empty() => {}
            Item::Function(decl) if !decl.type_params.is_empty() => {}
            Item::Choice(decl) if !decl.type_params.is_empty() => {}
            Item::Interface(decl) => {
                let mut decl = decl.clone();
                pass.rewrite_interface(&mut decl, &empty);
                items.push(Item::Interface(decl));
            }
            Item::Function(decl) => {
                let mut decl = decl.clone();
                pass.rewrite_function(&mut decl, &empty);
                items.push(Item::Function(decl));
            }
            Item::Global(decl) => {
                let mut decl = decl.clone();
                if let Some(ty) = &mut decl.ty {
                    *ty = pass.rewrite_type(ty, &empty);
                }
                pass.rewrite_expr(&mut decl.value, &empty);
                items.push(Item::Global(decl));
            }
            Item::Mark(decl) => items.push(Item::Mark(decl.clone())),
            Item::Choice(decl) => {
                let mut decl = decl.clone();
                pass.rewrite_choice(&mut decl, &empty);
                // Keep the monomorphizer's payload table in sync with any
                // generic payload type (for example `Vec<i32>`) expanded here.
                pass.choice_payloads.insert(
                    decl.name.clone(),
                    decl.variants
                        .iter()
                        .filter_map(|variant| variant.ty.clone())
                        .collect(),
                );
                items.push(Item::Choice(decl));
            }
            Item::Opaque(decl) => items.push(Item::Opaque(decl.clone())),
            Item::Import(decl) => items.push(Item::Import(decl.clone())),
        }
    }

    pass.drain_queue();

    if validate_unused_templates {
        pass.request_unused_templates();
        pass.drain_queue();
    }

    items.append(&mut pass.generated);
    (
        Program { items },
        pass.errors,
        pass.requested,
        pass.instance_bases,
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RequestKind {
    Interface,
    Function,
    Choice,
}

#[derive(Debug, Clone)]
struct Request {
    kind: RequestKind,
    base: String,
    args: Vec<Type>,
    name: String,
    span: Span,
    depth: usize,
}

struct Monomorphizer<'a> {
    interfaces: HashMap<String, &'a InterfaceDecl>,
    functions: HashMap<String, &'a FunctionDecl>,
    /// Generic `choice` templates (`choice Option<T>`), removed from the
    /// concrete program and instantiated on demand like shapes and flows.
    choice_templates: HashMap<String, &'a ChoiceDecl>,
    named_interfaces: HashSet<String>,
    named_functions: HashSet<String>,
    /// Named types classified for the coarse bound check. Shapes and choices
    /// are composite by construction and need no set entry.
    marks: HashSet<String>,
    choices: HashSet<String>,
    opaques: HashSet<String>,
    /// Rewritten field/payload types for shapes and choices, used by the
    /// shared structural comparison rule when validating bounds.
    shape_fields: HashMap<String, Vec<Type>>,
    choice_payloads: HashMap<String, Vec<Type>>,
    /// Concrete name -> readable instantiation, used to detect mangling
    /// collisions as well as collisions with user declarations.
    requested: HashMap<String, String>,
    /// Concrete name -> declaring template, used by multi-object builds.
    instance_bases: HashMap<String, String>,
    instantiated: HashSet<(RequestKind, String)>,
    queue: Vec<Request>,
    generated: Vec<Item>,
    errors: Vec<MonoError>,
    /// Depth of the request currently being rewritten. Requests created while
    /// rewriting it are one level deeper.
    current_depth: usize,
    depth_error_reported: bool,
}

impl ComparisonEnv for Monomorphizer<'_> {
    fn shape_fields(&self, name: &str) -> Option<Vec<Ty>> {
        self.shape_fields
            .get(name)
            .map(|fields| fields.iter().map(|field| self.mono_ty(field)).collect())
    }

    fn choice_payloads(&self, name: &str) -> Option<Vec<Ty>> {
        self.choice_payloads
            .get(name)
            .map(|variants| variants.iter().map(|ty| self.mono_ty(ty)).collect())
    }
}

impl<'a> Monomorphizer<'a> {
    fn rewrite_interface(&mut self, decl: &mut InterfaceDecl, mapping: &HashMap<String, Type>) {
        decl.type_params.clear();
        for field in &mut decl.fields {
            field.ty = self.rewrite_type(&field.ty, mapping);
            if let Some(default) = &mut field.default {
                self.rewrite_expr(default, mapping);
            }
        }
    }

    fn rewrite_function(&mut self, decl: &mut FunctionDecl, mapping: &HashMap<String, Type>) {
        decl.type_params.clear();
        for param in &mut decl.params {
            param.ty = self.rewrite_type(&param.ty, mapping);
        }
        if let Some(return_type) = &mut decl.return_type {
            *return_type = self.rewrite_type(return_type, mapping);
        }
        self.rewrite_block(&mut decl.body, mapping);
    }

    /// Rewrite a choice declaration: substitute type parameters in payload
    /// types and instantiate any generic payload types. Unit variants have no
    /// payload to rewrite.
    fn rewrite_choice(&mut self, decl: &mut ChoiceDecl, mapping: &HashMap<String, Type>) {
        decl.type_params.clear();
        for variant in &mut decl.variants {
            if let Some(ty) = &mut variant.ty {
                *ty = self.rewrite_type(ty, mapping);
            }
        }
    }

    fn rewrite_block(&mut self, block: &mut Block, mapping: &HashMap<String, Type>) {
        for statement in &mut block.statements {
            self.rewrite_statement(statement, mapping);
        }
    }

    fn rewrite_statement(&mut self, statement: &mut Stmt, mapping: &HashMap<String, Type>) {
        match &mut statement.kind {
            StmtKind::Let { ty, value, .. } => {
                if let Some(ty) = ty {
                    *ty = self.rewrite_type(ty, mapping);
                }
                if let Some(value) = value {
                    self.rewrite_expr(value, mapping);
                }
            }
            StmtKind::Assign { target, value, .. } => {
                self.rewrite_expr(target, mapping);
                self.rewrite_expr(value, mapping);
            }
            StmtKind::Expr(expr) => self.rewrite_expr(expr, mapping),
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                self.rewrite_expr(condition, mapping);
                self.rewrite_block(then_block, mapping);
                match else_branch {
                    Some(ElseBranch::Block(block)) => self.rewrite_block(block, mapping),
                    Some(ElseBranch::If(inner)) => self.rewrite_statement(inner, mapping),
                    None => {}
                }
            }
            StmtKind::While { condition, body } => {
                self.rewrite_expr(condition, mapping);
                self.rewrite_block(body, mapping);
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                self.rewrite_expr(start, mapping);
                self.rewrite_expr(end, mapping);
                self.rewrite_block(body, mapping);
            }
            StmtKind::ForEach { iterable, body, .. } => {
                self.rewrite_expr(iterable, mapping);
                self.rewrite_block(body, mapping);
            }
            StmtKind::Protect(block) => self.rewrite_block(block, mapping),
            StmtKind::Region(block) => self.rewrite_block(block, mapping),
            StmtKind::Unsafe(block) => self.rewrite_block(block, mapping),
            StmtKind::Guard {
                ty, value, body, ..
            } => {
                if let Some(ty) = ty {
                    *ty = self.rewrite_type(ty, mapping);
                }
                self.rewrite_expr(value, mapping);
                self.rewrite_block(body, mapping);
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.rewrite_expr(value, mapping);
                }
            }
            StmtKind::Continue | StmtKind::Break => {}
            StmtKind::Splice(expr) => self.rewrite_expr(expr, mapping),
        }
    }

    fn rewrite_expr(&mut self, expr: &mut Expr, mapping: &HashMap<String, Type>) {
        let span = expr.span;
        // `Option<i32>.Some` parses as a `Member` whose base is a `GenericType`.
        // Resolve that base to the concrete choice name before the checker runs,
        // so `is`, constructors and payload reads all see `Option__i32`.
        if let ExprKind::GenericType { name, type_args } = &expr.kind {
            let name = name.clone();
            let args = type_args
                .iter()
                .map(|ty| self.rewrite_type(ty, mapping))
                .collect::<Vec<_>>();
            if self.choice_templates.contains_key(&name) {
                let instantiated = self.request(RequestKind::Choice, &name, args, span);
                expr.kind = ExprKind::Ident(instantiated);
            } else if self.choices.contains(&name) {
                self.errors.push(MonoError::new(
                    span,
                    format!("choice '{name}' is not generic and takes no type arguments"),
                ));
                expr.kind = ExprKind::Ident(name);
            } else {
                self.errors.push(MonoError::new(
                    span,
                    format!("unknown generic choice '{name}'"),
                ));
                expr.kind = ExprKind::Ident(name);
            }
            return;
        }
        match &mut expr.kind {
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::String(_)
            | ExprKind::Ident(_) => {}
            ExprKind::Await(inner) => self.rewrite_expr(inner, mapping),
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                if let Some(element_type) = element_type {
                    *element_type = self.rewrite_type(element_type, mapping);
                }
                for element in elements {
                    self.rewrite_expr(element, mapping);
                }
            }
            ExprKind::InterfaceLiteral {
                name,
                type_args,
                fields,
            } => {
                if type_args.is_empty() {
                    if self.interfaces.contains_key(name) {
                        self.errors.push(MonoError::new(
                            span,
                            format!(
                                "generic shape '{name}' requires explicit type arguments, e.g. {name}<i32>[...]"
                            ),
                        ));
                    }
                } else {
                    let args = type_args
                        .iter()
                        .map(|ty| self.rewrite_type(ty, mapping))
                        .collect::<Vec<_>>();
                    let instantiated = self.request(RequestKind::Interface, name, args, span);
                    *name = instantiated;
                    type_args.clear();
                }
                for field in fields {
                    self.rewrite_expr(&mut field.value, mapping);
                }
            }
            ExprKind::Unary { operand, .. } => self.rewrite_expr(operand, mapping),
            ExprKind::Binary { left, right, .. } => {
                self.rewrite_expr(left, mapping);
                self.rewrite_expr(right, mapping);
            }
            ExprKind::Cast { expr, ty } => {
                self.rewrite_expr(expr, mapping);
                *ty = self.rewrite_type(ty, mapping);
            }
            ExprKind::Call {
                callee,
                type_args,
                args,
            } => {
                self.rewrite_expr(callee, mapping);
                if type_args.is_empty() {
                    if let ExprKind::Ident(name) = &callee.kind
                        && self.functions.contains_key(name)
                    {
                        self.errors.push(MonoError::new(
                            span,
                            format!(
                                "generic flow '{name}' requires explicit type arguments, e.g. {name}<i32>(...)"
                            ),
                        ));
                    }
                } else {
                    let args_ty = type_args
                        .iter()
                        .map(|ty| self.rewrite_type(ty, mapping))
                        .collect::<Vec<_>>();
                    // `ptr_null<T>()` and `zeroed<T>()` are builtin intrinsics:
                    // keep their type arguments for the checker and backends
                    // instead of resolving them as user generic flows.
                    let keeps_type_args = matches!(
                        &callee.kind,
                        ExprKind::Ident(name) if name == "ptr_null" || name == "zeroed"
                    );
                    if keeps_type_args {
                        *type_args = args_ty;
                    } else {
                        match &callee.kind {
                            ExprKind::Ident(name) if self.functions.contains_key(name) => {
                                let name = name.clone();
                                let instantiated =
                                    self.request(RequestKind::Function, &name, args_ty, span);
                                if let ExprKind::Ident(target) = &mut callee.as_mut().kind {
                                    *target = instantiated;
                                }
                            }
                            ExprKind::Ident(name) => {
                                self.errors.push(MonoError::new(
                                    span,
                                    format!("flow '{name}' does not take type arguments"),
                                ));
                            }
                            _ => self.errors.push(MonoError::new(
                                span,
                                "only named flows can take type arguments",
                            )),
                        }
                        type_args.clear();
                    }
                }
                for arg in args {
                    self.rewrite_expr(&mut arg.value, mapping);
                }
            }
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                self.rewrite_expr(target, mapping);
                *element_type = self.rewrite_type(element_type, mapping);
                self.rewrite_expr(count, mapping);
            }
            ExprKind::Move(value) | ExprKind::Copy(value) | ExprKind::Comptime(value) => {
                self.rewrite_expr(value, mapping)
            }
            ExprKind::Member { base, .. } => self.rewrite_expr(base, mapping),
            ExprKind::GenericType { .. } => {}
            ExprKind::Index { base, index } => {
                self.rewrite_expr(base, mapping);
                self.rewrite_expr(index, mapping);
            }
            ExprKind::Quote(block) => {
                for statement in &mut block.statements {
                    self.rewrite_statement(statement, mapping);
                }
            }
            ExprKind::Unquote(inner) => self.rewrite_expr(inner, mapping),
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => self.rewrite_expr(value, mapping),
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.rewrite_expr(element, mapping);
                    }
                }
            },
        }
    }

    fn rewrite_type(&mut self, ty: &Type, mapping: &HashMap<String, Type>) -> Type {
        let span = ty.span();
        match ty {
            Type::Named(name, _) => match mapping.get(name) {
                Some(ty) => ty.clone(),
                None => Type::Named(name.clone(), span),
            },
            Type::Slice(element, _) => {
                Type::Slice(Box::new(self.rewrite_type(element, mapping)), span)
            }
            Type::Array(array) => Type::Array(ArrayType {
                element: Box::new(self.rewrite_type(&array.element, mapping)),
                size: array.size.clone(),
                span: array.span,
            }),
            Type::Never(span) => Type::Never(*span),
            Type::Generic(name, args, _) => {
                let args = args
                    .iter()
                    .map(|arg| self.rewrite_type(arg, mapping))
                    .collect::<Vec<_>>();
                if name == "ptr" {
                    // Raw pointers are builtin, not monomorphized generic shapes.
                    Type::Generic(name.clone(), args, span)
                } else if self.interfaces.contains_key(name) {
                    Type::Named(self.request(RequestKind::Interface, name, args, span), span)
                } else if self.choice_templates.contains_key(name) {
                    // Generic choices share the instantiation machinery with
                    // shapes: the concrete name (`Option__i32`) is what the
                    // checker and backends see.
                    Type::Named(self.request(RequestKind::Choice, name, args, span), span)
                } else {
                    self.errors.push(MonoError::new(
                        span,
                        format!("unknown generic type '{name}'"),
                    ));
                    Type::Named(name.clone(), span)
                }
            }
            Type::Callback {
                params,
                result,
                span,
            } => Type::Callback {
                params: params
                    .iter()
                    .map(|param| self.rewrite_type(param, mapping))
                    .collect(),
                result: result
                    .as_ref()
                    .map(|ty| Box::new(self.rewrite_type(ty, mapping))),
                span: *span,
            },
        }
    }

    fn request(&mut self, kind: RequestKind, base: &str, args: Vec<Type>, span: Span) -> String {
        let name = instantiation_name(base, &args);
        let display = instantiation_display(base, &args);

        let declared = match kind {
            RequestKind::Interface => self.named_interfaces.contains(&name),
            RequestKind::Function => self.named_functions.contains(&name),
            // Choices share the type namespace with shapes; reject either
            // collision so the generated C names cannot clash.
            RequestKind::Choice => {
                self.choices.contains(&name) || self.named_interfaces.contains(&name)
            }
        };
        if declared {
            let noun = match kind {
                RequestKind::Interface => "shape",
                RequestKind::Function => "flow",
                RequestKind::Choice => "choice",
            };
            self.errors.push(MonoError::new(
                span,
                format!(
                    "generated name '{name}' for {noun} '{display}' collides with an existing declaration named '{name}'; rename the declaration or change the type argument"
                ),
            ));
        }
        if let Some(existing) = self.requested.get(&name) {
            if existing != &display {
                self.errors.push(MonoError::new(
                    span,
                    format!(
                        "generated name '{name}' is ambiguous: it names both '{existing}' and '{display}'; rename one of the types involved"
                    ),
                ));
            }
            return name;
        }
        self.requested.insert(name.clone(), display);
        self.instance_bases.insert(name.clone(), base.to_string());

        let depth = self.current_depth + 1;
        if depth > MAX_INSTANTIATION_DEPTH {
            if !self.depth_error_reported {
                self.depth_error_reported = true;
                self.errors.push(MonoError::new(
                    span,
                    format!(
                        "generic instantiation exceeds the depth limit of {MAX_INSTANTIATION_DEPTH}; recursive instantiations such as 'f<T>' calling 'f<Vec<T>>' are not allowed"
                    ),
                ));
            }
            return name;
        }

        self.queue.push(Request {
            kind,
            base: base.to_string(),
            args,
            name: name.clone(),
            span,
            depth,
        });
        name
    }

    fn drain_queue(&mut self) {
        while let Some(request) = self.queue.pop() {
            self.current_depth = request.depth;
            self.build(request);
        }
        self.current_depth = 0;
    }

    /// Instantiate every still-unused template with `i32` for each type
    /// parameter, so the checker validates its body.
    fn request_unused_templates(&mut self) {
        let mut interfaces = self
            .interfaces
            .iter()
            .map(|(name, decl)| (name.clone(), decl.type_params.len(), decl.span))
            .collect::<Vec<_>>();
        let mut functions = self
            .functions
            .iter()
            .map(|(name, decl)| (name.clone(), decl.type_params.len(), decl.span))
            .collect::<Vec<_>>();
        let mut choices = self
            .choice_templates
            .iter()
            .map(|(name, decl)| (name.clone(), decl.type_params.len(), decl.span))
            .collect::<Vec<_>>();
        interfaces.sort_by(|left, right| left.0.cmp(&right.0));
        functions.sort_by(|left, right| left.0.cmp(&right.0));
        choices.sort_by(|left, right| left.0.cmp(&right.0));

        for (name, arity, span) in interfaces {
            if self
                .instantiated
                .contains(&(RequestKind::Interface, name.clone()))
            {
                continue;
            }
            let args = vec![Type::named("i32"); arity];
            self.request(RequestKind::Interface, &name, args, span);
        }
        for (name, arity, span) in functions {
            if self
                .instantiated
                .contains(&(RequestKind::Function, name.clone()))
            {
                continue;
            }
            let args = vec![Type::named("i32"); arity];
            self.request(RequestKind::Function, &name, args, span);
        }
        for (name, arity, span) in choices {
            if self
                .instantiated
                .contains(&(RequestKind::Choice, name.clone()))
            {
                continue;
            }
            let args = vec![Type::named("i32"); arity];
            self.request(RequestKind::Choice, &name, args, span);
        }
    }

    fn build(&mut self, request: Request) {
        self.instantiated
            .insert((request.kind, request.base.clone()));
        let mut mapping = HashMap::new();
        match request.kind {
            RequestKind::Interface => {
                let Some(template) = self.interfaces.get(&request.base).copied() else {
                    return;
                };
                if template.type_params.len() != request.args.len() {
                    self.errors.push(MonoError::new(
                        request.span,
                        format!(
                            "shape '{}' expects {} type argument(s), found {}",
                            request.base,
                            template.type_params.len(),
                            request.args.len()
                        ),
                    ));
                    return;
                }
                let bound_errors = self.check_bounds(
                    &template.type_params,
                    &request.args,
                    "shape",
                    &request.base,
                    request.span,
                );
                self.errors.extend(bound_errors);
                for (param, arg) in template.type_params.iter().zip(request.args.iter()) {
                    mapping.insert(param.name.clone(), arg.clone());
                }
                let mut decl = template.clone();
                decl.name = request.name;
                decl.type_params.clear();
                self.rewrite_interface(&mut decl, &mapping);
                self.shape_fields.insert(
                    decl.name.clone(),
                    decl.fields.iter().map(|field| field.ty.clone()).collect(),
                );
                self.generated.push(Item::Interface(decl));
            }
            RequestKind::Choice => {
                let Some(template) = self.choice_templates.get(&request.base).copied() else {
                    return;
                };
                if template.type_params.len() != request.args.len() {
                    self.errors.push(MonoError::new(
                        request.span,
                        format!(
                            "choice '{}' expects {} type argument(s), found {}",
                            request.base,
                            template.type_params.len(),
                            request.args.len()
                        ),
                    ));
                    return;
                }
                let bound_errors = self.check_bounds(
                    &template.type_params,
                    &request.args,
                    "choice",
                    &request.base,
                    request.span,
                );
                self.errors.extend(bound_errors);
                for (param, arg) in template.type_params.iter().zip(request.args.iter()) {
                    mapping.insert(param.name.clone(), arg.clone());
                }
                let mut decl = template.clone();
                decl.name = request.name;
                decl.type_params.clear();
                self.rewrite_choice(&mut decl, &mapping);
                self.choice_payloads.insert(
                    decl.name.clone(),
                    decl.variants
                        .iter()
                        .filter_map(|variant| variant.ty.clone())
                        .collect(),
                );
                self.generated.push(Item::Choice(decl));
            }
            RequestKind::Function => {
                let Some(template) = self.functions.get(&request.base).copied() else {
                    return;
                };
                if template.type_params.len() != request.args.len() {
                    self.errors.push(MonoError::new(
                        request.span,
                        format!(
                            "flow '{}' expects {} type argument(s), found {}",
                            request.base,
                            template.type_params.len(),
                            request.args.len()
                        ),
                    ));
                    return;
                }
                let bound_errors = self.check_bounds(
                    &template.type_params,
                    &request.args,
                    "flow",
                    &request.base,
                    request.span,
                );
                self.errors.extend(bound_errors);
                for (param, arg) in template.type_params.iter().zip(request.args.iter()) {
                    mapping.insert(param.name.clone(), arg.clone());
                }
                let mut decl = template.clone();
                decl.name = request.name;
                decl.type_params.clear();
                self.rewrite_function(&mut decl, &mapping);
                self.generated.push(Item::Function(decl));
            }
        }
    }

    /// Human-readable type spelling for bound diagnostics. Instantiated
    /// arguments reach this pass already mangled (`Vec__i32`), but users wrote
    /// `Vec<i32>`; `requested` records the mapping. Collision diagnostics keep
    /// the mangled name on purpose, so only bound messages use this helper.
    fn type_display_source(&self, ty: &Type) -> String {
        match ty {
            Type::Named(name, _) => self
                .requested
                .get(name)
                .cloned()
                .unwrap_or_else(|| name.clone()),
            Type::Never(_) => "!".to_string(),
            Type::Array(array) => format!(
                "[{}; {}]",
                self.type_display_source(&array.element),
                Self::expr_to_string(&array.size)
            ),
            Type::Slice(element, _) => format!("[{}]", self.type_display_source(element)),
            Type::Generic(name, args, _) => {
                let base = self
                    .requested
                    .get(name)
                    .cloned()
                    .unwrap_or_else(|| name.clone());
                let rendered = args
                    .iter()
                    .map(|arg| self.type_display_source(arg))
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{base}<{rendered}>")
            }
            Type::Callback { params, result, .. } => {
                let rendered = params
                    .iter()
                    .map(|param| self.type_display_source(param))
                    .collect::<Vec<_>>()
                    .join(", ");
                let result = result
                    .as_ref()
                    .map(|ty| self.type_display_source(ty))
                    .unwrap_or_else(|| "void".to_string());
                format!("callback({rendered}) => {result}")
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
                    Self::expr_to_string(left),
                    op,
                    Self::expr_to_string(right)
                )
            }
            ExprKind::Unary { op, operand } => {
                format!("{:?}{}", op, Self::expr_to_string(operand))
            }
            _ => format!("<expr:{}>", expr.span.line),
        }
    }

    /// Evaluate a constant integer expression. Returns None if not a constant.
    fn const_int(expr: &Expr) -> Option<i128> {
        match &expr.kind {
            ExprKind::Int(text) => parse_integer_literal(text),
            ExprKind::Unary {
                op: UnaryOp::Neg,
                operand,
            } => Some(Self::const_int(operand)?.saturating_neg()),
            ExprKind::Binary { op, left, right } => {
                let left = Self::const_int(left)?;
                let right = Self::const_int(right)?;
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

    /// Validate declared constraints once the concrete type arguments are
    /// known. The request span is the call site or type use that triggered the
    /// instantiation, so the diagnostic points at code the user wrote rather
    /// than at a generated declaration.
    fn check_bounds(
        &self,
        params: &[TypeParam],
        args: &[Type],
        noun: &str,
        base: &str,
        span: Span,
    ) -> Vec<MonoError> {
        let mut errors = Vec::new();
        for (param, arg) in params.iter().zip(args.iter()) {
            let missing = param
                .bounds
                .iter()
                .copied()
                .filter(|bound| !self.bound_satisfied(*bound, arg))
                .collect::<Vec<_>>();
            if missing.is_empty() {
                continue;
            }
            let names = missing
                .iter()
                .map(|bound| format!("'{bound}'"))
                .collect::<Vec<_>>()
                .join(" and ");
            let hint = if missing.contains(&TypeBound::Eq) {
                "Eq requires a number, bool, mark, cstr, opaque handle, shape, choice or a slice of Eq elements"
            } else if missing.contains(&TypeBound::Ord) {
                "Ord requires a number, bool, mark, cstr, shape, choice or a slice of Ord elements"
            } else if missing.contains(&TypeBound::Copy) {
                "Copy requires a numeric type, bool, a mark, an opaque handle or cstr"
            } else {
                "every Loi type is Clone, so this bound is always satisfied"
            };
            errors.push(MonoError::new(
                span,
                format!(
                    "type '{}' does not satisfy the {names} bound on type parameter '{}' of {noun} '{base}'; {hint}",
                    self.type_display_source(arg),
                    param.name
                ),
            ));
        }
        errors
    }

    fn bound_satisfied(&self, bound: TypeBound, ty: &Type) -> bool {
        match bound {
            TypeBound::Clone => true,
            TypeBound::Copy => self.is_copy_type(ty),
            TypeBound::Eq => self.coarse_caps(ty).eq,
            TypeBound::Ord => self.coarse_caps(ty).ord,
        }
    }

    /// Interpret a syntactic type with the declarations known to this pass.
    /// Instantiated generics already carry a mangled name, which maps back to
    /// the shape fields recorded when that instance was generated.
    fn mono_ty(&self, ty: &Type) -> Ty {
        match ty {
            Type::Named(name, _) => {
                if let Some(scalar) = Ty::from_name(name) {
                    scalar
                } else {
                    match name.as_str() {
                        "cstr" => Ty::CStr,
                        "callback" => Ty::Callback(CallbackSig::fixed()),
                        _ if self.marks.contains(name) => Ty::Mark(name.clone()),
                        _ if self.choices.contains(name)
                            || self.choice_payloads.contains_key(name) =>
                        {
                            Ty::Choice(name.clone())
                        }
                        _ if self.opaques.contains(name) => Ty::Opaque(name.clone()),
                        _ => Ty::Named(name.clone()),
                    }
                }
            }
            Type::Never(_) => Ty::Never,
            Type::Array(array) => Ty::Array(Box::new(self.mono_ty(&array.element)), {
                Self::const_int(&*array.size).unwrap_or(0) as u64
            }),
            Type::Slice(element, _) => Ty::Slice(Box::new(self.mono_ty(element))),
            Type::Callback { params, result, .. } => Ty::Callback(CallbackSig {
                params: params.iter().map(|param| self.mono_ty(param)).collect(),
                result: Box::new(
                    result
                        .as_ref()
                        .map(|ty| self.mono_ty(ty))
                        .unwrap_or(Ty::Void),
                ),
            }),
            Type::Generic(name, args, _) if name == "ptr" => Ty::Ptr(Box::new(
                args.first()
                    .map(|arg| self.mono_ty(arg))
                    .unwrap_or(Ty::Error),
            )),
            Type::Generic(name, args, _) => Ty::Named(instantiation_name(name, args)),
        }
    }

    /// Validate `Eq`/`Ord` with the same structural rule the checker and the
    /// backend use, so a bound never disagrees with the comparison it enables.
    fn coarse_caps(&self, ty: &Type) -> ComparisonCaps {
        types::comparison_caps(&self.mono_ty(ty), self)
    }

    /// Mirror the checker's implicit-copy rule: scalars, marks, opaque handles
    /// and `cstr` are bit-copied; shapes, choices and slices are composite.
    fn is_copy_type(&self, ty: &Type) -> bool {
        match ty {
            Type::Named(name, _) => {
                Ty::from_name(name).is_some()
                    || self.marks.contains(name)
                    || self.opaques.contains(name)
                    || name == "cstr"
                    || name == "callback"
            }
            Type::Never(_) => false,
            Type::Callback { .. } => true,
            Type::Generic(name, args, _) if name == "ptr" => {
                let _ = args;
                true
            }
            Type::Slice(_, _) | Type::Generic(..) => false,
            Type::Array(_) => false,
        }
    }

    #[allow(dead_code)]
    fn is_known_type(&self, name: &str) -> bool {
        self.named_interfaces.contains(name) || self.named_functions.contains(name)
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

/// The mangled name of `base<args>`.
pub fn instantiation_name(base: &str, args: &[Type]) -> String {
    if args.is_empty() {
        return base.to_string();
    }
    format!(
        "{}__{}",
        base,
        args.iter().map(type_mangle).collect::<Vec<_>>().join("__")
    )
}

fn type_mangle(ty: &Type) -> String {
    match ty {
        Type::Named(name, _) => name.clone(),
        Type::Never(_) => "never".to_string(),
        Type::Array(array) => format!(
            "array_{}_{}",
            type_mangle(&array.element),
            expr_to_string(&array.size)
        ),
        Type::Slice(element, _) => format!("slice_{}", type_mangle(element)),
        Type::Generic(name, args, _) => instantiation_name(name, args),
        Type::Callback { params, result, .. } => {
            let parts = params
                .iter()
                .map(type_mangle)
                .chain(std::iter::once(
                    result
                        .as_ref()
                        .map(|ty| type_mangle(ty))
                        .unwrap_or_else(|| "void".to_string()),
                ))
                .collect::<Vec<_>>()
                .join("_");
            format!("callback{}_{}", params.len(), parts)
        }
    }
}

/// Human-readable spelling of an instantiation, for diagnostics. This is what
/// users wrote (`Vec<i32>`), unlike the mangled C identifier (`Vec__i32`).
fn instantiation_display(base: &str, args: &[Type]) -> String {
    if args.is_empty() {
        return base.to_string();
    }
    format!(
        "{base}<{}>",
        args.iter().map(type_display).collect::<Vec<_>>().join(", ")
    )
}

fn type_display(ty: &Type) -> String {
    match ty {
        Type::Named(name, _) => name.clone(),
        Type::Never(_) => "!".to_string(),
        Type::Array(array) => format!(
            "[{}; {}]",
            type_display(&array.element),
            expr_to_string(&array.size)
        ),
        Type::Slice(element, _) => format!("[{}]", type_display(element)),
        Type::Generic(name, args, _) => instantiation_display(name, args),
        Type::Callback { params, result, .. } => {
            let rendered = params
                .iter()
                .map(type_display)
                .collect::<Vec<_>>()
                .join(", ");
            let result = result
                .as_ref()
                .map(|ty| type_display(ty))
                .unwrap_or_else(|| "void".to_string());
            format!("callback({rendered}) => {result}")
        }
    }
}
