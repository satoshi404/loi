use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn test_dir(name: &str) -> PathBuf {
    let dir =
        std::env::temp_dir().join(format!("loi-slice-capacity-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn has_tool(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn write_program(dir: &Path, source: &str) -> PathBuf {
    let input = dir.join("program.loi");
    fs::write(&input, source).expect("source should be writable");
    input
}

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

fn build_and_run(input: &Path, backend: &str) -> Run {
    let dir = input.parent().expect("source should have a parent");
    let executable = dir.join(format!("program-{backend}"));
    let mut command = Command::new(loi());
    command.arg("build").arg(input).arg("-o").arg(&executable);
    if backend == "llvm" {
        command.arg("--backend").arg("llvm");
    }
    let build = command.output().expect("loi should run");
    assert!(
        build.status.success(),
        "{backend} build failed: {}",
        String::from_utf8_lossy(&build.stderr)
    );
    let run = Command::new(&executable)
        .output()
        .expect("built executable should run");
    Run {
        code: run.status.code(),
        stdout: String::from_utf8_lossy(&run.stdout).into_owned(),
        stderr: String::from_utf8_lossy(&run.stderr).into_owned(),
    }
}

const WITHIN_CAPACITY: &str = r#"flow set_len
    <-> s: [u64]
    <- n: u64
{
    s.len = n
}

open flow main
    => i32
{
    protect {
        mut xs: [u64]
        alloc(-> xs, u64, 4)
        xs[0] = 11
        xs[1] = 22
        set_len(<-> xs, 2)
        print_int(xs.len)
        print_int(xs[0])
        print_int(xs[1])
    }
    => 0
}
"#;

const BEYOND_CAPACITY: &str = r#"flow set_len
    <-> s: [u64]
    <- n: u64
{
    s.len = n
}

open flow main
    => i32
{
    protect {
        mut xs: [u64]
        alloc(-> xs, u64, 2)
        set_len(<-> xs, 5)
        print("unreachable\n")
    }
    => 0
}
"#;

const COMPOUND_BEYOND_CAPACITY: &str = r#"flow bump_len
    <-> s: [u64]
{
    s.len += 1
}

open flow main
    => i32
{
    protect {
        mut xs: [u64]
        alloc(-> xs, u64, 1)
        bump_len(<-> xs)
        print("unreachable\n")
    }
    => 0
}
"#;

const NESTED_PROTECT: &str = r#"open flow main
    => i32
{
    protect {
        mut xs: [u64]
        alloc(-> xs, u64, 4)
        xs.len = 2
        print_int(xs.len)
        protect {
            mut tmp: [u64]
            alloc(-> tmp, u64, 1)
            print_int(tmp.len)
        }
        xs.len = 4
        print_int(xs.len)
    }
    => 0
}
"#;

#[test]
fn slice_len_write_within_capacity_matches_c11_and_llvm() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping slice_len_write_within_capacity_matches_c11_and_llvm");
        return;
    }
    let dir = test_dir("within-capacity");
    let input = write_program(&dir, WITHIN_CAPACITY);
    let c11 = build_and_run(&input, "c");
    let llvm = build_and_run(&input, "llvm");
    let _ = fs::remove_dir_all(&dir);

    for (backend, run) in [("C11", c11), ("LLVM", llvm)] {
        assert_eq!(run.code, Some(0), "{backend} should exit 0");
        assert_eq!(run.stdout, "21122", "{backend} stdout");
        assert_eq!(run.stderr, "", "{backend} stderr");
    }
}

#[test]
fn nested_protect_preserves_outer_slice_capacity_in_both_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping nested_protect_preserves_outer_slice_capacity_in_both_backends");
        return;
    }
    let dir = test_dir("nested-protect");
    let input = write_program(&dir, NESTED_PROTECT);
    let c11 = build_and_run(&input, "c");
    let llvm = build_and_run(&input, "llvm");
    let _ = fs::remove_dir_all(&dir);

    for (backend, run) in [("C11", c11), ("LLVM", llvm)] {
        assert_eq!(run.code, Some(0), "{backend} should exit 0");
        assert_eq!(run.stdout, "214", "{backend} stdout");
        assert_eq!(run.stderr, "", "{backend} stderr");
    }
}

#[test]
fn slice_len_write_beyond_capacity_traps_in_both_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping slice_len_write_beyond_capacity_traps_in_both_backends");
        return;
    }
    let dir = test_dir("beyond-capacity");
    let input = write_program(&dir, BEYOND_CAPACITY);
    let c11 = build_and_run(&input, "c");
    let llvm = build_and_run(&input, "llvm");
    let _ = fs::remove_dir_all(&dir);

    let expected = format!(
        "error: slice length exceeds capacity\n  --> {}:5:5\n",
        input.display()
    );
    for (backend, run) in [("C11", c11), ("LLVM", llvm)] {
        assert_eq!(run.code, Some(1), "{backend} should trap");
        assert_eq!(run.stderr, expected, "{backend} trap message");
        assert_eq!(run.stdout, "", "{backend} must not continue after the trap");
    }
}

#[test]
fn compound_slice_len_write_checks_capacity_in_both_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping compound_slice_len_write_checks_capacity_in_both_backends");
        return;
    }
    let dir = test_dir("compound-beyond-capacity");
    let input = write_program(&dir, COMPOUND_BEYOND_CAPACITY);
    let c11 = build_and_run(&input, "c");
    let llvm = build_and_run(&input, "llvm");
    let _ = fs::remove_dir_all(&dir);

    let expected = format!(
        "error: slice length exceeds capacity\n  --> {}:4:5\n",
        input.display()
    );
    for (backend, run) in [("C11", c11), ("LLVM", llvm)] {
        assert_eq!(run.code, Some(1), "{backend} should trap");
        assert_eq!(run.stderr, expected, "{backend} trap message");
        assert_eq!(run.stdout, "", "{backend} must not continue after the trap");
    }
}
