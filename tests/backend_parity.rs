use std::fs;
use std::process::Command;

fn loi() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_BIN_EXE_loi"))
}

fn has_tool(name: &str) -> bool {
    Command::new(name)
        .arg(if name == "tcc" {
            "-version"
        } else {
            "--version"
        })
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn run_backend(source: &str, backend: &str, release: bool) -> Option<(i32, String)> {
    let dir = std::env::temp_dir().join(format!(
        "loi-parity-{}-{}",
        backend,
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    fs::create_dir_all(&dir).ok()?;
    let input = dir.join("program.loi");
    let output = dir.join("program");
    fs::write(&input, source).ok()?;

    let mut build = Command::new(loi());
    build
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg(backend)
        .arg("-o")
        .arg(&output);
    if release {
        build.arg("--release");
    }
    let build_status = build.output().ok()?;
    if !build_status.status.success() {
        let _ = fs::remove_dir_all(&dir);
        return None;
    }

    let run = Command::new(&output).output().ok()?;
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    let code = run.status.code().unwrap_or(-1);
    let _ = fs::remove_dir_all(&dir);
    Some((code, stdout))
}

fn parity_program() -> &'static str {
    "open flow main\n    => i32\n{\n    a <- 1 + 2 * 3\n    if a != 7 {\n        => 1\n    }\n    => 0\n}\n"
}

#[test]
fn backend_parity_debug() {
    let mut backends = vec!["c"];
    if has_tool("clang") {
        backends.push("llvm");
    }
    if has_tool("tcc") {
        backends.push("tcc");
    }
    if backends.len() < 2 {
        return;
    }

    let mut results = Vec::new();
    for backend in &backends {
        if let Some(result) = run_backend(parity_program(), backend, false) {
            results.push((*backend, result));
        }
    }
    assert!(results.len() >= 2);
    let first = &results[0].1;
    for (backend, result) in &results {
        assert_eq!(result, first, "backend {backend} differs");
    }
}

#[test]
fn backend_parity_release() {
    let mut backends = vec!["c"];
    if has_tool("clang") {
        backends.push("llvm");
    }
    if has_tool("tcc") {
        backends.push("tcc");
    }
    if backends.len() < 2 {
        return;
    }

    let mut results = Vec::new();
    for backend in &backends {
        if let Some(result) = run_backend(parity_program(), backend, true) {
            results.push((*backend, result));
        }
    }
    assert!(results.len() >= 2);
    let first = &results[0].1;
    for (backend, result) in &results {
        assert_eq!(result, first, "backend {backend} differs");
    }
}

fn overflow_checked_program() -> &'static str {
    "open flow main\n    => i32\n{\n    a: i64 <- 9223372036854775807\n    b: i64 <- a + 1\n    => 0\n}\n"
}

fn overflow_unchecked_program() -> &'static str {
    "open flow main\n    => i32\n{\n    a: i64 <- 9223372036854775807\n    b: i64 <- a + 1\n    if b >= 0 {\n        => 1\n    }\n    => 0\n}\n"
}

#[test]
fn backend_overflow_checked_traps() {
    let mut backends = vec!["c"];
    if has_tool("clang") {
        backends.push("llvm");
    }
    if has_tool("tcc") {
        backends.push("tcc");
    }
    if backends.len() < 2 {
        return;
    }

    for backend in &backends {
        if let Some((code, _)) = run_backend(overflow_checked_program(), backend, false) {
            assert_ne!(code, 0, "backend {backend} did not trap on overflow");
        }
    }
}

#[test]
fn backend_overflow_unchecked_wraps() {
    let mut backends = vec!["c"];
    if has_tool("clang") {
        backends.push("llvm");
    }
    if has_tool("tcc") {
        backends.push("tcc");
    }
    if backends.len() < 2 {
        return;
    }

    for backend in &backends {
        if let Some((code, _)) = run_backend(overflow_unchecked_program(), backend, true) {
            assert_eq!(code, 0, "backend {backend} did not wrap consistently");
        }
    }
}

fn run_with_args(source: &str, extra_args: &[&str]) -> Option<(i32, String)> {
    let dir = std::env::temp_dir().join(format!(
        "loi-parity-args-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).ok()?;
    let input = dir.join("program.loi");
    let output = dir.join("program");
    std::fs::write(&input, source).ok()?;

    let mut build = std::process::Command::new(loi());
    build.arg("build").arg(&input).arg("-o").arg(&output);
    for arg in extra_args {
        build.arg(arg);
    }
    let build_status = build.output().ok()?;
    if !build_status.status.success() {
        let _ = std::fs::remove_dir_all(&dir);
        return None;
    }

    let run = std::process::Command::new(&output).output().ok()?;
    let stdout = String::from_utf8_lossy(&run.stdout).to_string();
    let code = run.status.code().unwrap_or(-1);
    let _ = std::fs::remove_dir_all(&dir);
    Some((code, stdout))
}

#[test]
fn profile_size_builds_and_runs() {
    let (code, _) = run_with_args(parity_program(), &["--profile", "size"]).unwrap();
    assert_eq!(code, 0);
}

#[test]
fn auto_backend_builds_and_runs() {
    let (code, _) = run_with_args(parity_program(), &["--backend", "auto"]).unwrap();
    assert_eq!(code, 0);
}

#[test]
fn tcc_fallback_when_missing() {
    let dir = std::env::temp_dir().join(format!(
        "loi-tcc-missing-{}",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let input = dir.join("program.loi");
    let output = dir.join("program");
    std::fs::write(&input, parity_program()).unwrap();

    let status = std::process::Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("tcc")
        .arg("-o")
        .arg(&output)
        .env("PATH", "/usr/bin:/bin")
        .status()
        .expect("loi should run");
    assert!(status.success(), "build should succeed via C fallback");

    let run = std::process::Command::new(&output)
        .output()
        .expect("binary should run");
    assert!(run.status.success());
    let _ = std::fs::remove_dir_all(&dir);
}

fn loop_program() -> &'static str {
    "open flow main\n    => i32\n{\n    mut total: i64 <- 0\n    mut i: i64 <- 0\n    while i < 10 {\n        total = total + i\n        i = i + 1\n    }\n    if total != 45 {\n        => 1\n    }\n    => 0\n}\n"
}

#[test]
fn backend_loop_parity() {
    let mut backends = vec!["c"];
    if has_tool("clang") {
        backends.push("llvm");
    }
    if has_tool("tcc") {
        backends.push("tcc");
    }
    if backends.len() < 2 {
        return;
    }
    let mut results = Vec::new();
    for backend in &backends {
        if let Some(r) = run_with_args(loop_program(), &["--backend", backend]) {
            results.push((*backend, r));
        }
    }
    assert!(results.len() >= 2);
    let first = &results[0].1;
    for (backend, result) in &results {
        assert_eq!(result, first, "backend {backend} differs");
    }
}

fn wrap_program() -> &'static str {
    "open flow main\n    => i32\n{\n    mut x: i32 <- 2147483647\n    x = x + 1\n    if x != -2147483648 {\n        => 1\n    }\n    => 0\n}\n"
}

#[test]
fn release_wrapping_negation_does_not_trap_in_c() {
    let c_result = run_backend(wrap_program(), "c", true).expect("C release build should run");
    assert_eq!(c_result, (0, String::new()));
    if has_tool("clang") {
        let llvm_result =
            run_backend(wrap_program(), "llvm", true).expect("LLVM release build should run");
        assert_eq!(llvm_result, c_result, "backend llvm differs");
    }
}

#[test]
fn backend_wrap_parity_release() {
    let mut backends = vec!["c"];
    if has_tool("clang") {
        backends.push("llvm");
    }
    if has_tool("tcc") {
        backends.push("tcc");
    }
    if backends.len() < 2 {
        return;
    }
    let mut results = Vec::new();
    for backend in &backends {
        if let Some(result) = run_backend(wrap_program(), backend, true) {
            results.push((*backend, result));
        }
    }
    assert!(results.len() >= 2);
    let first = &results[0].1;
    for (backend, result) in &results {
        assert_eq!(result, first, "backend {backend} differs");
    }
}
