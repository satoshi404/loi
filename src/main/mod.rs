//! Entry point of the `loi` binary.
//!
//! Only reads the process arguments and calls the driver in `driver.rs`.

use serde::Serialize;
use serde::de::DeserializeOwned;
use sha2::{Digest, Sha256};
use std::env;
use std::ffi::OsString;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{self, Command};
use std::time::{Duration, Instant};

use std::collections::{HashMap, HashSet};

use loi::modules::{ItemBinding, ModuleExport, ModuleView, ResolutionContext};
use loi::package::{Lockfile, PackageGraph, resolver::resolve};
use loi::{ColorChoice, ErrorFormat};

mod build;
mod cli;
mod commands;
mod diagnostics;
mod driver;
mod help;
mod loading;
#[cfg(test)]
mod testes;

use build::*;
use cli::*;
use commands::*;
use diagnostics::*;
use help::help_for_option;
use loading::*;

fn main() {
    driver::run(env::args_os().collect());
}
