//! Benchmark runner for Loi build-system performance measurement.
//!
//! Run with: cargo run --release --bin benchmark_runner
//!
//! The benchmark builds a real multi-object project through the `loi` binary
//! and records what the compiler actually did on each run, not just elapsed
//! time: modules parsed from source, modules loaded from `.lmi`, checker and
//! monomorphizer executions, objects compiled/reused, and links run/skipped.
//!
//! Scenarios:
//! - cold: remove the output/cache and build
//! - noop: rebuild with no source change (manifest fast path)
//! - private-body: edit a private flow body in the shared library
//! - public-interface: add a public flow to the shared library
//! - unrelated: edit an independent module that no other unit imports
//! - config: rebuild with a different profile (debug -> release)

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const LOI_BIN: &str = "/root/loi/target/debug/loi";
const STDLIB_DIR: &str = "/root/loi/stdlib";
const RESULTS_PATH: &str = "/root/loi/development/BUILD_BENCHMARK_BASELINE.md";

#[derive(Debug, Clone, Default)]
struct Work {
    modules_total: usize,
    modules_parsed: usize,
    modules_loaded: usize,
    modules_validated: usize,
    parse_hits: usize,
    parse_misses: usize,
    check_hits: usize,
    check_misses: usize,
    mono_hits: usize,
    mono_misses: usize,
    objects_compiled: usize,
    objects_reused: usize,
    links_run: usize,
    links_skipped: usize,
    modules_recompiled: usize,
}

#[derive(Debug, Clone)]
struct BenchmarkResult {
    scenario: String,
    project_size: String,
    duration: Duration,
    cache_hit: bool,
    work: Work,
    success: bool,
    error: Option<String>,
}

struct Project {
    dir: PathBuf,
}

impl Project {
    fn size_label(&self) -> String {
        self.dir
            .file_name()
            .map(|name| name.to_string_lossy().to_string())
            .unwrap_or_else(|| "unknown".to_string())
    }
}

fn main() {
    println!("=== Loi Build System Benchmark Suite ===");
    println!("Using loi binary: {}", LOI_BIN);
    println!("Using stdlib: {}", STDLIB_DIR);
    println!();

    if !Path::new(LOI_BIN).exists() {
        eprintln!("ERROR: loi binary not found at {}", LOI_BIN);
        eprintln!("Run: cargo build --bin loi");
        std::process::exit(1);
    }
    if !Path::new(STDLIB_DIR).exists() {
        eprintln!("ERROR: stdlib not found at {}", STDLIB_DIR);
        std::process::exit(1);
    }

    let mut all_results = Vec::new();
    for size in ["small", "medium", "large"] {
        println!("\n=== Project size: {} ===", size);
        let project = create_test_project(size);

        all_results.push(run_scenario(&project, "cold", true, &[]));
        all_results.push(run_scenario(&project, "noop", false, &[]));

        edit_private_body(&project);
        all_results.push(run_scenario(&project, "private-body", false, &[]));

        edit_public_interface(&project);
        all_results.push(run_scenario(&project, "public-interface", false, &[]));

        edit_unrelated_module(&project);
        all_results.push(run_scenario(&project, "unrelated-module", false, &[]));

        all_results.push(run_scenario(
            &project,
            "config-debug-to-release",
            false,
            &["--release"],
        ));

        for result in all_results.iter().rev().take(6).rev() {
            print_result(result);
        }
        let _ = fs::remove_dir_all(&project.dir);
    }

    write_results(&all_results);
    println!("\n=== Benchmark complete ===");
    println!("Results written to {}", RESULTS_PATH);
}

fn create_test_project(size: &str) -> Project {
    let base_dir = PathBuf::from("/tmp/loi-bench");
    let project_dir = base_dir.join(format!("project-{}", size));
    let _ = fs::remove_dir_all(&project_dir);
    fs::create_dir_all(project_dir.join("src")).unwrap();

    let num_modules = match size {
        "small" => 5,
        "medium" => 50,
        "large" => 200,
        _ => 5,
    };

    // `lib` has a stable public flow and a private helper. The helper body is
    // the private-body scenario; adding a public flow is the interface case.
    fs::write(
        project_dir.join("src/lib.loi"),
        "flow helper\n    <- x: i32\n    => i32\n{\n    => x + 1\n}\n\nopen flow value\n    <- x: i32\n    => i32\n{\n    => helper(x)\n}\n",
    )
    .unwrap();

    // `dep` makes `main -> dep -> lib` a real transitive chain.
    fs::write(
        project_dir.join("src/dep.loi"),
        "import \"lib.loi\" as lib\n\nopen flow dep_value\n    <- x: i32\n    => i32\n{\n    => lib::value(x)\n}\n",
    )
    .unwrap();

    // Independent roots: `main` and `solo` are separate translation units.
    fs::write(
        project_dir.join("src/solo.loi"),
        "open flow solo_value\n    <- x: i32\n    => i32\n{\n    => x * 2\n}\n",
    )
    .unwrap();

    for i in 0..num_modules {
        fs::write(
            project_dir.join("src").join(format!("mod{}.loi", i)),
            format!(
                "open flow process{i}\n    <- input: i32\n    => i32\n{{\n    mut result: i32 <- input\n    mut j: i32 <- 0\n    while j < 10 {{\n        result += j\n        j += 1\n    }}\n    => result\n}}\n"
            ),
        )
        .unwrap();
    }

    let mut main_content = String::from("import \"dep.loi\" as dep\n");
    for i in 0..num_modules {
        main_content.push_str(&format!("import \"mod{}.loi\" as mod{}\n", i, i));
    }
    main_content.push_str("\nopen flow main\n    => i32\n{\n");
    main_content.push_str("    mut sum: i32 <- dep::dep_value(1)\n");
    for i in 0..num_modules {
        main_content.push_str(&format!("    sum += mod{}::process{}({})\n", i, i, i));
    }
    main_content.push_str("    => sum\n}\n");
    fs::write(project_dir.join("src/main.loi"), main_content).unwrap();

    Project { dir: project_dir }
}

fn build_command(project: &Project, extra_args: &[&str]) -> Command {
    let mut cmd = Command::new(LOI_BIN);
    cmd.current_dir(&project.dir)
        .arg("build")
        .arg("src/main.loi")
        .arg("src/solo.loi")
        .arg("-o")
        .arg("output/app")
        .arg("--obj-dir")
        .arg("output/objects")
        .arg("--lib-dir")
        .arg(STDLIB_DIR)
        .arg("--timings")
        .arg("--explain")
        .args(extra_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    cmd
}

fn run_scenario(
    project: &Project,
    scenario: &str,
    clean_first: bool,
    extra_args: &[&str],
) -> BenchmarkResult {
    if clean_first {
        let _ = fs::remove_dir_all(project.dir.join("output"));
        let _ = fs::remove_dir_all(project.dir.join(".loi"));
    }
    let start = Instant::now();
    let output = build_command(project, extra_args)
        .output()
        .expect("Failed to execute loi");
    let duration = start.elapsed();
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let work = parse_work(&stderr);

    BenchmarkResult {
        scenario: scenario.to_string(),
        project_size: project.size_label(),
        duration,
        cache_hit: stderr.contains("cache hit"),
        work,
        success: output.status.success(),
        error: if output.status.success() {
            None
        } else {
            Some(stderr)
        },
    }
}

fn edit_private_body(project: &Project) {
    let path = project.dir.join("src/lib.loi");
    let source = fs::read_to_string(&path).unwrap().replace("=> x + 1", "=> x + 2");
    fs::write(path, source).unwrap();
}

fn edit_public_interface(project: &Project) {
    let path = project.dir.join("src/lib.loi");
    let mut source = fs::read_to_string(&path).unwrap();
    source.push_str(
        "\nopen flow extra\n    <- x: i32\n    => i32\n{\n    => x + 7\n}\n",
    );
    fs::write(path, source).unwrap();
}

fn edit_unrelated_module(project: &Project) {
    let path = project.dir.join("src/solo.loi");
    let mut source = fs::read_to_string(&path).unwrap();
    source.push_str(
        "\nopen flow solo_extra\n    <- x: i32\n    => i32\n{\n    => x + 3\n}\n",
    );
    fs::write(path, source).unwrap();
}

fn numbers(line: &str) -> Vec<usize> {
    line.split_whitespace()
        .filter_map(|word| {
            word.trim_matches(|c: char| !c.is_ascii_digit())
                .parse::<usize>()
                .ok()
        })
        .collect()
}

fn parse_work(stderr: &str) -> Work {
    let mut work = Work::default();
    for line in stderr.lines() {
        let line = line.trim();
        if line.starts_with("modules:") {
            let values = numbers(line);
            if values.len() >= 3 {
                work.modules_total = values[0];
                work.modules_parsed = values[1];
                work.modules_loaded = values[2];
            }
            if values.len() >= 4 {
                work.modules_validated = values[3];
            }
        } else if line.starts_with("semantic passes:") {
            let values = numbers(line);
            if values.len() >= 2 {
                work.check_misses = values[0];
                work.mono_misses = values[1];
            }
        } else if line.starts_with("objects:") {
            let values = numbers(line);
            if values.len() >= 2 {
                work.objects_compiled = values[0];
                work.objects_reused = values[1];
            }
        } else if line.starts_with("links:") {
            let values = numbers(line);
            if values.len() >= 2 {
                work.links_run = values[0];
                work.links_skipped = values[1];
            }
        } else if line.starts_with("parse:") {
            let values = numbers(line);
            if values.len() >= 2 {
                work.parse_hits = values[0];
                work.parse_misses = values[1];
            }
        } else if line.starts_with("check:") {
            let values = numbers(line);
            if values.len() >= 2 {
                work.check_hits = values[0];
                work.check_misses = values[1];
            }
        } else if line.starts_with("monomorphize:") {
            let values = numbers(line);
            if values.len() >= 2 {
                work.mono_hits = values[0];
                work.mono_misses = values[1];
            }
        } else if line.starts_with("result:") {
            // `result: cache hit; N modules reused, 0 recompiled`
            // `result: N recompiled, M reused`
            if line.contains("cache hit") {
                work.modules_recompiled = 0;
            } else if let Some((recompiled, _)) = line
                .strip_prefix("result: ")
                .and_then(|rest| rest.split_once(" recompiled"))
                .and_then(|(head, tail)| {
                    head.trim()
                        .parse::<usize>()
                        .ok()
                        .map(|value| (value, tail))
                })
            {
                work.modules_recompiled = recompiled;
            }
        }
    }
    work
}

fn print_result(result: &BenchmarkResult) {
    println!("\n--- {} ---", result.scenario);
    println!("  Project: {}", result.project_size);
    println!("  Duration: {:.3}s", result.duration.as_secs_f64());
    println!("  Cache hit: {}", result.cache_hit);
    println!(
        "  Modules: {} total, {} parsed, {} from .lmi, {} manifest-validated",
        result.work.modules_total,
        result.work.modules_parsed,
        result.work.modules_loaded,
        result.work.modules_validated
    );
    println!(
        "  Stage cache: parse {}/{} hit, check {}/{} hit, mono {}/{} hit",
        result.work.parse_hits,
        result.work.parse_misses,
        result.work.check_hits,
        result.work.check_misses,
        result.work.mono_hits,
        result.work.mono_misses
    );
    println!(
        "  Objects: {} compiled, {} reused; links: {} run, {} skipped",
        result.work.objects_compiled,
        result.work.objects_reused,
        result.work.links_run,
        result.work.links_skipped
    );
    println!("  Modules recompiled: {}", result.work.modules_recompiled);
    println!("  Success: {}", result.success);
    if let Some(err) = &result.error {
        println!("  Error: {}", err.lines().next().unwrap_or(""));
    }
}

fn write_results(results: &[BenchmarkResult]) {
    let mut content = String::new();
    content.push_str("# Loi Build System Benchmark Baseline\n\n");
    content.push_str(&format!(
        "Generated: {}\n\n",
        chrono::Local::now().format("%Y-%m-%d %H:%M:%S")
    ));
    content.push_str(
        "Measured with the debug `loi` binary against a multi-object project \
         (`main` + `solo` roots, `main -> dep -> lib`, filler modules imported by `main`).\n\
         Every row records what actually ran, parsed from `--timings` and `--explain`.\n\n",
    );
    content.push_str(
        "| Project | Scenario | Time (s) | Cache hit | Modules | Parsed | .lmi | Manifest | Parse hit/miss | Check hit/miss | Mono hit/miss | Objects compiled/reused | Links run/skipped | Modules recompiled |\n",
    );
    content.push_str(
        "|---------|----------|----------|-----------|---------|--------|------|----------|----------------|----------------|---------------|-------------------------|-------------------|--------------------|\n",
    );
    for r in results {
        content.push_str(&format!(
            "| {} | {} | {:.3} | {} | {} | {} | {} | {} | {}/{} | {}/{} | {}/{} | {}/{} | {}/{} | {} |\n",
            r.project_size,
            r.scenario,
            r.duration.as_secs_f64(),
            if r.cache_hit { "yes" } else { "no" },
            r.work.modules_total,
            r.work.modules_parsed,
            r.work.modules_loaded,
            r.work.modules_validated,
            r.work.parse_hits,
            r.work.parse_misses,
            r.work.check_hits,
            r.work.check_misses,
            r.work.mono_hits,
            r.work.mono_misses,
            r.work.objects_compiled,
            r.work.objects_reused,
            r.work.links_run,
            r.work.links_skipped,
            r.work.modules_recompiled,
        ));
    }

    content.push_str("\n## Speedup vs cold build\n\n");
    for size in ["small", "medium", "large"] {
        let size_results = results
            .iter()
            .filter(|result| result.project_size.contains(size))
            .collect::<Vec<_>>();
        if size_results.is_empty() {
            continue;
        }
        let Some(cold) = size_results
            .iter()
            .find(|result| result.scenario == "cold")
            .map(|result| result.duration.as_secs_f64())
        else {
            continue;
        };
        content.push_str(&format!("\n### {}\n\n", size));
        content.push_str("| Scenario | Time (s) | Speedup vs cold |\n");
        content.push_str("|----------|----------|------------------|\n");
        for result in size_results {
            let time = result.duration.as_secs_f64();
            let speedup = if time > 0.0 { cold / time } else { 0.0 };
            content.push_str(&format!(
                "| {} | {:.3} | {:.2}x |\n",
                result.scenario, time, speedup
            ));
        }
    }

    fs::write(RESULTS_PATH, content).unwrap();
}
