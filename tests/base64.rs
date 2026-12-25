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
            "open import \"{}\"\n",
            repo_root().join("stdlib").join(name).display()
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

fn build_program(dir: &Path, imports: &[&str], body: &str) -> Option<PathBuf> {
    let program = write_program(dir, imports, body);
    check(&program);
    if !has_c_compiler() {
        return None;
    }
    let executable = dir.join("program");
    let built = Command::new(loi())
        .arg("build")
        .arg(&program)
        .arg("-o")
        .arg(&executable)
        .arg("--c-source")
        .arg(repo_root().join("stdlib").join("stdio_shim.c"))
        .output()
        .expect("loi build should run");
    assert!(
        built.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    Some(executable)
}

fn run_program(name: &str, imports: &[&str], body: &str) -> String {
    let dir = test_dir(name);
    let Some(executable) = build_program(&dir, imports, body) else {
        let _ = fs::remove_dir_all(&dir);
        return String::new();
    };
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
    encoded <- encode(text)
    decoded <- decode(encoded)
    if not eq(decoded, text) {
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
    let out = run_program("round-trip", &["encoding/base64.loi", "std/str.loi"], body);
    if out.is_empty() {
        return;
    }
    assert_eq!(out, "\nZg==\nZm8=\nZm9v\nZm9vYg==\nZm9vYmE=\nZm9vYmFy\n");
}

#[test]
fn base64_short_names_are_available_from_facades_and_the_broad_package() {
    let body = r#"
open flow main
    => i32
{
    protect {
        narrow <- base64::encode("Loi")
        broad <- encode("Loi")
        if not eq(narrow, broad) {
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

#[test]
fn base64_decode_rejects_invalid_input() {
    let dir = test_dir("invalid");
    let body = r#"
open flow main
    => i32
{
    protect {
        decoded <- decode("Zg")
        if decoded.len != 0 {
            => 1
        }
    }
    => 0
}
"#;
    let Some(executable) = build_program(&dir, &["encoding/base64.loi"], body) else {
        let _ = fs::remove_dir_all(&dir);
        return;
    };
    let run = Command::new(&executable)
        .output()
        .expect("built program should run");
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(run.status.code(), Some(1));
    // The runtime prefixes the message and appends the compiled source
    // position, so assert the message exactly and the pointer's target file.
    let actual = String::from_utf8_lossy(&run.stderr).to_string();
    assert!(
        actual.starts_with("panic: decode: input length is not a multiple of four"),
        "unexpected panic output: {actual}"
    );
    assert!(
        actual.contains("\n\n  --> ") && actual.contains("main.loi:"),
        "panic should point at the compiled source: {actual}"
    );
    assert_eq!(
        actual.matches("panic: ").count(),
        1,
        "duplicate panic: {actual}"
    );
}
