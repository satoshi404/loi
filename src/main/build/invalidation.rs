//! Incremental build invalidation and its reports.

use super::*;

/// Validate a manifest without invoking the parser: every recorded module and
/// external C source must still hash to the recorded value, the configuration
/// must match, and every required artifact must exist.
pub(crate) fn manifest_fast_hit(
    manifest: &BuildManifest,
    config_hash: &str,
    required_outputs: &[PathBuf],
) -> bool {
    if manifest.config_hash != config_hash || manifest.modules.is_empty() {
        return false;
    }
    for module in &manifest.modules {
        let Ok(source) = fs::read_to_string(&module.path) else {
            return false;
        };
        if hash_text(&source) != module.source_hash {
            return false;
        }
    }
    for (source, expected) in &manifest.c_sources {
        if hash_file_bytes(source).as_deref() != Some(expected.as_str()) {
            return false;
        }
    }
    required_outputs.iter().all(|path| path.is_file())
}

#[derive(Debug, Clone)]
pub(crate) struct ModuleStatus {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) recompiled: bool,
    pub(crate) reasons: Vec<String>,
    pub(crate) surface_changed: bool,
}

#[derive(Debug, Clone)]
pub(crate) struct Invalidation {
    pub(crate) config_changed: bool,
    pub(crate) statuses: Vec<ModuleStatus>,
    pub(crate) removed: Vec<String>,
}

impl Invalidation {
    pub(crate) fn recompiled_paths(&self) -> HashSet<PathBuf> {
        self.statuses
            .iter()
            .filter(|status| status.recompiled)
            .map(|status| status.path.clone())
            .collect()
    }

    pub(crate) fn recompiled_count(&self) -> usize {
        self.statuses
            .iter()
            .filter(|status| status.recompiled)
            .count()
    }

    pub(crate) fn reused_count(&self) -> usize {
        self.statuses.len() - self.recompiled_count()
    }

    #[allow(dead_code)]
    pub(crate) fn surface_changed_paths(&self) -> HashSet<PathBuf> {
        self.statuses
            .iter()
            .filter(|status| status.surface_changed)
            .map(|status| status.path.clone())
            .collect()
    }
}

pub(crate) fn compute_invalidation(
    old: Option<&BuildManifest>,
    new: &[ModuleFingerprint],
    config_changed: bool,
) -> Invalidation {
    let new_names = new
        .iter()
        .map(|module| module.path.clone())
        .collect::<HashSet<_>>();
    let mut removed = Vec::new();
    if let Some(old) = old {
        for module in &old.modules {
            if !new_names.contains(&module.path) {
                removed.push(module.name.clone());
            }
        }
    }
    let old_by_path = old
        .map(|old| {
            old.modules
                .iter()
                .map(|module| (module.path.clone(), module))
                .collect::<HashMap<_, _>>()
        })
        .unwrap_or_default();
    let new_by_path = new
        .iter()
        .map(|module| (module.path.clone(), module))
        .collect::<HashMap<_, _>>();
    // A module's surface changes if its own interface changed. Dependency
    // surfaces are already folded into `surface_hash`, so this single
    // comparison propagates interface edits transitively.
    let surface_changed = new
        .iter()
        .filter(|module| {
            old_by_path
                .get(&module.path)
                .is_none_or(|old| old.surface_hash != module.surface_hash)
        })
        .map(|module| module.path.clone())
        .collect::<HashSet<_>>();
    let mut statuses = Vec::with_capacity(new.len());
    for module in new {
        let mut reasons = Vec::new();
        let old_module = old_by_path.get(&module.path);
        if config_changed {
            reasons.push("configuration changed".to_string());
        }
        match old_module {
            None => reasons.push("new module".to_string()),
            Some(old_module) => {
                if old_module.source_hash != module.source_hash {
                    reasons.push("source changed".to_string());
                }
            }
        }
        let mut changed_deps = module
            .direct_deps
            .iter()
            .filter(|dep| surface_changed.contains(*dep))
            .filter_map(|dep| new_by_path.get(dep).map(|module| module.name.clone()))
            .collect::<Vec<_>>();
        changed_deps.sort();
        changed_deps.dedup();
        for dep in changed_deps {
            reasons.push(format!("dependency '{dep}' interface changed"));
        }
        statuses.push(ModuleStatus {
            name: module.name.clone(),
            path: module.path.clone(),
            recompiled: !reasons.is_empty(),
            reasons,
            surface_changed: surface_changed.contains(&module.path),
        });
    }
    Invalidation {
        config_changed,
        statuses,
        removed,
    }
}

pub(crate) fn module_display_names(modules: &[ModuleFingerprint]) -> HashMap<PathBuf, String> {
    let mut counts = HashMap::new();
    for module in modules {
        *counts.entry(module.name.clone()).or_insert(0usize) += 1;
    }
    modules
        .iter()
        .map(|module| {
            let name = if counts.get(&module.name).copied().unwrap_or(0) > 1 {
                format!("{} ({})", module.name, module.path.display())
            } else {
                module.name.clone()
            };
            (module.path.clone(), name)
        })
        .collect()
}

pub(crate) fn print_module_graph(modules: &[ModuleFingerprint]) {
    let names = module_display_names(modules);
    eprintln!("digraph loi {{");
    for module in modules {
        let name = names
            .get(&module.path)
            .cloned()
            .unwrap_or_else(|| module.path.display().to_string());
        eprintln!("  \"{}\";", name.replace('"', "\\\""));
        let mut deps = module.direct_deps.clone();
        deps.sort();
        for dep in deps {
            let dep_name = names
                .get(&dep)
                .cloned()
                .unwrap_or_else(|| dep.display().to_string());
            eprintln!(
                "  \"{}\" -> \"{}\";",
                name.replace('"', "\\\""),
                dep_name.replace('"', "\\\"")
            );
        }
    }
    eprintln!("}}");
}

pub(crate) fn print_explain(manifest: &BuildManifest, invalidation: &Invalidation, hit: bool) {
    eprintln!("loi build report");
    eprintln!("  target: {}", manifest.target.display());
    eprintln!("  modules: {}", invalidation.statuses.len());
    if hit {
        eprintln!(
            "  result: cache hit; {} modules reused, 0 recompiled",
            invalidation.statuses.len()
        );
        eprintln!("  steps skipped: parse, check, codegen, compile, link");
        return;
    }
    eprintln!(
        "  result: {} recompiled, {} reused",
        invalidation.recompiled_count(),
        invalidation.reused_count()
    );
    if invalidation.config_changed {
        eprintln!("  configuration changed: every module is invalid");
    }
    for removed in &invalidation.removed {
        eprintln!("  removed module: {removed}");
    }
    for status in invalidation
        .statuses
        .iter()
        .filter(|status| status.recompiled)
    {
        eprintln!(
            "  recompiled {}: {}",
            status.name,
            status.reasons.join("; ")
        );
    }
}

pub(crate) fn print_why(manifest: &BuildManifest, invalidation: &Invalidation, needle: &str) {
    let matches = invalidation
        .statuses
        .iter()
        .filter(|status| {
            status.name == needle
                || status.name.contains(needle)
                || status.path.to_string_lossy().contains(needle)
        })
        .collect::<Vec<_>>();
    if matches.is_empty() {
        eprintln!("loi: --why: no module matching '{needle}' in this build");
        return;
    }
    let names = module_display_names(&manifest.modules);
    for status in matches {
        if status.recompiled {
            eprintln!(
                "{}: recompiled because {}",
                status.name,
                status.reasons.join("; ")
            );
        } else {
            eprintln!(
                "{}: reused (source and dependency surfaces unchanged)",
                status.name
            );
        }
        let module = manifest
            .modules
            .iter()
            .find(|module| module.path == status.path);
        if let Some(module) = module {
            if module.direct_deps.is_empty() {
                eprintln!("  dependencies: (none)");
            } else {
                let deps = module
                    .direct_deps
                    .iter()
                    .map(|dep| {
                        names
                            .get(dep)
                            .cloned()
                            .unwrap_or_else(|| dep.display().to_string())
                    })
                    .collect::<Vec<_>>();
                eprintln!("  dependencies: {}", deps.join(", "));
            }
        }
    }
}
