// Regression test for duplicate `process_shim.c` at link time.
// The stdlib contains two byte-identical copies:
//   stdlib/process_shim.c
//   stdlib/os/process_shim.c
// When `--auto-c-source` discovers the shim beside `stdlib/os/process.loi`
// and the test harness also passes `--c-source stdlib/process_shim.c`
// explicitly, the linker receives the same file twice and fails with
// "multiple definition of loi_process_spawn".

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn repo_lib() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib")
}

fn test_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "loi-regression-duplicate-shim-{}-{name}-{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn write(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent should be creatable");
    }
    fs::write(&path, source).expect("source should be writable");
    path
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn assert_build(dir: &Path, source: &str, args: &[&str]) {
    let output = Command::new(loi())
        .arg("build")
        .arg(source)
        .args(args)
        .current_dir(dir)
        .output()
        .expect("loi should run");
    assert!(output.status.success(), "build failed: {}", stderr(&output));
}

#[test]
fn duplicate_process_shim_not_linked_twice_with_auto_c_source() {
    // This test reproduces the exact scenario from the build_phase6/7/8/task
    // test harnesses: they pass `--c-source stdlib/process_shim.c` explicitly
    // while also using `--auto-c-source`, which discovers the duplicate at
    // `stdlib/os/process_shim.c` beside the declaring module.
    let dir = test_dir("auto-plus-explicit");
    write(
        &dir,
        "main.loi",
        r#"import process
open flow main
{
    protect {
        _ <- process::spawn("echo hello")
    }
}
"#,
    );

    // Both flags together must not cause a duplicate-link error.
    assert_build(
        &dir,
        "main.loi",
        &[
            "-o",
            "app",
            "--auto-c-source",
            "--c-source",
            repo_lib().join("process_shim.c").to_str().unwrap(),
        ],
    );

    let run = Command::new(dir.join("app"))
        .output()
        .expect("built program should run");
    assert_eq!(run.status.code(), Some(0), "program exited non-zero");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn auto_c_source_picks_one_process_shim_not_both() {
    // Pure auto-discovery: importing `process` should resolve to exactly one
    // `process_shim.c` (the one beside `stdlib/os/process.loi`), not both
    // the root and the subdirectory copy.
    let dir = test_dir("auto-only");
    write(
        &dir,
        "main.loi",
        r#"import process
open flow main
{
    protect {
        _ <- process::spawn("echo hello")
    }
}
"#,
    );

    assert_build(&dir, "main.loi", &["-o", "app", "--auto-c-source"]);

    let run = Command::new(dir.join("app"))
        .output()
        .expect("built program should run");
    assert_eq!(run.status.code(), Some(0));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn explicit_c_source_does_not_duplicate_with_itself() {
    // Passing the same --c-source twice should be deduped by canonical_key.
    let dir = test_dir("explicit-dedupe");
    write(
        &dir,
        "main.loi",
        r#"import process
open flow main
{
    protect {
        _ <- process::spawn("echo hello")
    }
}
"#,
    );

    let shim = repo_lib()
        .join("process_shim.c")
        .to_str()
        .unwrap()
        .to_string();
    assert_build(
        &dir,
        "main.loi",
        &["-o", "app", "--c-source", &shim, "--c-source", &shim],
    );

    let run = Command::new(dir.join("app"))
        .output()
        .expect("built program should run");
    assert_eq!(run.status.code(), Some(0));

    let _ = fs::remove_dir_all(&dir);
}
