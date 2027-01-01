//! Semantic types for Loi.
//!
//! The parser represents types syntactically as [`crate::ast::Type`]. This
//! module provides the resolved semantic type used by the type checker.
//!
//! Unsuffixed literals get provisional types ([`Ty::IntLiteral`] and
//! [`Ty::FloatLiteral`]) so they can coerce to a surrounding numeric type.
//! They are concretized (to `i32` / `f64`) when stored without a declared type.

use std::fmt;

/// A resolved Loi type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ty {
    I8,
    I16,
    I32,
    I64,
    U8,
    U16,
    U32,
    U64,
    F32,
    F64,
    Bool,
    /// A user-declared `shape`.
    Named(String),
    /// A user-declared `mark`: a finite, payload-free tag set. It is a scalar.
    Mark(String),
    /// A user-declared `choice`: a tagged union with one payload per variant.
    /// It is a composite value and follows the ownership rules of shapes.
    Choice(String),
    /// A foreign handle declared with `opaque Name`.
    Opaque(String),
    /// A C callback function pointer. The plain `callback` type is the fixed
    /// signature `int32_t (*)(int32_t, int32_t)`; `callback(T, ...) => R` names
    /// other signatures. Constructed with `callback(flow)` from a non-extern
    /// Loi flow with the same signature. Values are copyable but cannot be
    /// called or dereferenced from Loi.
    Callback(CallbackSig),
    /// A NUL-terminated C string handle. Constructed from a string literal or
    /// returned by an `extern flow`; never inspected in Loi.
    CStr,
    /// A raw pointer to `T`, written `ptr<T>`. Pointer values are nullable,
    /// copyable addresses. Creating, dereferencing and offsetting one requires
    /// an `unsafe` block (or `protect`), exactly like `alloc`.
    Ptr(Box<Ty>),
    /// A running async task whose result has type `T`, produced by calling an
    /// `async flow` and consumed by `await`.
    Task(Box<Ty>),
    /// A slice type, written `[T]`.
    Slice(Box<Ty>),
    /// A fixed-size array type, written `[T; N]`.
    Array(Box<Ty>, u64),
    /// The type of an unsuffixed integer literal before coercion.
    IntLiteral,
    /// The type of an unsuffixed float literal before coercion.
    FloatLiteral,
    /// A comptime-only block of Loi statements produced by `quote`.
    Code,
    /// The result type of a function with no `-> T`.
    Void,
    /// The never type `!`: a flow that diverges (panics, loops forever) and
    /// never returns to its caller. Written `!` in surface syntax.
    Never,
    /// Placeholder used after a diagnostic to avoid cascading errors.
    Error,
}

/// The C signature carried by a [`Ty::Callback`].
///
/// The fixed `(i32, i32) => i32` signature keeps the historical spelling
/// `callback` in diagnostics and the historical C typedef `LoiCallback`. Other
/// signatures get a structural display and a distinct, guarded C typedef.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct CallbackSig {
    pub params: Vec<Ty>,
    pub result: Box<Ty>,
}

impl CallbackSig {
    /// The original ABI: `int32_t (*)(int32_t, int32_t)`.
    pub fn fixed() -> Self {
        Self {
            params: vec![Ty::I32, Ty::I32],
            result: Box::new(Ty::I32),
        }
    }

    pub fn is_fixed(&self) -> bool {
        self.params == [Ty::I32, Ty::I32] && *self.result == Ty::I32
    }

    /// A stable structural key used to name the generated C typedef.
    pub fn key(&self) -> String {
        let mut parts: Vec<String> = self.params.iter().map(callback_key_part).collect();
        parts.push(callback_key_part(&self.result));
        format!("{}_{}", self.params.len(), parts.join("_"))
    }

    /// The C typedef name. The fixed signature keeps the existing public name.
    pub fn c_name(&self) -> String {
        if self.is_fixed() {
            "LoiCallback".to_string()
        } else {
            format!("LoiCallback_{}", self.key())
        }
    }

    /// The include guard for the generated typedef.
    pub fn c_guard(&self) -> String {
        format!("{}_DEFINED", self.c_name().to_ascii_uppercase())
    }

    /// Source-like rendering that expands nested callback aliases.
    pub fn display(&self) -> String {
        let params = self
            .params
            .iter()
            .map(callback_key_display)
            .collect::<Vec<_>>()
            .join(", ");
        format!(
            "callback({params}) => {}",
            callback_key_display(&self.result)
        )
    }
}

fn callback_key_part(ty: &Ty) -> String {
    match ty {
        Ty::I8 => "i8".to_string(),
        Ty::I16 => "i16".to_string(),
        Ty::I32 => "i32".to_string(),
        Ty::I64 => "i64".to_string(),
        Ty::U8 => "u8".to_string(),
        Ty::U16 => "u16".to_string(),
        Ty::U32 => "u32".to_string(),
        Ty::U64 => "u64".to_string(),
        Ty::F32 => "f32".to_string(),
        Ty::F64 => "f64".to_string(),
        Ty::Bool => "bool".to_string(),
        Ty::Named(name) => format!("shape_{}", callback_key_name(name)),
        Ty::Mark(name) => format!("mark_{}", callback_key_name(name)),
        Ty::Choice(name) => format!("choice_{}", callback_key_name(name)),
        Ty::Opaque(name) => format!("opaque_{}", callback_key_name(name)),
        Ty::Callback(sig) => format!("callback_{}", sig.key()),
        Ty::CStr => "cstr".to_string(),
        Ty::Ptr(inner) => format!("ptr_{}", callback_key_part(inner)),
        Ty::Task(inner) => format!("task_{}", callback_key_part(inner)),
        Ty::Slice(element) => format!("slice_{}", callback_key_part(element)),
        Ty::Array(element, size) => format!("array_{size}_{}", callback_key_part(element)),
        Ty::Code => "Code".to_string(),
        Ty::IntLiteral => "int_literal".to_string(),
        Ty::FloatLiteral => "float_literal".to_string(),
        Ty::Void => "void".to_string(),
        Ty::Never => "never".to_string(),
        Ty::Error => "error".to_string(),
    }
}

fn callback_key_name(name: &str) -> String {
    let mut key = String::new();
    for ch in name.chars() {
        if ch.is_ascii_alphanumeric() || ch == '_' {
            key.push(ch);
        } else {
            key.push('_');
        }
    }
    key
}

fn callback_key_display(ty: &Ty) -> String {
    match ty {
        Ty::Callback(sig) => sig.display(),
        other => other.to_string(),
    }
}

impl Ty {
    /// Map a primitive type name to its semantic type.
    pub fn from_name(name: &str) -> Option<Ty> {
        let ty = match name {
            "i8" => Ty::I8,
            "i16" => Ty::I16,
            "i32" => Ty::I32,
            "i64" => Ty::I64,
            "u8" => Ty::U8,
            "u16" => Ty::U16,
            "u32" => Ty::U32,
            "u64" => Ty::U64,
            "f32" => Ty::F32,
            "f64" => Ty::F64,
            "bool" => Ty::Bool,
            "Code" => Ty::Code,
            _ => return None,
        };
        Some(ty)
    }

    pub fn is_error(&self) -> bool {
        matches!(self, Ty::Error)
    }

    pub fn is_numeric(&self) -> bool {
        matches!(
            self,
            Ty::I8
                | Ty::I16
                | Ty::I32
                | Ty::I64
                | Ty::U8
                | Ty::U16
                | Ty::U32
                | Ty::U64
                | Ty::F32
                | Ty::F64
                | Ty::IntLiteral
                | Ty::FloatLiteral
        )
    }

    pub fn is_integer(&self) -> bool {
        matches!(
            self,
            Ty::I8
                | Ty::I16
                | Ty::I32
                | Ty::I64
                | Ty::U8
                | Ty::U16
                | Ty::U32
                | Ty::U64
                | Ty::IntLiteral
        )
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Ty::F32 | Ty::F64 | Ty::FloatLiteral)
    }

    pub fn is_cstr(&self) -> bool {
        matches!(self, Ty::CStr)
    }

    /// A byte slice `[u8]`, which is the natural buffer type for FFI data.
    pub fn is_slice_of_u8(&self) -> bool {
        matches!(self, Ty::Slice(element) if **element == Ty::U8)
    }

    pub fn is_opaque(&self) -> bool {
        matches!(self, Ty::Opaque(_))
    }

    pub fn is_ptr(&self) -> bool {
        matches!(self, Ty::Ptr(_))
    }

    pub fn is_array(&self) -> bool {
        matches!(self, Ty::Array(_, _))
    }

    /// Whether the type is represented as an address at the C ABI boundary:
    /// `opaque`, `cstr`, `callback` and `ptr<T>`.
    pub fn is_pointer_like(&self) -> bool {
        matches!(
            self,
            Ty::Opaque(_) | Ty::CStr | Ty::Callback(_) | Ty::Ptr(_)
        )
    }

    /// The pointee type of a `ptr<T>`, if this is a pointer.
    pub fn pointee(&self) -> Option<&Ty> {
        match self {
            Ty::Ptr(inner) => Some(inner),
            _ => None,
        }
    }

    /// The element type of an array, if this is an array.
    pub fn array_element(&self) -> Option<&Ty> {
        match self {
            Ty::Array(inner, _) => Some(inner),
            _ => None,
        }
    }

    /// The size of an array, if this is an array.
    pub fn array_size(&self) -> Option<u64> {
        match self {
            Ty::Array(_, size) => Some(*size),
            _ => None,
        }
    }

    pub fn is_bool(&self) -> bool {
        matches!(self, Ty::Bool)
    }

    pub fn is_mark(&self) -> bool {
        matches!(self, Ty::Mark(_))
    }

    pub fn is_choice(&self) -> bool {
        matches!(self, Ty::Choice(_))
    }

    pub fn is_never(&self) -> bool {
        matches!(self, Ty::Never)
    }

    /// Give a literal its default type.
    pub fn concretize(&self) -> Ty {
        match self {
            Ty::IntLiteral => Ty::I32,
            Ty::FloatLiteral => Ty::F64,
            _ => self.clone(),
        }
    }
}

impl fmt::Display for Ty {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Ty::I8 => write!(f, "i8"),
            Ty::I16 => write!(f, "i16"),
            Ty::I32 => write!(f, "i32"),
            Ty::I64 => write!(f, "i64"),
            Ty::U8 => write!(f, "u8"),
            Ty::U16 => write!(f, "u16"),
            Ty::U32 => write!(f, "u32"),
            Ty::U64 => write!(f, "u64"),
            Ty::F32 => write!(f, "f32"),
            Ty::F64 => write!(f, "f64"),
            Ty::Bool => write!(f, "bool"),
            Ty::Named(name) | Ty::Mark(name) | Ty::Choice(name) => write!(f, "{name}"),
            Ty::Opaque(name) => write!(f, "{name}"),
            Ty::Callback(sig) => {
                if sig.is_fixed() {
                    write!(f, "callback")
                } else {
                    write!(f, "{}", sig.display())
                }
            }
            Ty::CStr => write!(f, "cstr"),
            Ty::Ptr(inner) => write!(f, "ptr<{inner}>"),
            Ty::Task(inner) => write!(f, "Task<{inner}>"),
            Ty::Slice(element) => write!(f, "[{element}]"),
            Ty::Array(element, size) => write!(f, "[{element}; {size}]"),
            Ty::Code => write!(f, "Code"),
            Ty::IntLiteral => write!(f, "integer literal"),
            Ty::FloatLiteral => write!(f, "float literal"),
            Ty::Void => write!(f, "void"),
            Ty::Never => write!(f, "!"),
            Ty::Error => write!(f, "<error>"),
        }
    }
}

/// Which comparison operators a type supports.
///
/// Both flags are structural: a composite supports an operator only when every
/// part it contains supports it. Mark and choice variant order follows source
/// declaration order, so both are orderable. Opaque handles have identity but
/// no meaningful order, and callbacks are deliberately neither comparable nor
/// orderable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ComparisonCaps {
    pub eq: bool,
    pub ord: bool,
}

impl ComparisonCaps {
    pub const NONE: Self = Self {
        eq: false,
        ord: false,
    };
    pub const BOTH: Self = Self {
        eq: true,
        ord: true,
    };
    pub const IDENTITY: Self = Self {
        eq: true,
        ord: false,
    };

    /// Combine the capabilities of all fields or elements of a composite.
    pub fn and(self, other: Self) -> Self {
        Self {
            eq: self.eq && other.eq,
            ord: self.ord && other.ord,
        }
    }
}

/// Access to the fields of shapes and the payloads of choices.
///
/// The checker and the C backend already own those declaration tables; this
/// trait lets both use the same structural comparison rule without a second
/// copy of it. The monomorphizer has only names at bound-validation time and
/// supplies the coarse rule there (see `coarse_caps` in `monomorphize.rs`).
pub trait ComparisonEnv {
    fn shape_fields(&self, name: &str) -> Option<Vec<Ty>>;
    fn choice_payloads(&self, name: &str) -> Option<Vec<Ty>>;
}

/// Compute the comparison capabilities of a resolved type.
pub fn comparison_caps(ty: &Ty, env: &impl ComparisonEnv) -> ComparisonCaps {
    comparison_caps_inner(ty, env, &mut std::collections::HashSet::new())
}

fn comparison_caps_inner(
    ty: &Ty,
    env: &impl ComparisonEnv,
    visited: &mut std::collections::HashSet<String>,
) -> ComparisonCaps {
    match ty {
        Ty::I8
        | Ty::I16
        | Ty::I32
        | Ty::I64
        | Ty::U8
        | Ty::U16
        | Ty::U32
        | Ty::U64
        | Ty::F32
        | Ty::F64
        | Ty::Bool
        | Ty::Mark(_)
        | Ty::CStr
        | Ty::IntLiteral
        | Ty::FloatLiteral => ComparisonCaps::BOTH,
        Ty::Opaque(_) => ComparisonCaps::IDENTITY,
        Ty::Ptr(_) => ComparisonCaps::IDENTITY,
        Ty::Callback(_) | Ty::Task(_) | Ty::Void | Ty::Never | Ty::Error | Ty::Code => {
            ComparisonCaps::NONE
        }
        Ty::Slice(element) => comparison_caps_inner(element, env, visited),
        Ty::Array(element, _) => comparison_caps_inner(element, env, visited),
        Ty::Named(name) => {
            let key = format!("shape:{name}");
            if !visited.insert(key.clone()) {
                return ComparisonCaps::BOTH;
            }
            let caps = env
                .shape_fields(name)
                .unwrap_or_default()
                .iter()
                .fold(ComparisonCaps::BOTH, |acc, field| {
                    acc.and(comparison_caps_inner(field, env, visited))
                });
            visited.remove(&key);
            caps
        }
        Ty::Choice(name) => {
            let key = format!("choice:{name}");
            if !visited.insert(key.clone()) {
                return ComparisonCaps::BOTH;
            }
            let caps = env
                .choice_payloads(name)
                .unwrap_or_default()
                .iter()
                .fold(ComparisonCaps::BOTH, |acc, payload| {
                    acc.and(comparison_caps_inner(payload, env, visited))
                });
            visited.remove(&key);
            caps
        }
    }
}

/// Whether a value of `actual` can be used where `expected` is required.
///
/// Unsuffixed literals coerce to any compatible numeric type. Other types must
/// match exactly; there are no implicit numeric conversions between named
/// integer widths.
/// Name of the linear-resource release flow for a named shape.
///
/// The convention is `<snake_case_shape>_release`: `File` becomes
///
/// The convention is `<snake_case_shape>_release`: `File` becomes
/// `file_release`, `HttpClient` becomes `http_client_release`. Only named
/// shapes can own a resource; other types have no release flow.
pub fn release_flow_name(ty: &Ty) -> Option<String> {
    let Ty::Named(name) = ty else {
        return None;
    };
    Some(release_flow_name_for(name))
}

/// Spell the release flow name directly from a shape's source name.
///
/// The module resolver uses this before type checking, when only AST names are
/// available. Keeping the spelling here avoids a second snake-case rule.
pub fn release_flow_name_for(shape: &str) -> String {
    if let Some((module, item)) = shape.split_once("::") {
        return format!("{module}::{}_release", snake_case(item));
    }
    format!("{}_release", snake_case(shape))
}

fn snake_case(name: &str) -> String {
    let mut snake = String::new();
    for (index, ch) in name.chars().enumerate() {
        if ch.is_uppercase() {
            if index > 0 && !snake.ends_with('_') {
                snake.push('_');
            }
            for lower in ch.to_lowercase() {
                snake.push(lower);
            }
        } else {
            snake.push(ch);
        }
    }
    snake
}

pub fn assignable(expected: &Ty, actual: &Ty) -> bool {
    if expected.is_error() || actual.is_error() {
        return true;
    }
    if expected == actual {
        return true;
    }

    match actual {
        Ty::IntLiteral => expected.is_numeric(),
        Ty::FloatLiteral => expected.is_float(),
        _ => false,
    }
}

/// Check if an array type is assignable to another array type.
pub fn array_assignable(expected: &Ty, actual: &Ty) -> bool {
    match (expected, actual) {
        (Ty::Array(exp_elem, exp_size), Ty::Array(act_elem, act_size)) => {
            exp_size == act_size && assignable(exp_elem, act_elem)
        }
        _ => false,
    }
}

/// The common numeric type of two operands, if they can be used together.
///
/// Provisionally, only unsuffixed literals coerce. Mixing two named numeric
/// types requires an explicit `as` cast.
pub fn common_numeric(left: &Ty, right: &Ty) -> Option<Ty> {
    if left.is_error() || right.is_error() {
        return Some(Ty::Error);
    }
    if !left.is_numeric() || !right.is_numeric() {
        return None;
    }
    if left == right {
        return Some(left.clone());
    }

    match (left, right) {
        (Ty::IntLiteral, other) if other.is_integer() => Some(other.clone()),
        (other, Ty::IntLiteral) if other.is_integer() => Some(other.clone()),
        (Ty::IntLiteral, other) if other.is_float() => Some(other.clone()),
        (other, Ty::IntLiteral) if other.is_float() => Some(other.clone()),
        (Ty::FloatLiteral, other) if other.is_float() => Some(other.clone()),
        (other, Ty::FloatLiteral) if other.is_float() => Some(other.clone()),
        (Ty::IntLiteral, Ty::FloatLiteral) | (Ty::FloatLiteral, Ty::IntLiteral) => {
            Some(Ty::FloatLiteral)
        }
        _ => None,
    }
}
