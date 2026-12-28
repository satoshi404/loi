//! Submodulos do binario `loi`.

use super::*;

pub mod init;
pub mod make;
pub mod testcmd;
pub mod single;
pub mod completion;
pub mod semantic_completions;
pub mod semantic_info;
pub mod generate;
pub mod clean;
pub mod bind;
pub mod package;

pub(crate) use init::*;
pub(crate) use make::*;
pub(crate) use testcmd::*;
pub(crate) use single::*;
pub(crate) use completion::*;
pub(crate) use semantic_completions::*;
pub(crate) use semantic_info::*;
pub(crate) use generate::*;
pub(crate) use clean::*;
pub(crate) use bind::*;
pub(crate) use package::*;
