//! Diagnostic type produced by monomorphization.

use crate::ast::Span;

/// A diagnostic produced by monomorphization.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MonoError {
    pub span: Span,
    pub message: String,
}

impl MonoError {
    pub fn new(span: Span, message: impl Into<String>) -> Self {
        Self {
            span,
            message: message.into(),
        }
    }
}
