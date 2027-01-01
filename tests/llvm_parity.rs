use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn loi() -> &'static str {
    env!("CARGO_BIN_EXE_loi")
}

fn test_dir(name: &str) -> PathBuf {
    let dir = std::env::temp_dir().join(format!("loi-llvm-{}-{name}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    fs::create_dir_all(&dir).expect("test directory should be creatable");
    dir
}

fn has_tool(tool: &str) -> bool {
    Command::new(tool)
        .arg("--version")
        .output()
        .map(|output| output.status.success())
        .unwrap_or(false)
}

fn write_program(dir: &Path, source: &str) -> PathBuf {
    let input = dir.join("program.loi");
    fs::write(&input, source).expect("source should be writable");
    input
}

#[test]
fn llvm_lowers_async_flow_and_await() {
    let source = r#"async flow compute
    <- a: i32
    <- b: i32
    => i32
{
    => a * b + 1
}

open flow main
    => i32
{
    task <- compute(6, 7)
    value <- await task
    print_int(value)
    print("\n")
    => 0
}
"#;
    let dir = test_dir("async");
    let input = write_program(&dir, source);
    let ir_path = dir.join("program.ll");
    let c_path = dir.join("program.c");
    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("-o")
        .arg(&c_path)
        .arg("--emit-llvm-ir")
        .arg(&ir_path)
        .output()
        .expect("loi should run");
    assert!(
        output.status.success(),
        "loi gen --emit-llvm-ir failed for async: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    assert!(ir.contains("%LoiTask = type"), "missing task type:\n{ir}");
    assert!(
        ir.contains("call ptr @loi_async_compute_spawn(i32 6, i32 7)"),
        "async call did not lower to the spawn helper:\n{ir}"
    );
    assert!(ir.contains("@pthread_create"), "missing pthread_create:\n{ir}");
    assert!(ir.contains("@pthread_join"), "missing pthread_join:\n{ir}");
    assert!(ir.contains("define internal ptr @loi_async_compute_entry"), "missing thread entry:\n{ir}");
    assert!(ir.contains("store i32 %res, ptr %slot"), "missing result publish:\n{ir}");
    assert!(ir.contains("await.value"), "missing await load:\n{ir}");
    if has_tool("clang") {
        let exe = dir.join("program");
        let build = Command::new(loi())
            .arg("build")
            .arg(&input)
            .arg("--backend")
            .arg("llvm")
            .arg("-o")
            .arg(&exe)
            .output()
            .expect("loi should run");
        assert!(
            build.status.success(),
            "LLVM async build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().expect("program should run");
        assert_eq!(run.status.code(), Some(0));
        assert_eq!(String::from_utf8_lossy(&run.stdout), "43\n");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_payload_free_choice_variants_match_c11() {
    let source = r#"choice Cor { Nenhum, Vermelho }
choice Option<T> { Some: T, Nil }

FLAG: Cor <- Cor.Vermelho

flow pick
    <- c: Cor
    => i32
{
    if c is Cor.Vermelho {
        => 1
    }
    => 0
}

open flow main
    => i32
{
    a <- Cor.Nenhum
    b <- Cor.Vermelho
    if a is Cor.Vermelho { => 2 }
    if not (b is Cor.Vermelho) { => 3 }
    if a == b { => 4 }
    if not (a == Cor.Nenhum) { => 5 }
    o <- Option<i32>.Nil
    p <- Option<i32>.Some(7)
    if o is Option<i32>.Some { => 6 }
    if p is Option<i32>.Nil { => 7 }
    if pick(give(a)) != 0 or pick(give(b)) != 1 { => 8 }
    if not (FLAG is Cor.Vermelho) { => 9 }
    if not (o == Option<i32>.Nil) { => 10 }
    print("unit choices ok\n")
    => 0
}
"#;
    let dir = test_dir("unit-choices");
    let input = write_program(&dir, source);
    let ir_path = dir.join("program.ll");
    let c_path = dir.join("program.c");
    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("-o")
        .arg(&c_path)
        .arg("--emit-llvm-ir")
        .arg(&ir_path)
        .output()
        .expect("loi should run");
    assert!(
        output.status.success(),
        "loi gen --emit-llvm-ir failed for payload-free choices: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    assert!(
        ir.contains("{ i32 0, [1 x i32] zeroinitializer }"),
        "missing payload-free choice aggregate:\n{ir}"
    );
    assert!(
        ir.contains("@loi_g_FLAG = internal global %loi_t_Cor"),
        "missing payload-free choice global:\n{ir}"
    );
    if has_tool("cc") && has_tool("clang") {
        let c_exe = dir.join("choices_c");
        let llvm_exe = dir.join("choices_llvm");
        for (backend, exe) in [("c", &c_exe), ("llvm", &llvm_exe)] {
            let mut command = Command::new(loi());
            command.arg("build").arg(&input);
            if backend == "llvm" {
                command.arg("--backend").arg("llvm");
            }
            let build = command.arg("-o").arg(exe).output().expect("loi should run");
            assert!(
                build.status.success(),
                "{backend} build failed: {}",
                String::from_utf8_lossy(&build.stderr)
            );
        }
        let c_run = Command::new(&c_exe).output().expect("C11 binary should run");
        let llvm_run = Command::new(&llvm_exe).output().expect("LLVM binary should run");
        assert_eq!(c_run.status.code(), Some(0));
        assert_eq!(llvm_run.status.code(), Some(0));
        assert_eq!(c_run.stdout, b"unit choices ok\n");
        assert_eq!(llvm_run.stdout, c_run.stdout);
    }
    let _ = fs::remove_dir_all(&dir);
}

const GENERIC_CHOICE_PARITY_SOURCE: &str = r#"shape Holder { bytes: [u8] }

choice Maybe<T> {
    Empty
    Value: T
    Text: [u8]
}

DEFAULT: Maybe<i32> <- Maybe<i32>.Value(9)

flow unwrap<T>
    <- m: Maybe<T>
    => T
{
    => m.Value
}

open flow main
    => i32
{
    protect {
        a <- Maybe<i32>.Value(41)
        if not (a is Maybe<i32>.Value) { => 1 }
        if a != Maybe<i32>.Value(41) { => 2 }
        if a.Value != 41 { => 3 }
        e <- Maybe<i32>.Empty
        if not (e is Maybe<i32>.Empty) { => 4 }
        if e == a { => 5 }
        if unwrap<i32>(give(a)) != 41 { => 6 }
        if DEFAULT.Value != 9 { => 7 }
        m <- Maybe<[u8]>.Text([u8: 1, 2, 3])
        n <- clone(m)
        if n != m { => 8 }
        mut d <- clone(m)
        d.Text[0] = 9
        if m.Text[0] != 1 or d.Text[0] != 9 { => 9 }
        h <- Maybe<Holder>.Value(Holder[ bytes: [u8: 4, 5] ])
        c <- clone(h)
        mut k <- clone(h)
        k.Value.bytes[0] = 8
        if c.Value.bytes[0] != 4 or h.Value.bytes[0] != 4 { => 10 }
        if k.Value.bytes[0] != 8 { => 11 }
        if m == Maybe<[u8]>.Text([u8: 1, 2, 4]) { => 12 }
        print("generic choices ok\n")
        => 0
    }
}
"#;

const SLICE_CALLBACK_PARITY_SOURCE: &str = r#"open extern flow apply_slice as loi_apply_slice
    <- xs: [i32]
    <- f: callback([i32]) => i32
    => i32

open extern flow make_with as loi_make_with
    <- xs: [i32]
    <- f: callback([i32]) => [i32]
    => i32

open extern flow apply_holder as loi_apply_holder
    <- h: Holder
    <- xs: [i32]
    => i32

shape Holder {
    f: callback([i32]) => i32
}

choice Handler {
    Empty
    Cb: callback([i32]) => i32
    Text: [u8]
}

flow sum_slice
    <- xs: [i32]
    => i32
{
    mut total: i32 <- 0
    for i in 0..len(xs) {
        total += xs[i]
    }
    => total
}

flow echo
    <- xs: [i32]
    => [i32]
{
    => xs
}

open flow main
    => i32
{
    protect {
        xs <- [i32: 2, 3, 5]
        direct <- apply_slice(xs, callback(sum_slice))
        if direct != 10 { => 1 }
        returned <- make_with(xs, callback(echo))
        if returned != 10 { => 2 }
        h <- Holder[ f: callback(sum_slice) ]
        via_shape <- apply_holder(h, xs)
        if via_shape != 10 { => 3 }
        r <- Handler.Cb(callback(sum_slice))
        if not (r is Handler.Cb) { => 4 }
        via_choice <- apply_slice(xs, r.Cb)
        if via_choice != 10 { => 5 }
        c <- clone(r)
        if apply_slice(xs, c.Cb) != 10 { => 6 }
        print_int(direct + returned + via_shape + via_choice)
        print("\n")
        => 0
    }
}
"#;

const SLICE_CALLBACK_SHIM: &str = r#"#include <stddef.h>
#include <stdint.h>

typedef struct {
    void* data;
    size_t len;
} LoiSlice;

typedef int32_t (*SliceSum)(LoiSlice);
typedef LoiSlice (*SliceMap)(LoiSlice);

typedef struct {
    SliceSum f;
} Holder;

int32_t loi_apply_slice(LoiSlice xs, SliceSum f) { return f(xs); }

int32_t loi_make_with(LoiSlice xs, SliceMap f) {
    LoiSlice out = f(xs);
    int32_t* data = (int32_t*)out.data;
    int32_t total = 0;
    for (size_t i = 0; i < out.len; i++) {
        total += data[i];
    }
    return total;
}

int32_t loi_apply_holder(Holder h, LoiSlice xs) { return h.f(xs); }
"#;

#[test]
fn llvm_generic_choice_payloads_match_c11() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_generic_choice_payloads_match_c11");
        return;
    }
    let dir = test_dir("generic-choice-payload");
    let input = write_program(&dir, GENERIC_CHOICE_PARITY_SOURCE);
    let c_exe = dir.join("choices_c");
    let llvm_exe = dir.join("choices_llvm");
    for (backend, exe) in [("c", &c_exe), ("llvm", &llvm_exe)] {
        let mut command = Command::new(loi());
        command.arg("build").arg(&input);
        if backend == "llvm" {
            command.arg("--backend").arg("llvm");
        }
        let build = command.arg("-o").arg(exe).output().expect("loi should run");
        assert!(
            build.status.success(),
            "{backend} build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
    }
    let c_run = Command::new(&c_exe).output().expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe).output().expect("LLVM binary should run");
    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"generic choices ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_slice_callbacks_match_c11() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_slice_callbacks_match_c11");
        return;
    }
    let dir = test_dir("slice-callbacks");
    let input = write_program(&dir, SLICE_CALLBACK_PARITY_SOURCE);
    let shim = dir.join("shim.c");
    let object = dir.join("shim.o");
    fs::write(&shim, SLICE_CALLBACK_SHIM).expect("shim should be writable");
    let compiled = Command::new("cc")
        .arg("-std=c11")
        .arg("-c")
        .arg(&shim)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("cc should run");
    assert!(
        compiled.status.success(),
        "shim failed to compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let c_exe = dir.join("callbacks_c");
    let llvm_exe = dir.join("callbacks_llvm");
    for (backend, exe) in [("c", &c_exe), ("llvm", &llvm_exe)] {
        let mut command = Command::new(loi());
        command.arg("build").arg(&input);
        if backend == "llvm" {
            command
                .arg("--backend")
                .arg("llvm")
                .arg("--cc-flag")
                .arg(&object);
        } else {
            command.arg("--c-source").arg(&shim);
        }
        let build = command.arg("-o").arg(exe).output().expect("loi should run");
        assert!(
            build.status.success(),
            "{backend} build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
    }
    let c_run = Command::new(&c_exe).output().expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe).output().expect("LLVM binary should run");
    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"40\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
    let _ = fs::remove_dir_all(&dir);
}

const SHAPE_SLICE_FIELDS_SOURCE: &str = r#"open extern flow apply_holder as loi_apply_holder
    <- h: Holder
    <- value: i32
    => i32

shape Row {
    vals: [i32; 2]
    tag: i32
}

shape Holder {
    f: callback(i32) => i32
    seed: i32
}

flow inc
    <- x: i32
    => i32
{
    => x + 1
}

flow dbl
    <- x: i32
    => i32
{
    => x * 2
}

open flow main
    => i32
{
    protect {
        rows <- [Row: Row[ vals: [i32; 2: 1, 2], tag: 10 ], Row[ vals: [i32; 2: 3, 4], tag: 20 ]]
        mut copy: [Row] <- clone(rows)
        copy[0] = Row[ vals: [i32; 2: 1, 9], tag: 12 ]
        copy[0].vals[0] = 5
        if copy == rows { => 1 }
        if rows[0].vals[1] != 2 or copy[0].vals[1] != 9 { => 2 }
        if copy[0].vals[0] != 5 { => 5 }
        if rows[1].vals[0] != 3 or copy[1].tag != 20 { => 3 }
        holders <- [Holder: Holder[ f: callback(inc), seed: 5 ], Holder[ f: callback(dbl), seed: 7 ]]
        hcopy <- clone(holders)
        a <- apply_holder(holders[1], 21)
        b <- apply_holder(hcopy[0], 4)
        if a != 49 or b != 10 { => 4 }
        print_int(a + b + rows[0].vals[1] + copy[0].vals[1])
        print("\n")
        => 0
    }
}
"#;

const SHAPE_SLICE_FIELDS_SHIM: &str = r#"#include <stdint.h>

typedef int32_t (*Unary)(int32_t);
typedef struct {
    Unary f;
    int32_t seed;
} Holder;

int32_t loi_apply_holder(Holder h, int32_t value) { return h.f(value) + h.seed; }
"#;

#[test]
fn llvm_shape_slice_array_and_callback_fields_match_c11() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_shape_slice_array_and_callback_fields_match_c11");
        return;
    }
    let dir = test_dir("shape-slice-fields");
    let input = write_program(&dir, SHAPE_SLICE_FIELDS_SOURCE);
    let shim = dir.join("shim.c");
    let object = dir.join("shim.o");
    fs::write(&shim, SHAPE_SLICE_FIELDS_SHIM).expect("shim should be writable");
    let compiled = Command::new("cc")
        .arg("-std=c11")
        .arg("-c")
        .arg(&shim)
        .arg("-o")
        .arg(&object)
        .output()
        .expect("cc should run");
    assert!(
        compiled.status.success(),
        "shim failed to compile: {}",
        String::from_utf8_lossy(&compiled.stderr)
    );
    let c_exe = dir.join("fields_c");
    let llvm_exe = dir.join("fields_llvm");
    for (backend, exe) in [("c", &c_exe), ("llvm", &llvm_exe)] {
        let mut command = Command::new(loi());
        command.arg("build").arg(&input);
        if backend == "llvm" {
            command
                .arg("--backend")
                .arg("llvm")
                .arg("--cc-flag")
                .arg(&object);
        } else {
            command.arg("--c-source").arg(&shim);
        }
        let build = command.arg("-o").arg(exe).output().expect("loi should run");
        assert!(
            build.status.success(),
            "{backend} build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
    }
    let c_run = Command::new(&c_exe).output().expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe).output().expect("LLVM binary should run");
    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"70\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
    let _ = fs::remove_dir_all(&dir);
}
