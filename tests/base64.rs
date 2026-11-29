use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loi-base64-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn has_c_compiler() -> bool {
    Command::new("cc")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn write_program(dir: &Path, imports: &[&str], body: &str) -> PathBuf {
    let mut source = String::new();
    for name in imports {
        source.push_str(&format!(
            "import \"{}\"\n",
            repo_root().join("lib").join(name).display()
        ));
    }
    source.push_str(body);
    let path = dir.join("main.loi");
    fs::write(&path, source).expect("program should be writable");
    path
}

fn check(path: &Path) {
    let output = Command::new(loi())
        .arg("check")
        .arg(path)
        .output()
        .expect("loi check should run");
    assert!(
        output.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_program(name: &str, imports: &[&str], body: &str) -> String {
    let dir = test_dir(name);
    let program = write_program(&dir, imports, body);
    check(&program);
    if !has_c_compiler() {
        let _ = fs::remove_dir_all(&dir);
        return String::new();
    }
    let executable = dir.join("program");
    let built = Command::new(loi())
        .arg("build")
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .arg("--c-source")
        .arg(repo_root().join("lib").join("stdio_shim.c"))
        .output()
        .expect("loi build should run");
    assert!(
        built.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    let run = Command::new(&executable)
        .output()
        .expect("built program should run");
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(run.status.code(), Some(0));
    String::from_utf8(run.stdout).expect("output should be text")
}

#[test]
fn base64_round_trips_all_padding_lengths() {
    let body = r#"
open flow check_case
    <- text: [u8]
    => i32
{
    encoded <- base64_encode(text)
    decoded <- base64_decode(encoded)
    if not str_eq(decoded, text) {
        => 1
    }
    print(encoded)
    print("\n")
    => 0
}

open flow main
    => i32
{
    protect {
        if check_case("") != 0 { => 1 }
        if check_case("f") != 0 { => 1 }
        if check_case("fo") != 0 { => 1 }
        if check_case("foo") != 0 { => 1 }
        if check_case("foob") != 0 { => 1 }
        if check_case("fooba") != 0 { => 1 }
        if check_case("foobar") != 0 { => 1 }
    }
    => 0
}
"#;
    let out = run_program(
        "round-trip",
        &["encoding/base64.loi", "std/str.loi"],
        body,
    );
    if out.is_empty() {
        return;
    }
    assert_eq!(
        out,
        "\nZg==\nZm8=\nZm9v\nZm9vYg==\nZm9vYmE=\nZm9vYmFy\n"
    );
}

#[test]
fn base64_aliases_are_available_from_facades_and_the_broad_package() {
    let body = r#"
open flow main
    => i32
{
    protect {
        narrow <- base64::encode("Loi")
        broad <- base64_encode("Loi")
        if not str_eq(narrow, broad) {
            => 1
        }
        print(narrow)
        print("\n")
    }
    => 0
}
"#;
    let out = run_program(
        "facades",
        &["base64.loi", "encoding.loi", "std/str.loi"],
        body,
    );
    if out.is_empty() {
        return;
    }
    assert_eq!(out, "TG9p\n");
}
