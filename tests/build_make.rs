use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn has_c_compiler() -> bool {
    Command::new("cc")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn has_tcc_compiler() -> bool {
    Command::new("tcc")
        .arg("-version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn test_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "loi-build-make-{}-{name}-{nanos}",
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

fn init_demo(dir: &Path) {
    let output = Command::new(loi())
        .arg("init")
        .arg("demo")
        .current_dir(dir)
        .output()
        .expect("loi init should run");
    assert!(
        output.status.success(),
        "loi init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_make(project: &Path, env: &[(&str, &str)]) -> Output {
    let mut command = Command::new(loi());
    command.arg("make").current_dir(project);
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("loi make should run")
}

fn assert_make_success(output: &Output) -> String {
    assert!(
        output.status.success(),
        "loi make failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

fn run_executable(path: &Path) -> String {
    let output = Command::new(path)
        .output()
        .expect("built executable should run");
    assert!(
        output.status.success(),
        "{} failed: {}",
        path.display(),
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8_lossy(&output.stdout).into_owned()
}

#[test]
fn generated_scaffold_uses_the_build_model() {
    let dir = test_dir("scaffold-model");
    init_demo(&dir);
    let build = fs::read_to_string(dir.join("demo/build.loi")).expect("build.loi should exist");
    assert!(
        build.contains("build::model"),
        "scaffold does not declare the build model: {build}"
    );
    assert!(
        build.contains("build::runner"),
        "scaffold does not go through the make runner: {build}"
    );
    assert!(
        !build.contains("BuildPlan"),
        "scaffold still emits the legacy build plan: {build}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn make_builds_the_model_scaffold_and_caches_it() {
    if !has_c_compiler() {
        eprintln!("skipping make_builds_the_model_scaffold_and_caches_it: cc not found");
        return;
    }

    let dir = test_dir("model-make");
    init_demo(&dir);
    let project = dir.join("demo");
    let executable = project.join("output/demo");

    let stdout = assert_make_success(&run_make(&project, &[]));
    assert!(
        stdout.contains("[make] building demo (exe, debug)"),
        "unexpected stdout: {stdout}"
    );
    assert_eq!(run_executable(&executable), "hello, demo\n");
    assert!(
        project.join("output/objects/main.o").is_file(),
        "object should be written to output/objects/"
    );

    let cached = assert_make_success(&run_make(&project, &[]));
    assert!(
        cached.contains("[make] up to date"),
        "unexpected stdout: {cached}"
    );

    fs::write(
        project.join("src/main.loi"),
        "open flow main\n    => i32\n{\n    print(\"hello again\\n\")\n    => 0\n}\n",
    )
    .expect("source should be writable");
    let rebuilt = assert_make_success(&run_make(&project, &[]));
    assert!(
        rebuilt.contains("[make] building demo (exe, debug)"),
        "unexpected stdout: {rebuilt}"
    );
    assert_eq!(run_executable(&executable), "hello again\n");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn make_honors_the_legacy_kind_override() {
    if !has_c_compiler() {
        eprintln!("skipping make_honors_the_legacy_kind_override: cc not found");
        return;
    }

    let dir = test_dir("model-make-lib");
    init_demo(&dir);
    let project = dir.join("demo");
    let stdout = assert_make_success(&run_make(&project, &[("LOI_BUILD_TARGET", "lib")]));
    assert!(
        stdout.contains("[make] building demo (lib, debug)"),
        "unexpected stdout: {stdout}"
    );
    assert!(
        project.join("output/libdemo.a").is_file(),
        "static library should be written to output/"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn make_forces_a_rebuild_from_the_environment() {
    if !has_c_compiler() {
        eprintln!("skipping make_forces_a_rebuild_from_the_environment: cc not found");
        return;
    }

    let dir = test_dir("model-make-rebuild");
    init_demo(&dir);
    let project = dir.join("demo");
    let first = assert_make_success(&run_make(&project, &[]));
    assert!(first.contains("[make] building"), "unexpected: {first}");
    let cached = assert_make_success(&run_make(&project, &[]));
    assert!(cached.contains("[make] up to date"), "unexpected: {cached}");
    let rebuilt = assert_make_success(&run_make(&project, &[("LOI_BUILD_REBUILD", "1")]));
    assert!(
        rebuilt.contains("[make] building demo (exe, debug)"),
        "LOI_BUILD_REBUILD=1 must rebuild: {rebuilt}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn make_selects_a_declared_target_by_id() {
    if !has_c_compiler() {
        eprintln!("skipping make_selects_a_declared_target_by_id: cc not found");
        return;
    }

    let dir = test_dir("model-make-select");
    let project = dir.join("multi");
    write(
        &project,
        "src/app.loi",
        "open flow main\n    => i32\n{\n    => 0\n}\n",
    );
    write(
        &project,
        "src/tool.loi",
        "open flow main\n    => i32\n{\n    => 0\n}\n",
    );
    write(
        &project,
        "build.loi",
        r#"open import build::model
open import build::runner

open flow main
    => i32
{
    protect {
        mut project: model::Project
        model::project("multi", -> project)
        mut app: u64
        model::executable(<-> project, "app", -> app)
        model::add_source(<-> project, app, "src/app.loi")
        mut tool: u64
        model::executable(<-> project, "tool", -> tool)
        model::add_source(<-> project, tool, "src/tool.loi")
        model::default_target(<-> project, "app")
        => runner::make(<-> project)
    }
}
"#,
    );

    let stdout = assert_make_success(&run_make(&project, &[("LOI_BUILD_TARGET", "tool")]));
    assert!(
        stdout.contains("[make] building tool (exe, debug)"),
        "unexpected stdout: {stdout}"
    );
    assert!(
        project.join("output/tool").is_file(),
        "tool should be built"
    );
    assert!(
        !project.join("output/app").exists(),
        "an unrelated target must not be built"
    );

    let default = assert_make_success(&run_make(&project, &[]));
    assert!(
        default.contains("[make] building app (exe, debug)"),
        "unexpected stdout: {default}"
    );
    assert!(project.join("output/app").is_file(), "app should be built");
    let _ = fs::remove_dir_all(&dir);
}


#[test]
fn make_builds_with_tcc_backend_when_available() {
    if !has_c_compiler() {
        eprintln!("skipping make_builds_with_tcc_backend_when_available: cc not found");
        return;
    }
    if !has_tcc_compiler() {
        eprintln!("skipping make_builds_with_tcc_backend_when_available: tcc not found");
        return;
    }

    let dir = test_dir("model-make-tcc");
    init_demo(&dir);
    let project = dir.join("demo");
    let executable = project.join("output/demo");

    let stdout = assert_make_success(&run_make(&project, &[]));
    assert!(
        stdout.contains("[make] building demo (exe, debug)"),
        "unexpected stdout: {stdout}"
    );
    assert_eq!(run_executable(&executable), "hello, demo\n");

    let cached = assert_make_success(&run_make(&project, &[]));
    assert!(
        cached.contains("[make] up to date"),
        "unexpected stdout: {cached}"
    );

    let _ = fs::remove_dir_all(&dir);
}
