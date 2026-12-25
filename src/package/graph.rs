//! Package dependency graph.

use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};

use crate::package::error::{PackageError, PackageResult as Result};
use crate::package::manifest::{DependencySpec, Manifest};

/// The package dependency graph.
#[derive(Debug, Clone)]
pub struct PackageGraph {
    /// Direct dependencies of the root package.
    pub roots: BTreeMap<String, DependencySpec>,
    /// All dependencies (including transitive).
    pub dependencies: HashMap<String, DependencySpec>,
    /// Reverse dependencies (who depends on whom).
    pub reverse_deps: HashMap<String, Vec<String>>,
    /// Dependency specifications for all packages.
    pub specs: HashMap<String, DependencySpec>,
}

impl PackageGraph {
    /// Create a package graph from a manifest.
    pub fn from_manifest(manifest: &Manifest) -> Result<Self> {
        let mut graph = Self {
            roots: BTreeMap::new(),
            dependencies: HashMap::new(),
            reverse_deps: HashMap::new(),
            specs: HashMap::new(),
        };

        // Add direct dependencies
        for (name, spec) in &manifest.dependencies {
            graph.add_dependency(name, spec.clone(), true)?;
        }
        for (name, spec) in &manifest.dev_dependencies {
            graph.add_dependency(name, spec.clone(), false)?;
        }
        for (name, spec) in &manifest.build_dependencies {
            graph.add_dependency(name, spec.clone(), false)?;
        }

        // Target-specific dependencies
        for (_target, target_deps) in &manifest.target {
            for (name, spec) in &target_deps.dependencies {
                graph.add_dependency(name, spec.clone(), false)?;
            }
            for (name, spec) in &target_deps.dev_dependencies {
                graph.add_dependency(name, spec.clone(), false)?;
            }
        }

        // Build reverse dependencies
        graph.build_reverse_deps();

        Ok(graph)
    }

    /// Add a dependency to the graph.
    fn add_dependency(&mut self, name: &str, spec: DependencySpec, is_root: bool) -> Result<()> {
        // Check for conflicts
        if let Some(existing) = self.specs.get(name) {
            if !specs_equal(existing, &spec) {
                return Err(PackageError::VersionConflict {
                    package: name.to_string(),
                    required: format!("{:?}", existing),
                    found: format!("{:?}", spec),
                });
            }
        }

        self.specs.insert(name.to_string(), spec.clone());
        self.dependencies.insert(name.to_string(), spec.clone());

        if is_root {
            self.roots.insert(name.to_string(), spec);
        }

        Ok(())
    }

    /// Build reverse dependency map.
    fn build_reverse_deps(&mut self) {
        self.reverse_deps.clear();

        // For each package, we'd need to parse its manifest to find its dependencies
        // This is done during resolution, not here
    }

    /// Get the root dependencies.
    pub fn root_dependencies(&self) -> Vec<String> {
        self.roots.keys().cloned().collect()
    }

    /// Check if a package is in the graph.
    pub fn has_package(&self, name: &str) -> bool {
        self.specs.contains_key(name)
    }

    /// Get the spec for a package.
    pub fn get_spec(&self, name: &str) -> Option<&DependencySpec> {
        self.specs.get(name)
    }

    /// Record a dependency discovered while walking a package manifest.
    ///
    /// Root dependencies keep precedence: a package cannot silently replace the
    /// spec the workspace declared. Conflicting versions are reported later by
    /// the resolver.
    pub fn add_transitive_dependency(&mut self, name: &str, spec: DependencySpec) {
        self.specs
            .entry(name.to_string())
            .or_insert_with(|| spec.clone());
        self.dependencies.entry(name.to_string()).or_insert(spec);
    }

    /// Record that `parent` depends on `child`.
    pub fn add_edge(&mut self, parent: &str, child: &str) {
        let entry = self.reverse_deps.entry(child.to_string()).or_default();
        if !entry.iter().any(|name| name == parent) {
            entry.push(parent.to_string());
        }
    }

    /// Get direct dependencies of a package (from its manifest).
    pub fn direct_dependencies(&self, _name: &str) -> Vec<String> {
        // This would be populated during resolution
        Vec::new()
    }

    /// Get all transitive dependencies.
    pub fn transitive_dependencies(&self, name: &str) -> HashSet<String> {
        let mut result = HashSet::new();
        let mut queue = VecDeque::new();

        if let Some(deps) = self.reverse_deps.get(name) {
            for dep in deps {
                queue.push_back(dep.clone());
            }
        }

        while let Some(dep) = queue.pop_front() {
            if result.insert(dep.clone()) {
                if let Some(deps) = self.reverse_deps.get(&dep) {
                    for d in deps {
                        queue.push_back(d.clone());
                    }
                }
            }
        }

        result
    }

    /// Detect cycles in the dependency graph.
    pub fn detect_cycles(&self) -> Vec<Vec<String>> {
        let mut cycles = Vec::new();
        let mut visited = HashSet::new();
        let mut rec_stack = HashSet::new();
        let mut path = Vec::new();

        for node in self.specs.keys() {
            if !visited.contains(node) {
                self.dfs_cycle(node, &mut visited, &mut rec_stack, &mut path, &mut cycles);
            }
        }

        cycles
    }

    fn dfs_cycle(
        &self,
        node: &str,
        visited: &mut HashSet<String>,
        rec_stack: &mut HashSet<String>,
        path: &mut Vec<String>,
        _cycles: &mut Vec<Vec<String>>,
    ) {
        visited.insert(node.to_string());
        rec_stack.insert(node.to_string());
        path.push(node.to_string());

        // For now, we don't have the full dependency graph here
        // This would be populated during resolution

        rec_stack.remove(node);
        path.pop();
    }

    /// Get a topological ordering of packages.
    pub fn topological_order(&self) -> Result<Vec<String>> {
        let mut in_degree: HashMap<String, usize> = HashMap::new();
        let mut adj: HashMap<String, Vec<String>> = HashMap::new();

        // Build adjacency list
        for (name, _) in &self.specs {
            in_degree.insert(name.clone(), 0);
            adj.insert(name.clone(), Vec::new());
        }

        // We don't have full dependency info here
        // This is a placeholder

        let mut queue = VecDeque::new();
        for (name, degree) in &in_degree {
            if *degree == 0 {
                queue.push_back(name.clone());
            }
        }

        let mut order = Vec::new();
        while let Some(node) = queue.pop_front() {
            order.push(node.clone());

            for neighbor in adj.get(&node).unwrap_or(&Vec::new()) {
                let degree = in_degree.get_mut(neighbor).unwrap();
                *degree -= 1;
                if *degree == 0 {
                    queue.push_back(neighbor.clone());
                }
            }
        }

        if order.len() != self.specs.len() {
            return Err(PackageError::CyclicDependency {
                cycle: self.specs.keys().cloned().collect::<Vec<_>>(),
            });
        }

        Ok(order)
    }
}

fn specs_equal(a: &DependencySpec, b: &DependencySpec) -> bool {
    match (a, b) {
        (DependencySpec::Version(a), DependencySpec::Version(b)) => a == b,
        (DependencySpec::Detailed(a), DependencySpec::Detailed(b)) => {
            a.version == b.version
                && a.path == b.path
                && a.git == b.git
                && a.branch == b.branch
                && a.tag == b.tag
                && a.rev == b.rev
                && a.url == b.url
        }
        _ => false,
    }
}

/// Build a dependency graph from a set of resolved packages.
pub fn build_resolved_graph(
    resolved: &HashMap<String, crate::package::resolver::ResolvedPackage>,
) -> PackageGraph {
    let mut graph = PackageGraph {
        roots: BTreeMap::new(),
        dependencies: HashMap::new(),
        reverse_deps: HashMap::new(),
        specs: HashMap::new(),
    };

    for (name, pkg) in resolved {
        graph
            .specs
            .insert(name.clone(), DependencySpec::Version(pkg.version.clone()));
        graph
            .dependencies
            .insert(name.clone(), DependencySpec::Version(pkg.version.clone()));

        for dep_name in pkg.dependencies.keys() {
            graph
                .reverse_deps
                .entry(dep_name.clone())
                .or_default()
                .push(name.clone());
        }
    }

    graph
}
