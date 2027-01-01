use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

const PROGRAM: &str = r#"flow fact
    <- n: i32
    => i32
{
    if n <= 1 {
        => 1
    }
    => n * fact(n - 1)
}

open flow main
    => i32
{
    mut total: i32 <- 0
    mut i: i32 <- 0
    while i < 10 {
        i += 1
        if i == 3 { continue }
        if i == 8 { break }
        total += i
    }
    print_int(fact(5))
    print(" ")
    print_int(total)
    print("\n")
    => 0
}
"#;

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
fn llvm_lowers_fixed_arrays_as_values() {
    let source = r#"flow sum
    <- xs: [i32; 2]
    => i32
{
    => xs[0] + xs[1]
}

flow make
    => [i32; 2]
{
    mut a: [i32; 2] <- [i32; 2: 3, 4]
    => a
}

open flow main
    => i32
{
    mut a: [i32; 2] <- [i32; 2: 1, 2]
    a = make()
    a[1] = a[0] + 10
    b <- [7; 2]
    printf("%d %d %d %d %d\n", a[0], a[1], sum(b), len(a), make()[0])
    => 0
}
"#;
    let dir = test_dir("fixed-arrays");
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
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "loi gen --emit-llvm-ir failed for fixed arrays: {stderr}"
    );
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    assert!(
        ir.contains("[2 x i32]"),
        "missing first-class fixed array type:\n{ir}"
    );
    assert!(
        ir.contains("insertvalue [2 x i32]"),
        "fixed array literal was not built as a value:\n{ir}"
    );
    assert!(
        ir.contains("icmp uge"),
        "fixed array indexing has no bounds check:\n{ir}"
    );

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
            "LLVM build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().expect("program should run");
        assert_eq!(String::from_utf8_lossy(&run.stdout), "3 13 14 2 3\n");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_lowers_raw_pointer_operations() {
    let source = r#"shape Point [
    x: i32
    y: i32
]

open flow main
    => i32
{
    mut a: [i32; 3] <- [i32; 3: 10, 20, 30]
    mut pt: Point <- zeroed<Point>()
    mut total: i32 <- 0
    unsafe {
        mut p: ptr<i32> <- ptr_null<i32>()
        p = addr_of(a[1])
        total = total + deref(p)
        deref(p) = 25
        p = ptr_offset(p, -1)
        total = total + a[0]
        q <- addr_of(pt)
        deref(q).x = 7
        n <- p as u64
        r <- n as ptr<i32>
        printf("%d %d %d\n", total, deref(r), deref(q).x)
        => 0
    }
}
"#;
    let dir = test_dir("pointers");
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
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "loi gen --emit-llvm-ir failed for pointers: {stderr}"
    );
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    for needle in [
        "ptrtoint ptr",
        "inttoptr i64",
        "icmp eq ptr",
        "getelementptr i32",
        "load i32, ptr",
        "store i32",
    ] {
        assert!(
            ir.contains(needle),
            "missing pointer lowering `{needle}`:\n{ir}"
        );
    }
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
            "LLVM build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
        let run = Command::new(&exe).output().expect("program should run");
        assert_eq!(String::from_utf8_lossy(&run.stdout), "30 10 7\n");
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_gen_honors_an_explicit_target() {
    let source = r#"open flow main
    => i32
{
    protect {
        xs: [i32] <- [1, 2, 3]
        mut total: i32 <- 0
        for <- value in xs {
            total = total + value
        }
        unsafe {
            p <- addr_of(total)
            n <- p as u64
            q <- n as ptr<i32>
            printf("%d\n", deref(q))
        }
    }
    => 0
}
"#;
    let dir = test_dir("target-wasm32");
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
        .arg("--target")
        .arg("wasm32-wasi")
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "loi gen --target failed: {stderr}");
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    assert!(
        ir.contains("target triple = \"wasm32-unknown-wasi\""),
        "gen ignored the requested target triple:\n{ir}"
    );
    assert!(
        ir.contains("%LoiSlice = type { ptr, i32 }"),
        "wasm32 slice length must be pointer-sized:\n{ir}"
    );
    assert!(
        !ir.contains("{ ptr null, i64 0 }"),
        "wasm32 slice constants must use an i32 length:\n{ir}"
    );
    if has_tool("clang") {
        let object = dir.join("program.o");
        let compile = Command::new("clang")
            .arg("--target=wasm32")
            .arg("-c")
            .arg(&ir_path)
            .arg("-o")
            .arg(&object)
            .output()
            .expect("clang should run");
        assert!(
            compile.status.success(),
            "wasm32 IR failed clang verification: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_wasm32_slice_and_io_helpers_use_32bit_sizes() {
    let source = r#"import os

open flow main => i32 {
    protect {
        a: [i32] <- [1, 2]
        b: [i32] <- [1, 2]
        if a == b {
            print("eq\n")
        }
        c <- a + b
        d <- [7; 3]
        e <- clone(c)
        line <- read_line()
        data <- read_file("missing.txt")
        values <- os::env("PATH")
        sleep_ms(1)
        print_int(len(d) as i32 + len(e) as i32 + len(line) as i32 + len(data) as i32 + len(values) as i32)
        print("\n")
    }
    => 0
}
"#;
    let dir = test_dir("target-wasm32-helpers");
    let input = write_program(&dir, source);
    let ir_path = dir.join("program.ll");
    let c_path = dir.join("program.c");
    let stdlib = Path::new(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("-o")
        .arg(&c_path)
        .arg("--emit-llvm-ir")
        .arg(&ir_path)
        .arg("--target")
        .arg("wasm32-wasi")
        .arg("--stdlib-dir")
        .arg(&stdlib)
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(output.status.success(), "loi gen --target failed: {stderr}");
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    assert!(
        ir.contains("%LoiSlice = type { ptr, i32 }"),
        "wasm32 slice length must be pointer-sized:\n{ir}"
    );
    assert!(
        !ir.contains("i64 %append_len") && !ir.contains("i64 %last_index"),
        "read_line GEP indices must use the target size type:\n{ir}"
    );
    if has_tool("clang") {
        let object = dir.join("program.o");
        let compile = Command::new("clang")
            .arg("--target=wasm32")
            .arg("-c")
            .arg(&ir_path)
            .arg("-o")
            .arg(&object)
            .output()
            .expect("clang should run");
        assert!(
            compile.status.success(),
            "wasm32 helper IR failed clang verification: {}",
            String::from_utf8_lossy(&compile.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn emit_llvm_ir_writes_valid_llvm_text() {
    let dir = test_dir("emit-ir");
    let input = write_program(&dir, PROGRAM);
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
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "loi gen --emit-llvm-ir failed: {stderr}"
    );

    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    assert!(
        ir.contains("define i32 @loi_fn_fact"),
        "missing fact:\n{ir}"
    );
    assert!(ir.contains("define i32 @main"), "missing main:\n{ir}");
    assert!(ir.contains("icmp"), "missing comparison:\n{ir}");
    assert!(ir.contains("br i1"), "missing conditional branch:\n{ir}");
    assert!(
        ir.contains("br label"),
        "missing unconditional branch:\n{ir}"
    );
    assert!(
        ir.contains("call i32 @loi_fn_fact"),
        "missing recursive call:\n{ir}"
    );
    assert!(ir.contains("declare i32 @printf"), "missing printf:\n{ir}");

    // The emitted text must be real LLVM IR, not the draft pseudo-IR.
    if has_tool("clang") {
        let check = Command::new("clang")
            .arg("-c")
            .arg("-Wno-override-module")
            .arg("-x")
            .arg("ir")
            .arg(&ir_path)
            .arg("-o")
            .arg(dir.join("probe.o"))
            .output()
            .expect("clang should run");
        assert!(
            check.status.success(),
            "clang rejected the emitted IR: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn zeroed_emits_zeroinitializer_and_a_null_slice() {
    let dir = test_dir("zeroed");
    let input = write_program(
        &dir,
        r#"shape Pair [
    left: i32
    right: i32
]

flow main => i32 {
    pair <- zeroed<Pair>()
    bytes <- zeroed<[u8]>()
    if pair.left != 0 { => 1 }
    if bytes.len != 0 { => 2 }
    => 0
}
"#,
    );
    let c_path = dir.join("program.c");
    let ir_path = dir.join("program.ll");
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
        "loi gen --emit-llvm-ir failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR should be written");
    assert!(
        ir.contains("zeroinitializer"),
        "zeroed<Pair>() should lower to zeroinitializer:\n{ir}"
    );
    assert!(
        ir.contains("{ ptr null, i64 0 }"),
        "zeroed<[u8]>() should lower to a null slice:\n{ir}"
    );
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_backend_emits_packed_and_aligned_layouts() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_backend_emits_packed_and_aligned_layouts");
        return;
    }
    let dir = test_dir("with-layout");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = write_program(
        &dir,
        r#"with { packed: true }
shape PackedOnly {
    tag: u8
    value: u32
}

with { align: 16 }
shape Aligned {
    tag: u8
    value: u32
}

with { align: 32 }
COUNT: i32 <- 7

with { inline: true }
flow plus_one
    <- n: i32
    => i32
{
    => n + 1
}

flow main
    => i32
{
    p: PackedOnly <- PackedOnly { tag: 3, value: 4 }
    a: Aligned <- Aligned { tag: 1, value: 2 }
    print_int(p.value as i32 + a.value as i32 + COUNT + plus_one(0))
    print("\n")
    => 0
}
"#,
    );
    let ir_path = dir.join("program.ll");
    let c_path = dir.join("program.c");
    let llvm_exe = dir.join("llvm_program");
    let c_exe = dir.join("c_program");

    let generated = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("-o")
        .arg(&c_path)
        .arg("--emit-llvm-ir")
        .arg(&ir_path)
        .output()
        .expect("loi gen should run");
    assert!(
        generated.status.success(),
        "loi gen --emit-llvm-ir failed: {}",
        String::from_utf8_lossy(&generated.stderr)
    );

    let ir = fs::read_to_string(&ir_path).expect("LLVM IR should be written");
    assert!(
        ir.contains("%loi_t_PackedOnly = type <{ i8, i32 }>"),
        "packed shape should use an LLVM packed struct:\n{ir}"
    );
    assert!(
        ir.contains("%loi_t_Aligned = type { i8, i32, [0 x <2 x i64>], [8 x i8] }"),
        "aligned shape should encode alignment and trailing padding:\n{ir}"
    );
    assert!(
        ir.contains("@loi_g_COUNT = internal global i32 7, align 32"),
        "aligned global should carry an explicit LLVM alignment:\n{ir}"
    );
    assert!(
        ir.contains("alloca %loi_t_Aligned, align 16"),
        "aligned shape allocations should be explicitly aligned:\n{ir}"
    );
    assert!(
        ir.contains("inlinehint"),
        "inline flows should carry an LLVM inline hint:\n{ir}"
    );

    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi build --backend llvm should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi build should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );

    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let c_run = Command::new(&c_exe).output().expect("C binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(String::from_utf8_lossy(&c_run.stdout), "14\n");
}

#[test]
fn llvm_backend_builds_and_runs_with_the_same_output_as_c11() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_backend_builds_and_runs_with_the_same_output_as_c11");
        return;
    }
    let dir = test_dir("build");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = write_program(&dir, PROGRAM);
    let c_exe = dir.join("c_program");
    let llvm_exe = dir.join("llvm_program");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );

    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&c_run.stdout), "120 25\n");
    assert_eq!(
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&c_run.stdout),
        "LLVM and C11 backends must agree"
    );
}

#[test]
fn printf_matches_c11_across_format_kinds() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping printf_matches_c11_across_format_kinds");
        return;
    }
    let dir = test_dir("printf");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    printf("n=%d u=%llu f=%.1f s=%s c=%c\n", -7, 42 as u64, 2.5, "ok", 65)
    => 0
}
"#,
    );
    let c_exe = dir.join("printf_c");
    let llvm_exe = dir.join("printf_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );

    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"n=-7 u=42 f=2.5 s=ok c=A\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn read_line_matches_c11_across_eof_and_crlf() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping read_line_matches_c11_across_eof_and_crlf");
        return;
    }
    let dir = test_dir("read-line");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    protect {
        while true {
            line <- read_line()
            if line.len == 0 { break }
            print("<")
            print(line)
            print(">\n")
        }
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("read_line_c");
    let llvm_exe = dir.join("read_line_llvm");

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

    let mut c_child = Command::new(&c_exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("C11 binary should start");
    c_child
        .stdin
        .as_mut()
        .expect("C11 stdin should be piped")
        .write_all(b"alpha\r\nbeta\n")
        .expect("input should be writable");
    let c_run = c_child.wait_with_output().expect("C11 binary should run");

    let mut llvm_child = Command::new(&llvm_exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("LLVM binary should start");
    llvm_child
        .stdin
        .as_mut()
        .expect("LLVM stdin should be piped")
        .write_all(b"alpha\r\nbeta\n")
        .expect("input should be writable");
    let llvm_run = llvm_child
        .wait_with_output()
        .expect("LLVM binary should run");

    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"<alpha>\n<beta>\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn read_stdin_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping read_stdin_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("read-stdin");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    protect {
        rest <- read_stdin()
        print(rest)
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("read_stdin_c");
    let llvm_exe = dir.join("read_stdin_llvm");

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

    let mut c_child = Command::new(&c_exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("C11 binary should start");
    c_child
        .stdin
        .as_mut()
        .expect("C11 stdin should be piped")
        .write_all(b"hello\nworld\n")
        .expect("input should be writable");
    let c_run = c_child.wait_with_output().expect("C11 binary should run");

    let mut llvm_child = Command::new(&llvm_exe)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .expect("LLVM binary should start");
    llvm_child
        .stdin
        .as_mut()
        .expect("LLVM stdin should be piped")
        .write_all(b"hello\nworld\n")
        .expect("input should be writable");
    let llvm_run = llvm_child
        .wait_with_output()
        .expect("LLVM binary should run");

    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn mark_variants_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping mark_variants_match_c11_across_backends");
        return;
    }
    let dir = test_dir("marks");
    let input = write_program(
        &dir,
        r#"open mark Color { Red, Green, Blue }

open flow pick
    <- n: i32
    => Color
{
    if n == 1 { => Color.Green }
    if n == 2 { => Color.Blue }
    => Color.Red
}

open flow main
    => i32
{
    c <- pick(2)
    if c == Color.Blue { print("blue\n") }
    d: Color <- Color.Red
    if d == Color.Red { print("red\n") }
    => 0
}
"#,
    );
    let c_exe = dir.join("marks_c");
    let llvm_exe = dir.join("marks_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"blue\nred\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn globals_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping globals_match_c11_across_backends");
        return;
    }
    let dir = test_dir("globals");
    let input = write_program(
        &dir,
        r#"LIMIT: i32 <- 7
TABLE: [u64] <- [u64: 3, 5, 8]
mut counter: i32 <- 0

open flow main
    => i32
{
    if LIMIT != 7 { => 1 }
    if TABLE.len != 3 { => 2 }
    if TABLE[0] != 3 or TABLE[2] != 8 { => 3 }
    counter += 1
    if counter != 1 { => 4 }
    print("globals ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("globals_c");
    let llvm_exe = dir.join("globals_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"globals ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn f32_literals_are_exact_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping f32_literals_are_exact_across_backends");
        return;
    }
    let dir = test_dir("f32-literals");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    original: f32 <- 0.86
    product: f32 <- original * 0.86
    if original < 0.85 or original > 0.87 { => 1 }
    if product < 0.72 or product > 0.75 { => 2 }
    print("f32 literals ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("f32_literals_c");
    let llvm_exe = dir.join("f32_literals_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"f32 literals ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn exponent_float_literals_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping exponent_float_literals_match_c11_across_backends");
        return;
    }
    let dir = test_dir("float-exponents");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    tolerance: f64 <- 1e-6
    if tolerance != 0.000001 { => 1 }
    print("float exponents ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("float_exponents_c");
    let llvm_exe = dir.join("float_exponents_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"float exponents ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn float_downcasts_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping float_downcasts_match_c11_across_backends");
        return;
    }
    let dir = test_dir("float-downcasts");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    narrow: f32 <- 1.5 as f64 as f32
    wide: f64 <- narrow as f64
    if narrow != 1.5 or wide != 1.5 { => 1 }
    print("float downcasts ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("float_downcasts_c");
    let llvm_exe = dir.join("float_downcasts_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"float downcasts ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn choice_globals_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping choice_globals_match_c11_across_backends");
        return;
    }
    let dir = test_dir("choice-globals");
    let input = write_program(
        &dir,
        r#"open mark Priority { Low, High }

open choice Value { Number: i64, Ratio: f64, Level: Priority, Flag: bool }

DEFAULT: Value <- Value.Number(42)
RATIO: Value <- Value.Ratio(1.5)
LEVEL: Value <- Value.Level(Priority.High)
FLAG: Value <- Value.Flag(true)

open flow main
    => i32
{
    if not (DEFAULT is Value.Number) { => 1 }
    if DEFAULT.Number != 42 { => 2 }
    if not (RATIO is Value.Ratio) { => 3 }
    if RATIO.Ratio != 1.5 { => 4 }
    if not (LEVEL is Value.Level) { => 5 }
    if LEVEL.Level != Priority.High { => 6 }
    if not (FLAG is Value.Flag) { => 7 }
    if not FLAG.Flag { => 8 }
    print("choice globals ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("choice_globals_c");
    let llvm_exe = dir.join("choice_globals_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"choice globals ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn integral_float_globals_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping integral_float_globals_match_c11_across_backends");
        return;
    }
    let dir = test_dir("float-globals");
    let input = write_program(
        &dir,
        r#"FREQUENCIES: [f64] <- [55.0, 65.4, 440.0]
BASE: f64 <- 55.0

open flow main
    => i32
{
    if FREQUENCIES[0] != 55.0 or FREQUENCIES[2] != 440.0 { => 1 }
    if BASE != 55.0 { => 2 }
    print("float globals ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("float_globals_c");
    let llvm_exe = dir.join("float_globals_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"float globals ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn extern_signatures_use_llvm_types() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping extern_signatures_use_llvm_types");
        return;
    }
    let dir = test_dir("extern-types");
    let input = write_program(
        &dir,
        r#"extern flow llvm_bool_probe as unused_bool_probe
    => bool

extern flow llvm_float_probe as unused_float_probe
    <- value: f32

open flow main
    => i32
{
    print("extern types ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("extern_types_c");
    let llvm_exe = dir.join("extern_types_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"extern types ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn opaque_handles_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping opaque_handles_match_c11_across_backends");
        return;
    }
    let dir = test_dir("opaque");
    let input = write_program(
        &dir,
        r#"opaque Handle

extern flow alloc_handle as malloc
    <- size: u64
    => Handle

extern flow release_handle as free
    <- handle: Handle

open flow main
    => i32
{
    unsafe {
        handle <- alloc_handle(8)
        release_handle(handle)
    }
    print("opaque ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("opaque_c");
    let llvm_exe = dir.join("opaque_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"opaque ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn shape_field_defaults_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping shape_field_defaults_match_c11_across_backends");
        return;
    }
    let dir = test_dir("shape-defaults");
    let input = write_program(
        &dir,
        r#"shape Config {
    id: i64
    retries: u8 = 3
    enabled: bool = true
    weight: f64 = 0.0
}

open flow main
    => i32
{
    config <- Config { id: 7 }
    if config.id != 7 or config.retries != 3 or not config.enabled { => 1 }
    if config.weight != 0.0 { => 2 }
    replaced <- Config { id: 9, retries: 1, enabled: false, weight: 2.5 }
    if replaced.retries != 1 or replaced.enabled or replaced.weight != 2.5 { => 3 }
    print("shape defaults ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("shape_defaults_c");
    let llvm_exe = dir.join("shape_defaults_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"shape defaults ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn file_io_and_fmod_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping file_io_and_fmod_match_c11_across_backends");
        return;
    }
    let dir = test_dir("file-io");
    let path = dir.join("data.txt");
    let path_str = path.display().to_string().replace('\\', "/");
    let source = format!(
        r#"open flow main
    => i32
{{
    protect {{
        ok <- write_file("{}", "abc\n")
        if not ok {{ => 1 }}
        data <- read_file("{}")
        if len(data) != 4 or data[0] != 97 or data[3] != 10 {{ => 2 }}
        rem <- fmod(7.5, 2.0)
        if rem != 1.5 {{ => 3 }}
        print("file io ok\n")
    }}
    => 0
}}
"#,
        path_str, path_str
    );
    let input = dir.join("program.loi");
    fs::write(&input, source).expect("program should be written");
    let c_exe = dir.join("file_io_c");
    let llvm_exe = dir.join("file_io_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"file io ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn nested_shape_slice_elements_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping nested_shape_slice_elements_match_c11_across_backends");
        return;
    }
    let dir = test_dir("nested-shape-slices");
    let input = write_program(
        &dir,
        r#"shape Vec2 {
    x: f64
    y: f64
}

shape Particle {
    pos: Vec2
    alive: bool = true
}

open flow main
    => i32
{
    protect {
        particles <- [Particle { pos: Vec2 { x: 1.5, y: 2.5 }, alive: true },
                      Particle { pos: Vec2 { x: 3.5, y: 4.5 }, alive: false }]
        mut copied <- clone(particles)
        if particles.len != 2 or copied.len != 2 { => 1 }
        if particles[1].pos.y != 4.5 or not copied[0].alive { => 2 }
        copied[0].pos.x = 9.5
        if particles[0].pos.x != 1.5 or copied[0].pos.x != 9.5 { => 3 }
        print("nested shape slices ok\n")
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("nested_shapes_c");
    let llvm_exe = dir.join("nested_shapes_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"nested shape slices ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn nested_slices_clone_deeply_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping nested_slices_clone_deeply_across_backends");
        return;
    }
    let dir = test_dir("nested-slices");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    protect {
        mut words <- ["alpha", "beta"]
        copied <- clone(words)
        if words.len != 2 or copied.len != 2 { => 1 }
        if words[0][0] != 97 or copied[1][0] != 98 { => 2 }
        words[0][0] = 88
        if words[0][0] != 88 or copied[0][0] != 97 { => 3 }
        print("nested slices ok\n")
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("nested_slices_c");
    let llvm_exe = dir.join("nested_slices_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"nested slices ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn guard_releases_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping guard_releases_match_c11_across_backends");
        return;
    }
    let dir = test_dir("guards");
    let input = write_program(
        &dir,
        r#"shape Connection {
    id: u64
    alive: bool
}

mut closed: u64 <- 0

flow connection_release
    <-> conn: Connection
{
    conn.alive = false
    closed += 1
}

open flow connect
    <- id: u64
    => Connection
{
    => Connection { id: id, alive: true }
}

open flow exchange
    <- id: u64
    => u64
{
    guard conn <- connect(id) {
        if conn.id == 0 {
            => 0
        }
        if not conn.alive {
            => 1
        }
        print("connection ")
        print_int(conn.id)
        print(" exchanged\n")
    }
    => closed
}

open flow main
    => i32
{
    total <- exchange(7)
    early <- exchange(0)
    print_int(total)
    print("\n")
    print_int(early)
    print("\n")
    print_int(closed)
    print("\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("guards_c");
    let llvm_exe = dir.join("guards_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"connection 7 exchanged\n1\n0\n2\n");
}

#[test]
fn foreach_loops_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping foreach_loops_match_c11_across_backends");
        return;
    }
    let dir = test_dir("foreach");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    mut values <- [i64: 1, 2, 3]
    mut sum: i64 <- 0
    for i, <- value in values {
        sum += value + i as i64
    }
    if sum != 9 { => 1 }
    for i, <-> item in values {
        item = item * 2 + i as i64
    }
    if values[0] != 2 or values[1] != 5 or values[2] != 8 { => 2 }
    print("foreach ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("foreach_c");
    let llvm_exe = dir.join("foreach_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"foreach ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn mixed_width_integer_literals_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping mixed_width_integer_literals_match_c11_across_backends");
        return;
    }
    let dir = test_dir("mixed-literals");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    code: u64 <- 0x1234
    mixed <- (0xc0 | code >> 6) as u8
    masked <- (code & 0x3f) as u8
    if mixed != 0xc8 { => 1 }
    if masked != 0x34 { => 2 }
    print("mixed literals ok\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("mixed_literals_c");
    let llvm_exe = dir.join("mixed_literals_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"mixed literals ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn shape_slice_elements_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping shape_slice_elements_match_c11_across_backends");
        return;
    }
    let dir = test_dir("shape-slices");
    let input = write_program(
        &dir,
        r#"open shape Point {
    x: i32
    y: u64
    tag: u8
}

open flow main
    => i32
{
    protect {
        points <- [Point { x: 1, y: 2, tag: 3 }, Point { x: 4, y: 5, tag: 6 }]
        if len(points) != 2 { => 1 }
        first <- clone(points[0])
        if first.x != 1 or first.y != 2 or first.tag != 3 { => 2 }
        mut copied: [Point]
        alloc(-> copied, Point, 2)
        copied[0] = clone(points[1])
        second <- clone(copied[0])
        if second.x != 4 or second.y != 5 or second.tag != 6 { => 3 }
        print("shape slices ok\n")
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("shape_slices_c");
    let llvm_exe = dir.join("shape_slices_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"shape slices ok\n");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn clock_helpers_need_no_shim_in_either_backend() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping clock_helpers_need_no_shim_in_either_backend");
        return;
    }
    let dir = test_dir("clock");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let library = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let source = format!(
        "open import \"{}/os/time.loi\"\n\
         open flow main\n    => i32\n{{\n\
             if unix_time() <= 0 {{ => 1 }}\n\
             if not sleep(0) or sleep(-1) {{ => 2 }}\n\
             print(\"clock ok\\n\")\n\
             => 0\n\
         }}\n",
        library.display().to_string().replace('\\', "/")
    );
    let input = write_program(&dir, &source);
    let c_exe = dir.join("clock_c");
    let llvm_exe = dir.join("clock_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&c_run.stdout), "clock ok\n");
    assert_eq!(
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&c_run.stdout),
        "LLVM and C11 backends must agree"
    );
}

#[test]
fn stdio_helpers_need_no_shim_in_either_backend() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping stdio_helpers_need_no_shim_in_either_backend");
        return;
    }
    let dir = test_dir("stdio");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let library = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let source = format!(
        "open import \"{}/os/stdio.loi\"\n\
         open flow main\n    => i32\n{{\n\
             protect {{\n\
                 mut data: [u8]\n\
                 alloc(-> data, u8, 5)\n\
                 got <- read_exact(<-> data)\n\
                 if got != 5 {{ => 1 }}\n\
                 written <- write_all(data)\n\
                 if written != 5 {{ => 2 }}\n\
                 flush()\n\
             }}\n\
             => 0\n\
         }}\n",
        library.display().to_string().replace('\\', "/")
    );
    let input = write_program(&dir, &source);
    let c_exe = dir.join("stdio_c");
    let llvm_exe = dir.join("stdio_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    fn run_with_input(exe: &Path, input: &[u8]) -> (i32, Vec<u8>) {
        let mut child = Command::new(exe)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .expect("built program should start");
        child
            .stdin
            .take()
            .expect("stdin should be piped")
            .write_all(input)
            .expect("input should be written");
        let output = child.wait_with_output().expect("program should finish");
        (output.status.code().unwrap_or(-1), output.stdout)
    }

    let c_full = run_with_input(&c_exe, b"hello");
    let llvm_full = run_with_input(&llvm_exe, b"hello");
    let c_short = run_with_input(&c_exe, b"hi");
    let llvm_short = run_with_input(&llvm_exe, b"hi");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_full, (0, b"hello".to_vec()));
    assert_eq!(llvm_full, c_full, "LLVM and C11 backends must agree");
    assert_eq!(c_short, (1, Vec::new()));
    assert_eq!(
        llvm_short, c_short,
        "short reads must agree across backends"
    );
}

#[test]
fn env_helpers_need_no_shim_in_either_backend() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping env_helpers_need_no_shim_in_either_backend");
        return;
    }
    let dir = test_dir("env");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let library = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let source = format!(
        "open import \"{}/os/env.loi\"\n\
         open flow main\n    => i32\n{{\n\
             if pid() <= 0 {{ => 1 }}\n\
             if not has_env(\"LOI_LLVM_ENV\") {{ => 2 }}\n\
             if has_env(\"LOI_LLVM_MISSING_UNLIKELY\") {{ => 3 }}\n\
             if env_i32(\"LOI_LLVM_ENV\", -1) != 42 {{ => 4 }}\n\
             if env_i32(\"LOI_LLVM_BAD\", -7) != -7 {{ => 5 }}\n\
             if errno() != 0 {{ => 6 }}\n\
             protect {{\n\
                 value <- env(\"LOI_LLVM_ENV\")\n\
                 if value != \"42\" {{ => 7 }}\n\
                 missing <- env(\"LOI_LLVM_MISSING_UNLIKELY\")\n\
                 if missing.len != 0 {{ => 8 }}\n\
             }}\n\
             print(\"env ok\\n\")\n\
             => 0\n\
         }}\n",
        library.display().to_string().replace('\\', "/")
    );
    let input = write_program(&dir, &source);
    let c_exe = dir.join("env_c");
    let llvm_exe = dir.join("env_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    fn run(exe: &Path) -> (i32, Vec<u8>) {
        let output = Command::new(exe)
            // Cargo injects LD_LIBRARY_PATH for the test harness; a missing
            // entry can leave errno set before main on Bionic. Keep the two
            // builds comparable by starting them from the same clean state.
            .env_remove("LD_LIBRARY_PATH")
            .env("LOI_LLVM_ENV", "42")
            .env("LOI_LLVM_BAD", "not-a-number")
            .output()
            .expect("built program should run");
        (output.status.code().unwrap_or(-1), output.stdout)
    }

    let c_run = run(&c_exe);
    let llvm_run = run(&llvm_exe);
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run, (0, b"env ok\n".to_vec()));
    assert_eq!(llvm_run, c_run, "LLVM and C11 backends must agree");
}

#[test]
fn file_helpers_need_no_shim_in_either_backend() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping file_helpers_need_no_shim_in_either_backend");
        return;
    }
    let dir = test_dir("file");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let library = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let payload = dir.join("payload.txt");
    fs::write(&payload, b"loi file parity").expect("payload should be writable");
    let missing = dir.join("missing.txt");
    let source = format!(
        "open import \"{}/os/file.loi\"\n\
         open flow main\n    => i32\n{{\n\
             if not path_exists(\"{}\") {{ => 1 }}\n\
             if path_exists(\"{}\") {{ => 2 }}\n\
             file <- open_read(\"{}\")\n\
             if file.fd < 0 {{ => 3 }}\n\
             protect {{\n\
                 mut data: [u8]\n\
                 alloc(-> data, u8, 15)\n\
                 got <- read(file, <-> data)\n\
                 if got != 15 {{ => 4 }}\n\
                 if data[0] != 108 or data[14] != 121 {{ => 5 }}\n\
             }}\n\
             print(\"file ok\\n\")\n\
             => 0\n\
         }}\n",
        library.display().to_string().replace('\\', "/"),
        payload.display().to_string().replace('\\', "/"),
        missing.display().to_string().replace('\\', "/"),
        payload.display().to_string().replace('\\', "/")
    );
    let input = write_program(&dir, &source);
    let c_exe = dir.join("file_c");
    let llvm_exe = dir.join("file_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"file ok\n");
    assert_eq!(
        llvm_run.status.code(),
        c_run.status.code(),
        "LLVM and C11 backends must agree"
    );
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn net_helpers_need_no_shim_in_either_backend() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping net_helpers_need_no_shim_in_either_backend");
        return;
    }
    let dir = test_dir("net");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let library = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("stdlib");
    let source = format!(
        "open import \"{}/net/address.loi\"\n\
         open import \"{}/net/socket.loi\"\n\
         open flow main\n    => i32\n{{\n\
             if port_is_valid(0) or port_is_valid(65536) {{ => 1 }}\n\
             if not port_is_valid(8080) {{ => 2 }}\n\
             fd <- tcp_connect(\"not-an-ip\", 8080)\n\
             if fd >= 0 {{ => 3 }}\n\
             print(\"net ok\\n\")\n\
             => 0\n\
         }}\n",
        library.display().to_string().replace('\\', "/"),
        library.display().to_string().replace('\\', "/")
    );
    let input = write_program(&dir, &source);
    let c_exe = dir.join("net_c");
    let llvm_exe = dir.join("net_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"net ok\n");
    assert_eq!(
        llvm_run.status.code(),
        c_run.status.code(),
        "LLVM and C11 backends must agree"
    );
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn llvm_backend_links_explicit_c_sources() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_backend_links_explicit_c_sources");
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = test_dir("c-sources");
    let input = root.join("examples").join("callbacks.loi");
    let shim = root.join("examples").join("callbacks_shim.c");
    if !shim.exists() {
        eprintln!("skipping llvm_backend_links_explicit_c_sources: missing callbacks_shim.c");
        return;
    }
    let c_exe = dir.join("callbacks_c");
    let llvm_exe = dir.join("callbacks_llvm");

    for (backend, exe) in [("c", &c_exe), ("llvm", &llvm_exe)] {
        let mut command = Command::new(loi());
        command.arg("build").arg(&input);
        if backend == "llvm" {
            command.arg("--backend").arg("llvm");
        }
        let build = command
            .arg("--c-source")
            .arg(&shim)
            .arg("-o")
            .arg(exe)
            .output()
            .expect("loi should run");
        assert!(
            build.status.success(),
            "{backend} build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
    }

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"104");
}

#[test]
fn process_shims_link_in_both_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping process_shims_link_in_both_backends");
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = test_dir("process-shims");
    // Inline program: spawn LOI_PROGRAM with no args, print exit code.
    let source = format!(
        "open import \"{}/os.loi\"\n         open import \"{}/process.loi\"\n         open import \"{}/vec.loi\"\n         open flow main\n    => i32\n{{\n             protect {{\n                 mut program: [u8] <- env(\"LOI_PROGRAM\")\n                 if program.len == 0 {{ => 1 }}\n                 mut args: Vec<[u8]>\n                 new<[u8]>(-> args)\n                 guard child <- spawn_args(program, vec_view<[u8]>(args, 0, args.len)) {{\n                     if not ok(child) {{ => 2 }}\n                     print_int(exit_code(child))\n                     print(\"\\n\")\n                 }}\n             }}\n             => 0\n         }}\n",
        root.join("stdlib").display().to_string().replace('\\', "/"),
        root.join("stdlib").display().to_string().replace('\\', "/"),
        root.join("stdlib").display().to_string().replace('\\', "/"),
    );
    let input = write_program(&dir, &source);
    let shims = [root.join("stdlib").join("ffi_wrap.c")];
    let c_exe = dir.join("process_c");
    let llvm_exe = dir.join("process_llvm");

    for (backend, exe) in [("c", &c_exe), ("llvm", &llvm_exe)] {
        let mut command = Command::new(loi());
        command.arg("build").arg(&input);
        if backend == "llvm" {
            command.arg("--backend").arg("llvm");
        }
        for shim in &shims {
            command.arg("--c-source").arg(shim);
        }
        let build = command.arg("-o").arg(exe).output().expect("loi should run");
        assert!(
            build.status.success(),
            "{backend} build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
    }

    // Cross-platform command that exits 0.
    let (program, extra_arg): (String, Option<String>) = if cfg!(windows) {
        ("cmd".to_string(), Some("/c".to_string()))
    } else {
        ("true".to_string(), None)
    };
    // The inline program passes no args; to be portable on Windows we use a tiny
    // wrapper script that just exits 0.
    #[cfg(windows)]
    let program = {
        let p = dir.join("ok.cmd");
        fs::write(&p, "@exit /b 0\r\n").expect("script");
        p.to_string_lossy().to_string()
    };
    #[cfg(not(windows))]
    let program = {
        let p = dir.join("ok.sh");
        fs::write(&p, "#!/bin/sh\nexit 0\n").expect("script");
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).expect("chmod");
        p.to_string_lossy().to_string()
    };
    let _ = extra_arg;

    let c_run = Command::new(&c_exe)
        .env("LOI_PROGRAM", &program)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .env("LOI_PROGRAM", &program)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(
        c_run.status.code(),
        Some(0),
        "c stderr: {}",
        String::from_utf8_lossy(&c_run.stderr)
    );
    assert_eq!(
        llvm_run.status.code(),
        Some(0),
        "llvm stderr: {}",
        String::from_utf8_lossy(&llvm_run.stderr)
    );
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(String::from_utf8_lossy(&c_run.stdout).trim(), "0");
}

#[test]
fn lsp_shims_link_in_both_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping lsp_shims_link_in_both_backends");
        return;
    }
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let dir = test_dir("lsp-shims");
    let input = root.join("examples").join("lsp_server.loi");
    let shims = [root.join("stdlib").join("ffi_wrap.c")];
    let c_exe = dir.join("lsp_c");
    let llvm_exe = dir.join("lsp_llvm");

    for (backend, exe) in [("c", &c_exe), ("llvm", &llvm_exe)] {
        let mut command = Command::new(loi());
        command.arg("build").arg(&input);
        if backend == "llvm" {
            command.arg("--backend").arg("llvm");
        }
        for shim in &shims {
            command.arg("--c-source").arg(shim);
        }
        let build = command.arg("-o").arg(exe).output().expect("loi should run");
        assert!(
            build.status.success(),
            "{backend} build failed: {}",
            String::from_utf8_lossy(&build.stderr)
        );
    }

    let c_run = Command::new(&c_exe)
        .stdin(Stdio::null())
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .stdin(Stdio::null())
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert!(c_run.stdout.is_empty());
}

#[test]
fn module_mangling_example_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping module_mangling_example_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("module-mangling");
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("module_mangling.loi");
    let c_exe = dir.join("module_mangling_c");
    let llvm_exe = dir.join("module_mangling_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn code_as_value_example_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping code_as_value_example_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("code-as-value");
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("code_as_value.loi");
    let c_exe = dir.join("code_as_value_c");
    let llvm_exe = dir.join("code_as_value_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"1");
}

#[test]
fn choices_example_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping choices_example_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("choices");
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("choices.loi");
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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"choices ok\n");
}

#[test]
fn wrong_choice_payload_aborts_identically_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping wrong_choice_payload_aborts_identically_across_backends");
        return;
    }
    let dir = test_dir("choice-abort");
    let input = write_program(
        &dir,
        "choice Result { Ok: i32, Err: i64 }\n\nflow wrong\n    => i64\n{\n    value <- Result.Ok(7)\n    => value.Err\n}\n\nflow main\n    => i32\n{\n    => wrong() as i32\n}\n",
    );
    let c_exe = dir.join("abort_c");
    let llvm_exe = dir.join("abort_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(1));
    assert_eq!(llvm_run.status.code(), c_run.status.code());
    let c_stderr = String::from_utf8_lossy(&c_run.stderr);
    let llvm_stderr = String::from_utf8_lossy(&llvm_run.stderr);
    assert!(
        c_stderr.contains("choice 'Result' does not hold 'Err'"),
        "unexpected C11 diagnostic: {c_stderr}"
    );
    assert_eq!(llvm_stderr, c_stderr);
}

#[test]
fn recent_features_example_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping recent_features_example_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("recent-features");
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("recent_features.loi");
    let c_exe = dir.join("recent_c");
    let llvm_exe = dir.join("recent_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"ready\nready code=200\nrecent features ok\n");
}

#[test]
fn format_intrinsic_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping format_intrinsic_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("format");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    protect {
        flag: bool <- true
        text: cstr <- "ok"
        number: i64 <- -7
        big: u64 <- 9000000000
        ratio: f64 <- 1.5
        bytes <- view("hello", 1, 4)
        line <- format("{} {} {} {} {} {}\n", flag, text, number, big, ratio, bytes)
        print(line)
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("format_c");
    let llvm_exe = dir.join("format_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"true ok -7 9000000000 1.5 ell\n");
}

#[test]
fn ordering_example_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping ordering_example_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("ordering");
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("ordering.loi");
    let c_exe = dir.join("ordering_c");
    let llvm_exe = dir.join("ordering_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"ordering ok\n");
}

#[test]
fn llvm_example_matches_the_c11_backend() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_example_matches_the_c11_backend");
        return;
    }
    let dir = test_dir("example");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("llvm_scalars.loi");
    let c_exe = dir.join("example_c");
    let llvm_exe = dir.join("example_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&c_run.stdout),
        "factorial=120 squares=55 mean=2\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&c_run.stdout),
        "the example must agree across backends"
    );
}

#[test]
fn llvm_backend_emits_slice_runtime_helpers() {
    let dir = test_dir("slice-ir");
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("llvm_slices.loi");
    let ir_path = dir.join("program.ll");

    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("--emit-llvm-ir")
        .arg(&ir_path)
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "loi gen --emit-llvm-ir failed: {stderr}"
    );

    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    for expected in [
        "%LoiSlice = type { ptr, i64 }",
        "define %LoiSlice @loi_alloc_slice",
        "define ptr @loi_index",
        "define void @loi_runtime_fail",
        "call i64 @fwrite",
    ] {
        assert!(ir.contains(expected), "missing '{expected}':\n{ir}");
    }

    // The emitted text must be real LLVM IR, not the draft pseudo-IR.
    if has_tool("clang") {
        let check = Command::new("clang")
            .arg("-c")
            .arg("-Wno-override-module")
            .arg("-x")
            .arg("ir")
            .arg(&ir_path)
            .arg("-o")
            .arg(dir.join("probe.o"))
            .output()
            .expect("clang should run");
        assert!(
            check.status.success(),
            "clang rejected the emitted IR: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

// Front-end features: generic declarations, choice fields, slice fields in composites.

#[test]
fn generic_shapes_and_flows_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping generic_shapes_and_flows_match_c11_across_backends");
        return;
    }
    let dir = test_dir("generics");
    let input = write_program(
        &dir,
        r#"shape Box<T> {
    value: T
}

flow make_box<T>
    <- v: T
    => Box<T>
{
    => Box<i32>[ value: v ]
}

flow get_value<T>
    <- b: Box<T>
    => T
{
    => b.value
}

open flow main
    => i32
{
    b <- make_box<i32>(42)
    print_int(get_value<i32>(b))
    => 0
}
"#,
    );
    let c_exe = dir.join("generics_c");
    let llvm_exe = dir.join("generics_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"42");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn choice_shape_fields_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping choice_shape_fields_match_c11_across_backends");
        return;
    }
    let dir = test_dir("choice-fields");
    let input = write_program(
        &dir,
        r#"choice Result {
    Ok: i32,
    Err: i64,
}

shape Box {
    content: Result,
}

open flow main
    => i32
{
    b <- Box[ content: Result.Ok(7) ]
    if b.content is Result.Ok {
        print_int(b.content.Ok)
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("choice-fields_c");
    let llvm_exe = dir.join("choice-fields_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"7");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn slice_field_shapes_match_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping slice_field_shapes_match_c11_across_backends");
        return;
    }
    let dir = test_dir("slice-fields");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = write_program(
        &dir,
        r#"shape Pair {
    left: [i32],
    right: [i32],
}

open flow main
    => i32
{
    p <- Pair[ left: [i32: 1, 2], right: [i32: 3, 4] ]
    print_int(p.left[0])
    print_int(p.right[1])
    => 0
}
"#,
    );
    let c_exe = dir.join("slice-fields_c");
    let llvm_exe = dir.join("slice-fields_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"14");
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn llvm_backend_matches_c11_for_slices_protect_and_alloc() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_backend_matches_c11_for_slices_protect_and_alloc");
        return;
    }
    let dir = test_dir("slice-parity");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("examples")
        .join("llvm_slices.loi");
    let c_exe = dir.join("example_c");
    let llvm_exe = dir.join("example_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&c_run.stdout),
        "sum=10 len=4\narena=60\nHi\n"
    );
    assert_eq!(
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&c_run.stdout),
        "LLVM and C11 backends must agree on slices, protect and alloc"
    );
}

#[test]
fn llvm_backend_accepts_shape_callback_fields_in_slices() {
    let dir = test_dir("shape-callback-slice");
    let input = write_program(
        &dir,
        r#"shape Holder {
    data: callback
}

flow first
    <- xs: [Holder]
    => i32
{
    => 0
}

open flow main
    => i32
{
    => 0
}
"#,
    );

    let ir_path = dir.join("program.ll");
    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("--emit-llvm-ir")
        .arg(&ir_path)
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let ir = fs::read_to_string(&ir_path).unwrap_or_default();
    let _ = fs::remove_dir_all(&dir);

    assert!(
        output.status.success(),
        "shapes with callback fields must be accepted as slice elements: {stderr}"
    );
    assert!(ir.contains("%loi_t_Holder = type"), "missing shape type in IR: {ir}");
}

#[test]
fn out_and_inout_shape_parameters_match_c11() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping out_and_inout_shape_parameters_match_c11");
        return;
    }
    let dir = test_dir("inout-shape");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = write_program(
        &dir,
        r#"shape Point { x: i32 }

flow bump
    <-> p: Point
{
    p.x = 5
}

flow fill
    -> p: Point
{
    p = Point { x: 9 }
}

open flow main
    => i32
{
    mut p: Point <- Point { x: 2 }
    bump(<-> p)
    print_int(p.x)
    mut q: Point
    fill(-> q)
    print_int(q.x)
    => 0
}
"#,
    );
    let c_exe = dir.join("shape_c");
    let llvm_exe = dir.join("shape_llvm");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(c_run.stdout, b"59");
    assert_eq!(
        llvm_run.status.code(),
        c_run.status.code(),
        "LLVM and C11 backends must agree on inout shape writes"
    );
    assert_eq!(llvm_run.stdout, c_run.stdout);
}

#[test]
fn llvm_backend_rejects_incompatible_build_options() {
    let dir = test_dir("options");
    let input = write_program(&dir, PROGRAM);

    let cases: Vec<Vec<&str>> = vec![
        vec!["--emit", "obj"],
        vec!["--emit", "lib"],
        vec!["--auto-c-source"],
        vec!["--emit-c", "out.c"],
        vec!["--emit-h", "out.h"],
        vec!["--arena-size", "4096"],
        vec!["--source-map", "map.json"],
    ];

    for extra in cases {
        let mut command = Command::new(loi());
        command
            .arg("build")
            .arg(&input)
            .arg("--backend")
            .arg("llvm")
            .arg("-o")
            .arg(dir.join("program"));
        for flag in &extra {
            command.arg(flag);
        }
        let output = command.output().expect("loi should run");
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        assert_eq!(output.status.code(), Some(2), "flags {extra:?}: {stderr}");
        assert!(
            stderr.contains("LLVM backend"),
            "flags {extra:?} gave an unexpected message: {stderr}"
        );
    }

    if !has_tool("clang") {
        eprintln!("skipping LLVM multi-file build: clang is not installed");
        let _ = fs::remove_dir_all(&dir);
        return;
    }

    // Multi-file builds are now supported; test with distinct files that
    // reference each other to ensure they are compiled and linked correctly.
    let helper_path = dir.join("helper.loi");
    fs::write(
        &helper_path,
        r#"open flow helper
    <- x: i32
    => i32
{
    => x * 2
}
"#,
    )
    .expect("write helper");
    let main_path = dir.join("main2.loi");
    fs::write(
        &main_path,
        r#"open import "helper.loi"

open flow main
    => i32
{
    print_int(helper(21))
    print("\n")
    => 0
}
"#,
    )
    .expect("write main2");

    let multi = Command::new(loi())
        .arg("build")
        .arg(&main_path)
        .arg(&helper_path)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(dir.join("program"))
        .output()
        .expect("loi should run");
    let multi_stderr = String::from_utf8_lossy(&multi.stderr).to_string();
    assert_eq!(
        multi.status.code(),
        Some(0),
        "multi-file build should succeed: {multi_stderr}"
    );
    let multi_run = Command::new(dir.join("program"))
        .output()
        .expect("program should run");
    assert_eq!(multi_run.status.code(), Some(0));
    assert_eq!(multi_run.stdout, b"42\n");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn backend_flag_is_only_supported_by_build() {
    let dir = test_dir("build-only");
    let input = write_program(&dir, PROGRAM);

    for mode in ["check", "gen", "lex", "parse", "fmt"] {
        let output = Command::new(loi())
            .arg(mode)
            .arg(&input)
            .arg("--backend")
            .arg("llvm")
            .output()
            .expect("loi should run");
        let stderr = String::from_utf8_lossy(&output.stderr).to_string();
        assert_eq!(output.status.code(), Some(2), "mode {mode}: {stderr}");
        assert!(
            stderr.contains("'--backend' is only supported by 'build'"),
            "mode {mode}: {stderr}"
        );
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn build_rejects_an_unknown_backend() {
    let dir = test_dir("unknown-backend");
    let input = write_program(&dir, PROGRAM);

    let output = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("gcc")
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(output.status.code(), Some(2), "{stderr}");
    assert!(stderr.contains("unknown backend 'gcc'"), "{stderr}");
}

#[test]
fn llvm_matches_c11_arithmetic_traps() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_matches_c11_arithmetic_traps");
        return;
    }
    let dir = test_dir("arithmetic-traps");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = "open flow main\n    => i32\n{\n    mut x: i8 <- 127\n    x += 1\n    print_int(x as i32)\n    => 0\n}\n";
    let input = write_program(&dir, source);
    let c_exe = dir.join("c_program");
    let llvm_exe = dir.join("llvm_program");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let c_stderr = String::from_utf8_lossy(&c_run.stderr).to_string();
    let llvm_stderr = String::from_utf8_lossy(&llvm_run.stderr).to_string();
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(1), "C11 should trap: {c_stderr}");
    assert!(
        c_stderr.contains("integer overflow"),
        "C11 trap should name the error: {c_stderr}"
    );
    assert_eq!(
        llvm_run.status.code(),
        Some(1),
        "LLVM must trap like C11, got stdout {:?} and stderr {llvm_stderr:?}",
        String::from_utf8_lossy(&llvm_run.stdout)
    );
    assert!(
        llvm_stderr.contains("integer overflow"),
        "LLVM trap should name the error: {llvm_stderr}"
    );
}

// AUD-015: LLVM must match C11 for the i64 boundary literal.
#[test]
fn llvm_matches_c11_for_large_negative_i64_literal() {
    if !has_tool("clang") {
        eprintln!("skipping LLVM differential test: clang is not installed");
        return;
    }
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let source = "flow main {\n    x: i64 <- -9223372036854775808\n    print_int(x)\n}\n";
    let dir = test_dir("negative-i64-min");
    let input = write_program(&dir, source);
    let c_exe = dir.join("c_program");
    let llvm_exe = dir.join("llvm_program");
    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("C11 build should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );
    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("LLVM build should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );
    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 program should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM program should run");
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(
        c_run.status.code(),
        Some(0),
        "C11 should succeed: {}",
        String::from_utf8_lossy(&c_run.stderr)
    );
    assert_eq!(
        llvm_run.status.code(),
        Some(0),
        "LLVM should succeed: {}",
        String::from_utf8_lossy(&llvm_run.stderr)
    );
    assert_eq!(
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&c_run.stdout)
    );
    assert_eq!(
        String::from_utf8_lossy(&llvm_run.stdout),
        "-9223372036854775808"
    );
}

// Comptime expressions are evaluated at compile time and should produce
// identical results in both backends.
#[test]
fn comptime_expressions_match_c11_across_backends() {
    if !has_tool("clang") {
        eprintln!("skipping LLVM differential test: clang is not installed");
        return;
    }
    let source = "comptime flow double\n    <- x: i32\n    => i32\n{\n    => x * 2\n}\n\ncomptime flow triple\n    <- x: f64\n    => f64\n{\n    => x * 3.0\n}\n\nopen flow main\n    => i32\n{\n    print_int(double(21))\n    print_int(triple(7.0) as i32)\n    print_int(double(0))\n    => 0\n}\n";
    let dir = test_dir("comptime-expressions");
    let input = write_program(&dir, source);
    let c_exe = dir.join("c_program");
    let llvm_exe = dir.join("llvm_program");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(
        String::from_utf8_lossy(&llvm_run.stdout),
        String::from_utf8_lossy(&c_run.stdout)
    );
    assert_eq!(String::from_utf8_lossy(&c_run.stdout), "42210");
}

const CALLBACK_SOURCE: &str = r#"open extern flow apply_one as loi_apply_one
    <- value: i32
    <- f: callback(i32) => i32
    => i32

flow inc
    <- value: i32
    => i32
{
    => value + 1
}

open flow main
    => i32
{
    unsafe {
        print_int(apply_one(41, callback(inc)))
    }
    print("\n")
    => 0
}
"#;

#[test]
fn llvm_backend_emits_typed_scalar_callback_values() {
    let dir = test_dir("typed-callback-ir");
    let input = write_program(&dir, CALLBACK_SOURCE);
    let ir_path = dir.join("program.ll");
    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("-o")
        .arg(dir.join("program.c"))
        .arg("--emit-llvm-ir")
        .arg(&ir_path)
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "typed callback IR failed: {stderr}"
    );
    let ir = fs::read_to_string(&ir_path).expect("LLVM IR file should be written");
    assert!(
        ir.contains("declare i32 @loi_apply_one(i32, ptr)"),
        "callback parameter must use the opaque-pointer ABI:\n{ir}"
    );
    assert!(
        ir.contains("define i32 @loi_fn_inc(i32"),
        "callback target flow must be emitted:\n{ir}"
    );
    assert!(
        ir.contains("ptr @loi_fn_inc"),
        "callback(inc) must reference the flow symbol:\n{ir}"
    );
    if has_tool("clang") {
        let check = Command::new("clang")
            .arg("-c")
            .arg("-Wno-override-module")
            .arg("-x")
            .arg("ir")
            .arg(&ir_path)
            .arg("-o")
            .arg(dir.join("probe.o"))
            .output()
            .expect("clang should run");
        assert!(
            check.status.success(),
            "clang rejected callback IR: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_backend_runs_typed_scalar_callbacks_with_a_c_shim() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_backend_runs_typed_scalar_callbacks_with_a_c_shim");
        return;
    }
    let dir = test_dir("typed-callback-run");
    let input = write_program(&dir, CALLBACK_SOURCE);
    let shim = dir.join("shim.c");
    let object = dir.join("shim.o");
    fs::write(
        &shim,
        "#include <stdint.h>\nint32_t loi_apply_one(int32_t value, int32_t (*f)(int32_t)) { return f(value); }\n",
    )
    .expect("shim should be writable");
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
    let exe = dir.join("program");
    let build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&exe)
        .arg("--cc-flag")
        .arg(&object)
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&build.stderr).to_string();
    assert!(
        build.status.success(),
        "LLVM callback build failed: {stderr}"
    );
    let run = Command::new(&exe)
        .output()
        .expect("built program should run");
    let _ = fs::remove_dir_all(&dir);
    assert_eq!(run.status.code(), Some(0));
    assert_eq!(String::from_utf8_lossy(&run.stdout), "42\n");
}

#[test]
fn llvm_backend_emits_stored_and_fixed_callback_values() {
    let dir = test_dir("stored-callback-ir");
    let input = write_program(
        &dir,
        r#"open extern flow apply as loi_apply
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

open flow main
    => i32
{
    f <- callback(add)
    unsafe {
        print_int(apply(1, 2, f))
        print_int(apply(3, 4, callback(add)))
    }
    => 0
}
"#,
    );
    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("-o")
        .arg(dir.join("program.c"))
        .arg("--emit-llvm-ir")
        .arg(dir.join("program.ll"))
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    assert!(
        output.status.success(),
        "fixed callback IR failed: {stderr}"
    );
    let ir = fs::read_to_string(dir.join("program.ll")).expect("LLVM IR should be written");
    assert!(
        ir.contains("declare i32 @loi_apply(i32, i32, ptr)"),
        "fixed callback must use the opaque-pointer ABI:\n{ir}"
    );
    assert!(
        ir.contains("alloca ptr") && ir.contains("store ptr @loi_fn_add, ptr"),
        "stored callback value should be a pointer:\n{ir}"
    );
    if has_tool("clang") {
        let check = Command::new("clang")
            .arg("-c")
            .arg("-Wno-override-module")
            .arg("-x")
            .arg("ir")
            .arg(dir.join("program.ll"))
            .arg("-o")
            .arg(dir.join("probe.o"))
            .output()
            .expect("clang should run");
        assert!(
            check.status.success(),
            "clang rejected fixed callback IR: {}",
            String::from_utf8_lossy(&check.stderr)
        );
    }
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn llvm_backend_accepts_slice_callback_signatures() {
    let dir = test_dir("callback-slice");
    let input = write_program(
        &dir,
        r#"open extern flow apply_slice as loi_apply_slice
    <- f: callback([i32]) => i32
    => i32

flow main
    => i32
{
    => 0
}
"#,
    );
    let output = Command::new(loi())
        .arg("gen")
        .arg(&input)
        .arg("-o")
        .arg(dir.join("program.c"))
        .arg("--emit-llvm-ir")
        .arg(dir.join("program.ll"))
        .output()
        .expect("loi should run");
    let stderr = String::from_utf8_lossy(&output.stderr).to_string();
    let _ = fs::remove_dir_all(&dir);
    assert!(
        output.status.success(),
        "slice callback IR failed: {stderr}"
    );
}

#[test]
fn fmt_directive_matches_c11_across_backends() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping fmt_directive_matches_c11_across_backends");
        return;
    }
    let dir = test_dir("fmt-directive");
    let input = write_program(
        &dir,
        r#"open flow main
    => i32
{
    protect {
        print(fmt::("minha idade {}", 7))
    }
    => 0
}
"#,
    );
    let c_exe = dir.join("fmt_c");
    let llvm_exe = dir.join("fmt_llvm");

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

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"minha idade 7");
}

#[test]
fn llvm_backend_builds_variadic_flows_with_c11_parity() {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping llvm_backend_builds_variadic_flows_with_c11_parity");
        return;
    }
    let dir = test_dir("variadic-flow");
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = write_program(
        &dir,
        r#"flow count(... xs: i32) => u64 {
    => len(xs)
}

flow pair(... xs: i32) => i32 {
    => xs[0] + xs[1]
}

flow first(... words: cstr) => cstr {
    => words[0]
}

open flow main
    => i32
{
    print_int(count())
    print(" ")
    print_int(count(1, 2, 3))
    print(" ")
    print_int(pair(7, 35))
    print(" ")
    print(first("oi", "mundo") as [u8])
    print("\n")
    => 0
}
"#,
    );
    let c_exe = dir.join("c_program");
    let llvm_exe = dir.join("llvm_program");

    let c_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("-o")
        .arg(&c_exe)
        .output()
        .expect("loi should run");
    assert!(
        c_build.status.success(),
        "C11 build failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );

    let llvm_build = Command::new(loi())
        .arg("build")
        .arg(&input)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe)
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"))
        .output()
        .expect("loi should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = Command::new(&c_exe)
        .output()
        .expect("C11 binary should run");
    let llvm_run = Command::new(&llvm_exe)
        .output()
        .expect("LLVM binary should run");
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0));
    assert_eq!(llvm_run.status.code(), Some(0));
    assert_eq!(llvm_run.stdout, c_run.stdout);
    assert_eq!(c_run.stdout, b"0 3 42 oi\n");
}

// Frente 4: the five substantial examples are the executable surface of the
// library. Each one must check once, build in both backends and produce the
// same bytes. `loi check` has no backend flag, so the two backends are covered
// by the two builds below.
fn front4_run(exe: &Path, stdin: Option<&[u8]>) -> std::process::Output {
    if let Some(bytes) = stdin {
        let input = exe.with_extension("stdin");
        fs::write(&input, bytes).expect("stdin fixture should be writable");
        let file = File::open(&input).expect("stdin fixture should be readable");
        Command::new(exe)
            .stdin(Stdio::from(file))
            .output()
            .expect("binary should run")
    } else {
        Command::new(exe)
            .stdin(Stdio::null())
            .output()
            .expect("binary should run")
    }
}

fn front4_example_matches_c11(
    name: &str,
    stdin: Option<&[u8]>,
    c_sources: &[&str],
    expected_stdout: &[u8],
) {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping {name}: cc or clang is unavailable");
        return;
    }
    let dir = test_dir(&format!("front4-{name}"));
    let manifest = PathBuf::from(env!("CARGO_MANIFEST_DIR"));
    let input = manifest.join("examples").join(format!("{name}.loi"));
    let stdlib = manifest.join("stdlib");
    let c_exe = dir.join(format!("{name}_c"));
    let llvm_exe = dir.join(format!("{name}_llvm"));

    let check = Command::new(loi())
        .arg("check")
        .arg(&input)
        .arg("--stdlib-dir")
        .arg(&stdlib)
        .arg("--error-format")
        .arg("json")
        .arg("--color")
        .arg("never")
        .output()
        .expect("loi check should run");
    assert!(
        check.status.success(),
        "{name} should check cleanly: {}",
        String::from_utf8_lossy(&check.stderr)
    );

    let mut c_command = Command::new(loi());
    c_command
        .arg("build")
        .arg(&input)
        .arg("--stdlib-dir")
        .arg(&stdlib)
        .arg("-o")
        .arg(&c_exe);
    for source in c_sources {
        c_command.arg("--c-source").arg(manifest.join(source));
    }
    let c_build = c_command.output().expect("loi build should run");
    assert!(
        c_build.status.success(),
        "C11 build of {name} failed: {}",
        String::from_utf8_lossy(&c_build.stderr)
    );

    let mut llvm_command = Command::new(loi());
    llvm_command
        .arg("build")
        .arg(&input)
        .arg("--stdlib-dir")
        .arg(&stdlib)
        .arg("--backend")
        .arg("llvm")
        .arg("-o")
        .arg(&llvm_exe);
    for source in c_sources {
        llvm_command.arg("--c-source").arg(manifest.join(source));
    }
    // FFI-based stdlib modules (os/net/stdio/etc.) need the single wrap.
    llvm_command
        .arg("--c-source")
        .arg(manifest.join("stdlib").join("ffi_wrap.c"));
    let llvm_build = llvm_command.output().expect("loi build should run");
    assert!(
        llvm_build.status.success(),
        "LLVM build of {name} failed: {}",
        String::from_utf8_lossy(&llvm_build.stderr)
    );

    let c_run = front4_run(&c_exe, stdin);
    let llvm_run = front4_run(&llvm_exe, stdin);
    let _ = fs::remove_dir_all(&dir);

    assert_eq!(c_run.status.code(), Some(0), "C11 {name} should exit 0");
    assert_eq!(llvm_run.status.code(), Some(0), "LLVM {name} should exit 0");
    assert_eq!(llvm_run.stdout, c_run.stdout, "{name} stdout diverged");
    assert_eq!(llvm_run.stderr, c_run.stderr, "{name} stderr diverged");
    assert_eq!(c_run.stdout, expected_stdout, "{name} stdout changed");
    assert!(c_run.stderr.is_empty(), "{name} wrote unexpected stderr");
}

#[test]
fn front4_std_collections_example_matches_c11_across_backends() {
    front4_example_matches_c11("std_collections", None, &[], b"collections ok\n");
}

#[test]
fn front4_std_text_example_matches_c11_across_backends() {
    front4_example_matches_c11("std_text", None, &[], b"text ok\n");
}

#[test]
fn front4_std_io_example_matches_c11_across_backends() {
    front4_example_matches_c11(
        "std_io",
        Some(b"hello\n"),
        &["stdlib/ffi_wrap.c"],
        b"stdin=hello\nfile=line one\nline two\n\n",
    );
}

#[test]
fn front4_meta_code_example_matches_c11_across_backends() {
    front4_example_matches_c11("meta_code", None, &[], b"21\n");
}

#[test]
fn front4_contracts_example_matches_c11_across_backends() {
    front4_example_matches_c11("contracts", None, &[], b"contracts ok\n");
}
