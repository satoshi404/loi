//! Submodulos do binario `loi`.

use super::*;

pub mod registry;
pub mod cache;
pub mod loader;
pub mod program;

pub(crate) use registry::*;
pub(crate) use cache::*;
pub(crate) use loader::*;
pub(crate) use program::*;
