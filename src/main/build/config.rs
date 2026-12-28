//! Effective build configuration (bindings, flags, sources) and its hash.

use super::*;

/// Effective lists for one build target: resolved bindings, merged compiler
/// flags, C sources and the configuration hash that invalidates caches.
pub(crate) struct BuildConfig {
    pub(crate) bindings: loi::bindings::BindingSet,
    pub(crate) cc_flags: Vec<String>,
    pub(crate) c_sources: Vec<PathBuf>,
    pub(crate) config_hash: String,
}

/// Inputs needed to compute or recompute a [`BuildConfig`].
pub(crate) struct BuildConfigInputs<'a> {
    pub(crate) primary_path: &'a Path,
    pub(crate) output_path: &'a Path,
    pub(crate) obj_dir: Option<&'a Path>,
    pub(crate) compiler: &'a Tool,
    pub(crate) archiver: Option<&'a Tool>,
    pub(crate) kind: BuildKind,
    pub(crate) profile: Option<BuildProfile>,
    pub(crate) arena_size: Option<u64>,
    pub(crate) lib_dirs: &'a [PathBuf],
    pub(crate) auto_c_source: bool,
    pub(crate) emit_c: Option<&'a Path>,
    pub(crate) emit_h: Option<&'a Path>,
    pub(crate) emit_ir: Option<&'a Path>,
    pub(crate) source_map: Option<&'a Path>,
    pub(crate) cli_cc_flags: &'a [String],
    pub(crate) cli_c_sources: &'a [PathBuf],
    pub(crate) package_build_config: &'a loi::package::PackageBuildConfig,
}

impl<'a> BuildConfigInputs<'a> {
    pub(crate) fn from_request(
        request: &'a BuildRequest<'a>,
        primary_path: &'a Path,
        output_path: &'a Path,
        compiler: &'a Tool,
        archiver: Option<&'a Tool>,
        lib_dirs: &'a [PathBuf],
        package_build_config: &'a loi::package::PackageBuildConfig,
    ) -> Self {
        Self {
            primary_path,
            output_path,
            obj_dir: request.obj_dir,
            compiler,
            archiver,
            kind: request.kind,
            profile: request.profile,
            arena_size: request.arena_size,
            lib_dirs,
            auto_c_source: request.auto_c_source,
            emit_c: request.emit_c,
            emit_h: request.emit_h,
            emit_ir: request.emit_ir,
            source_map: request.source_map,
            cli_cc_flags: request.cc_flags,
            cli_c_sources: request.c_sources,
            package_build_config,
        }
    }
}

impl BuildConfig {
    pub(crate) fn from_manifest(
        old_manifest: Option<&BuildManifest>,
        inputs: &BuildConfigInputs<'_>,
    ) -> Self {
        // The fast path reaches binding metadata through the module paths the
        // previous manifest recorded, so it never parses a source file.
        let bindings = resolve_manifest_bindings(old_manifest, inputs.lib_dirs);
        let cc_flags = merge_package_cc_flags(
            effective_cc_flags(inputs.cli_cc_flags, &bindings),
            inputs.package_build_config,
        );
        let c_sources = effective_c_sources(inputs.cli_c_sources, &bindings);
        let digest = bindings.digest();
        let config_hash = Self::hash(inputs, &cc_flags, &c_sources, &digest);
        Self {
            bindings,
            cc_flags,
            c_sources,
            config_hash,
        }
    }

    /// Replace the bindings with the discovered set and recompute the flags
    /// and configuration hash when the set changed.
    pub(crate) fn refresh(
        &mut self,
        discovered: loi::bindings::BindingSet,
        inputs: &BuildConfigInputs<'_>,
    ) {
        if discovered == self.bindings {
            return;
        }
        self.bindings = discovered;
        self.cc_flags = merge_package_cc_flags(
            effective_cc_flags(inputs.cli_cc_flags, &self.bindings),
            inputs.package_build_config,
        );
        self.c_sources = effective_c_sources(inputs.cli_c_sources, &self.bindings);
        let digest = self.bindings.digest();
        self.config_hash = Self::hash(inputs, &self.cc_flags, &self.c_sources, &digest);
    }

    fn hash(
        inputs: &BuildConfigInputs<'_>,
        cc_flags: &[String],
        c_sources: &[PathBuf],
        binding_digest: &str,
    ) -> String {
        build_config_hash(
            inputs.primary_path,
            inputs.output_path,
            inputs.obj_dir,
            inputs.compiler,
            inputs.archiver,
            inputs.kind,
            inputs.profile,
            cc_flags,
            inputs.arena_size,
            inputs.lib_dirs,
            inputs.auto_c_source,
            c_sources,
            inputs.emit_c,
            inputs.emit_h,
            inputs.emit_ir,
            inputs.source_map,
            binding_digest,
        )
    }
}
