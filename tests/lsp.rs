use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus, Output, Stdio};
use std::sync::mpsc;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
}

fn test_dir(name: &str) -> PathBuf {
    let root = std::env::temp_dir().join("opencode");
    fs::create_dir_all(&root).expect("temp root should be creatable");
    let dir = root.join(format!("loi-lsp-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn has_c_compiler() -> bool {
    Command::new("cc")
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn check(path: &Path) -> Output {
    Command::new(loi())
        .arg("check")
        .arg(path)
        .output()
        .expect("loi should run")
}

fn build_with_shim(dir: &Path, program: &Path) -> PathBuf {
    let checked = check(program);
    assert!(
        checked.status.success(),
        "check failed: {}",
        String::from_utf8_lossy(&checked.stderr)
    );
    let executable = dir.join("program");
    let built = Command::new(loi())
        .arg("build")
        .arg(program)
        .arg("-o")
        .arg(&executable)
        .arg("--c-source")
        .arg(repo_root().join("stdlib").join("stdio_shim.c"))
        .arg("--c-source")
        .arg(repo_root().join("stdlib").join("process_shim.c"))
        .arg("--c-source")
        .arg(repo_root().join("stdlib").join("os_shim.c"))
        .arg("--c-source")
        .arg(repo_root().join("stdlib").join("lsp_shim.c"))
        .output()
        .expect("loi build should run");
    assert!(
        built.status.success(),
        "build failed: {}",
        String::from_utf8_lossy(&built.stderr)
    );
    executable
}

fn frame(body: &str) -> Vec<u8> {
    format!("Content-Length: {}\r\n\r\n{}", body.len(), body).into_bytes()
}

struct RunResult {
    status: Option<ExitStatus>,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn run_with_input(executable: &Path, input: &[u8], compiler: &str) -> RunResult {
    let child = Command::new(executable)
        .env("LOI_COMPILER", compiler)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("built program should run");
    let child = Arc::new(Mutex::new(child));

    {
        let mut guard = child.lock().expect("child lock should work");
        let stdin = guard.stdin.as_mut().expect("stdin pipe should exist");
        stdin.write_all(input).expect("input should be written");
        stdin.flush().expect("input should be flushed");
    }
    child.lock().expect("child lock should work").stdin.take();

    let reader_child = Arc::clone(&child);
    let (sender, receiver) = mpsc::channel();
    thread::spawn(move || {
        let (mut stdout, mut stderr) = {
            let mut guard = reader_child.lock().expect("child lock should work");
            (
                guard.stdout.take().expect("stdout pipe should exist"),
                guard.stderr.take().expect("stderr pipe should exist"),
            )
        };
        let mut out = Vec::new();
        let mut err = Vec::new();
        let _ = stdout.read_to_end(&mut out);
        let _ = stderr.read_to_end(&mut err);
        let status = reader_child
            .lock()
            .expect("child lock should work")
            .wait()
            .ok();
        let _ = sender.send(RunResult {
            status,
            stdout: out,
            stderr: err,
        });
    });

    let result = receiver.recv_timeout(Duration::from_secs(10));
    if result.is_err() {
        let _ = child.lock().expect("child lock should work").kill();
    }
    result.expect("server should exit when stdin reaches EOF")
}

fn assert_server(dir: &Path, input: &[u8], expected: &[u8]) {
    let executable = build_with_shim(dir, &repo_root().join("examples").join("lsp_server.loi"));
    let run = run_with_input(&executable, input, loi());
    assert_eq!(run.status.and_then(|status| status.code()), Some(0));
    assert!(
        run.stderr.is_empty(),
        "server wrote stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    assert_eq!(
        run.stdout,
        expected,
        "stdout mismatch: {}",
        String::from_utf8_lossy(&run.stdout)
    );
}

/// Ask the real compiler for JSON diagnostics about a broken Loi program. The
/// server repeats this check itself; the harness keeps the result as an oracle.
fn compiler_diagnostics(dir: &Path, source: &str) -> (PathBuf, String) {
    let source_path = dir.join("broken.loi");
    fs::write(&source_path, source).expect("source should be writable");
    let output = Command::new(loi())
        .arg("check")
        .arg(&source_path)
        .arg("--error-format")
        .arg("json")
        .arg("--color")
        .arg("never")
        .output()
        .expect("loi check should run");
    (source_path, String::from_utf8(output.stderr).unwrap())
}

fn json_string(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('\n', "\\n")
        .replace('\r', "\\r")
}

/// File URIs use forward slashes even on Windows, as VS Code and the LSP
/// specification expect.
fn document_uri(path: &Path) -> String {
    format!("file://{}", path.to_string_lossy().replace('\\', "/"))
}

/// The canonical form sent by VS Code: an absolute path and percent-escaped
/// reserved characters, for example `file:///C:/My%20Project/main.loi`.
fn canonical_document_uri(path: &Path) -> String {
    let slashes = path.to_string_lossy().replace('\\', "/");
    let absolute = if slashes.starts_with('/') {
        slashes
    } else {
        format!("/{slashes}")
    };
    let escaped = absolute.replace('%', "%25").replace(' ', "%20");
    format!("file://{escaped}")
}

fn capabilities() -> &'static str {
    r#"{"textDocumentSync":{"openClose":true,"change":1,"save":{"includeText":true}},"completionProvider":{"resolveProvider":false,"triggerCharacters":[".",":"]},"hoverProvider":true,"definitionProvider":true,"referencesProvider":true,"renameProvider":{"prepareProvider":true},"documentSymbolProvider":true,"foldingRangeProvider":true,"inlayHintProvider":true,"semanticTokensProvider":{"legend":{"tokenTypes":["keyword","number","string","function","type","variable","comment"],"tokenModifiers":[]},"full":true},"codeActionProvider":true,"documentFormattingProvider":true,"codeLensProvider":{"resolveProvider":false},"callHierarchyProvider":true,"signatureHelpProvider":{"triggerCharacters":["(",","]}}"#
}

fn initialize(id: u64) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"result":{{"capabilities":{}}}}}"#,
        capabilities()
    )
}

fn did_open(uri: &str, text: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didOpen","params":{{"textDocument":{{"uri":"{}","languageId":"loi","version":1,"text":"{}"}}}}}}"#,
        json_string(uri),
        json_string(text)
    )
}

fn did_change(uri: &str, text: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didChange","params":{{"textDocument":{{"uri":"{}","version":2}},"contentChanges":[{{"text":"{}"}}]}}}}"#,
        json_string(uri),
        json_string(text)
    )
}

fn did_save(uri: &str, text: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didSave","params":{{"textDocument":{{"uri":"{}"}},"text":"{}"}}}}"#,
        json_string(uri),
        json_string(text)
    )
}

fn formatting(uri: &str, id: u64) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/formatting","params":{{"textDocument":{{"uri":"{}"}},"options":{{"tabSize":4,"insertSpaces":true}}}}}}"#,
        json_string(uri)
    )
}

fn published(uri: &str, diagnostics: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/publishDiagnostics","params":{{"uri":"{}","diagnostics":[{diagnostics}]}}}}"#,
        json_string(uri)
    )
}

fn completion(uri: &str, line: u64, character: u64) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":2,"method":"textDocument/completion","params":{{"textDocument":{{"uri":"{}"}},"position":{{"line":{line},"character":{character}}}}}}}"#,
        json_string(uri)
    )
}

fn info_request(uri: &str, id: u64, method: &str, line: u64, character: u64) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/{method}","params":{{"textDocument":{{"uri":"{}"}},"position":{{"line":{line},"character":{character}}}}}}}"#,
        json_string(uri)
    )
}

fn doc_request(uri: &str, id: u64, method: &str) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"textDocument/{method}","params":{{"textDocument":{{"uri":"{}"}}}}}}"#,
        json_string(uri)
    )
}

/// Call hierarchy methods are not all under `textDocument/`: prepare is, but
/// the incoming/outgoing calls methods are top-level in the LSP specification.
fn method_request(uri: &str, id: u64, method: &str, line: u64, character: u64) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{{"textDocument":{{"uri":"{}"}},"position":{{"line":{line},"character":{character}}}}}}}"#,
        json_string(uri)
    )
}

/// Incoming/outgoing calls pass the item returned by prepare, not a position.
fn item_request(uri: &str, id: u64, method: &str, line: u64, character: u64) -> String {
    format!(
        r#"{{"jsonrpc":"2.0","id":{id},"method":"{method}","params":{{"item":{{"uri":"{}","name":"add","kind":12,"range":{{"start":{{"line":{line},"character":{character}}},"end":{{"line":{line},"character":{character}}}}},"selectionRange":{{"start":{{"line":{line},"character":{character}}},"end":{{"line":{line},"character":{character}}}}}}}}}}}"#,
        json_string(uri)
    )
}

#[test]
fn lsp_server_answers_code_lens_and_call_hierarchy() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_answers_code_lens_and_call_hierarchy: cc not found");
        return;
    }
    let dir = test_dir("hierarchy");
    let source = "open flow helper\n    => i32\n{\n    => 1\n}\n\nopen flow add\n    <- left: i32\n    => i32\n{\n    => helper() + left\n}\n\nopen flow main => i32 {\n    => add(helper(), 2)\n}\n";
    let source_path = dir.join("calls.loi");
    fs::write(&source_path, source).expect("source should be writable");
    let uri = document_uri(&source_path);

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&doc_request(&uri, 2, "codeLens")));
    input.extend(frame(&method_request(
        &uri,
        3,
        "textDocument/prepareCallHierarchy",
        14,
        7,
    )));
    input.extend(frame(&item_request(
        &uri,
        4,
        "callHierarchy/incomingCalls",
        14,
        7,
    )));
    input.extend(frame(&item_request(
        &uri,
        5,
        "callHierarchy/outgoingCalls",
        6,
        10,
    )));

    let executable = build_with_shim(&dir, &repo_root().join("examples").join("lsp_server.loi"));
    let run = run_with_input(&executable, &input, loi());
    assert_eq!(run.status.and_then(|status| status.code()), Some(0));
    assert!(
        run.stderr.is_empty(),
        "server wrote stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let out = String::from_utf8_lossy(&run.stdout);
    assert!(out.contains("\"codeLensProvider\""), "{out}");
    assert!(out.contains("\"callHierarchyProvider\":true"), "{out}");
    assert!(out.contains("loi.showReferences"), "{out}");
    assert!(out.contains("\"title\":\"2 references\""), "{out}");
    assert!(out.contains("\"name\":\"main\""), "{out}");
    assert!(out.contains("\"name\":\"helper\""), "{out}");
}

#[test]
fn lsp_server_publishes_real_compiler_diagnostics() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_publishes_real_compiler_diagnostics: cc not found");
        return;
    }
    let dir = test_dir("publish-real");
    let (_, json) = compiler_diagnostics(&dir, "flow main => i32 {\n    => missing\n}\n");
    assert!(
        json.contains(r#""severity":"error""#),
        "compiler should report an error: {json}"
    );
    let uri = document_uri(&dir.join("broken.loi"));

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(
        &uri,
        "flow main => i32 {\n    => missing\n}\n",
    )));

    // Compiler spans are 1-based; LSP line and character are 0-based.
    let diagnostic = r#"{"range":{"start":{"line":1,"character":7},"end":{"line":1,"character":14}},"severity":1,"message":"unknown variable 'missing'"}"#;
    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, diagnostic)));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_resolves_toolchain_imports_in_a_standalone_project() {
    if !has_c_compiler() {
        eprintln!(
            "skipping lsp_server_resolves_toolchain_imports_in_a_standalone_project: cc not found"
        );
        return;
    }
    let dir = test_dir("toolchain-import");
    let source = "import build as loi_build\n\nopen flow main\n    => i32\n{\n    => 0\n}\n";
    let uri = document_uri(&dir.join("build.loi"));

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(&uri, source)));

    // `loi check` is spawned without --stdlib-dir; the compiler's fallback
    // toolchain root must resolve `build` just like a project-local stdlib/.
    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, "")));

    assert_server(&dir, &input, &expected);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lsp_server_publishes_warnings_with_severity_two() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_publishes_warnings_with_severity_two: cc not found");
        return;
    }
    let dir = test_dir("publish-warning");
    let source = "flow main => i32 {\n    mut unused: i32 <- 1\n    => 0\n}\n";
    let (_, json) = compiler_diagnostics(&dir, source);
    assert!(
        json.contains(r#""severity":"warning""#),
        "compiler should report a warning: {json}"
    );
    assert!(
        json.contains(r#""message":"unused variable 'unused'""#),
        "compiler should name the unused binding: {json}"
    );
    let uri = document_uri(&dir.join("broken.loi"));

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(&uri, source)));

    // `unused variable 'unused'` points at the three-character `mut` keyword.
    let diagnostic = r#"{"range":{"start":{"line":1,"character":4},"end":{"line":1,"character":7}},"severity":2,"message":"unused variable 'unused'"}"#;
    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, diagnostic)));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_includes_compiler_suggestions_in_diagnostic_messages() {
    if !has_c_compiler() {
        eprintln!(
            "skipping lsp_server_includes_compiler_suggestions_in_diagnostic_messages: cc not found"
        );
        return;
    }
    let dir = test_dir("diagnostic-suggestion");
    let source = "flow main => i32 {\n    mut missing: i32 <- 1\n    => missng\n}\n";
    let (_, json) = compiler_diagnostics(&dir, source);
    assert!(
        json.contains(r#""help":"did you mean 'missing'?""#),
        "compiler should suggest a close name: {json}"
    );
    let uri = document_uri(&dir.join("broken.loi"));

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(&uri, source)));

    let diagnostic = r#"{"range":{"start":{"line":2,"character":7},"end":{"line":2,"character":13}},"severity":1,"message":"unknown variable 'missng': did you mean 'missing'?"}"#;
    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, diagnostic)));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_answers_completion_from_the_edited_buffer() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_answers_completion_from_the_edited_buffer: cc not found");
        return;
    }
    let dir = test_dir("completion");
    let source_path = dir.join("document.loi");
    // The on-disk file deliberately has a different binding. Completion must
    // use the `didOpen` text cached by the server, not this stale content.
    fs::write(
        &source_path,
        "flow main => i32 {\n    mut beta: i32 <- 1\n    => beta\n}\n",
    )
    .expect("source should be writable");
    let uri = document_uri(&source_path);
    let source = "flow main => i32 {\n    mut alpha: i32 <- 1\n    => alpha\n}\n";

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(&uri, source)));
    input.extend(frame(&completion(&uri, 1, 13)));

    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, "")));
    expected.extend(frame(
        r#"{"jsonrpc":"2.0","id":2,"result":{"isIncomplete":false,"items":[{"label":"alpha","kind":5,"detail":"alpha: i32","documentation":"","insertText":"alpha","source":"","signature":""}]}}"#,
    ));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_answers_member_completion() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_answers_member_completion: cc not found");
        return;
    }
    let dir = test_dir("member completion");
    let source_path = dir.join("document.loi");
    let source = "shape Point {\n    x: i32\n    y: i32\n}\n\nflow main => i32 {\n    mut p: Point <- Point { x: 1, y: 2 }\n    => p.x\n}\n";
    fs::write(&source_path, source).expect("source should be writable");
    let uri = document_uri(&source_path);

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(&uri, source)));
    input.extend(frame(&completion(&uri, 7, 9)));

    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, "")));
    expected.extend(frame(
        r#"{"jsonrpc":"2.0","id":2,"result":{"isIncomplete":false,"items":[{"label":"x","kind":5,"detail":"x: i32","documentation":"","insertText":"x","source":"","signature":""},{"label":"y","kind":5,"detail":"y: i32","documentation":"","insertText":"y","source":"","signature":""}]}}"#,
    ));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_answers_argument_completion_with_parameter_types() {
    if !has_c_compiler() {
        eprintln!(
            "skipping lsp_server_answers_argument_completion_with_parameter_types: cc not found"
        );
        return;
    }
    let dir = test_dir("argument completion");
    let source_path = dir.join("document.loi");
    let source = "flow clamp\n    <- v: f64\n    <- lo: f64\n    <- hi: f64\n    => f64\n{\n    => v\n}\n\nflow main => i32 {\n    clamp(1.0, 0, 0)\n    => 0\n}\n";
    fs::write(&source_path, source).expect("source should be writable");
    let uri = document_uri(&source_path);

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(&uri, source)));
    // Second argument of `clamp`: only `lo` and `hi` are still expected.
    input.extend(frame(&completion(&uri, 10, 15)));

    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, "")));
    expected.extend(frame(
        r#"{"jsonrpc":"2.0","id":2,"result":{"isIncomplete":false,"items":[{"label":"lo","kind":5,"detail":"<- lo: f64","documentation":"","insertText":"lo","source":"","signature":""},{"label":"hi","kind":5,"detail":"<- hi: f64","documentation":"","insertText":"hi","source":"","signature":""}]}}"#,
    ));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_accepts_canonical_percent_encoded_file_uris() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_accepts_canonical_percent_encoded_file_uris: cc not found");
        return;
    }
    let dir = test_dir("uri encoded");
    let source_path = dir.join("document.loi");
    let disk_source = "flow main => i32 {\n    mut beta: i32 <- 1\n    => beta\n}\n";
    fs::write(&source_path, disk_source).expect("source should be writable");
    let uri = canonical_document_uri(&source_path);
    assert!(uri.contains("%20"), "test path should be escaped: {uri}");
    let buffer_source = "flow main => i32 {\n    mut alpha: i32 <- 1\n    => alpha\n}\n";

    let mut input = frame(&did_open(&uri, buffer_source));
    input.extend(frame(&completion(&uri, 1, 13)));

    let mut expected = frame(&published(&uri, ""));
    expected.extend(frame(
        r#"{"jsonrpc":"2.0","id":2,"result":{"isIncomplete":false,"items":[{"label":"alpha","kind":5,"detail":"alpha: i32","documentation":"","insertText":"alpha","source":"","signature":""}]}}"#,
    ));

    assert_server(&dir, &input, &expected);
    assert_eq!(
        fs::read_to_string(&source_path).expect("original source should still be readable"),
        disk_source,
        "a decoded URI must not make the server write over the client's file"
    );
}

#[test]
fn lsp_server_answers_hover_definition_and_signature_help() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_answers_hover_definition_and_signature_help: cc not found");
        return;
    }
    let dir = test_dir("info");
    let source_path = dir.join("document.loi");
    let source = "/// Add two numbers.\nopen flow add\n    <- left: i32\n    <- right: i32\n    => i32\n{\n    mut result: i32 <- left + right\n    => result\n}\n\nflow main => i32 {\n    => add(1, 2)\n}\n";
    fs::write(&source_path, source).expect("source should be writable");
    let uri = document_uri(&source_path);

    let mut input = frame(&did_open(&uri, source));
    input.extend(frame(&info_request(&uri, 2, "hover", 11, 8)));
    input.extend(frame(&info_request(&uri, 3, "definition", 11, 8)));
    input.extend(frame(&info_request(&uri, 4, "signatureHelp", 11, 14)));

    let label = "open flow add <- left: i32 <- right: i32 => i32";
    let hover_value = format!("**flow** `add`\n\n```loi\n{label}\n```\n\nAdd two numbers.");
    let mut expected = frame(&published(&uri, ""));
    expected.extend(frame(
        &format!(
            r#"{{"jsonrpc":"2.0","id":2,"result":{{"contents":{{"kind":"markdown","value":"{}"}},"range":{{"start":{{"line":11,"character":7}},"end":{{"line":11,"character":10}}}}}}}}"#,
            json_string(&hover_value)
        ),
    ));
    expected.extend(frame(
        &format!(
            r#"{{"jsonrpc":"2.0","id":3,"result":{{"uri":"{}","range":{{"start":{{"line":1,"character":10}},"end":{{"line":1,"character":13}}}}}}}}"#,
            json_string(&uri)
        ),
    ));
    expected.extend(frame(
        &format!(
            r#"{{"jsonrpc":"2.0","id":4,"result":{{"signatures":[{{"label":"{}","documentation":"Add two numbers.","parameters":[{{"label":"left"}},{{"label":"right"}}]}}],"activeSignature":0,"activeParameter":1}}}}"#,
            json_string(label)
        ),
    ));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_discards_the_completion_cache_on_did_close() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_discards_the_completion_cache_on_did_close: cc not found");
        return;
    }
    let dir = test_dir("completion-close");
    let source_path = dir.join("document.loi");
    let disk_source = "flow main => i32 {\n    mut beta: i32 <- 1\n    => beta\n}\n";
    fs::write(&source_path, disk_source).expect("source should be writable");
    let uri = document_uri(&source_path);
    let buffer_source = "flow main => i32 {\n    mut alpha: i32 <- 1\n    => alpha\n}\n";

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(&uri, buffer_source)));
    input.extend(frame(&format!(
        r#"{{"jsonrpc":"2.0","method":"textDocument/didClose","params":{{"textDocument":{{"uri":"{}"}}}}}}"#,
        json_string(&uri)
    )));
    input.extend(frame(&completion(&uri, 1, 12)));

    let mut expected = frame(&initialize(1));
    expected.extend(frame(&published(&uri, "")));
    expected.extend(frame(
        r#"{"jsonrpc":"2.0","id":2,"result":{"isIncomplete":false,"items":[{"label":"beta","kind":5,"detail":"beta: i32","documentation":"","insertText":"beta","source":"","signature":""}]}}"#,
    ));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_clears_diagnostics_for_a_clean_document() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_clears_diagnostics_for_a_clean_document: cc not found");
        return;
    }
    let dir = test_dir("publish-empty");
    let (_, json) = compiler_diagnostics(&dir, "flow main => i32 {\n    => 0\n}\n");
    assert_eq!(
        json.trim(),
        "[]",
        "clean source should produce an empty JSON array: {json}"
    );
    let uri = document_uri(&dir.join("broken.loi"));

    let input = frame(&did_open(&uri, "flow main => i32 {\n    => 0\n}\n"));
    let expected = frame(&published(&uri, ""));
    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_server_uses_did_change_text_instead_of_the_on_disk_file() {
    if !has_c_compiler() {
        eprintln!(
            "skipping lsp_server_uses_did_change_text_instead_of_the_on_disk_file: cc not found"
        );
        return;
    }
    let dir = test_dir("did-change");
    let source_path = dir.join("document.loi");
    fs::write(&source_path, "flow main => i32 {\n    => 0\n}\n")
        .expect("source should be writable");
    let uri = document_uri(&source_path);
    let broken = "flow main => i32 {\n    => missing\n}\n";

    let mut input = frame(&did_open(&uri, "flow main => i32 {\n    => 0\n}\n"));
    input.extend(frame(&did_change(&uri, broken)));

    let diagnostic = r#"{"range":{"start":{"line":1,"character":7},"end":{"line":1,"character":14}},"severity":1,"message":"unknown variable 'missing'"}"#;
    let mut expected = frame(&published(&uri, ""));
    expected.extend(frame(&published(&uri, diagnostic)));

    assert_server(&dir, &input, &expected);
    assert_eq!(
        fs::read_to_string(&source_path).expect("original source should still be readable"),
        "flow main => i32 {\n    => 0\n}\n",
        "didChange must not overwrite the client's file"
    );
    assert_no_shadows(&dir);
}

fn assert_no_shadows(dir: &Path) {
    let shadows: Vec<_> = fs::read_dir(dir)
        .expect("test directory should be readable")
        .filter_map(|entry| entry.ok())
        .filter(|entry| entry.file_name().to_string_lossy().starts_with(".loi-lsp-"))
        .collect();
    assert!(
        shadows.is_empty(),
        "shadow files should be removed after each check: {shadows:?}"
    );
}

#[test]
fn lsp_server_never_writes_the_client_file() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_never_writes_the_client_file: cc not found");
        return;
    }
    let dir = test_dir("shadow-file");
    let source_path = dir.join("document.loi");
    let original = "flow main => i32 {\n    => 0\n}\n";
    fs::write(&source_path, original).expect("source should be writable");
    let uri = document_uri(&source_path);
    let broken = "flow main => i32 {\n    => missing\n}\n";

    let input = frame(&did_open(&uri, broken));
    let diagnostic = r#"{"range":{"start":{"line":1,"character":7},"end":{"line":1,"character":14}},"severity":1,"message":"unknown variable 'missing'"}"#;
    let expected = frame(&published(&uri, diagnostic));

    assert_server(&dir, &input, &expected);
    assert_eq!(
        fs::read_to_string(&source_path).expect("original source should still be readable"),
        original,
        "didOpen must not overwrite the client's file"
    );
    assert_no_shadows(&dir);
}

#[test]
fn lsp_server_accepts_notifications_without_an_id() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_accepts_notifications_without_an_id: cc not found");
        return;
    }
    let dir = test_dir("notification-no-id");
    let mut input = frame(r#"{"jsonrpc":"2.0","method":"initialized","params":{}}"#);
    input.extend(frame(r#"{"jsonrpc":"2.0","id":7,"method":"shutdown"}"#));
    let expected = frame(r#"{"jsonrpc":"2.0","id":7,"result":null}"#);
    assert_server(&dir, &input, &expected);
}

#[test]
fn loi_lsp_is_a_separate_stdio_executable() {
    if !has_c_compiler() {
        eprintln!("skipping loi_lsp_is_a_separate_stdio_executable: cc not found");
        return;
    }
    let dir = test_dir("separate-binary");
    let cache = dir.join("cache");
    fs::create_dir_all(&cache).expect("cache directory should be creatable");

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#));
    input.extend(frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));

    let mut child = Command::new(env!("CARGO_BIN_EXE_loi-lsp"))
        .env("LOI_COMPILER", loi())
        .env("LOI_LSP_CACHE_DIR", &cache)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("loi-lsp launcher should start");
    child
        .stdin
        .take()
        .expect("stdin pipe should exist")
        .write_all(&input)
        .expect("LSP frames should be written");
    let output = child.wait_with_output().expect("loi-lsp should exit");

    assert!(
        output.status.success(),
        "loi-lsp failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut expected = frame(&initialize(1));
    expected.extend(frame(r#"{"jsonrpc":"2.0","id":2,"result":null}"#));
    assert_eq!(output.stdout, expected);
    assert!(
        output.stderr.is_empty(),
        "launcher wrote stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn loi_lsp_subcommand_probes_and_serves_stdio() {
    let probe = Command::new(loi())
        .args(["lsp", "--probe"])
        .output()
        .expect("loi lsp --probe should run");
    assert!(probe.status.success());
    assert_eq!(String::from_utf8_lossy(&probe.stdout), "loi lsp 3.17\n");

    if !has_c_compiler() {
        eprintln!("skipping loi_lsp_subcommand server part: cc not found");
        return;
    }
    let dir = test_dir("compiler-lsp");
    let cache = dir.join("cache");
    fs::create_dir_all(&cache).expect("cache directory should be creatable");

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(r#"{"jsonrpc":"2.0","id":2,"method":"shutdown"}"#));
    input.extend(frame(r#"{"jsonrpc":"2.0","method":"exit"}"#));

    let mut child = Command::new(loi())
        .arg("lsp")
        .env("LOI_COMPILER", loi())
        .env("LOI_LSP_CACHE_DIR", &cache)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("loi lsp should start");
    child
        .stdin
        .take()
        .expect("stdin pipe should exist")
        .write_all(&input)
        .expect("LSP frames should be written");
    let output = child.wait_with_output().expect("loi lsp should exit");

    assert!(
        output.status.success(),
        "loi lsp failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let mut expected = frame(&initialize(1));
    expected.extend(frame(r#"{"jsonrpc":"2.0","id":2,"result":null}"#));
    assert_eq!(output.stdout, expected);
    assert!(
        output.stderr.is_empty(),
        "loi lsp wrote stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn lsp_server_formats_valid_documents_and_never_erases_invalid_ones() {
    if !has_c_compiler() {
        eprintln!(
            "skipping lsp_server_formats_valid_documents_and_never_erases_invalid_ones: cc not found"
        );
        return;
    }
    let dir = test_dir("formatting");
    let valid_path = dir.join("valid.loi");
    let valid_disk = "flow main => i32 {\n    => 0\n}\n";
    fs::write(&valid_path, valid_disk).expect("source should be writable");
    let valid_uri = document_uri(&valid_path);

    let invalid_path = dir.join("invalid.loi");
    let invalid_disk = "flow main => i32 {\n    => 0\n}\n";
    fs::write(&invalid_path, invalid_disk).expect("source should be writable");
    let invalid_uri = document_uri(&invalid_path);

    let mut input = frame(r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{}}"#);
    input.extend(frame(&did_open(
        &valid_uri,
        "flow main => i32 {    \n  => 0\n}\n",
    )));
    input.extend(frame(&formatting(&valid_uri, 2)));
    // The final `}` is missing: `loi fmt` exits non-zero and prints nothing.
    // The server must answer with no edits instead of replacing the buffer.
    input.extend(frame(&did_open(
        &invalid_uri,
        "flow main => i32 {\n    => 0\n",
    )));
    input.extend(frame(&formatting(&invalid_uri, 3)));

    let executable = build_with_shim(&dir, &repo_root().join("examples").join("lsp_server.loi"));
    let run = run_with_input(&executable, &input, loi());
    assert_eq!(run.status.and_then(|status| status.code()), Some(0));
    assert!(
        run.stderr.is_empty(),
        "server wrote stderr: {}",
        String::from_utf8_lossy(&run.stderr)
    );
    let out = String::from_utf8_lossy(&run.stdout);
    assert!(
        out.contains(r#""id":2,"result":[{"range"#),
        "valid document should be formatted: {out}"
    );
    assert!(
        out.contains("flow main\\n    => i32\\n{\\n    => 0\\n}"),
        "formatted text should be the canonical layout: {out}"
    );
    assert!(
        out.contains(r#""id":3,"result":[]"#),
        "a failed format must return no edits: {out}"
    );
    assert_eq!(
        fs::read_to_string(&valid_path).expect("original source should still be readable"),
        valid_disk,
        "formatting must not write the client's file"
    );
    assert_eq!(
        fs::read_to_string(&invalid_path).expect("original source should still be readable"),
        invalid_disk,
        "a failed format must leave the client's file untouched"
    );
}

#[test]
fn lsp_server_uses_text_from_did_save() {
    if !has_c_compiler() {
        eprintln!("skipping lsp_server_uses_text_from_did_save: cc not found");
        return;
    }
    let dir = test_dir("did-save-text");
    let source_path = dir.join("document.loi");
    let clean = "flow main => i32 {\n    => 0\n}\n";
    fs::write(&source_path, clean).expect("source should be writable");
    let uri = document_uri(&source_path);

    let mut input = frame(&did_open(&uri, clean));
    input.extend(frame(&did_save(
        &uri,
        "flow main => i32 {\n    => missing\n}\n",
    )));

    let mut expected = frame(&published(&uri, ""));
    expected.extend(frame(&published(
        &uri,
        r#"{"range":{"start":{"line":1,"character":7},"end":{"line":1,"character":14}},"severity":1,"message":"unknown variable 'missing'"}"#,
    )));

    assert_server(&dir, &input, &expected);
}

#[test]
fn lsp_publish_diagnostics_outside_protect_is_rejected() {
    let dir = test_dir("outside-protect");
    let program = dir.join("main.loi");
    fs::write(
        &program,
        format!(
            "open import \"{}/lsp.loi\"\n\nopen flow main\n    => i32\n{{\n    text: [u8] <- \"[]\"\n    uri: [u8] <- \"file:///x.loi\"\n    publish_diagnostics(uri, text)\n    => 0\n}}\n",
            repo_root().join("stdlib").to_string_lossy()
        ),
    )
    .expect("program should be writable");
    let checked = check(&program);
    let stderr = String::from_utf8_lossy(&checked.stderr).to_string();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        !checked.status.success(),
        "publish without protect must fail"
    );
    assert!(
        stderr.contains("protect") || stderr.contains("allocation"),
        "unexpected diagnostic: {stderr}"
    );
}
