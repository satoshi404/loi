use loi::{check, generate_c, generate_header, parse, tokenize};

fn diagnostics(source: &str) -> Vec<loi::Diagnostic> {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    check(&program)
}

fn assert_clean(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostics, got {diagnostics:#?}"
    );
}

fn assert_message(source: &str, expected: &str) {
    let messages = diagnostics(source)
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect::<Vec<_>>();
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected a diagnostic containing {expected:?}, got {messages:#?}"
    );
}

const TYPED_SOURCE: &str = r#"open extern flow apply_one
    <- value: i32
    <- f: callback(i32) => i32
    => i32

open extern flow notify
    <- f: callback(i32) => void

open extern flow zero_arg
    <- f: callback() => i32
    => i32

flow inc
    <- value: i32
    => i32
{
    => value + 1
}

flow show
    <- value: i32
{
    print_int(value)
}

flow answer
    => i32
{
    => 42
}

open flow main
    => i32
{
    mut got: i32 <- 0
    unsafe {
        got = apply_one(41, callback(inc))
    }
    if got != 42 { => 1 }
    unsafe {
        notify(callback(show))
    }
    mut zero: i32 <- 0
    unsafe {
        zero = zero_arg(callback(answer))
    }
    if zero != 42 { => 2 }
    => 0
}
"#;

#[test]
fn typed_callback_signatures_type_check() {
    assert_clean(TYPED_SOURCE);
}

#[test]
fn fixed_alias_and_explicit_fixed_signature_are_the_same_type() {
    assert_clean(
        r#"extern flow apply
    <- a: i32
    <- b: i32
    <- f: callback
    => i32

extern flow apply_explicit
    <- a: i32
    <- b: i32
    <- f: callback(i32, i32) => i32
    => i32

flow add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

flow main
    => i32
{
    f <- callback(add)
    mut first: i32 <- 0
    unsafe {
        first = apply(1, 2, f)
    }
    if first != 3 { => 1 }
    mut second: i32 <- 0
    unsafe {
        second = apply_explicit(2, 3, f)
    }
    if second != 5 { => 2 }
    => 0
}
"#,
    );
}

#[test]
fn typed_callback_rejects_a_mismatched_flow_signature() {
    assert_message(
        r#"open extern flow apply_one
    <- value: i32
    <- f: callback(i32) => i32
    => i32

flow add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

flow main
    => i32
{
    f <- callback(add)
    g <- apply_one(1, f)
    => 0
}
"#,
        "argument 'f' has type callback, expected callback(i32) => i32",
    );
}

#[test]
fn typed_callback_rejects_a_wrong_result_type() {
    assert_message(
        r#"open extern flow notify
    <- f: callback(i32) => void

flow inc
    <- value: i32
    => i32
{
    => value + 1
}

flow main {
    notify(callback(inc))
}
"#,
        "argument 'f' has type callback(i32) => i32, expected callback(i32) => void",
    );
}

#[test]
fn typed_callback_rejects_a_void_parameter() {
    assert_message(
        r#"extern flow bad
    <- f: callback(void) => i32

flow main {
    => 0
}
"#,
        "callback parameter type cannot be void",
    );
}

#[test]
fn typed_callback_rejects_a_non_input_flow_parameter() {
    assert_message(
        r#"open extern flow apply_one
    <- value: i32
    <- f: callback(i32) => i32
    => i32

flow bad
    -> value: i32
    => i32
{
    => 0
}

flow main {
    f <- callback(bad)
}
"#,
        "callback flow 'bad' must have signature callback(i32) => i32",
    );
}

#[test]
fn typed_callbacks_generate_separate_c_typedefs_and_run() {
    let tokens = tokenize(TYPED_SOURCE, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    assert!(check(&program).is_empty(), "source should type-check");
    let c = generate_c(&program, None).expect("source should generate C");

    assert!(
        c.contains("typedef int32_t (*LoiCallback_1_i32_i32)(int32_t);"),
        "missing value callback typedef:\n{c}"
    );
    assert!(
        c.contains("typedef void (*LoiCallback_1_i32_void)(int32_t);"),
        "missing void callback typedef:\n{c}"
    );
    assert!(
        c.contains("typedef int32_t (*LoiCallback_0_i32)(void);"),
        "missing zero-argument callback typedef:\n{c}"
    );
    assert!(
        c.contains("= loi_fn_inc, apply_one"),
        "callback(flow) should emit the flow symbol directly:\n{c}"
    );
    assert!(
        c.contains("= loi_fn_show, notify"),
        "void callback should emit the flow symbol directly:\n{c}"
    );

    let harness = r#"#include <stdint.h>
typedef int32_t (*LoiCallback_1_i32_i32)(int32_t);
typedef void (*LoiCallback_1_i32_void)(int32_t);
typedef int32_t (*LoiCallback_0_i32)(void);

int32_t apply_one(int32_t value, LoiCallback_1_i32_i32 f) {
    return f(value);
}
void notify(LoiCallback_1_i32_void f) {
    f(7);
}
int32_t zero_arg(LoiCallback_0_i32 f) {
    return f();
}
"#;
    let dir = std::env::temp_dir()
        .join("opencode")
        .join(format!("loi-callback-sigs-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test directory should be creatable");
    let generated_path = dir.join("generated.c");
    let harness_path = dir.join("harness.c");
    let binary = dir.join("program");
    std::fs::write(&generated_path, &c).expect("generated C should be writable");
    std::fs::write(&harness_path, harness).expect("harness should be writable");
    let output = std::process::Command::new("cc")
        .arg("-std=c11")
        .arg("-Wall")
        .arg("-Wextra")
        .arg(&generated_path)
        .arg(&harness_path)
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("cc should run");
    assert!(
        output.status.success(),
        "typed callback program should compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = std::process::Command::new(&binary)
        .output()
        .expect("program should run");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "7");
}

#[test]
fn typed_callbacks_header_exposes_every_typedef() {
    let tokens = tokenize(TYPED_SOURCE, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    assert!(check(&program).is_empty(), "source should type-check");
    let h = generate_header(&program, None).expect("source should generate a header");

    for typedef in [
        "typedef int32_t (*LoiCallback_1_i32_i32)(int32_t);",
        "typedef void (*LoiCallback_1_i32_void)(int32_t);",
        "typedef int32_t (*LoiCallback_0_i32)(void);",
    ] {
        assert!(
            h.contains(typedef),
            "header should contain {typedef:?}:\n{h}"
        );
    }
    assert!(
        h.contains("LoiCallback_1_i32_i32") && h.contains("LoiCallback_1_i32_void"),
        "header should expose the typed callback names:\n{h}"
    );
}

#[test]
fn slice_callback_typedefs_do_not_collide_with_scalar_typedefs() {
    let source = r#"open extern flow apply_slice
    <- xs: [i32]
    <- f: callback([i32]) => i32
    => i32

open extern flow make_with
    <- xs: [i32]
    <- f: callback([i32]) => [i32]
    => i32

flow sum_slice
    <- xs: [i32]
    => i32
{
    => len(xs) as i32
}

flow echo
    <- xs: [i32]
    => [i32]
{
    => xs
}

flow main
    => i32
{
    => 0
}
"#;
    let tokens = tokenize(source, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    assert!(check(&program).is_empty(), "source should type-check");
    let c = generate_c(&program, None).expect("source should generate C");
    assert!(
        c.contains("typedef int32_t (*LoiCallback_1_slice_i32_i32)(LoiSlice);"),
        "missing slice-to-scalar callback typedef:\n{c}"
    );
    assert!(
        c.contains("typedef LoiSlice (*LoiCallback_1_slice_i32_slice_i32)(LoiSlice);"),
        "missing slice-to-slice callback typedef:\n{c}"
    );
}

#[test]
fn callback_values_can_be_called_from_loi() {
    let source = r#"
flow inc
    <- value: i32
    => i32
{
    => value + 1
}

flow add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

flow show
    <- value: i32
{
    print_int(value)
}

shape Step {
    op: callback(i32) => i32
}

open flow main
    => i32
{
    f <- callback(inc)
    g <- callback(add)
    notify <- callback(show)
    mut total: i32 <- f(41)
    total = total + g(1, 2)
    s <- Step { op: callback(inc) }
    total = total + s.op(1)
    notify(7)
    => total
}
"#;
    assert_clean(source);
    let tokens = tokenize(source, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    let c = generate_c(&program, None).expect("source should generate C");
    let dir = std::env::temp_dir()
        .join("opencode")
        .join(format!("loi-callback-calls-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).expect("test directory should be creatable");
    let generated_path = dir.join("generated.c");
    let binary = dir.join("program");
    std::fs::write(&generated_path, &c).expect("generated C should be writable");
    let output = std::process::Command::new("cc")
        .arg("-std=c11")
        .arg("-Wall")
        .arg("-Wextra")
        .arg(&generated_path)
        .arg("-lm")
        .arg("-o")
        .arg(&binary)
        .output()
        .expect("cc should run");
    assert!(
        output.status.success(),
        "callback call program should compile: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let run = std::process::Command::new(&binary)
        .output()
        .expect("program should run");
    let _ = std::fs::remove_dir_all(&dir);
    assert_eq!(run.status.code(), Some(47));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "7");
}

#[test]
fn callback_call_rejects_wrong_argument_type_and_direction() {
    assert_message(
        r#"flow inc
    <- value: i32
    => i32
{
    => value + 1
}

flow main
    => i32
{
    f <- callback(inc)
    => f(true)
}
"#,
        "argument 'arg0' has type bool, expected i32",
    );
    assert_message(
        r#"flow inc
    <- value: i32
    => i32
{
    => value + 1
}

flow main
    => i32
{
    f <- callback(inc)
    mut out: i32 <- 0
    => f(-> out)
}
"#,
        "argument 'arg0' expects direction '<-', found '->'",
    );
}

#[test]
fn typed_callbacks_are_copyable_but_not_comparable() {
    assert_message(
        r#"flow add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

flow main
    => i32
{
    a <- callback(add)
    b <- a
    if a == b { => 1 }
    => 0
}
"#,
        "cannot compare callback with callback",
    );
    assert_clean(
        r#"extern flow apply
    <- a: i32
    <- b: i32
    <- f: callback
    => i32

flow add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

flow main
    => i32
{
    a <- callback(add)
    b <- a
    mut status: i32 <- 0
    unsafe {
        status = apply(1, 2, b)
    }
    if status != 3 { => 1 }
    => 0
}
"#,
    );
}
