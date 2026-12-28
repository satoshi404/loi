//! Submodulos do binario `loi`.

use super::*;

pub mod auto_backend;
pub mod bindings;
pub mod c;
pub mod c_multi;
pub mod c_multi_jobs;
pub mod c_multi_link;
pub mod c_single;
pub mod compile;
pub mod config;
pub mod fingerprint;
pub mod invalidation;
pub mod libdirs;
pub mod link;
pub mod llvm;
pub mod manifest;
pub mod request;
pub mod stages;
pub mod stamp;
pub mod timings;
pub mod unity;

pub(crate) use auto_backend::*;
pub(crate) use bindings::*;
pub(crate) use c::*;
pub(crate) use c_multi::*;
pub(crate) use c_multi_jobs::*;
pub(crate) use c_multi_link::*;
pub(crate) use c_single::*;
pub(crate) use compile::*;
pub(crate) use config::*;
pub(crate) use fingerprint::*;
pub(crate) use invalidation::*;
pub(crate) use libdirs::*;
pub(crate) use link::*;
pub(crate) use llvm::*;
pub(crate) use manifest::*;
pub(crate) use request::*;
pub(crate) use stages::*;
pub(crate) use stamp::*;
pub(crate) use timings::*;
pub(crate) use unity::*;
