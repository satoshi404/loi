//! `loi test`: build and run the tests of a project.

use super::*;

pub(crate) fn run_tests(paths: &[PathBuf]) {
    let self_path = env::current_exe().unwrap_or_else(|_| PathBuf::from("loi"));
    let lib_dir = toolchain_lib_dir();

    // Discover test files when none are given.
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
    if files.is_empty() {
        eprintln!("loi: no test files found (expected tests/*.loi or *_test.loi)");
        process::exit(2);
    }

    let mut total = 0usize;
    let mut failed = 0usize;
    for file in &files {
        let source = match fs::read_to_string(file) {
            Ok(s) => s,
            Err(error) => {
                eprintln!("loi: {}: {error}", file.display());
                failed += 1;
                continue;
            }
        };
        let tokens = loi::tokenize(&source, &file.display().to_string()).unwrap_or_default();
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
        if test_names.is_empty() {
            println!("{}: no test_ flows found", file.display());
            continue;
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
        let mut content = String::new();
        // Built-in assertion helpers available to every test_ flow without imports.
        content.push_str("open flow assert\n    <- condition: bool\n    => i32\n{\n    if not condition {\n        print(\"assertion failed\\n\")\n        => 1\n    }\n    => 0\n}\n\n");
        // Embed the test file's source so the assertion helpers above are in
        // the same module scope as the test_ flows.
        content.push_str(&source);
        content.push_str("\n\n");
        content.push_str("open flow main\n    => i32\n{\n    mut failures: i32 <- 0\n");
        for name in &test_names {
            content.push_str(&format!("    mut r_{}: i32\n", name));
            content.push_str(&format!("    unsafe {{ r_{} = {}() }}\n", name, name));
            content.push_str(&format!(
                "    if r_{} != 0 {{\n        print(\"test {} ... FAILED\\n\")\n        failures = failures + 1\n    }} else {{\n        print(\"test {} ... ok\\n\")\n    }}\n",
                name, name, name
            ));
        }
        content.push_str("    => failures\n}\n");
        let _ = fs::write(&harness, content);

        let out = dir.join("test_bin");
        let mut cmd = Command::new(&self_path);
        cmd.arg("build")
            .arg(&harness)
            .arg("-o")
            .arg(&out)
            .arg("--debug")
            .arg("--auto-c-source");
        if let Some(ref ld) = lib_dir {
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
                failed += 1;
                total += test_names.len();
                let _ = fs::remove_dir_all(&dir);
                continue;
            }
            Err(error) => {
                eprintln!("loi test: could not run compiler: {error}");
                failed += 1;
                total += test_names.len();
                let _ = fs::remove_dir_all(&dir);
                continue;
            }
        }

        let run = Command::new(&out).output();
        match run {
            Ok(result) => {
                print!("{}", String::from_utf8_lossy(&result.stdout));
                let code = result.status.code().unwrap_or(1);
                if code != 0 {
                    failed += code as usize;
                }
                total += test_names.len();
            }
            Err(error) => {
                eprintln!("loi test: could not run {}: {error}", out.display());
                failed += test_names.len();
                total += test_names.len();
            }
        }
        let _ = fs::remove_dir_all(&dir);
    }

    println!();
    if failed == 0 {
        println!("test result: ok. {} passed; 0 failed", total);
    } else {
        println!(
            "test result: FAILED. {} passed; {} failed",
            total.saturating_sub(failed),
            failed
        );
        process::exit(1);
    }
}
