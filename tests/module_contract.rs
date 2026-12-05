//! Module contract: a file import binds a namespace, never bare names.
//!
//! These tests pin the rule that an ordinary `import` exposes only
//! `module::item` (or the alias written with `as`), that `open import` is the
//! explicit way to bring names into scope, and that `import module::item` binds
//! exactly one public item. They use a hermetic package so the contract does not
//! depend on the shipped stdlib.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn repo_stdlib() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib")
}

fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loi-module-{}-{name}", std::process::id()));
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

/// `stdlib/pkg.loi` re-exporting `pkg/str.loi`, plus an unrelated module.
fn fixture(name: &str) -> PathBuf {
    let dir = test_dir(name);
    write(
        &dir,
        "stdlib/pkg.loi",
        "// package root\nopen import \"pkg/str.loi\"\n",
    );
    write(
        &dir,
        "stdlib/pkg/str.loi",
        "open flow trim\n    <- x: i32\n    => i32\n{\n    => x + 1\n}\n\
         \nopen flow concat\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b\n}\n\
         \nflow hidden\n    <- x: i32\n    => i32\n{\n    => x\n}\n",
    );
    write(
        &dir,
        "stdlib/pkg/mod.loi",
        "open flow answer\n    => i32\n{\n    => 7\n}\n",
    );
    dir
}

fn program(imports: &str, body: &str) -> String {
    format!("{imports}\n\nopen flow main\n    => i32\n{{\n{body}\n}}\n")
}

fn check(dir: &Path, source: &str) -> Output {
    let file = write(dir, "main.loi", source);
    Command::new(loi())
        .arg("check")
        .arg(&file)
        .output()
        .expect("loi should run")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn assert_ok(dir: &Path, source: &str) {
    let output = check(dir, source);
    assert!(
        output.status.success(),
        "check failed: {}\n--- source ---\n{source}",
        stderr(&output)
    );
}

fn assert_rejected(dir: &Path, source: &str, message: &str) {
    let output = check(dir, source);
    let text = stderr(&output);
    assert!(
        !output.status.success(),
        "check unexpectedly succeeded\n--- source ---\n{source}"
    );
    assert!(text.contains(message), "expected '{message}', got: {text}");
}

// --- A/B: `import x` binds a namespace, not bare names -----------------------

#[test]
fn namespace_import_exposes_the_module_alias() {
    let dir = fixture("namespace");
    assert_ok(&dir, &program("import pkg", "    => pkg::trim(1)"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn namespace_import_does_not_expose_unqualified_names() {
    let dir = fixture("no-leak");
    assert_rejected(
        &dir,
        &program("import pkg", "    => trim(1)"),
        "'trim' is not in scope",
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn unqualified_import_of_a_stdlib_name_is_rejected() {
    let dir = test_dir("stdlib-leak");
    let source = program(
        "import os",
        "    protect {\n        v <- env(\"HOME\")\n    }\n    => 0",
    );
    let file = write(&dir, "main.loi", &source);
    let output = Command::new(loi())
        .arg("check")
        .arg(&file)
        .arg("--stdlib-dir")
        .arg(repo_stdlib())
        .output()
        .expect("loi should run");
    let text = stderr(&output);
    assert!(!output.status.success(), "env() must not resolve");
    assert!(
        text.contains("'env' is not in scope"),
        "unexpected diagnostics: {text}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn namespace_access_to_the_stdlib_still_works() {
    let dir = test_dir("stdlib-namespace");
    let source = program(
        "import os",
        "    protect {\n        v <- os::env(\"HOME\")\n    }\n    => 0",
    );
    let file = write(&dir, "main.loi", &source);
    let output = Command::new(loi())
        .arg("check")
        .arg(&file)
        .arg("--stdlib-dir")
        .arg(repo_stdlib())
        .output()
        .expect("loi should run");
    assert!(
        output.status.success(),
        "os::env should resolve: {}",
        stderr(&output)
    );
    let _ = fs::remove_dir_all(&dir);
}

// --- C: alias replaces the namespace name -----------------------------------

#[test]
fn alias_replaces_the_module_name() {
    let dir = fixture("alias");
    assert_ok(&dir, &program("import pkg as P", "    => P::trim(1)"));
    assert_rejected(
        &dir,
        &program("import pkg as P", "    => pkg::trim(1)"),
        "unknown module 'pkg'",
    );
    let _ = fs::remove_dir_all(&dir);
}

// --- D/E/F: item imports ----------------------------------------------------

#[test]
fn item_import_binds_exactly_that_name() {
    let dir = fixture("item");
    assert_ok(&dir, &program("import pkg::trim", "    => trim(1)"));
    assert_rejected(
        &dir,
        &program("import pkg::trim", "    => concat(1, 2)"),
        "'concat' is not in scope",
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn item_import_does_not_create_a_namespace() {
    let dir = fixture("item-no-namespace");
    assert_rejected(
        &dir,
        &program("import pkg::trim", "    => pkg::concat(1, 2)"),
        "unknown module 'pkg'",
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn item_import_accepts_an_alias() {
    let dir = fixture("item-alias");
    assert_ok(
        &dir,
        &program("import pkg::trim as clean", "    => clean(1)"),
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn item_import_rejects_a_private_item() {
    let dir = fixture("item-private");
    assert_rejected(
        &dir,
        &program("import pkg::hidden", "    => hidden(1)"),
        "has no public item 'hidden'",
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn item_import_rejects_an_unknown_item() {
    let dir = fixture("item-unknown");
    assert_rejected(
        &dir,
        &program("import pkg::nope", "    => 0"),
        "has no public item 'nope'",
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn a_module_file_wins_over_an_item_with_the_same_name() {
    let dir = fixture("module-first");
    write(
        &dir,
        "stdlib/pkg/trim.loi",
        "open flow inner\n    => i32\n{\n    => 3\n}\n",
    );
    assert_ok(&dir, &program("import pkg::trim", "    => trim::inner()"));
    assert_rejected(
        &dir,
        &program("import pkg::trim", "    => trim(1)"),
        "unknown function 'trim'",
    );
    let _ = fs::remove_dir_all(&dir);
}

// --- G/I: groups and collisions --------------------------------------------

#[test]
fn grouped_import_keeps_module_semantics() {
    let dir = fixture("group");
    assert_ok(
        &dir,
        &program(
            "import pkg::{mod, str}",
            "    => mod::answer() + str::trim(1)",
        ),
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn grouped_import_falls_back_to_items() {
    let dir = fixture("group-items");
    assert_ok(
        &dir,
        &program("import pkg::{trim, concat}", "    => trim(concat(1, 2))"),
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn duplicate_item_names_are_rejected() {
    let dir = fixture("duplicate-item");
    assert_rejected(
        &dir,
        &program("import pkg::{trim as t, concat as t}", "    => t(1)"),
        "duplicate import name 't'",
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn module_alias_and_item_name_collide() {
    let dir = fixture("collide");
    assert_rejected(
        &dir,
        &program("import pkg as p\nimport pkg::trim as p", "    => 0"),
        "duplicate import name 'p'",
    );
    let _ = fs::remove_dir_all(&dir);
}

// --- H: open import is the explicit escape ----------------------------------

#[test]
fn open_import_exposes_names() {
    let dir = fixture("open");
    assert_ok(
        &dir,
        &program("open import \"stdlib/pkg.loi\"", "    => trim(1)"),
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn open_import_is_transitive() {
    let dir = fixture("open-transitive");
    write(
        &dir,
        "stdlib/pkg/base.loi",
        "open flow deep\n    => i32\n{\n    => 11\n}\n",
    );
    write(&dir, "stdlib/pkg/str.loi", "open import \"base.loi\"\n");
    assert_ok(
        &dir,
        &program("open import \"stdlib/pkg.loi\"", "    => deep()"),
    );
    let _ = fs::remove_dir_all(&dir);
}

// --- locals must not be rewritten or rejected ------------------------------

#[test]
fn a_local_binding_shadows_an_imported_name() {
    let dir = fixture("shadow");
    assert_ok(&dir, &program("import pkg", "    trim <- 4\n    => trim"));
    let _ = fs::remove_dir_all(&dir);
}
