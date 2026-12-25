//! Package binding metadata (`bindings.json`) and static archive linking.
//!
//! These tests use the real compiler binary and a real `ar` archive, so they
//! prove that importing a package is enough: no `--c-source`, no
//! `--cc-flag -I...` and no manual `-l`/`.a` spelling is required.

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
        "loi-bindings-{}-{name}-{nanos}",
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

fn has_tool(tool: &str) -> bool {
    Command::new(tool)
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

/// A package whose public flow is a C shim. The shim needs the package's
/// include directory and define, and calls into a static archive.
fn static_package(dir: &Path, scale: i32) -> PathBuf {
    write(
        dir,
        "pkg/pkg.loi",
        "open extern flow pkg_twice\n    <- x: i32\n    => i32\n",
    );
    write(dir, "pkg/include/pkg.h", "int pkg_raw_add(int a, int b);\n");
    write(
        dir,
        "pkg/pkg_shim.c",
        "#include \"pkg.h\"\n\
         #ifndef PKG_SCALE\n\
         #error PKG_SCALE must be defined by bindings.json\n\
         #endif\n\
         int pkg_twice(int x) { return pkg_raw_add(x, 0) * PKG_SCALE; }\n",
    );
    write(
        dir,
        "pkg/lib/pkg_raw.c",
        "int pkg_raw_add(int a, int b) { return a + b; }\n",
    );
    write(
        dir,
        "pkg/bindings.json",
        &format!(
            "{{\n\
               \"schema\": 1,\n\
               \"package\": \"pkg\",\n\
               \"include_dirs\": [\"include\"],\n\
               \"defines\": [\"PKG_SCALE={scale}\"],\n\
               \"shim\": \"pkg_shim.c\",\n\
               \"link\": {{\n\
                 \"kind\": \"static\",\n\
                 \"archives\": [\"lib/libpkg.a\"]\n\
               }}\n\
             }}\n"
        ),
    );
    write(
        dir,
        "main.loi",
        "open import \"pkg/pkg.loi\" as pkg\n\
         \n\
         open flow main\n\
             => i32\n\
         {\n\
             unsafe {\n\
                 => pkg::pkg_twice(21)\n\
             }\n\
         }\n",
    );

    // Build the static archive for real.
    let object = dir.join("pkg/lib/pkg_raw.o");
    let status = Command::new("cc")
        .arg("-std=c11")
        .arg("-c")
        .arg(dir.join("pkg/lib/pkg_raw.c"))
        .arg("-o")
        .arg(&object)
        .status()
        .expect("cc should run");
    assert!(status.success(), "fixture C source should compile");
    let status = Command::new("ar")
        .arg("rcs")
        .arg(dir.join("pkg/lib/libpkg.a"))
        .arg(&object)
        .status()
        .expect("ar should run");
    assert!(status.success(), "fixture archive should be created");

    dir.join("main.loi")
}

#[test]
fn importing_a_package_links_its_static_archive_without_ffi_flags() {
    if !has_tool("cc") || !has_tool("ar") {
        return;
    }
    let dir = test_dir("static-single");
    static_package(&dir, 2);

    let output = run_loi(&dir, &["build", "main.loi", "-o", "app"]);
    assert_success(&output);

    let run = Command::new(dir.join("app"))
        .current_dir(&dir)
        .output()
        .expect("built executable should run");
    assert_eq!(
        run.status.code(),
        Some(42),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn static_archive_links_in_the_multi_object_pipeline() {
    if !has_tool("cc") || !has_tool("ar") {
        return;
    }
    let dir = test_dir("static-multi");
    static_package(&dir, 2);

    let output = run_loi(
        &dir,
        &["build", "main.loi", "-o", "app", "--obj-dir", "obj"],
    );
    assert_success(&output);

    let run = Command::new(dir.join("app"))
        .current_dir(&dir)
        .output()
        .expect("built executable should run");
    assert_eq!(
        run.status.code(),
        Some(42),
        "stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
}

#[test]
fn changing_binding_flags_invalidates_cached_objects_and_relinks() {
    if !has_tool("cc") || !has_tool("ar") {
        return;
    }
    let dir = test_dir("flag-change");
    static_package(&dir, 2);

    assert_success(&run_loi(&dir, &["build", "main.loi", "-o", "app"]));
    let first = Command::new(dir.join("app"))
        .current_dir(&dir)
        .output()
        .expect("built executable should run");
    assert_eq!(first.status.code(), Some(42));

    // Change only the package metadata. The define reaches the shim, so the
    // program behaviour changes; the object and link must both be rebuilt.
    static_package(&dir, 3);
    let second = run_loi(&dir, &["build", "main.loi", "-o", "app", "--explain"]);
    assert_success(&second);
    let report = stderr(&second);
    assert!(
        !report.contains("cache hit"),
        "a binding change must not reuse the old build: {report}"
    );
    assert!(
        report.contains("recompiled"),
        "a binding change must recompile the object: {report}"
    );

    let run = Command::new(dir.join("app"))
        .current_dir(&dir)
        .output()
        .expect("rebuilt executable should run");
    assert_eq!(run.status.code(), Some(63));
}

#[test]
fn discovery_finds_packages_under_an_explicit_library_root() {
    let dir = test_dir("discovery-root");
    write(&dir, "root/pkg/impl.loi", "// module\n");
    write(
        &dir,
        "root/pkg/bindings.json",
        "{\"schema\":1,\"package\":\"pkg\",\"link\":{\"libs\":[\"pkg\"]}}\n",
    );
    let module = dir.join("root/pkg/impl.loi");
    let set = loi::bindings::BindingSet::discover(&[module], &[dir.join("root")])
        .expect("bindings should discover");
    assert_eq!(set.packages.len(), 1);
    assert_eq!(set.packages[0].package, "pkg");
    assert_eq!(set.libs, vec!["pkg".to_string()]);
}

#[test]
fn target_overrides_merge_with_the_package_defaults() {
    let dir = test_dir("target-merge");
    write(&dir, "pkg/pkg.loi", "// module\n");
    let key = loi::bindings::target_key();
    write(
        &dir,
        "pkg/bindings.json",
        &format!(
            "{{\n\
               \"schema\": 1,\n\
               \"package\": \"pkg\",\n\
               \"include_dirs\": [\"include\"],\n\
               \"link\": {{\"lib_dirs\": [\"lib\"], \"archives\": [\"lib/libpkg.a\"]}},\n\
               \"targets\": {{\n\
                 \"{key}\": {{\n\
                   \"include_dirs\": [\"native\"],\n\
                   \"defines\": [\"PKG_NATIVE=1\"],\n\
                   \"link\": {{\"link_flags\": [\"-lm\"]}}\n\
                 }}\n\
               }}\n\
             }}\n"
        ),
    );
    let set = loi::bindings::BindingSet::discover(&[dir.join("pkg/pkg.loi")], &[])
        .expect("bindings should discover");
    assert_eq!(set.packages.len(), 1);
    assert!(
        set.include_dirs
            .iter()
            .any(|path| path.ends_with("include")),
        "{:?}",
        set.include_dirs
    );
    assert!(
        set.include_dirs.iter().any(|path| path.ends_with("native")),
        "{:?}",
        set.include_dirs
    );
    assert_eq!(set.defines, vec!["PKG_NATIVE=1".to_string()]);
    let inputs = set.link_inputs();
    assert!(
        inputs.iter().any(|input| input.ends_with("libpkg.a")),
        "{inputs:?}"
    );
    assert!(inputs.contains(&"-lm".to_string()), "{inputs:?}");
}

#[test]
fn a_newer_schema_is_rejected_with_the_file_name() {
    let dir = test_dir("schema");
    write(&dir, "pkg/pkg.loi", "// module\n");
    write(
        &dir,
        "pkg/bindings.json",
        "{\"schema\": 999, \"package\": \"pkg\"}\n",
    );
    let error = loi::bindings::BindingSet::discover(&[dir.join("pkg/pkg.loi")], &[])
        .expect_err("a newer schema must fail");
    assert!(error.contains("bindings schema 999"), "{error}");
    assert!(error.contains("bindings.json"), "{error}");
}

#[test]
fn the_vendored_examples_discover_their_metadata_and_static_capable_links() {
    let repo = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    for (name, lib) in [("raylib", "raylib"), ("sdl2", "SDL2")] {
        let module = repo.join(format!("vendor/{name}/{name}.loi"));
        let set = loi::bindings::BindingSet::discover(&[module], &[])
            .unwrap_or_else(|error| panic!("{name}: {error}"));
        assert_eq!(set.packages.len(), 1, "{name}");
        assert!(
            set.shims
                .iter()
                .any(|path| path.ends_with(format!("{name}_shim.c"))),
            "{name}: {:?}",
            set.shims
        );
        assert!(
            set.include_dirs
                .iter()
                .any(|path| path.ends_with("include")),
            "{name}: {:?}",
            set.include_dirs
        );
        let inputs = set.link_inputs();
        assert!(
            inputs.iter().any(|input| input == &format!("-l{lib}")),
            "{name}: {inputs:?}"
        );
    }
}

#[test]
fn bind_generate_is_reproducible_and_check_catches_drift() {
    if !has_tool("python3") || !has_tool("clang") {
        return;
    }
    let dir = test_dir("bind-generate");
    write(&dir, "pkg/include/pkg.h", "int pkg_add(int a, int b);\n");
    write(
        &dir,
        "pkg/bindings.json",
        "{\n\
           \"schema\": 1,\n\
           \"package\": \"pkg\",\n\
           \"module\": \"pkg\",\n\
           \"headers\": [\"include/pkg.h\"],\n\
           \"include_dirs\": [\"include\"],\n\
           \"generated\": {\"loi\": \"pkg.loi\", \"skipped\": \"skipped.txt\"}\n\
         }\n",
    );
    let script = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("tools/bindgen/bindgen.py");
    let run = |args: &[&str]| {
        Command::new(loi())
            .args(args)
            .current_dir(&dir)
            .env("LOI_BINDGEN", &script)
            .output()
            .expect("loi should run")
    };

    let generated = run(&["bind", "generate", "pkg"]);
    assert_success(&generated);
    let generated_loi = fs::read_to_string(dir.join("pkg/pkg.loi")).expect("generated .loi");
    assert!(generated_loi.contains("open extern flow pkg_add"));
    assert!(
        generated_loi.contains("// Source header: include/pkg.h"),
        "{generated_loi}"
    );
    assert!(
        !generated_loi.contains("// Command:"),
        "reproducible output must not embed the command line: {generated_loi}"
    );
    assert!(dir.join("pkg/skipped.txt").is_file());

    let checked = run(&["bind", "generate", "--check"]);
    assert_success(&checked);
    assert!(
        stderr(&checked).contains("bindings are up to date"),
        "{}",
        stderr(&checked)
    );

    fs::write(
        dir.join("pkg/pkg.loi"),
        format!("{generated_loi}// drift\n"),
    )
    .expect("generated file should be writable");
    let drifted = run(&["bind", "generate", "pkg", "--check"]);
    assert!(!drifted.status.success(), "--check must fail on drift");
    assert!(
        stderr(&drifted).contains("out of date"),
        "{}",
        stderr(&drifted)
    );

    let listed = run(&["bind", "list"]);
    assert_success(&listed);
    assert!(
        String::from_utf8_lossy(&listed.stdout).contains("pkg"),
        "{}",
        String::from_utf8_lossy(&listed.stdout)
    );
}

#[test]
fn a_project_without_bindings_has_an_empty_set() {
    let dir = test_dir("none");
    write(
        &dir,
        "main.loi",
        "open flow main\n    => i32\n{\n    => 0\n}\n",
    );
    let set = loi::bindings::BindingSet::discover(&[dir.join("main.loi")], &[])
        .expect("discovery should succeed");
    assert!(set.is_empty());
    assert!(set.compile_flags().is_empty());
    assert!(set.link_inputs().is_empty());
    assert!(set.digest().is_empty());
}
