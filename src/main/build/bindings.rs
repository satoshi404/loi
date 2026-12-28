//! Binding metadata and effective flags for a build.

use super::*;

/// Resolve the binding metadata of the modules that were actually loaded.
pub(crate) fn resolve_bindings(
    module_paths: &[PathBuf],
    lib_dirs: &[PathBuf],
) -> loi::bindings::BindingSet {
    match loi::bindings::BindingSet::discover(module_paths, lib_dirs) {
        Ok(bindings) => bindings,
        Err(message) => {
            eprintln!("loi: {message}");
            process::exit(1);
        }
    }
}

/// Resolve bindings for a fast path, using the module paths recorded in the
/// manifest. This never parses a source file, so a no-op build stays cheap.
pub(crate) fn resolve_manifest_bindings(
    manifest: Option<&BuildManifest>,
    lib_dirs: &[PathBuf],
) -> loi::bindings::BindingSet {
    let module_paths = manifest
        .map(|manifest| {
            manifest
                .modules
                .iter()
                .map(|module| module.path.clone())
                .collect::<Vec<_>>()
        })
        .unwrap_or_default();
    resolve_bindings(&module_paths, lib_dirs)
}
pub(crate) fn binding_records(bindings: &loi::bindings::BindingSet) -> Vec<BindingRecord> {
    bindings
        .packages
        .iter()
        .map(|package| BindingRecord {
            path: package.manifest.clone(),
            hash: package.hash.clone(),
        })
        .collect()
}

pub(crate) fn effective_cc_flags(
    cli: &[String],
    bindings: &loi::bindings::BindingSet,
) -> Vec<String> {
    let mut flags = cli.to_vec();
    flags.extend(bindings.compile_flags());
    flags
}

/// Merge the compiler contributions of resolved packages into a flag list.
pub(crate) fn merge_package_cc_flags(
    mut flags: Vec<String>,
    package: &loi::package::PackageBuildConfig,
) -> Vec<String> {
    flags.extend(package.cc_flags.iter().cloned());
    flags.extend(
        package
            .defines
            .iter()
            .map(|(key, value)| format!("-D{key}={value}")),
    );
    flags.extend(
        package
            .include_dirs
            .iter()
            .map(|dir| format!("-I{}", dir.display())),
    );
    flags
}

/// Merge the linker contributions of resolved packages into a link input list.
pub(crate) fn merge_package_link_inputs(
    mut inputs: Vec<String>,
    package: &loi::package::PackageBuildConfig,
) -> Vec<String> {
    inputs.extend(
        package
            .lib_dirs
            .iter()
            .map(|dir| format!("-L{}", dir.display())),
    );
    inputs.extend(package.libs.iter().map(|lib| format!("-l{lib}")));
    inputs.extend(
        package
            .archives
            .iter()
            .map(|archive| archive.display().to_string()),
    );
    inputs.extend(package.link_flags.iter().cloned());
    inputs
}

pub(crate) fn effective_c_sources(
    cli: &[PathBuf],
    bindings: &loi::bindings::BindingSet,
) -> Vec<PathBuf> {
    let mut sources = cli.to_vec();
    let mut seen = sources
        .iter()
        .map(|source| canonical_key(source))
        .collect::<HashSet<_>>();
    for shim in &bindings.shims {
        if seen.insert(canonical_key(shim)) {
            sources.push(shim.clone());
        }
    }
    sources
}
