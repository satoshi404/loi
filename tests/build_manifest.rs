//! Regression tests for the build manifest, per-module fingerprints and
//! object reuse. They exercise the real compiler binary, so they prove the
//! selective-invalidation behaviour rather than a model of it.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn test_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "loi-build-manifest-{}-{name}-{nanos}",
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

fn has_c_compiler() -> bool {
    Command::new("cc")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn run_loi(dir: &Path, args: &[&str]) -> Output {
    Command::new(loi())
        .args(args)
        .current_dir(dir)
        .output()
        .expect("loi should run")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn assert_success(output: &Output) {
    assert!(
        output.status.success(),
        "loi failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn hash(path: &Path) -> String {
    let bytes = fs::read(path).unwrap_or_else(|error| panic!("{}: {error}", path.display()));
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x1000_0000_01b3);
    }
    format!("{hash:016x}")
}

/// Three modules: `lib` is shared by two independent roots `main` and `other`.
/// The first root owns `lib`, so it is compiled into `main.o`.
fn multi_project(dir: &Path) {
    write(
        dir,
        "src/lib.loi",
        "open flow helper\n    <- x: i32\n    => i32\n{\n    => x + 1\n}\n",
    );
    write(
        dir,
        "src/main.loi",
        "open import \"lib.loi\"\n\nopen flow main\n    => i32\n{\n    => lib::helper(41)\n}\n",
    );
    write(
        dir,
        "src/other.loi",
        "open import \"lib.loi\"\n\nopen flow other\n    <- x: i32\n    => i32\n{\n    => lib::helper(x)\n}\n",
    );
}

fn build_multi(dir: &Path, extra: &[&str]) -> Output {
    let mut args = vec![
        "build",
        "src/main.loi",
        "src/other.loi",
        "-o",
        "out",
        "--obj-dir",
        "obj",
        "--explain",
    ];
    args.extend_from_slice(extra);
    run_loi(dir, &args)
}

#[test]
fn no_op_multi_build_skips_a_lot_and_the_linker() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("multi-noop");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));
    let second = build_multi(&dir, &[]);
    assert_success(&second);
    let report = stderr(&second);
    assert!(
        report.contains("cache hit"),
        "expected a cache hit, got: {report}"
    );
    assert!(
        report.contains("steps skipped: parse, check, codegen, compile, link"),
        "expected skipped steps, got: {report}"
    );
    assert!(
        report.contains("objects: 2 reused, 0 recompiled"),
        "expected object reuse, got: {report}"
    );
    assert!(
        report.contains("linker: skipped"),
        "expected the linker to be skipped, got: {report}"
    );
}

#[test]
fn private_body_change_recompiles_only_its_owner_object() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("multi-private-body");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));
    let main_before = hash(&dir.join("obj/main.o"));
    let other_before = hash(&dir.join("obj/other.o"));

    let other = dir.join("src/other.loi");
    let source = fs::read_to_string(&other)
        .unwrap()
        .replace("=> lib::helper(x)", "=> lib::helper(x) + 0");
    fs::write(&other, source).unwrap();

    let output = build_multi(&dir, &[]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("recompiled other: source changed"),
        "expected `other` to be the only invalidated module, got: {report}"
    );
    assert!(
        report.contains("objects: 1 reused, 1 recompiled"),
        "expected one reused object, got: {report}"
    );
    assert!(
        report.contains("linker: ran"),
        "expected the linker to run, got: {report}"
    );
    assert_eq!(hash(&dir.join("obj/main.o")), main_before);
    assert_ne!(hash(&dir.join("obj/other.o")), other_before);
}

#[test]
fn private_body_change_in_shared_module_keeps_consumers_reusable() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("shared-private-body");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));
    let other_before = hash(&dir.join("obj/other.o"));

    let lib = dir.join("src/lib.loi");
    let source = fs::read_to_string(&lib)
        .unwrap()
        .replace("=> x + 1", "=> x + 2");
    fs::write(&lib, source).unwrap();

    let output = build_multi(&dir, &[]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("recompiled lib: source changed"),
        "expected `lib` to be recompiled, got: {report}"
    );
    assert!(
        report.contains("objects: 1 reused, 1 recompiled"),
        "only the object owning `lib` should rebuild, got: {report}"
    );
    // `other.o` never defines `lib`, so its private body edit must not touch it.
    assert_eq!(hash(&dir.join("obj/other.o")), other_before);
}

#[test]
fn public_interface_change_recompiles_dependents() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("shared-interface-change");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));

    let lib = dir.join("src/lib.loi");
    let mut source = fs::read_to_string(&lib).unwrap();
    source.push_str("\nopen flow extra\n    => i32\n{\n    => 7\n}\n");
    fs::write(&lib, source).unwrap();

    let output = build_multi(&dir, &[]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("recompiled main: dependency 'lib' interface changed"),
        "expected `main` to see the interface change, got: {report}"
    );
    assert!(
        report.contains("recompiled other: dependency 'lib' interface changed"),
        "expected `other` to see the interface change, got: {report}"
    );
    assert!(
        report.contains("objects: 0 reused, 2 recompiled"),
        "expected both objects to rebuild, got: {report}"
    );
}

#[test]
fn missing_object_is_rebuilt_even_when_its_fingerprint_matches() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("missing-object");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));
    fs::remove_file(dir.join("obj/other.o")).unwrap();

    let output = build_multi(&dir, &[]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("objects: 1 reused, 1 recompiled"),
        "a missing artifact must force a recompile, got: {report}"
    );
    assert!(dir.join("obj/other.o").is_file());
}

#[test]
fn configuration_change_invalidates_every_module() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("config-change");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));

    let output = build_multi(&dir, &["--cc-flag", "-DLOI_TEST_CONFIG_CHANGE=1"]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("configuration changed: every module is invalid"),
        "expected a configuration-wide invalidation, got: {report}"
    );
    assert!(
        report.contains("objects: 0 reused, 2 recompiled"),
        "expected every object to rebuild, got: {report}"
    );
}

#[test]
fn graph_and_why_describe_the_real_dependency_edges() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("graph-why");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));

    let output = build_multi(&dir, &["--graph", "--why", "other"]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(report.contains("digraph loi {"), "missing graph: {report}");
    assert!(
        report.contains("\"main\" -> \"lib\";"),
        "missing main -> lib edge: {report}"
    );
    assert!(
        report.contains("\"other\" -> \"lib\";"),
        "missing other -> lib edge: {report}"
    );
    assert!(
        report.contains("other: reused"),
        "missing --why answer: {report}"
    );
    assert!(
        report.contains("dependencies: lib"),
        "missing --why dependency list: {report}"
    );
}

#[test]
fn deleting_the_output_defeats_the_fast_path() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("deleted-output");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &[]));
    fs::remove_file(dir.join("out")).unwrap();

    let output = build_multi(&dir, &[]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        !report.contains("cache hit;"),
        "a missing output must not be a cache hit: {report}"
    );
    assert!(dir.join("out").is_file());
}

#[test]
fn single_file_no_op_skips_the_frontend() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("single-noop");
    write(
        &dir,
        "main.loi",
        "open flow main\n    => i32\n{\n    => 0\n}\n",
    );
    let first = run_loi(&dir, &["build", "main.loi", "-o", "app", "--explain"]);
    assert_success(&first);
    let second = run_loi(&dir, &["build", "main.loi", "-o", "app", "--explain"]);
    assert_success(&second);
    let report = stderr(&second);
    assert!(
        report.contains("cache hit"),
        "expected a cache hit: {report}"
    );
    assert!(
        report.contains("steps skipped: parse, check, codegen, compile, link"),
        "expected the frontend to be skipped: {report}"
    );
}
