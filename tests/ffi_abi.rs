//! C11 ↔ LLVM FFI ABI parity tests for `extern flow` with aggregate types.
//!
//! Each test compiles a small C fixture that defines shapes and functions
//! taking/returning them by value, then builds the same Loi program with
//! both backends and asserts identical output.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn loi() -> PathBuf {
    PathBuf::from(env!("CARGO_BIN_EXE_loi"))
}

fn has_tool(name: &str) -> bool {
    Command::new(name)
        .arg("--version")
        .output()
        .map(|o| o.status.success())
        .unwrap_or(false)
}

fn write_program(dir: &Path, text: &str) -> PathBuf {
    let input = dir.join("main.loi");
    fs::write(&input, text).expect("program should be writable");
    input
}

fn write_fixture(dir: &Path, name: &str, text: &str) -> PathBuf {
    let path = dir.join(name);
    fs::write(&path, text).expect("fixture should be writable");
    path
}

fn gen_c(loi_bin: &Path, input: &Path, out_dir: &Path) {
    let output = Command::new(loi_bin)
        .arg("gen")
        .arg(input)
        .arg("-o")
        .arg(out_dir.join("main.c"))
        .current_dir(out_dir)
        .output()
        .expect("loi gen should run");
    assert!(
        output.status.success(),
        "loi gen failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn build_c(dir: &Path, fixture: &Path, exe: &Path) {
    let obj = dir.join("fixture.o");
    let output = Command::new("cc")
        .arg("-std=c11")
        .arg("-O0")
        .arg("-c")
        .arg(fixture)
        .arg("-o")
        .arg(&obj)
        .current_dir(dir)
        .output()
        .expect("cc should run");
    assert!(
        output.status.success(),
        "C compile failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    // Also compile the Loi-generated C code and link with fixture
    let loi_c = dir.join("main.c");
    let loi_obj = dir.join("main.o");
    let output = Command::new("cc")
        .arg("-std=c11")
        .arg("-O0")
        .arg("-c")
        .arg(&loi_c)
        .arg("-o")
        .arg(&loi_obj)
        .current_dir(dir)
        .output()
        .expect("cc should run");
    assert!(
        output.status.success(),
        "C compile failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );

    let output = Command::new("cc")
        .arg("-std=c11")
        .arg("-O0")
        .arg(&loi_obj)
        .arg(&obj)
        .arg("-o")
        .arg(exe)
        .current_dir(dir)
        .output()
        .expect("cc should run");
    assert!(
        output.status.success(),
        "C link failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

fn build_loi(loi_bin: &Path, input: &Path, backend: &str, exe: &Path, c_source: Option<&Path>) {
    let mut cmd = Command::new(loi_bin);
    cmd.arg("build").arg(input).arg("-o").arg(exe);
    if backend == "llvm" {
        cmd.arg("--backend").arg("llvm");
    }
    if let Some(cs) = c_source {
        cmd.arg("--c-source").arg(cs);
    }
    let output = cmd.output().expect("loi should run");
    assert!(
        output.status.success(),
        "{} build failed: {}",
        backend,
        String::from_utf8_lossy(&output.stderr)
    );
}

fn run_exe(exe: &Path) -> (i32, Vec<u8>) {
    let output = Command::new(exe).output().expect("exe should run");
    (output.status.code().unwrap_or(-1), output.stdout)
}

fn test_shape(
    name: &str,
    c_shape: &str,
    loi_shape: &str,
    c_funcs: &str,
    loi_externs: &str,
    loi_main: &str,
    _c_main: &str,
) {
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping {name}: cc/clang not available");
        return;
    }

    let dir = tempfile::tempdir().unwrap().keep();

    // Write C fixture
    let fixture_c = write_fixture(
        &dir,
        "fixture.c",
        &format!(
            r#"#include <stdint.h>
#include <stdio.h>
{c_shape}

{c_funcs}
"#
        ),
    );

    // Write Loi program
    let input = write_program(
        &dir,
        &format!(
            r#"{loi_shape}

{loi_externs}

open flow main
    => i32
{{
    {loi_main}
    => 0
}}
"#
        ),
    );

    // Generate C code for reference
    let loi_bin = loi();
    gen_c(&loi_bin, &input, &dir);

    // Build C reference
    let c_exe = dir.join("ref");
    build_c(&dir, &fixture_c, &c_exe);
    let (c_code, c_out) = run_exe(&c_exe);
    assert_eq!(
        c_code,
        0,
        "C reference failed with {c_code}: {}",
        String::from_utf8_lossy(&c_out)
    );

    // Build with C11 backend
    let c11_exe = dir.join("c11");
    build_loi(&loi_bin, &input, "c", &c11_exe, Some(&fixture_c));
    let (c11_code, c11_out) = run_exe(&c11_exe);
    assert_eq!(
        c11_code,
        0,
        "C11 failed with {c11_code}: {}",
        String::from_utf8_lossy(&c11_out)
    );

    // Build with LLVM backend
    let llvm_exe = dir.join("llvm");
    build_loi(&loi_bin, &input, "llvm", &llvm_exe, Some(&fixture_c));
    let (llvm_code, llvm_out) = run_exe(&llvm_exe);
    assert_eq!(
        llvm_code,
        0,
        "LLVM failed with {llvm_code}: {}",
        String::from_utf8_lossy(&llvm_out)
    );

    // Assert parity
    assert_eq!(
        c11_out,
        llvm_out,
        "{name}: C11 and LLVM output differ\nC11: {}\nLLVM: {}",
        String::from_utf8_lossy(&c11_out),
        String::from_utf8_lossy(&llvm_out)
    );
    assert_eq!(
        c11_out,
        c_out,
        "{name}: Loi and C reference output differ\nLoi: {}\nC: {}",
        String::from_utf8_lossy(&c11_out),
        String::from_utf8_lossy(&c_out)
    );
}

#[test]
fn point_i32_pair() {
    // { int32_t x, y; } → x86_64: i64, aarch64: i64
    test_shape(
        "point_i32_pair",
        "typedef struct { int32_t x, y; } Point;",
        "shape Point { x: i32, y: i32 }",
        r#"
int32_t point_sum(Point p) { return p.x + p.y; }
Point point_make(int32_t x, int32_t y) { Point p = {x, y}; return p; }
"#,
        r#"
extern flow point_sum as point_sum
    <- p: Point
    => i32

extern flow point_make as point_make
    <- x: i32
    <- y: i32
    => Point
"#,
        r#"
unsafe {
    p <- point_make(3, 4)
    print_int(p.x + p.y)
    print(" ")
    print_int(point_sum(Point { x: 5, y: 6 }))
    print("\n")
}
"#,
        r#"
Point p = point_make(3, 4);
printf("%d ", p.x + p.y);
printf("%d\n", point_sum((Point){5, 6}));
"#,
    );
}

#[test]
fn vec2_f32_pair() {
    // { float x, y; } → x86_64: <2 x float>, aarch64: [2 x float] alignstack(8)
    test_shape(
        "vec2_f32_pair",
        "typedef struct { float x, y; } Vec2;",
        "shape Vec2 { x: f32, y: f32 }",
        r#"
float vec2_sum(Vec2 v) { return v.x + v.y; }
Vec2 vec2_make(float x, float y) { Vec2 v = {x, y}; return v; }
"#,
        r#"
extern flow vec2_sum as vec2_sum
    <- v: Vec2
    => f32

extern flow vec2_make as vec2_make
    <- x: f32
    <- y: f32
    => Vec2
"#,
        r#"
unsafe {
    v <- vec2_make(1.5, 2.5)
    print_int((v.x + v.y) as i32)
    print(" ")
    print_float(vec2_sum(Vec2 { x: 2.0, y: 3.0 }))
    print("\n")
}
"#,
        r#"
Vec2 v = vec2_make(1.5, 2.5);
printf("%d ", (int)(v.x + v.y));
printf("%g\n", vec2_sum((Vec2){2.0, 3.0}));
"#,
    );
}

#[test]
fn vec3_f32_triple() {
    // { float x, y, z; } → x86_64: <2 x float>, float (2 registers), aarch64: [3 x float] alignstack(8)
    test_shape(
        "vec3_f32_triple",
        "typedef struct { float x, y, z; } Vec3;",
        "shape Vec3 { x: f32, y: f32, z: f32 }",
        r#"
float vec3_sum(Vec3 v) { return v.x + v.y + v.z; }
Vec3 vec3_make(float a, float b, float c) { Vec3 v = {a, b, c}; return v; }
"#,
        r#"
extern flow vec3_sum as vec3_sum
    <- v: Vec3
    => f32

extern flow vec3_make as vec3_make
    <- a: f32
    <- b: f32
    <- c: f32
    => Vec3
"#,
        r#"
unsafe {
    w <- vec3_make(1.0, 2.0, 3.0)
    print_int(w.x as i32 + w.y as i32 + w.z as i32)
    print(" ")
    print_float(vec3_sum(Vec3 { x: 1.0, y: 2.0, z: 3.0 }))
    print("\n")
}
"#,
        r#"
Vec3 w = vec3_make(1.0, 2.0, 3.0);
printf("%d ", (int)(w.x + w.y + w.z));
printf("%g\n", vec3_sum((Vec3){1.0, 2.0, 3.0}));
"#,
    );
}

#[test]
fn big_i64_triple() {
    // { int64_t a, b, c; } → x86_64: indirect (byval), aarch64: indirect (2 registers or memory)
    test_shape(
        "big_i64_triple",
        "typedef struct { int64_t a, b, c; } Big;",
        "shape Big { a: i64, b: i64, c: i64 }",
        r#"
int64_t big_sum(Big b) { return b.a + b.b + b.c; }
Big big_make(int64_t a, int64_t b, int64_t c) { Big r = {a, b, c}; return r; }
"#,
        r#"
extern flow big_sum as big_sum
    <- b: Big
    => i64

extern flow big_make as big_make
    <- a: i64
    <- b: i64
    <- c: i64
    => Big
"#,
        r#"
unsafe {
    b <- big_make(10, 20, 30)
    print_int((b.a + b.b + b.c) as i32)
    print(" ")
    print_int(big_sum(Big { a: 1, b: 2, c: 3 }) as i32)
    print("\n")
}
"#,
        r#"
Big b = big_make(10, 20, 30);
printf("%d ", (int)(b.a + b.b + b.c));
printf("%d\n", (int)big_sum((Big){1, 2, 3}));
"#,
    );
}

#[test]
fn mixed_f64_i32() {
    // { double x; int32_t y; } → x86_64: double, i32 (2 registers), aarch64: { double, i32 } (2 registers)
    test_shape(
        "mixed_f64_i32",
        "typedef struct { double x; int32_t y; } Mixed;",
        "shape Mixed { x: f64, y: i32 }",
        r#"
double mixed_eval(Mixed m) { return m.x + m.y; }
Mixed mixed_make(double x, int32_t y) { Mixed m = {x, y}; return m; }
"#,
        r#"
extern flow mixed_eval as mixed_eval
    <- m: Mixed
    => f64

extern flow mixed_make as mixed_make
    <- x: f64
    <- y: i32
    => Mixed
"#,
        r#"
unsafe {
    m <- mixed_make(2.5, 4)
    print_int(m.x as i32 + m.y)
    print(" ")
    print_int(mixed_eval(Mixed { x: 1.5, y: 2 }) as i32)
    print("\n")
}
"#,
        r#"
Mixed m = mixed_make(2.5, 4);
printf("%d ", (int)(m.x + m.y));
printf("%d\n", (int)mixed_eval((Mixed){1.5, 2}));
"#,
    );
}

#[test]
fn small3_u8_triple() {
    // { uint8_t a, b, c; } → x86_64: i24 (zero-extended to i64), aarch64: i24
    test_shape(
        "small3_u8_triple",
        "typedef struct { uint8_t a, b, c; } Small3;",
        "shape Small3 { a: u8, b: u8, c: u8 }",
        r#"
int32_t small3_sum(Small3 s) { return s.a + s.b + s.c; }
Small3 small3_make(uint8_t a, uint8_t b, uint8_t c) { Small3 s = {a, b, c}; return s; }
"#,
        r#"
extern flow small3_sum as small3_sum
    <- s: Small3
    => i32

extern flow small3_make as small3_make
    <- a: u8
    <- b: u8
    <- c: u8
    => Small3
"#,
        r#"
unsafe {
    s <- small3_make(1, 2, 3)
    print_int(s.a as i32 + s.b as i32 + s.c as i32)
    print(" ")
    print_int(small3_sum(Small3 { a: 4, b: 5, c: 6 }))
    print("\n")
}
"#,
        r#"
Small3 s = small3_make(1, 2, 3);
printf("%d ", s.a + s.b + s.c);
printf("%d\n", small3_sum((Small3){4, 5, 6}));
"#,
    );
}

#[test]
fn inout_shape() {
    // inout parameters are passed by pointer in both backends
    test_shape(
        "inout_shape",
        "typedef struct { int32_t x, y; } Point;\nvoid point_offset(Point *p) { p->x += 10; p->y += 20; }",
        "shape Point { x: i32, y: i32 }",
        "",
        r#"
extern flow point_offset as point_offset
    <-> p: Point
"#,
        r#"
mut q <- Point { x: 1, y: 2 }
unsafe { point_offset(<-> q) }
print_int(q.x + q.y)
print("\n")
"#,
        r#"
Point q = {1, 2};
point_offset(&q);
printf("%d\n", q.x + q.y);
"#,
    );
}

#[test]
fn ptr_return() {
    // ptr<T> return: extern flow returns a raw pointer
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping ptr_return: cc/clang not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap().keep();
    let loi_bin = loi();

    let fixture_c = write_fixture(
        &dir,
        "fixture.c",
        r#"
#include <stdint.h>
#include <stdlib.h>
#include <stdio.h>

typedef struct { int32_t x, y; } Point;

Point *make_point(int32_t x, int32_t y) {
    Point *p = malloc(sizeof(Point));
    p->x = x;
    p->y = y;
    return p;
}

int32_t point_sum(Point *p) { return p->x + p->y; }
"#,
    );

    let input = write_program(
        &dir,
        r#"
shape Point { x: i32, y: i32 }

extern flow make_point as make_point
    <- x: i32
    <- y: i32
    => ptr<Point>

extern flow point_sum as point_sum
    <- p: ptr<Point>
    => i32

open flow main
    => i32
{
    unsafe {
        p <- make_point(7, 8)
        print_int(point_sum(p))
        print("\n")
    }
    => 0
}
"#,
    );

    let c_exe = dir.join("ref");
    gen_c(&loi_bin, &input, &dir);
    build_c(&dir, &fixture_c, &c_exe);
    let (c_code, c_out) = run_exe(&c_exe);
    assert_eq!(
        c_code,
        0,
        "C reference failed: {}",
        String::from_utf8_lossy(&c_out)
    );

    let c11_exe = dir.join("c11");
    build_loi(&loi_bin, &input, "c", &c11_exe, Some(&fixture_c));
    let (c11_code, c11_out) = run_exe(&c11_exe);
    assert_eq!(
        c11_code,
        0,
        "C11 failed: {}",
        String::from_utf8_lossy(&c11_out)
    );

    let llvm_exe = dir.join("llvm");
    build_loi(&loi_bin, &input, "llvm", &llvm_exe, Some(&fixture_c));
    let (llvm_code, llvm_out) = run_exe(&llvm_exe);
    assert_eq!(
        llvm_code,
        0,
        "LLVM failed: {}",
        String::from_utf8_lossy(&llvm_out)
    );

    assert_eq!(c11_out, llvm_out, "ptr_return: C11 and LLVM output differ");
    assert_eq!(
        c11_out, c_out,
        "ptr_return: Loi and C reference output differ"
    );
}

#[test]
fn array_param_passed_by_pointer() {
    // [T; N] passed to extern flow decays to T* in the C ABI (both backends).
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping array_param_passed_by_pointer: cc/clang not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap().keep();
    let loi_bin = loi();

    let fixture_c = write_fixture(
        &dir,
        "fixture.c",
        r#"
#include <stdint.h>
#include <stdio.h>

int32_t sum_arr_i32(const int32_t *a, int32_t n) {
    int32_t s = 0;
    for (int32_t i = 0; i < n; i++) s += a[i];
    return s;
}

int32_t sum_arr_i32_fixed(int32_t a[3]) { return a[0] + a[1] + a[2]; }

double sum_arr_f64(const double *a, int32_t n) {
    double s = 0.0;
    for (int32_t i = 0; i < n; i++) s += a[i];
    return s;
}
"#,
    );

    let input = write_program(
        &dir,
        r#"
extern flow sum_arr_i32_fixed as sum_arr_i32_fixed
    <- a: [i32; 3]
    => i32

extern flow sum_arr_i32 as sum_arr_i32
    <- a: ptr<i32>
    <- n: i32
    => i32

extern flow sum_arr_f64 as sum_arr_f64
    <- a: ptr<f64>
    <- n: i32
    => f64

open flow main
    => i32
{
    unsafe {
        mut xs: [i32; 3] <- [i32; 3: 10, 20, 30]
        print_int(sum_arr_i32_fixed(xs))
        print(" ")
        print_int(sum_arr_i32(addr_of(xs[0]), 3))
        print(" ")
        print_int(sum_arr_i32_fixed(xs))
        print("\n")
    }
    => 0
}
"#,
    );

    let c_exe = dir.join("ref");
    gen_c(&loi_bin, &input, &dir);
    build_c(&dir, &fixture_c, &c_exe);
    let (c_code, c_out) = run_exe(&c_exe);
    assert_eq!(
        c_code,
        0,
        "C reference failed: {}",
        String::from_utf8_lossy(&c_out)
    );

    let c11_exe = dir.join("c11");
    build_loi(&loi_bin, &input, "c", &c11_exe, Some(&fixture_c));
    let (c11_code, c11_out) = run_exe(&c11_exe);
    assert_eq!(
        c11_code,
        0,
        "C11 failed: {}",
        String::from_utf8_lossy(&c11_out)
    );

    let llvm_exe = dir.join("llvm");
    build_loi(&loi_bin, &input, "llvm", &llvm_exe, Some(&fixture_c));
    let (llvm_code, llvm_out) = run_exe(&llvm_exe);
    assert_eq!(
        llvm_code,
        0,
        "LLVM failed: {}",
        String::from_utf8_lossy(&llvm_out)
    );

    assert_eq!(c11_out, llvm_out, "array_param: C11 and LLVM output differ");
    assert_eq!(
        c11_out, c_out,
        "array_param: Loi and C reference output differ"
    );
}

#[test]
fn ptr_ptr_param() {
    // ptr<ptr<T>>: a double pointer passed to extern flow.
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping ptr_ptr_param: cc/clang not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap().keep();
    let loi_bin = loi();

    let fixture_c = write_fixture(
        &dir,
        "fixture.c",
        r#"
#include <stdint.h>
#include <stdio.h>

int32_t sum_through_ptr(int32_t **pp) { return *pp[0] + *pp[1]; }
"#,
    );

    let input = write_program(
        &dir,
        r#"
extern flow sum_through_ptr as sum_through_ptr
    <- pp: ptr<ptr<i32>>
    => i32

open flow main
    => i32
{
    unsafe {
        mut a: i32 <- 10
        mut b: i32 <- 20
        mut pa: ptr<i32> <- addr_of(a)
        mut pb: ptr<i32> <- addr_of(b)
        mut arr: [ptr<i32>; 2] <- [ptr<i32>; 2: pa, pb]
        print_int(sum_through_ptr(addr_of(arr[0])))
        print("\n")
    }
    => 0
}
"#,
    );

    let c_exe = dir.join("ref");
    gen_c(&loi_bin, &input, &dir);
    build_c(&dir, &fixture_c, &c_exe);
    let (c_code, c_out) = run_exe(&c_exe);
    assert_eq!(
        c_code,
        0,
        "C reference failed: {}",
        String::from_utf8_lossy(&c_out)
    );

    let c11_exe = dir.join("c11");
    build_loi(&loi_bin, &input, "c", &c11_exe, Some(&fixture_c));
    let (c11_code, c11_out) = run_exe(&c11_exe);
    assert_eq!(
        c11_code,
        0,
        "C11 failed: {}",
        String::from_utf8_lossy(&c11_out)
    );

    let llvm_exe = dir.join("llvm");
    build_loi(&loi_bin, &input, "llvm", &llvm_exe, Some(&fixture_c));
    let (llvm_code, llvm_out) = run_exe(&llvm_exe);
    assert_eq!(
        llvm_code,
        0,
        "LLVM failed: {}",
        String::from_utf8_lossy(&llvm_out)
    );

    assert_eq!(
        c11_out, llvm_out,
        "ptr_ptr_param: C11 and LLVM output differ"
    );
    assert_eq!(
        c11_out, c_out,
        "ptr_ptr_param: Loi and C reference output differ"
    );
}

#[test]
fn out_inout_extern_flow() {
    // `->` (out) and `<->` (inout) parameters in extern flow.
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping out_inout_extern_flow: cc/clang not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap().keep();
    let loi_bin = loi();

    let fixture_c = write_fixture(
        &dir,
        "fixture.c",
        r#"
#include <stdint.h>
#include <stdio.h>

void set_value(int32_t *out, int32_t v) { *out = v; }
void add_to(int32_t *inout, int32_t v) { *inout += v; }
"#,
    );

    let input = write_program(
        &dir,
        r#"
extern flow set_value as set_value
    -> out: i32
    <- v: i32

extern flow add_to as add_to
    <-> inout: i32
    <- v: i32

open flow main
    => i32
{
    unsafe {
        mut x: i32 <- 0
        set_value(-> x, 7)
        print_int(x)
        print(" ")
        add_to(<-> x, 3)
        print_int(x)
        print("\n")
    }
    => 0
}
"#,
    );

    let c_exe = dir.join("ref");
    gen_c(&loi_bin, &input, &dir);
    build_c(&dir, &fixture_c, &c_exe);
    let (c_code, c_out) = run_exe(&c_exe);
    assert_eq!(
        c_code,
        0,
        "C reference failed: {}",
        String::from_utf8_lossy(&c_out)
    );

    let c11_exe = dir.join("c11");
    build_loi(&loi_bin, &input, "c", &c11_exe, Some(&fixture_c));
    let (c11_code, c11_out) = run_exe(&c11_exe);
    assert_eq!(
        c11_code,
        0,
        "C11 failed: {}",
        String::from_utf8_lossy(&c11_out)
    );

    let llvm_exe = dir.join("llvm");
    build_loi(&loi_bin, &input, "llvm", &llvm_exe, Some(&fixture_c));
    let (llvm_code, llvm_out) = run_exe(&llvm_exe);
    assert_eq!(
        llvm_code,
        0,
        "LLVM failed: {}",
        String::from_utf8_lossy(&llvm_out)
    );

    assert_eq!(
        c11_out, llvm_out,
        "out_inout_extern_flow: C11 and LLVM output differ"
    );
    assert_eq!(
        c11_out, c_out,
        "out_inout_extern_flow: Loi and C reference output differ"
    );
}

#[test]
fn ptr_of_slice() {
    // `ptr_of(xs)` extracts the data pointer from a slice.
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping ptr_of_slice: cc/clang not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap().keep();
    let loi_bin = loi();

    let fixture_c = write_fixture(
        &dir,
        "fixture.c",
        r#"
#include <stdint.h>
#include <stdio.h>

int32_t sum_ptr(const int32_t *a, int32_t n) {
    int32_t s = 0;
    for (int32_t i = 0; i < n; i++) s += a[i];
    return s;
}
"#,
    );

    let input = write_program(
        &dir,
        r#"
extern flow sum_ptr as sum_ptr
    <- a: ptr<i32>
    <- n: i32
    => i32

open flow main
    => i32
{
    unsafe {
        mut xs: [i32] <- [i32: 10, 20, 30]
        print_int(sum_ptr(ptr_of(xs), 3))
        print("\n")
    }
    => 0
}
"#,
    );

    let c_exe = dir.join("ref");
    gen_c(&loi_bin, &input, &dir);
    build_c(&dir, &fixture_c, &c_exe);
    let (c_code, c_out) = run_exe(&c_exe);
    assert_eq!(
        c_code,
        0,
        "C reference failed: {}",
        String::from_utf8_lossy(&c_out)
    );

    let c11_exe = dir.join("c11");
    build_loi(&loi_bin, &input, "c", &c11_exe, Some(&fixture_c));
    let (c11_code, c11_out) = run_exe(&c11_exe);
    assert_eq!(
        c11_code,
        0,
        "C11 failed: {}",
        String::from_utf8_lossy(&c11_out)
    );

    let llvm_exe = dir.join("llvm");
    build_loi(&loi_bin, &input, "llvm", &llvm_exe, Some(&fixture_c));
    let (llvm_code, llvm_out) = run_exe(&llvm_exe);
    assert_eq!(
        llvm_code,
        0,
        "LLVM failed: {}",
        String::from_utf8_lossy(&llvm_out)
    );

    assert_eq!(
        c11_out, llvm_out,
        "ptr_of_slice: C11 and LLVM output differ"
    );
    assert_eq!(
        c11_out, c_out,
        "ptr_of_slice: Loi and C reference output differ"
    );
}

#[test]
fn c_pass_data() {
    // `with { c_pass: "data" }` passes a slice buffer pointer (T *) instead of
    // LoiSlice to an extern flow.
    if !has_tool("cc") || !has_tool("clang") {
        eprintln!("skipping c_pass_data: cc/clang not available");
        return;
    }
    let dir = tempfile::tempdir().unwrap().keep();
    let loi_bin = loi();

    let fixture_c = write_fixture(
        &dir,
        "fixture.c",
        r#"
#include <stdint.h>
#include <stdio.h>

int32_t sum_data(const int32_t *a, int32_t n) {
    int32_t s = 0;
    for (int32_t i = 0; i < n; i++) s += a[i];
    return s;
}
"#,
    );

    let input = write_program(
        &dir,
        r#"
extern flow sum_data as sum_data
    <- a: [i32] { c_pass: "data" }
    <- n: i32
    => i32

open flow main
    => i32
{
    unsafe {
        mut xs: [i32] <- [i32: 10, 20, 30]
        print_int(sum_data(xs, 3))
        print("\n")
    }
    => 0
}
"#,
    );

    let c_exe = dir.join("ref");
    gen_c(&loi_bin, &input, &dir);
    build_c(&dir, &fixture_c, &c_exe);
    let (c_code, c_out) = run_exe(&c_exe);
    assert_eq!(
        c_code,
        0,
        "C reference failed: {}",
        String::from_utf8_lossy(&c_out)
    );

    let c11_exe = dir.join("c11");
    build_loi(&loi_bin, &input, "c", &c11_exe, Some(&fixture_c));
    let (c11_code, c11_out) = run_exe(&c11_exe);
    assert_eq!(
        c11_code,
        0,
        "C11 failed: {}",
        String::from_utf8_lossy(&c11_out)
    );

    let llvm_exe = dir.join("llvm");
    build_loi(&loi_bin, &input, "llvm", &llvm_exe, Some(&fixture_c));
    let (llvm_code, llvm_out) = run_exe(&llvm_exe);
    assert_eq!(
        llvm_code,
        0,
        "LLVM failed: {}",
        String::from_utf8_lossy(&llvm_out)
    );

    assert_eq!(c11_out, llvm_out, "c_pass_data: C11 and LLVM output differ");
    assert_eq!(
        c11_out, c_out,
        "c_pass_data: Loi and C reference output differ"
    );
}
