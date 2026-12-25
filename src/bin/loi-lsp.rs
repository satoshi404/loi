//! `loi-lsp` — the Loi language server, shipped as a sibling of `loi`.
//!
//! Kept as a standalone executable for editors that configure a server binary
//! directly. `loi lsp` exposes the same server from the compiler.

use std::env;

fn main() {
    if let Err(error) = loi::lsp_launcher::run_from(env::args_os().skip(1)) {
        eprintln!("loi-lsp: {error}");
        std::process::exit(1);
    }
}
