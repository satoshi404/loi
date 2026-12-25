use loi::{format_program, format_program_with_comments, parse, tokenize, tokenize_with_comments};

fn parse_source(source: &str) -> loi::Program {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    parse(tokens).expect("source should parse")
}

/// Formatting must be idempotent even though a re-parse produces fresh spans.
fn assert_format_stable(source: &str) -> String {
    let formatted = format_program(&parse_source(source));
    let reformatted = format_program(&parse_source(&formatted));
    assert_eq!(formatted, reformatted);
    formatted
}

#[test]
fn reference_program_round_trips() {
    let formatted = assert_format_stable(include_str!("../examples/particles.loi"));
    assert!(formatted.contains("open flow world_new"));
    assert!(formatted.contains("shape Particle {"));
    assert!(formatted.contains("w.particles = give(ps)"));
}

#[test]
fn formats_import_aliases_and_qualified_names_stably() {
    let source = "import \"stdlib/math.loi\" as m\nflow main\n    <- p: m::Point\n    => i32\n{\n    v <- m::sum<i32>([i32: 1, 2])\n    => v\n}\n";
    let formatted = assert_format_stable(source);
    assert!(formatted.contains("import \"stdlib/math.loi\" as m"));
    assert!(formatted.contains("m::Point"));
    assert!(formatted.contains("m::sum<i32>"));
}

#[test]
fn formats_indexed_foreach_stably() {
    let formatted = assert_format_stable(
        "flow main\n    => i32\n{\n    for i, <-> item in values {\n        item = i\n    }\n    for j, <- value in values {\n        print_int(value as i32)\n    }\n    => 0\n}\n",
    );
    assert!(formatted.contains("for i, <-> item in values {"));
    assert!(formatted.contains("for j, <- value in values {"));
}

#[test]
fn formats_open_imports_stably() {
    let formatted = assert_format_stable("open import \"stdlib/core/option.loi\" as core\n");
    assert_eq!(
        formatted,
        "open import \"stdlib/core/option.loi\" as core\n"
    );
}

#[test]
fn formats_logical_and_grouped_imports_stably() {
    let source = "import std::fmt\n\
                  import std::fmt as format\n\
                  import std::{fmt, vec}\n\
                  import std::{fmt as f, vec as v, str as string}\n\
                  open import os::{file, path}\n";
    let expected = "import std::fmt\n\n\
                    import std::fmt as format\n\n\
                    import std::{fmt, vec}\n\n\
                    import std::{fmt as f, vec as v, str as string}\n\n\
                    open import os::{file, path}\n";
    assert_eq!(assert_format_stable(source), expected);
}

#[test]
fn canonicalizes_multiline_import_groups() {
    let source = "import std::{\n    fmt,\n    vec as v,\n}\n";
    assert_eq!(
        assert_format_stable(source),
        "import std::{fmt, vec as v}\n"
    );
}

#[test]
fn formats_mark_choice_and_is_stably() {
    let source = "mark Color { Red, Green, Blue }\nchoice Result { Ok: i32, Err: i64 }\nflow main {\n    c <- Color.Green\n    r <- Result.Ok(42)\n    if r is Result.Ok {\n        print_int(r.Ok)\n    }\n}\n";
    let formatted = assert_format_stable(source);
    let lines: Vec<&str> = formatted.lines().filter(|line| !line.is_empty()).collect();

    assert_eq!(lines[0], "mark Color { Red, Green, Blue }");
    assert_eq!(lines[1], "choice Result { Ok: i32, Err: i64 }");
    assert!(formatted.contains("if r is Result.Ok {"));
    assert!(formatted.contains("print_int(r.Ok)"));
}

#[test]
fn formats_mark_and_choice_declarations_stably() {
    // Short declarations collapse to one line; `sealed` prints no prefix.
    let source = "open mark Flag {\n    On\n    Off\n}\nsealed choice Maybe {\n    Some: i32,\n    None: bool,\n}\n";
    let formatted = assert_format_stable(source);
    assert!(formatted.contains("open mark Flag { On, Off }"));
    assert!(formatted.contains("choice Maybe { Some: i32, None: bool }"));

    // Long declarations use one line per variant.
    let long = "mark Long { Alpha, Beta, Gamma, Delta, Epsilon, Zeta, Eta, Theta, Iota, Kappa, Lambda, Mu, Nu, Xi, Omicron, Pi, Rho, Sigma, Tau, Upsilon }\n";
    let formatted = assert_format_stable(long);
    assert!(formatted.contains("mark Long {"));
    assert!(formatted.contains("    Alpha"));
    assert!(formatted.contains("    Mu"));
    assert!(formatted.trim_end().ends_with('}'));
}

#[test]
fn formats_generic_choice_syntax_example_stably() {
    let formatted = assert_format_stable(include_str!("../examples/generic_choice_syntax.loi"));
    assert!(formatted.contains("choice Option<T> { Some: T, Nil }"));
    assert!(formatted.contains("=> Option<i32>.Some(5)"));
    assert!(formatted.contains("=> Option<i32>.Nil"));
}

#[test]
fn formats_generic_choice_and_payload_free_variant_stably() {
    let source = "open choice Option<T> { Some: T, None }\nchoice Result<T, E> { Ok: T, Err: E }\nflow main {\n    a <- Option<i32>.Some(5)\n    b <- Option<i32>.None\n    if a is Option<i32>.Some {\n        print_int(a.Some)\n    }\n}\n";
    let formatted = assert_format_stable(source);
    let lines: Vec<&str> = formatted.lines().filter(|line| !line.is_empty()).collect();
    assert_eq!(lines[0], "open choice Option<T> { Some: T, None }");
    assert_eq!(lines[1], "choice Result<T, E> { Ok: T, Err: E }");
    assert!(formatted.contains("a <- Option<i32>.Some(5)"));
    assert!(formatted.contains("b <- Option<i32>.None"));
    assert!(formatted.contains("if a is Option<i32>.Some {"));
    assert!(formatted.contains("print_int(a.Some)"));
}

#[test]
fn canonicalizes_legacy_mark_and_choice_brackets() {
    let source = "mark Color [ Red, Green ]\nchoice Result [ Ok: i32 ]\n";
    let formatted = assert_format_stable(source);
    assert_eq!(
        formatted,
        "mark Color { Red, Green }\n\nchoice Result { Ok: i32 }\n"
    );
}

#[test]
fn canonical_flow_syntax_round_trips_unchanged() {
    let source = "open flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    mut total: i32 <- a + b\n    => total\n}\n";
    assert_eq!(assert_format_stable(source), source);
}

#[test]
fn formats_a_small_declaration_stably() {
    let program = parse_source(
        "open flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b\n}\n",
    );

    assert_eq!(
        format_program(&program),
        "open flow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b\n}\n"
    );
}

#[test]
fn preserves_operator_precedence_and_grouping() {
    let grouped = assert_format_stable("flow f {\n    => (1 + 2) * 3\n}\n");
    assert!(grouped.contains("=> (1 + 2) * 3"));

    let ungrouped = assert_format_stable("flow f {\n    => 1 + 2 * 3\n}\n");
    assert!(ungrouped.contains("=> 1 + 2 * 3"));

    let cast =
        assert_format_stable("flow f\n    <- i: u32\n    => f64\n{\n    => (i + 1) as f64\n}\n");
    assert!(cast.contains("=> (i + 1) as f64"));
}

#[test]
fn bracket_literals_need_no_parentheses_in_headers() {
    let formatted = assert_format_stable(
        "flow f {\n    if Vec2 { x: 1, y: 2 }.x > 0 {\n        =>\n    }\n}\n",
    );

    assert!(formatted.contains("if Vec2 { x: 1, y: 2 }.x > 0 {"));
}

#[test]
fn formats_alloc_give_clone_and_argument_directions() {
    let formatted = assert_format_stable(
        "flow f\n    <-> w: World\n{\n    alloc(-> xs, i32, 3)\n    w.particles = give(xs)\n    w.bounds = clone(size)\n    step(<-> w, 1.0 / 60)\n}\n",
    );

    assert!(formatted.contains("alloc(-> xs, i32, 3)"));
    assert!(formatted.contains("w.particles = give(xs)"));
    assert!(formatted.contains("w.bounds = clone(size)"));
    assert!(formatted.contains("step(<-> w, 1.0 / 60)"));
}

#[test]
fn formats_opaque_and_extern_flows_stably() {
    let source = r#"opaque Handle

extern flow make
    <- x: i32
    => Handle

extern flow renamed as c_renamed
    <- text: cstr
    => i32
"#;
    let formatted = assert_format_stable(source);
    assert_eq!(formatted, source);
}

#[test]
fn formats_imports_globals_strings_and_slice_literals() {
    let formatted = assert_format_stable(
        "import \"stdlib/std.loi\"\n\
         GREETING: [u8] <- \"hi\\n\\x01\"\n\
         mut LIMIT: i32 <- 3\n\
         flow f\n\
             => [i32]\n\
         {\n\
             inferred <- [1, 2]\n\
             => [i32: 3, 4]\n\
         }\n",
    );

    assert!(formatted.contains("import \"stdlib/std.loi\""));
    assert!(formatted.contains("GREETING: [u8] <- \"hi\\n\\x01\""));
    assert!(formatted.contains("mut LIMIT: i32 <- 3"));
    assert!(formatted.contains("inferred <- [1, 2]"));
    assert!(formatted.contains("=> [i32: 3, 4]"));
}

fn format_with_comments(source: &str) -> String {
    let (tokens, comments) = tokenize_with_comments(source, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    format_program_with_comments(&program, &comments)
}

#[test]
fn preserves_comments_and_formatting_is_idempotent() {
    let source = "\
// header\n\
// second line\n\
\n\
shape Point [ // shape open\n\
    // before x\n\
    x: f64 // x trailing\n\
    y: f64\n\
    // before close\n\
] // shape close\n\
\n\
flow main // header trailing\n\
    => i32\n\
{\n\
    // before let\n\
    mut x: i32 <- 1 // let trailing\n\
    if x > 0 { // if open\n\
        x += 1\n\
    } else { // else open\n\
        x = 0\n\
    } // if close\n\
    while x < 3 {\n\
        x += 1\n\
    }\n\
    protect {\n\
        mut items: [i32]\n\
        alloc(-> items, i32, 1)\n\
        // before protect close\n\
    }\n\
    // before return\n\
    => 0 // return trailing\n\
}\n\
// end\n";

    let formatted = format_with_comments(source);
    for comment in [
        "// header",
        "// second line",
        "// shape open",
        "// before x",
        "// x trailing",
        "// before close",
        "// shape close",
        "// header trailing",
        "// before let",
        "// let trailing",
        "// if open",
        "// else open",
        "// if close",
        "// before protect close",
        "// before return",
        "// return trailing",
        "// end",
    ] {
        assert!(
            formatted.contains(comment),
            "missing {comment:?} in:\n{formatted}"
        );
    }

    // Trailing comments stay on their statement lines.
    assert!(formatted.contains("x: f64 // x trailing"));
    assert!(formatted.contains("mut x: i32 <- 1 // let trailing"));
    assert!(formatted.contains("=> 0 // return trailing"));

    let reformatted = format_with_comments(&formatted);
    assert_eq!(
        formatted, reformatted,
        "comment formatting must be idempotent"
    );
}

#[test]
fn formatting_without_comments_still_discards_them() {
    let formatted = format_program(&parse_source("// gone\nflow main {\n    => 0\n}\n"));
    assert!(!formatted.contains("// gone"));
}

#[test]
fn formats_generics_and_comptime_stably() {
    let source = "comptime flow sum<T>\n    <- xs: Vec<T>\n    => i32\n{\n    => 0\n}\n\nflow main\n    => i32\n{\n    xs <- Vec<i32> { data: [i32: 1, 2], len: 2 }\n    => sum<i32>(xs) + comptime 2 * 3\n}\n";
    let formatted = assert_format_stable(source);

    assert!(formatted.contains("comptime flow sum<T>"));
    assert!(formatted.contains("<- xs: Vec<T>"));
    assert!(formatted.contains("Vec<i32> { data: [i32: 1, 2], len: 2 }"));
    assert!(formatted.contains("sum<i32>(xs) + comptime 2 * 3"));
}

#[test]
fn formats_bounded_type_params_stably() {
    let source = "shape Pair<T: Copy> {\n    first: T\n    second: T\n}\n\nflow find<T: Clone + Eq, U>\n    <- xs: [T]\n    <- needle: U\n{\n}\n";
    let formatted = assert_format_stable(source);
    assert!(formatted.contains("shape Pair<T: Copy> {"));
    assert!(formatted.contains("flow find<T: Clone + Eq, U>"));
}

#[test]
fn formats_nested_generic_types_stably() {
    let source = "shape Vec<T> {\n    data: [T]\n}\n\nflow f\n    <- xs: Vec<Vec<i32>>\n{\n}\n";
    let formatted = assert_format_stable(source);
    assert!(formatted.contains("<- xs: Vec<Vec<i32>>"));
}

#[test]
fn trailing_comments_follow_the_last_token_on_their_source_line() {
    let source = "\
shape Point { x: i32, y: i32 } // inline shape\n\
flow add <- a: i32 => i32 { // inline flow\n\
    => a\n\
}\n\
flow scaled\n\
    <- n: i32\n\
    => i32 // return type\n\
{\n\
    => n\n\
}\n";

    let formatted = format_with_comments(source);
    assert!(
        formatted.contains("} // inline shape"),
        "comment should follow the shape's closing brace: {formatted}"
    );
    assert!(
        formatted.contains("{ // inline flow"),
        "comment should follow the flow's opening brace: {formatted}"
    );
    assert!(
        formatted.contains("=> i32 // return type"),
        "comment should follow the return type: {formatted}"
    );
    assert_eq!(
        format_with_comments(&formatted),
        formatted,
        "comment placement must be idempotent: {formatted}"
    );
}

#[test]
fn comment_idempotence_edge_cases() {
    let cases = [
        (
            "own-line before item",
            "// own line\nflow main {\n    => 0\n}\n",
            "// own line",
        ),
        (
            "between fields",
            "shape S {\n    a: i32\n    // between\n    b: i32\n}\n",
            "// between",
        ),
        (
            "after last field",
            "shape S {\n    a: i32 // after last\n}\n",
            "// after last",
        ),
        (
            "inside empty body",
            "flow main {\n    // inside empty\n}\n",
            "// inside empty",
        ),
        (
            "EOF without newline",
            "flow main {\n    => 0\n} // eof",
            "// eof",
        ),
        (
            "// in string",
            "flow main {\n    => \"a // b\"\n}\n",
            "\"a // b\"",
        ),
    ];
    for (name, source, expected) in cases {
        let formatted = format_with_comments(source);
        assert!(
            formatted.contains(expected),
            "{name}: missing {expected:?} in: {formatted}"
        );
        let reformatted = format_with_comments(&formatted);
        assert_eq!(
            formatted, reformatted,
            "{name}: formatting must be idempotent: {formatted}"
        );
    }
}

fn comment_texts(source: &str) -> Vec<String> {
    let (_, comments) = tokenize_with_comments(source, "<test>").expect("source should lex");
    comments
        .iter()
        .map(|comment| comment.text.clone())
        .collect()
}

#[test]
fn formatting_repository_sources_preserves_comment_count() {
    let manifest = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut dirs = vec![manifest.join("examples"), manifest.join("stdlib")];
    let mut checked = 0;
    while let Some(dir) = dirs.pop() {
        for entry in std::fs::read_dir(&dir).expect("directory should be readable") {
            let path = entry.expect("entry should be readable").path();
            if path.is_dir() {
                dirs.push(path);
                continue;
            }
            if path.extension().is_none_or(|extension| extension != "loi") {
                continue;
            }
            let source = std::fs::read_to_string(&path).expect("source should be readable");
            let before = comment_texts(&source);
            let formatted = format_with_comments(&source);
            let after = comment_texts(&formatted);
            assert_eq!(
                before,
                after,
                "comment count changed for {}: {before:?} -> {after:?}",
                path.display()
            );
            assert_eq!(
                format_with_comments(&formatted),
                formatted,
                "formatting not idempotent for {}",
                path.display()
            );
            checked += 1;
        }
    }
    assert!(
        checked >= 20,
        "expected to check the repository .loi sources, found {checked}"
    );
}

#[test]
fn formats_quote_unquote_and_splice_stably() {
    let source = "comptime flow require_min\n    <- min: i32\n    => Code\n{\n    => quote {\n        if value < unquote(min) {\n            print_int(1)\n        }\n    }\n}\n\nflow main {\n    value <- 2\n    splice require_min(0)\n}\n";
    let formatted = assert_format_stable(source);
    assert!(formatted.contains("=> quote {"));
    assert!(formatted.contains("if value < unquote(min) {"));
    assert!(formatted.contains("splice require_min(0)"));
}
