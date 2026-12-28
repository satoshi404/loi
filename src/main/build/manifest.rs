//! Build manifest types, encoding and storage.

use super::*;

/// One reusable object artifact from the multi-object pipeline.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildObject {
    pub(crate) key: String,
    pub(crate) object_path: PathBuf,
    pub(crate) fingerprint: String,
}

/// Persistent build manifest next to the output. It records enough state to
/// prove a no-op build without parsing, and enough per-module detail to explain
/// selective invalidation on a real rebuild.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BuildManifest {
    pub(crate) target: PathBuf,
    pub(crate) config_hash: String,
    pub(crate) target_fingerprint: String,
    pub(crate) link_fingerprint: String,
    pub(crate) modules: Vec<ModuleFingerprint>,
    pub(crate) objects: Vec<BuildObject>,
    pub(crate) c_sources: Vec<(PathBuf, String)>,
    /// Package `bindings.json` files that contributed flags to this build.
    pub(crate) bindings: Vec<BindingRecord>,
}

/// A `bindings.json` whose metadata was applied to this build.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BindingRecord {
    pub(crate) path: PathBuf,
    pub(crate) hash: String,
}

pub(crate) const BUILD_MANIFEST_SCHEMA: &str = "loi-build-manifest-v1";
pub(crate) fn build_manifest_path(output: &Path) -> PathBuf {
    let mut path = output.as_os_str().to_os_string();
    path.push(".loi-manifest");
    PathBuf::from(path)
}

pub(crate) fn multi_build_manifest_path(
    primary: &Path,
    output: Option<&Path>,
    obj_dir: Option<&Path>,
) -> PathBuf {
    if let Some(output) = output {
        return build_manifest_path(output);
    }
    if let Some(obj_dir) = obj_dir {
        return obj_dir.join(".loi-manifest");
    }
    let mut path = primary.as_os_str().to_os_string();
    path.push(".loi-build-manifest");
    PathBuf::from(path)
}

pub(crate) fn encode_manifest_field(text: &str) -> String {
    let mut encoded = String::new();
    for ch in text.chars() {
        match ch {
            '%' => encoded.push_str("%25"),
            ' ' => encoded.push_str("%20"),
            '\t' => encoded.push_str("%09"),
            '\n' => encoded.push_str("%0A"),
            '\r' => encoded.push_str("%0D"),
            _ => encoded.push(ch),
        }
    }
    encoded
}

pub(crate) fn decode_manifest_field(text: &str) -> Option<String> {
    let mut decoded = String::new();
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '%' {
            decoded.push(ch);
            continue;
        }
        let hi = chars.next()?;
        let lo = chars.next()?;
        let byte = u8::from_str_radix(&format!("{hi}{lo}"), 16).ok()?;
        decoded.push(match byte {
            b'%' => '%',
            b' ' => ' ',
            b'\t' => '\t',
            0x0A => '\n',
            0x0D => '\r',
            _ => return None,
        });
    }
    Some(decoded)
}

pub(crate) fn manifest_field(value: &str) -> String {
    encode_manifest_field(value)
}

pub(crate) fn manifest_path_field(value: &Path) -> String {
    encode_manifest_field(&value.to_string_lossy())
}

pub(crate) fn manifest_line(fields: &[String]) -> String {
    let mut line = fields.join(" ");
    line.push('\n');
    line
}

pub(crate) fn write_atomic(path: &Path, contents: &str) -> std::io::Result<()> {
    let mut temporary = path.as_os_str().to_os_string();
    temporary.push(format!(".tmp.{}", process::id()));
    let temporary = PathBuf::from(temporary);
    fs::write(&temporary, contents)?;
    if let Err(error) = fs::rename(&temporary, path) {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    Ok(())
}

pub(crate) fn write_build_manifest(path: &Path, manifest: &BuildManifest) -> std::io::Result<()> {
    let mut text = String::new();
    text.push_str(BUILD_MANIFEST_SCHEMA);
    text.push('\n');
    text.push_str(&manifest_line(&[
        "target".to_string(),
        manifest_path_field(&manifest.target),
    ]));
    text.push_str(&manifest_line(&[
        "config".to_string(),
        manifest.config_hash.clone(),
    ]));
    text.push_str(&manifest_line(&[
        "target-fingerprint".to_string(),
        manifest.target_fingerprint.clone(),
    ]));
    text.push_str(&manifest_line(&[
        "link-fingerprint".to_string(),
        manifest.link_fingerprint.clone(),
    ]));
    for module in &manifest.modules {
        text.push_str(&manifest_line(&[
            "module".to_string(),
            manifest_field(&module.name),
            manifest_path_field(&module.path),
            module.source_hash.clone(),
            module.interface_hash.clone(),
            module.surface_hash.clone(),
        ]));
        for dep in &module.direct_deps {
            text.push_str(&manifest_line(&[
                "dep".to_string(),
                manifest_path_field(&module.path),
                manifest_path_field(dep),
            ]));
        }
    }
    for object in &manifest.objects {
        text.push_str(&manifest_line(&[
            "object".to_string(),
            manifest_field(&object.key),
            manifest_path_field(&object.object_path),
            object.fingerprint.clone(),
        ]));
    }
    for (source, hash) in &manifest.c_sources {
        text.push_str(&manifest_line(&[
            "csource".to_string(),
            manifest_path_field(source),
            hash.clone(),
        ]));
    }
    for binding in &manifest.bindings {
        text.push_str(&manifest_line(&[
            "binding".to_string(),
            manifest_path_field(&binding.path),
            binding.hash.clone(),
        ]));
    }
    text.push_str("end\n");
    write_atomic(path, &text)
}

pub(crate) fn read_build_manifest(path: &Path) -> Option<BuildManifest> {
    let text = fs::read_to_string(path).ok()?;
    let mut lines = text.lines();
    if lines.next()? != BUILD_MANIFEST_SCHEMA {
        return None;
    }
    let mut target = None;
    let mut config_hash = None;
    let mut target_fingerprint = None;
    let mut link_fingerprint = None;
    let mut modules: Vec<ModuleFingerprint> = Vec::new();
    let mut objects = Vec::new();
    let mut c_sources = Vec::new();
    let mut bindings = Vec::new();
    let mut deps: HashMap<PathBuf, Vec<PathBuf>> = HashMap::new();
    for line in lines {
        let fields = line.split(' ').collect::<Vec<_>>();
        match fields.first().copied() {
            Some("end") => break,
            Some("target") if fields.len() == 2 => {
                target = Some(PathBuf::from(decode_manifest_field(fields[1])?));
            }
            Some("config") if fields.len() == 2 => config_hash = Some(fields[1].to_string()),
            Some("target-fingerprint") if fields.len() == 2 => {
                target_fingerprint = Some(fields[1].to_string());
            }
            Some("link-fingerprint") if fields.len() == 2 => {
                link_fingerprint = Some(fields[1].to_string());
            }
            Some("module") if fields.len() == 6 => {
                modules.push(ModuleFingerprint {
                    name: decode_manifest_field(fields[1])?,
                    path: PathBuf::from(decode_manifest_field(fields[2])?),
                    source_hash: fields[3].to_string(),
                    interface_hash: fields[4].to_string(),
                    surface_hash: fields[5].to_string(),
                    direct_deps: Vec::new(),
                });
            }
            Some("dep") if fields.len() == 3 => {
                let module = PathBuf::from(decode_manifest_field(fields[1])?);
                let dep = PathBuf::from(decode_manifest_field(fields[2])?);
                deps.entry(module).or_default().push(dep);
            }
            Some("object") if fields.len() == 4 => {
                objects.push(BuildObject {
                    key: decode_manifest_field(fields[1])?,
                    object_path: PathBuf::from(decode_manifest_field(fields[2])?),
                    fingerprint: fields[3].to_string(),
                });
            }
            Some("csource") if fields.len() == 3 => {
                c_sources.push((
                    PathBuf::from(decode_manifest_field(fields[1])?),
                    fields[2].to_string(),
                ));
            }
            Some("binding") if fields.len() == 3 => {
                bindings.push(BindingRecord {
                    path: PathBuf::from(decode_manifest_field(fields[1])?),
                    hash: fields[2].to_string(),
                });
            }
            _ => return None,
        }
    }
    for module in &mut modules {
        if let Some(module_deps) = deps.remove(&module.path) {
            module.direct_deps = module_deps;
        }
    }
    Some(BuildManifest {
        target: target?,
        config_hash: config_hash?,
        target_fingerprint: target_fingerprint?,
        link_fingerprint: link_fingerprint.unwrap_or_default(),
        modules,
        objects,
        c_sources,
        bindings,
    })
}
