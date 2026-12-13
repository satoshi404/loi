//! `loi complete` supplies editor candidates from a raw source buffer.

use std::fs;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicUsize, Ordering};

static NEXT_ID: AtomicUsize = AtomicUsize::new(0);

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn check(source: &str, line: usize, column: usize) -> Output {
    let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
    let dir = std::env::temp_dir().join(format!("loi-completion-{}-{id}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("main.loi");
    fs::write(&path, source).expect("write source");
    Command::new(loi())
        .arg("complete")
        .arg(&path)
        .arg("--line")
        .arg(line.to_string())
        .arg("--column")
        .arg(column.to_string())
        .arg("--lib-dir")
        .arg(repo_lib())
        .output()
        .expect("loi complete should run")
}

fn labels(output: &Output) -> Vec<String> {
    assert!(
        output.status.success(),
        "complete should succeed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert!(
        output.stderr.is_empty(),
        "complete must not write diagnostics: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let json = String::from_utf8(output.stdout.clone()).expect("UTF-8 JSON");
    let trimmed = json.trim_end();
    assert!(
        trimmed.starts_with('[') && trimmed.ends_with(']'),
        "bad JSON: {json}"
    );
    json.split("\"label\":\"")
        .skip(1)
        .filter_map(|entry| entry.split('"').next())
        .map(str::to_string)
        .collect()
}

#[test]
fn completion_offers_keywords_intrinsics_and_declarations() {
    let source = "flow main => i32 {\n    mut alpha: i32 <- 1\n    \n}\n";
    let items = labels(&check(source, 3, 5));
    for label in ["flow", "mut", "print_int", "alpha"] {
        assert!(
            items.iter().any(|item| item == label),
            "missing {label}: {items:?}"
        );
    }
    // The empty prefix is capped at 50 items; ask with a prefix to reach the
    // tail of the canonical keyword set.
    let source = "flow main => i32 {\n    => pro\n}\n";
    let items = labels(&check(source, 2, 11));
    assert!(
        items.iter().any(|item| item == "protect"),
        "missing protect: {items:?}"
    );
}

#[test]
fn completion_filters_by_prefix_and_declaration_position() {
    let source =
        "flow main => i32 {\n    mut alpha: i32 <- 1\n    mut beta: i32 <- 2\n    => alp\n}\n";
    let items = labels(&check(source, 4, 11));
    assert!(
        items.iter().any(|item| item == "alpha"),
        "expected alpha: {items:?}"
    );
    assert!(
        !items.iter().any(|item| item == "beta"),
        "unexpected beta: {items:?}"
    );
}

#[test]
fn completion_uses_an_import_alias_as_a_module_name() {
    let source =
        "open import \"stdlib/std.loi\" as standard\n\nflow main => i32 {\n    => sta\n}\n";
    let output = check(source, 4, 10);
    let json = String::from_utf8(output.stdout.clone()).expect("UTF-8 JSON");
    let items = labels(&output);
    assert!(
        items.iter().any(|item| item == "standard"),
        "expected alias: {items:?}"
    );
    assert!(
        json.contains("\"kind\":8"),
        "module kind should be 8: {json}"
    );
}

#[test]
fn completion_works_on_an_unfinished_expression() {
    let source = "flow main => i32 {\n    => pr\n}\n";
    let items = labels(&check(source, 2, 10));
    for label in ["print", "print_int", "print_float", "protect"] {
        assert!(
            items.iter().any(|item| item == label),
            "missing {label}: {items:?}"
        );
    }
}

#[test]
fn completion_requires_a_valid_one_based_position() {
    let source = "flow main => i32 {\n    => 0\n}\n";
    let dir = std::env::temp_dir().join(format!("loi-completion-args-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("main.loi");
    fs::write(&path, source).expect("write source");

    let missing = Command::new(loi())
        .arg("complete")
        .arg(&path)
        .output()
        .expect("loi complete should run");
    assert_eq!(missing.status.code(), Some(2));

    for value in ["0", "nope"] {
        let invalid = Command::new(loi())
            .arg("complete")
            .arg(&path)
            .arg("--line")
            .arg(value)
            .arg("--column")
            .arg("1")
            .output()
            .expect("loi complete should run");
        assert_eq!(
            invalid.status.code(),
            Some(2),
            "line {value} should be rejected"
        );
    }
}

#[test]
fn line_and_column_are_only_valid_for_completion() {
    let dir = std::env::temp_dir().join(format!("loi-completion-mode-{}", std::process::id()));
    fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("main.loi");
    fs::write(&path, "flow main => i32 {\n    => 0\n}\n").expect("write source");
    let output = Command::new(loi())
        .arg("check")
        .arg(&path)
        .arg("--line")
        .arg("1")
        .output()
        .expect("loi check should run");
    assert_eq!(output.status.code(), Some(2));
    assert!(
        String::from_utf8_lossy(&output.stderr).contains("only supported by 'complete'"),
        "unexpected error: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn completion_json_is_deterministic() {
    let source = "flow main => i32 {\n    mut alpha: i32 <- 1\n    => al\n}\n";
    let first = check(source, 3, 9);
    let second = check(source, 3, 9);
    assert_eq!(
        first.stdout, second.stdout,
        "completion output should be stable"
    );
}

#[test]
fn completion_offers_every_canonical_keyword() {
    // Use a distinct prefix per keyword: the empty prefix is capped at 50
    // items, so it cannot prove that the tail of the canonical set is present.
    for label in ["clone", "quote", "splice", "unquote"] {
        let prefix = &label[..3];
        let source = format!("flow main => i32 {{\n    => {prefix}\n}}\n");
        let items = labels(&check(&source, 2, 8 + prefix.len()));
        assert!(
            items.iter().any(|item| item == label),
            "missing canonical keyword {label}: {items:?}"
        );
    }
}

fn repo_lib() -> std::path::PathBuf {
    std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib")
}

/// Split a source with a `|` cursor marker into text plus a 1-based position.
fn with_cursor(source: &str) -> (String, usize, usize) {
    let index = source.find('|').expect("cursor marker");
    let before = &source[..index];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (source.replace('|', ""), line, column)
}

fn labels_at(source: &str) -> Vec<String> {
    let (text, line, column) = with_cursor(source);
    labels(&check(&text, line, column))
}

#[test]
fn completion_lists_only_the_aliased_modules_exports() {
    let items = labels_at("import os\n\nflow main => i32 {\n    => os::en|\n}\n");
    assert!(
        items.iter().any(|item| item == "env"),
        "expected os::env: {items:?}"
    );
    assert!(
        !items.iter().any(|item| item == "trim"),
        "another module leaked into os:: completion: {items:?}"
    );
    assert!(
        !items.iter().any(|item| item == "main"),
        "own declarations leaked into os:: completion: {items:?}"
    );
}

#[test]
fn completion_lists_shape_fields_after_a_dot() {
    let items = labels_at(
        "shape Point {\n    x: i32\n    y: i32\n}\n\nflow main => i32 {\n    mut p: Point\n    => p.|x\n}\n",
    );
    for label in ["x", "y"] {
        assert!(
            items.iter().any(|item| item == label),
            "missing field {label}: {items:?}"
        );
    }
    assert!(
        !items.iter().any(|item| item == "print"),
        "scope names leaked into field completion: {items:?}"
    );
}

#[test]
fn completion_follows_nested_fields() {
    let items = labels_at(
        "shape Vec2 {\n    x: f64\n    y: f64\n}\n\nshape Particle {\n    pos: Vec2\n}\n\nflow main => i32 {\n    mut p: Particle\n    => p.pos.|x\n}\n",
    );
    for label in ["x", "y"] {
        assert!(
            items.iter().any(|item| item == label),
            "missing nested field {label}: {items:?}"
        );
    }
    assert!(
        !items.iter().any(|item| item == "pos"),
        "nested completion used the wrong receiver: {items:?}"
    );
}

#[test]
fn completion_offers_types_after_a_colon() {
    let items = labels_at(
        "shape Point {\n    x: i32\n}\n\nflow main => i32 {\n    mut p: |Point\n    => 0\n}\n",
    );
    for label in ["Point", "i32", "u8", "bool"] {
        assert!(
            items.iter().any(|item| item == label),
            "missing type {label}: {items:?}"
        );
    }
    assert!(
        !items.iter().any(|item| item == "flow"),
        "keywords leaked into type completion: {items:?}"
    );
}

#[test]
fn completion_does_not_leak_namespace_members_without_open() {
    let items = labels_at("import os\n\nflow main => i32 {\n    => en|\n}\n");
    assert!(
        !items.iter().any(|item| item == "env"),
        "namespace member leaked without open import: {items:?}"
    );
}

#[test]
fn completion_respects_open_imports() {
    let items = labels_at("open import os\n\nflow main => i32 {\n    => en|\n}\n");
    assert!(
        items.iter().any(|item| item == "env"),
        "open import did not expose os::env: {items:?}"
    );
}

#[test]
fn completion_lists_the_parameters_of_the_flow_being_called() {
    let source = "flow clamp\n    <- v: f64\n    <- lo: f64\n    <- hi: f64\n    => f64\n{\n    => v\n}\n\nflow main => i32 {\n    clamp(|0, 0, 0)\n    => 0\n}\n";
    let (text, line, column) = with_cursor(source);
    let output = check(&text, line, column);
    assert_eq!(labels(&output), vec!["v", "lo", "hi"]);
    let json = String::from_utf8(output.stdout).expect("UTF-8 JSON");
    assert!(
        json.contains(r#""detail":"<- v: f64""#),
        "parameter type missing: {json}"
    );
    assert!(
        !json.contains("\"label\":\"print_int\""),
        "scope names leaked into argument completion: {json}"
    );
}

#[test]
fn completion_shows_direction_and_type_of_the_next_argument() {
    let source = "flow bounce\n    <-> p: Particle\n    <- axis: u8\n{\n}\n\nflow main => i32 {\n    bounce(<-> |0, 0)\n    => 0\n}\n";
    let (text, line, column) = with_cursor(source);
    let output = check(&text, line, column);
    assert_eq!(labels(&output), vec!["p", "axis"]);
    let json = String::from_utf8(output.stdout).expect("UTF-8 JSON");
    assert!(
        json.contains(r#""detail":"<-> p: Particle""#),
        "inout direction missing: {json}"
    );
}

#[test]
fn completion_respects_an_item_import() {
    // `pid` lives in `os::env` and has no `os/pid.loi` file, so this can only
    // be the item import, not a nested module import.
    let items = labels_at("import os::pid\n\nflow main => i32 {\n    => pi|\n}\n");
    assert!(
        items.iter().any(|item| item == "pid"),
        "item import did not expose pid: {items:?}"
    );
    let items = labels_at("import os::pid\n\nflow main => i32 {\n    => has|\n}\n");
    assert!(
        !items.iter().any(|item| item == "has_env"),
        "item import exposed a sibling name: {items:?}"
    );
}
