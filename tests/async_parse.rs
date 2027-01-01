use loi::ast::*;
use loi::{format_program, parse, tokenize};

fn parse_source(source: &str) -> Program {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    parse(tokens).expect("source should parse")
}

#[test]
fn async_flow_and_await_parse_and_round_trip() {
    let source = "async flow compute\n    <- a: i32\n    => i32\n{\n    => a + 1\n}\n\nflow main\n    => i32\n{\n    task <- compute(41)\n    value <- await task\n    => value\n}\n";
    let program = parse_source(source);
    let compute = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Function(decl) if decl.name == "compute" => Some(decl),
            _ => None,
        })
        .expect("compute should parse");
    assert!(compute.async_);
    let main = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Function(decl) if decl.name == "main" => Some(decl),
            _ => None,
        })
        .expect("main should parse");
    let await_stmt = main
        .body
        .statements
        .iter()
        .find_map(|stmt| match &stmt.kind {
            StmtKind::Let { value: Some(Expr { kind: ExprKind::Await(_), .. }), .. } => Some(()),
            _ => None,
        });
    assert!(await_stmt.is_some(), "expected an await expression in main");

    let formatted = format_program(&program);
    assert!(
        formatted.contains("async flow compute"),
        "async modifier should round-trip:\n{formatted}"
    );
    assert!(
        formatted.contains("await task"),
        "await should round-trip:\n{formatted}"
    );
    let reparsed = format_program(&parse_source(&formatted));
    assert_eq!(formatted, reparsed, "async syntax should format idempotently");
}
