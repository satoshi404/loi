use loi::{check, parse, tokenize};

fn diagnostics(source: &str) -> Vec<loi::Diagnostic> {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    check(&program)
}

fn messages(source: &str) -> Vec<String> {
    diagnostics(source)
        .into_iter()
        .map(|diagnostic| diagnostic.message)
        .collect()
}

fn assert_clean(source: &str) {
    let diagnostics = diagnostics(source);
    assert!(
        diagnostics.is_empty(),
        "expected no diagnostics, got {diagnostics:#?}"
    );
}

fn assert_message(source: &str, expected: &str) {
    let messages = messages(source);
    assert!(
        messages.iter().any(|message| message.contains(expected)),
        "expected a diagnostic containing {expected:?}, got {messages:#?}"
    );
}

fn assert_help(source: &str, expected: &str) {
    let helps = diagnostics(source)
        .into_iter()
        .filter_map(|diagnostic| diagnostic.help)
        .collect::<Vec<_>>();
    assert!(
        helps.iter().any(|help| help.contains(expected)),
        "expected a diagnostic help containing {expected:?}, got {helps:#?}"
    );
}

#[test]
fn reference_program_type_checks() {
    assert_clean(include_str!("../examples/particles.loi"));
}

#[test]
fn tictactoe_example_type_checks() {
    assert_clean(include_str!("../examples/tictactoe.loi"));
}

#[test]
fn systems_example_type_checks() {
    assert_clean(include_str!("../examples/systems.loi"));
}

#[test]
fn marks_example_type_checks() {
    assert_clean(include_str!("../examples/marks.loi"));
}

#[test]
fn choices_example_type_checks() {
    assert_clean(include_str!("../examples/choices.loi"));
}

#[test]
fn callbacks_example_type_checks() {
    assert_clean(include_str!("../examples/callbacks.loi"));
}

#[test]
fn callback_signatures_example_type_checks() {
    assert_clean(include_str!("../examples/callback_signatures.loi"));
}

#[test]
fn layout_example_type_checks() {
    assert_clean(include_str!("../examples/layout.loi"));
}

#[test]
fn unsuffixed_literals_coerce_to_numeric_types() {
    assert_clean(
        "flow whole\n    => f64\n{\n    => 1\n}\n\nflow add\n    <- x: u32\n    => u32\n{\n    => x + 1\n}\n\nflow div\n    => f64\n{\n    => 1.0 / 60\n}\n",
    );
}

#[test]
fn rejects_integer_literals_out_of_range() {
    assert_message(
        "flow f\n    => u8\n{\n    => 256\n}\n",
        "out of range for u8",
    );
    assert_message("flow f {\n    x: i8 <- -129\n}\n", "out of range for i8");
    assert_message(
        "flow f\n    <- x: u8\n{\n}\n\nflow main {\n    f(300)\n}\n",
        "out of range for u8",
    );
    assert_message("shape I [\n    x: u16 = 70000\n]\n", "out of range for u16");
    assert_message(
        "flow f {\n    mut x: u8 <- 0\n    x = 300\n}\n",
        "out of range for u8",
    );
    assert_message("flow f {\n    x <- 5000000000\n}\n", "out of range for i32");
    assert_message(
        "flow f {\n    x <- 340282366920938463463374607431768211456\n}\n",
        "out of range for i32",
    );
    assert_message(
        "flow f\n    <- n: u64\n{\n    if n > -1 {\n    }\n}\n",
        "out of range for u64",
    );
    assert_message(
        "flow f\n    <- n: u8\n    => u8\n{\n    => n + 300\n}\n",
        "out of range for u8",
    );
}

#[test]
fn accepts_boundary_integer_literals() {
    assert_clean(
        "flow a\n    => u8\n{\n    => 255\n}\n\nflow b\n    => i8\n{\n    => -128\n}\n\nflow c\n    => u64\n{\n    => 18446744073709551615\n}\n\nflow d\n    => i32\n{\n    => -2147483648\n}\n\nflow e\n    <- n: u8\n    => bool\n{\n    => n == 255\n}\n\nflow g\n    <- n: u64\n    => bool\n{\n    => n > 0\n}\n",
    );
}

#[test]
fn rejects_negative_range_start_with_unsigned_bound() {
    assert_message(
        "flow f\n    <- n: u64\n{\n    for i in -1..n {\n    }\n}\n",
        "out of range for u64",
    );
}

#[test]
fn rejects_unknown_types() {
    assert_message(
        "shape Vec2 [\n    x: Missing\n]\n",
        "unknown type 'Missing'",
    );
    assert_message(
        "flow f\n    <- x: Nope\n    => Nada\n{\n    => x\n}\n",
        "unknown type 'Nope'",
    );
}

#[test]
fn checks_parameter_directions_at_call_sites() {
    assert_message(
        "shape World [\n    tick: u64\n]\n\nflow init\n    -> w: World\n{\n    w.tick = 0\n}\n\nflow main {\n    mut w: World\n    init(w)\n}\n",
        "expects direction '->', found '<-'",
    );

    assert_message(
        "shape World [\n    tick: u64\n]\n\nflow step\n    <-> w: World\n{\n    w.tick += 1\n}\n\nflow main {\n    mut w: World\n    step(<-> w)\n    step(w)\n}\n",
        "expects direction '<->', found '<-'",
    );
}

#[test]
fn rejects_bad_member_and_index_access() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    <- v: Vec2\n    => f64\n{\n    => v.nope\n}\n",
        "shape 'Vec2' has no field 'nope'",
    );

    assert_message(
        "flow f\n    <- x: i32\n    => i32\n{\n    => x[0]\n}\n",
        "cannot index type i32",
    );

    assert_message(
        "flow f\n    <- xs: [i32]\n    => i32\n{\n    => xs[true]\n}\n",
        "index must be an integer",
    );
}

#[test]
fn rejects_interface_value_cycles() {
    assert_message(
        "shape A [\n    b: B\n]\n\nshape B [\n    a: A\n]\n",
        "contains itself by value through a cycle",
    );
    assert_message(
        "shape A [\n    a: A\n]\n",
        "contains itself by value through a cycle",
    );
    assert_message(
        "shape A [\n    b: B\n]\n\nshape B [\n    c: C\n]\n\nshape C [\n    a: A\n]\n",
        "contains itself by value through a cycle",
    );
    // Slice fields do not create a value dependency.
    assert_clean("shape A [\n    b: [B]\n]\n\nshape B [\n    a: A\n]\n");
    // Acyclic chains are fine.
    assert_clean("shape A [\n    b: B\n]\n\nshape B [\n    value: i32\n]\n");
}

#[test]
fn accepts_builtin_intrinsics() {
    assert_clean(
        "flow use_sqrt\n    <- x: f64\n    => f64\n{\n    => sqrt(x)\n}\n\nflow use_print\n    <- buf: [u8]\n{\n    print(buf)\n}\n",
    );
}

#[test]
fn rejects_intrinsic_argument_type_mismatch() {
    // `sqrt(1)` is fine: literal `1` fits in f64.
    assert_clean("flow f\n    => f64\n{\n    => sqrt(1)\n}\n");
    assert_message(
        "flow f\n    => i32\n{\n    => sqrt(1.0)\n}\n",
        "returns f64, expected i32",
    );
    assert_message(
        "flow f\n    => i32\n{\n    => print(1)\n}\n",
        "expected [u8]",
    );
    // Too many arguments.
    assert_message(
        "flow f {\n    sqrt(1.0, 2.0)\n}\n",
        "expects 1 argument(s), found 2",
    );
}

#[test]
fn hex_and_binary_integer_literals() {
    // Hexadecimal literals in typed positions.
    assert_clean(
        "flow f\n    => u8\n{\n    => 0xFF\n}\n\nflow g\n    => u16\n{\n    => 0xABCD\n}\n\nflow h\n    => i32\n{\n    => 0x7FFFFFFF\n}\n",
    );
    assert_clean(
        "flow f\n    => u8\n{\n    => 0b11111111\n}\n\nflow g\n    => u16\n{\n    => 0b1010101010101010\n}\n\nflow h\n    => i32\n{\n    => 0b01111111111111111111111111111111\n}\n",
    );
    // Hex/binary with underscores.
    assert_clean(
        "flow f\n    => u32\n{\n    => 0xFF_FF\n}\n\nflow g\n    => u8\n{\n    => 0b1111_0000\n}\n",
    );
    // Hex/binary out of range.
    assert_message(
        "flow f\n    => u8\n{\n    => 0x100\n}\n",
        "out of range for u8",
    );
    assert_message(
        "flow f\n    => u8\n{\n    => 0b1_0000_0000\n}\n",
        "out of range for u8",
    );
    // Hex/binary in binary expressions with constant folding.
    assert_clean(
        "flow f\n    => u8\n{\n    => 0x80 + 0x7F\n}\n\nflow g\n    => u8\n{\n    => 0b10000000 - 1\n}\n\nflow h\n    => u8\n{\n    => 0x0A * 0x03\n}\n",
    );
    assert_message(
        "flow f\n    => u8\n{\n    => 0x80 + 0x80\n}\n",
        "out of range for u8",
    );
    // Hex/binary division by zero.
    assert_message(
        "flow f\n    => i32\n{\n    => 1 / 0x0\n}\n",
        "division by zero",
    );
}

#[test]
fn folds_constant_expressions_for_range_checks() {
    assert_message(
        "flow f {\n    x: u8 <- 200 + 100\n}\n",
        "out of range for u8",
    );
    assert_message("flow f {\n    x: u8 <- 512 / 2\n}\n", "out of range for u8");
    assert_message("flow f {\n    x: u8 <- 16 * 16\n}\n", "out of range for u8");
    assert_message("flow f {\n    x: u8 <- 0 - 1\n}\n", "out of range for u8");
    assert_message(
        "flow f {\n    x: i8 <- -128 - 1\n}\n",
        "out of range for i8",
    );
    assert_message(
        "flow f {\n    x: u8 <- (100 + 100) * 2\n}\n",
        "out of range for u8",
    );
    assert_message(
        "flow f\n    => u64\n{\n    => 18446744073709551615 + 1\n}\n",
        "out of range for u64",
    );

    assert_clean(
        "flow a {\n    x: u8 <- 127 + 128\n}\n\nflow b {\n    x: i8 <- -64 - 64\n}\n\nflow c {\n    x: u8 <- 1000 % 256\n}\n",
    );
}

#[test]
fn rejects_constant_division_by_zero() {
    assert_message(
        "flow f\n    => i32\n{\n    => 1 / 0\n}\n",
        "division by zero",
    );
    assert_message(
        "flow f\n    <- x: i32\n    => i32\n{\n    => x / (2 - 2)\n}\n",
        "division by zero",
    );
    assert_message(
        "flow f\n    <- x: i32\n    => i32\n{\n    => x % (1 - 1)\n}\n",
        "remainder by zero",
    );
}

#[test]
fn rejects_negative_constant_slice_indexes() {
    assert_message(
        "flow f\n    <- xs: [i32]\n    => i32\n{\n    => xs[-1]\n}\n",
        "index cannot be negative",
    );
    assert_message(
        "flow f\n    <- xs: [i32]\n{\n    xs[-42] = 0\n}\n",
        "index cannot be negative",
    );
    assert_message(
        "flow f\n    <- xs: [i32]\n    => i32\n{\n    => xs[0 - 1]\n}\n",
        "index cannot be negative",
    );
    // `-0` has the value zero and double negation is positive.
    assert_clean("flow f\n    <- xs: [i32]\n    => i32\n{\n    => xs[-0] + xs[--1]\n}\n");
}

#[test]
fn conditions_must_be_bool() {
    assert_message(
        "flow f\n    <- x: i32\n{\n    if x {\n        =>\n    }\n}\n",
        "condition must be bool",
    );
}

#[test]
fn bool_values_are_orderable() {
    assert_clean(
        "flow f\n    <- a: bool\n    <- b: bool\n{\n    if a < b {\n        =>\n    }\n}\n",
    );
    assert_message(
        "opaque Handle\nflow f\n    <- a: Handle\n    <- b: Handle\n{\n    if a < b {\n        =>\n    }\n}\n",
        "cannot order Handle with Handle",
    );
}

#[test]
fn rejects_unknown_variables_and_functions() {
    assert_message(
        "flow f\n    => i32\n{\n    => missing\n}\n",
        "unknown variable 'missing'",
    );
    assert_message("flow f {\n    nope()\n}\n", "unknown function 'nope'");
}

#[test]
fn checks_interface_literal_fields() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    => Vec2\n{\n    => Vec2[ x: 0, z: 1 ]\n}\n",
        "unknown field 'z'",
    );
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    => Vec2\n{\n    => Vec2[ x: 0, z: 1 ]\n}\n",
        "missing field 'y'",
    );
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    => Vec2\n{\n    => Vec2[ x: 0, x: 1, y: 2 ]\n}\n",
        "duplicate field 'x'",
    );
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow f\n    => Particle\n{\n    => Particle[ mass: true ]\n}\n",
        "field 'mass' has type bool",
    );
}

#[test]
fn enforces_let_immutability_and_read_only_in_parameters() {
    assert_message(
        "flow f {\n    x: i32 <- 0\n    x = 1\n}\n",
        "cannot assign to immutable variable 'x'",
    );
    assert_message(
        "flow f\n    <- x: i32\n    => i32\n{\n    x = 1\n    => give(x)\n}\n",
        "cannot write to '<-' parameter 'x'",
    );
    assert_message(
        "flow f\n    <- x: i32\n    => i32\n{\n    x = 1\n    => give(x)\n}\n",
        "cannot give from '<-' parameter 'x'",
    );
}

#[test]
fn checks_alloc_targets_and_element_types() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow f {\n    mut xs: [i32]\n    alloc(-> xs, Particle, 3)\n}\n",
        "alloc element type Particle does not match slice element type i32",
    );
    assert_message(
        "flow f {\n    mut x: i32\n    alloc(-> x, i32, 1)\n}\n",
        "alloc target must be a slice",
    );
}

#[test]
fn clone_of_slice_containing_shape_is_allowed() {
    // A2: clone is a deep copy, so cloning a shape that contains a slice is no
    // longer a checker error. The allocation belongs to the caller's arena.
    assert_clean(
        "shape World [\n    particles: [i32]\n]\n\nflow f\n    <- w: World\n    => World\n{\n    => clone(w)\n}\n",
    );
}

// ---------------------------------------------------------------------------
// Block A2: recursive clone with slices
// ---------------------------------------------------------------------------

#[test]
fn clone_of_a_slice_inside_protect_is_allowed() {
    assert_clean(
        "flow main\n    => i32\n{\n    protect {\n        xs: [u8] <- \"hi\"\n        mut ys: [u8] <- clone(xs)\n        ys[0] = 65\n        print_int(xs[0])\n        print_int(ys[0])\n    }\n    => 0\n}\n",
    );
}

#[test]
fn clone_of_a_shape_with_a_slice_field_inside_protect_is_allowed() {
    assert_clean(
        "shape World [\n    particles: [i32]\n]\n\nflow main\n    => i32\n{\n    protect {\n        mut w: World\n        alloc(-> w.particles, i32, 2)\n        w.particles[0] = 1\n        w.particles[1] = 2\n        mut copy: World <- clone(w)\n        copy.particles[0] = 9\n        print_int(w.particles[0])\n        print_int(copy.particles[0])\n    }\n    => 0\n}\n",
    );
}

#[test]
fn clone_of_nested_shapes_with_slices_is_allowed() {
    assert_clean(
        "shape Inner [\n    data: [u64]\n]\n\nshape Outer [\n    left: Inner\n    right: Inner\n]\n\nflow main\n    => i32\n{\n    protect {\n        mut o: Outer\n        alloc(-> o.left.data, u64, 1)\n        alloc(-> o.right.data, u64, 1)\n        o.left.data[0] = 3\n        o.right.data[0] = 4\n        mut copy: Outer <- clone(o)\n        copy.left.data[0] = 7\n        print_int(o.left.data[0])\n        print_int(copy.right.data[0])\n    }\n    => 0\n}\n",
    );
}

#[test]
fn clone_does_not_consume_the_source() {
    assert_clean(
        "flow main\n    => i32\n{\n    protect {\n        xs: [u8] <- \"abc\"\n        mut ys: [u8] <- clone(xs)\n        print_int(xs.len)\n        print_int(ys.len)\n    }\n    => 0\n}\n",
    );
}

#[test]
fn clone_of_a_slice_outside_protect_is_rejected() {
    assert_message(
        "flow main\n    => i32\n{\n    xs: [u8] <- \"hi\"\n    mut copy: [u8] <- clone(xs)\n    => copy.len as i32\n}\n",
        "can allocate outside a 'protect' block",
    );
}

#[test]
fn clone_result_cannot_escape_the_protect_block() {
    assert_message(
        "flow main\n    => i32\n{\n    mut escaped: [u8]\n    protect {\n        xs: [u8] <- \"hi\"\n        escaped = clone(xs)\n    }\n    => escaped.len as i32\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
}

#[test]
fn clone_inside_a_caller_protect_is_allowed_through_a_flow() {
    assert_clean(
        "shape Cell [\n    data: [u64]\n]\n\nflow duplicate\n    <- c: Cell\n    => Cell\n{\n    => clone(c)\n}\n\nflow main\n    => i32\n{\n    protect {\n        mut c: Cell\n        alloc(-> c.data, u64, 1)\n        c.data[0] = 5\n        mut d: Cell <- duplicate(c)\n        print_int(d.data[0])\n    }\n    => 0\n}\n",
    );
}

#[test]
fn clone_outside_protect_through_a_flow_is_rejected() {
    assert_message(
        "shape Cell [\n    data: [u64]\n]\n\nflow duplicate\n    <- c: Cell\n    => Cell\n{\n    => clone(c)\n}\n\nflow main\n    => i32\n{\n    mut c: Cell\n    alloc(-> c.data, u64, 1)\n    mut d: Cell <- duplicate(c)\n    => d.data[0] as i32\n}\n",
        "can allocate outside a 'protect' block",
    );
}

#[test]
fn scalar_copies_are_implicit_and_copy_is_allowed() {
    assert_clean("flow f\n    <- a: i32\n    => i32\n{\n    mut b: i32 <- a\n    => clone(b)\n}\n");
}

#[test]
fn checks_return_types_and_loop_ranges() {
    assert_message(
        "flow f\n    => i32\n{\n    => true\n}\n",
        "function 'f' returns bool, expected i32",
    );
    assert_message(
        "flow f\n    => i32\n{\n    =>\n}\n",
        "function 'f' must return a value of type i32",
    );
    assert_message(
        "flow f {\n    for i in 0.5..2 {\n    }\n}\n",
        "range start must be an integer",
    );
}

#[test]
fn inout_iteration_requires_a_writable_slice() {
    assert_message(
        "shape World [\n    particles: [i32]\n]\n\nflow f\n    <- w: World\n{\n    for <-> p in w.particles {\n        p = 1\n    }\n}\n",
        "cannot write to '<-' parameter 'w'",
    );
}

#[test]
fn indexed_iteration_binds_index_and_element() {
    assert_clean(
        "flow main\n    => i32\n{\n    mut values <- [i32: 1, 2, 3]\n    mut total: i32 <- 0\n    for i, <-> item in values {\n        item += i as i32\n        total += i as i32\n    }\n    for j, <- value in values {\n        total += value + j as i32\n    }\n    => total\n}\n",
    );
}

#[test]
fn diagnostics_carry_source_positions() {
    let diagnostics = diagnostics("flow f\n    <- x: i32\n{\n    if x {\n        =>\n    }\n}\n");
    assert_eq!(diagnostics.len(), 1);
    assert_eq!(diagnostics[0].span.line, 4);
    assert_eq!(diagnostics[0].span.column, 8);
}

// ---------------------------------------------------------------------------
// Phase 2: ownership and definite assignment
// ---------------------------------------------------------------------------

#[test]
fn move_kills_the_source_variable() {
    assert_message(
        "flow f\n    => i32\n{\n    mut a: i32 <- 1\n    mut b: i32 <- give(a)\n    => a + b\n}\n",
        "use of moved value 'a'",
    );
    assert_message(
        "flow f\n    => i32\n{\n    mut a: i32 <- 1\n    mut b: i32 <- give(a)\n    mut c: i32 <- give(a)\n    => b + c\n}\n",
        "use of moved value 'a'",
    );
}

#[test]
fn move_is_path_sensitive() {
    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nshape Particle [\n    pos: Vec2\n    mass: f64\n]\n\nflow f\n    <-> p: Particle\n    => f64\n{\n    mut v: Vec2 <- give(p.pos)\n    p.pos = Vec2[ x: 1, y: 2 ]\n    => p.mass + p.pos.x + v.x\n}\n",
    );
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nshape Particle [\n    pos: Vec2\n    mass: f64\n]\n\nflow f\n    <-> p: Particle\n    => f64\n{\n    mut v: Vec2 <- give(p.pos)\n    => p.pos.x + v.x\n}\n",
        "use of moved value 'p'",
    );
}

#[test]
fn partial_write_into_a_moved_value_is_rejected() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    <-> v: Vec2\n    => f64\n{\n    mut w: Vec2 <- give(v)\n    v.x = 1\n    => w.x\n}\n",
        "cannot write to moved value 'v'",
    );
}

#[test]
fn whole_variable_reinitialization_after_move_is_allowed() {
    assert_clean(
        "flow f\n    => i32\n{\n    mut a: i32 <- 1\n    mut b: i32 <- give(a)\n    a = 2\n    => a + b\n}\n",
    );
}

#[test]
fn branch_merge_requires_definite_initialization() {
    assert_message(
        "flow f\n    <- c: bool\n    => i32\n{\n    mut x: i32\n    if c {\n        x = 1\n    }\n    => x\n}\n",
        "use of uninitialized variable 'x'",
    );
    assert_clean(
        "flow f\n    <- c: bool\n    => i32\n{\n    mut x: i32\n    if c {\n        x = 1\n    } else {\n        x = 2\n    }\n    => x\n}\n",
    );
    assert_clean(
        "flow f\n    <- c: bool\n    => i32\n{\n    mut x: i32\n    if c {\n        x = 1\n    } else if c {\n        x = 2\n    } else {\n        x = 3\n    }\n    => x\n}\n",
    );
    assert_clean(
        "flow f\n    <- c: bool\n    => i32\n{\n    mut x: i32\n    if c {\n        => 0\n    } else {\n        x = 1\n    }\n    => x\n}\n",
    );
    assert_clean(
        "flow f\n    <- c: bool\n    => i32\n{\n    mut a: i32 <- 1\n    if c {\n        mut b: i32 <- give(a)\n        => b\n    }\n    => a\n}\n",
    );
}

#[test]
fn loops_do_not_make_initialization_definite() {
    assert_message(
        "flow f\n    <- n: i32\n    => i32\n{\n    mut x: i32\n    for i in 0..n {\n        x = i\n    }\n    => x\n}\n",
        "use of uninitialized variable 'x'",
    );
    assert_message(
        "flow f\n    <- c: bool\n    => i32\n{\n    mut x: i32\n    while c {\n        x = 1\n    }\n    => x\n}\n",
        "use of uninitialized variable 'x'",
    );
    assert_clean(
        "flow f\n    <- n: i32\n    => i32\n{\n    mut x: i32 <- 0\n    for i in 0..n {\n        x = i\n    }\n    => x\n}\n",
    );
}

#[test]
fn exclusive_arguments_cannot_alias_other_arguments() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow swap\n    <-> a: Vec2\n    <-> b: Vec2\n{\n}\n\nflow f\n    <-> v: Vec2\n{\n    swap(<-> v, <-> v)\n}\n",
        "cannot pass 'v' as '<->'",
    );
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow both\n    -> a: Vec2\n    <- b: Vec2\n{\n}\n\nflow f\n    <-> v: Vec2\n{\n    both(-> v, v)\n}\n",
        "cannot pass 'v' as '->'",
    );
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow mix\n    <-> x: f64\n    <- y: f64\n{\n}\n\nflow f\n    <-> v: Vec2\n{\n    mix(<-> v.x, v.x)\n}\n",
        "cannot pass 'v' as '<->'",
    );
}

#[test]
fn duplicate_in_arguments_and_disjoint_fields_are_allowed() {
    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow read\n    <- a: Vec2\n    <- b: Vec2\n{\n}\n\nflow f\n    <- v: Vec2\n{\n    read(v, v)\n}\n",
    );
    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow mix\n    <-> x: f64\n    <- y: f64\n{\n}\n\nflow f\n    <-> v: Vec2\n{\n    mix(<-> v.x, v.y)\n}\n",
    );
}

#[test]
fn implicit_composite_copies_are_rejected() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    <- v: Vec2\n    => Vec2\n{\n    mut w: Vec2 <- v\n    => w\n}\n",
        "cannot copy Vec2 implicitly",
    );
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    <- v: Vec2\n    -> w: Vec2\n{\n    w = v\n}\n",
        "cannot copy Vec2 implicitly",
    );
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nshape Pair [\n    a: Vec2\n    b: Vec2\n]\n\nflow f\n    <- v: Vec2\n    => Pair\n{\n    => Pair[ a: v, b: Vec2[ x: 0, y: 0 ] ]\n}\n",
        "cannot copy Vec2 implicitly",
    );
}

#[test]
fn explicit_move_and_copy_allow_composite_transfers() {
    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    <- v: Vec2\n    => Vec2\n{\n    => clone(v)\n}\n",
    );
    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    => Vec2\n{\n    mut v: Vec2 <- Vec2[ x: 1, y: 2 ]\n    => give(v)\n}\n",
    );
}

#[test]
fn returning_a_value_borrowed_from_an_in_parameter_is_rejected() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    <- v: Vec2\n    => Vec2\n{\n    => v\n}\n",
        "cannot return a value borrowed from '<-' parameter 'v'",
    );
    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow f\n    <- v: Vec2\n    => Vec2\n{\n    => clone(v)\n}\n",
    );
}

// ---------------------------------------------------------------------------
// Phase 2: definite return
// ---------------------------------------------------------------------------

#[test]
fn non_void_functions_must_return_on_all_paths() {
    assert_message(
        "flow f\n    <- c: bool\n    => i32\n{\n    if c {\n        => 1\n    }\n}\n",
        "function 'f' must return a value of type i32 on all paths",
    );
    assert_message(
        "flow f\n    <- c: bool\n    => i32\n{\n    if c {\n        => 1\n    } else {\n        mut x: i32 <- 2\n    }\n}\n",
        "function 'f' must return a value of type i32 on all paths",
    );
}

#[test]
fn all_branches_returning_satisfies_definite_return() {
    assert_clean(
        "flow f\n    <- c: bool\n    => i32\n{\n    if c {\n        => 1\n    } else {\n        => 2\n    }\n}\n",
    );
    assert_clean(
        "flow f\n    <- c: bool\n    => i32\n{\n    if c {\n        => 1\n    } else if c {\n        => 2\n    } else {\n        => 3\n    }\n}\n",
    );
    assert_clean("flow f\n    => i32\n{\n    => 1\n}\n");
}

#[test]
fn while_true_with_return_satisfies_definite_return() {
    // `while true` always executes, so a body that always returns satisfies
    // definite return.
    assert_clean("flow f\n    => i32\n{\n    while true {\n        => 1\n    }\n}\n");
    assert_clean(
        "flow f\n    => i32\n{\n    while true {\n        => 1\n    }\n    while true {\n        => 2\n    }\n}\n",
    );
    assert_clean("flow f {\n    while true {\n        =>\n    }\n}\n");
}

#[test]
fn while_true_without_return_is_rejected() {
    assert_message(
        "flow f\n    => i32\n{\n    while true {\n    }\n}\n",
        "function 'f' must return a value of type i32 on all paths",
    );
    assert_message(
        "flow f\n    <- c: bool\n    => i32\n{\n    while c {\n        => 1\n    }\n}\n",
        "function 'f' must return a value of type i32 on all paths",
    );
    assert_message(
        "flow f\n    => i32\n{\n    while false {\n        => 1\n    }\n}\n",
        "function 'f' must return a value of type i32 on all paths",
    );
}

#[test]
fn break_and_continue_inside_loops() {
    assert_clean("flow f\n    => i32\n{\n    while true {\n        break\n    }\n    => 0\n}\n");
    assert_clean(
        "flow f\n    => i32\n{\n    for i in 0..10 {\n        if i == 5 {\n            break\n        }\n    }\n    => 0\n}\n",
    );
    assert_clean(
        "flow f {\n    protect {\n        mut items: [i32]\n        alloc(-> items, i32, 5)\n        for <- item in items {\n            continue\n        }\n    }\n}\n",
    );
}

#[test]
fn break_outside_loop_is_rejected() {
    assert_message(
        "flow f {\n    break\n}\n",
        "'break' is only allowed inside a loop",
    );
    assert_message(
        "flow f {\n    continue\n}\n",
        "'continue' is only allowed inside a loop",
    );
}

#[test]
fn void_functions_may_fall_through() {
    assert_clean("flow f\n    <- c: bool\n{\n    if c {\n        =>\n    }\n}\n");
}

// ---------------------------------------------------------------------------
// Phase 2: cross-function ownership
// ---------------------------------------------------------------------------

#[test]
fn moving_from_an_inout_parameter_consumes_the_callers_value() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow take\n    <-> v: Vec2\n    => Vec2\n{\n    => give(v)\n}\n\nflow main {\n    mut v: Vec2 <- Vec2[ x: 1, y: 2 ]\n    mut w: Vec2 <- take(<-> v)\n    mut z: Vec2 <- give(v)\n}\n",
        "use of moved value 'v'",
    );
}

#[test]
fn reading_and_writing_an_inout_parameter_does_not_consume_it() {
    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow bump\n    <-> v: Vec2\n{\n    v.x += 1\n}\n\nflow main {\n    mut v: Vec2 <- Vec2[ x: 1, y: 2 ]\n    bump(<-> v)\n    mut w: Vec2 <- give(v)\n}\n",
    );
}

#[test]
fn parameter_consumption_propagates_through_calls() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow take\n    <-> v: Vec2\n    => Vec2\n{\n    => give(v)\n}\n\nflow relay\n    <-> v: Vec2\n    => Vec2\n{\n    => take(<-> v)\n}\n\nflow main {\n    mut v: Vec2 <- Vec2[ x: 1, y: 2 ]\n    mut w: Vec2 <- relay(<-> v)\n    mut z: Vec2 <- give(v)\n}\n",
        "use of moved value 'v'",
    );
}

#[test]
fn moving_from_an_out_parameter_consumes_the_callers_value() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow make_then_steal\n    -> v: Vec2\n    => Vec2\n{\n    v = Vec2[ x: 1, y: 2 ]\n    => give(v)\n}\n\nflow main {\n    mut v: Vec2\n    mut w: Vec2 <- make_then_steal(-> v)\n    mut z: Vec2 <- give(v)\n}\n",
        "use of moved value 'v'",
    );
}

#[test]
fn returning_a_composite_place_transfers_ownership() {
    assert_message(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow take\n    <-> v: Vec2\n    => Vec2\n{\n    => v\n}\n\nflow main {\n    mut v: Vec2 <- Vec2[ x: 1, y: 2 ]\n    mut w: Vec2 <- take(<-> v)\n    mut z: Vec2 <- give(v)\n}\n",
        "use of moved value 'v'",
    );

    assert_clean(
        "shape Vec2 [\n    x: f64\n    y: f64\n]\n\nflow make\n    => Vec2\n{\n    mut v: Vec2 <- Vec2[ x: 1, y: 2 ]\n    => v\n}\n\nflow main {\n    mut w: Vec2 <- make()\n}\n",
    );
}

#[test]
fn allocation_taints_follow_a_consumed_inout_argument_into_an_out_argument() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow forward\n    <-> src: [Particle]\n    -> dst: [Particle]\n{\n    dst = give(src)\n}\n\nflow main {\n    mut b: [Particle]\n    protect {\n        mut a: [Particle]\n        alloc(-> a, Particle, 1)\n        forward(<-> a, -> b)\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );

    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow forward\n    <-> src: [Particle]\n    -> dst: [Particle]\n{\n    dst = give(src)\n}\n\nflow main {\n    protect {\n        mut a: [Particle]\n        mut b: [Particle]\n        alloc(-> a, Particle, 1)\n        forward(<-> a, -> b)\n    }\n}\n",
    );
}

#[test]
fn allocation_taints_follow_an_inout_argument_written_by_an_allocating_callee() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    <-> dst: [Particle]\n{\n    alloc(-> dst, Particle, 1)\n}\n\nflow main {\n    mut b: [Particle] <- [Particle:]\n    protect {\n        fill(<-> b)\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );

    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    <-> dst: [Particle]\n{\n    alloc(-> dst, Particle, 1)\n}\n\nflow main {\n    protect {\n        mut b: [Particle] <- [Particle:]\n        fill(<-> b)\n    }\n}\n",
    );
}

#[test]
fn allocation_taints_do_not_follow_scalar_writes_to_an_unrelated_inout_argument() {
    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nshape Vec2 [\n    x: i32\n]\n\nflow mix\n    <-> v: Vec2\n    -> out: [Particle]\n{\n    v.x += 1\n    alloc(-> out, Particle, 1)\n}\n\nflow main {\n    mut v: Vec2 <- Vec2[ x: 0 ]\n    protect {\n        mut out: [Particle]\n        mix(<-> v, -> out)\n    }\n}\n",
    );
}

#[test]
fn allocation_taints_follow_the_result_of_an_allocating_callee() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    => [Particle]\n{\n    mut ps: [Particle]\n    alloc(-> ps, Particle, 1)\n    => ps\n}\n\nflow main {\n    mut b: [Particle] <- [Particle:]\n    protect {\n        b = fill()\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );

    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    => [Particle]\n{\n    mut ps: [Particle]\n    alloc(-> ps, Particle, 1)\n    => ps\n}\n\nflow main {\n    protect {\n        mut b: [Particle] <- [Particle:]\n        b = fill()\n    }\n}\n",
    );
}

#[test]
fn allocation_taints_follow_a_consumed_inout_argument_into_a_composite_result() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow take\n    <-> src: [Particle]\n    => [Particle]\n{\n    => src\n}\n\nflow main {\n    mut b: [Particle]\n    protect {\n        mut a: [Particle]\n        alloc(-> a, Particle, 1)\n        b = take(<-> a)\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );

    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow take\n    <-> src: [Particle]\n    => [Particle]\n{\n    => src\n}\n\nflow main {\n    protect {\n        mut a: [Particle]\n        mut b: [Particle]\n        alloc(-> a, Particle, 1)\n        b = take(<-> a)\n    }\n}\n",
    );
}

// ---------------------------------------------------------------------------
// Block A1: partial moves out of composites
// ---------------------------------------------------------------------------

const A1_PARTIAL_MOVE_SOURCE: &str = r#"shape Pair [
    left: [u64]
    right: u64
]

flow main
    => i32
{
    protect {
        mut p: Pair
        alloc(-> p.left, u64, 1)
        p.left[0] = 7
        p.right = 9
        mut taken: [u64]
        taken = give(p.left)
        print_int(taken[0])
        print_int(p.right)
        alloc(-> p.left, u64, 1)
        p.left[0] = 8
        print_int(p.left[0])
    }
    => 0
}
"#;

#[test]
fn partial_move_of_a_composite_field_leaves_siblings_alive() {
    assert_clean(A1_PARTIAL_MOVE_SOURCE);
}

#[test]
fn moved_composite_field_cannot_be_read_before_reinitialization() {
    let source = r#"shape Pair [
    left: [u64]
    right: u64
]

flow f
    <-> p: Pair
{
    mut taken: [u64] <- give(p.left)
    print_int(p.left.len)
    print_int(taken.len)
    alloc(-> p.left, u64, 1)
}
"#;
    assert_message(source, "use of moved value 'p'");
}

const A1_SWAP_SOURCE: &str = r#"flow swap
    <-> v: [u64]
    <- i: u64
    <- j: u64
{
    tmp: u64 <- give(v[i])
    v[i] = give(v[j])
    v[j] = give(tmp)
}

flow main
    => i32
{
    protect {
        mut xs: [u64]
        alloc(-> xs, u64, 3)
        xs[0] = 1
        xs[1] = 2
        xs[2] = 3
        swap(<-> xs, 0, 2)
        print_int(xs[0])
        print_int(xs[1])
        print_int(xs[2])
    }
    => 0
}
"#;

#[test]
fn giving_scalar_elements_with_runtime_indices_does_not_consume_the_slice() {
    assert_clean(A1_SWAP_SOURCE);
}

#[test]
fn giving_a_composite_element_with_a_runtime_index_poisons_unknown_elements() {
    let source = r#"shape Cell [
    data: [u64]
]

flow steal
    <-> cells: [Cell]
    <- i: u64
{
    mut out: [u64]
    out = give(cells[i].data)
    print_int(out.len)
}

flow main
    => i32
{
    protect {
        mut cells: [Cell]
        alloc(-> cells, Cell, 2)
        alloc(-> cells[0].data, u64, 1)
        alloc(-> cells[1].data, u64, 1)
        steal(<-> cells, 1)
        print_int(cells[0].data.len)
    }
    => 0
}
"#;
    let messages = messages(source);
    assert_eq!(
        messages.len(),
        1,
        "the runtime index should poison every element, got {messages:#?}"
    );
    assert!(messages[0].contains("use of moved value 'cells'"));
}

#[test]
fn giving_a_scalar_field_does_not_kill_the_owner() {
    let source = r#"shape Counter [
    label: [u8]
    value: u64
]

flow take_value
    <-> c: Counter
    => u64
{
    => give(c.value)
}

flow main
    => i32
{
    mut c <- Counter[ label: "x", value: 7 ]
    print_int(take_value(<-> c))
    print_int(c.value)
    => 0
}
"#;
    assert_clean(source);
}

#[test]
fn partial_consumption_through_a_call_only_kills_the_consumed_field() {
    let source = r#"shape Pair [
    left: [u64]
    right: [u64]
]

flow steal
    <-> p: Pair
    -> out: [u64]
{
    out = give(p.left)
}

flow main
    => i32
{
    protect {
        mut p: Pair
        alloc(-> p.left, u64, 1)
        alloc(-> p.right, u64, 1)
        p.right[0] = 5
        mut out: [u64]
        steal(<-> p, -> out)
        print_int(p.right[0])
        print_int(p.left[0])
    }
    => 0
}
"#;
    let messages = messages(source);
    assert_eq!(
        messages.len(),
        1,
        "only the consumed field should be dead, got {messages:#?}"
    );
    assert!(messages[0].contains("use of moved value 'p'"));
}

// ---------------------------------------------------------------------------
// Block A3: lexical read views of partially consumed composites
// ---------------------------------------------------------------------------

const A3_READ_VIEW_SOURCE: &str = r#"shape Pair [
    left: [u8]
    right: u64
]

flow right_only
    <- p: Pair
    => u64
{
    => p.right
}

flow main
    => i32
{
    protect {
        mut p: Pair
        alloc(-> p.left, u8, 1)
        p.right = 7
        taken <- give(p.left)
        print_int(right_only(p))
        print_int(taken[0])
    }
    => 0
}
"#;

#[test]
fn partially_moved_composite_can_be_passed_to_a_field_limited_read_flow() {
    assert_clean(A3_READ_VIEW_SOURCE);
}

#[test]
fn read_flow_touching_a_moved_field_is_still_rejected() {
    let source = r#"shape Pair [
    left: [u8]
    right: u64
]

flow left_len
    <- p: Pair
    => u64
{
    => p.left.len
}

flow main
    => i32
{
    protect {
        mut p: Pair
        alloc(-> p.left, u8, 1)
        p.right = 7
        taken <- give(p.left)
        print_int(left_len(p))
        print_int(taken[0])
    }
    => 0
}
"#;
    assert_message(source, "use of moved value 'p'");
}

#[test]
fn field_limited_read_summary_propagates_through_a_read_only_flow() {
    let source = r#"shape Pair [
    left: [u8]
    right: u64
]

flow right_only
    <- p: Pair
    => u64
{
    => p.right
}

flow relay
    <- p: Pair
    => u64
{
    => right_only(p)
}

flow main
    => i32
{
    protect {
        mut p: Pair
        alloc(-> p.left, u8, 1)
        p.right = 7
        taken <- give(p.left)
        print_int(relay(p))
        print_int(taken[0])
    }
    => 0
}
"#;
    assert_clean(source);
}

#[test]
fn a_read_flow_that_uses_the_whole_value_is_still_rejected_after_a_partial_move() {
    let source = r#"shape Pair [
    left: [u8]
    right: u64
]

flow both_fields
    <- p: Pair
    => u64
{
    mut n: u64 <- p.right
    n += p.left.len
    => n
}

flow main
    => i32
{
    protect {
        mut p: Pair
        alloc(-> p.left, u8, 1)
        p.right = 7
        taken <- give(p.left)
        print_int(both_fields(p))
        print_int(taken[0])
    }
    => 0
}
"#;
    assert_message(source, "use of moved value 'p'");
}

#[test]
fn vec_len_accepts_a_vector_with_a_moved_element() {
    let source = r#"shape Cell [
    value: u64
]

shape Vec [
    data: [Cell]
    len: u64
]

flow size
    <- v: Vec
    => u64
{
    => v.len
}

flow main
    => i32
{
    protect {
        mut v: Vec
        alloc(-> v.data, Cell, 2)
        v.len = 2
        taken <- give(v.data[0])
        print_int(size(v))
        print_int(taken.value)
    }
    => 0
}
"#;
    assert_clean(source);
}

// ---------------------------------------------------------------------------
// Block A4: empty slice literals and writable slice length
// ---------------------------------------------------------------------------

const A4_EMPTY_VEC_SOURCE: &str = r#"shape Vec [
    data: [u64]
    len: u64
]

flow new
    -> v: Vec
{
    v.data = [u64:]
    v.len = 0
}

flow main
    => i32
{
    mut v: Vec
    new(-> v)
    print_int(v.len)
    => 0
}
"#;

#[test]
fn empty_slice_literal_can_initialize_an_out_parameter() {
    assert_clean(A4_EMPTY_VEC_SOURCE);
}

#[test]
fn non_empty_slice_literal_cannot_escape_into_an_out_parameter() {
    let source = A4_EMPTY_VEC_SOURCE.replace("v.data = [u64:]", "v.data = [u64: 1, 2, 3]");
    assert_message(
        &source,
        "slice literal storage escapes the block that created it",
    );
}

#[test]
fn empty_slice_literal_can_be_returned() {
    assert_clean("flow empty\n    => [u64]\n{\n    => [u64:]\n}\n");
}

#[test]
fn non_empty_slice_literal_cannot_be_returned() {
    assert_message(
        "flow make\n    => [u64]\n{\n    => [u64: 1, 2]\n}\n",
        "cannot return a slice literal",
    );
}

#[test]
fn slice_len_can_be_written_through_an_inout_parameter() {
    assert_clean(
        "flow set_len\n    <-> s: [u64]\n{\n    s.len = 2\n}\n\nflow main {\n    protect {\n        mut xs: [u64]\n        alloc(-> xs, u64, 4)\n        set_len(<-> xs)\n    }\n}\n",
    );
}

#[test]
fn slice_len_cannot_be_written_through_a_read_parameter() {
    assert_message(
        "flow set_len\n    <- s: [u64]\n{\n    s.len = 2\n}\n",
        "cannot write to '<-' parameter 's'",
    );
}

// ---------------------------------------------------------------------------
// Block A5: generic constraints
// ---------------------------------------------------------------------------

#[test]
fn eq_bound_accepts_every_type_that_supports_equality() {
    assert_clean(
        r#"mark Color [ Red, Green ]

flow same<T: Eq>
    <- a: T
    <- b: T
    => bool
{
    => a == b
}

flow main
    => i32
{
    red <- Color.Red
    if not same<i32>(1, 2) { => 1 }
    if not same<bool>(true, true) { => 2 }
    if not same<Color>(red, red) { => 3 }
    if not same<[u8]>([u8: 1], [u8: 1]) { => 4 }
    => 0
}
"#,
    );
}

#[test]
fn eq_bound_rejects_a_callback_at_the_call_site() {
    assert_message(
        r#"extern flow apply_cb
    <- cb: callback
    <- a: i32
    <- b: i32
    => i32

flow same<T: Eq>
    <- a: T
    <- b: T
    => bool
{
    => a == b
}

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
    cb <- callback(add)
    if same<callback>(cb, cb) { => 1 }
    => 0
}
"#,
        "does not satisfy the 'Eq' bound",
    );
}

#[test]
fn copy_bound_rejects_a_shape_at_the_call_site() {
    assert_message(
        r#"shape Point [
    x: i32
]

flow identity<T: Copy>
    <- value: T
    => T
{
    => value
}

flow main
    => i32
{
    p <- Point[ x: 1 ]
    taken <- identity<Point>(p)
    => 0
}
"#,
        "does not satisfy the 'Copy' bound",
    );
}

#[test]
fn copy_bound_rejects_a_slice_at_the_call_site() {
    assert_message(
        r#"flow identity<T: Copy>
    <- value: T
    => T
{
    => value
}

flow main
    => i32
{
    taken <- identity<[i32]>([i32: 1])
    => 0
}
"#,
        "does not satisfy the 'Copy' bound",
    );
}

#[test]
fn copy_bound_accepts_scalars_marks_opaques_and_cstr() {
    assert_clean(
        r#"mark Color [ Red, Green ]
opaque Handle
extern flow make_handle
    => Handle
extern flow title
    <- text: cstr
    => i32

flow identity<T: Copy>
    <- value: T
    => T
{
    => value
}

flow main
    => i32
{
    protect {
        green <- Color.Green
        handle <- make_handle()
        if identity<i32>(7) != 7 { => 1 }
        if identity<Color>(green) != green { => 2 }
        taken <- identity<Handle>(handle)
        if title(identity<cstr>("hello")) == 0 { => 3 }
        => 0
    }
}
"#,
    );
}

#[test]
fn clone_bound_accepts_types_containing_slices() {
    assert_clean(
        r#"shape Row [
    cells: [u8]
]

flow copy_row<T: Clone>
    <- value: T
    => T
{
    => clone(value)
}

flow main
    => i32
{
    protect {
        mut row: Row
        alloc(-> row.cells, u8, 2)
        row.cells[0] = 1
        made <- copy_row<Row>(row)
        if made.cells.len != 2 { => 1 }
    }
    => 0
}
"#,
    );
}

#[test]
fn shape_bounds_are_checked_at_instantiation() {
    assert_message(
        r#"shape Point [
    x: i32
]

shape Box<T: Copy> [
    value: T
]

flow main
    => i32
{
    boxed <- Box<Point>[ value: Point[ x: 1 ] ]
    => 0
}
"#,
        "does not satisfy the 'Copy' bound",
    );
}

#[test]
fn nested_generic_types_use_the_structural_comparison_rule() {
    let source = r#"shape Vec<T> [
    data: [T]
]

flow same<T: Eq>
    <- a: T
    <- b: T
    => bool
{
    => a == b
}
"#;
    assert_clean(&format!(
        "{source}\nflow main\n    => i32\n{{\n    a <- Vec<i32>[ data: [i32:] ]\n    b <- Vec<i32>[ data: [i32:] ]\n    if same<Vec<i32>>(a, b) {{ => 1 }}\n    => 0\n}}\n"
    ));
    assert_message(
        &format!(
            "{source}\nflow main\n    => i32\n{{\n    a <- Vec<callback>[ data: [callback:] ]\n    b <- Vec<callback>[ data: [callback:] ]\n    if same<Vec<callback>>(a, b) {{ => 1 }}\n    => 0\n}}\n"
        ),
        "cannot compare Vec<callback> with Vec<callback>",
    );
}

// ---------------------------------------------------------------------------
// Phase 2: protect regions and alloc escape
// ---------------------------------------------------------------------------

#[test]
fn alloc_inside_protect_is_allowed() {
    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow main {\n    protect {\n        mut ps: [Particle]\n        alloc(-> ps, Particle, 3)\n        ps[0].mass = 1.0\n    }\n}\n",
    );
}

#[test]
fn alloc_outside_protect_in_an_entry_function_is_rejected() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow main {\n    mut ps: [Particle]\n    alloc(-> ps, Particle, 3)\n}\n",
        "function 'main' can allocate outside a 'protect' block",
    );
}

#[test]
fn an_uncalled_hidden_allocator_may_rely_on_a_caller_protect() {
    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    -> ps: [Particle]\n{\n    alloc(-> ps, Particle, 3)\n}\n\nflow main {\n}\n",
    );
}

#[test]
fn an_uncalled_visible_allocator_may_rely_on_a_caller_protect() {
    // Exported library allocators are called from Loi under a caller's
    // `protect`. An uncalled flow cannot run without such a caller, so it is
    // not an entry point regardless of visibility.
    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nopen flow fill\n    -> ps: [Particle]\n{\n    alloc(-> ps, Particle, 3)\n}\n\nflow main {\n}\n",
    );
}

#[test]
fn an_uncalled_allocator_with_default_visibility_is_not_an_entry() {
    // A function with no visibility keyword is `sealed` by default (spec
    // question 3), but visibility no longer decides entry status. An uncalled
    // allocator may rely on a caller's `protect`; `main` cannot.
    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    -> ps: [Particle]\n{\n    alloc(-> ps, Particle, 3)\n}\n\nflow main {\n}\n",
    );

    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nopen flow fill\n    -> ps: [Particle]\n{\n    alloc(-> ps, Particle, 3)\n}\n\nflow main {\n}\n",
    );
}

#[test]
fn calling_an_open_allocator_without_a_protect_is_rejected() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nopen flow fill\n    -> ps: [Particle]\n{\n    alloc(-> ps, Particle, 3)\n}\n\nflow main {\n    mut ps: [Particle]\n    fill(-> ps)\n}\n",
        "function 'main' can allocate outside a 'protect' block",
    );
}

#[test]
fn protect_local_allocation_cannot_escape_to_an_outer_variable() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow main {\n    mut ps: [Particle]\n    protect {\n        alloc(-> ps, Particle, 3)\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
}

#[test]
fn protect_local_allocation_cannot_be_returned() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow make\n    => [Particle]\n{\n    protect {\n        mut ps: [Particle]\n        alloc(-> ps, Particle, 3)\n        => ps\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
}

#[test]
fn a_callee_may_allocate_under_the_callers_protect() {
    assert_clean(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    -> ps: [Particle]\n    <- n: i32\n{\n    alloc(-> ps, Particle, n)\n}\n\nflow main {\n    protect {\n        mut ps: [Particle]\n        fill(-> ps, 3)\n        ps[0].mass = 1.0\n    }\n}\n",
    );
}

#[test]
fn calling_an_allocator_without_a_protect_is_rejected() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    -> ps: [Particle]\n{\n    alloc(-> ps, Particle, 3)\n}\n\nflow main {\n    mut ps: [Particle]\n    fill(-> ps)\n}\n",
        "function 'main' can allocate outside a 'protect' block",
    );
}

#[test]
fn an_allocator_called_under_protect_cannot_write_to_outer_storage() {
    assert_message(
        "shape Particle [\n    mass: f64\n]\n\nflow fill\n    -> ps: [Particle]\n{\n    alloc(-> ps, Particle, 3)\n}\n\nflow main {\n    mut ps: [Particle]\n    protect {\n        fill(-> ps)\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
}

#[test]
fn nested_protect_regions_cannot_escape_outward() {
    assert_message(
        "flow main {\n    protect {\n        mut outer: [i32]\n        alloc(-> outer, i32, 1)\n        protect {\n            mut inner: [i32]\n            alloc(-> inner, i32, 1)\n            outer = give(inner)\n        }\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );

    assert_clean(
        "flow main {\n    protect {\n        mut outer: [i32]\n        alloc(-> outer, i32, 1)\n        protect {\n            mut inner: [i32]\n            inner = give(outer)\n        }\n    }\n}\n",
    );
}

#[test]
fn len_and_member_len_are_u64() {
    assert_clean(
        "flow f\n    <- xs: [i32]\n    => u64\n{\n    => len(xs)\n}\n\nflow g\n    <- xs: [i32]\n    => u64\n{\n    => xs.len\n}\n\nflow h\n    <- text: [u8]\n    => u64\n{\n    => text.len\n}\n",
    );

    assert_message(
        "flow f\n    => u64\n{\n    => len(1)\n}\n",
        "len expects a slice",
    );
    assert_message(
        "flow f\n    => u64\n{\n    => len()\n}\n",
        "len expects 1 argument",
    );
    assert_message(
        "flow f\n    => u64\n{\n    => 1.len\n}\n",
        "cannot access field 'len' on type integer literal",
    );
}

#[test]
fn intrinsic_names_are_reserved() {
    assert_message(
        "flow len\n    <- xs: [i32]\n    => u64\n{\n    => 0\n}\n",
        "intrinsic 'len' cannot be redeclared",
    );
    assert_message(
        "flow print\n    <- text: [u8]\n{\n}\n",
        "intrinsic 'print' cannot be redeclared",
    );
}

#[test]
fn string_literals_are_byte_slices() {
    assert_clean(
        "flow f\n    => [u8]\n{\n    => \"hello\"\n}\n\nflow g\n    <- text: [u8]\n    => u64\n{\n    => text.len\n}\n",
    );
}

#[test]
fn slice_literals_infer_and_check_element_types() {
    assert_clean(
        "flow f\n    => i32\n{\n    explicit: [i32] <- [i32: 1, 2, 3]\n    inferred <- [10, 20, 30]\n    => explicit[0] + inferred[2]\n}\n",
    );

    assert_message("flow f {\n    xs <- [1, true]\n}\n", "incompatible types");
    assert_clean("flow f\n    => u64\n{\n    xs: [i32] <- [i32:]\n    => xs.len\n}\n");
    assert_message(
        "flow f {\n    xs: [i32] <- [u8: 1]\n}\n",
        "cannot initialize",
    );
}

#[test]
fn returning_a_slice_literal_is_rejected() {
    assert_message(
        "flow f\n    => [i32]\n{\n    => [1, 2]\n}\n",
        "cannot return a slice literal",
    );
}

#[test]
fn globals_are_checked_and_must_be_constant() {
    assert_clean(
        "LIMIT: i32 <- 3\n\nGREETING: [u8] <- \"hi\"\n\nmut counter: u64 <- 0\n\nflow limit\n    => i32\n{\n    => LIMIT\n}\n",
    );

    assert_message("A <- 1\n\nA <- 2\n", "duplicate global 'A'");
    assert_message(
        "flow A\n    => i32\n{\n    => 1\n}\n\nA <- 2\n",
        "conflicts with a function",
    );
    assert_message(
        "A <- 2\n\nflow A\n    => i32\n{\n    => 1\n}\n",
        "conflicts with a global",
    );
    assert_message(
        "flow value\n    => i32\n{\n    => 1\n}\n\nA <- value()\n",
        "must be a compile-time constant",
    );
    assert_clean("shape Vec2 [\n    x: i32\n    y: i32\n]\n\norigin <- Vec2[ x: 0, y: 0 ]\n");
    assert_clean("xs <- [i32: 1, 2]\n");
    assert_message(
        "DEFAULT: i32 <- 1\n\nshape I [\n    x: i32 = DEFAULT\n]\n",
        "unknown variable 'DEFAULT'",
    );
}

#[test]
fn give_of_a_global_is_rejected() {
    let messages = messages(
        "SAMPLE: [i32] <- [i32: 1, 2, 3]\n\nflow reader\n    => i32\n{\n    mut i: u64 <- 0\n    => SAMPLE[i]\n}\n\nflow poke\n    <- n: i32\n    => i32\n{\n    mut s <- give(SAMPLE)\n    s[0] = 99\n    => 0\n}\n\nopen flow main\n    => i32\n{\n    mut ignore <- poke(1)\n    => reader()\n}\n",
    );
    assert!(
        messages.iter().any(|message| {
            message.contains("cannot give from global 'SAMPLE'") && message.contains("clone")
        }),
        "expected a global-give diagnostic suggesting clone, got {messages:#?}"
    );
    assert!(
        !messages
            .iter()
            .any(|message| message.contains("use of moved value 'SAMPLE'")),
        "global move state must not leak between functions, got {messages:#?}"
    );
}

#[test]
fn give_of_a_string_global_is_rejected() {
    assert_message(
        "NAME: [u8] <- \"hi\"\n\nflow main\n    => i32\n{\n    mut name <- give(NAME)\n    => name.len as i32\n}\n",
        "cannot give from global 'NAME'; use clone(...)",
    );
}

#[test]
fn give_of_a_global_field_or_element_is_rejected() {
    assert_message(
        "shape Vec2 [\n    x: i32\n    y: i32\n]\n\nPOINT: Vec2 <- Vec2[ x: 1, y: 2 ]\n\nflow main\n    => i32\n{\n    mut x <- give(POINT.x)\n    => x\n}\n",
        "cannot give from global 'POINT'",
    );
    assert_message(
        "SAMPLE: [i32] <- [i32: 1, 2, 3]\n\nflow main\n    => i32\n{\n    mut x <- give(SAMPLE[0])\n    => x\n}\n",
        "cannot give from global 'SAMPLE'",
    );
    assert_message(
        "NAME: [u8] <- \"hi\"\n\nflow main\n    => i32\n{\n    mut name <- give(NAME)\n    => name.len as i32\n}\n",
        "cannot give from global 'NAME'",
    );
}

#[test]
fn global_moved_state_is_per_function_body_and_order_independent() {
    let poke_before_reader = "SAMPLE: [i32] <- [i32: 1, 2, 3]\n\nflow poke\n    => i32\n{\n    mut s <- give(SAMPLE)\n    s[0] = 99\n    => 0\n}\n\nflow reader\n    => i32\n{\n    mut i: u64 <- 0\n    => SAMPLE[i]\n}\n\nflow main\n    => i32\n{\n    mut ignore <- poke()\n    => reader()\n}\n";
    let reader_before_poke = "SAMPLE: [i32] <- [i32: 1, 2, 3]\n\nflow reader\n    => i32\n{\n    mut i: u64 <- 0\n    => SAMPLE[i]\n}\n\nflow poke\n    => i32\n{\n    mut s <- give(SAMPLE)\n    s[0] = 99\n    => 0\n}\n\nflow main\n    => i32\n{\n    mut ignore <- poke()\n    => reader()\n}\n";

    for source in [poke_before_reader, reader_before_poke] {
        let messages = messages(source);
        assert!(
            messages
                .iter()
                .any(|message| message.contains("cannot give from global 'SAMPLE'")),
            "expected the global-give error regardless of declaration order, got {messages:#?}"
        );
        assert!(
            !messages
                .iter()
                .any(|message| message.contains("use of moved value 'SAMPLE'")),
            "a move in one function must not affect another function, got {messages:#?}"
        );
    }
}

#[test]
fn clone_and_reads_of_globals_still_work() {
    assert_clean(
        "shape Vec2 [\n    x: i32\n    y: i32\n]\n\nORIGIN: Vec2 <- Vec2[ x: 0, y: 0 ]\nLIMIT: i32 <- 3\nNAME: [u8] <- \"hi\"\n\nflow main\n    => i32\n{\n    mut p <- clone(ORIGIN)\n    => p.x + LIMIT + NAME.len as i32\n}\n",
    );
}

#[test]
fn accepts_opaque_handles_extern_flows_and_cstr_literals() {
    assert_clean(
        "opaque Handle\n\n\
         extern flow make\n\
             <- x: i32\n\
             => Handle\n\n\
         extern flow take\n\
             <- h: Handle\n\n\
         extern flow title\n\
             <- text: cstr\n\
             => i32\n\n\
         flow use\n\
             => i32\n\
         {\n\
             protect {\n\
                 mut h: Handle\n\
                 h = make(1)\n\
                 take(h)\n\
                 => title(\"hello\")\n\
             }\n\
         }\n",
    );
}

#[test]
fn cstr_requires_a_string_literal() {
    assert_message(
        "extern flow title\n\
             <- text: cstr\n\
             => i32\n\n\
         flow use\n\
             <- text: [u8]\n\
             => i32\n\
         {\n\
             => title(text)\n\
         }\n",
        "argument 'text' has type [u8], expected cstr",
    );
}

#[test]
fn opaque_names_cannot_collide_with_other_declarations() {
    assert_message("opaque Same\nopaque Same\n", "duplicate type 'Same'");
    assert_message(
        "opaque Same\nshape Same [ x: i32 ]\n",
        "duplicate type 'Same'",
    );
    assert_message(
        "opaque Same\nflow Same {\n}\n",
        "conflicts with an opaque type",
    );
}

#[test]
fn structural_equality_covers_shapes_choices_and_slices() {
    assert_clean(
        "shape Vec2 [\n    x: i32\n    y: i32\n]\nchoice Maybe [\n    None: bool\n    Some: i32\n]\n\nflow same_shape\n    <- a: Vec2\n    <- b: Vec2\n    => bool\n{\n    => a == b\n}\n\nflow same_choice\n    <- a: Maybe\n    <- b: Maybe\n    => bool\n{\n    => a != b\n}\n\nflow same_slice\n    <- a: [i32]\n    <- b: [i32]\n    => bool\n{\n    => a == b\n}\n\nflow same_bytes\n    <- a: [u8]\n    <- b: [u8]\n    => bool\n{\n    => a == b\n}\n",
    );
}

#[test]
fn disjoint_constant_indices_do_not_alias() {
    assert_clean(
        "flow pair\n    -> a: i32\n    -> b: i32\n{\n    a = 1\n    b = 2\n}\n\nflow f\n    -> xs: [i32]\n{\n    alloc(-> xs, i32, 2)\n    pair(-> xs[0], -> xs[1])\n}\n",
    );

    assert_message(
        "flow pair\n    -> a: i32\n    -> b: i32\n{\n    a = 1\n    b = 2\n}\n\nflow f\n    -> xs: [i32]\n{\n    alloc(-> xs, i32, 2)\n    pair(-> xs[0], -> xs[0])\n}\n",
        "cannot pass 'xs' as '->'",
    );
}

#[test]
fn slice_literal_cannot_escape_the_block_that_created_it() {
    assert_message(
        "open flow main => i32 {\n    mut outer: [i32]\n    if true {\n        outer = [7, 8, 9]\n    } else {\n        outer = [1, 2, 3]\n    }\n    mut i: u64 <- 1\n    => outer[i]\n}\n",
        "slice literal storage escapes the block",
    );

    assert_message(
        "shape Bag [\n    items: [i32]\n]\n\nflow main {\n    mut bag: Bag\n    if true {\n        bag = Bag[ items: [1, 2] ]\n    } else {\n        bag = Bag[ items: [3, 4] ]\n    }\n}\n",
        "slice literal storage escapes the block",
    );
}

#[test]
fn returning_a_slice_literal_through_a_local_is_rejected() {
    assert_message(
        "flow f\n    => [i32]\n{\n    xs <- [1, 2]\n    => xs\n}\n",
        "cannot return a slice literal",
    );
}

#[test]
fn slice_literals_are_safe_within_their_block() {
    assert_clean(
        "flow first\n    <- xs: [i32]\n    => i32\n{\n    => xs[0]\n}\n\nflow main\n    => i32\n{\n    xs <- [1, 2, 3]\n    shape_local <- Bag[ items: [4, 5] ]\n    => first(xs) + shape_local.items[1]\n}\n\nshape Bag [\n    items: [i32]\n]\n",
    );

    assert_clean(
        "flow take\n    <- xs: [i32]\n    => i32\n{\n    => xs[0]\n}\n\nflow main\n    => i32\n{\n    => take([1, 2, 3])\n}\n",
    );
}

#[test]
fn bitwise_and_shift_operators_type_check() {
    assert_clean(
        "flow hash\n    <- x: u32\n    => u32\n{\n    => ((x << 5) ^ (x >> 3)) & 0xFFFF | 1\n}\n\nflow flags\n    <- a: u8\n    => u8\n{\n    => ~a & 0x0F\n}\n\nflow main {\n    mut x: i32 <- 3\n    x <<= 2\n    x |= 1\n    x &= 7\n    x ^= 2\n    x %= 5\n}\n",
    );

    assert_message(
        "flow f\n    <- x: f64\n    => i32\n{\n    => x & 1\n}\n",
        "bitwise operator requires integer operands",
    );
    assert_message(
        "flow f\n    => f64\n{\n    => 1.0 << 2\n}\n",
        "shift requires integer operands",
    );
    assert_message(
        "flow f\n    <- x: i32\n    => i32\n{\n    => x << 32\n}\n",
        "shift count 32 is out of range for i32",
    );
    assert_message(
        "flow f\n    <- x: i32\n    => i32\n{\n    => x >> -1\n}\n",
        "shift count -1 is out of range for i32",
    );
    assert_message(
        "flow f\n    <- x: f64\n    => f64\n{\n    => ~x\n}\n",
        "'~' requires an integer operand",
    );
    assert_message(
        "flow f {\n    mut x: f64 <- 1.0\n    x %= 2.0\n}\n",
        "compound assignment requires an integer target",
    );
}

#[test]
fn file_and_stdin_intrinsics_have_checked_signatures() {
    assert_clean(
        "flow load\n    <- path: [u8]\n    => i32\n{\n    protect {\n        mut data: [u8] <- read_file(<- path)\n        => data.len as i32\n    }\n}\n\nflow save\n    <- path: [u8]\n    <- data: [u8]\n    => bool\n{\n    => write_file(<- path, <- data)\n}\n\nflow main {\n    protect {\n        mut input: [u8] <- read_stdin()\n        mut line: [u8] <- read_line()\n        if line.len > 0 {\n            input = give(line)\n        }\n        let_saved: bool <- save(<- \"out.bin\", <- input)\n    }\n    print_int(255 as u64)\n    print_float(1.5)\n}\n",
    );

    assert_message(
        "flow main {\n    mut data: [u8] <- read_file(<- \"x\")\n}\n",
        "function 'main' can allocate outside a 'protect' block",
    );
    assert_message(
        "flow main {\n    mut data: [u8]\n    protect {\n        data = read_file(<- \"x\")\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
    assert_message(
        "flow main {\n    mut line: [u8]\n    protect {\n        line = read_line()\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
    assert_message(
        "flow main {\n    print_int(1.0)\n}\n",
        "print_int expects an integer",
    );
    assert_message(
        "flow main {\n    print_float(1)\n}\n",
        "print_float expects a float",
    );
    assert_message(
        "flow main {\n    mut ok: i32 <- write_file(<- \"x\", <- \"y\")\n}\n",
        "cannot initialize 'ok' of type i32 with bool",
    );
    assert_message(
        "flow main {\n    mut input: [u8]\n    protect {\n        input = read_stdin()\n    }\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
}

#[test]
fn generics_are_monomorphized_before_checking() {
    assert_clean(
        "shape Vec<T> [\n    data: [T]\n    len: u64\n]\n\nflow set_at<T>\n    <-> xs: Vec<T>\n    <- index: u64\n    <- value: T\n{\n    xs.data[index] = value\n}\n\nflow main\n    => i32\n{\n    mut v <- Vec<i32>[ data: [i32: 1, 2], len: 2 ]\n    set_at<i32>(<-> v, 0, 9)\n    => 0\n}\n",
    );
    assert_clean(
        "shape Pair<T, U> [\n    first: T\n    second: U\n]\n\nflow main\n    => i32\n{\n    p <- Pair<i32, bool>[ first: 1, second: true ]\n    => p.first\n}\n",
    );
}

#[test]
fn generic_choice_example_type_checks() {
    assert_clean(include_str!("../examples/generic_choice.loi"));
}

#[test]
fn generic_choices_are_monomorphized_before_checking() {
    assert_clean(
        "choice Boxed<T> { Value: T }\n\nflow get<T>\n    <- b: Boxed<T>\n    => T\n{\n    => b.Value\n}\n\nflow main\n    => i32\n{\n    b: Boxed<i32> <- Boxed<i32>.Value(7)\n    if b is Boxed<i32>.Value {\n        => get<i32>(b)\n    }\n    => 0\n}\n",
    );
    assert_clean(
        "choice Pair<T, E> { First: T, Second: E }\n\nshape Holder {\n    pair: Pair<i32, bool>\n}\n\nflow pick\n    <- h: Holder\n    => i32\n{\n    if h.pair is Pair<i32, bool>.First {\n        => h.pair.First\n    }\n    => 0\n}\n\nflow main\n    => i32\n{\n    h <- Holder[ pair: Pair<i32, bool>.Second(true) ]\n    => pick(h)\n}\n",
    );

    assert_message(
        "choice Boxed<T> { Value: T }\n\nflow main\n    => i32\n{\n    b <- Boxed<i32, bool>.Value(1)\n    => 0\n}\n",
        "choice 'Boxed' expects 1 type argument(s), found 2",
    );
    assert_message(
        "choice Box<T> { Value: T }\n\nchoice Box__i32 { Value: i32 }\n\nflow main\n    => i32\n{\n    b <- Box<i32>.Value(1)\n    => 0\n}\n",
        "generated name 'Box__i32' for choice 'Box<i32>' collides with an existing declaration named 'Box__i32'",
    );
}

#[test]
fn payload_free_choice_variants_are_values() {
    assert_clean(
        "choice Cor { Vermelho, Azul }\n\nflow main\n    => i32\n{\n    mut c: Cor <- Cor.Vermelho\n    if c is Cor.Vermelho {\n        c = Cor.Azul\n    }\n    if c == Cor.Azul {\n        => 0\n    }\n    => 1\n}\n",
    );
    assert_clean(
        "choice Option<T> { Some: T, None }\n\nflow unwrap_or<T>\n    <- value: Option<T>\n    <- fallback: T\n    => T\n{\n    if value is Option<T>.Some {\n        => value.Some\n    }\n    => fallback\n}\n\nflow main\n    => i32\n{\n    empty: Option<i32> <- Option<i32>.None\n    full <- Option<i32>.Some(7)\n    if empty is Option<i32>.None and full is Option<i32>.Some {\n        => unwrap_or<i32>(full, 0)\n    }\n    => 0\n}\n",
    );
}

#[test]
fn payload_free_choice_variant_misuse_is_rejected() {
    assert_message(
        "choice R { None }\nflow main {\n    r <- R.None()\n}\n",
        "choice variant 'R.None' has no payload; write 'R.None' as a value",
    );
    assert_message(
        "choice R { None }\nflow main {\n    r <- R.None\n    print_int(r.None)\n}\n",
        "choice variant 'R.None' has no payload",
    );
    assert_message(
        "choice R { None }\nflow main {\n    r <- R.Missing\n}\n",
        "choice 'R' has no variant 'Missing'",
    );
    assert_message(
        "choice R { None, None: i32 }\n",
        "duplicate variant 'None' in choice 'R'",
    );
}

#[test]
fn generic_instantiation_requires_explicit_type_arguments() {
    assert_message(
        "shape Vec<T> [\n    data: [T]\n]\n\nG: Vec <- Vec[]\n",
        "requires explicit type arguments",
    );
    assert_message(
        "flow identity<T>\n    <- x: T\n    => T\n{\n    => x\n}\n\nflow main\n    => i32\n{\n    => identity(1)\n}\n",
        "requires explicit type arguments",
    );
}

#[test]
fn generic_type_argument_counts_are_checked() {
    assert_message(
        "shape Pair<T, U> [\n    first: T\n    second: U\n]\n\nflow main\n    => i32\n{\n    p <- Pair<i32>[ first: 1, second: 2 ]\n    => p.first\n}\n",
        "expects 2 type argument(s), found 1",
    );
    assert_message(
        "flow identity<T>\n    <- x: T\n    => T\n{\n    => x\n}\n\nflow main\n    => i32\n{\n    => identity<i32, bool>(1)\n}\n",
        "expects 1 type argument(s), found 2",
    );
}

#[test]
fn comptime_flows_are_pure() {
    assert_clean(
        "comptime flow double\n    <- x: i32\n    => i32\n{\n    => x * 2\n}\n\nflow main\n    => i32\n{\n    => comptime double(21)\n}\n",
    );
    assert_message(
        "comptime flow bad\n    => i32\n{\n    mut xs: [i32]\n    alloc(-> xs, i32, 3)\n    => 0\n}\n",
        "'alloc' is not allowed in a comptime flow",
    );
    assert_message(
        "comptime flow bad\n    => i32\n{\n    protect {\n        => 1\n    }\n    => 0\n}\n",
        "'protect' is not allowed in a comptime flow",
    );
    assert_message(
        "flow helper\n    => i32\n{\n    => 1\n}\n\ncomptime flow bad\n    => i32\n{\n    => helper()\n}\n",
        "flow 'helper' is not declared 'comptime'",
    );
    assert_message(
        "mut G: i32 <- 0\n\ncomptime flow bad\n    => i32\n{\n    G = 1\n    => G\n}\n",
        "a comptime flow cannot mutate a global",
    );
}

#[test]
fn comptime_protect_flows_reject_escaping_allocations() {
    assert_message(
        "comptime protect flow generate\n    => [i32]\n{\n    mut xs: [i32] <- [i32: 0, 0]\n    alloc(-> xs, i32, 2)\n    => xs\n}\n\nflow main\n    => i32\n{\n    mut out: [i32] <- [i32: 0, 0]\n    protect {\n        out = generate()\n    }\n    => out[0]\n}\n",
        "value allocated inside 'protect' escapes the block",
    );
}

#[test]
fn comptime_protect_arena_has_a_memory_limit() {
    assert_message(
        "comptime protect flow generate\n    <- n: i32\n    => i32\n{\n    mut xs: [i32] <- [i32: 0]\n    alloc(-> xs, i32, n)\n    => 0\n}\n\nG: i32 <- comptime generate(1000001)\n",
        "comptime protect arena exceeded its memory limit",
    );
}

#[test]
fn comptime_protect_flows_allow_a_temporary_arena() {
    assert_clean(
        "comptime protect flow generate\n    <- n: i32\n    => i32\n{\n    mut r: i32 <- 0\n    protect {\n        mut xs: [i32] <- [i32: 0, 0, 0, 0]\n        alloc(-> xs, i32, n)\n        r = 7\n    }\n    unsafe {\n    }\n    => r\n}\n\nG: i32 <- comptime generate(4)\n",
    );
    assert_message(
        "comptime flow bad\n    => i32\n{\n    mut xs: [i32] <- [i32: 0, 0]\n    alloc(-> xs, i32, 2)\n    => 0\n}\n",
        "'alloc' is not allowed in a comptime flow",
    );
}

#[test]
fn comptime_expressions_must_be_constant() {
    assert_message(
        "G: i32 <- comptime read_file(\"x\")\n",
        "I/O is not allowed in a comptime expression",
    );
    assert_message(
        "flow main\n    => i32\n{\n    x <- 1\n    => comptime x\n}\n",
        "not a compile-time constant",
    );
}

#[test]
fn globals_accept_any_constant_shape() {
    assert_clean(
        "shape Color [\n    r: u8\n    g: u8\n    b: u8\n    a: u8\n]\n\nshape Vec2 [\n    x: f64\n    y: f64\n]\n\nshape Scene [\n    color: Color\n    points: [Vec2]\n    name: [u8]\n]\n\nGREEN: Color <- Color[ r: 0, g: 255, b: 0, a: 255 ]\n\nORIGIN <- Vec2[ x: 0.0, y: 0.0 ]\n\nSCENE: Scene <- Scene[ color: Color[ r: 0, g: 255, b: 0, a: 255 ], points: [Vec2: Vec2[ x: 0.0, y: 0.0 ]], name: \"scene\" ]\n",
    );
}

#[test]
fn comptime_flows_can_initialize_globals() {
    assert_clean(
        "comptime flow triple\n    <- x: i32\n    => i32\n{\n    => x * 3\n}\n\nLIMIT: i32 <- comptime triple(7)\n",
    );
    assert_message(
        "flow triple\n    <- x: i32\n    => i32\n{\n    => x * 3\n}\n\nLIMIT: i32 <- triple(7)\n",
        "must be a compile-time constant",
    );
}

#[test]
fn comptime_overflow_is_diagnosed_like_a_runtime_trap() {
    assert_message(
        "LIMIT: i32 <- comptime 2147483647 + 1\n\nflow main\n    => i32\n{\n    => LIMIT\n}\n",
        "integer overflow in comptime expression",
    );
    assert_message(
        "comptime flow bump\n    <- x: i32\n    => i32\n{\n    => x + 1\n}\n\nLIMIT: i32 <- comptime bump(2147483647)\n\nflow main\n    => i32\n{\n    => LIMIT\n}\n",
        "integer overflow in comptime expression",
    );
    assert_message(
        "LIMIT: i8 <- comptime -127 - 2\n\nflow main\n    => i32\n{\n    => LIMIT as i32\n}\n",
        "integer overflow in comptime expression",
    );
}

#[test]
fn comptime_explicit_casts_still_truncate() {
    assert_clean(
        "TINY: i8 <- comptime 300 as i8\n\nflow main\n    => i32\n{\n    => TINY as i32\n}\n",
    );
}

#[test]
fn comptime_equality_compares_slices_shapes_and_mark_choices_structurally() {
    assert_clean(
        "shape Point [ x: i32, y: i32 ]\nopen mark Mode [ Fast, Safe ]\nopen choice Result [ Ok: i32, Err: i32 ]\n\nSAME_POINT: bool <- comptime Point[ x: 1, y: 2 ] == Point[ x: 1, y: 2 ]\nDIFF_POINT: bool <- comptime Point[ x: 1, y: 2 ] != Point[ x: 2, y: 1 ]\nSAME_SLICE: bool <- comptime [i32: 1, 2] == [i32: 1, 2]\nDIFF_SLICE: bool <- comptime [i32: 1, 2] != [i32: 2, 1]\nSAME_MARK: bool <- comptime Mode.Fast == Mode.Fast\nDIFF_MARK: bool <- comptime Mode.Fast != Mode.Safe\nSAME_CHOICE: bool <- comptime Result.Ok(7) == Result.Ok(7)\nDIFF_CHOICE: bool <- comptime Result.Ok(7) != Result.Ok(8)\n\nflow main\n    => i32\n{\n    if SAME_POINT and DIFF_POINT and SAME_SLICE and DIFF_SLICE and SAME_MARK and DIFF_MARK and SAME_CHOICE and DIFF_CHOICE {\n        => 0\n    }\n    => 1\n}\n",
    );
}

#[test]
fn comptime_structural_ordering_allows_composite_values() {
    assert_clean(
        "shape Point [ x: i32, y: i32 ]\n\nA: bool <- comptime Point[ x: 1, y: 2 ] < Point[ x: 2, y: 1 ]\nB: bool <- comptime Point[ x: 1, y: 2 ] <= Point[ x: 1, y: 2 ]\nC: bool <- comptime Point[ x: 2, y: 1 ] > Point[ x: 1, y: 2 ]\nD: bool <- comptime Point[ x: 1, y: 2 ] >= Point[ x: 1, y: 2 ]\n\nflow main\n    => i32\n{\n    if A and B and C and D {\n        => 0\n    }\n    => 1\n}\n",
    );
}

#[test]
fn comptime_unsigned_arithmetic_wraps_at_its_width() {
    assert_clean(
        "U: u8 <- comptime 250 + 10\nV: u8 <- comptime 255 - 255\nW: u8 <- comptime 200 as u8\n\nflow main\n    => i32\n{\n    => U as i32 + V as i32 + W as i32\n}\n",
    );
    assert_message(
        "SHIFT: u8 <- comptime 1 << 8\n\nflow main\n    => i32\n{\n    => SHIFT as i32\n}\n",
        "shift count is out of range",
    );
}

#[test]
fn recursive_generic_instantiation_reports_a_depth_limit() {
    let messages = messages(
        "shape Vec<T> [\n    data: [T]\n    len: u64\n]\n\nflow f<T>\n    <- x: T\n    => i32\n{\n    empty <- Vec<T>[ data: [T:], len: 0 ]\n    => f<Vec<T>>(empty)\n}\n\nflow main\n    => i32\n{\n    => f<i32>(1)\n}\n",
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("depth limit")),
        "expected a depth-limit diagnostic, got {messages:#?}"
    );
    assert!(
        messages.len() == 1,
        "depth-limit errors should not cascade, got {messages:#?}"
    );
}

#[test]
fn generated_names_colliding_with_user_shapes_are_reported_clearly() {
    let messages = messages(
        "shape Vec<T> [\n    data: [T]\n    len: u64\n]\n\nshape Vec__i32 [\n    x: i32\n]\n\nflow main\n    => i32\n{\n    v <- Vec<i32>[ data: [i32: 1], len: 1 ]\n    w <- Vec__i32[ x: 2 ]\n    => v.len as i32 + w.x\n}\n",
    );
    assert!(
        messages.iter().any(|message| {
            message.contains("generated name 'Vec__i32'")
                && message.contains("Vec<i32>")
                && message.contains("collides")
        }),
        "expected a clear collision diagnostic, got {messages:#?}"
    );
}

#[test]
fn unused_generic_templates_are_still_checked() {
    assert_message(
        "flow broken<T>\n    <- x: T\n    => i32\n{\n    => missing_name + x\n}\n\nflow main\n    => i32\n{\n    => 0\n}\n",
        "unknown variable 'missing_name'",
    );
    assert_clean(
        "shape Vec<T> [\n    data: [T]\n    len: u64\n]\n\nflow unused_sum<T>\n    <- xs: Vec<T>\n    => i32\n{\n    mut total: i32 <- 0\n    for i in 0..xs.len {\n        total += xs.data[i] as i32\n    }\n    => total\n}\n\nflow main\n    => i32\n{\n    => 0\n}\n",
    );
}

#[test]
fn suggestions_stay_inside_the_name_namespace() {
    let variable = diagnostics(
        "shape Counter [\n    value: i32\n]\n\nmut counter: i32 <- 0\n\nflow main {\n    mut x: i32 <- cuonter\n}\n",
    );
    assert_eq!(variable.len(), 1, "{variable:#?}");
    assert_eq!(variable[0].message, "unknown variable 'cuonter'");
    assert_eq!(variable[0].help.as_deref(), Some("did you mean 'counter'?"));

    let function = diagnostics(
        "shape Count [\n    value: i32\n]\n\nflow count\n    => i32\n{\n    => 0\n}\n\nflow main {\n    cnout()\n}\n",
    );
    assert_eq!(function.len(), 1, "{function:#?}");
    assert_eq!(function[0].message, "unknown function 'cnout'");
    assert_eq!(function[0].help.as_deref(), Some("did you mean 'count'?"));

    let ty = diagnostics(
        "shape Counter [\n    value: i32\n]\n\nmut counter: i32 <- 0\n\nflow main {\n    x: Cuonter <- Counter[ value: 0 ]\n}\n",
    );
    assert_eq!(ty.len(), 1, "{ty:#?}");
    assert_eq!(ty[0].message, "unknown type 'Cuonter'");
    assert_eq!(ty[0].help.as_deref(), Some("did you mean 'Counter'?"));
}

#[test]
fn unknown_variable_does_not_cascade_into_assignment_errors() {
    let found = diagnostics(
        "shape Counter [\n    value: i32\n]\n\nflow main {\n    mut counter <- Counter[ value: 0 ]\n    cuonter.value += 1\n}\n",
    );
    assert_eq!(
        found.len(),
        1,
        "one root cause should produce one error: {found:#?}"
    );
    assert_eq!(found[0].message, "unknown variable 'cuonter'");
    assert_eq!(found[0].help.as_deref(), Some("did you mean 'counter'?"));
}

#[test]
fn diagnostics_use_source_spelling_for_generic_instantiations() {
    let messages = messages(
        "shape Vec<T> [\n    data: [T]\n]\n\nflow main\n    => i32\n{\n    x: Vec<i32> <- Vec<i64>[ data: [i64: 1] ]\n    => 0\n}\n",
    );
    assert!(
        messages
            .iter()
            .any(|message| message.contains("Vec<i32>") && message.contains("Vec<i64>")),
        "expected source spellings in the diagnostic, got {messages:#?}"
    );
    assert!(
        !messages.iter().any(|message| message.contains("__")),
        "diagnostics must not expose mangled names, got {messages:#?}"
    );
}

#[test]
fn cstr_supports_content_comparison_and_ordering() {
    assert_clean(
        "flow main\n    => bool\n{\n    a: cstr <- \"a\"\n    b: cstr <- \"b\"\n    => a == b or a < b\n}\n",
    );
}

#[test]
fn printf_format_arguments_are_checked() {
    assert_clean("flow main {\n    printf(\"n=%d f=%.2f s=%s pct=%%\\n\", 1, 2.5, \"ok\")\n}\n");
    assert_clean("flow main {\n    title: cstr <- \"hi\"\n    printf(\"%s\\n\", title)\n}\n");

    assert_message(
        "flow main {\n    printf(\"%d %d\", 1)\n}\n",
        "printf format expects 2 argument(s), found 1",
    );
    assert_message(
        "flow main {\n    printf(\"%d\", 1, 2)\n}\n",
        "printf format expects 1 argument(s), found 2",
    );
    assert_message(
        "flow main {\n    f: f64 <- 1.0\n    printf(\"%d\", f)\n}\n",
        "format '%d' expects an integer, found f64",
    );
    assert_message(
        "flow main {\n    printf(\"%q\", 1)\n}\n",
        "invalid format string: unsupported conversion '%q'",
    );
    assert_message(
        "flow main {\n    printf(\"%*d\", 1, 2)\n}\n",
        "invalid format string: dynamic '*' width/precision is not supported",
    );
    assert_message(
        "flow main {\n    fmt <- \"%d\"\n    printf(fmt, 1)\n}\n",
        "printf format must be a string literal",
    );
}

#[test]
fn print_fmt_rejects_wrong_placeholder_arity() {
    assert_clean("flow main {\n    print(fmt::(\"minha idade {}\", 7))\n}\n");
    assert_message(
        "flow main {\n    print(fmt::(\"{}\", 1, 2))\n}\n",
        "format template expects 1 argument(s), found 2",
    );
    assert_message(
        "flow main {\n    print(fmt::(\"{} {}\", 1))\n}\n",
        "format template expects 2 argument(s), found 1",
    );
}

#[test]
fn fmt_directive_requires_a_direct_output_argument() {
    assert_clean("flow show {\n    eprint(fmt::(\"n={}\", 1))\n}\n");
    assert_clean("flow show {\n    panic(fmt::(\"n={}\", 1))\n}\n");
    assert_message(
        "flow show {\n    bytes <- fmt::(\"n={}\", 1)\n    print(bytes)\n}\n",
        "fmt::(...) must be used directly inside print, eprint or panic",
    );
    assert_message(
        "flow show {\n    print(view(fmt::(\"abc\"), 0, 1))\n}\n",
        "fmt::(...) must be used directly inside print, eprint or panic",
    );
}

#[test]
fn variadic_parameters_expose_their_argument_count() {
    assert_clean(
        "flow count(... xs: i32) => u64 {\n    => len(xs)\n}\n\nflow show {\n    print_int(count())\n    print_int(count(1, 2, 3))\n}\n",
    );
    assert_clean(
        "flow sum(<- base: i32, ... xs: i32) => i32 {\n    => base\n}\n\nflow show {\n    print_int(sum(1))\n}\n",
    );
    assert_message(
        "flow sum(<- base: i32, ... xs: i32) => i32 {\n    => base\n}\n\nflow show {\n    print_int(sum())\n}\n",
        "function 'sum' expects at least 1 argument(s), found 0",
    );
}

#[test]
fn variadic_parameters_have_a_restricted_declaration_form() {
    assert_message(
        "flow bad(... xs: i32, <- tail: i32) {\n}\n",
        "variadic parameter 'xs' must be the last parameter",
    );
    assert_message(
        "flow bad(... xs: [i32]) {\n}\n",
        "variadic parameter 'xs' must have a scalar or cstr element type",
    );
    assert_message(
        "extern flow bad(... xs: i32) => i32\n",
        "extern flow 'bad' cannot have a variadic parameter",
    );
}

#[test]
fn mark_and_choice_program_type_checks() {
    assert_clean(
        "mark Color [ Red, Green, Blue ]\nchoice Result [ Ok: i32, Err: i64 ]\nflow main {\n    c <- Color.Green\n    r <- Result.Ok(42)\n    if c == Color.Green and r is Result.Ok {\n        print_int(r.Ok)\n    }\n    if r is Result.Err {\n        print_int(r.Err)\n    }\n}\n",
    );
}

#[test]
fn mark_and_choice_brace_declarations_type_check() {
    assert_clean(
        "mark Color { Red, Green }\nchoice Result { Ok: i32, Err: i64 }\nflow main {\n    c <- Color.Green\n    r <- Result.Ok(42)\n    if c == Color.Green and r is Result.Ok {\n        print_int(r.Ok)\n    }\n}\n",
    );
}

#[test]
fn mark_variant_names_are_checked() {
    assert_message(
        "mark Color [ Red ]\nflow main {\n    c <- Color.Blue\n}\n",
        "mark 'Color' has no variant 'Blue'",
    );
    assert_message(
        "mark Color [ Red, Red ]\n",
        "duplicate variant 'Red' in mark 'Color'",
    );
}

#[test]
fn marks_are_only_comparable_to_the_same_mark() {
    assert_clean("mark A [ X ]\nmark B [ Y ]\nflow main {\n    a <- A.X\n    if a == A.X { }\n}\n");
    assert_message(
        "mark A [ X ]\nmark B [ Y ]\nflow main {\n    a <- A.X\n    b <- B.Y\n    if a == b { }\n}\n",
        "cannot compare A with B",
    );
    assert_clean("mark A [ X ]\nflow main {\n    a <- A.X\n    if a < A.X { }\n}\n");
    assert_message(
        "mark A [ X ]\nmark B [ Y ]\nflow main {\n    a <- A.X\n    b <- B.Y\n    if a < b { }\n}\n",
        "cannot order A with B",
    );
}

#[test]
fn choice_constructor_arguments_are_checked() {
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    r <- R.Ok(\"hi\")\n}\n",
        "argument of 'R.Ok' has type [u8], expected i32",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    r <- R.Ok()\n}\n",
        "choice variant 'R.Ok' expects 1 argument, found 0",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    mut x: i32\n    r <- R.Ok(-> x)\n}\n",
        "expects a '<-' argument",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    r <- R.Missing(1)\n}\n",
        "choice 'R' has no variant 'Missing'",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    v <- R.Ok\n}\n",
        "must be constructed with a value",
    );
    assert_message(
        "choice R [ Ok: i32, Ok: i64 ]\n",
        "duplicate variant 'Ok' in choice 'R'",
    );
}

#[test]
fn is_requires_a_choice_and_a_matching_variant() {
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    n: i32 <- 1\n    if n is R.Ok { }\n}\n",
        "'is' requires a choice value on the left, found i32",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nchoice S [ Yes: bool ]\nflow main {\n    r <- R.Ok(1)\n    if r is S.Yes { }\n}\n",
        "variant 'S.Yes' does not belong to choice 'R'",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    r <- R.Ok(1)\n    if r is R.Nope { }\n}\n",
        "choice 'R' has no variant 'Nope'",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    r <- R.Ok(1)\n    if r is 1 { }\n}\n",
        "'is' expects a choice variant on the right",
    );
}

#[test]
fn choice_payload_reads_are_checked_but_not_statically_narrowed() {
    assert_clean(
        "choice R [ Ok: i32, Err: i64 ]\nflow main {\n    r <- R.Ok(1)\n    print_int(r.Err)\n}\n",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    r <- R.Ok(1)\n    print_int(r.Nope)\n}\n",
        "choice 'R' has no variant 'Nope'",
    );
    assert_message(
        "choice R [ Ok: i32 ]\nflow main {\n    r <- R.Ok(1)\n    r.Ok = 2\n}\n",
        "cannot assign to a choice payload",
    );
}

#[test]
fn choice_payload_types_are_restricted() {
    assert_clean("shape Point [ x: i32, y: i32 ]\nchoice R [ P: Point ]\n");

    assert_clean("choice R [ Bytes: [u8] ]\n");
    assert_clean("shape WithSlice [ data: [u8] ]\nchoice R [ P: WithSlice ]\n");
    assert_clean("choice R [ Cb: callback ]\n");
    assert_clean("flow add <- a: i32 <- b: i32 => i32 { => a + b }\nchoice R [ Cb: callback(i32) => i32, Cbs: [callback] ]\n");
    assert_clean("choice R [ Arr: [u8; 4], Rows: [[u8]; 2] ]\n");
    assert_clean("shape WithArray [ data: [u8; 4] ]\nchoice R [ P: WithArray ]\n");
    assert_clean("choice Option<T> { Some: T, Nil }\nflow main { o: Option<[u8; 4]> <- Option<[u8; 4]>.Some([u8; 4: 1, 2, 3, 4]) }\n");
    assert_message(
        "choice R [ Nested: S ]\nchoice S [ Yes: bool ]\n",
        "choice 'R' variant 'Nested' cannot hold S",
    );
    assert_message(
        "choice R [ Arr: [S; 2] ]\nchoice S [ Yes: bool ]\n",
        "choice 'R' variant 'Arr' cannot hold [S; 2]",
    );
    assert_message(
        "choice R [ Text: cstr ]\n",
        "choice 'R' variant 'Text' cannot hold cstr",
    );
}

#[test]
fn mark_and_choice_names_cannot_collide() {
    assert_message("mark A [ X ]\nshape A []\n", "duplicate type 'A'");
    assert_message("choice A [ X: i32 ]\nmark A [ Y ]\n", "duplicate type 'A'");
    assert_message("mark A [ X ]\nflow A { }\n", "conflicts with a type");
}

#[test]
fn choices_can_flow_through_flows_and_shapes() {
    assert_clean(
        "choice R [ Ok: i32, Err: i64 ]\nflow take\n    <- r: R\n    => i32\n{\n    => r.Ok\n}\nflow main {\n    r <- R.Ok(3)\n    print_int(take(r))\n}\n",
    );
    assert_clean(
        "choice R [ Ok: i32, Err: i64 ]\nshape Box [ value: R ]\nflow main {\n    r <- R.Ok(3)\n    b: Box <- Box[ value: give(r) ]\n    if b.value is R.Ok {\n        print_int(b.value.Ok)\n    }\n}\n",
    );
}

const CALLBACK_SOURCE: &str = r#"extern flow apply_cb
    <- a: i32
    <- b: i32
    <- cb: callback
    => i32

open shape Handler [
    cb: callback
]

open flow add
    <- a: i32
    <- b: i32
    => i32
{
    => a + b
}

open flow pick
    => callback
{
    => callback(add)
}
"#;

#[test]
fn callbacks_accept_only_exact_loi_flow_signatures() {
    assert_clean(&format!(
        "{CALLBACK_SOURCE}\nflow main\n    => i32\n{{\n    protect {{\n        cb <- callback(add)\n        if apply_cb(2, 3, cb) != 5 {{ => 1 }}\n        h <- Handler[ cb: cb ]\n        if apply_cb(4, 5, h.cb) != 9 {{ => 2 }}\n        p <- pick()\n        if apply_cb(6, 7, p) != 13 {{ => 3 }}\n        cbs: [callback] <- [callback: cb, callback(add)]\n        if apply_cb(1, 1, cbs[0]) != 2 {{ => 4 }}\n        => 0\n    }}\n}}\n"
    ));

    assert_message(
        &format!("{CALLBACK_SOURCE}\nflow main {{\n    cb <- callback(missing)\n}}\n"),
        "unknown flow 'missing' for callback",
    );
    assert_message(
        &format!(
            "{CALLBACK_SOURCE}\nflow wrong\n    <- a: i32\n    => i32\n{{\n    => a\n}}\n\nflow main {{\n    cb <- callback(wrong)\n    result <- apply_cb(1, 2, cb)\n}}\n"
        ),
        "argument 'cb' has type callback(i32) => i32, expected callback",
    );
    assert_message(
        &format!("{CALLBACK_SOURCE}\nflow main {{\n    cb <- callback(apply_cb)\n}}\n"),
        "extern flow 'apply_cb' cannot be used as a callback",
    );

    assert_message(
        "shape callback []\n",
        "intrinsic 'callback' cannot be redeclared",
    );
    assert_message(
        "opaque callback\n",
        "intrinsic 'callback' cannot be redeclared",
    );
    assert_message(
        "flow callback { }\n",
        "intrinsic 'callback' cannot be redeclared",
    );
}

#[test]
fn callbacks_reject_bad_directions_arithmetic_comparison_and_calls() {
    assert_message(
        "extern flow bad\n    -> cb: callback\n    => i32\n\nflow main {\n    => 0\n}\n",
        "callback parameter 'cb' must use '<-'; callbacks are input-only",
    );
    assert_message(
        "extern flow bad\n    => callback\n\nflow main {\n    => 0\n}\n",
        "extern flow 'bad' cannot return callback; callbacks are input-only",
    );
    assert_message(
        &format!("{CALLBACK_SOURCE}\nflow main {{\n    cb <- callback(add)\n    x <- cb + 1\n}}\n"),
        "operator requires numeric operands, found callback and integer literal",
    );
    assert_message(
        &format!(
            "{CALLBACK_SOURCE}\nflow main {{\n    if callback(add) == callback(add) {{ => 1 }}\n    => 0\n}}\n"
        ),
        "cannot compare callback with callback; both operands must have the same comparable type",
    );
    assert_message(
        &format!("{CALLBACK_SOURCE}\nflow main {{\n    x <- apply_cb(1, 2, 3)\n}}\n"),
        "argument 'cb' has type integer literal, expected callback",
    );
    assert_message(
        &format!(
            "{CALLBACK_SOURCE}\nflow main {{\n    cb <- callback(add)\n    x <- cb(1, 2)\n}}\n"
        ),
        "unknown function 'cb'",
    );
}

#[test]
fn splice_expands_quoted_code_with_unquoted_constants() {
    assert_clean(
        "comptime flow require_range\n    <- min: i32\n    <- max: i32\n    => Code\n{\n    => quote {\n        if value < unquote(min) or value > unquote(max) {\n            print_int(1)\n        }\n    }\n}\n\nflow main {\n    value <- 42\n    splice require_range(0, 100)\n}\n",
    );
}

#[test]
fn quote_is_only_allowed_in_a_comptime_flow() {
    assert_message(
        "flow bad {\n    => quote { print_int(1) }\n}\n",
        "'quote' is only allowed in a comptime flow",
    );
}

#[test]
fn unquote_is_only_allowed_inside_quote() {
    assert_message(
        "flow main {\n    value <- unquote(1)\n}\n",
        "'unquote' is only valid inside 'quote'",
    );
}

#[test]
fn splice_requires_a_comptime_code_value() {
    assert_message(
        "flow main {\n    splice 1\n}\n",
        "'splice' expects a comptime expression of type 'Code'",
    );
}

#[test]
fn unquote_accepts_scalar_and_composite_constants() {
    // Slice and shape constants are reconstructed as literal expressions.
    assert_clean(
        "comptime flow bad\n    => Code\n{\n    => quote {\n        xs <- unquote([1, 2])\n    }\n}\n\nflow main {\n    splice bad()\n}\n",
    );
    assert_clean(
        "shape Point [ x: i32, y: i32 ]\n\ncomptime flow bad\n    => Code\n{\n    => quote {\n        p <- unquote(Point[ x: 1, y: 2 ])\n        print_int(p.x)\n    }\n}\n\nflow main {\n    splice bad()\n}\n",
    );
}

#[test]
fn unquote_accepts_mark_and_choice_constants() {
    assert_clean(
        "open mark Mode [ Fast, Safe ]\n\ncomptime flow bad\n    => Code\n{\n    => quote {\n        m <- unquote(Mode.Fast)\n        if m == Mode.Fast {\n            print_int(1)\n        }\n    }\n}\n\nflow main {\n    splice bad()\n}\n",
    );
    assert_clean(
        "open choice Result [ Ok: i32, Err: i32 ]\n\ncomptime flow bad\n    => Code\n{\n    => quote {\n        r <- unquote(Result.Ok(7))\n        if r is Result.Ok {\n            print_int(r.Ok)\n        }\n    }\n}\n\nflow main {\n    splice bad()\n}\n",
    );
}

#[test]
fn a_code_value_must_be_spliced_not_unquoted() {
    assert_help(
        "comptime flow bad\n    => Code\n{\n    => quote {\n        splice unquote(quote { print_int(1) })\n    }\n}\n\nflow main {\n    splice bad()\n}\n",
        "a 'Code' value cannot be unquoted as an expression; use 'splice'",
    );
}

#[test]
fn global_code_values_are_rejected() {
    let found = messages("G: Code <- quote { print_int(1) }\n\nflow main {\n}\n");
    assert!(
        found
            .iter()
            .any(|message| message.contains("only allowed in a comptime flow")),
        "expected a global quote to be rejected, got {found:#?}"
    );
}

#[test]
fn invalid_printf_length_modifiers_are_rejected() {
    for spec in ["%llf", "%lll", "%Ls", "%hf"] {
        let source = format!("flow main {{\n    printf(\"{spec}\", 1.0)\n}}\n");
        let found = messages(&source);
        assert!(
            !found.is_empty(),
            "accepted invalid printf conversion {spec}: {found:#?}"
        );
    }
}

#[test]
fn nested_generic_shape_literals_in_slices_are_checked() {
    assert_clean(
        "shape Vec<T> { x: T }\n\nflow main {\n    xs <- [Vec<Vec<i32>> { x: Vec<i32> { x: 1 } }, Vec<Vec<i32>> { x: Vec<i32> { x: 2 } }]\n}\n",
    );
}

// AUD-014: a mark variant passed directly as a `<-` argument must be treated
// as a value, not as an lvalue rooted at the mark's type name.
#[test]
fn mark_variants_are_accepted_as_read_arguments() {
    assert_clean(
        "mark Color { Red, Green }\n\nflow same\n    <- a: Color\n    <- b: Color\n    => bool\n{\n    => a == b\n}\n\nflow main\n    => i32\n{\n    if same(Color.Red, Color.Red) { => 0 }\n    => 1\n}\n",
    );
}

// AUD-016: a `give` on a path that exits a loop through `break` must still
// poison that path after the loop.
#[test]
fn give_before_break_inside_an_if_poisons_the_value_after_the_loop() {
    assert_message(
        "shape Pair [ left: [u64]  right: u64 ]\nflow f <- n: u64 => u64 {\n    mut p <- Pair[ left: [u64: 1], right: 2 ]\n    for i in 0..n {\n        if i == 1 {\n            _ <- give(p.left)\n            break\n        }\n    }\n    => p.left.len\n}\n",
        "use of moved value",
    );
}

// AUD-017: an unknown/extern callee takes a read-only view of the whole value,
// so a partially consumed composite cannot be passed as `<-`.
#[test]
fn extern_read_argument_rejects_a_partially_moved_composite() {
    assert_message(
        "shape Pair [ left: [u64]  right: u64 ]\nextern flow peek <- p: Pair\nflow main {\n    protect {\n        mut p <- Pair[ left: [u64: 1], right: 2 ]\n        _ <- give(p.left)\n        peek(p)\n    }\n}\n",
        "use of moved value",
    );
}

// Comptime flows may assign to fields of a local shape binding (resolves the
// friction recorded during Phase 3: "Comptime flows cannot assign to
// shape fields").
#[test]
fn comptime_flow_can_assign_to_shape_fields() {
    assert_clean(
        "shape Point [ x: i32, y: i32 ]\ncomptime flow make_point\n    <- x: i32\n    <- y: i32\n    => Point\n{\n    mut p <- Point[ x: 0, y: 0 ]\n    p.x = x\n    p.y = y\n    => p\n}\n\nflow main\n    => i32\n{\n    p <- make_point(3, 4)\n    print_int(p.x)\n    print_int(p.y)\n    => 0\n}\n",
    );
}

#[test]
fn comptime_flow_rejects_assignment_to_nonexistent_field() {
    assert_message(
        "shape Point [ x: i32, y: i32 ]\ncomptime flow bad\n    => Point\n{\n    mut p <- Point[ x: 0, y: 0 ]\n    p.z = 5\n    => p\n}\n",
        "shape 'Point' has no field 'z'",
    );
}

#[test]
fn with_layout_attributes_are_valid() {
    assert_clean(
        "with {\n    align: 16\n    packed: true\n}\nshape Packet {\n    tag: u8\n    value: u32\n}\n\nwith { align: 32 }\nCOUNT: i32 <- 7\n\nwith { inline: true }\nflow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b\n}\n\nflow main\n    => i32\n{\n    => add(1, 2) + COUNT\n}\n",
    );
}

#[test]
fn with_align_must_be_a_power_of_two_integer() {
    assert_message(
        "with { align: 3 }\nshape Packet { tag: u8 }\nflow main { }\n",
        "'align' must be a power of two, found 3",
    );
    assert_message(
        "with { align: true }\nshape Packet { tag: u8 }\nflow main { }\n",
        "'align' expects an integer, found true",
    );
}

#[test]
fn with_align_rejects_zero_and_non_integers() {
    assert_message(
        "with { align: 0 }\nshape Packet { tag: u8 }\nflow main { }\n",
        "'align' must be a power of two, found 0",
    );
    assert_message(
        "with { align: \"wide\" }\nshape Packet { tag: u8 }\nflow main { }\n",
        "'align' expects an integer, found \"wide\"",
    );
}

#[test]
fn with_boolean_attributes_reject_non_booleans() {
    assert_message(
        "with { packed: 1 }\nshape Packet { tag: u8 }\nflow main { }\n",
        "'packed' expects a boolean, found 1",
    );
    assert_message(
        "with { inline: \"yes\" }\nflow main { }\n",
        "'inline' expects a boolean, found \"yes\"",
    );
}

#[test]
fn with_attributes_are_restricted_to_their_declaration_kind() {
    assert_message(
        "with { packed: true }\nflow main { }\n",
        "'packed' is only valid on shapes, not on flow",
    );
    assert_message(
        "with { inline: true }\nshape Packet { tag: u8 }\nflow main { }\n",
        "'inline' is only valid on flows, not on shape",
    );
    assert_message(
        "with { align: 8 }\nmark Color [ Red ]\nflow main { }\n",
        "'align' is only valid on shapes and globals, not on mark",
    );
}

#[test]
fn with_attributes_report_duplicates_and_unknown_keys() {
    assert_message(
        "with { align: 8, align: 16 }\nshape Packet { tag: u8 }\nflow main { }\n",
        "duplicate attribute 'align' on shape",
    );
    assert_message(
        "with { bogus: 1 }\nshape Packet { tag: u8 }\nflow main { }\n",
        "unknown attribute 'bogus' on shape",
    );
    assert_help(
        "with { bogus: 1 }\nshape Packet { tag: u8 }\nflow main { }\n",
        "one of: align, packed",
    );
}

#[test]
fn comptime_flow_rejects_assignment_to_non_shape() {
    assert_message(
        "comptime flow bad\n    => i32\n{\n    mut n <- 42\n    n.x = 5\n    => n\n}\n",
        "cannot access field 'x' on type i32",
    );
}

// A global shape binding cannot be copied into a local, so this is rejected
// earlier — before field assignment — by the copy rule.
#[test]
fn comptime_flow_rejects_assignment_to_global_shape_copy() {
    assert_message(
        "shape Point [ x: i32, y: i32 ]\nG: Point <- Point[ x: 1, y: 2 ]\ncomptime flow bad\n    => Point\n{\n    mut p <- G\n    p.x = 5\n    => p\n}\n",
        "cannot copy Point implicitly; use give(...) or clone(...)",
    );
}

// ---------------------------------------------------------------------
// Unsafe blocks
// ---------------------------------------------------------------------

#[test]
fn unsafe_block_with_alloc_inside_protect_is_clean() {
    assert_clean(
        "flow main\n    => i32\n{\n    protect {\n        mut xs: [i32]\n        unsafe {\n            alloc(-> xs, i32, 2)\n        }\n        xs[0] = 1\n    }\n    => 0\n}\n",
    );
}

#[test]
fn alloc_outside_unsafe_and_protect_is_rejected() {
    assert_message(
        "flow main\n    => i32\n{\n    mut xs: [i32]\n    alloc(-> xs, i32, 2)\n    => 0\n}\n",
        "function 'main' can allocate outside a 'protect' block",
    );
}

#[test]
fn unsafe_block_outside_protect_with_memory_is_rejected() {
    assert_message(
        "flow main\n    => i32\n{\n    mut xs: [i32]\n    unsafe {\n        alloc(-> xs, i32, 2)\n    }\n    => 0\n}\n",
        "memory operation in 'unsafe' requires an enclosing 'protect' block",
    );
}

#[test]
fn protect_flow_requires_a_protect_context() {
    assert_message(
        "protect flow allocate {}\n\nflow main {\n    allocate()\n}\n",
        "flow 'allocate' requires a 'protect' context",
    );
    assert_clean(
        "protect flow allocate {}\n\nflow main {\n    protect {\n        allocate()\n    }\n}\n",
    );
    // An unsafe block is not a protected region.
    assert_message(
        "protect flow allocate {}\n\nflow main {\n    unsafe {\n        allocate()\n    }\n}\n",
        "flow 'allocate' requires a 'protect' context",
    );
}

#[test]
fn unsafe_flow_requires_an_explicit_unsafe_block() {
    assert_message(
        "unsafe flow raw {}\n\nflow main {\n    raw()\n}\n",
        "flow 'raw' requires an explicit 'unsafe' block",
    );
    assert_clean("unsafe flow raw {}\n\nflow main {\n    unsafe {\n        raw()\n    }\n}\n");
    // A protect block is not an unsafe authorization.
    assert_message(
        "unsafe flow raw {}\n\nflow main {\n    protect {\n        raw()\n    }\n}\n",
        "flow 'raw' requires an explicit 'unsafe' block",
    );
}

#[test]
fn protect_unsafe_flow_requires_both_contexts() {
    let declaration = "protect unsafe flow both {}\n\n";
    assert_message(
        &format!("{declaration}flow main {{\n    protect {{\n        both()\n    }}\n}}\n"),
        "flow 'both' requires an explicit 'unsafe' block",
    );
    assert_message(
        &format!("{declaration}flow main {{\n    unsafe {{\n        both()\n    }}\n}}\n"),
        "flow 'both' requires a 'protect' context",
    );
    assert_clean(&format!(
        "{declaration}flow main {{\n    protect {{\n        unsafe {{\n            both()\n        }}\n    }}\n}}\n"
    ));
}

#[test]
fn unsafe_requirement_propagates_transitively_to_callers() {
    assert_message(
        "unsafe flow operation_c {}\n\nflow operation_b {\n    unsafe {\n        operation_c()\n    }\n}\n\nflow operation_a {\n    operation_b()\n}\n\nflow main {\n    operation_a()\n}\n",
        "flow 'operation_b' requires an explicit 'unsafe' block",
    );
    assert_message(
        "unsafe flow operation_c {}\n\nflow operation_b {\n    unsafe {\n        operation_c()\n    }\n}\n\nflow operation_a {\n    operation_b()\n}\n\nflow main {\n    operation_a()\n}\n",
        "flow 'operation_a' requires an explicit 'unsafe' block",
    );
    assert_message(
        "unsafe flow operation_b {}\n\nflow operation_a {\n    operation_b()\n}\n\nflow main {\n    unsafe {\n        operation_a()\n    }\n}\n",
        "flow 'operation_b' requires an explicit 'unsafe' block",
    );
    // A caller that opens the unsafe block itself satisfies the whole chain.
    assert_clean(
        "unsafe flow operation_c {}\n\nflow operation_b {\n    unsafe {\n        operation_c()\n    }\n}\n\nflow operation_a {\n    unsafe {\n        operation_b()\n    }\n}\n\nflow main {\n    unsafe {\n        operation_a()\n    }\n}\n",
    );
}

#[test]
fn protect_requirement_propagates_transitively_to_callers() {
    assert_message(
        "protect flow allocate {}\n\nflow helper {\n    protect {\n        allocate()\n    }\n}\n\nflow main {\n    helper()\n}\n",
        "flow 'helper' requires a 'protect' context",
    );
    assert_message(
        "protect flow allocate {}\n\nflow helper {\n    protect {\n        allocate()\n    }\n}\n\nflow main {\n    unsafe {\n        helper()\n    }\n}\n",
        "flow 'helper' requires a 'protect' context",
    );
    assert_clean(
        "protect flow allocate {}\n\nflow helper {\n    protect {\n        allocate()\n    }\n}\n\nflow main {\n    protect {\n        helper()\n    }\n}\n",
    );
}

#[test]
fn a_plain_flow_requires_no_extra_authorization() {
    assert_clean(
        "flow plain {}\n\nflow main {\n    plain()\n    protect {\n        plain()\n    }\n    unsafe {\n        plain()\n    }\n}\n",
    );
}

#[test]
fn zeroed_is_a_typed_zero_value_intrinsic() {
    assert_clean("flow main => i32 {\n    x <- zeroed<i32>()\n    => x\n}\n");
    assert_clean(
        "shape Pair [\n    left: i32\n    right: i32\n]\n\nflow main => Pair {\n    => zeroed<Pair>()\n}\n",
    );
    assert_message(
        "flow main => i32 {\n    => zeroed()\n}\n",
        "zeroed expects 1 type argument",
    );
    assert_message(
        "flow main => i32 {\n    => zeroed<i32>(1)\n}\n",
        "zeroed expects no arguments",
    );
    assert_message(
        "flow main => i32 {\n    xs <- zeroed<[i32; 2]>()\n    => 0\n}\n",
        "zeroed does not support type",
    );
    assert_message(
        "flow main => i32 {\n    p <- zeroed<ptr<i32>>()\n    => 0\n}\n",
        "zeroed of a pointer requires an 'unsafe' or 'protect' block",
    );
    // A composite that owns a raw-pointer field is also pointer-creating.
    assert_message(
        "shape Holder [\n    p: ptr<i32>\n]\n\nflow main => i32 {\n    h <- zeroed<Holder>()\n    => 0\n}\n",
        "zeroed of a pointer requires an 'unsafe' or 'protect' block",
    );
    assert_clean(
        "shape Holder [\n    p: ptr<i32>\n]\n\nflow main => i32 {\n    unsafe {\n        h <- zeroed<Holder>()\n        if ptr_is_null(h.p) {\n            => 1\n        }\n    }\n    => 0\n}\n",
    );
}

#[test]
fn casting_a_pointer_from_an_address_or_integer_requires_authorization() {
    assert_message(
        "flow main => i32 {\n    s <- \"hi\"\n    p <- s as cstr\n    q <- p as ptr<u8>\n    => 0\n}\n",
        "converting to a pointer requires an 'unsafe' or 'protect' block",
    );
    assert_message(
        "flow main => i32 {\n    n <- 5 as u64\n    q <- n as ptr<i32>\n    => 0\n}\n",
        "converting to a pointer requires an 'unsafe' or 'protect' block",
    );
    assert_message(
        "opaque Handle\n\nflow main => i32 {\n    h <- zeroed<Handle>()\n    q <- h as ptr<i32>\n    => 0\n}\n",
        "converting to a pointer requires an 'unsafe' or 'protect' block",
    );
    assert_clean(
        "flow main => i32 {\n    s <- \"hi\"\n    p <- s as cstr\n    unsafe {\n        q <- p as ptr<u8>\n        => deref(q) as i32\n    }\n}\n",
    );
    assert_clean(
        "flow main => i32 {\n    n <- 5 as u64\n    unsafe {\n        q <- n as ptr<i32>\n        => 0\n    }\n}\n",
    );
}

#[test]
fn raw_pointer_policy_requires_authorization_except_null_inspection() {
    for (source, name) in [
        (
            "flow main => i32 {\n    mut x <- 1\n    p <- addr_of(x)\n    => 0\n}\n",
            "addr_of",
        ),
        (
            "flow main => i32 {\n    p <- ptr_null<i32>()\n    => 0\n}\n",
            "ptr_null",
        ),
        (
            "flow main <- p: ptr<i32> => i32 {\n    q <- ptr_offset(p, 1)\n    => 0\n}\n",
            "ptr_offset",
        ),
        (
            "flow main <- p: ptr<i32> => i32 {\n    => deref(p)\n}\n",
            "deref",
        ),
    ] {
        assert_message(
            source,
            &format!("{name} requires an 'unsafe' or 'protect' block"),
        );
    }
    // Observing null does not touch memory and is safe.
    assert_clean("flow is_null <- p: ptr<i32> => bool {\n    => ptr_is_null(p)\n}\n");
    assert_clean(
        "flow main => i32 {\n    unsafe {\n        p <- ptr_null<i32>()\n        if ptr_is_null(p) {\n            => 0\n        }\n    }\n    => 0\n}\n",
    );
}

#[test]
fn ownership_audit_rejects_moves_across_branches_and_loops() {
    let take = "flow take <- xs: [i32; 2] => i32 { => xs[0] }\n";
    // Move in one if branch: the value is conservatively moved after the join.
    assert_message(
        &format!(
            "{take}open flow main => i32 {{\n    c <- 1 > 0\n    xs <- [i32; 2: 1, 2]\n    mut n <- 0\n    if c {{\n        n = take(give(xs))\n    }}\n    => xs[1] + n\n}}\n"
        ),
        "use of moved value 'xs'",
    );
    // Move in a loop body: loops may run and leave the value moved.
    assert_message(
        &format!(
            "{take}open flow main => i32 {{\n    mut xs: [i32; 2] <- [i32; 2: 1, 2]\n    mut i <- 0\n    mut n <- 0\n    while i < 2 {{\n        n = n + take(give(xs))\n        i = i + 1\n    }}\n    => xs[1] + n\n}}\n"
        ),
        "use of moved value 'xs'",
    );
}

#[test]
fn ownership_audit_reassignment_after_move_and_shadowing_are_independent() {
    // A whole assignment reinitializes a moved local.
    assert_clean(
        "open flow main => i32 {\n    mut a <- 5\n    b <- give(a)\n    a = 7\n    c <- give(a)\n    => b + c\n}\n",
    );
    // An inner binding with the same name does not move the outer one.
    assert_clean(
        "flow take <- xs: [i32; 2] => i32 { => xs[0] }\nopen flow main => i32 {\n    xs <- [i32; 2: 1, 2]\n    if 1 > 0 {\n        xs <- [i32; 2: 3, 4]\n        mut n <- take(give(xs))\n    }\n    => take(give(xs))\n}\n",
    );
}

#[test]
fn ownership_audit_early_return_is_path_sensitive() {
    // Moving `xs` on a path that returns does not move it on the continuing path.
    assert_clean(
        "flow take <- xs: [i32; 2] => i32 { => xs[0] }\nopen flow main => i32 {\n    c <- 1 > 0\n    xs <- [i32; 2: 1, 2]\n    if c {\n        n <- take(give(xs))\n        => n\n    }\n    => xs[1]\n}\n",
    );
}

#[test]
fn ownership_audit_fixed_arrays_follow_composite_rules() {
    // Implicit copy of an array place is rejected; give moves it.
    assert_message(
        "open flow main => i32 {\n    a <- [i32; 2: 1, 2]\n    b <- a\n    => b[0]\n}\n",
        "cannot copy [i32; 2] implicitly; use give(...) or clone(...)",
    );
    assert_message(
        "open flow main => i32 {\n    a <- [i32; 2: 1, 2]\n    b <- give(a)\n    c <- give(a)\n    => b[0] + c[0]\n}\n",
        "use of moved value 'a'",
    );
    // Returning a borrowed array is rejected like any other composite.
    assert_message(
        "flow bad <- xs: [i32; 2] => [i32; 2] {\n    => xs\n}\n",
        "cannot return a value borrowed from '<-' parameter 'xs'",
    );
}

const ASYNC_SOURCE: &str = "async flow compute\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a * b + 1\n}\n\nflow main\n    => i32\n{\n    task <- compute(6, 7)\n    value <- await task\n    => value\n}\n";

#[test]
fn async_flow_and_await_type_check() {
    assert_clean(ASYNC_SOURCE);
}

#[test]
fn async_flow_restrictions_are_reported() {
    assert_message(
        "async flow bad\n    => void\n{\n}\n",
        "must return a scalar",
    );
    assert_message(
        "async flow bad\n    -> out: i32\n    => i32\n{\n    out = 1\n    => out\n}\n",
        "async flow parameters must use '<-' and cannot be variadic",
    );
    assert_message(
        "async flow bad\n    <- xs: [i32]\n    => i32\n{\n    => len(xs)\n}\n",
        "async flow parameter 'xs' has unsupported type [i32]",
    );
    assert_message(
        "async flow bad\n    => i32\n{\n    => 1\n}\n\nflow main\n    => i32\n{\n    value <- await 1\n    => value\n}\n",
        "await expects a Task value, found integer literal",
    );
    assert_message(
        "comptime async flow bad\n    => i32\n{\n    => 1\n}\n",
        "comptime flow cannot be declared async",
    );
    assert_message(
        "async flow main\n    => i32\n{\n    => 0\n}\n",
        "flow 'main' cannot be declared async",
    );
    assert_message(
        "async protect flow bad\n    => i32\n{\n    => 1\n}\n",
        "async flow cannot use 'protect' or 'alloc'",
    );
    assert_message(
        "async alloc flow bad\n    => i32\n{\n    => 1\n}\n",
        "async flow cannot use 'protect' or 'alloc'",
    );
}

#[test]
fn tasks_are_move_only_and_awaited_once() {
    assert_message(
        "async flow compute\n    <- a: i32\n    => i32\n{\n    => a\n}\n\nflow main\n    => i32\n{\n    task <- compute(1)\n    alias <- task\n    => await alias\n}\n",
        "cannot copy a Task; await it once instead",
    );
    assert_message(
        "async flow compute\n    <- a: i32\n    => i32\n{\n    => a\n}\n\nflow main\n    => i32\n{\n    task <- compute(1)\n    first <- await task\n    second <- await task\n    => first + second\n}\n",
        "use of moved value 'task'",
    );
}

#[test]
fn repeated_fixed_array_infers_its_element_type_and_indexes_cleanly() {
    assert_clean(
        "flow main\n    => i32\n{\n    mut xs <- [7; 4]\n    xs[0] = 1\n    => xs[3]\n}\n",
    );
}
