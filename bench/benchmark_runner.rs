//! Benchmark runner for Loi build system performance measurement.
//!
//! Run with: cargo run --release --bin benchmark_runner
//!
//! This creates test projects of various sizes and measures:
//! - Clean build time
//! - No-op build time (cache hit)
//! - Incremental build time (single file change)
//! - Dependency build time (change in widely-used module)
//! - Header build time (C header change)
//! - Configuration build time (flag change)
//! - Parallel vs serial build time

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const LOI_BIN: &str = "/root/loi/target/debug/loi";
const STDLIB_DIR: &str = "/root/loi/stdlib";

#[derive(Debug, Clone)]
struct BenchmarkResult {
    name: String,
    project_size: String,
    build_type: String,
    duration: Duration,
    cache_hit: bool,
    modules_recompiled: usize,
    workers: usize,
    success: bool,
    error: Option<String>,
}

fn main() {
    println!("=== Loi Build System Benchmark Suite ===");
    println!("Using loi binary: {}", LOI_BIN);
    println!("Using stdlib: {}", STDLIB_DIR);
    println!();

    // Verify loi binary exists
    if !Path::new(LOI_BIN).exists() {
        eprintln!("ERROR: loi binary not found at {}", LOI_BIN);
        eprintln!("Run: cargo build --bin loi");
        std::process::exit(1);
    }

    // Verify stdlib exists
    if !Path::new(STDLIB_DIR).exists() {
        eprintln!("ERROR: stdlib not found at {}", STDLIB_DIR);
        std::process::exit(1);
    }

    let mut all_results = Vec::new();

    // Run benchmarks for different project sizes
    for size in ["small", "medium", "large"] {
        println!("\n=== Project size: {} ===", size);
        let project_dir = create_test_project(size);
        
        // A. Clean build
        println!("\n--- Clean build ---");
        let result = run_build(&project_dir, "clean", &["--timings"], true);
        all_results.push(result.clone());
        print_result(&result);

        // B. No-op build (cache hit)
        println!("\n--- No-op build (cache hit) ---");
        let result = run_build(&project_dir, "noop", &["--timings"], false);
        all_results.push(result.clone());
        print_result(&result);

        // C. Incremental build (modify independent file)
        println!("\n--- Incremental build (independent file) ---");
        let result = run_incremental_build(&project_dir, "independent", false);
        all_results.push(result.clone());
        print_result(&result);

        // D. Dependency build (modify widely-used module)
        println!("\n--- Dependency build (widely-used module) ---");
        let result = run_incremental_build(&project_dir, "dependency", false);
        all_results.push(result.clone());
        print_result(&result);

        // E. Header build (modify C header)
        println!("\n--- Header build (C header change) ---");
        let result = run_header_build(&project_dir);
        all_results.push(result.clone());
        print_result(&result);

        // F. Configuration build (change flag)
        println!("\n--- Configuration build (flag change) ---");
        let result = run_config_build(&project_dir);
        all_results.push(result.clone());
        print_result(&result);

        // G. Parallel vs serial
        println!("\n--- Parallel build (4 workers) ---");
        let result = run_build(&project_dir, "parallel", &["--timings", "--jobs", "4"], false);
        all_results.push(result.clone());
        print_result(&result);

        println!("\n--- Serial build (1 worker) ---");
        let result = run_build(&project_dir, "serial", &["--timings", "--jobs", "1"], false);
        all_results.push(result.clone());
        print_result(&result);

        // Clean up
        let _ = fs::remove_dir_all(&project_dir);
    }

    // Write results to file
    write_results(&all_results);
    println!("\n=== Benchmark complete ===");
    println!("Results written to bench/BUILD_BENCHMARK_BASELINE.md");
}

fn create_test_project(size: &str) -> PathBuf {
    let base_dir = PathBuf::from("/tmp/loi-bench");
    let project_dir = base_dir.join(format!("project-{}", size));
    let _ = fs::remove_dir_all(&project_dir);
    fs::create_dir_all(project_dir.join("src")).unwrap();
    fs::create_dir_all(project_dir.join("output/objects")).unwrap();

    let num_modules = match size {
        "small" => 5,
        "medium" => 50,
        "large" => 200,
        _ => 5,
    };

    // Create modules - each is a simple independent module with some work
    for i in 0..num_modules {
        let module_path = project_dir.join("src").join(format!("mod{}.loi", i));
        
        let mut content = String::new();
        content.push_str(&format!("// Module {}\n", i));
        content.push_str("open import std::vec\n");
        content.push_str("open import std::str\n\n");
        
        // Add a shape and a function that does some computation
        content.push_str(&format!("shape Data{} {{\n", i));
        content.push_str("    value: i32,\n");
        content.push_str("    name: [u8],\n");
        content.push_str("}\n\n");
        
        content.push_str(&format!("open flow process{} \n", i));
        content.push_str("    <- input: i32\n");
        content.push_str("    => i32\n");
        content.push_str("{\n");
        // Do some computation to make compilation non-trivial
        content.push_str("    mut result: i32 <- input\n");
        content.push_str("    mut j: i32 <- 0\n");
        content.push_str("    while j < 100 {\n");
        content.push_str("        result += j\n");
        content.push_str("        j += 1\n");
        content.push_str("    }\n");
        content.push_str("    => result\n");
        content.push_str("}\n\n");
        
        fs::write(&module_path, content).unwrap();
    }

    // Create main.loi - simple main that calls each module's function using qualified names
    let mut main_content = String::new();
    main_content.push_str("// Main entry point\n");
    for i in 0..num_modules {
        main_content.push_str(&format!("open import \"mod{}.loi\"\n", i));
    }
    main_content.push_str("\nopen flow main\n    => i32\n{\n");
    main_content.push_str("    mut sum: i32 <- 0\n");
    for i in 0..num_modules {
        main_content.push_str(&format!("    sum += mod{}::process{}({})\n", i, i, i));
    }
    main_content.push_str("    => sum\n}\n");
    
    fs::write(project_dir.join("src/main.loi"), main_content).unwrap();

    // Create build.loi
    let build_content = format!(
r#"// Build script for {size} project
open import build::model
import build::runner

open flow main
    => i32
{{
    protect {{
        mut project: model::Project
        model::project("bench-{size}", -> project)
        
        // Add all modules as separate executables (they'll be linked into main)
        mut i: u64 <- 0
        while i < {num_modules} {{
            model::executable(<-> project, fmt::("mod{{}}", i), -> mut _)
            model::add_source(<-> project, _, fmt::("src/mod{{}}.loi", i))
            i += 1
        }}
        
        // Main executable
        model::executable(<-> project, "main", -> mut main_target)
        model::add_source(<-> project, main_target, "src/main.loi")
        
        // Add dependencies - main depends on all modules
        mut j: u64 <- 0
        while j < {num_modules} {{
            model::add_dep(<-> project, "main", fmt::("mod{{}}", j))
            j += 1
        }}
        
        model::default_target(<-> project, "main")
        => runner::make(<-> project)
    }}
}}
"#,
        size = size,
        num_modules = num_modules,
    );

    fs::write(project_dir.join("build.loi"), build_content).unwrap();

    // Create a simple C header for header build test
    fs::write(project_dir.join("src/common.h"), "// Common header\n#define VERSION 1\n#define MAX_SIZE 1024\n").unwrap();

    project_dir
}

fn run_build(project_dir: &Path, build_type: &str, extra_args: &[&str], clean_first: bool) -> BenchmarkResult {
    let start = Instant::now();
    
    if clean_first {
        // Clean previous build artifacts
        let _ = fs::remove_dir_all(project_dir.join("output"));
        let _ = fs::remove_dir_all(project_dir.join(".loi"));
        fs::create_dir_all(project_dir.join("output/objects")).unwrap();
    }
    
    let mut cmd = Command::new(LOI_BIN);
    cmd.current_dir(project_dir)
        .arg("build")
        .arg("src/main.loi")
        .arg("-o")
        .arg("output/main")
        .arg("--lib-dir")
        .arg(STDLIB_DIR)
        .args(extra_args)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    
    let output = cmd.output().expect("Failed to execute loi");
    let duration = start.elapsed();
    let success = output.status.success();
    
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let _stdout = String::from_utf8_lossy(&output.stdout).to_string();
    
    // Parse timings from stderr
    let (modules_recompiled, workers, cache_hit) = parse_timings(&stderr);
    
    BenchmarkResult {
        name: format!("build-{}", build_type),
        project_size: project_dir.file_name().unwrap().to_string_lossy().to_string(),
        build_type: build_type.to_string(),
        duration,
        cache_hit,
        modules_recompiled,
        workers,
        success,
        error: if success { None } else { Some(stderr.clone()) },
    }
}

fn run_incremental_build(project_dir: &Path, change_type: &str, _clean_first: bool) -> BenchmarkResult {
    // Modify a source file
    let module_to_change = if change_type == "independent" { "mod0" } else { "mod1" };
    let module_path = project_dir.join("src").join(format!("{}.loi", module_to_change));
    
    let mut content = fs::read_to_string(&module_path).unwrap();
    // Add a comment to trigger rebuild
    content.push_str(&format!("\n// Incremental change: {}\n", Instant::now().elapsed().as_nanos()));
    fs::write(&module_path, content).unwrap();
    
    // For dependency build, we need to rebuild with the changed module
    run_build(project_dir, &format!("incremental-{}", change_type), &["--timings"], false)
}

fn run_header_build(project_dir: &Path) -> BenchmarkResult {
    // Modify a C header
    let header_path = project_dir.join("src/common.h");
    let mut content = fs::read_to_string(&header_path).unwrap();
    content.push_str(&format!("\n// Header change: {}\n", Instant::now().elapsed().as_nanos()));
    fs::write(&header_path, content).unwrap();
    
    // Need to rebuild with the header - use --cc-flag to include it
    run_build(project_dir, "header", &["--timings", "--cc-flag", "-I./src"], false)
}

fn run_config_build(project_dir: &Path) -> BenchmarkResult {
    // Change optimization level
    run_build(project_dir, "config", &["--timings", "--release"], false)
}

fn parse_timings(stderr: &str) -> (usize, usize, bool) {
    let mut modules_recompiled = 0;
    let mut workers = 1;
    let mut cache_hit = false;
    
    for line in stderr.lines() {
        if line.contains("modules recompiled") || line.contains("compiled") {
            for word in line.split_whitespace() {
                if let Ok(n) = word.parse::<usize>() {
                    modules_recompiled = n;
                    break;
                }
            }
        }
        if line.contains("workers") || line.contains("jobs") {
            for word in line.split_whitespace() {
                if let Ok(n) = word.parse::<usize>() {
                    workers = n;
                    break;
                }
            }
        }
        // New cache hit format: "  target: HIT" or "  target: MISS"
        if line.contains(": HIT") {
            cache_hit = true;
        }
        if line.contains("Cache hit rate") {
            // Already captured by the HIT line
        }
    }
    
    (modules_recompiled, workers, cache_hit)
}

fn print_result(result: &BenchmarkResult) {
    println!("  Name: {}", result.name);
    println!("  Project: {}", result.project_size);
    println!("  Type: {}", result.build_type);
    println!("  Duration: {:.3}s", result.duration.as_secs_f64());
    println!("  Cache hit: {}", result.cache_hit);
    println!("  Modules recompiled: {}", result.modules_recompiled);
    println!("  Workers: {}", result.workers);
    println!("  Success: {}", result.success);
    if let Some(err) = &result.error {
        println!("  Error: {}", err.lines().next().unwrap_or(""));
    }
}

fn write_results(results: &[BenchmarkResult]) {
    let mut content = String::new();
    content.push_str("# Loi Build System Benchmark Baseline\n\n");
    content.push_str(&format!("Generated: {}\n\n", chrono::Local::now().format("%Y-%m-%d %H:%M:%S")));
    content.push_str("| Project | Build Type | Duration (s) | Cache Hit | Modules Recompiled | Workers | Success |\n");
    content.push_str("|---------|------------|--------------|-----------|-------------------|---------|---------|\n");
    
    for r in results {
        content.push_str(&format!(
            "| {} | {} | {:.3} | {} | {} | {} | {} |\n",
            r.project_size,
            r.build_type,
            r.duration.as_secs_f64(),
            if r.cache_hit { "✓" } else { "✗" },
            r.modules_recompiled,
            r.workers,
            if r.success { "✓" } else { "✗" }
        ));
    }
    
    // Add summary by project size
    content.push_str("\n## Summary by Project Size\n\n");
    for size in ["small", "medium", "large"] {
        let size_results: Vec<_> = results.iter().filter(|r| r.project_size.contains(size)).collect();
        if size_results.is_empty() { continue; }
        
        content.push_str(&format!("\n### {}\n\n", size));
        content.push_str("| Build Type | Duration (s) | Speedup vs Clean |\n");
        content.push_str("|------------|--------------|------------------|\n");
        
        let clean_time = size_results.iter().find(|r| r.build_type == "clean").map(|r| r.duration.as_secs_f64()).unwrap_or(0.0);
        for r in &size_results {
            if r.build_type != "clean" && clean_time > 0.0 {
                let speedup = clean_time / r.duration.as_secs_f64();
                content.push_str(&format!("| {} | {:.3} | {:.2}x |\n", r.build_type, r.duration.as_secs_f64(), speedup));
            } else {
                content.push_str(&format!("| {} | {:.3} | - |\n", r.build_type, r.duration.as_secs_f64()));
            }
        }
    }
    
    fs::write("/root/loi/development/BUILD_BENCHMARK_BASELINE.md", content).unwrap();
}