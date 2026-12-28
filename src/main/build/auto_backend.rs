//! Backend detection and `--backend auto` selection.

use super::*;

pub(crate) fn available_backends() -> Vec<&'static str> {
    let mut backends = Vec::new();
    if command_available("clang") {
        backends.push("llvm");
    }
    if command_available("tcc") {
        backends.push("tcc");
    }
    backends.push("c");
    backends
}

pub(crate) fn command_available(name: &str) -> bool {
    std::process::Command::new(name)
        .arg(if name == "tcc" {
            "-version"
        } else {
            "--version"
        })
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

pub(crate) fn auto_backend_cache_path() -> std::path::PathBuf {
    let mut path = std::env::current_dir().unwrap_or_else(|_| std::path::PathBuf::from("."));
    path.push(".loi");
    let _ = std::fs::create_dir_all(&path);
    path.push("backend-cache");
    path
}

pub(crate) fn read_cached_backend(key: &str) -> Option<String> {
    let path = auto_backend_cache_path();
    let content = std::fs::read_to_string(path).ok()?;
    for line in content.lines() {
        let mut parts = line.splitn(2, '=');
        if let (Some(stored_key), Some(backend)) = (parts.next(), parts.next())
            && stored_key == key
        {
            return Some(backend.to_string());
        }
    }
    None
}

pub(crate) fn write_cached_backend(key: &str, backend: &str) {
    let path = auto_backend_cache_path();
    let content = std::fs::read_to_string(&path).unwrap_or_default();
    let mut lines: Vec<String> = content
        .lines()
        .filter(|line| !line.starts_with(&format!("{key}=")))
        .map(str::to_string)
        .collect();
    lines.push(format!("{key}={backend}"));
    let _ = std::fs::write(path, lines.join("\n") + "\n");
}

pub(crate) fn resolve_auto_backend(options: &Options, primary_path: &std::path::Path) -> String {
    let available = available_backends();
    let profile = match options.profile {
        Some(BuildProfile::Release) => "release",
        Some(BuildProfile::Size) => "size",
        _ => "debug",
    };
    // Prefer tcc for fast debug builds if available, otherwise llvm for release, c as fallback.
    if profile == "debug" && available.contains(&"tcc") {
        return "tcc".to_string();
    }
    if profile != "debug" && available.contains(&"llvm") {
        return "llvm".to_string();
    }
    if available.contains(&"c") {
        return "c".to_string();
    }

    let key_input = format!(
        "{}\n{}\n{}",
        std::fs::read_to_string(primary_path).unwrap_or_default(),
        profile,
        available.join(",")
    );
    use std::hash::{Hash, Hasher};
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    key_input.hash(&mut hasher);
    let key = format!("{:x}", hasher.finish());

    if let Some(cached) = read_cached_backend(&key) {
        return cached;
    }

    let exe = std::env::current_exe().unwrap_or_else(|_| std::path::PathBuf::from("loi"));
    let mut best: Option<(String, std::time::Duration, std::time::Duration)> = None;
    for backend in &available {
        let unique = format!(
            "{}-{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos(),
            backend
        );
        let dir = std::env::temp_dir().join(format!("loi-auto-{unique}"));
        let _ = std::fs::create_dir_all(&dir);
        let output = dir.join("out");
        let mut command = std::process::Command::new(&exe);
        command
            .arg("build")
            .arg(primary_path)
            .arg("--backend")
            .arg(backend)
            .arg("-o")
            .arg(&output);
        match options.profile {
            Some(BuildProfile::Release) => {
                command.arg("--release");
            }
            Some(BuildProfile::Size) => {
                command.arg("--profile").arg("size");
            }
            _ => {}
        }
        let compile_start = std::time::Instant::now();
        let compile = command.output();
        let compile_time = compile_start.elapsed();
        let Ok(compile) = compile else {
            continue;
        };
        if !compile.status.success() {
            continue;
        }
        let run_start = std::time::Instant::now();
        let run = std::process::Command::new(&output).output();
        let run_time = run_start.elapsed();
        let Ok(run) = run else {
            continue;
        };
        if !run.status.success() {
            continue;
        }
        let candidate = (backend.to_string(), compile_time, run_time);
        match &best {
            Some((_, _, best_run)) if run_time >= *best_run => {}
            _ => best = Some(candidate),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    let chosen = best
        .map(|(backend, _, _)| backend)
        .unwrap_or_else(|| "c".to_string());
    write_cached_backend(&key, &chosen);
    chosen
}
