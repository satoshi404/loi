//! Module and build fingerprints.

use super::*;

/// Independent fingerprint for one source module.
///
/// `source_hash` covers the module text, `interface_hash` covers only the
/// declarations other modules may observe, and `surface_hash` folds the
/// interface hashes of every imported module (transitively). A consumer only
/// needs to be rechecked when the surface it sees changes, which is what makes
/// a private body edit stop at the edited module.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ModuleFingerprint {
    pub(crate) name: String,
    pub(crate) path: PathBuf,
    pub(crate) source_hash: String,
    pub(crate) interface_hash: String,
    pub(crate) surface_hash: String,
    pub(crate) direct_deps: Vec<PathBuf>,
}
/// Convert an expression to a string for hashing/display purposes.
pub(crate) fn expr_to_string(expr: &loi::ast::Expr) -> String {
    use loi::ast::ExprKind;
    match &expr.kind {
        ExprKind::Int(text) => text.clone(),
        ExprKind::Float(text) => text.clone(),
        ExprKind::Binary { op, left, right } => {
            format!(
                "({} {:?} {})",
                expr_to_string(left),
                op,
                expr_to_string(right)
            )
        }
        ExprKind::Unary { op, operand } => {
            format!("{:?}{}", op, expr_to_string(operand))
        }
        _ => format!("<expr:{}>", expr.span.line),
    }
}

/// Span-free rendering of a Loi type. Spans are diagnostic metadata, so a
/// whitespace edit must not look like an interface change.
pub(crate) fn hash_type_text(ty: &loi::Type, out: &mut String) {
    use loi::Type;
    match ty {
        Type::Named(name, _) => {
            out.push('n');
            out.push_str(name);
        }
        Type::Slice(inner, _) => {
            out.push('[');
            hash_type_text(inner, out);
            out.push(']');
        }
        Type::Never(_) => out.push('!'),
        Type::Array(array) => {
            out.push('a');
            hash_type_text(&array.element, out);
            out.push(';');
            out.push_str(&expr_to_string(&array.size));
        }
        Type::Generic(name, args, _) => {
            out.push('g');
            out.push_str(name);
            out.push('<');
            for arg in args {
                hash_type_text(arg, out);
                out.push(',');
            }
            out.push('>');
        }
        Type::Callback { params, result, .. } => {
            out.push('c');
            out.push('(');
            for param in params {
                hash_type_text(param, out);
                out.push(',');
            }
            out.push_str(")=>");
            match result {
                Some(result) => hash_type_text(result, out),
                None => out.push_str("void"),
            }
        }
    }
}

pub(crate) fn type_fingerprint_text(ty: &loi::Type) -> String {
    let mut out = String::new();
    hash_type_text(ty, &mut out);
    out
}

/// Hash declarative `@attributes` into the module interface fingerprint.
///
/// ABI-affecting attributes (`@export_name`, `@calling_convention`, `@entry`,
/// `@packed`) and codegen hints must invalidate dependents when edited.
pub(crate) fn hash_attributes(attrs: &[loi::Attribute], out: &mut String) {
    for attr in attrs {
        out.push('@');
        out.push_str(&attr.name);
        out.push('(');
        for arg in &attr.args {
            if let Some(key) = &arg.key {
                out.push_str(key);
                out.push('=');
            }
            out.push_str(&arg.value.to_string());
            out.push(',');
        }
        out.push_str(");");
    }
}

pub(crate) fn hash_with_block(attrs: Option<&loi::WithBlock>, out: &mut String) {
    let Some(block) = attrs else {
        return;
    };
    out.push('{');
    for attr in &block.attrs {
        out.push_str(&attr.key);
        out.push('=');
        out.push_str(&attr.value.to_string());
        out.push(';');
    }
    out.push('}');
}

pub(crate) fn hash_type_params(params: &[loi::TypeParam], out: &mut String) {
    for param in params {
        out.push_str(&param.name);
        out.push(':');
        for bound in &param.bounds {
            out.push_str(&bound.to_string());
            out.push('+');
        }
        out.push(';');
    }
}

pub(crate) fn hash_import_surface(kind: &loi::ImportKind, out: &mut String) {
    use loi::ImportKind;
    match kind {
        ImportKind::Path { path, alias, .. } => {
            out.push_str("path:");
            out.push_str(path);
            if let Some(alias) = alias {
                out.push_str(" as ");
                out.push_str(&alias.name);
            }
        }
        ImportKind::Logical { segments, alias } => {
            out.push_str("logical:");
            for (index, segment) in segments.iter().enumerate() {
                if index > 0 {
                    out.push_str("::");
                }
                out.push_str(&segment.name);
            }
            if let Some(alias) = alias {
                out.push_str(" as ");
                out.push_str(&alias.name);
            }
        }
        ImportKind::Group { base, items } => {
            out.push_str("group:");
            for (index, segment) in base.iter().enumerate() {
                if index > 0 {
                    out.push_str("::");
                }
                out.push_str(&segment.name);
            }
            out.push_str("::{");
            for item in items {
                out.push_str(&item.name.name);
                if let Some(alias) = &item.alias {
                    out.push_str(" as ");
                    out.push_str(&alias.name);
                }
                out.push(',');
            }
            out.push('}');
        }
    }
}

/// Hash only the declarations another module can observe. Function bodies are
/// excluded unless the body itself is observable: `comptime` flows are folded
/// at their call sites and generic templates are instantiated by consumers.
pub(crate) fn module_interface_hash(module: &LoadedModule) -> String {
    let mut out = String::new();
    out.push_str(&module.name);
    out.push('\n');
    for item in &module.items {
        match item {
            loi::Item::Import(decl) => {
                if decl.public {
                    out.push_str("open-import ");
                    hash_import_surface(&decl.kind, &mut out);
                    out.push('\n');
                }
            }
            loi::Item::Interface(decl) if decl.visibility == loi::Visibility::Visible => {
                out.push_str("shape ");
                out.push_str(&decl.name);
                out.push('<');
                hash_type_params(&decl.type_params, &mut out);
                out.push_str("> {");
                for field in &decl.fields {
                    out.push_str(&field.name);
                    out.push(':');
                    out.push_str(&type_fingerprint_text(&field.ty));
                    if let Some(default) = &field.default {
                        out.push('=');
                        out.push_str(&format!("{default:?}"));
                    }
                    out.push(';');
                }
                hash_attributes(&decl.attributes, &mut out);
                hash_with_block(decl.with_attrs.as_ref(), &mut out);
                out.push_str("}\n");
            }
            loi::Item::Mark(decl) if decl.visibility == loi::Visibility::Visible => {
                out.push_str("mark ");
                out.push_str(&decl.name);
                out.push('[');
                for variant in &decl.variants {
                    out.push_str(&variant.name);
                    out.push(',');
                }
                hash_attributes(&decl.attributes, &mut out);
                hash_with_block(decl.with_attrs.as_ref(), &mut out);
                out.push_str("]\n");
            }
            loi::Item::Choice(decl) if decl.visibility == loi::Visibility::Visible => {
                out.push_str("choice ");
                out.push_str(&decl.name);
                // Type parameters and payload-free variants change the public
                // interface, so both must feed the module fingerprint.
                if !decl.type_params.is_empty() {
                    out.push('<');
                    for param in &decl.type_params {
                        out.push_str(&param.name);
                        out.push(',');
                    }
                    out.push('>');
                }
                out.push('[');
                for variant in &decl.variants {
                    out.push_str(&variant.name);
                    if let Some(ty) = &variant.ty {
                        out.push(':');
                        out.push_str(&type_fingerprint_text(ty));
                    }
                    out.push(',');
                }
                hash_attributes(&decl.attributes, &mut out);
                hash_with_block(decl.with_attrs.as_ref(), &mut out);
                out.push_str("]\n");
            }
            loi::Item::Opaque(decl) if decl.visibility == loi::Visibility::Visible => {
                out.push_str("opaque ");
                out.push_str(&decl.name);
                hash_attributes(&decl.attributes, &mut out);
                hash_with_block(decl.with_attrs.as_ref(), &mut out);
                out.push('\n');
            }
            loi::Item::Global(decl) if decl.visibility == loi::Visibility::Visible => {
                out.push_str(if decl.mutable { "var " } else { "let " });
                out.push_str(&decl.name);
                out.push(':');
                if let Some(ty) = &decl.ty {
                    out.push_str(&type_fingerprint_text(ty));
                }
                out.push('=');
                out.push_str(&format!("{:?}", decl.value));
                hash_attributes(&decl.attributes, &mut out);
                hash_with_block(decl.with_attrs.as_ref(), &mut out);
                out.push('\n');
            }
            loi::Item::Function(decl) if decl.visibility == loi::Visibility::Visible => {
                out.push_str("flow ");
                out.push_str(&decl.name);
                out.push('<');
                hash_type_params(&decl.type_params, &mut out);
                out.push_str(">(");
                for param in &decl.params {
                    out.push_str(match param.direction {
                        loi::Direction::In => "in:",
                        loi::Direction::Out => "out:",
                        loi::Direction::Inout => "inout:",
                    });
                    if param.variadic {
                        out.push_str("...");
                    }
                    out.push_str(&param.name);
                    out.push(':');
                    out.push_str(&type_fingerprint_text(&param.ty));
                    out.push(',');
                }
                out.push_str(")=>");
                if let Some(ret) = &decl.return_type {
                    out.push_str(&type_fingerprint_text(ret));
                } else {
                    out.push_str("void");
                }
                if decl.comptime {
                    out.push_str(" comptime");
                }
                if decl.pure {
                    out.push_str(" pure");
                }
                if decl.io {
                    out.push_str(" io");
                }
                if decl.allocates {
                    out.push_str(" alloc");
                }
                if decl.external {
                    out.push_str(" extern");
                }
                if let Some(link_name) = &decl.link_name {
                    out.push_str(" as ");
                    out.push_str(link_name);
                }
                hash_attributes(&decl.attributes, &mut out);
                hash_with_block(decl.with_attrs.as_ref(), &mut out);
                // Constant-folded and generic bodies are visible to consumers.
                if decl.comptime || !decl.type_params.is_empty() {
                    out.push_str(" body=");
                    out.push_str(&format!("{:?}", decl.body));
                }
                out.push('\n');
            }
            _ => {}
        }
    }
    hash_text(&out)
}

/// Direct module dependencies from the real resolver's bookkeeping. `imports`
/// holds module imports and `imported_items` holds `import module::item`
/// bindings; both are already resolved to module ids, so this does not add a
/// second resolver.
pub(crate) fn module_dependency_ids(modules: &[LoadedModule], id: usize) -> Vec<usize> {
    let mut deps = HashSet::new();
    for (_, child, _) in &modules[id].imports {
        if *child != id {
            deps.insert(*child);
        }
    }
    for (_, _, parent, _) in &modules[id].imported_items {
        if *parent != id {
            deps.insert(*parent);
        }
    }
    let mut deps = deps.into_iter().collect::<Vec<_>>();
    deps.sort_by(|left, right| {
        modules[*left]
            .name
            .cmp(&modules[*right].name)
            .then_with(|| modules[*left].path.cmp(&modules[*right].path))
    });
    deps
}

pub(crate) fn module_surface_hash(
    id: usize,
    deps: &[Vec<usize>],
    local: &[String],
    keys: &[PathBuf],
    memo: &mut [Option<String>],
    visiting: &mut [bool],
) -> String {
    if let Some(hash) = &memo[id] {
        return hash.clone();
    }
    if visiting[id] {
        // The real resolver reports import cycles; stay deterministic and
        // conservative if a malformed graph reaches this point.
        return local[id].clone();
    }
    visiting[id] = true;
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, local[id].as_bytes());
    let mut ordered = deps[id].clone();
    ordered.sort_by_key(|dep| keys[*dep].clone());
    for dep in ordered {
        mix_path(&mut hash, &keys[dep]);
        mix(
            &mut hash,
            module_surface_hash(dep, deps, local, keys, memo, visiting).as_bytes(),
        );
    }
    visiting[id] = false;
    let hash = format!("{hash:016x}");
    memo[id] = Some(hash.clone());
    hash
}

pub(crate) fn compute_module_fingerprints(modules: &[LoadedModule]) -> Vec<ModuleFingerprint> {
    let keys = modules
        .iter()
        .map(|module| canonical_key(&module.path))
        .collect::<Vec<_>>();
    let deps = (0..modules.len())
        .map(|id| module_dependency_ids(modules, id))
        .collect::<Vec<_>>();
    let local = modules
        .iter()
        .map(module_interface_hash)
        .collect::<Vec<_>>();
    let mut memo = vec![None; modules.len()];
    let mut visiting = vec![false; modules.len()];
    let mut fingerprints = Vec::with_capacity(modules.len());
    for (id, module) in modules.iter().enumerate() {
        let surface_hash = module_surface_hash(id, &deps, &local, &keys, &mut memo, &mut visiting);
        fingerprints.push(ModuleFingerprint {
            name: module.name.clone(),
            path: keys[id].clone(),
            source_hash: hash_text(&module.source),
            interface_hash: local[id].clone(),
            surface_hash,
            direct_deps: deps[id].iter().map(|dep| keys[*dep].clone()).collect(),
        });
    }
    fingerprints.sort_by(|left, right| left.path.cmp(&right.path));
    fingerprints
}

pub(crate) fn tool_metadata(hash: &mut u64, tool: &Tool) {
    mix_tool(hash, tool);
}

/// Mix the running compiler's identity into a fingerprint.
///
/// The package version alone does not change between local rebuilds, so a
/// rebuilt compiler with the same version could otherwise reuse artifacts
/// produced by the previous binary.
pub(crate) fn mix_compiler_identity(hash: &mut u64) {
    mix(hash, env!("CARGO_PKG_VERSION").as_bytes());
    if let Ok(exe) = env::current_exe() {
        mix_path(hash, &exe);
        if let Ok(metadata) = fs::metadata(&exe) {
            mix(hash, &metadata.len().to_le_bytes());
            if let Ok(modified) = metadata.modified()
                && let Ok(duration) = modified.duration_since(std::time::UNIX_EPOCH)
            {
                mix(hash, &duration.as_nanos().to_le_bytes());
            }
        }
    }
}

/// Fingerprint everything except module sources: tools, target identity,
/// import roots and output-selection flags. If this changes, every cached
/// module is invalid.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_config_hash(
    primary: &Path,
    output: &Path,
    obj_dir: Option<&Path>,
    compiler: &Tool,
    archiver: Option<&Tool>,
    kind: BuildKind,
    profile: Option<BuildProfile>,
    cc_flags: &[String],
    arena_size: Option<u64>,
    lib_dirs: &[PathBuf],
    auto_c_source: bool,
    c_sources: &[PathBuf],
    emit_c: Option<&Path>,
    emit_h: Option<&Path>,
    emit_ir: Option<&Path>,
    source_map: Option<&Path>,
    binding_digest: &str,
) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix_compiler_identity(&mut hash);
    // Target and `@cfg(feature = "...")` change which declarations exist, so a
    // different target/feature set must invalidate every cached object.
    let cfg = loi::attributes::active_cfg();
    mix(&mut hash, b"target:");
    mix(&mut hash, cfg.target.os.as_bytes());
    mix(&mut hash, b"\0");
    mix(&mut hash, cfg.target.arch.as_bytes());
    mix(&mut hash, b"\0");
    mix(&mut hash, cfg.target.target_env.as_bytes());
    mix(&mut hash, b"\0");
    mix(&mut hash, &cfg.target.pointer_width.to_le_bytes());
    mix(&mut hash, cfg.target.triple.as_bytes());
    let mut features = cfg.features.iter().cloned().collect::<Vec<_>>();
    features.sort();
    for feature in features {
        mix(&mut hash, b"feature:");
        mix(&mut hash, feature.as_bytes());
        mix(&mut hash, b"\0");
    }
    mix_path(&mut hash, primary);
    mix_path(&mut hash, output);
    if let Some(obj_dir) = obj_dir {
        mix_path(&mut hash, obj_dir);
    }
    tool_metadata(&mut hash, compiler);
    if let Some(archiver) = archiver {
        tool_metadata(&mut hash, archiver);
    }
    mix(
        &mut hash,
        &[match kind {
            BuildKind::Exe => 0,
            BuildKind::Object => 1,
            BuildKind::Library => 2,
        }],
    );
    mix(
        &mut hash,
        &[match profile {
            None => 0,
            Some(BuildProfile::Debug) => 1,
            Some(BuildProfile::O0) => 2,
            Some(BuildProfile::O1) => 3,
            Some(BuildProfile::O2) => 4,
            Some(BuildProfile::Release) => 5,
            Some(BuildProfile::O3) => 6,
            Some(BuildProfile::Os) => 7,
            Some(BuildProfile::Size) => 8,
            Some(BuildProfile::Oz) => 9,
        }],
    );
    for flag in cc_flags {
        mix(&mut hash, flag.as_bytes());
    }
    if let Some(size) = arena_size {
        mix(&mut hash, &size.to_le_bytes());
    }
    let mut roots = lib_dirs.to_vec();
    roots.sort();
    for root in roots {
        mix_path(&mut hash, &root);
    }
    mix(&mut hash, &[auto_c_source as u8]);
    for source in c_sources {
        mix_path(&mut hash, source);
        if let Some(content_hash) = hash_file_bytes(source) {
            mix(&mut hash, content_hash.as_bytes());
        }
    }
    for path in [emit_c, emit_h, emit_ir, source_map].into_iter().flatten() {
        mix_path(&mut hash, path);
    }
    mix(&mut hash, binding_digest.as_bytes());
    // Target is part of the build identity: cross builds must not reuse cache.
    let t = loi::attributes::active_cfg().target.clone();
    mix(&mut hash, t.os.as_bytes());
    mix(&mut hash, b" ");
    mix(&mut hash, t.arch.as_bytes());
    mix(&mut hash, b" ");
    mix(&mut hash, t.target_env.as_bytes());
    mix(&mut hash, b" ");
    mix(&mut hash, &t.pointer_width.to_le_bytes());
    mix(&mut hash, t.triple.as_bytes());
    format!("{hash:016x}")
}
pub(crate) fn module_fingerprint_paths(fingerprints: &[ModuleFingerprint]) -> Vec<PathBuf> {
    fingerprints
        .iter()
        .map(|module| module.path.clone())
        .collect()
}
pub(crate) fn unit_key(input_path: &Path, module_paths: &[PathBuf]) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix_path(&mut hash, input_path);
    let mut sorted = module_paths.to_vec();
    sorted.sort();
    sorted.dedup();
    for path in sorted {
        mix(&mut hash, &[0u8]);
        mix_path(&mut hash, &path);
    }
    format!("{hash:016x}")
}

/// Fingerprint one translation unit for artifact reuse.
///
/// A unit's generated C depends on its own module bodies, the interfaces of the
/// modules in its transitive import closure, and the monomorphized instances
/// assigned to it. Private body edits in modules it does not own, and interface
/// edits in modules outside its closure, therefore do not invalidate its
/// object, while any interface edit inside the closure does.
pub(crate) fn unit_fingerprint(
    config_hash: &str,
    input_path: &Path,
    unit_keys: &[PathBuf],
    owned_keys: &[PathBuf],
    instances: &[String],
    modules: &[ModuleFingerprint],
) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, config_hash.as_bytes());
    mix_path(&mut hash, input_path);
    let mut modules = modules
        .iter()
        .filter(|module| unit_keys.contains(&module.path))
        .cloned()
        .collect::<Vec<_>>();
    modules.sort_by(|left, right| left.path.cmp(&right.path));
    for module in &modules {
        mix_path(&mut hash, &module.path);
        mix(&mut hash, module.interface_hash.as_bytes());
        if owned_keys.contains(&module.path) {
            mix(&mut hash, module.source_hash.as_bytes());
        }
    }
    let mut instances = instances.to_vec();
    instances.sort();
    for instance in &instances {
        mix(&mut hash, instance.as_bytes());
    }
    format!("{hash:016x}")
}

pub(crate) fn link_fingerprint(
    kind: BuildKind,
    config_hash: &str,
    objects: &[BuildObject],
    c_sources: &[(PathBuf, String)],
    output: &Path,
) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, config_hash.as_bytes());
    mix(
        &mut hash,
        &[match kind {
            BuildKind::Exe => 0,
            BuildKind::Object => 1,
            BuildKind::Library => 2,
        }],
    );
    mix_path(&mut hash, output);
    let mut objects = objects.to_vec();
    objects.sort_by(|left, right| left.object_path.cmp(&right.object_path));
    for object in &objects {
        mix_path(&mut hash, &object.object_path);
        mix(&mut hash, object.fingerprint.as_bytes());
    }
    let mut c_sources = c_sources.to_vec();
    c_sources.sort_by(|left, right| left.0.cmp(&right.0));
    for (path, source_hash) in &c_sources {
        mix_path(&mut hash, path);
        mix(&mut hash, source_hash.as_bytes());
    }
    format!("{hash:016x}")
}

/// Target fingerprint derived from the manifest itself, so the no-op path can
/// recompute it without parsing or regenerating C.
pub(crate) fn modules_target_fingerprint(
    modules: &[ModuleFingerprint],
    config_hash: &str,
    c_sources: &[(PathBuf, String)],
) -> String {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    mix(&mut hash, config_hash.as_bytes());
    let mut modules = modules.to_vec();
    modules.sort_by(|left, right| left.path.cmp(&right.path));
    for module in &modules {
        mix_path(&mut hash, &module.path);
        mix(&mut hash, module.source_hash.as_bytes());
    }
    let mut c_sources = c_sources.to_vec();
    c_sources.sort_by(|left, right| left.0.cmp(&right.0));
    for (path, source_hash) in &c_sources {
        mix_path(&mut hash, path);
        mix(&mut hash, source_hash.as_bytes());
    }
    format!("{hash:016x}")
}
