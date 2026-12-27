use loi::{
    Diagnostic, Severity, Target,
    attributes::CfgSet,
    attributes::{clear_active_cfg_for_test, set_active_cfg_for_test},
    check, generate_c, parse, tokenize,
};

fn parse_source(source: &str) -> loi::Program {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    parse(tokens).expect("source should parse")
}

fn diagnostics(source: &str) -> Vec<Diagnostic> {
    let program = parse_source(source);
    check(&program)
}

fn messages(source: &str) -> Vec<String> {
    diagnostics(source)
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn generated(source: &str) -> String {
    let program = parse_source(source);
    let diagnostics = check(&program);
    assert!(
        diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "expected no errors, got {diagnostics:#?}"
    );
    generate_c(&program, None).expect("source should generate C")
}

fn function<'a>(program: &'a loi::Program, name: &str) -> &'a loi::FunctionDecl {
    program
        .items
        .iter()
        .find_map(|item| match item {
            loi::Item::Function(decl) if decl.name == name => Some(decl),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing flow {name}"))
}

fn assert_error(source: &str, expected: &str) {
    let found = messages(source);
    assert!(
        found.iter().any(|message| message.contains(expected)),
        "expected an error containing {expected:?}, got {found:#?}"
    );
}

// ---------------------------------------------------------------------
// Parser
// ---------------------------------------------------------------------

#[test]
fn parses_prefix_attribute_without_arguments() {
    let program = parse_source("@inline\nopen flow add => i32 {\n    => 10\n}\n");
    let add = function(&program, "add");
    assert_eq!(add.attributes.len(), 1);
    assert_eq!(add.attributes[0].name, "inline");
    assert!(add.attributes[0].args.is_empty());
    assert_eq!(add.attributes[0].span.line, 1);
}

#[test]
fn parses_attribute_with_string_argument() {
    let program =
        parse_source("@deprecated(\"Use calculate_new\")\nopen flow old => i32 {\n    => 0\n}\n");
    let old = function(&program, "old");
    assert_eq!(old.attributes.len(), 1);
    assert_eq!(
        old.attributes[0].positional(),
        Some(&loi::AttributeValue::String(
            "Use calculate_new".to_string()
        ))
    );
}

#[test]
fn parses_multiple_attributes_and_named_arguments() {
    let program = parse_source(
        "@inline\n@cold\n@cfg(os = \"windows\")\nopen flow win => i32 {\n    => 0\n}\n",
    );
    let win = function(&program, "win");
    assert_eq!(win.attributes.len(), 3);
    assert_eq!(win.attributes[0].name, "inline");
    assert_eq!(win.attributes[1].name, "cold");
    let cfg = &win.attributes[2];
    assert_eq!(cfg.name, "cfg");
    assert_eq!(
        cfg.named("os"),
        Some(&loi::AttributeValue::String("windows".to_string()))
    );
}

#[test]
fn parses_attributes_on_extern_flow_and_shape() {
    let program = parse_source(
        "@calling_convention(\"system\")\nextern flow platform_call => i32\n\n@packed\nopen shape Header {\n    a: u8\n    b: u32\n}\n",
    );
    let external = function(&program, "platform_call");
    assert_eq!(external.attributes.len(), 1);
    assert!(external.external);
    let shape = program
        .items
        .iter()
        .find_map(|item| match item {
            loi::Item::Interface(decl) if decl.name == "Header" => Some(decl),
            _ => None,
        })
        .expect("shape Header");
    assert_eq!(shape.attributes.len(), 1);
    assert_eq!(shape.attributes[0].name, "packed");
}

#[test]
fn rejects_post_signature_attributes() {
    let tokens = tokenize(
        "open flow main => i32 @entry(console) {\n    => 0\n}\n",
        "<test>",
    )
    .expect("lex");
    assert!(parse(tokens).is_err(), "trailing @entry must not parse");
}

#[test]
fn rejects_attributes_on_imports() {
    let tokens = tokenize("@inline\nimport \"lib.loi\"\n", "<test>").expect("lex");
    assert!(parse(tokens).is_err(), "imports cannot carry attributes");
}

// ---------------------------------------------------------------------
// Checker validation
// ---------------------------------------------------------------------

#[test]
fn rejects_unknown_attribute() {
    assert_error(
        "@frobnicate\nflow f {\n}\n",
        "unknown attribute '@frobnicate'",
    );
}

#[test]
fn rejects_duplicate_attribute() {
    assert_error(
        "@inline\n@inline\nflow f {\n}\n",
        "duplicate attribute '@inline'",
    );
}

#[test]
fn rejects_attribute_on_wrong_declaration() {
    assert_error(
        "@inline\nopen shape S {\n    a: i32\n}\n",
        "'@inline' cannot be applied to shape",
    );
}

#[test]
fn rejects_inline_combined_with_noinline() {
    assert_error(
        "@inline\n@noinline\nflow f {\n}\n",
        "'@inline' and '@noinline' cannot be combined",
    );
}

#[test]
fn rejects_unknown_calling_convention() {
    assert_error(
        "@calling_convention(\"vectorcall9\")\nextern flow f => i32\n",
        "unknown calling convention",
    );
}

#[test]
fn rejects_invalid_export_name() {
    assert_error(
        "@export_name(\"not a c name\")\nopen flow f => i32 {\n    => 0\n}\n",
        "'@export_name' must be a valid C identifier",
    );
}

#[test]
fn rejects_invalid_entry_kind() {
    assert_error(
        "@entry(gui)\nopen flow main => i32 {\n    => 0\n}\n",
        "'@entry' expects 'console' or 'windows_gui'",
    );
}

#[test]
fn rejects_entry_outside_main() {
    assert_error(
        "@entry(console)\nflow other => i32 {\n    => 0\n}\n",
        "'@entry' is only allowed on 'main'",
    );
}

#[test]
fn rejects_windows_gui_entry_as_unimplemented() {
    assert_error(
        "@entry(windows_gui)\nopen flow main => i32 {\n    => 0\n}\n",
        "'@entry(windows_gui)' is not implemented yet",
    );
}

#[test]
fn console_entry_on_main_emits_the_c_entry() {
    let c = generated("@entry(console)\nopen flow main => i32 {\n    => 0\n}\n");
    assert!(c.contains("int main(void)"), "missing C entry point");
}

#[test]
fn rejects_duplicate_exported_symbol() {
    assert_error(
        "@export_name(\"same\")\nopen flow a => i32 {\n    => 0\n}\n\n@export_name(\"same\")\nopen flow b => i32 {\n    => 0\n}\n",
        "exported symbol 'same' is declared by both",
    );
}

#[test]
fn warns_on_deprecated_flow_use() {
    let source = "@deprecated(\"use new_fn\")\nflow old_fn => i32 {\n    => 1\n}\n\nflow main => i32 {\n    old_fn()\n    => 0\n}\n";
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == Severity::Warning
                && diagnostic
                    .message
                    .contains("'old_fn' is deprecated: use new_fn")
        }),
        "expected a deprecation warning, got {diagnostics:#?}"
    );
}

#[test]
fn warns_when_nodiscard_result_is_discarded() {
    let source = "@nodiscard\nflow calc => i32 {\n    => 1\n}\n\nflow main => i32 {\n    calc()\n    => 0\n}\n";
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().any(|diagnostic| {
            diagnostic.severity == Severity::Warning
                && diagnostic
                    .message
                    .contains("the result of '@nodiscard' flow 'calc' is discarded")
        }),
        "expected a discard warning, got {diagnostics:#?}"
    );
}

#[test]
fn does_not_warn_when_nodiscard_result_is_used() {
    let source = "@nodiscard\nflow calc => i32 {\n    => 1\n}\n\nflow main => i32 {\n    xs <- calc()\n    => xs\n}\n";
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics
            .iter()
            .all(|diagnostic| { !diagnostic.message.contains("'@nodiscard'") }),
        "unexpected discard warning: {diagnostics:#?}"
    );
}

// ---------------------------------------------------------------------
// `@cfg` conditional compilation
// ---------------------------------------------------------------------

#[test]
fn inactive_cfg_declaration_does_not_error() {
    let source = "@cfg(os = \"definitely_not_a_real_os\")\nflow ghost => i32 {\n    => missing_symbol\n}\n\nflow main => i32 {\n    => 0\n}\n";
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "inactive @cfg must not produce errors, got {diagnostics:#?}"
    );
}

#[test]
fn active_cfg_declaration_is_checked() {
    let os = std::env::consts::OS;
    let source = format!("@cfg(os = \"{os}\")\nflow main => i32 {{\n    => 0\n}}\n");
    let diagnostics = diagnostics(&source);
    assert!(
        diagnostics.is_empty(),
        "active @cfg should check cleanly, got {diagnostics:#?}"
    );
}

#[test]
fn inactive_cfg_feature_is_removed() {
    let source = "@cfg(feature = \"network\")\nflow connect => i32 {\n    => 1\n}\n\nflow main => i32 {\n    => 0\n}\n";
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "@cfg(feature) must be inactive by default, got {diagnostics:#?}"
    );
}

#[test]
fn feature_cfg_follows_the_enabled_feature_set() {
    let source = "@cfg(feature = \"network\")\nflow connect => i32 {\n    => 1\n}\n\nflow main => i32 {\n    => 0\n}\n";
    let program = parse_source(source);
    let connect = program
        .items
        .iter()
        .find(|item| matches!(item, loi::Item::Function(decl) if decl.name == "connect"))
        .expect("connect flow");
    let attrs = loi::attributes::item_attributes(connect);
    let config = loi::attributes::CfgSet::host();
    assert!(!loi::attributes::cfg_allows(attrs, &config));
    let enabled = config.with_feature("network");
    assert!(loi::attributes::cfg_allows(attrs, &enabled));
}

#[test]
fn cli_feature_flag_controls_cfg_declarations() {
    let exe = env!("CARGO_BIN_EXE_loi");
    let dir = std::env::temp_dir().join(format!("loi-cfg-feature-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("main.loi");
    std::fs::write(
        &path,
        "@cfg(feature = \"network\")\nflow connect => i32 {\n    => missing_name\n}\n\nflow main => i32 {\n    => 0\n}\n",
    )
    .expect("write source");

    let off = std::process::Command::new(exe)
        .arg("check")
        .arg(&path)
        .output()
        .expect("run loi check");
    assert!(
        off.status.success(),
        "without --feature the gated flow must stay inactive: {}",
        String::from_utf8_lossy(&off.stderr)
    );

    let on = std::process::Command::new(exe)
        .arg("check")
        .arg(&path)
        .arg("--feature")
        .arg("network")
        .output()
        .expect("run loi check");
    assert!(
        !on.status.success(),
        "with --feature the gated flow must be checked"
    );
    assert!(
        String::from_utf8_lossy(&on.stderr).contains("missing_name"),
        "expected the gated flow body error: {}",
        String::from_utf8_lossy(&on.stderr)
    );
}

#[test]
fn cli_default_features_come_from_the_manifest() {
    let exe = env!("CARGO_BIN_EXE_loi");
    let dir = std::env::temp_dir().join(format!("loi-cfg-defaults-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    std::fs::write(
        dir.join("loi.toml"),
        "name = \"demo\"\nversion = \"0.1.0\"\nfeatures = [\"network\"]\n",
    )
    .expect("write manifest");
    let path = dir.join("main.loi");
    std::fs::write(
        &path,
        "@cfg(feature = \"network\")\nflow connect => i32 {\n    => missing_name\n}\n\nflow main => i32 {\n    => 0\n}\n",
    )
    .expect("write source");

    let with_default = std::process::Command::new(exe)
        .arg("check")
        .arg(&path)
        .current_dir(&dir)
        .output()
        .expect("run loi check");
    assert!(
        !with_default.status.success(),
        "the manifest default feature must be enabled"
    );

    let without_default = std::process::Command::new(exe)
        .arg("check")
        .arg(&path)
        .arg("--no-default-features")
        .current_dir(&dir)
        .output()
        .expect("run loi check");
    assert!(
        without_default.status.success(),
        "--no-default-features must disable the manifest default: {}",
        String::from_utf8_lossy(&without_default.stderr)
    );
}

#[test]
fn inactive_cfg_declaration_is_not_emitted() {
    let c = generated(
        "@cfg(os = \"definitely_not_a_real_os\")\nflow ghost => i32 {\n    => 1\n}\n\nflow main => i32 {\n    => 0\n}\n",
    );
    assert!(!c.contains("ghost"), "inactive flow leaked into C output");
}

#[test]
fn mutually_exclusive_cfg_branches_do_not_collide() {
    let source = "@cfg(os = \"windows\")\nflow platform_init {\n}\n\n@cfg(os = \"linux\")\nflow platform_init {\n}\n\nflow main => i32 {\n    => 0\n}\n";
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.iter().all(|diagnostic| !diagnostic.is_error()),
        "the inactive duplicate must not collide, got {diagnostics:#?}"
    );
}

// ---------------------------------------------------------------------
// C backend
// ---------------------------------------------------------------------

#[test]
fn export_name_renames_the_c_symbol() {
    let c = generated(
        "@export_name(\"custom_symbol\")\nopen flow calculate => i32 {\n    => 10\n}\n\nflow main => i32 {\n    calculate()\n    => 0\n}\n",
    );
    assert!(c.contains("custom_symbol"), "exported symbol missing");
    assert!(
        !c.contains("loi_fn_calculate"),
        "internal symbol name must not be emitted"
    );
}

#[test]
fn inline_noinline_and_cold_emit_c_attributes() {
    let c = generated(
        "@inline\nopen flow fast => i32 {\n    => 1\n}\n\n@noinline\nopen flow slow => i32 {\n    => 2\n}\n\n@cold\nopen flow rare => i32 {\n    => 3\n}\n\nflow main => i32 {\n    fast()\n    slow()\n    rare()\n    => 0\n}\n",
    );
    assert!(c.contains("always_inline"), "missing always_inline");
    assert!(c.contains("noinline"), "missing noinline");
    assert!(c.contains("cold"), "missing cold");
}

#[test]
fn packed_attribute_emits_packed_layout() {
    let c = generated(
        "@packed\nopen shape Header {\n    a: u8\n    b: u32\n}\n\nflow main => i32 {\n    => 0\n}\n",
    );
    assert!(
        c.contains("__attribute__((packed))"),
        "missing packed layout attribute"
    );
}

#[test]
fn calling_convention_stdcall_is_rejected_on_supported_targets() {
    // stdcall is only meaningful on 32-bit x86 Windows. Supported targets
    // (x86_64, aarch64, wasm32) reject it with a clear diagnostic.
    assert_error(
        "@calling_convention(\"stdcall\")\nextern flow platform_call => i32\n\nflow main => i32 {\n    => 0\n}\n",
        "stdcall",
    );
}

fn has_c_compiler() -> bool {
    std::process::Command::new("cc")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

#[test]
fn generated_attributes_compile_as_strict_c11() {
    if !has_c_compiler() {
        eprintln!("skipping: no C compiler");
        return;
    }
    let c = generated(
        "@noinline\nopen flow slow => i32 {\n    => 2\n}\n\n@cold\nopen flow rare => i32 {\n    => 3\n}\n\n@export_name(\"exported_calc\")\nopen flow calc => i32 {\n    => 4\n}\n\n@packed\nopen shape Header {\n    a: u8\n    b: u32\n}\n\nflow main => i32 {\n    slow()\n    rare()\n    calc()\n    => 0\n}\n",
    );
    let dir = std::env::temp_dir().join(format!("loi-attrs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("generated.c");
    std::fs::write(&path, &c).expect("write C");
    let output = std::process::Command::new("cc")
        .args([
            "-std=c11",
            "-pedantic-errors",
            "-Wall",
            "-Wextra",
            "-Werror",
            "-fsyntax-only",
        ])
        .arg(&path)
        .output()
        .expect("run cc");
    assert!(
        output.status.success(),
        "generated C failed strict C11: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn inline_flow_links_at_o0() {
    if !has_c_compiler() {
        eprintln!("skipping: no C compiler");
        return;
    }
    let c = generated(
        "@inline\nopen flow fast => i32 {\n    => 1\n}\n\nflow main => i32 {\n    fast()\n    => 0\n}\n",
    );
    let dir = std::env::temp_dir().join(format!("loi-attrs-link-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("temp dir");
    let path = dir.join("generated.c");
    let exe = dir.join("program");
    std::fs::write(&path, &c).expect("write C");
    let output = std::process::Command::new("cc")
        .args(["-std=c11", "-O0", "-Wno-attributes"])
        .arg(&path)
        .arg("-o")
        .arg(&exe)
        .output()
        .expect("run cc");
    assert!(
        output.status.success(),
        "@inline flow failed to link at -O0: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn llvm_emits_export_name_and_optimization_attributes() {
    let source = "@inline\nopen flow fast => i32 {\n    => 1\n}\n\n@noinline\nopen flow slow => i32 {\n    => 2\n}\n\n@cold\nopen flow rare => i32 {\n    => 3\n}\n\n@export_name(\"exported_calc\")\nopen flow calc => i32 {\n    => 4\n}\n\nflow main => i32 {\n    fast()\n    slow()\n    rare()\n    calc()\n    => 0\n}\n";
    let program = parse_source(source);
    assert!(
        check(&program)
            .iter()
            .all(|diagnostic| !diagnostic.is_error()),
        "source must check cleanly"
    );
    let ir = loi::generate_llvm_ir(&program).expect("IR should generate");
    assert!(ir.contains("@exported_calc("), "missing export_name in IR");
    assert!(ir.contains("alwaysinline"), "missing alwaysinline in IR");
    assert!(ir.contains("noinline"), "missing noinline in IR");
    assert!(
        ir.contains(" cold ") || ir.contains(") cold"),
        "missing cold in IR"
    );
}

// ---------------------------------------------------------------------
// LSP completion
// ---------------------------------------------------------------------

#[test]
fn completion_suggests_attributes_after_at_sign() {
    let items = loi::completions("flow main => i32 {\n}\n\n@\n", "main.loi", 4, 2);
    let labels = items
        .iter()
        .map(|item| item.label.as_str())
        .collect::<Vec<_>>();
    assert!(labels.contains(&"inline"), "missing @inline: {labels:?}");
    assert!(
        labels.contains(&"calling_convention"),
        "missing @calling_convention"
    );
    assert!(labels.contains(&"entry"), "missing @entry");
    assert!(labels.contains(&"cfg"), "missing @cfg");
    // Attribute completion must not fall back to ordinary keywords.
    assert!(!labels.contains(&"flow"), "attributes mixed with keywords");
}

#[test]
fn cfg_arch_hyphen_and_underscore_both_match() {
    let mut cfg = loi::CfgSet::host();
    cfg.target.arch = "x86_64".to_string();
    let src = "@cfg(arch = \"x86-64\")\nflow pick => i32 { => 1 }\n\nflow main => i32 { => 0 }\n";
    let program = parse_source(src);
    let filtered = loi::attributes::filter_program(&program, &cfg);
    let names: Vec<_> = filtered
        .items
        .iter()
        .filter_map(|i| match i {
            loi::Item::Function(f) => Some(f.name.clone()),
            _ => None,
        })
        .collect();
    assert!(
        names.contains(&"pick".to_string()),
        "x86-64 should match x86_64 target: {names:?}"
    );
}

#[test]
fn cfg_unknown_key_is_error() {
    let diagnostics = diagnostics("@cfg(os_name = \"linux\")\nflow main => i32 {\n    => 0\n}\n");
    assert!(
        diagnostics
            .iter()
            .any(|d| d.message.contains("unknown '@cfg' key")),
        "{diagnostics:#?}"
    );
}

#[test]
fn cfg_unknown_value_is_inactive_without_error() {
    let diagnostics = diagnostics(
        "@cfg(os = \"plan9\")\nflow ghost => i32 {\n    => missing\n}\n\nflow main => i32 {\n    => 0\n}\n",
    );
    assert!(
        diagnostics.iter().all(|d| !d.is_error()),
        "{diagnostics:#?}"
    );
}

#[test]
fn target_parse_known_triples() {
    let w = loi::Target::parse("wasm32-wasi").unwrap();
    assert_eq!(w.os, "wasi");
    assert_eq!(w.arch, "wasm32");
    assert_eq!(w.pointer_width, 32);
    let win = loi::Target::parse("x86_64-pc-windows-msvc").unwrap();
    assert_eq!(win.os, "windows");
    assert_eq!(win.arch, "x86_64");
    let lin = loi::Target::parse("x86_64-unknown-linux-gnu").unwrap();
    assert_eq!(lin.os, "linux");
    let arm = loi::Target::parse("aarch64-unknown-linux-gnu").unwrap();
    assert_eq!(arm.arch, "aarch64");
}

#[test]
fn cfg_selects_by_target_os_and_arch() {
    let src = r#"
@cfg(os = "windows")
flow platform => i32 { => 1 }

@cfg(os = "linux")
flow platform => i32 { => 2 }

@cfg(os = "linux", arch = "x86-64")
flow archy => i32 { => 3 }

flow main => i32 { => 0 }
"#;
    let program = parse_source(src);
    // Windows target
    clear_active_cfg_for_test();
    set_active_cfg_for_test(CfgSet::for_target(
        Target::parse("x86_64-pc-windows-msvc").unwrap(),
    ));
    let c = loi::generate_c_prepared(&program, None, None, true).unwrap();
    // Check platform function body for windows (line 3 in source)
    let platform_start = c
        .find("loi_fn_platform(void)  // loi:3:1")
        .expect("windows platform fn");
    let platform_body = &c[platform_start..platform_start + 200];
    assert!(
        platform_body.contains("= 1"),
        "windows should select windows body: {platform_body}"
    );
    assert!(
        !platform_body.contains("= 2"),
        "windows should not select linux body: {platform_body}"
    );
    // Linux target
    clear_active_cfg_for_test();
    set_active_cfg_for_test(CfgSet::for_target(
        Target::parse("x86_64-unknown-linux-gnu").unwrap(),
    ));
    let c = loi::generate_c_prepared(&program, None, None, true).unwrap();
    let platform_start = c
        .find("loi_fn_platform(void)  // loi:6:1")
        .expect("linux platform fn");
    let platform_body = &c[platform_start..platform_start + 200];
    assert!(
        platform_body.contains("= 2"),
        "linux should select linux body: {platform_body}"
    );
    assert!(
        !platform_body.contains("= 1"),
        "linux should not select windows body: {platform_body}"
    );
    let archy_start = c.find("loi_fn_archy(void)  // loi:9:1").expect("archy fn");
    let archy_body = &c[archy_start..archy_start + 200];
    assert!(
        archy_body.contains("= 3"),
        "linux x86-64 should select combined cfg: {archy_body}"
    );
}

#[test]
fn export_name_on_main_is_rejected() {
    assert_error(
        "@export_name(\"start\")\nflow main => i32 {\n    => 0\n}\n",
        "@export_name' cannot be applied to 'main'",
    );
}

#[test]
fn cfg_on_import_is_parsed() {
    let program = parse_source(
        "@cfg(os = \"windows\")\nimport \"vendor/windows.loi\" as Windows\n\nflow main => i32 { => 0 }\n",
    );
    let import = program
        .items
        .iter()
        .find_map(|i| match i {
            loi::Item::Import(d) => Some(d),
            _ => None,
        })
        .expect("import");
    assert_eq!(import.attributes.len(), 1);
    assert_eq!(import.attributes[0].name, "cfg");
}

#[test]
fn non_cfg_attribute_on_import_is_rejected() {
    let tokens = tokenize("@inline\nimport \"x.loi\"\n", "<test>").expect("lex");
    let error = parse(tokens).expect_err("should fail");
    assert!(
        error.message.contains("cannot be applied to import"),
        "{}",
        error.message
    );
}
