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

/// The persistent `.lmi` parser cache is per module: editing one module's
/// private body must still reconstruct every unchanged module from its
/// compiled interface.
#[test]
fn interface_cache_reuses_unchanged_modules_after_a_private_edit() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("interface-private");
    write(
        &dir,
        "b.loi",
        "flow helper\n    => i32\n{\n    => 1\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + helper()\n}\n",
    );
    write(
        &dir,
        "a.loi",
        "import \"b.loi\" as b\n\nopen flow main\n    => i32\n{\n    => b::add(1, 2)\n}\n",
    );
    let first = run_loi(&dir, &["build", "a.loi", "-o", "app", "--timings"]);
    assert_success(&first);
    let lmi_dir = dir.join("app.loi-cache").join("lmi");
    assert!(
        lmi_dir.is_dir() && fs::read_dir(&lmi_dir).unwrap().count() >= 2,
        "expected one compiled interface per module"
    );

    write(
        &dir,
        "b.loi",
        "flow helper\n    => i32\n{\n    => 2\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + helper()\n}\n",
    );
    let second = run_loi(&dir, &["build", "a.loi", "-o", "app", "--timings"]);
    assert_success(&second);
    let report = stderr(&second);
    assert!(
        report.contains("parse: 1 hit, 1 miss"),
        "unchanged importer should come from its .lmi: {report}"
    );
    assert!(
        report.contains("check: 0 hit, 1 miss"),
        "a source edit must re-run the whole-program checker: {report}"
    );
}

/// Changing only the compiler flags changes no semantic input. The checker and
/// monomorphizer stage caches must therefore avoid re-running.
#[test]
fn flag_only_rebuild_reuses_checker_and_monomorphizer_results() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("stage-cache-flags");
    write(
        &dir,
        "main.loi",
        "open flow main\n    => i32\n{\n    => 0\n}\n",
    );
    let first = run_loi(&dir, &["build", "main.loi", "-o", "app", "--debug"]);
    assert_success(&first);
    let second = run_loi(
        &dir,
        &["build", "main.loi", "-o", "app", "--release", "--timings"],
    );
    assert_success(&second);
    let report = stderr(&second);
    assert!(
        report.contains("parse: 1 hit, 0 miss"),
        "source is unchanged: {report}"
    );
    assert!(
        report.contains("check: 1 hit, 0 miss"),
        "checker result should be reused: {report}"
    );
    assert!(
        report.contains("monomorphize: 1 hit, 0 miss"),
        "monomorphization result should be reused: {report}"
    );
}

/// A unit only depends on its own import closure. A public interface edit in
/// an unrelated module must not recompile the other units.
#[test]
fn unrelated_module_interface_change_keeps_other_units_reusable() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("unrelated-interface");
    multi_project(&dir);
    write(
        &dir,
        "src/unrelated.loi",
        "open flow unrelated\n    => i32\n{\n    => 1\n}\n",
    );
    let args = [
        "build",
        "src/main.loi",
        "src/other.loi",
        "src/unrelated.loi",
        "-o",
        "out",
        "--obj-dir",
        "obj",
        "--explain",
    ];
    assert_success(&run_loi(&dir, &args));
    let main_before = hash(&dir.join("obj/main.o"));
    let other_before = hash(&dir.join("obj/other.o"));

    let unrelated = dir.join("src/unrelated.loi");
    let mut source = fs::read_to_string(&unrelated).unwrap();
    source.push_str("\nopen flow extra\n    => i32\n{\n    => 2\n}\n");
    fs::write(&unrelated, source).unwrap();

    let output = run_loi(&dir, &args);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("recompiled unrelated: source changed"),
        "the edited module itself must rebuild: {report}"
    );
    assert!(
        report.contains("objects: 2 reused, 1 recompiled"),
        "only the unrelated unit should rebuild: {report}"
    );
    assert_eq!(hash(&dir.join("obj/main.o")), main_before);
    assert_eq!(hash(&dir.join("obj/other.o")), other_before);
}

/// `top -> mid -> base`: an interface edit in `base` reaches `top` through
/// `mid`, while an independent unit stays reusable.
fn transitive_project(dir: &Path) {
    write(
        dir,
        "src/base.loi",
        "open flow base_value\n    => i32\n{\n    => 1\n}\n",
    );
    write(
        dir,
        "src/mid.loi",
        "import \"base.loi\" as b\n\nopen flow mid_value\n    => i32\n{\n    => b::base_value()\n}\n",
    );
    write(
        dir,
        "src/top.loi",
        "import \"mid.loi\" as m\n\nopen flow main\n    => i32\n{\n    => m::mid_value()\n}\n",
    );
    write(
        dir,
        "src/solo.loi",
        "open flow solo\n    => i32\n{\n    => 9\n}\n",
    );
}

fn build_transitive(dir: &Path, extra: &[&str]) -> Output {
    let mut args = vec![
        "build",
        "src/top.loi",
        "src/solo.loi",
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
fn transitive_interface_change_invalidates_real_dependents_only() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("transitive-interface");
    transitive_project(&dir);
    assert_success(&build_transitive(&dir, &[]));
    let solo_before = hash(&dir.join("obj/solo.o"));

    let base = dir.join("src/base.loi");
    let mut source = fs::read_to_string(&base).unwrap();
    source.push_str("\nopen flow extra\n    => i32\n{\n    => 2\n}\n");
    fs::write(&base, source).unwrap();

    let output = build_transitive(&dir, &[]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("recompiled top: dependency 'mid' interface changed"),
        "the interface change must propagate transitively through `mid`: {report}"
    );
    assert!(
        report.contains("objects: 1 reused, 1 recompiled"),
        "the independent unit must stay reusable: {report}"
    );
    assert_eq!(
        hash(&dir.join("obj/solo.o")),
        solo_before,
        "unrelated unit must not be rebuilt"
    );
}

#[test]
fn transitive_private_change_stays_in_the_owning_unit() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("transitive-private");
    transitive_project(&dir);
    assert_success(&build_transitive(&dir, &[]));
    let solo_before = hash(&dir.join("obj/solo.o"));
    let top_before = hash(&dir.join("obj/top.o"));

    let base = dir.join("src/base.loi");
    let source = fs::read_to_string(&base).unwrap().replace("=> 1", "=> 3");
    fs::write(&base, source).unwrap();

    let output = build_transitive(&dir, &[]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("recompiled base: source changed"),
        "the owning module must be recompiled: {report}"
    );
    assert!(
        report.contains("objects: 1 reused, 1 recompiled"),
        "a private body edit must not invalidate the independent unit: {report}"
    );
    assert_ne!(hash(&dir.join("obj/top.o")), top_before);
    assert_eq!(hash(&dir.join("obj/solo.o")), solo_before);
}

/// A truncated or hand-edited stage cache is not trusted. The build must fall
/// back to running the pass and rewrite a valid cache entry.
#[test]
fn corrupted_stage_cache_is_discarded_and_rebuilt() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("corrupt-stage-cache");
    write(
        &dir,
        "b.loi",
        "flow helper\n    => i32\n{\n    => 1\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + helper()\n}\n",
    );
    write(
        &dir,
        "a.loi",
        "import \"b.loi\" as b\n\nopen flow main\n    => i32\n{\n    => b::add(1, 2)\n}\n",
    );
    assert_success(&run_loi(&dir, &["build", "a.loi", "-o", "app"]));
    let stages = dir.join("app.loi-cache").join("stages");
    let files = fs::read_dir(&stages)
        .expect("stage cache directory should exist")
        .map(|entry| entry.expect("readable entry").path())
        .collect::<Vec<_>>();
    assert!(files.len() >= 2, "expected checker and mono entries");
    for path in &files {
        fs::write(path, "{ this is not a cache entry").unwrap();
    }

    let rebuild = run_loi(
        &dir,
        &["build", "a.loi", "-o", "app", "--rebuild", "--timings"],
    );
    assert_success(&rebuild);
    let report = stderr(&rebuild);
    assert!(
        report.contains("check: 0 hit, 1 miss"),
        "a corrupt checker cache must be re-run: {report}"
    );
    assert!(
        report.contains("monomorphize: 0 hit, 1 miss"),
        "a corrupt mono cache must be re-run: {report}"
    );
    for path in &files {
        let text = fs::read_to_string(path).expect("rewritten cache should be readable");
        assert_ne!(text, "{ this is not a cache entry");
        assert!(
            text.trim_start().starts_with('[') || text.trim_start().starts_with('{'),
            "{} should contain a JSON payload",
            path.display()
        );
    }
}

/// Debug and release use different arithmetic lowering, so their objects are
/// not interchangeable. The semantic stages themselves only see the AST and
/// may still be reused.
#[test]
fn profile_change_rebuilds_objects_and_keeps_semantic_stages_reusable() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("profile-objects");
    multi_project(&dir);
    assert_success(&build_multi(&dir, &["--debug"]));
    let main_debug = hash(&dir.join("obj/main.o"));
    let other_debug = hash(&dir.join("obj/other.o"));

    let output = build_multi(&dir, &["--release", "--timings"]);
    assert_success(&output);
    let report = stderr(&output);
    assert!(
        report.contains("configuration changed: every module is invalid"),
        "a profile change is a configuration change: {report}"
    );
    assert!(
        report.contains("objects: 0 reused, 2 recompiled"),
        "debug objects must not be reused for release: {report}"
    );
    assert!(
        report.contains("check: 1 hit, 0 miss"),
        "the checker only sees the AST and may be reused: {report}"
    );
    assert!(
        report.contains("monomorphize: 1 hit, 0 miss"),
        "the monomorphizer only sees the AST and may be reused: {report}"
    );
    // The artifacts must actually be regenerated, not merely relabelled.
    assert!(
        hash(&dir.join("obj/main.o")) != main_debug
            || hash(&dir.join("obj/other.o")) != other_debug,
        "at least one object should differ after the profile change"
    );
}
