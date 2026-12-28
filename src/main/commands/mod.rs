//! Submodulos do binario `loi`.

use super::*;

pub mod init;
pub mod make;
pub mod testcmd;
pub mod single;
pub mod completion;

pub(crate) use init::*;
pub(crate) use make::*;
pub(crate) use testcmd::*;
pub(crate) use single::*;
pub(crate) use completion::*;
