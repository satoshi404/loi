//! Stage cache for semantic and monomorphized results.

use super::*;

pub(crate) const STAGE_CACHE_SCHEMA: &str = "loi-stage-cache-v2";

/// Cached monomorphizer output plus the template-to-instance map the
/// multi-object pipeline needs to assign generated declarations to units.
#[derive(Serialize, serde::Deserialize)]
pub(crate) struct MonoStageCache {
    pub(crate) program: loi::Program,
    pub(crate) instances: HashMap<String, String>,
}

/// Content key for the checker and monomorphizer stages. Both consume the
/// complete parsed program plus the active `@cfg` set, so every module's source
/// and interface hash and the enabled features participate; toolchain/profile
/// flags do not.
pub(crate) fn semantic_stage_key(fingerprints: &[ModuleFingerprint]) -> String {
    let mut entries = fingerprints
        .iter()
        .map(|fingerprint| {
            (
                canonical_key(&fingerprint.path)
                    .to_string_lossy()
                    .to_string(),
                fingerprint.source_hash.clone(),
                fingerprint.interface_hash.clone(),
            )
        })
        .collect::<Vec<_>>();
    entries.sort();
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, STAGE_CACHE_SCHEMA.as_bytes());
    mix_compiler_identity(&mut hash);
    // A cached semantic result is only valid for the same ABI. Architecture,
    // pointer width and endianness are all part of the interface ABI string.
    mix(&mut hash, loi::modules::interface_abi().as_bytes());
    // Target/features change @cfg evaluation and therefore the checked program.
    let cfg = loi::attributes::active_cfg();
    mix(&mut hash, cfg.target.os.as_bytes());
    mix(&mut hash, cfg.target.arch.as_bytes());
    mix(&mut hash, cfg.target.target_env.as_bytes());
    mix(&mut hash, &cfg.target.pointer_width.to_le_bytes());
    mix(&mut hash, cfg.target.triple.as_bytes());
    let mut feats: Vec<_> = cfg.features.iter().cloned().collect();
    feats.sort();
    for f in feats {
        mix(&mut hash, f.as_bytes());
        mix(&mut hash, b"\0");
    }
    // The enabled `@cfg(feature = "...")` names are part of the checker input:
    // they decide which declarations reach name resolution and typing, so a
    // result cached for another feature set would skip the gating.
    let mut features = loi::attributes::active_cfg()
        .features
        .iter()
        .cloned()
        .collect::<Vec<_>>();
    features.sort();
    mix(&mut hash, b"features\0");
    for feature in features {
        mix(&mut hash, feature.as_bytes());
        mix(&mut hash, b"\0");
    }
    // Profile, target, backend and C compiler flags are deliberately absent:
    // the checker and monomorphizer take only the expanded AST, so those
    // settings cannot change their result. Object and link fingerprints do
    // include the configuration hash, which is what prevents a debug object
    // from being reused for a release build (checked arithmetic differs).
    for (path, source_hash, interface_hash) in entries {
        mix(&mut hash, path.as_bytes());
        mix(&mut hash, source_hash.as_bytes());
        mix(&mut hash, interface_hash.as_bytes());
    }
    format!("{hash:016x}")
}

pub(crate) fn stage_cache_path(cache_dir: &Path, stage: &str, key: &str) -> PathBuf {
    cache_dir.join("stages").join(format!("{stage}-{key}.json"))
}

pub(crate) fn read_stage_cache<T: DeserializeOwned>(path: &Path) -> Option<T> {
    let text = fs::read_to_string(path).ok()?;
    serde_json::from_str(&text).ok()
}

pub(crate) fn write_stage_cache<T: Serialize>(path: &Path, value: &T) {
    let Ok(text) = serde_json::to_string(value) else {
        return;
    };
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        let _ = fs::create_dir_all(parent);
    }
    let _ = write_atomic(path, &text);
}
