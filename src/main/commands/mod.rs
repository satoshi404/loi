//! Submodulos do binario `loi`.

use super::*;

pub mod bind;
pub mod clean;
pub mod completion;
pub mod generate;
pub mod init;
pub mod make;
pub mod package;
pub mod semantic_completions;
pub mod semantic_info;
pub mod single;
pub mod testcmd;

pub(crate) use bind::*;
pub(crate) use clean::*;
pub(crate) use completion::*;
pub(crate) use generate::*;
pub(crate) use init::*;
pub(crate) use make::*;
pub(crate) use package::*;
pub(crate) use semantic_completions::*;
pub(crate) use semantic_info::*;
pub(crate) use single::*;
pub(crate) use testcmd::*;
