use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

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
    let dir = std::env::temp_dir().join(format!("loi-color-{}-{name}-{nanos}", std::process::id()));
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn check(dir: &Path, source: &str) {
    fs::write(dir.join("main.loi"), source).expect("source should be writable");
    let output = Command::new(loi())
        .args([
            "check",
            "main.loi",
            "--lib-dir",
            repo_lib().to_str().unwrap(),
        ])
        .current_dir(dir)
        .output()
        .expect("loi should run");
    assert!(
        output.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn color_helpers_build_and_emit_sgr_sequences() {
    let dir = test_dir("build");
    let source = "open import std::color\n\
                  \n\
                  open flow main => i32 {\n\
                      protect {\n\
                          print(color::green(\"ok\"))\n\
                          print(color::bold(\"!\"))\n\
                          line <- color::paint(\"x\", \"1;31\")\n\
                          if not color::styled(line) { => 1 }\n\
                          if color::styled(\"plain\") { => 2 }\n\
                          print(color::rgb(\"z\", 1, 2, 3))\n\
                      }\n\
                      => 0\n\
                  }\n";
    fs::write(dir.join("main.loi"), source).expect("source should be writable");
    let output = Command::new(loi())
        .args([
            "build",
            "main.loi",
            "-o",
            "app",
            "--lib-dir",
            repo_lib().to_str().unwrap(),
        ])
        .current_dir(&dir)
        .output()
        .expect("loi should run");
    assert!(
        output.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = Command::new(dir.join("app"))
        .output()
        .expect("built program should run");
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&run.stdout),
        "\x1b[32mok\x1b[0m\x1b[1m!\x1b[0m\x1b[38;2;1;2;3mz\x1b[0m"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn every_short_name_resolves_through_a_logical_import() {
    let dir = test_dir("names");
    let source = "open import std::color\n\
                  \n\
                  open flow main {\n\
                      protect {\n\
                          print(color::red(\"a\"))\n\
                          print(color::green(\"b\"))\n\
                          print(color::yellow(\"c\"))\n\
                          print(color::blue(\"d\"))\n\
                          print(color::magenta(\"e\"))\n\
                          print(color::cyan(\"f\"))\n\
                          print(color::white(\"g\"))\n\
                          print(color::black(\"h\"))\n\
                          print(color::bold(\"i\"))\n\
                          print(color::dim(\"j\"))\n\
                          print(color::italic(\"k\"))\n\
                          print(color::underline(\"l\"))\n\
                          print(color::reset())\n\
                          print(color::rgb(\"m\", 4, 5, 6))\n\
                      }\n\
                  }\n";
    check(&dir, source);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn broad_std_import_exposes_the_color_helpers() {
    let dir = test_dir("broad");
    let std = repo_lib().join("std.loi");
    let std = std.display().to_string().replace('\\', "/");
    let source = format!(
        "open import \"{}\"\n\
         \n\
         open flow main {{\n\
             protect {{\n\
                 print(std::red(\"a\"))\n\
                 print(std::bold(\"b\"))\n\
                 print(std::rgb(\"c\", 7, 8, 9))\n\
             }}\n\
         }}\n",
        std
    );
    check(&dir, &source);
    let _ = fs::remove_dir_all(&dir);
}
