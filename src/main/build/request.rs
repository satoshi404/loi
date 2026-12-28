//! Build request description.

use super::*;

pub(crate) struct BuildRequest<'a> {
    pub(crate) output: Option<&'a Path>,
    pub(crate) obj_dir: Option<&'a Path>,
    pub(crate) kind: BuildKind,
    pub(crate) profile: Option<BuildProfile>,
    pub(crate) rebuild: bool,
    pub(crate) emit_c: Option<&'a Path>,
    pub(crate) emit_h: Option<&'a Path>,
    pub(crate) arena_size: Option<u64>,
    pub(crate) source_map: Option<&'a Path>,
    pub(crate) emit_ir: Option<&'a Path>,
    pub(crate) cc_flags: &'a [String],
    pub(crate) c_sources: &'a [PathBuf],
    pub(crate) auto_c_source: bool,
    pub(crate) lib_dirs: &'a [PathBuf],
    pub(crate) jobs: usize,
    pub(crate) unity: bool,
    pub(crate) explain: bool,
    pub(crate) graph: bool,
    pub(crate) why: Option<&'a str>,
}
