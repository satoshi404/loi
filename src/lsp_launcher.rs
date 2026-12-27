//! Launcher for the Loi language server, shared by `loi lsp` and `loi-lsp`.
//!
//! The server itself is written in Loi; this launcher keeps a compiled copy in
//! a cache directory, rebuilding it when the embedded sources change.

use std::env;
use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Protocol version printed by `--probe`.
pub const PROTOCOL_VERSION: &str = "3.17";

const SERVER_SOURCE: &str = include_str!("../examples/lsp_server.loi");

// The server imports stdio, process, os and lsp. All of these are now backed
// by the single manual wrapper stdlib/ffi_wrap.c (no per-module *_shim.c).
// Names match the relative paths embedded by build.rs: files directly under
// stdlib/ use just their file name, so "ffi_wrap.c" (not "stdlib/ffi_wrap.c").
const SERVER_SHIMS: &[&str] = &["ffi_wrap.c"];

include!(concat!(env!("OUT_DIR"), "/lib_assets.rs"));

/// Run as `loi lsp [--probe] [--stdio]` or `loi-lsp [--probe]`.
pub fn run_from(args: impl IntoIterator<Item = OsString>) -> Result<(), String> {
    let args = args.into_iter().collect::<Vec<_>>();
    if args.iter().any(|arg| arg == "--probe") {
        println!("loi lsp {PROTOCOL_VERSION}");
        return Ok(());
    }

    let compiler = compiler()?;
    let cache = cache_dir()?;
    fs::create_dir_all(&cache).map_err(|error| format!("{}: {error}", cache.display()))?;

    let fingerprint = fingerprint();
    let server = cache.join(format!("loi-lsp-{fingerprint}"));
    if !server.is_file() {
        build_server(&compiler, &cache, &server, &fingerprint)?;
    }

    let mut command = Command::new(&server);
    command.env("LOI_COMPILER", &compiler);
    // The server defaults to `/tmp`, which does not exist on a bare Windows
    // process. Always hand it the same platform cache directory used to build
    // the server so completion and hover work on unsaved buffers everywhere.
    command.env("LOI_LSP_CACHE_DIR", &cache);
    command.args(&args);
    command
        .stdin(Stdio::inherit())
        .stdout(Stdio::inherit())
        .stderr(Stdio::inherit());

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = command.exec();
        Err(format!("could not start {}: {error}", server.display()))
    }

    #[cfg(not(unix))]
    {
        let status = command
            .status()
            .map_err(|error| format!("could not start {}: {error}", server.display()))?;
        if status.success() {
            Ok(())
        } else {
            Err(format!(
                "{} exited with code {}",
                server.display(),
                status.code().unwrap_or(1)
            ))
        }
    }
}

/// Prefer `LOI_COMPILER`, then the compiler installed next to this launcher,
/// then `loi` from PATH. The server inherits the chosen path so its own
/// `loi check` calls use the same compiler.
fn compiler() -> Result<PathBuf, String> {
    if let Some(explicit) = env::var_os("LOI_COMPILER") {
        return Ok(PathBuf::from(explicit));
    }
    let current = env::current_exe().map_err(|error| format!("current_exe: {error}"))?;
    let sibling = current.with_file_name("loi");
    if sibling.is_file() {
        return sibling
            .canonicalize()
            .map_err(|error| format!("{}: {error}", sibling.display()));
    }
    Ok(PathBuf::from("loi"))
}

fn cache_dir() -> Result<PathBuf, String> {
    if let Some(explicit) = env::var_os("LOI_LSP_CACHE_DIR").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(explicit));
    }
    if let Some(xdg) = env::var_os("XDG_CACHE_HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(xdg).join("loi").join("lsp"));
    }
    #[cfg(windows)]
    if let Some(local) = env::var_os("LOCALAPPDATA").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(local).join("loi").join("lsp"));
    }
    if let Some(home) = env::var_os("HOME").filter(|value| !value.is_empty()) {
        return Ok(PathBuf::from(home).join(".cache").join("loi").join("lsp"));
    }
    Ok(env::temp_dir().join("loi-lsp"))
}

fn hash_bytes(hash: &mut u64, bytes: &[u8]) {
    for byte in bytes {
        *hash ^= u64::from(*byte);
        *hash = hash.wrapping_mul(0x100_0000_01b3);
    }
}

fn fingerprint() -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325_u64;
    hash_bytes(&mut hash, env!("CARGO_PKG_VERSION").as_bytes());
    hash_bytes(&mut hash, SERVER_SOURCE.as_bytes());
    for (name, source) in LIB_FILES {
        hash_bytes(&mut hash, name.as_bytes());
        hash_bytes(&mut hash, source.as_bytes());
    }
    for (name, source) in SHIM_FILES {
        hash_bytes(&mut hash, name.as_bytes());
        hash_bytes(&mut hash, source.as_bytes());
    }
    format!("{hash:016x}")
}

fn build_server(
    compiler: &Path,
    cache: &Path,
    server: &Path,
    fingerprint: &str,
) -> Result<(), String> {
    let staging = cache.join(format!("build-{fingerprint}-{}", std::process::id()));
    let _ = fs::remove_dir_all(&staging);
    let examples = staging.join("examples");
    let lib = staging.join("stdlib");
    fs::create_dir_all(&examples).map_err(|error| format!("{}: {error}", examples.display()))?;
    fs::create_dir_all(&lib).map_err(|error| format!("{}: {error}", lib.display()))?;
    fs::write(examples.join("loi-lsp.loi"), SERVER_SOURCE)
        .map_err(|error| format!("could not write the server source: {error}"))?;
    // Write all .loi files (library sources)
    for (name, source) in LIB_FILES
        .iter()
        .chain(SHIM_FILES.iter().filter(|(n, _)| n.ends_with(".loi")))
    {
        let target = lib.join(name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        fs::write(&target, source)
            .map_err(|error| format!("could not write {}: {error}", target.display()))?;
    }
    // Write the .c files the server links through --c-source.
    for (name, source) in SHIM_FILES.iter().filter(|(n, _)| SERVER_SHIMS.contains(n)) {
        let target = lib.join(name);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("{}: {error}", parent.display()))?;
        }
        fs::write(&target, source)
            .map_err(|error| format!("could not write {}: {error}", target.display()))?;
    }

    let pending = cache.join(format!("loi-lsp-{fingerprint}.{}", std::process::id()));
    let mut command = Command::new(compiler);
    command
        .arg("build")
        .arg("examples/loi-lsp.loi")
        .arg("-o")
        .arg(&pending)
        .arg("--error-format=short")
        .arg("--color=never")
        .current_dir(&staging);
    for name in SERVER_SHIMS {
        command.arg("--c-source").arg(format!("stdlib/{name}"));
    }
    let output = command
        .output()
        .map_err(|error| format!("could not run {}: {error}", compiler.display()))?;
    if !output.status.success() {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!(
            "could not compile the language server:\n{}",
            String::from_utf8_lossy(&output.stderr)
        ));
    }
    fs::rename(&pending, server)
        .map_err(|error| format!("could not install {}: {error}", server.display()))?;
    let _ = fs::remove_dir_all(&staging);
    Ok(())
}
