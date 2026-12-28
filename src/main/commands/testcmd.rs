//! `loi test`: build and run the tests of a project.

use super::*;

pub(crate) fn run_tests(paths: &[PathBuf]) {
    let self_path = env::current_exe().unwrap_or_else(|_| PathBuf::from("loi"));
    let lib_dir = toolchain_lib_dir();
    let files = discover_test_files(paths);
    if files.is_empty() {
        eprintln!("loi: no test files found (expected tests/*.loi or *_test.loi)");
        process::exit(2);
    }

    let mut total = 0usize;
    let mut failed = 0usize;
    for file in &files {
        let (file_total, file_failed) = run_test_file(file, &self_path, lib_dir.as_deref());
        total += file_total;
        failed += file_failed;
    }

    println!();
    if failed == 0 {
        println!("test result: ok. {total} passed; 0 failed");
    } else {
        println!(
            "test result: FAILED. {} passed; {} failed",
            total.saturating_sub(failed),
            failed
        );
        process::exit(1);
    }
}

/// Test files named on the command line, else `tests/**/*.loi`, else
/// `*_test.loi` under the current directory.
pub(crate) fn discover_test_files(paths: &[PathBuf]) -> Vec<PathBuf> {
    let mut files: Vec<PathBuf> = paths.to_vec();
    if files.is_empty() {
        // Recursively collect *.loi under tests/ (any depth).
        fn walk(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
            if let Ok(entries) = fs::read_dir(dir) {
                for entry in entries.flatten() {
                    let p = entry.path();
                    if p.is_dir() {
                        walk(&p, out);
                    } else if p.extension().and_then(|e| e.to_str()) == Some("loi") {
                        out.push(p);
                    }
                }
            }
        }
        if std::path::Path::new("tests").is_dir() {
            walk(std::path::Path::new("tests"), &mut files);
        }
        if files.is_empty() {
            // Recursively collect *_test.loi anywhere in cwd.
            fn walk_test(dir: &std::path::Path, out: &mut Vec<PathBuf>) {
                if let Ok(entries) = fs::read_dir(dir) {
                    for entry in entries.flatten() {
                        let p = entry.path();
                        if p.is_dir() {
                            // Skip the tests/ dir already handled and hidden dirs.
                            let name = p.file_name().and_then(|n| n.to_str()).unwrap_or("");
                            if name.starts_with('.') {
                                continue;
                            }
                            walk_test(&p, out);
                        } else if let Some(name) = p.file_name().and_then(|n| n.to_str())
                            && name.ends_with("_test.loi")
                        {
                            out.push(p);
                        }
                    }
                }
            }
            walk_test(std::path::Path::new("."), &mut files);
        }
    }
    files.sort();
    files
}

/// Names of the zero-argument flows whose name starts with `test_`.
pub(crate) fn test_function_names(file: &Path, source: &str) -> Vec<String> {
    let tokens = loi::tokenize(source, &file.display().to_string()).unwrap_or_default();
    let program = loi::parser::parse(tokens).ok();
    let mut test_names: Vec<String> = Vec::new();
    if let Some(program) = program {
        for item in &program.items {
            if let loi::ast::Item::Function(f) = item
                && f.name.starts_with("test_")
                && f.params.is_empty()
            {
                test_names.push(f.name.clone());
            }
        }
    }
    test_names
}

/// Source of the harness that calls each test flow and counts failures.
pub(crate) fn test_harness_source(source: &str, test_names: &[String]) -> String {
    let mut content = String::new();
    // Built-in assertion helpers available to every test_ flow without imports.
    content.push_str("open flow assert\n    <- condition: bool\n    => i32\n{\n    if not condition {\n        print(\"assertion failed\\n\")\n        => 1\n    }\n    => 0\n}\n\n");
    // Embed the test file's source so the assertion helpers above are in
    // the same module scope as the test_ flows.
    content.push_str(source);
    content.push_str("\n\n");
    content.push_str("open flow main\n    => i32\n{\n    mut failures: i32 <- 0\n");
    for name in test_names {
        content.push_str(&format!("    mut r_{}: i32\n", name));
        content.push_str(&format!("    unsafe {{ r_{} = {}() }}\n", name, name));
        content.push_str(&format!(
            "    if r_{} != 0 {{\n        print(\"test {} ... FAILED\\n\")\n        failures = failures + 1\n    }} else {{\n        print(\"test {} ... ok\\n\")\n    }}\n",
            name, name, name
        ));
    }
    content.push_str("    => failures\n}\n");
    content
}

/// Build and run one test file. Returns `(total, failed)` test counts.
pub(crate) fn run_test_file(
    file: &Path,
    self_path: &Path,
    lib_dir: Option<&Path>,
) -> (usize, usize) {
    let source = match fs::read_to_string(file) {
        Ok(s) => s,
        Err(error) => {
            eprintln!("loi: {}: {error}", file.display());
            return (0, 1);
        }
    };
    let test_names = test_function_names(file, &source);
    if test_names.is_empty() {
        println!("{}: no test_ flows found", file.display());
        return (0, 0);
    }

    // Build a harness that calls each test flow.
    let dir = std::env::temp_dir().join(format!(
        "loi-test-{}-{}",
        std::process::id(),
        file.file_stem().and_then(|s| s.to_str()).unwrap_or("t")
    ));
    let _ = fs::remove_dir_all(&dir);
    let _ = fs::create_dir_all(&dir);
    let harness = dir.join("harness.loi");
    let content = test_harness_source(&source, &test_names);
    let _ = fs::write(&harness, content);

    let out = dir.join("test_bin");
    let mut cmd = Command::new(self_path);
    cmd.arg("build")
        .arg(&harness)
        .arg("-o")
        .arg(&out)
        .arg("--debug")
        .arg("--auto-c-source");
    if let Some(ld) = lib_dir {
        cmd.arg("--lib-dir").arg(ld);
    }
    let build = cmd.output();
    match build {
        Ok(result) if result.status.success() => {}
        Ok(result) => {
            eprintln!(
                "loi test: build failed for {}: {}",
                file.display(),
                String::from_utf8_lossy(&result.stderr)
            );
            let _ = fs::remove_dir_all(&dir);
            return (test_names.len(), 1);
        }
        Err(error) => {
            eprintln!("loi test: could not run compiler: {error}");
            let _ = fs::remove_dir_all(&dir);
            return (test_names.len(), 1);
        }
    }

    let run = Command::new(&out).output();
    let mut failed = 0usize;
    match run {
        Ok(result) => {
            print!("{}", String::from_utf8_lossy(&result.stdout));
            let code = result.status.code().unwrap_or(1);
            if code != 0 {
                failed += code as usize;
            }
        }
        Err(error) => {
            eprintln!("loi test: could not run {}: {error}", out.display());
            failed += test_names.len();
        }
    }
    let _ = fs::remove_dir_all(&dir);
    (test_names.len(), failed)
}
