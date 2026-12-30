//! Verifies that every `loi` code block in `.opencode/skills/loi/SKILL.md`
//! is a complete program accepted by `loi check`.

use std::fs;
use std::path::Path;
use std::process::Command;

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn manifest_dir() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR"))
}

fn examples() -> Vec<String> {
    let path = manifest_dir().join(".opencode/skills/loi/SKILL.md");
    let text = fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()));
    let mut examples = Vec::new();
    let mut current: Option<String> = None;
    for line in text.lines() {
        if let Some(body) = current.as_mut() {
            if line.trim() == "```" {
                examples.push(current.take().expect("open code block"));
            } else {
                body.push_str(line);
                body.push('\n');
            }
        } else if line.trim() == "```loi" {
            current = Some(String::new());
        }
    }
    assert!(current.is_none(), "unclosed ```loi block in SKILL.md");
    examples
}

#[test]
fn skill_examples_pass_loi_check() {
    let examples = examples();
    assert!(
        !examples.is_empty(),
        "expected at least one ```loi example in SKILL.md"
    );

    let dir = tempfile::tempdir().expect("temporary directory should be created");
    for (index, example) in examples.iter().enumerate() {
        let path = dir.path().join(format!("skill_example_{}.loi", index + 1));
        fs::write(&path, example)
            .unwrap_or_else(|error| panic!("cannot write {}: {error}", path.display()));

        let output = Command::new(loi())
            .arg("check")
            .arg("--color")
            .arg("never")
            .arg(&path)
            .current_dir(manifest_dir())
            .output()
            .expect("loi check should run");

        assert!(
            output.status.success(),
            "skill example {} failed `loi check`:\n{}\n--- stderr ---\n{}",
            index + 1,
            example,
            String::from_utf8_lossy(&output.stderr)
        );
    }
}
