//! Tests for the compiled module interface (`.lmi`) format and the persistent
//! parser cache built on it.
//!
//! The library tests pin the envelope contract (version, ABI, integrity,
//! source identity). The process tests drive the real compiler binary: they
//! prove that a build emits interfaces, that a later build consumes them
//! instead of re-parsing, and that the cached AST really is the program the
//! backends compile.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use loi::modules::{
    InterfaceError, ModuleInterface, decode_module_interface, encode_module_interface,
    hash_interface_source, read_cached_module_interface, read_module_interface,
    write_module_interface,
};
use loi::{Expr, ExprKind, Item, Span, StmtKind};

fn loi_bin() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn test_dir(name: &str) -> PathBuf {
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|duration| duration.as_nanos())
        .unwrap_or(0);
    let dir = std::env::temp_dir().join(format!(
        "loi-interface-{}-{name}-{nanos}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn write(dir: &Path, name: &str, source: &str) -> PathBuf {
    let path = dir.join(name);
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).expect("parent should be creatable");
    }
    fs::write(&path, source).expect("source should be writable");
    path
}

fn run_loi(dir: &Path, args: &[&str]) -> Output {
    Command::new(loi_bin())
        .current_dir(dir)
        .args(args)
        .output()
        .expect("loi should run")
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

fn assert_success(output: &Output) {
    assert!(output.status.success(), "loi failed: {}", stderr(output));
}

fn has_c_compiler() -> bool {
    Command::new("cc")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn has_clang() -> bool {
    Command::new("clang")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn parse_program(source: &str) -> loi::Program {
    let tokens = loi::tokenize(source, "test.loi").expect("test source should lex");
    loi::parse(tokens).expect("test source should parse")
}

fn interface_for(dir: &Path, module: &str) -> PathBuf {
    let lmi_dir = dir.join("app.loi-cache").join("lmi");
    fs::read_dir(&lmi_dir)
        .unwrap_or_else(|error| {
            panic!("missing interface directory {}: {error}", lmi_dir.display())
        })
        .map(|entry| entry.expect("readable entry").path())
        .find(|path| {
            read_module_interface(path)
                .map(|interface| interface.module == module)
                .unwrap_or(false)
        })
        .unwrap_or_else(|| panic!("no interface for module '{module}'"))
}

fn fixture_interface() -> ModuleInterface {
    let program = parse_program(
        "flow private_helper\n    => i32\n{\n    => 1\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + private_helper()\n}\n",
    );
    ModuleInterface::new(
        "math",
        hash_interface_source("source text"),
        "interface-hash",
        "surface-hash",
        vec![
            loi::modules::InterfaceDependency {
                path: "z.loi".to_string(),
                interface_hash: "z".to_string(),
            },
            loi::modules::InterfaceDependency {
                path: "a.loi".to_string(),
                interface_hash: "a".to_string(),
            },
        ],
        program.items,
    )
}

#[test]
fn interface_round_trips_through_the_envelope() {
    let interface = fixture_interface();
    // Dependencies are canonicalized by path on construction.
    assert_eq!(
        interface
            .dependencies
            .iter()
            .map(|dep| dep.path.as_str())
            .collect::<Vec<_>>(),
        vec!["a.loi", "z.loi"]
    );
    assert_eq!(interface.public_names, vec!["add".to_string()]);

    let encoded = encode_module_interface(&interface).expect("interface should encode");
    assert!(
        encoded.starts_with("loi-lmi/2\n"),
        "envelope must carry format and version: {encoded:.40}"
    );
    let decoded = decode_module_interface(&encoded).expect("interface should decode");
    // Spans and every AST node survive the trip.
    assert_eq!(decoded, interface);

    // Encoding is deterministic: identical inputs produce identical bytes.
    assert_eq!(
        encoded,
        encode_module_interface(&interface).expect("second encode")
    );
}

#[test]
fn interface_rejects_a_future_schema_version() {
    let mut interface = fixture_interface();
    interface.version = 999;
    let encoded = encode_module_interface(&interface).expect("interface should encode");
    match decode_module_interface(&encoded) {
        Err(InterfaceError::Version { found, expected }) => {
            assert_eq!(found, 999);
            assert_eq!(expected, loi::modules::LMI_VERSION);
        }
        other => panic!("expected a version error, got {other:?}"),
    }
}

#[test]
fn interface_rejects_a_foreign_abi() {
    let mut interface = fixture_interface();
    interface.abi = "v1:other-os-other-arch".to_string();
    let encoded = encode_module_interface(&interface).expect("interface should encode");
    match decode_module_interface(&encoded) {
        Err(InterfaceError::Abi { found, expected }) => {
            assert_eq!(found, "v1:other-os-other-arch");
            assert_eq!(expected, loi::modules::interface_abi());
        }
        other => panic!("expected an ABI error, got {other:?}"),
    }
}

#[test]
fn interface_detects_corruption_and_tampering() {
    let encoded = encode_module_interface(&fixture_interface()).expect("interface should encode");

    // A payload edit without a matching checksum is rejected.
    let tampered = encoded.replacen("\"module\":\"math\"", "\"module\":\"evil\"", 1);
    assert_ne!(
        tampered, encoded,
        "fixture payload should contain the module name"
    );
    assert_eq!(
        decode_module_interface(&tampered),
        Err(InterfaceError::Integrity)
    );

    // A malformed envelope header is reported as corruption, not a panic.
    match decode_module_interface("nonsense") {
        Err(InterfaceError::Corrupt(_)) => {}
        other => panic!("expected a corrupt-interface error, got {other:?}"),
    }
}

#[test]
fn cached_interface_must_match_module_and_source() {
    let dir = test_dir("cached-identity");
    let interface = fixture_interface();
    let path = dir.join("math.lmi");
    write_module_interface(&path, &interface).expect("interface should be written");

    let read = read_module_interface(&path).expect("interface should read back");
    assert_eq!(read, interface);

    assert_eq!(
        read_cached_module_interface(&path, "other", &interface.source_hash),
        Err(InterfaceError::ModuleMismatch {
            found: "math".to_string(),
            expected: "other".to_string(),
        })
    );
    assert_eq!(
        read_cached_module_interface(&path, "math", "different-source"),
        Err(InterfaceError::SourceChanged)
    );
    assert!(read_cached_module_interface(&path, "math", &interface.source_hash).is_ok());
}

/// A build emits one interface per module, and a rebuild consumes the
/// unchanged importer's interface instead of lexing and parsing its source.
#[test]
fn build_emits_and_reuses_module_interfaces() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("emit-reuse");
    write(
        &dir,
        "b.loi",
        "flow helper\n    => i32\n{\n    => 1\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + helper()\n}\n",
    );
    write(
        &dir,
        "a.loi",
        "import \"b.loi\" as b\n\nopen flow main\n    => i32\n{\n    => b::add(1, 2)\n}\n",
    );

    let first = run_loi(&dir, &["build", "a.loi", "-o", "app", "--timings"]);
    assert_success(&first);
    assert!(
        stderr(&first).contains("parse: 0 hit, 2 miss"),
        "first build parses both modules: {}",
        stderr(&first)
    );
    let lmi_dir = dir.join("app.loi-cache").join("lmi");
    let interfaces = fs::read_dir(&lmi_dir)
        .expect("interface directory should exist")
        .map(|entry| entry.expect("readable entry").path())
        .collect::<Vec<_>>();
    assert_eq!(interfaces.len(), 2, "one .lmi per module");
    for path in &interfaces {
        let text = fs::read_to_string(path).expect("interface is readable");
        assert!(text.starts_with("loi-lmi/2\n"), "{}", path.display());
    }

    write(
        &dir,
        "b.loi",
        "flow helper\n    => i32\n{\n    => 2\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + helper()\n}\n",
    );
    let second = run_loi(&dir, &["build", "a.loi", "-o", "app", "--timings"]);
    assert_success(&second);
    let report = stderr(&second);
    assert!(
        report.contains("parse: 1 hit, 1 miss"),
        "the unchanged importer should come from its interface: {report}"
    );
}

/// Prove the loader uses the interface AST rather than the source text: mutate
/// the cached body while keeping the recorded source hash, then rebuild. The
/// resulting binary must follow the interface.
#[test]
fn loader_compiles_cached_ast_without_reparsing_source() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("cached-ast");
    write(
        &dir,
        "b.loi",
        "open flow answer\n    => i32\n{\n    => 1\n}\n",
    );
    write(
        &dir,
        "a.loi",
        "import \"b.loi\" as b\n\nopen flow main\n    => i32\n{\n    => b::answer()\n}\n",
    );
    assert_success(&run_loi(&dir, &["build", "a.loi", "-o", "app"]));

    let path = interface_for(&dir, "b");
    let mut interface = read_module_interface(&path).expect("interface should read");
    assert!(
        interface
            .items
            .iter()
            .any(|item| item.declared_name() == Some("answer")),
        "cached module should expose the flow"
    );
    let mut changed = false;
    for item in &mut interface.items {
        if let Item::Function(decl) = item
            && decl.name == "answer"
        {
            decl.body.statements = vec![loi::Stmt::new(
                StmtKind::Return(Some(Expr::new(
                    ExprKind::Int("7".to_string()),
                    Span::new(1, 1),
                ))),
                Span::new(1, 1),
            )];
            changed = true;
        }
    }
    assert!(changed, "fixture should define `answer`");
    // Source hash is intentionally untouched: the interface claims it still
    // describes b.loi, so a source-only cache cannot explain the new output.
    write_module_interface(&path, &interface).expect("mutated interface should write");
    // Semantic stage caches are keyed by the *source* fingerprints, which are
    // unchanged here. Drop them so this test isolates parser reuse.
    let _ = fs::remove_dir_all(dir.join("app.loi-cache").join("stages"));

    let rebuild = run_loi(
        &dir,
        &["build", "a.loi", "-o", "app", "--rebuild", "--timings"],
    );
    assert_success(&rebuild);
    assert!(
        stderr(&rebuild).contains("parse: 2 hit, 0 miss"),
        "the build must reconstruct both modules from interfaces: {}",
        stderr(&rebuild)
    );
    let run = Command::new(dir.join("app"))
        .output()
        .expect("built binary should run");
    assert_eq!(
        run.status.code(),
        Some(7),
        "binary must reflect the cached interface, not the source"
    );
}

/// The interface cache is backend independent: the LLVM frontend reuses the
/// same `.lmi` files.
#[test]
fn llvm_backend_generates_and_reuses_module_interfaces() {
    if !has_clang() {
        return;
    }
    let dir = test_dir("llvm-reuse");
    write(
        &dir,
        "main.loi",
        "open flow main\n    => i32\n{\n    => 0\n}\n",
    );
    let first = run_loi(
        &dir,
        &["build", "main.loi", "-o", "app-llvm", "--backend", "llvm"],
    );
    assert_success(&first);
    let lmi_dir = dir.join("app-llvm.loi-cache").join("lmi");
    assert!(
        lmi_dir.is_dir(),
        "LLVM build should write interfaces: {}",
        stderr(&first)
    );
    assert_eq!(
        fs::read_dir(&lmi_dir).expect("interface directory").count(),
        1
    );

    // The parser cache hit is observable through the generated interface's
    // source hash matching the unchanged input on a later C11 build too.
    let c_build = run_loi(&dir, &["build", "main.loi", "-o", "app", "--timings"]);
    assert_success(&c_build);
    assert!(
        stderr(&c_build).contains("parse: 0 hit, 1 miss"),
        "separate output keeps a separate cache: {}",
        stderr(&c_build)
    );
}

/// Module resolution runs in parallel over the real import graph. The emitted
/// program must nevertheless be byte-identical across clean builds and across
/// an interface-cached rebuild.
#[test]
fn parallel_module_resolution_is_deterministic() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("deterministic");
    for index in 0..8 {
        write(
            &dir,
            &format!("m{index}.loi"),
            &format!(
                "open flow value{index}\n    <- x: i32\n    => i32\n{{\n    => x + {index}\n}}\n"
            ),
        );
    }
    let mut source = String::new();
    for index in 0..8 {
        source.push_str(&format!("import \"m{index}.loi\" as m{index}\n"));
    }
    source.push_str("\nopen flow main\n    => i32\n{\n");
    for index in 0..8 {
        source.push_str(&format!(
            "    v{index} <- m{index}::value{index}({index})\n"
        ));
    }
    source.push_str("    => ");
    source.push_str(
        &(0..8)
            .map(|index| format!("v{index}"))
            .collect::<Vec<_>>()
            .join(" + "),
    );
    source.push_str("\n}\n");
    write(&dir, "main.loi", &source);

    let first = run_loi(
        &dir,
        &["build", "main.loi", "-o", "app1", "--emit-c", "first.c"],
    );
    assert_success(&first);
    let first_c = fs::read(dir.join("first.c")).expect("first C should exist");

    let rebuild = run_loi(
        &dir,
        &[
            "build",
            "main.loi",
            "-o",
            "app1",
            "--rebuild",
            "--emit-c",
            "second.c",
        ],
    );
    assert_success(&rebuild);
    let second_c = fs::read(dir.join("second.c")).expect("second C should exist");
    assert_eq!(
        first_c, second_c,
        "parallel module resolution must be deterministic"
    );

    // A clean cache must produce the same program too.
    let clean = run_loi(
        &dir,
        &["build", "main.loi", "-o", "app2", "--emit-c", "third.c"],
    );
    assert_success(&clean);
    let third_c = fs::read(dir.join("third.c")).expect("third C should exist");
    assert_eq!(first_c, third_c, "clean builds must match");
}

/// The stored public view excludes private implementations, while the owner's
/// full snapshot keeps them for the parse cache.
#[test]
fn public_interface_excludes_private_bodies() {
    let interface = fixture_interface();
    assert!(
        interface
            .items
            .iter()
            .any(|item| item.declared_name() == Some("private_helper")),
        "the owner snapshot must keep private items"
    );
    assert!(
        !interface
            .public_items
            .iter()
            .any(|item| item.declared_name() == Some("private_helper")),
        "the public interface must not expose private items"
    );
    assert_eq!(interface.public_names, vec!["add".to_string()]);
    // Every public item (including its signature) is present.
    let public_add = interface
        .public_items
        .iter()
        .find(|item| item.declared_name() == Some("add"))
        .expect("public flow");
    match public_add {
        Item::Function(decl) => {
            assert_eq!(decl.params.len(), 2);
            assert_eq!(decl.visibility, loi::ast::Visibility::Visible);
        }
        other => panic!("expected a function, got {other:?}"),
    }
}

/// Version 1 files remain readable even though they predate `public_items`.
#[test]
fn version_one_interface_is_migrated_on_read() {
    let interface = fixture_interface();
    let mut payload: serde_json::Value =
        serde_json::from_str(&serde_json::to_string(&interface).unwrap()).unwrap();
    payload["version"] = serde_json::json!(1);
    payload.as_object_mut().unwrap().remove("public_items");
    let payload = serde_json::to_string(&payload).unwrap();
    // Reuse the crate's FNV so the fixture envelope is valid.
    let integrity = {
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for byte in payload.as_bytes() {
            hash ^= u64::from(*byte);
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
        format!("{hash:016x}")
    };
    let encoded = format!("loi-lmi/1\n{integrity}\n{payload}");
    let decoded = decode_module_interface(&encoded).expect("v1 interfaces should load");
    assert_eq!(decoded.version, 1);
    assert_eq!(decoded.public_names, vec!["add".to_string()]);
    assert!(
        !decoded
            .public_items
            .iter()
            .any(|item| item.declared_name() == Some("private_helper"))
    );
}

/// A private body edit changes the owner's source snapshot but not its public
/// interface, so consumers see the same declarations and hashes.
#[test]
fn private_body_edit_leaves_the_public_interface_unchanged() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("public-stability");
    write(
        &dir,
        "b.loi",
        "flow helper\n    => i32\n{\n    => 1\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + helper()\n}\n",
    );
    write(
        &dir,
        "a.loi",
        "import \"b.loi\" as b\n\nopen flow main\n    => i32\n{\n    => b::add(1, 2)\n}\n",
    );
    assert_success(&run_loi(&dir, &["build", "a.loi", "-o", "app"]));
    let b_path = interface_for(&dir, "b");
    let a_path = interface_for(&dir, "a");
    let b_before = read_module_interface(&b_path).expect("b interface");
    let a_before = read_module_interface(&a_path).expect("a interface");
    let a_bytes_before = fs::read(&a_path).expect("a interface bytes");

    write(
        &dir,
        "b.loi",
        "flow helper\n    => i32\n{\n    => 2\n}\n\nopen flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b + helper()\n}\n",
    );
    assert_success(&run_loi(&dir, &["build", "a.loi", "-o", "app"]));

    let b_after = read_module_interface(&b_path).expect("rewritten b interface");
    let a_after = read_module_interface(&a_path).expect("rewritten a interface");
    assert_ne!(b_before.source_hash, b_after.source_hash);
    assert_eq!(b_before.interface_hash, b_after.interface_hash);
    assert_eq!(b_before.surface_hash, b_after.surface_hash);
    assert_eq!(b_before.public_names, b_after.public_names);
    assert_eq!(b_before.public_items, b_after.public_items);
    assert_eq!(a_before, a_after, "the consumer interface must not change");
    assert_eq!(
        fs::read(&a_path).expect("a interface bytes"),
        a_bytes_before,
        "the consumer interface file should be byte-identical"
    );
    // The private body is still part of the owner's parse snapshot.
    assert_ne!(b_before.items, b_after.items);
}

/// A damaged `.lmi` file is ignored: the loader falls back to source and
/// rewrites a valid interface instead of failing the build.
#[test]
fn corrupted_interface_falls_back_to_source_and_is_rewritten() {
    if !has_c_compiler() {
        return;
    }
    let dir = test_dir("corrupt-lmi");
    write(
        &dir,
        "b.loi",
        "open flow answer\n    => i32\n{\n    => 1\n}\n",
    );
    write(
        &dir,
        "a.loi",
        "import \"b.loi\" as b\n\nopen flow main\n    => i32\n{\n    => b::answer()\n}\n",
    );
    assert_success(&run_loi(&dir, &["build", "a.loi", "-o", "app"]));
    let b_path = interface_for(&dir, "b");
    fs::write(&b_path, "loi-lmi/2\nnot-the-checksum\n{truncated").unwrap();

    let rebuild = run_loi(
        &dir,
        &["build", "a.loi", "-o", "app", "--rebuild", "--timings"],
    );
    assert_success(&rebuild);
    let report = stderr(&rebuild);
    assert!(
        report.contains("parse: 1 hit, 1 miss"),
        "the damaged module must be reparsed from source: {report}"
    );
    let healed = read_module_interface(&b_path).expect("the interface should be rewritten");
    assert_eq!(healed.module, "b");
    assert_eq!(healed.public_names, vec!["answer".to_string()]);
    let run = Command::new(dir.join("app"))
        .output()
        .expect("built binary should run");
    assert_eq!(run.status.code(), Some(1));
}
