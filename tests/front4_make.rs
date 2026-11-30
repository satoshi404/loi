//! Frente 4 acceptance: each substantial example must also build through the
//! declarative `loi make` path, not only through a direct `loi build`.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loi-front4-make-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn scaffold(dir: &Path) -> PathBuf {
    let output = Command::new(loi())
        .arg("init")
        .arg("front4")
        .current_dir(dir)
        .output()
        .expect("loi init should run");
    assert!(
        output.status.success(),
        "loi init failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    dir.join("front4")
}

fn make_and_run(example: &str) {
    let dir = test_dir(example);
    let project = scaffold(&dir);
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    fs::copy(
        manifest.join("examples").join(format!("{example}.loi")),
        project.join("src/main.loi"),
    )
    .expect("example should be copied into the scaffold");

    let build = Command::new(loi())
        .arg("make")
        .current_dir(&project)
        .output()
        .expect("loi make should run");
    assert!(
        build.status.success(),
        "loi make failed for {example}: {}",
        String::from_utf8_lossy(&build.stderr)
    );

    let executable = project.join("output/front4");
    assert!(
        executable.is_file(),
        "loi make should write output/front4 for {example}"
    );
    let run = Command::new(&executable)
        .stdin(Stdio::null())
        .output()
        .expect("built example should run");
    assert_eq!(
        run.status.code(),
        Some(0),
        "{example} should exit 0 under loi make: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn front4_examples_build_with_loi_make() {
    for example in [
        "std_collections",
        "std_text",
        "std_io",
        "meta_code",
        "contracts",
    ] {
        make_and_run(example);
    }
}
