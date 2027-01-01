//! Compile-time evaluation for `comptime` and global initializers.
//!
//! The evaluator interprets the pure subset of Loi: literals, shapes, slices,
//! arithmetic, and calls to `comptime flow` declarations plus a small set of
//! math intrinsics. It is deliberately independent from the C backend so the
//! checker can prove that an initializer is constant before code generation.
//!
//! Evaluation is bounded by a step budget and a call-depth limit, so a
//! recursive `comptime flow` fails with a diagnostic instead of hanging the
//! compiler.

use std::collections::{HashMap, HashSet};

use crate::ast::*;
use crate::types::{self, Ty};

/// A value produced by compile-time evaluation.
#[derive(Debug, Clone, PartialEq)]
pub enum ConstValue {
    Void,
    Int(i128),
    UInt(u128),
    Float(f64),
    Bool(bool),
    Char(u8),
    String(String),
    CStr(String),
    Slice {
        element: Ty,
        values: Vec<ConstValue>,
    },
    /// A fixed-size array value. It stays distinct from a slice so the length
    /// and value layout survive compile-time evaluation.
    Array {
        element: Ty,
        values: Vec<ConstValue>,
    },
    Shape {
        name: String,
        fields: Vec<(String, ConstValue)>,
    },
    /// A value of a finite `mark` type.
    Mark {
        name: String,
        variant: String,
    },
    /// A constructed value of a `choice` type with its active payload.
    Choice {
        name: String,
        variant: String,
        payload: Box<ConstValue>,
    },
    /// A block of Loi statements produced by `quote`.
    Code(Block),
}

impl ConstValue {
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            ConstValue::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_int(&self) -> Option<i128> {
        match self {
            ConstValue::Int(value) => Some(*value),
            ConstValue::UInt(value) => i128::try_from(*value).ok(),
            ConstValue::Char(value) => Some(*value as i128),
            _ => None,
        }
    }

    pub fn as_uint(&self) -> Option<u128> {
        match self {
            ConstValue::UInt(value) => Some(*value),
            ConstValue::Int(value) => u128::try_from(*value).ok(),
            ConstValue::Char(value) => Some(*value as u128),
            _ => None,
        }
    }

    pub fn as_float(&self) -> Option<f64> {
        match self {
            ConstValue::Float(value) => Some(*value),
            ConstValue::Int(value) => Some(*value as f64),
            ConstValue::UInt(value) => Some(*value as f64),
            ConstValue::Char(value) => Some(*value as f64),
            _ => None,
        }
    }

    pub fn ty(&self) -> Ty {
        match self {
            ConstValue::Void => Ty::Void,
            ConstValue::Int(_) => Ty::I32,
            ConstValue::UInt(_) => Ty::U32,
            ConstValue::Float(_) => Ty::F64,
            ConstValue::Bool(_) => Ty::Bool,
            ConstValue::Char(_) => Ty::U8,
            ConstValue::String(_) => Ty::Slice(Box::new(Ty::U8)),
            ConstValue::CStr(_) => Ty::CStr,
            ConstValue::Slice { element, .. } => Ty::Slice(Box::new(element.clone())),
            ConstValue::Array { element, values } => {
                Ty::Array(Box::new(element.clone()), values.len() as u64)
            }
            ConstValue::Shape { name, .. } => Ty::Named(name.clone()),
            ConstValue::Mark { name, .. } => Ty::Mark(name.clone()),
            ConstValue::Choice { name, .. } => Ty::Choice(name.clone()),
            ConstValue::Code(_) => Ty::Code,
        }
    }
}

/// Turn a compile-time value into the literal expression that reconstructs it
/// inside a quoted block.
pub fn const_to_expr(value: ConstValue, span: Span) -> Result<ExprKind, ConstError> {
    let kind = match value {
        ConstValue::Int(value) => ExprKind::Int(value.to_string()),
        ConstValue::UInt(value) => ExprKind::Int(value.to_string()),
        ConstValue::Float(value) => {
            let text = value.to_string();
            let text = if text.contains('.') || text.contains('e') || text.contains('E') {
                text
            } else {
                format!("{text}.0")
            };
            ExprKind::Float(text)
        }
        ConstValue::Bool(value) => ExprKind::Bool(value),
        ConstValue::Char(value) => ExprKind::Char(value),
        ConstValue::String(value) | ConstValue::CStr(value) => ExprKind::String(value),
        ConstValue::Code(_) => {
            return Err(ConstError::new(
                span,
                "a 'Code' value cannot be unquoted as an expression; use 'splice'",
            ));
        }
        ConstValue::Slice { element, values } => {
            // Convert each compiled value to an expression node
            let elements: Result<Vec<_>, _> = values
                .into_iter()
                .map(|v| const_to_expr(v, span).map(|kind| Expr::new(kind, span)))
                .collect();
            // Convert Ty to Type for the slice element type. Nested slices and
            // arrays must keep their element type: falling back to `i32` here
            // would emit `int32_t[]` holding `LoiSlice` values in the C backend.
            let element_type = const_ty_to_type(&element);
            return elements.map(|els| ExprKind::SliceLiteral {
                element_type: Some(element_type),
                elements: els,
            });
        }
        ConstValue::Array { element, values } => {
            let size = values.len() as u64;
            let elements: Result<Vec<_>, _> = values
                .into_iter()
                .map(|v| const_to_expr(v, span).map(|kind| Expr::new(kind, span)))
                .collect();
            let array_type = Type::Array(ArrayType {
                element: Box::new(const_ty_to_type(&element)),
                size: Box::new(Expr::new(ExprKind::Int(size.to_string()), span)),
                span,
            });
            return elements.map(|els| ExprKind::ArrayLiteral {
                element_type: Some(array_type),
                kind: ArrayLiteralKind::Explicit(els),
            });
        }
        ConstValue::Shape { name, fields } => {
            // Convert each field value to an expression node
            let fields: Result<Vec<_>, _> = fields
                .into_iter()
                .map(|(field_name, v)| {
                    const_to_expr(v, span).map(|kind| FieldInit {
                        name: field_name,
                        value: Expr::new(kind, span),
                    })
                })
                .collect();
            return fields.map(|fields| ExprKind::InterfaceLiteral {
                name,
                type_args: vec![],
                fields,
            });
        }
        ConstValue::Mark { name, variant } => {
            return Ok(ExprKind::Member {
                base: Box::new(Expr::new(ExprKind::Ident(name), span)),
                field: variant,
            });
        }
        ConstValue::Choice {
            name,
            variant,
            payload,
        } => return const_choice_to_expr(name, variant, *payload, span),
        _ => {
            return Err(ConstError::new(
                span,
                "only scalar, slice, shape, mark and choice constants can be unquoted",
            ));
        }
    };
    Ok(kind)
}

fn const_choice_to_expr(
    name: String,
    variant: String,
    payload: ConstValue,
    span: Span,
) -> Result<ExprKind, ConstError> {
    if matches!(&payload, ConstValue::Void) {
        return Ok(ExprKind::Member {
            base: Box::new(Expr::new(ExprKind::Ident(name), span)),
            field: variant,
        });
    }
    let payload = const_to_expr(payload, span)?;
    Ok(ExprKind::Call {
        callee: Box::new(Expr::new(
            ExprKind::Member {
                base: Box::new(Expr::new(ExprKind::Ident(name), span)),
                field: variant,
            },
            span,
        )),
        type_args: Vec::new(),
        args: vec![CallArg {
            direction: Direction::In,
            value: Expr::new(payload, span),
        }],
    })
}

/// Reconstruct a surface `Type` from a compile-time `Ty`. This is only used
/// when materializing a constant as an expression; unknown types fall back to
/// `i32`, matching the historical conservative behaviour.
fn const_ty_to_type(ty: &Ty) -> Type {
    match ty {
        Ty::I8 => Type::named("i8"),
        Ty::I16 => Type::named("i16"),
        Ty::I32 | Ty::IntLiteral => Type::named("i32"),
        Ty::I64 => Type::named("i64"),
        Ty::U8 => Type::named("u8"),
        Ty::U16 => Type::named("u16"),
        Ty::U32 => Type::named("u32"),
        Ty::U64 => Type::named("u64"),
        Ty::F32 => Type::named("f32"),
        Ty::F64 | Ty::FloatLiteral => Type::named("f64"),
        Ty::Bool => Type::named("bool"),
        Ty::Named(name) | Ty::Mark(name) | Ty::Choice(name) | Ty::Opaque(name) => {
            Type::named(name.clone())
        }
        Ty::CStr => Type::named("cstr"),
        Ty::Slice(element) => Type::slice(const_ty_to_type(element)),
        Ty::Array(element, size) => Type::array(
            const_ty_to_type(element),
            Expr::new(ExprKind::Int(size.to_string()), Span::default()),
        ),
        Ty::Ptr(_) | Ty::Task(_) | Ty::Callback(_) | Ty::Code | Ty::Void | Ty::Never | Ty::Error => {
            Type::named("i32")
        }
    }
}

/// A failure during constant evaluation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstError {
    pub span: Span,
    pub message: String,
}

impl ConstError {
    fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}

#[derive(Debug, Clone)]
struct Binding {
    value: ConstValue,
    /// Declared type of the binding, when known. Compile-time arithmetic uses
    /// it to reproduce the width and overflow behaviour of runtime values.
    ty: Option<Ty>,
}

type Env = HashMap<String, Binding>;

/// Evaluates constant expressions and pure `comptime flow` bodies.
pub struct ConstEvaluator<'a> {
    interfaces: HashMap<&'a str, &'a InterfaceDecl>,
    marks: HashMap<&'a str, &'a MarkDecl>,
    choices: HashMap<&'a str, &'a ChoiceDecl>,
    functions: HashMap<&'a str, &'a FunctionDecl>,
    globals: HashMap<String, Binding>,
    steps: usize,
    max_steps: usize,
    call_depth: usize,
    max_call_depth: usize,
    /// Whether the flow currently being evaluated may use the temporary
    /// comptime protect arena (`alloc`, `protect`, `unsafe`).
    comptime_protect: bool,
    /// Number of values currently allocated in the temporary comptime arena.
    arena_values: usize,
    /// Upper bound on the number of values the temporary arena may hold.
    max_arena_values: usize,
    /// Expected type of the `return` currently being evaluated, used to catch
    /// overflow with the same width the runtime would use.
    current_return: Option<Ty>,
}

impl<'a> ConstEvaluator<'a> {
    pub fn new(program: &'a Program) -> Self {
        let mut interfaces = HashMap::new();
        let mut marks = HashMap::new();
        let mut choices = HashMap::new();
        let mut functions = HashMap::new();
        for item in &program.items {
            match item {
                Item::Interface(decl) => {
                    interfaces.entry(decl.name.as_str()).or_insert(decl);
                }
                Item::Mark(decl) => {
                    marks.entry(decl.name.as_str()).or_insert(decl);
                }
                Item::Choice(decl) => {
                    choices.entry(decl.name.as_str()).or_insert(decl);
                }
                Item::Function(decl) => {
                    functions.entry(decl.name.as_str()).or_insert(decl);
                }
                _ => {}
            }
        }
        Self {
            interfaces,
            marks,
            choices,
            functions,
            globals: HashMap::new(),
            steps: 0,
            max_steps: 1_000_000,
            call_depth: 0,
            max_call_depth: 64,
            comptime_protect: false,
            arena_values: 0,
            max_arena_values: 1_000_000,
            current_return: None,
        }
    }

    fn default_const_value(&self, ty: &Ty) -> ConstValue {
        match ty {
            Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64 => ConstValue::Int(0),
            Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64 => ConstValue::UInt(0),
            Ty::F32 | Ty::F64 => ConstValue::Float(0.0),
            Ty::Bool => ConstValue::Bool(false),
            Ty::Slice(elem) => ConstValue::Slice {
                element: *elem.clone(),
                values: Vec::new(),
            },
            Ty::Array(elem, size) => {
                let default_elem = self.default_const_value(elem);
                ConstValue::Array {
                    element: *elem.clone(),
                    values: vec![default_elem; *size as usize],
                }
            }
            Ty::Named(name) => {
                if let Some(iface) = self.interfaces.get(name.as_str()) {
                    let mut fields = Vec::new();
                    for field in &iface.fields {
                        if let Some(field_ty) = self.resolve_type(&field.ty) {
                            fields.push((field.name.clone(), self.default_const_value(&field_ty)));
                        }
                    }
                    ConstValue::Shape {
                        name: name.clone(),
                        fields,
                    }
                } else {
                    ConstValue::Void
                }
            }
            _ => ConstValue::Void,
        }
    }

    /// Evaluate a global initializer and record its value for later lookups.
    pub fn eval_global(&mut self, decl: &GlobalDecl) -> Result<ConstValue, ConstError> {
        let expected = decl.ty.as_ref().and_then(|ty| self.resolve_type(ty));
        let value = self.eval_expr(&decl.value, expected.as_ref())?;
        let value = match &expected {
            Some(expected) => coerce_to(value, expected, decl.value.span)?,
            None => value,
        };
        self.globals.insert(
            decl.name.clone(),
            Binding {
                value: value.clone(),
                ty: expected,
            },
        );
        Ok(value)
    }

    pub fn global_type(&self, name: &str) -> Option<Ty> {
        self.globals
            .get(name)
            .and_then(|binding| binding.ty.clone())
    }

    pub fn function(&self, name: &str) -> Option<&'a FunctionDecl> {
        self.functions.get(name).copied()
    }

    pub fn set_global(&mut self, name: impl Into<String>, value: ConstValue) {
        self.globals
            .insert(name.into(), Binding { value, ty: None });
    }

    /// Evaluate an expression with no local bindings.
    pub fn eval_expr(
        &mut self,
        expr: &Expr,
        expected: Option<&Ty>,
    ) -> Result<ConstValue, ConstError> {
        let mut env = Env::new();
        self.eval_expr_env(expr, expected, &mut env)
    }

    /// Evaluate the `unquote` calls in a quoted block, leaving a concrete code
    /// value behind. Nested blocks are visited too.
    fn instantiate_block(&mut self, block: &Block, env: &mut Env) -> Result<Block, ConstError> {
        let mut block = block.clone();
        for statement in &mut block.statements {
            self.instantiate_stmt(statement, env)?;
        }
        Ok(block)
    }

    fn instantiate_stmt(&mut self, stmt: &mut Stmt, env: &mut Env) -> Result<(), ConstError> {
        match &mut stmt.kind {
            StmtKind::Let { value, .. } => {
                if let Some(value) = value {
                    self.instantiate_expr(value, env)?;
                }
            }
            StmtKind::Assign { target, value, .. } => {
                self.instantiate_expr(target, env)?;
                self.instantiate_expr(value, env)?;
            }
            StmtKind::Expr(expr) | StmtKind::Splice(expr) => self.instantiate_expr(expr, env)?,
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                self.instantiate_expr(condition, env)?;
                self.instantiate_block(then_block, env)?;
                match else_branch {
                    Some(ElseBranch::Block(block)) => {
                        self.instantiate_block(block, env)?;
                    }
                    Some(ElseBranch::If(inner)) => {
                        self.instantiate_stmt(inner, env)?;
                    }
                    None => {}
                }
            }
            StmtKind::While { condition, body } => {
                self.instantiate_expr(condition, env)?;
                self.instantiate_block(body, env)?;
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                self.instantiate_expr(start, env)?;
                self.instantiate_expr(end, env)?;
                self.instantiate_block(body, env)?;
            }
            StmtKind::ForEach { iterable, body, .. } => {
                self.instantiate_expr(iterable, env)?;
                self.instantiate_block(body, env)?;
            }
            StmtKind::Protect(body) => {
                self.instantiate_block(body, env)?;
            }
            StmtKind::Region(body) => {
                self.instantiate_block(body, env)?;
            }
            StmtKind::Unsafe(body) => {
                self.instantiate_block(body, env)?;
            }
            StmtKind::Guard { value, body, .. } => {
                self.instantiate_expr(value, env)?;
                self.instantiate_block(body, env)?;
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    self.instantiate_expr(value, env)?;
                }
            }
            StmtKind::Continue | StmtKind::Break => {}
        }
        Ok(())
    }

    fn instantiate_expr(&mut self, expr: &mut Expr, env: &mut Env) -> Result<(), ConstError> {
        if let ExprKind::Unquote(inner) = &expr.kind {
            let value = self.eval_expr_env(inner, None, env)?;
            expr.kind = const_to_expr(value, expr.span)?;
            return Ok(());
        }
        match &mut expr.kind {
            ExprKind::GenericType { .. } => {}
            ExprKind::Quote(block) => {
                self.instantiate_block(block, env)?;
            }
            ExprKind::SliceLiteral { elements, .. } => {
                for element in elements {
                    self.instantiate_expr(element, env)?;
                }
            }
            ExprKind::InterfaceLiteral { fields, .. } => {
                for field in fields {
                    self.instantiate_expr(&mut field.value, env)?;
                }
            }
            ExprKind::Unary { operand, .. }
            | ExprKind::Move(operand)
            | ExprKind::Copy(operand)
            | ExprKind::Await(operand) => self.instantiate_expr(operand, env)?,
            ExprKind::Binary { left, right, .. } => {
                self.instantiate_expr(left, env)?;
                self.instantiate_expr(right, env)?;
            }
            ExprKind::Cast { expr: inner, .. } | ExprKind::Comptime(inner) => {
                self.instantiate_expr(inner, env)?
            }
            ExprKind::Call { args, .. } => {
                for arg in args {
                    self.instantiate_expr(&mut arg.value, env)?;
                }
            }
            ExprKind::Alloc { target, count, .. } => {
                self.instantiate_expr(target, env)?;
                self.instantiate_expr(count, env)?;
            }
            ExprKind::Member { base, .. } => self.instantiate_expr(base, env)?,
            ExprKind::Index { base, index } => {
                self.instantiate_expr(base, env)?;
                self.instantiate_expr(index, env)?;
            }
            ExprKind::ArrayLiteral { kind, .. } => match kind {
                ArrayLiteralKind::Repeated(value, _) => {
                    self.instantiate_expr(value, env)?;
                }
                ArrayLiteralKind::Explicit(elements) => {
                    for element in elements {
                        self.instantiate_expr(element, env)?;
                    }
                }
            },
            ExprKind::Unquote(_) => unreachable!("unquote is handled before this match"),
            ExprKind::Int(_)
            | ExprKind::Float(_)
            | ExprKind::Bool(_)
            | ExprKind::Char(_)
            | ExprKind::String(_)
            | ExprKind::Ident(_) => {}
        }
        Ok(())
    }

    fn tick(&mut self, span: Span) -> Result<(), ConstError> {
        self.steps += 1;
        if self.steps > self.max_steps {
            return Err(ConstError::new(
                span,
                "comptime evaluation exceeded the step limit",
            ));
        }
        Ok(())
    }

    pub fn resolve_type(&self, ty: &Type) -> Option<Ty> {
        match ty {
            Type::Named(name, _) => {
                if let Some(primitive) = Ty::from_name(name) {
                    Some(primitive)
                } else if name == "cstr" {
                    Some(Ty::CStr)
                } else if self.interfaces.contains_key(name.as_str()) {
                    Some(Ty::Named(name.clone()))
                } else if self.marks.contains_key(name.as_str()) {
                    Some(Ty::Mark(name.clone()))
                } else if self.choices.contains_key(name.as_str()) {
                    Some(Ty::Choice(name.clone()))
                } else {
                    None
                }
            }
            Type::Slice(element, _) => Some(Ty::Slice(Box::new(self.resolve_type(element)?))),
            Type::Array(array) => Some(Ty::Array(
                Box::new(self.resolve_type(&array.element)?),
                const_int(&*array.size).unwrap_or(0) as u64,
            )),
            Type::Never(_) => Some(Ty::Never),
            Type::Generic(_, _, _) | Type::Callback { .. } => None,
        }
    }

    fn eval_expr_env(
        &mut self,
        expr: &Expr,
        expected: Option<&Ty>,
        env: &mut Env,
    ) -> Result<ConstValue, ConstError> {
        self.tick(expr.span)?;
        match &expr.kind {
            ExprKind::GenericType { .. } => Err(ConstError::new(
                expr.span,
                "generic choice variant references are not supported yet",
            )),
            ExprKind::Await(_) => Err(ConstError::new(
                expr.span,
                "await is not allowed in a comptime expression",
            )),
            ExprKind::Int(text) => Ok(ConstValue::Int(parse_int(text, expr.span)?)),
            ExprKind::Float(text) => {
                let value = parse_float(text, expr.span)?;
                // A literal used as `f32` must be rounded to `f32` precision
                // before it reaches arithmetic, exactly like the C backend.
                let value = if matches!(expected, Some(Ty::F32)) {
                    value as f32 as f64
                } else {
                    value
                };
                Ok(ConstValue::Float(value))
            }
            ExprKind::Bool(value) => Ok(ConstValue::Bool(*value)),
            ExprKind::Char(value) => Ok(ConstValue::Char(*value)),
            ExprKind::String(text) => {
                if matches!(expected, Some(Ty::CStr)) {
                    Ok(ConstValue::CStr(text.clone()))
                } else {
                    Ok(ConstValue::String(text.clone()))
                }
            }
            ExprKind::Ident(name) => {
                if let Some(binding) = env.get(name) {
                    Ok(binding.value.clone())
                } else if let Some(binding) = self.globals.get(name) {
                    Ok(binding.value.clone())
                } else {
                    Err(ConstError::new(
                        expr.span,
                        format!("'{name}' is not a compile-time constant"),
                    ))
                }
            }
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                let explicit = element_type.as_ref().and_then(|ty| self.resolve_type(ty));
                let element = explicit.clone().or_else(|| match expected {
                    Some(Ty::Slice(element)) => Some((**element).clone()),
                    _ => None,
                });
                let mut values = Vec::with_capacity(elements.len());
                for item in elements {
                    let value = self.eval_expr_env(item, element.as_ref(), env)?;
                    let value = match &element {
                        Some(element) => coerce_to(value, element, item.span)?,
                        None => value,
                    };
                    values.push(value);
                }
                let element = match element {
                    Some(element) => element,
                    None => values
                        .first()
                        .map(ConstValue::ty)
                        .ok_or_else(|| {
                            ConstError::new(
                                expr.span,
                                "cannot infer the element type of an empty slice literal",
                            )
                        })?
                        .concretize(),
                };
                Ok(ConstValue::Slice { element, values })
            }
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                let Some(decl) = self.interfaces.get(name.as_str()).copied() else {
                    return Err(ConstError::new(
                        expr.span,
                        format!("unknown shape '{name}'"),
                    ));
                };
                let decl_fields = decl.fields.clone();
                let mut values = Vec::new();
                for field in &decl_fields {
                    let expected = self.resolve_type(&field.ty);
                    let init = fields.iter().find(|init| init.name == field.name);
                    let value = match (init, &field.default) {
                        (Some(init), _) => {
                            self.eval_expr_env(&init.value, expected.as_ref(), env)?
                        }
                        (None, Some(default)) => {
                            self.eval_expr_env(default, expected.as_ref(), env)?
                        }
                        (None, None) => {
                            return Err(ConstError::new(
                                expr.span,
                                format!("missing field '{}' in literal '{name}'", field.name),
                            ));
                        }
                    };
                    let value = match expected {
                        Some(expected) => coerce_to(value, &expected, expr.span)?,
                        None => value,
                    };
                    values.push((field.name.clone(), value));
                }
                for init in fields {
                    if !decl_fields.iter().any(|field| field.name == init.name) {
                        return Err(ConstError::new(
                            init.value.span,
                            format!("unknown field '{}' in literal '{name}'", init.name),
                        ));
                    }
                }
                Ok(ConstValue::Shape {
                    name: name.clone(),
                    fields: values,
                })
            }
            ExprKind::Unary { op, operand } => {
                let operand_expected = match op {
                    UnaryOp::Neg | UnaryOp::BitNot => expected.filter(|ty| ty.is_numeric()),
                    UnaryOp::Not => None,
                };
                let value = self.eval_expr_env(operand, operand_expected, env)?;
                let span = expr.span;
                match op {
                    UnaryOp::Neg => {
                        let value = match value {
                            ConstValue::Int(value) => {
                                ConstValue::Int(value.checked_neg().ok_or_else(|| {
                                    ConstError::new(span, "integer overflow in comptime expression")
                                })?)
                            }
                            ConstValue::Float(value) => ConstValue::Float(-value),
                            ConstValue::UInt(value) => {
                                let value = i128::try_from(value).map_err(|_| {
                                    ConstError::new(span, "integer overflow in comptime expression")
                                })?;
                                ConstValue::Int(value.checked_neg().ok_or_else(|| {
                                    ConstError::new(span, "integer overflow in comptime expression")
                                })?)
                            }
                            _ => {
                                return Err(ConstError::new(
                                    span,
                                    "'-' requires a numeric compile-time value",
                                ));
                            }
                        };
                        fit_result(value, expected, span)
                    }
                    UnaryOp::Not => match value {
                        ConstValue::Bool(value) => Ok(ConstValue::Bool(!value)),
                        _ => Err(ConstError::new(
                            span,
                            "'not' requires a bool compile-time value",
                        )),
                    },
                    UnaryOp::BitNot => {
                        let value = match value {
                            ConstValue::Int(value) => ConstValue::Int(!value),
                            ConstValue::UInt(value) => ConstValue::UInt(!value),
                            _ => {
                                return Err(ConstError::new(
                                    span,
                                    "'~' requires an integer compile-time value",
                                ));
                            }
                        };
                        fit_bitwise_result(value, expected, span)
                    }
                }
            }
            ExprKind::Binary { op, left, right } => {
                if *op == BinaryOp::Is { return self.eval_is_comparison(left, right, env); }
                if *op == BinaryOp::And {
                    let left_value = self.eval_expr_env(left, Some(&Ty::Bool), env)?;
                    let left_value = as_bool_value(left_value, left.span)?;
                    if !left_value {
                        return Ok(ConstValue::Bool(false));
                    }
                    let right_value = self.eval_expr_env(right, Some(&Ty::Bool), env)?;
                    return Ok(ConstValue::Bool(as_bool_value(right_value, right.span)?));
                }
                if *op == BinaryOp::Or {
                    let left_value = self.eval_expr_env(left, Some(&Ty::Bool), env)?;
                    let left_value = as_bool_value(left_value, left.span)?;
                    if left_value {
                        return Ok(ConstValue::Bool(true));
                    }
                    let right_value = self.eval_expr_env(right, Some(&Ty::Bool), env)?;
                    return Ok(ConstValue::Bool(as_bool_value(right_value, right.span)?));
                }
                let numeric_expected = expected.filter(|ty| ty.is_numeric());
                let left_value = self.eval_expr_env(left, numeric_expected, env)?;
                let right_value = self.eval_expr_env(right, numeric_expected, env)?;
                eval_binary(self, *op, left_value, right_value, expr.span, expected)
            }
            ExprKind::Cast { expr: inner, ty } => {
                let target = self
                    .resolve_type(ty)
                    .ok_or_else(|| ConstError::new(expr.span, "unknown cast target type"))?;
                let value = self.eval_expr_env(inner, None, env)?;
                convert_to(value, &target, expr.span)
            }
            ExprKind::Call { callee, args, .. } => {
                if let ExprKind::Member { base, field } = &callee.kind
                    && let ExprKind::Ident(choice) = &base.kind
                    && let Some(decl) = self.choices.get(choice.as_str()).copied()
                {
                    let Some(variant) = decl.variants.iter().find(|variant| variant.name == *field)
                    else {
                        return Err(ConstError::new(
                            callee.span,
                            format!("choice '{choice}' has no variant '{field}'"),
                        ));
                    };
                    let Some(variant_ty) = &variant.ty else {
                        if !args.is_empty() {
                            return Err(ConstError::new(
                                expr.span,
                                format!(
                                    "choice variant '{choice}.{field}' takes no value, found {}",
                                    args.len()
                                ),
                            ));
                        }
                        return Ok(ConstValue::Choice {
                            name: choice.clone(),
                            variant: field.clone(),
                            payload: Box::new(ConstValue::Void),
                        });
                    };
                    if args.len() != 1 {
                        return Err(ConstError::new(
                            expr.span,
                            format!("choice '{choice}.{field}' expects one payload"),
                        ));
                    }
                    let Some(variant_ty) = &variant.ty else {
                        return Err(ConstError::new(
                            expr.span,
                            format!(
                                "choice variant '{choice}.{field}' has no payload; write '{choice}.{field}' as a value"
                            ),
                        ));
                    };
                    let payload_ty = self.resolve_type(variant_ty).ok_or_else(|| {
                        ConstError::new(variant_ty.span(), "unknown payload type")
                    })?;
                    let value = self.eval_expr_env(&args[0].value, Some(&payload_ty), env)?;
                    let value = coerce_to(value, &payload_ty, args[0].value.span)?;
                    return Ok(ConstValue::Choice {
                        name: choice.clone(),
                        variant: field.clone(),
                        payload: Box::new(value),
                    });
                }
                let ExprKind::Ident(name) = &callee.kind else {
                    return Err(ConstError::new(
                        expr.span,
                        "only named flows can be called in a comptime expression",
                    ));
                };
                self.eval_call(name, args, env, expr.span)
            }
            ExprKind::Quote(block) => {
                let block = self.instantiate_block(block, env)?;
                Ok(ConstValue::Code(block))
            }
            ExprKind::Unquote(_) => Err(ConstError::new(
                expr.span,
                "'unquote' is only valid inside 'quote'",
            )),
            ExprKind::Alloc {
                target,
                element_type,
                count,
            } => {
                if !self.comptime_protect {
                    return Err(ConstError::new(
                        expr.span,
                        "'alloc' is not allowed in a comptime flow",
                    ));
                }
                let elem_ty = self.resolve_type(element_type).unwrap_or(Ty::Error);
                let count_value = self.eval_expr_env(count, None, env)?;
                let n = match count_value {
                    ConstValue::Int(v) if v >= 0 => v as usize,
                    ConstValue::UInt(v) => v as usize,
                    _ => {
                        return Err(ConstError::new(
                            count.span,
                            "alloc count must be an integer",
                        ));
                    }
                };
                if self.arena_values + n > self.max_arena_values {
                    return Err(ConstError::new(
                        expr.span,
                        "comptime protect arena exceeded its memory limit",
                    ));
                }
                self.arena_values += n;
                let default_elem = self.default_const_value(&elem_ty);
                let values = vec![default_elem; n];
                let slice = ConstValue::Slice {
                    element: elem_ty.clone(),
                    values,
                };
                match &target.kind {
                    ExprKind::Ident(name) => {
                        let binding = env.get_mut(name).ok_or_else(|| {
                            ConstError::new(
                                target.span,
                                format!("alloc target '{name}' is not a local binding"),
                            )
                        })?;
                        binding.value = slice;
                    }
                    ExprKind::Member { base, field } => {
                        if let ExprKind::Ident(base_name) = &base.kind {
                            let binding = env.get_mut(base_name).ok_or_else(|| {
                                ConstError::new(
                                    base.span,
                                    format!("alloc target '{base_name}' is not a local binding"),
                                )
                            })?;
                            let ConstValue::Shape {
                                name: shape_name,
                                fields,
                            } = &mut binding.value
                            else {
                                return Err(ConstError::new(
                                    base.span,
                                    format!("alloc target '{base_name}' is not a shape"),
                                ));
                            };
                            let mut found = false;
                            for (fname, fval) in fields.iter_mut() {
                                if *fname == *field {
                                    *fval = slice.clone();
                                    found = true;
                                    break;
                                }
                            }
                            if !found {
                                return Err(ConstError::new(
                                    target.span,
                                    format!("shape '{shape_name}' has no field '{field}'"),
                                ));
                            }
                        } else {
                            return Err(ConstError::new(
                                target.span,
                                "alloc target must be a local binding or field",
                            ));
                        }
                    }
                    _ => {
                        return Err(ConstError::new(
                            target.span,
                            "alloc target must be a local binding or field",
                        ));
                    }
                }
                Ok(ConstValue::Void)
            }
            ExprKind::Move(value) | ExprKind::Copy(value) | ExprKind::Comptime(value) => {
                self.eval_expr_env(value, expected, env)
            }
            ExprKind::Member { base, field } => {
                if let ExprKind::Ident(name) = &base.kind
                    && let Some(decl) = self.choices.get(name.as_str()).copied()
                {
                    let Some(variant) = decl.variants.iter().find(|v| v.name == *field) else {
                        return Err(ConstError::new(
                            expr.span,
                            format!("choice '{name}' has no variant '{field}'"),
                        ));
                    };
                    if variant.ty.is_some() {
                        return Err(ConstError::new(
                            expr.span,
                            format!(
                                "choice variant '{name}.{field}' must be constructed with a value: {name}.{field}(value)"
                            ),
                        ));
                    }
                    return Ok(ConstValue::Choice {
                        name: name.clone(),
                        variant: field.clone(),
                        payload: Box::new(ConstValue::Void),
                    });
                }
                if let ExprKind::Ident(name) = &base.kind
                    && let Some(decl) = self.marks.get(name.as_str()).copied()
                {
                    if decl.variants.iter().any(|variant| variant.name == *field) {
                        return Ok(ConstValue::Mark {
                            name: name.clone(),
                            variant: field.clone(),
                        });
                    }
                    return Err(ConstError::new(
                        expr.span,
                        format!("mark '{name}' has no variant '{field}'"),
                    ));
                }
                // A payload-free choice variant is a value, not a field read.
                if let ExprKind::Ident(name) = &base.kind
                    && let Some(decl) = self.choices.get(name.as_str()).copied()
                {
                    let Some(variant) =
                        decl.variants.iter().find(|variant| variant.name == *field)
                    else {
                        return Err(ConstError::new(
                            expr.span,
                            format!("choice '{name}' has no variant '{field}'"),
                        ));
                    };
                    if variant.ty.is_some() {
                        return Err(ConstError::new(
                            expr.span,
                            format!(
                                "choice variant '{name}.{field}' must be constructed with a value: {name}.{field}(value)"
                            ),
                        ));
                    }
                    return Ok(ConstValue::Choice {
                        name: name.clone(),
                        variant: field.clone(),
                        payload: Box::new(ConstValue::Void),
                    });
                }
                let base_value = self.eval_expr_env(base, None, env)?;
                match base_value {
                    ConstValue::Slice { values, .. } if field == "len" => {
                        Ok(ConstValue::UInt(values.len() as u128))
                    }
                    ConstValue::String(text) if field == "len" => {
                        Ok(ConstValue::UInt(text.len() as u128))
                    }
                    ConstValue::Shape { fields, .. } => fields
                        .into_iter()
                        .find(|(name, _)| name == field)
                        .map(|(_, value)| value)
                        .ok_or_else(|| {
                            ConstError::new(
                                expr.span,
                                format!("compile-time shape has no field '{field}'"),
                            )
                        }),
                    ConstValue::Choice {
                        name,
                        variant,
                        payload,
                    } => {
                        if variant != *field {
                            return Err(ConstError::new(
                                expr.span,
                                format!("choice '{name}' does not hold '{field}' at compile time"),
                            ));
                        }
                        if matches!(*payload, ConstValue::Void) {
                            return Err(ConstError::new(
                                expr.span,
                                format!("choice variant '{name}.{field}' has no payload"),
                            ));
                        }
                        Ok(*payload)
                    }
                    _ => Err(ConstError::new(
                        expr.span,
                        format!("cannot read field '{field}' at compile time"),
                    )),
                }
            }
            ExprKind::Index { base, index } => {
                let base_value = self.eval_expr_env(base, None, env)?;
                let index_value = self.eval_expr_env(index, None, env)?;
                let index = index_value
                    .as_uint()
                    .ok_or_else(|| ConstError::new(index.span, "slice index must be an integer"))?
                    as usize;
                match base_value {
                    ConstValue::Slice { values, .. } => values
                        .get(index)
                        .cloned()
                        .ok_or_else(|| ConstError::new(expr.span, "slice index out of bounds")),
                    ConstValue::Array { values, .. } => values
                        .get(index)
                        .cloned()
                        .ok_or_else(|| ConstError::new(expr.span, "array index out of bounds")),
                    ConstValue::String(text) => {
                        let byte = text.as_bytes().get(index).copied().ok_or_else(|| {
                            ConstError::new(expr.span, "string index out of bounds")
                        })?;
                        Ok(ConstValue::UInt(byte as u128))
                    }
                    _ => Err(ConstError::new(
                        expr.span,
                        "only slices and strings support indexing at compile time",
                    )),
                }
            }
            ExprKind::ArrayLiteral { element_type, kind } => {
                let literal_element = match element_type {
                    Some(Type::Array(array)) => self.resolve_type(&array.element),
                    _ => None,
                };
                let expected_element = literal_element.clone().or_else(|| match expected {
                    Some(Ty::Array(element, _)) => Some((**element).clone()),
                    _ => None,
                });
                match kind {
                    ArrayLiteralKind::Repeated(value, size) => {
                        let bytes = const_int(size).ok_or_else(|| {
                            ConstError::new(size.span, "array size must be a compile-time integer")
                        })?;
                        if bytes <= 0 {
                            return Err(ConstError::new(size.span, "array size must be positive"));
                        }
                        let mut value =
                            self.eval_expr_env(value, expected_element.as_ref(), env)?;
                        let element = match expected_element {
                            Some(element) => {
                                value = coerce_to(value, &element, size.span)?;
                                element
                            }
                            None => value.ty().concretize(),
                        };
                        let values = vec![value; bytes as usize];
                        Ok(ConstValue::Array { element, values })
                    }
                    ArrayLiteralKind::Explicit(elements) => {
                        let mut values = Vec::with_capacity(elements.len());
                        let mut element = expected_element;
                        for item in elements {
                            let mut value = self.eval_expr_env(item, element.as_ref(), env)?;
                            match &element {
                                Some(expected) => {
                                    value = coerce_to(value, expected, item.span)?;
                                }
                                None => {
                                    element = Some(value.ty().concretize());
                                }
                            }
                            values.push(value);
                        }
                        let element = element.unwrap_or(Ty::Error);
                        if let Some(Ty::Array(_, expected_size)) = expected
                            && *expected_size != values.len() as u64
                        {
                            return Err(ConstError::new(
                                expr.span,
                                format!(
                                    "array literal has {} elements, but array type requires {}",
                                    values.len(),
                                    expected_size
                                ),
                            ));
                        }
                        Ok(ConstValue::Array { element, values })
                    }
                }
            }
        }
    }

    fn eval_is_comparison(
        &mut self,
        left: &Expr,
        right: &Expr,
        env: &mut Env,
    ) -> Result<ConstValue, ConstError> {
        let ExprKind::Member { base, field } = &right.kind else {
            return Err(ConstError::new(
                right.span,
                "'is' expects a choice variant on the right",
            ));
        };
        let ExprKind::Ident(choice) = &base.kind else {
            return Err(ConstError::new(
                right.span,
                "'is' expects a choice variant on the right",
            ));
        };
        let Some(decl) = self.choices.get(choice.as_str()).copied() else {
            return Err(ConstError::new(
                base.span,
                format!("unknown choice '{choice}'"),
            ));
        };
        if !decl.variants.iter().any(|variant| variant.name == *field) {
            return Err(ConstError::new(
                right.span,
                format!("choice '{choice}' has no variant '{field}'"),
            ));
        }
        let value = self.eval_expr_env(left, Some(&Ty::Choice(choice.clone())), env)?;
        let active = match value {
            ConstValue::Choice { name, variant, .. } if name == *choice => variant,
            ConstValue::Choice { name, .. } => {
                return Err(ConstError::new(
                    left.span,
                    format!("expected a value of choice '{choice}', found '{name}'"),
                ));
            }
            _ => {
                return Err(ConstError::new(
                    left.span,
                    format!("expected a compile-time value of choice '{choice}'"),
                ));
            }
        };
        Ok(ConstValue::Bool(active == *field))
    }

    fn eval_call(
        &mut self,
        name: &str,
        args: &[CallArg],
        env: &mut Env,
        span: Span,
    ) -> Result<ConstValue, ConstError> {
        match name {
            "len" => {
                if args.len() != 1 {
                    return Err(ConstError::new(span, "len expects 1 argument"));
                }
                let value = self.eval_expr_env(&args[0].value, None, env)?;
                match value {
                    ConstValue::Slice { values, .. } | ConstValue::Array { values, .. } => {
                        Ok(ConstValue::UInt(values.len() as u128))
                    }
                    ConstValue::String(text) => Ok(ConstValue::UInt(text.len() as u128)),
                    _ => Err(ConstError::new(span, "len expects a slice at compile time")),
                }
            }
            "read_file" | "read_stdin" | "read_line" | "write_file" | "print_int"
            | "print_float" | "printf" | "format" | "fmt::" | "clock_time" | "sleep_ms" => Err(
                ConstError::new(span, "I/O is not allowed in a comptime expression"),
            ),
            "sqrt" | "floor" | "ceil" | "fabs" | "pow" | "fmod" => {
                let mut values = Vec::new();
                for arg in args {
                    let value = self.eval_expr_env(&arg.value, None, env)?;
                    let value = value.as_float().ok_or_else(|| {
                        ConstError::new(arg.value.span, format!("{name} expects numeric arguments"))
                    })?;
                    values.push(value);
                }
                let result = match name {
                    "sqrt" => values.first().map(|x| x.sqrt()),
                    "floor" => values.first().map(|x| x.floor()),
                    "ceil" => values.first().map(|x| x.ceil()),
                    "fabs" => values.first().map(|x| x.abs()),
                    "pow" => match values.as_slice() {
                        [base, exponent] => Some(base.powf(*exponent)),
                        _ => None,
                    },
                    "fmod" => match values.as_slice() {
                        [left, right] => Some(left % right),
                        _ => None,
                    },
                    _ => None,
                }
                .ok_or_else(|| {
                    ConstError::new(
                        span,
                        format!("{name} received the wrong number of arguments"),
                    )
                })?;
                Ok(ConstValue::Float(result))
            }
            _ => self.call_comptime_flow(name, args, env, span),
        }
    }

    fn call_comptime_flow(
        &mut self,
        name: &str,
        args: &[CallArg],
        caller_env: &mut Env,
        span: Span,
    ) -> Result<ConstValue, ConstError> {
        let Some(function) = self.functions.get(name).copied() else {
            return Err(ConstError::new(
                span,
                format!("unknown flow '{name}' in comptime expression"),
            ));
        };
        if !function.comptime {
            return Err(ConstError::new(
                span,
                format!("call to '{name}' is not allowed in a constant"),
            ));
        }
        if function.external {
            return Err(ConstError::new(
                span,
                format!("extern flow '{name}' cannot run at compile time"),
            ));
        }
        if function.params.len() != args.len() {
            return Err(ConstError::new(
                span,
                format!(
                    "flow '{name}' expects {} argument(s), found {}",
                    function.params.len(),
                    args.len()
                ),
            ));
        }

        let params = function.params.clone();
        let mut env = Env::new();
        for (param, arg) in params.iter().zip(args.iter()) {
            if arg.direction != Direction::In || param.direction != Direction::In {
                return Err(ConstError::new(
                    arg.value.span,
                    "comptime flows only accept '<-' arguments",
                ));
            }
            let expected = self.resolve_type(&param.ty);
            let value = self.eval_expr_env(&arg.value, expected.as_ref(), caller_env)?;
            let value = match &expected {
                Some(expected) => coerce_to(value, expected, arg.value.span)?,
                None => value,
            };
            env.insert(
                param.name.clone(),
                Binding {
                    value,
                    ty: expected,
                },
            );
        }

        let saved_comptime_protect = self.comptime_protect;
        let saved_arena_values = self.arena_values;
        self.comptime_protect = function.comptime_protect;
        self.call_depth += 1;
        if self.call_depth > self.max_call_depth {
            self.call_depth -= 1;
            self.comptime_protect = saved_comptime_protect;
            self.arena_values = saved_arena_values;
            return Err(ConstError::new(
                span,
                "comptime call depth exceeded; is the flow recursive?",
            ));
        }
        let return_expected = match &function.return_type {
            Some(ty) => match self.resolve_type(ty) {
                Some(ty) => Some(ty),
                None => {
                    self.comptime_protect = saved_comptime_protect;
                    self.arena_values = saved_arena_values;
                    self.call_depth -= 1;
                    return Err(ConstError::new(
                        span,
                        "unknown return type in comptime flow",
                    ));
                }
            },
            None => None,
        };
        let saved_return = std::mem::replace(&mut self.current_return, return_expected.clone());
        let result = self.exec_block(&function.body, &mut env);
        self.current_return = saved_return;
        self.call_depth -= 1;
        self.comptime_protect = saved_comptime_protect;
        self.arena_values = saved_arena_values;
        match result? {
            Flow::Return(value) => {
                let value = match &return_expected {
                    Some(expected) => coerce_to(value, expected, span)?,
                    None => value,
                };
                Ok(value)
            }
            _ => Ok(ConstValue::Void),
        }
    }

    fn exec_block(&mut self, block: &Block, env: &mut Env) -> Result<Flow, ConstError> {
        for statement in &block.statements {
            self.tick(statement.span)?;
            match self.exec_statement(statement, env)? {
                Flow::Normal => {}
                flow => return Ok(flow),
            }
        }
        Ok(Flow::Normal)
    }

    fn exec_statement(&mut self, statement: &Stmt, env: &mut Env) -> Result<Flow, ConstError> {
        match &statement.kind {
            StmtKind::Let {
                name, ty, value, ..
            } => {
                let expected = ty.as_ref().and_then(|ty| self.resolve_type(ty));
                let value = value.as_ref().ok_or_else(|| {
                    ConstError::new(
                        statement.span,
                        "comptime flow bindings require an initializer",
                    )
                })?;
                let mut value = self.eval_expr_env(value, expected.as_ref(), env)?;
                if let Some(expected) = &expected {
                    value = coerce_to(value, expected, statement.span)?;
                }
                env.insert(
                    name.clone(),
                    Binding {
                        value,
                        ty: expected,
                    },
                );
                Ok(Flow::Normal)
            }
            StmtKind::Assign { target, op, value } => {
                match &target.kind {
                    ExprKind::Ident(name) => {
                        if !env.contains_key(name) {
                            return Err(ConstError::new(
                                target.span,
                                format!(
                                    "cannot mutate '{name}' at compile time; only local bindings are allowed"
                                ),
                            ));
                        }
                        let existing = env.get(name).cloned().expect("local binding");
                        let right = self.eval_expr_env(value, existing.ty.as_ref(), env)?;
                        let result = if *op == AssignOp::Assign {
                            right
                        } else {
                            apply_assign(
                                *op,
                                existing.value.clone(),
                                right,
                                statement.span,
                                existing.ty.as_ref(),
                            )?
                        };
                        let result = if let Some(expected) = &existing.ty {
                            coerce_to(result, expected, statement.span)?
                        } else {
                            result
                        };
                        env.insert(
                            name.clone(),
                            Binding {
                                value: result,
                                ty: existing.ty,
                            },
                        );
                        Ok(Flow::Normal)
                    }
                    ExprKind::Member { base, field } => {
                        // Comptime flows may assign to fields of a local shape binding.
                        let ExprKind::Ident(base_name) = &base.kind else {
                            return Err(ConstError::new(
                                base.span,
                                "comptime flows can only assign to fields of local bindings",
                            ));
                        };
                        if !env.contains_key(base_name) {
                            return Err(ConstError::new(
                                base.span,
                                format!(
                                    "cannot mutate field '{field}' of '{base_name}' at compile time; only local bindings are allowed"
                                ),
                            ));
                        }
                        let existing = env.get(base_name).cloned().expect("local binding");
                        let existing_ty = existing.ty.as_ref().cloned().ok_or_else(|| {
                            ConstError::new(base.span, format!("binding '{base_name}' has no type"))
                        })?;
                        let Ty::Named(shape_name) = &existing_ty else {
                            return Err(ConstError::new(
                                base.span,
                                format!(
                                    "cannot mutate field '{field}' of '{base_name}': not a shape"
                                ),
                            ));
                        };
                        let Some(iface) = self.interfaces.get(shape_name.as_str()) else {
                            return Err(ConstError::new(
                                base.span,
                                format!("unknown shape '{shape_name}'"),
                            ));
                        };
                        let field_decl = iface
                            .fields
                            .iter()
                            .find(|f| f.name == *field)
                            .ok_or_else(|| {
                                ConstError::new(
                                    target.span,
                                    format!("shape '{shape_name}' has no field '{field}'"),
                                )
                            })?;
                        let field_ty = self.resolve_type(&field_decl.ty).ok_or_else(|| {
                            ConstError::new(
                                target.span,
                                format!("unknown field type for '{field}' in shape '{shape_name}'"),
                            )
                        })?;
                        let right = self.eval_expr_env(value, Some(&field_ty), env)?;
                        let ConstValue::Shape {
                            name: shape_value_name,
                            mut fields,
                        } = existing.value
                        else {
                            return Err(ConstError::new(
                                base.span,
                                format!(
                                    "cannot mutate field '{field}' of '{base_name}': not a shape value"
                                ),
                            ));
                        };
                        let mut found = false;
                        for (f_name, f_value) in &mut fields {
                            if *f_name == *field {
                                *f_value = right;
                                found = true;
                                break;
                            }
                        }
                        if !found {
                            return Err(ConstError::new(
                                target.span,
                                format!("shape '{shape_name}' has no field '{field}'"),
                            ));
                        }
                        let result = ConstValue::Shape {
                            name: shape_value_name,
                            fields,
                        };
                        env.insert(
                            base_name.clone(),
                            Binding {
                                value: result,
                                ty: existing.ty,
                            },
                        );
                        Ok(Flow::Normal)
                    }
                    _ => Err(ConstError::new(
                        target.span,
                        "comptime flows can only assign to local bindings",
                    )),
                }
            }
            StmtKind::Expr(expr) => {
                self.eval_expr_env(expr, None, env)?;
                Ok(Flow::Normal)
            }
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                let value = self.eval_expr_env(condition, Some(&Ty::Bool), env)?;
                if as_bool_value(value, condition.span)? {
                    self.exec_block(then_block, env)
                } else {
                    match else_branch {
                        Some(ElseBranch::Block(block)) => self.exec_block(block, env),
                        Some(ElseBranch::If(inner)) => self.exec_statement(inner, env),
                        None => Ok(Flow::Normal),
                    }
                }
            }
            StmtKind::While { condition, body } => {
                loop {
                    self.tick(condition.span)?;
                    let value = self.eval_expr_env(condition, Some(&Ty::Bool), env)?;
                    if !as_bool_value(value, condition.span)? {
                        break;
                    }
                    match self.exec_block(body, env)? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                }
                Ok(Flow::Normal)
            }
            StmtKind::ForRange {
                variable,
                start,
                end,
                body,
            } => {
                let start_value = self.eval_expr_env(start, None, env)?;
                let end_value = self.eval_expr_env(end, None, env)?;
                let index_ty = start_value.ty();
                let start_int = start_value
                    .as_int()
                    .ok_or_else(|| ConstError::new(start.span, "range start must be an integer"))?;
                let end_int = end_value
                    .as_int()
                    .ok_or_else(|| ConstError::new(end.span, "range end must be an integer"))?;
                let mut index = start_int;
                while index < end_int {
                    self.tick(statement.span)?;
                    env.insert(
                        variable.clone(),
                        Binding {
                            value: ConstValue::Int(index),
                            ty: Some(index_ty.clone()),
                        },
                    );
                    match self.exec_block(body, env)? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                    index += 1;
                }
                Ok(Flow::Normal)
            }
            StmtKind::ForEach {
                index,
                direction,
                variable,
                iterable,
                body,
            } => {
                if *direction != Direction::In {
                    return Err(ConstError::new(
                        statement.span,
                        "comptime loops only support '<-' iteration",
                    ));
                }
                let value = self.eval_expr_env(iterable, None, env)?;
                let (values, element_ty) = match value {
                    ConstValue::Slice { element, values } => (values, Some(element)),
                    ConstValue::String(text) => (
                        text.into_bytes()
                            .into_iter()
                            .map(|byte| ConstValue::UInt(byte as u128))
                            .collect(),
                        Some(Ty::U8),
                    ),
                    _ => {
                        return Err(ConstError::new(
                            iterable.span,
                            "comptime iteration expects a slice",
                        ));
                    }
                };
                for (position, value) in values.into_iter().enumerate() {
                    self.tick(statement.span)?;
                    if let Some(index) = index {
                        if index != "_" {
                            env.insert(
                                index.clone(),
                                Binding {
                                    value: ConstValue::UInt(position as u128),
                                    ty: Some(Ty::U64),
                                },
                            );
                        }
                    }
                    env.insert(
                        variable.clone(),
                        Binding {
                            value,
                            ty: element_ty.clone(),
                        },
                    );
                    match self.exec_block(body, env)? {
                        Flow::Normal | Flow::Continue => {}
                        Flow::Break => break,
                        flow @ Flow::Return(_) => return Ok(flow),
                    }
                }
                Ok(Flow::Normal)
            }
            StmtKind::Protect(body) => {
                if !self.comptime_protect {
                    return Err(ConstError::new(
                        statement.span,
                        "'protect' is not allowed in a comptime flow",
                    ));
                }
                self.exec_block(body, env)
            }
            StmtKind::Region(_) => Err(ConstError::new(
                statement.span,
                "'region' is not allowed in a comptime flow",
            )),
            StmtKind::Unsafe(body) => {
                if !self.comptime_protect {
                    return Err(ConstError::new(
                        statement.span,
                        "'unsafe' is not allowed in a comptime flow",
                    ));
                }
                self.exec_block(body, env)
            }
            StmtKind::Guard { .. } => Err(ConstError::new(
                statement.span,
                "'guard' is not allowed in a comptime flow",
            )),
            StmtKind::Return(value) => {
                let expected = self.current_return.clone();
                let value = match value {
                    Some(value) => {
                        let span = value.span;
                        let mut value = self.eval_expr_env(value, expected.as_ref(), env)?;
                        if let Some(expected) = &expected {
                            value = coerce_to(value, expected, span)?;
                        }
                        value
                    }
                    None => ConstValue::Void,
                };
                Ok(Flow::Return(value))
            }
            StmtKind::Continue => Ok(Flow::Continue),
            StmtKind::Break => Ok(Flow::Break),
            StmtKind::Splice(_) => Err(ConstError::new(
                statement.span,
                "'splice' is not allowed in a comptime flow",
            )),
        }
    }
}

enum Flow {
    Normal,
    Return(ConstValue),
    Continue,
    Break,
}

fn as_bool_value(value: ConstValue, span: Span) -> Result<bool, ConstError> {
    match value {
        ConstValue::Bool(value) => Ok(value),
        _ => Err(ConstError::new(span, "expected a bool compile-time value")),
    }
}

fn parse_int(text: &str, span: Span) -> Result<i128, ConstError> {
    let cleaned = text.replace('_', "");
    let (digits, radix) = if let Some(rest) = cleaned
        .strip_prefix("0x")
        .or_else(|| cleaned.strip_prefix("0X"))
    {
        (rest, 16)
    } else if let Some(rest) = cleaned
        .strip_prefix("0b")
        .or_else(|| cleaned.strip_prefix("0B"))
    {
        (rest, 2)
    } else {
        (cleaned.as_str(), 10)
    };
    i128::from_str_radix(digits, radix)
        .map_err(|_| ConstError::new(span, "integer literal is out of range"))
}

fn parse_float(text: &str, span: Span) -> Result<f64, ConstError> {
    text.replace('_', "")
        .parse::<f64>()
        .map_err(|_| ConstError::new(span, "invalid float literal"))
}

fn eval_binary<'a>(
    eval: &ConstEvaluator<'a>,
    op: BinaryOp,
    left: ConstValue,
    right: ConstValue,
    span: Span,
    expected: Option<&Ty>,
) -> Result<ConstValue, ConstError> {
    match op {
        BinaryOp::Eq => Ok(ConstValue::Bool(values_equal(&left, &right))),
        BinaryOp::Neq => Ok(ConstValue::Bool(!values_equal(&left, &right))),
        BinaryOp::Lt | BinaryOp::Lte | BinaryOp::Gt | BinaryOp::Gte => {
            let ordering = compare_values(eval, &left, &right, span)?;
            let value = match op {
                BinaryOp::Lt => ordering.is_lt(),
                BinaryOp::Lte => ordering.is_le(),
                BinaryOp::Gt => ordering.is_gt(),
                BinaryOp::Gte => ordering.is_ge(),
                _ => unreachable!(),
            };
            Ok(ConstValue::Bool(value))
        }
        _ => numeric_binary(op, left, right, span, expected),
    }
}

fn numeric_binary(
    op: BinaryOp,
    left: ConstValue,
    right: ConstValue,
    span: Span,
    expected: Option<&Ty>,
) -> Result<ConstValue, ConstError> {
    let float_expected = expected.filter(|ty| ty.is_float());
    if float_expected.is_some()
        || matches!(left, ConstValue::Float(_))
        || matches!(right, ConstValue::Float(_))
    {
        let mut a = left
            .as_float()
            .ok_or_else(|| ConstError::new(span, "operator requires numeric operands"))?;
        let mut b = right
            .as_float()
            .ok_or_else(|| ConstError::new(span, "operator requires numeric operands"))?;
        let round = matches!(float_expected, Some(Ty::F32));
        if round {
            a = a as f32 as f64;
            b = b as f32 as f64;
        }
        let mut value = match op {
            BinaryOp::Add => a + b,
            BinaryOp::Sub => a - b,
            BinaryOp::Mul => a * b,
            BinaryOp::Div => {
                if b == 0.0 {
                    return Err(ConstError::new(span, "division by zero"));
                }
                a / b
            }
            BinaryOp::Mod => {
                if b == 0.0 {
                    return Err(ConstError::new(span, "remainder by zero"));
                }
                a % b
            }
            _ => {
                return Err(ConstError::new(
                    span,
                    "bitwise operators require integer operands",
                ));
            }
        };
        if round {
            value = value as f32 as f64;
        }
        return Ok(ConstValue::Float(value));
    }

    let bits = expected.and_then(integer_bits).unwrap_or(128);
    let signed_expected =
        expected.is_some_and(|ty| matches!(ty, Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64));
    let unsigned_expected =
        expected.is_some_and(|ty| matches!(ty, Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64));
    let unsigned = unsigned_expected
        || (!signed_expected
            && (matches!(left, ConstValue::UInt(_)) || matches!(right, ConstValue::UInt(_))));
    if unsigned {
        let a = left
            .as_uint()
            .ok_or_else(|| ConstError::new(span, "unsigned operand is out of range"))?;
        let b = right
            .as_uint()
            .ok_or_else(|| ConstError::new(span, "unsigned operand is out of range"))?;
        let value = match op {
            // Unsigned `+`, `-` and `*` wrap, matching the C backend.
            BinaryOp::Add => a.wrapping_add(b),
            BinaryOp::Sub => a.wrapping_sub(b),
            BinaryOp::Mul => a.wrapping_mul(b),
            BinaryOp::Div => {
                if b == 0 {
                    return Err(ConstError::new(span, "division by zero"));
                }
                mask_int(a / b, bits)
            }
            BinaryOp::Mod => {
                if b == 0 {
                    return Err(ConstError::new(span, "remainder by zero"));
                }
                mask_int(a % b, bits)
            }
            BinaryOp::BitAnd => mask_int(a & b, bits),
            BinaryOp::BitOr => mask_int(a | b, bits),
            BinaryOp::BitXor => mask_int(a ^ b, bits),
            BinaryOp::Shl => {
                if b >= bits as u128 {
                    return Err(ConstError::new(span, "shift count is out of range"));
                }
                mask_int(a.wrapping_shl(b as u32), bits)
            }
            BinaryOp::Shr => {
                if b >= bits as u128 {
                    return Err(ConstError::new(span, "shift count is out of range"));
                }
                mask_int(a >> b, bits)
            }
            _ => {
                return Err(ConstError::new(span, "operator requires numeric operands"));
            }
        };
        return Ok(ConstValue::UInt(mask_int(value, bits)));
    }

    let a = left
        .as_int()
        .ok_or_else(|| ConstError::new(span, "operator requires numeric operands"))?;
    let b = right
        .as_int()
        .ok_or_else(|| ConstError::new(span, "operator requires numeric operands"))?;
    let value = match op {
        BinaryOp::Add => a.checked_add(b),
        BinaryOp::Sub => a.checked_sub(b),
        BinaryOp::Mul => a.checked_mul(b),
        BinaryOp::Div => {
            if b == 0 {
                return Err(ConstError::new(span, "division by zero"));
            }
            a.checked_div(b)
        }
        BinaryOp::Mod => {
            if b == 0 {
                return Err(ConstError::new(span, "remainder by zero"));
            }
            a.checked_rem(b)
        }
        BinaryOp::BitAnd => Some(a & b),
        BinaryOp::BitOr => Some(a | b),
        BinaryOp::BitXor => Some(a ^ b),
        BinaryOp::Shl => {
            if !(0..bits as i128).contains(&b) {
                return Err(ConstError::new(span, "shift count is out of range"));
            }
            Some(a.wrapping_shl(b as u32))
        }
        BinaryOp::Shr => {
            if !(0..bits as i128).contains(&b) {
                return Err(ConstError::new(span, "shift count is out of range"));
            }
            Some(a >> b)
        }
        _ => {
            return Err(ConstError::new(span, "operator requires numeric operands"));
        }
    }
    .ok_or_else(|| ConstError::new(span, "integer overflow in comptime expression"))?;
    let value = if matches!(
        op,
        BinaryOp::Add | BinaryOp::Sub | BinaryOp::Mul | BinaryOp::Div | BinaryOp::Mod
    ) {
        check_signed_range(value, bits, span)?
    } else {
        wrap_int(value, bits)
    };
    Ok(ConstValue::Int(value))
}

/// Fit a unary arithmetic result to the expected type, rejecting the overflow
/// that the runtime would trap on.
fn fit_result(
    value: ConstValue,
    expected: Option<&Ty>,
    span: Span,
) -> Result<ConstValue, ConstError> {
    fit_result_impl(value, expected, span, false)
}

/// Fit a bitwise result, which wraps to the expected width instead of trapping.
fn fit_bitwise_result(
    value: ConstValue,
    expected: Option<&Ty>,
    span: Span,
) -> Result<ConstValue, ConstError> {
    fit_result_impl(value, expected, span, true)
}

fn fit_result_impl(
    value: ConstValue,
    expected: Option<&Ty>,
    span: Span,
    wrap: bool,
) -> Result<ConstValue, ConstError> {
    let Some(expected) = expected else {
        return Ok(value);
    };
    match expected {
        Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64 => {
            let bits = integer_bits(expected).expect("signed integer width");
            match value {
                ConstValue::Int(value) => {
                    let value = if wrap {
                        wrap_int(value, bits)
                    } else {
                        check_signed_range(value, bits, span)?
                    };
                    Ok(ConstValue::Int(value))
                }
                other => Ok(other),
            }
        }
        Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64 => {
            let bits = integer_bits(expected).expect("unsigned integer width");
            match value {
                ConstValue::UInt(value) => Ok(ConstValue::UInt(mask_int(value, bits))),
                ConstValue::Int(value) => Ok(ConstValue::UInt(mask_int(value as u128, bits))),
                other => Ok(other),
            }
        }
        Ty::F32 => match value {
            ConstValue::Float(value) => Ok(ConstValue::Float(value as f32 as f64)),
            other => Ok(other),
        },
        _ => Ok(value),
    }
}

fn check_signed_range(value: i128, bits: u32, span: Span) -> Result<i128, ConstError> {
    if bits >= 128 {
        return Ok(value);
    }
    let min = -(1i128 << (bits - 1));
    let max = (1i128 << (bits - 1)) - 1;
    if value < min || value > max {
        return Err(ConstError::new(
            span,
            "integer overflow in comptime expression",
        ));
    }
    Ok(value)
}

fn apply_assign(
    op: AssignOp,
    left: ConstValue,
    right: ConstValue,
    span: Span,
    expected: Option<&Ty>,
) -> Result<ConstValue, ConstError> {
    let binary = match op {
        AssignOp::Assign => return Ok(right),
        AssignOp::Add => BinaryOp::Add,
        AssignOp::Sub => BinaryOp::Sub,
        AssignOp::Mul => BinaryOp::Mul,
        AssignOp::Div => BinaryOp::Div,
        AssignOp::Mod => BinaryOp::Mod,
        AssignOp::BitAnd => BinaryOp::BitAnd,
        AssignOp::BitOr => BinaryOp::BitOr,
        AssignOp::BitXor => BinaryOp::BitXor,
        AssignOp::Shl => BinaryOp::Shl,
        AssignOp::Shr => BinaryOp::Shr,
    };
    numeric_binary(binary, left, right, span, expected)
}

fn values_equal(left: &ConstValue, right: &ConstValue) -> bool {
    match (left, right) {
        (ConstValue::Bool(a), ConstValue::Bool(b)) => a == b,
        (ConstValue::String(a), ConstValue::String(b))
        | (ConstValue::CStr(a), ConstValue::CStr(b))
        | (ConstValue::String(a), ConstValue::CStr(b))
        | (ConstValue::CStr(a), ConstValue::String(b)) => a == b,
        (ConstValue::Slice { values: a, .. }, ConstValue::Slice { values: b, .. })
        | (ConstValue::Array { values: a, .. }, ConstValue::Array { values: b, .. }) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|(left, right)| values_equal(left, right))
        }
        (ConstValue::Shape { fields: a, .. }, ConstValue::Shape { fields: b, .. }) => {
            a.len() == b.len()
                && a.iter()
                    .zip(b.iter())
                    .all(|((name_a, value_a), (name_b, value_b))| {
                        name_a == name_b && values_equal(value_a, value_b)
                    })
        }
        (
            ConstValue::Mark {
                name: name_a,
                variant: variant_a,
            },
            ConstValue::Mark {
                name: name_b,
                variant: variant_b,
            },
        ) => name_a == name_b && variant_a == variant_b,
        (
            ConstValue::Choice {
                name: name_a,
                variant: variant_a,
                payload: payload_a,
            },
            ConstValue::Choice {
                name: name_b,
                variant: variant_b,
                payload: payload_b,
            },
        ) => name_a == name_b && variant_a == variant_b && values_equal(payload_a, payload_b),
        _ => {
            if let (Some(a), Some(b)) = (left.as_float(), right.as_float()) {
                a == b
            } else {
                false
            }
        }
    }
}

fn compare_values<'a>(
    eval: &ConstEvaluator<'a>,
    left: &ConstValue,
    right: &ConstValue,
    span: Span,
) -> Result<std::cmp::Ordering, ConstError> {
    // Comparação direta de inteiros primeiro, para evitar perda de precisão
    // via f64 para inteiros acima de 2^53.
    if let (Some(a), Some(b)) = (left.as_int(), right.as_int()) {
        return Ok(a.cmp(&b));
    }
    if let (Some(a), Some(b)) = (left.as_uint(), right.as_uint()) {
        return Ok(a.cmp(&b));
    }
    if let (Some(a), Some(b)) = (left.as_float(), right.as_float()) {
        return a
            .partial_cmp(&b)
            .ok_or_else(|| ConstError::new(span, "cannot compare NaN at compile time"));
    }
    if let (ConstValue::Bool(a), ConstValue::Bool(b)) = (left, right) {
        return Ok(a.cmp(b));
    }
    if let (ConstValue::Char(a), ConstValue::Char(b)) = (left, right) {
        return Ok(a.cmp(b));
    }
    // Strings / cstr: byte-wise lexicographic order.
    match (left, right) {
        (ConstValue::String(a), ConstValue::String(b))
        | (ConstValue::CStr(a), ConstValue::CStr(b)) => {
            return Ok(a.as_bytes().cmp(b.as_bytes()));
        }
        _ => {}
    }
    // Marks: variant declaration order.
    if let (
        ConstValue::Mark {
            name: na,
            variant: va,
        },
        ConstValue::Mark {
            name: nb,
            variant: vb,
        },
    ) = (left, right)
    {
        if na != nb {
            return Err(ConstError::new(
                span,
                "comparison requires values of the same type",
            ));
        }
        let decl = eval
            .marks
            .get(na.as_str())
            .ok_or_else(|| ConstError::new(span, format!("unknown mark '{na}'")))?;
        let ia = decl
            .variants
            .iter()
            .position(|v| v.name == *va)
            .ok_or_else(|| ConstError::new(span, format!("unknown variant '{va}'")))?;
        let ib = decl
            .variants
            .iter()
            .position(|v| v.name == *vb)
            .ok_or_else(|| ConstError::new(span, format!("unknown variant '{vb}'")))?;
        return Ok(ia.cmp(&ib));
    }
    // Choices: active variant first, then payload.
    if let (
        ConstValue::Choice {
            name: na,
            variant: va,
            payload: pa,
        },
        ConstValue::Choice {
            name: nb,
            variant: vb,
            payload: pb,
        },
    ) = (left, right)
    {
        if na != nb {
            return Err(ConstError::new(
                span,
                "comparison requires values of the same type",
            ));
        }
        let decl = eval
            .choices
            .get(na.as_str())
            .ok_or_else(|| ConstError::new(span, format!("unknown choice '{na}'")))?;
        let ia = decl
            .variants
            .iter()
            .position(|v| v.name == *va)
            .ok_or_else(|| ConstError::new(span, format!("unknown variant '{va}'")))?;
        let ib = decl
            .variants
            .iter()
            .position(|v| v.name == *vb)
            .ok_or_else(|| ConstError::new(span, format!("unknown variant '{vb}'")))?;
        if ia != ib {
            return Ok(ia.cmp(&ib));
        }
        return compare_values(eval, pa, pb, span);
    }
    // Shapes: field-by-field in declaration order.
    if let (
        ConstValue::Shape {
            name: na,
            fields: fa,
        },
        ConstValue::Shape {
            name: nb,
            fields: fb,
        },
    ) = (left, right)
    {
        if na != nb {
            return Err(ConstError::new(
                span,
                "comparison requires values of the same type",
            ));
        }
        let n = fa.len().min(fb.len());
        for i in 0..n {
            let ord = compare_values(eval, &fa[i].1, &fb[i].1, span)?;
            if ord != std::cmp::Ordering::Equal {
                return Ok(ord);
            }
        }
        return Ok(fa.len().cmp(&fb.len()));
    }
    // Arrays: element-by-element, fixed length.
    if let (
        ConstValue::Array {
            element: ea,
            values: va,
        },
        ConstValue::Array {
            element: eb,
            values: vb,
        },
    ) = (left, right)
    {
        if ea != eb {
            return Err(ConstError::new(
                span,
                "comparison requires values of the same type",
            ));
        }
        for (a, b) in va.iter().zip(vb.iter()) {
            let ord = compare_values(eval, a, b, span)?;
            if ord != std::cmp::Ordering::Equal {
                return Ok(ord);
            }
        }
        return Ok(va.len().cmp(&vb.len()));
    }
    // Slices: length first, then elements.
    if let (
        ConstValue::Slice {
            element: ea,
            values: va,
        },
        ConstValue::Slice {
            element: eb,
            values: vb,
        },
    ) = (left, right)
    {
        if ea != eb {
            return Err(ConstError::new(
                span,
                "comparison requires values of the same type",
            ));
        }
        if va.len() != vb.len() {
            return Ok(va.len().cmp(&vb.len()));
        }
        for (a, b) in va.iter().zip(vb.iter()) {
            let ord = compare_values(eval, a, b, span)?;
            if ord != std::cmp::Ordering::Equal {
                return Ok(ord);
            }
        }
        return Ok(std::cmp::Ordering::Equal);
    }
    Err(ConstError::new(
        span,
        "comparison requires numeric compile-time values",
    ))
}

/// Explicit cast (`as`): truncate integers to the target width.
fn convert_to(value: ConstValue, target: &Ty, span: Span) -> Result<ConstValue, ConstError> {
    convert_impl(value, target, span, false)
}

/// Implicit assignment coercion: require the value to fit, like runtime
/// arithmetic that traps instead of wrapping.
fn coerce_to(value: ConstValue, target: &Ty, span: Span) -> Result<ConstValue, ConstError> {
    convert_impl(value, target, span, true)
}

fn convert_impl(
    value: ConstValue,
    target: &Ty,
    span: Span,
    checked: bool,
) -> Result<ConstValue, ConstError> {
    match target {
        Ty::I8 | Ty::I16 | Ty::I32 | Ty::I64 => {
            let bits = integer_bits(target).unwrap_or(64);
            let raw = match &value {
                ConstValue::Int(value) => *value,
                ConstValue::UInt(value) => i128::try_from(*value).map_err(|_| {
                    ConstError::new(span, format!("integer value is out of range for {target}"))
                })?,
                ConstValue::Float(value) => *value as i128,
                _ => {
                    return Err(ConstError::new(span, "expected an integer value"));
                }
            };
            if checked {
                let min = -(1i128 << (bits - 1));
                let max = (1i128 << (bits - 1)) - 1;
                if raw < min || raw > max {
                    return Err(ConstError::new(
                        span,
                        format!(
                            "integer overflow in comptime expression: value does not fit in {target}"
                        ),
                    ));
                }
                Ok(ConstValue::Int(raw))
            } else {
                Ok(ConstValue::Int(wrap_int(raw, bits)))
            }
        }
        Ty::U8 | Ty::U16 | Ty::U32 | Ty::U64 => {
            let bits = integer_bits(target).unwrap_or(64);
            let raw = match &value {
                ConstValue::UInt(value) => *value,
                ConstValue::Int(value) => {
                    if *value < 0 {
                        return Err(ConstError::new(
                            span,
                            format!(
                                "integer overflow in comptime expression: value does not fit in {target}"
                            ),
                        ));
                    }
                    *value as u128
                }
                ConstValue::Float(value) => {
                    if *value < 0.0 {
                        return Err(ConstError::new(
                            span,
                            format!(
                                "integer overflow in comptime expression: value does not fit in {target}"
                            ),
                        ));
                    }
                    *value as u128
                }
                _ => {
                    return Err(ConstError::new(span, "expected an integer value"));
                }
            };
            if checked {
                let max = if bits >= 128 {
                    u128::MAX
                } else {
                    (1u128 << bits) - 1
                };
                if raw > max {
                    return Err(ConstError::new(
                        span,
                        format!(
                            "integer overflow in comptime expression: value does not fit in {target}"
                        ),
                    ));
                }
            }
            Ok(ConstValue::UInt(mask_int(raw, bits)))
        }
        Ty::F32 => value
            .as_float()
            .map(|value| ConstValue::Float(value as f32 as f64))
            .ok_or_else(|| ConstError::new(span, "expected a numeric value")),
        Ty::F64 => value
            .as_float()
            .map(ConstValue::Float)
            .ok_or_else(|| ConstError::new(span, "expected a numeric value")),
        Ty::Bool => match value {
            ConstValue::Bool(value) => Ok(ConstValue::Bool(value)),
            ConstValue::Int(value) => Ok(ConstValue::Bool(value != 0)),
            ConstValue::UInt(value) => Ok(ConstValue::Bool(value != 0)),
            _ => Err(ConstError::new(span, "expected a bool value")),
        },
        Ty::CStr => match value {
            ConstValue::String(text) | ConstValue::CStr(text) => Ok(ConstValue::CStr(text)),
            _ => Err(ConstError::new(span, "expected a string value")),
        },
        Ty::Mark(expected) => match value {
            ConstValue::Mark { name, variant } if *name == *expected => {
                Ok(ConstValue::Mark { name, variant })
            }
            ConstValue::Mark { name, .. } => Err(ConstError::new(
                span,
                format!("expected a value of mark '{expected}', found '{name}'"),
            )),
            _ => Err(ConstError::new(
                span,
                format!("expected a compile-time value of mark '{expected}'"),
            )),
        },
        Ty::Choice(expected) => match value {
            ConstValue::Choice {
                name,
                variant,
                payload,
            } if *name == *expected => Ok(ConstValue::Choice {
                name,
                variant,
                payload,
            }),
            ConstValue::Choice { name, .. } => Err(ConstError::new(
                span,
                format!("expected a value of choice '{expected}', found '{name}'"),
            )),
            _ => Err(ConstError::new(
                span,
                format!("expected a compile-time value of choice '{expected}'"),
            )),
        },
        Ty::Code => match value {
            ConstValue::Code(block) => Ok(ConstValue::Code(block)),
            _ => Err(ConstError::new(span, "expected a compile-time Code value")),
        },
        Ty::Array(expected_element, expected_size) => match &value {
            ConstValue::Array { values, .. } => {
                if values.len() as u64 != *expected_size {
                    return Err(ConstError::new(
                        span,
                        format!(
                            "array value has {} elements, but array type requires {}",
                            values.len(),
                            expected_size
                        ),
                    ));
                }
                let values = values
                    .clone()
                    .into_iter()
                    .map(|item| convert_impl(item, expected_element, span, checked))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(ConstValue::Array {
                    element: (**expected_element).clone(),
                    values,
                })
            }
            _ => Err(ConstError::new(span, "expected an array value")),
        },
        Ty::Slice(_) => Ok(value),
        Ty::Named(_) => Ok(value),
        _ => Err(ConstError::new(span, "unsupported compile-time conversion")),
    }
}

fn integer_bits(ty: &Ty) -> Option<u32> {
    match ty {
        Ty::I8 | Ty::U8 => Some(8),
        Ty::I16 | Ty::U16 => Some(16),
        Ty::I32 | Ty::U32 => Some(32),
        Ty::I64 | Ty::U64 => Some(64),
        _ => None,
    }
}

fn mask_int(value: u128, bits: u32) -> u128 {
    if bits >= 128 {
        value
    } else {
        value & ((1u128 << bits) - 1)
    }
}

fn wrap_int(value: i128, bits: u32) -> i128 {
    if bits >= 128 {
        return value;
    }
    let masked = mask_int(value as u128, bits);
    let sign = 1u128 << (bits - 1);
    if masked & sign != 0 {
        (masked as i128) - (1i128 << bits)
    } else {
        masked as i128
    }
}

// ------------------------------------------------------------------
// Purity and compile-time validation
// ------------------------------------------------------------------

const PURE_INTRINSICS: &[&str] = &["len", "sqrt", "floor", "ceil", "fabs", "pow", "fmod"];

/// Check that every `comptime flow` body is pure: no `alloc`, no `protect`, no
/// I/O, no mutation of globals, and only calls to other pure comptime flows or
/// the math intrinsics.
pub fn validate_comptime_functions(program: &Program) -> Vec<ConstError> {
    let mut errors = Vec::new();
    let globals = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Global(decl) => Some(decl.name.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let choices = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Choice(decl) => Some(decl.name.as_str()),
            _ => None,
        })
        .collect::<HashSet<_>>();
    let comptime_functions = function_names(program, true);
    let all_functions = function_names(program, false);

    for item in &program.items {
        let Item::Function(decl) = item else {
            continue;
        };
        if !decl.comptime {
            continue;
        }
        validate_block(
            &decl.body,
            &globals,
            &choices,
            &comptime_functions,
            &all_functions,
            decl.comptime_protect,
            &mut errors,
        );
    }
    errors
}

/// Evaluate every `comptime expr` in function bodies and interface defaults.
/// Global initializers are covered by [`ConstEvaluator::eval_global`].
pub fn check_comptime_expressions(program: &Program) -> Vec<ConstError> {
    let mut evaluator = ConstEvaluator::new(program);
    for item in &program.items {
        if let Item::Global(decl) = item {
            let _ = evaluator.eval_global(decl);
        }
    }

    let mut errors = Vec::new();
    for item in &program.items {
        match item {
            Item::Interface(decl) => {
                for field in &decl.fields {
                    if let Some(default) = &field.default {
                        check_expr_comptime(default, &mut evaluator, &mut errors);
                    }
                }
            }
            Item::Function(decl) => {
                evaluator.comptime_protect = decl.comptime_protect;
                check_block_comptime(&decl.body, &mut evaluator, &mut errors);
                evaluator.comptime_protect = false;
            }
            _ => {}
        }
    }
    errors
}

fn function_names(program: &Program, only_comptime: bool) -> HashSet<&str> {
    program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Function(decl) if !only_comptime || decl.comptime => Some(decl.name.as_str()),
            _ => None,
        })
        .collect()
}

fn validate_block(
    block: &Block,
    globals: &HashSet<&str>,
    choices: &HashSet<&str>,
    comptime_functions: &HashSet<&str>,
    all_functions: &HashSet<&str>,
    allow_arena: bool,
    errors: &mut Vec<ConstError>,
) {
    for statement in &block.statements {
        validate_statement(
            statement,
            globals,
            choices,
            comptime_functions,
            all_functions,
            allow_arena,
            errors,
        );
    }
}

fn validate_statement(
    statement: &Stmt,
    globals: &HashSet<&str>,
    choices: &HashSet<&str>,
    comptime_functions: &HashSet<&str>,
    all_functions: &HashSet<&str>,
    allow_arena: bool,
    errors: &mut Vec<ConstError>,
) {
    match &statement.kind {
        StmtKind::Let { value, .. } => {
            if let Some(value) = value {
                validate_expr(
                    value,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        StmtKind::Assign { target, value, .. } => {
            if let Some(root) = place_root(target)
                && globals.contains(root.as_str())
            {
                errors.push(ConstError::new(
                    target.span,
                    "a comptime flow cannot mutate a global",
                ));
            }
            validate_expr(
                target,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_expr(
                value,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
        }
        StmtKind::Expr(expr) => {
            validate_expr(
                expr,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
        }
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            validate_expr(
                condition,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_block(
                then_block,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            match else_branch {
                Some(ElseBranch::Block(block)) => validate_block(
                    block,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                ),
                Some(ElseBranch::If(inner)) => validate_statement(
                    inner,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                ),
                None => {}
            }
        }
        StmtKind::While { condition, body } => {
            validate_expr(
                condition,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_block(
                body,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
        }
        StmtKind::ForRange {
            start, end, body, ..
        } => {
            validate_expr(
                start,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_expr(
                end,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_block(
                body,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
        }
        StmtKind::ForEach {
            direction,
            iterable,
            body,
            ..
        } => {
            if *direction != Direction::In {
                errors.push(ConstError::new(
                    statement.span,
                    "a comptime flow can only use '<-' iteration",
                ));
            }
            validate_expr(
                iterable,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_block(
                body,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
        }
        StmtKind::Protect(block) => {
            if !allow_arena {
                errors.push(ConstError::new(
                    statement.span,
                    "'protect' is not allowed in a comptime flow",
                ));
            } else {
                validate_block(
                    block,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        StmtKind::Region(_) => errors.push(ConstError::new(
            statement.span,
            "'region' is not allowed in a comptime flow",
        )),
        StmtKind::Unsafe(block) => {
            if !allow_arena {
                errors.push(ConstError::new(
                    statement.span,
                    "'unsafe' is not allowed in a comptime flow",
                ));
            } else {
                validate_block(
                    block,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        StmtKind::Guard { .. } => errors.push(ConstError::new(
            statement.span,
            "'guard' is not allowed in a comptime flow",
        )),
        StmtKind::Splice(expr) => validate_expr(
            expr,
            globals,
            choices,
            comptime_functions,
            all_functions,
            allow_arena,
            errors,
        ),
        StmtKind::Return(value) => {
            if let Some(value) = value {
                validate_expr(
                    value,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        StmtKind::Continue | StmtKind::Break => {}
    }
}

#[allow(clippy::only_used_in_recursion)]
fn validate_expr(
    expr: &Expr,
    globals: &HashSet<&str>,
    choices: &HashSet<&str>,
    comptime_functions: &HashSet<&str>,
    all_functions: &HashSet<&str>,
    allow_arena: bool,
    errors: &mut Vec<ConstError>,
) {
    match &expr.kind {
        ExprKind::GenericType { .. } => {}
        ExprKind::Alloc { target, count, .. } => {
            if !allow_arena {
                errors.push(ConstError::new(
                    expr.span,
                    "'alloc' is not allowed in a comptime flow",
                ));
            } else {
                validate_expr(
                    target,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
                validate_expr(
                    count,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        ExprKind::Call { callee, args, .. } => {
            let constructor = match &callee.kind {
                ExprKind::Member { base, .. } => matches!(
                    &base.kind,
                    ExprKind::Ident(name) if choices.contains(name.as_str())
                ),
                _ => false,
            };
            if constructor {
                // Choice constructors are pure value expressions.
            } else if let ExprKind::Ident(name) = &callee.kind {
                if !PURE_INTRINSICS.contains(&name.as_str())
                    && !comptime_functions.contains(name.as_str())
                {
                    let detail = if all_functions.contains(name.as_str()) {
                        format!("flow '{name}' is not declared 'comptime'")
                    } else {
                        format!("call to '{name}' is not allowed in a comptime flow")
                    };
                    errors.push(ConstError::new(expr.span, detail));
                }
            } else {
                errors.push(ConstError::new(
                    expr.span,
                    "only named flows can be called in a comptime flow",
                ));
            }
            for arg in args {
                validate_expr(
                    &arg.value,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        ExprKind::Unary { operand, .. } => validate_expr(
            operand,
            globals,
            choices,
            comptime_functions,
            all_functions,
            allow_arena,
            errors,
        ),
        ExprKind::Binary { left, right, .. } => {
            validate_expr(
                left,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_expr(
                right,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
        }
        ExprKind::Cast { expr, .. } | ExprKind::Move(expr) | ExprKind::Copy(expr) | ExprKind::Await(expr) => validate_expr(
            expr,
            globals,
            choices,
            comptime_functions,
            all_functions,
            allow_arena,
            errors,
        ),
        ExprKind::Comptime(inner) => validate_expr(
            inner,
            globals,
            choices,
            comptime_functions,
            all_functions,
            allow_arena,
            errors,
        ),
        ExprKind::SliceLiteral { elements, .. } => {
            for element in elements {
                validate_expr(
                    element,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        ExprKind::InterfaceLiteral { fields, .. } => {
            for field in fields {
                validate_expr(
                    &field.value,
                    globals,
                    choices,
                    comptime_functions,
                    all_functions,
                    allow_arena,
                    errors,
                );
            }
        }
        ExprKind::Member { base, .. } => validate_expr(
            base,
            globals,
            choices,
            comptime_functions,
            all_functions,
            allow_arena,
            errors,
        ),
        ExprKind::Index { base, index } => {
            validate_expr(
                base,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
            validate_expr(
                index,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            );
        }
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => validate_expr(
                value,
                globals,
                choices,
                comptime_functions,
                all_functions,
                allow_arena,
                errors,
            ),
            ArrayLiteralKind::Explicit(elements) => {
                for element in elements {
                    validate_expr(
                        element,
                        globals,
                        choices,
                        comptime_functions,
                        all_functions,
                        allow_arena,
                        errors,
                    );
                }
            }
        },
        // Quoted statements are code data, not executed by the comptime flow.
        ExprKind::Quote(_) => {}
        ExprKind::Unquote(inner) => validate_expr(
            inner,
            globals,
            choices,
            comptime_functions,
            all_functions,
            allow_arena,
            errors,
        ),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::String(_)
        | ExprKind::Ident(_) => {}
    }
}

fn check_block_comptime(
    block: &Block,
    evaluator: &mut ConstEvaluator<'_>,
    errors: &mut Vec<ConstError>,
) {
    for statement in &block.statements {
        match &statement.kind {
            StmtKind::Let { value, .. } => {
                if let Some(value) = value {
                    check_expr_comptime(value, evaluator, errors);
                }
            }
            StmtKind::Assign { target, value, .. } => {
                check_expr_comptime(target, evaluator, errors);
                check_expr_comptime(value, evaluator, errors);
            }
            StmtKind::Expr(expr) => check_expr_comptime(expr, evaluator, errors),
            StmtKind::Splice(expr) => check_expr_comptime(expr, evaluator, errors),
            StmtKind::If {
                condition,
                then_block,
                else_branch,
            } => {
                check_expr_comptime(condition, evaluator, errors);
                check_block_comptime(then_block, evaluator, errors);
                match else_branch {
                    Some(ElseBranch::Block(block)) => {
                        check_block_comptime(block, evaluator, errors)
                    }
                    Some(ElseBranch::If(inner)) => {
                        check_statement_comptime(inner, evaluator, errors)
                    }
                    None => {}
                }
            }
            StmtKind::While { condition, body } => {
                check_expr_comptime(condition, evaluator, errors);
                check_block_comptime(body, evaluator, errors);
            }
            StmtKind::ForRange {
                start, end, body, ..
            } => {
                check_expr_comptime(start, evaluator, errors);
                check_expr_comptime(end, evaluator, errors);
                check_block_comptime(body, evaluator, errors);
            }
            StmtKind::ForEach { iterable, body, .. } => {
                check_expr_comptime(iterable, evaluator, errors);
                check_block_comptime(body, evaluator, errors);
            }
            StmtKind::Protect(block) => check_block_comptime(block, evaluator, errors),
            StmtKind::Region(block) => check_block_comptime(block, evaluator, errors),
            StmtKind::Unsafe(block) => check_block_comptime(block, evaluator, errors),
            StmtKind::Guard { value, body, .. } => {
                check_expr_comptime(value, evaluator, errors);
                check_block_comptime(body, evaluator, errors);
            }
            StmtKind::Return(value) => {
                if let Some(value) = value {
                    check_expr_comptime(value, evaluator, errors);
                }
            }
            StmtKind::Continue | StmtKind::Break => {}
        }
    }
}

fn check_statement_comptime(
    statement: &Stmt,
    evaluator: &mut ConstEvaluator<'_>,
    errors: &mut Vec<ConstError>,
) {
    let block = Block {
        statements: vec![statement.clone()],
        open_line: statement.span.line,
        close_line: statement.span.line,
    };
    check_block_comptime(&block, evaluator, errors);
}

fn check_expr_comptime(
    expr: &Expr,
    evaluator: &mut ConstEvaluator<'_>,
    errors: &mut Vec<ConstError>,
) {
    if let ExprKind::Comptime(inner) = &expr.kind {
        if let Err(error) = evaluator.eval_expr(inner, None) {
            errors.push(error);
        }
        return;
    }
    match &expr.kind {
        ExprKind::GenericType { .. } => {}
        ExprKind::Await(inner) => check_expr_comptime(inner, evaluator, errors),
        ExprKind::SliceLiteral { elements, .. } => {
            for element in elements {
                check_expr_comptime(element, evaluator, errors);
            }
        }
        ExprKind::InterfaceLiteral { fields, .. } => {
            for field in fields {
                check_expr_comptime(&field.value, evaluator, errors);
            }
        }
        ExprKind::Unary { operand, .. }
        | ExprKind::Cast { expr: operand, .. }
        | ExprKind::Move(operand)
        | ExprKind::Copy(operand) => check_expr_comptime(operand, evaluator, errors),
        ExprKind::Binary { left, right, .. } => {
            check_expr_comptime(left, evaluator, errors);
            check_expr_comptime(right, evaluator, errors);
        }
        ExprKind::Call { callee, args, .. } => {
            check_expr_comptime(callee, evaluator, errors);
            for arg in args {
                check_expr_comptime(&arg.value, evaluator, errors);
            }
        }
        ExprKind::Alloc { target, count, .. } => {
            check_expr_comptime(target, evaluator, errors);
            check_expr_comptime(count, evaluator, errors);
        }
        ExprKind::Member { base, .. } => check_expr_comptime(base, evaluator, errors),
        ExprKind::Index { base, index } => {
            check_expr_comptime(base, evaluator, errors);
            check_expr_comptime(index, evaluator, errors);
        }
        ExprKind::Comptime(inner) => check_expr_comptime(inner, evaluator, errors),
        ExprKind::ArrayLiteral { kind, .. } => match kind {
            ArrayLiteralKind::Repeated(value, _) => check_expr_comptime(value, evaluator, errors),
            ArrayLiteralKind::Explicit(elements) => {
                for element in elements {
                    check_expr_comptime(element, evaluator, errors);
                }
            }
        },
        ExprKind::Quote(_) => {}
        ExprKind::Unquote(inner) => check_expr_comptime(inner, evaluator, errors),
        ExprKind::Int(_)
        | ExprKind::Float(_)
        | ExprKind::Bool(_)
        | ExprKind::Char(_)
        | ExprKind::String(_)
        | ExprKind::Ident(_) => {}
    }
}

/// Evaluate a constant integer expression. Returns None if not a constant.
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

fn place_root(expr: &Expr) -> Option<String> {
    match &expr.kind {
        ExprKind::Ident(name) => Some(name.clone()),
        ExprKind::Member { base, .. } => place_root(base),
        ExprKind::Index { base, .. } => place_root(base),
        _ => None,
    }
}

/// Whether `actual` can initialize a global declared as `expected`.
pub fn compatible_constant(expected: &Ty, actual: &Ty) -> bool {
    types::assignable(expected, actual)
}
