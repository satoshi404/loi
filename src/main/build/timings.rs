//! Timing collector for `--timings`.

use super::*;

/// Simple timing collector for --timings flag.
pub(crate) struct Timings {
    pub(crate) enabled: bool,
    pub(crate) phases: Vec<(String, Duration)>,
    pub(crate) cache_hits: Vec<(String, bool)>,        // (target, hit)
    pub(crate) module_cache_hits: Vec<(String, bool)>, // (module, hit)
    /// `(stage, hits, misses)` for persistent parser/checker/mono caches.
    pub(crate) stage_results: Vec<(String, usize, usize)>,
    /// Real artifact work, not just cache labels. These counters let tests and
    /// benchmarks prove what actually ran.
    pub(crate) objects_compiled: usize,
    pub(crate) objects_reused: usize,
    pub(crate) links_run: usize,
    pub(crate) links_skipped: usize,
    /// Modules accepted by the manifest fast path without loading or parsing.
    pub(crate) manifest_modules: usize,
    pub(crate) last: Instant,
}

impl Timings {
    pub(crate) fn new(enabled: bool) -> Self {
        Self {
            enabled,
            phases: Vec::new(),
            cache_hits: Vec::new(),
            module_cache_hits: Vec::new(),
            stage_results: Vec::new(),
            objects_compiled: 0,
            objects_reused: 0,
            links_run: 0,
            links_skipped: 0,
            manifest_modules: 0,
            last: Instant::now(),
        }
    }
    pub(crate) fn mark(&mut self, name: &str) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        self.phases.push((name.to_string(), now - self.last));
        self.last = now;
    }
    pub(crate) fn finish(&mut self, name: &str) {
        if !self.enabled {
            return;
        }
        let now = Instant::now();
        self.phases.push((name.to_string(), now - self.last));
        self.last = now;
    }
    pub(crate) fn record_cache_hit(&mut self, target: &str, hit: bool) {
        if !self.enabled {
            return;
        }
        self.cache_hits.push((target.to_string(), hit));
    }
    pub(crate) fn record_module_cache_hit(&mut self, module: &str, hit: bool) {
        if !self.enabled {
            return;
        }
        self.module_cache_hits.push((module.to_string(), hit));
    }
    pub(crate) fn record_stage(&mut self, stage: &str, hits: usize, misses: usize) {
        if !self.enabled {
            return;
        }
        if let Some(entry) = self
            .stage_results
            .iter_mut()
            .find(|(name, ..)| name == stage)
        {
            entry.1 += hits;
            entry.2 += misses;
        } else {
            self.stage_results.push((stage.to_string(), hits, misses));
        }
    }
    pub(crate) fn record_objects(&mut self, compiled: usize, reused: usize) {
        if !self.enabled {
            return;
        }
        self.objects_compiled += compiled;
        self.objects_reused += reused;
    }
    pub(crate) fn record_manifest(&mut self, modules: usize) {
        if !self.enabled {
            return;
        }
        self.manifest_modules += modules;
    }
    pub(crate) fn record_link(&mut self, ran: bool) {
        if !self.enabled {
            return;
        }
        if ran {
            self.links_run += 1;
        } else {
            self.links_skipped += 1;
        }
    }
    pub(crate) fn print(&self) {
        if !self.enabled {
            return;
        }
        let total: Duration = self.phases.iter().map(|(_, d)| *d).sum();
        eprintln!();
        eprintln!("=== Build Timings ===");
        for (name, dur) in &self.phases {
            let pct = if total.as_nanos() > 0 {
                dur.as_nanos() as f64 / total.as_nanos() as f64 * 100.0
            } else {
                0.0
            };
            eprintln!("  {:>25}: {:>8.3}s ({:5.1}%)", name, dur.as_secs_f64(), pct);
        }
        eprintln!("  {:>25}: {:>8.3}s (100.0%)", "TOTAL", total.as_secs_f64());
        if !self.cache_hits.is_empty() {
            eprintln!();
            eprintln!("=== Cache Hits ===");
            for (target, hit) in &self.cache_hits {
                eprintln!("  {}: {}", target, if *hit { "HIT" } else { "MISS" });
            }
            let hits = self.cache_hits.iter().filter(|(_, h)| *h).count();
            let total_cache = self.cache_hits.len();
            eprintln!(
                "  Cache hit rate: {}/{} ({:.1}%)",
                hits,
                total_cache,
                hits as f64 / total_cache as f64 * 100.0
            );
        }
        if !self.module_cache_hits.is_empty() {
            eprintln!();
            eprintln!("=== Module Cache Hits ===");
            for (module, hit) in &self.module_cache_hits {
                eprintln!("  {}: {}", module, if *hit { "HIT" } else { "MISS" });
            }
            let hits = self.module_cache_hits.iter().filter(|(_, h)| *h).count();
            let total_cache = self.module_cache_hits.len();
            eprintln!(
                "  Module cache hit rate: {}/{} ({:.1}%)",
                hits,
                total_cache,
                hits as f64 / total_cache as f64 * 100.0
            );
        }
        if !self.stage_results.is_empty() {
            eprintln!();
            eprintln!("=== Stage Cache ===");
            for (stage, hits, misses) in &self.stage_results {
                eprintln!("  {stage}: {hits} hit, {misses} miss");
            }
            let parse_hits = self
                .stage_results
                .iter()
                .find(|(name, ..)| name == "parse")
                .map(|(_, hits, _)| *hits)
                .unwrap_or(0);
            let parse_misses = self
                .stage_results
                .iter()
                .find(|(name, ..)| name == "parse")
                .map(|(_, _, misses)| *misses)
                .unwrap_or(0);
            let check_misses = self
                .stage_results
                .iter()
                .find(|(name, ..)| name == "check")
                .map(|(_, _, misses)| *misses)
                .unwrap_or(0);
            let mono_misses = self
                .stage_results
                .iter()
                .find(|(name, ..)| name == "monomorphize")
                .map(|(_, _, misses)| *misses)
                .unwrap_or(0);
            eprintln!();
            eprintln!("=== Build Work ===");
            eprintln!(
                "  modules: {} total, {} parsed from source, {} loaded from .lmi, {} validated by manifest",
                parse_hits + parse_misses + self.manifest_modules,
                parse_misses,
                parse_hits,
                self.manifest_modules
            );
            eprintln!(
                "  semantic passes: checker ran {check_misses}, monomorphizer ran {mono_misses}"
            );
            eprintln!(
                "  objects: {} compiled, {} reused",
                self.objects_compiled, self.objects_reused
            );
            eprintln!(
                "  links: {} run, {} skipped",
                self.links_run, self.links_skipped
            );
        }
    }
}
