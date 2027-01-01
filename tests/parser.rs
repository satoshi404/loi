use loi::ast::*;
use loi::{format_program, parse, tokenize};

fn parse_source(source: &str) -> Program {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    parse(tokens).expect("source should parse")
}

fn reference_program() -> Program {
    parse_source(include_str!("../examples/particles.loi"))
}

#[test]
fn spans_carry_the_token_extent() {
    let program = parse_source("flow main => i32 {\n    => missing + 1\n}\n");
    let Item::Function(function) = &program.items[0] else {
        panic!("expected a function");
    };

    assert_eq!((function.span.line, function.span.column), (1, 1));
    assert_eq!(function.span.end_column, Some(5), "the span covers 'flow'");

    let StmtKind::Return(Some(value)) = &function.body.statements[0].kind else {
        panic!("expected a return statement");
    };
    assert_eq!((value.span.line, value.span.column), (2, 8));
    assert_eq!(
        value.span.end_column,
        Some(19),
        "the span covers the whole 'missing + 1' expression"
    );
}

#[test]
fn expression_spans_cover_whole_expressions() {
    let program = parse_source("flow main {\n    xs <- [1, 2, 3]\n    thing().field\n}\n");
    let Item::Function(function) = &program.items[0] else {
        panic!("expected a function");
    };

    let StmtKind::Let {
        value: Some(value), ..
    } = &function.body.statements[0].kind
    else {
        panic!("expected a binding with an initializer");
    };
    assert_eq!((value.span.line, value.span.column), (2, 11));
    assert_eq!(value.span.end_line(), 2);
    assert_eq!(value.span.end_column, Some(20), "covers '[1, 2, 3]'");

    let StmtKind::Expr(expr) = &function.body.statements[1].kind else {
        panic!("expected an expression statement");
    };
    assert_eq!((expr.span.line, expr.span.column), (3, 5));
    assert_eq!(expr.span.end_column, Some(18), "covers 'thing().field'");
}

#[test]
fn multi_line_expression_spans_record_the_end_line() {
    let program = parse_source("flow main {\n    xs <- [1,\n           2]\n}\n");
    let Item::Function(function) = &program.items[0] else {
        panic!("expected a function");
    };
    let StmtKind::Let {
        value: Some(value), ..
    } = &function.body.statements[0].kind
    else {
        panic!("expected a binding with an initializer");
    };
    assert_eq!((value.span.line, value.span.column), (2, 11));
    assert_eq!(value.span.end_line, Some(3));
    assert_eq!(value.span.end_column, Some(14));
}

fn function<'a>(program: &'a Program, name: &str) -> &'a FunctionDecl {
    program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Function(function) if function.name == name => Some(function),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing function {name}"))
}

fn interface<'a>(program: &'a Program, name: &str) -> &'a InterfaceDecl {
    program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Interface(interface) if interface.name == name => Some(interface),
            _ => None,
        })
        .unwrap_or_else(|| panic!("missing interface {name}"))
}

fn kind(expr: &Expr) -> &ExprKind {
    &expr.kind
}

#[test]
fn parses_the_reference_program() {
    let program = reference_program();
    assert_eq!(program.items.len(), 9);

    let names: Vec<&str> = program
        .items
        .iter()
        .filter_map(|item| match item {
            Item::Interface(interface) => Some(interface.name.as_str()),
            Item::Mark(mark) => Some(mark.name.as_str()),
            Item::Choice(choice) => Some(choice.name.as_str()),
            Item::Opaque(opaque) => Some(opaque.name.as_str()),
            Item::Function(function) => Some(function.name.as_str()),
            Item::Global(global) => Some(global.name.as_str()),
            Item::Import(_) => None,
        })
        .collect();

    assert_eq!(
        names,
        vec![
            "Vec2",
            "Particle",
            "World",
            "world_new",
            "clamp",
            "bounce",
            "step",
            "total_mass",
            "main",
        ]
    );
}

#[test]
fn parses_opaque_and_extern_flow_declarations() {
    let program = parse_source(
        "opaque Handle\n\
         \n\
         extern flow make\n\
             <- x: i32\n\
             => Handle\n\
         \n\
         extern flow release\n\
             <- h: Handle\n\
         \n\
         extern flow renamed as c_renamed\n\
             <- text: cstr\n\
             => i32\n",
    );

    let opaque = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Opaque(opaque) => Some(opaque),
            _ => None,
        })
        .expect("opaque declaration should parse");
    assert_eq!(opaque.name, "Handle");

    let make = function(&program, "make");
    assert!(make.external);
    assert_eq!(make.link_name, None);
    assert_eq!(make.params.len(), 1);
    assert_eq!(make.return_type, Some(Type::named("Handle")));

    let renamed = function(&program, "renamed");
    assert!(renamed.external);
    assert_eq!(renamed.link_name.as_deref(), Some("c_renamed"));

    let tokens = tokenize("extern flow bad {\n}\n", "<test>").expect("source should lex");
    assert!(
        parse(tokens).is_err(),
        "an extern flow must not have a body"
    );
}

#[test]
fn parses_imports_globals_strings_and_slice_literals() {
    let program = parse_source(
        "import \"stdlib/std.loi\"\n\
         GREETING: [u8] <- \"hi\\n\"\n\
         mut COUNT <- 2\n\
         flow main\n\
             => i32\n\
         {\n\
             typed: [i32] <- [i32: 1, 2]\n\
             inferred <- [10, 20]\n\
             => typed.len as i32 + inferred.len as i32\n\
         }\n",
    );

    let import = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Import(import) => Some(import),
            _ => None,
        })
        .expect("import should parse");
    let loi::ImportKind::Path { path, .. } = &import.kind else {
        panic!("expected path import");
    };
    assert_eq!(path, "stdlib/std.loi");

    let global = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Global(global) if global.name == "GREETING" => Some(global),
            _ => None,
        })
        .expect("greeting global should parse");
    assert!(!global.mutable);
    assert_eq!(global.ty, Some(Type::slice(Type::named("u8"))));
    assert_eq!(kind(&global.value), &ExprKind::String("hi\n".to_string()));

    let count = program
        .items
        .iter()
        .find_map(|item| match item {
            Item::Global(global) if global.name == "COUNT" => Some(global),
            _ => None,
        })
        .expect("count global should parse");
    assert!(count.mutable);
    assert_eq!(count.ty, None);

    let main = function(&program, "main");
    let StmtKind::Let {
        value: Some(typed), ..
    } = &main.body.statements[0].kind
    else {
        panic!("expected a typed let");
    };
    let ExprKind::SliceLiteral {
        element_type,
        elements,
    } = kind(typed)
    else {
        panic!("expected an explicit slice literal");
    };
    assert_eq!(element_type, &Some(Type::named("i32")));
    assert_eq!(elements.len(), 2);
    assert!(matches!(kind(&elements[0]), ExprKind::Int(text) if text == "1"));
    assert!(matches!(kind(&elements[1]), ExprKind::Int(text) if text == "2"));

    let StmtKind::Let {
        value: Some(inferred),
        ..
    } = &main.body.statements[1].kind
    else {
        panic!("expected an inferred let");
    };
    let ExprKind::SliceLiteral {
        element_type: None,
        elements,
    } = kind(inferred)
    else {
        panic!("expected an inferred slice literal");
    };
    assert_eq!(elements.len(), 2);
}

#[test]
fn parses_interfaces_and_field_defaults() {
    let program = reference_program();

    let vec2 = interface(&program, "Vec2");
    assert_eq!(vec2.fields.len(), 2);
    assert_eq!(vec2.fields[0].name, "x");
    assert_eq!(vec2.fields[0].ty, Type::named("f64"));

    let particle = interface(&program, "Particle");
    assert_eq!(particle.fields.len(), 4);
    let alive = &particle.fields[3];
    assert_eq!(alive.name, "alive");
    assert_eq!(alive.ty, Type::named("bool"));
    assert_eq!(
        alive.default.as_ref().map(kind),
        Some(&ExprKind::Bool(true))
    );

    let world = interface(&program, "World");
    assert_eq!(world.fields[0].ty, Type::slice(Type::named("Particle")));
    assert_eq!(
        world.fields[3].default.as_ref().map(kind),
        Some(&ExprKind::Int("0".to_string()))
    );
}

#[test]
fn parses_function_signatures() {
    let program = reference_program();

    let world_new = function(&program, "world_new");
    assert_eq!(world_new.visibility, Visibility::Visible);
    assert_eq!(world_new.return_type, None);
    assert_eq!(world_new.params.len(), 3);
    assert_eq!(world_new.params[0].direction, Direction::In);
    assert_eq!(world_new.params[0].name, "count");
    assert_eq!(world_new.params[1].name, "size");
    assert_eq!(world_new.params[2].direction, Direction::Out);
    assert_eq!(world_new.params[2].name, "w");
    assert_eq!(world_new.params[2].ty, Type::named("World"));

    let clamp = function(&program, "clamp");
    assert_eq!(clamp.visibility, Visibility::Hidden);
    assert_eq!(clamp.return_type, Some(Type::named("f64")));
    match &clamp.body.statements.last().unwrap().kind {
        StmtKind::Return(Some(value)) => assert_eq!(kind(value), &ExprKind::Ident("v".to_string())),
        other => panic!("expected return statement, got {other:?}"),
    }

    let step = function(&program, "step");
    assert_eq!(step.visibility, Visibility::Visible);
    assert_eq!(step.params[0].direction, Direction::Inout);

    let main = function(&program, "main");
    assert_eq!(main.return_type, Some(Type::named("i32")));
}

#[test]
fn parses_alloc_move_copy_and_literals() {
    let program = reference_program();
    let world_new = function(&program, "world_new");

    match &world_new.body.statements[0].kind {
        StmtKind::Let {
            mutable,
            name,
            ty,
            value,
        } => {
            assert!(*mutable);
            assert_eq!(name, "ps");
            assert_eq!(ty, &Some(Type::slice(Type::named("Particle"))));
            assert_eq!(value, &None);
        }
        other => panic!("expected 'var ps', got {other:?}"),
    }

    match &world_new.body.statements[1].kind {
        StmtKind::Expr(Expr {
            kind:
                ExprKind::Alloc {
                    target,
                    element_type,
                    count,
                },
            ..
        }) => {
            assert_eq!(kind(target), &ExprKind::Ident("ps".to_string()));
            assert_eq!(element_type, &Type::named("Particle"));
            assert_eq!(kind(count), &ExprKind::Ident("count".to_string()));
        }
        other => panic!("expected alloc expression, got {other:?}"),
    }

    match &world_new.body.statements[3].kind {
        StmtKind::Assign {
            target,
            op: AssignOp::Assign,
            value,
        } => {
            match kind(target) {
                ExprKind::Member { base, field } => {
                    assert_eq!(kind(base), &ExprKind::Ident("w".to_string()));
                    assert_eq!(field, "particles");
                }
                other => panic!("expected member assignment target, got {other:?}"),
            }
            match kind(value) {
                ExprKind::Move(value) => {
                    assert_eq!(kind(value), &ExprKind::Ident("ps".to_string()))
                }
                other => panic!("expected move expression, got {other:?}"),
            }
        }
        other => panic!("expected move assignment, got {other:?}"),
    }

    match &world_new.body.statements[5].kind {
        StmtKind::Assign { value, .. } => match kind(value) {
            ExprKind::Copy(value) => {
                assert_eq!(kind(value), &ExprKind::Ident("size".to_string()))
            }
            other => panic!("expected copy expression, got {other:?}"),
        },
        other => panic!("expected copy assignment, got {other:?}"),
    }
}

#[test]
fn parses_for_range_and_foreach() {
    let program = reference_program();
    let world_new = function(&program, "world_new");

    match &world_new.body.statements[2].kind {
        StmtKind::ForRange {
            variable,
            start,
            end,
            body,
        } => {
            assert_eq!(variable, "i");
            assert_eq!(kind(start), &ExprKind::Int("0".to_string()));
            assert_eq!(kind(end), &ExprKind::Ident("count".to_string()));

            match &body.statements[0].kind {
                StmtKind::Assign { target, value, .. } => {
                    match kind(target) {
                        ExprKind::Index { base, index } => {
                            assert_eq!(kind(base), &ExprKind::Ident("ps".to_string()));
                            assert_eq!(kind(index), &ExprKind::Ident("i".to_string()));
                        }
                        other => panic!("expected index target, got {other:?}"),
                    }
                    match kind(value) {
                        ExprKind::InterfaceLiteral { name, fields, .. } => {
                            assert_eq!(name, "Particle");
                            assert_eq!(fields.len(), 3);
                            assert_eq!(fields[0].name, "pos");
                            assert_eq!(fields[1].name, "vel");
                            assert_eq!(fields[2].name, "mass");
                        }
                        other => panic!("expected particle literal, got {other:?}"),
                    }
                }
                other => panic!("expected particle literal assignment, got {other:?}"),
            }
        }
        other => panic!("expected for-range statement, got {other:?}"),
    }

    let step = function(&program, "step");
    match &step.body.statements[1].kind {
        StmtKind::ForEach {
            direction,
            variable,
            iterable,
            ..
        } => {
            assert_eq!(*direction, Direction::Inout);
            assert_eq!(variable, "p");
            match kind(iterable) {
                ExprKind::Member { base, field } => {
                    assert_eq!(kind(base), &ExprKind::Ident("w".to_string()));
                    assert_eq!(field, "particles");
                }
                other => panic!("expected member iterable, got {other:?}"),
            }
        }
        other => panic!("expected foreach statement, got {other:?}"),
    }
}

#[test]
fn parses_indexed_foreach() {
    let program = parse_source(
        "flow main {\n    for i, <-> item in items {\n        item = i\n    }\n    for j, <- value in items {\n    }\n}\n",
    );
    let Item::Function(function) = &program.items[0] else {
        panic!("expected a function");
    };

    match &function.body.statements[0].kind {
        StmtKind::ForEach {
            index,
            direction,
            variable,
            ..
        } => {
            assert_eq!(index.as_deref(), Some("i"));
            assert_eq!(*direction, Direction::Inout);
            assert_eq!(variable, "item");
        }
        other => panic!("expected indexed foreach, got {other:?}"),
    }

    match &function.body.statements[1].kind {
        StmtKind::ForEach {
            index,
            direction,
            variable,
            ..
        } => {
            assert_eq!(index.as_deref(), Some("j"));
            assert_eq!(*direction, Direction::In);
            assert_eq!(variable, "value");
        }
        other => panic!("expected indexed foreach, got {other:?}"),
    }
}

#[test]
fn rejects_indexed_foreach_without_a_direction() {
    let tokens = tokenize(
        "flow main {\n    mut values <- [i32: 1]\n    for i, item in values {\n    }\n}\n",
        "<test>",
    )
    .expect("source should lex");
    let error = parse(tokens).unwrap_err();
    assert!(
        error
            .message
            .contains("expected '<-' or '<->' after the index binding"),
        "unexpected error: {error}"
    );
}

#[test]
fn parses_main_and_protect() {
    let program = reference_program();
    let main = function(&program, "main");

    match &main.body.statements[1].kind {
        StmtKind::Protect(block) => {
            assert_eq!(block.statements.len(), 4);
            assert!(matches!(block.statements[0].kind, StmtKind::Let { .. }));
            assert!(matches!(
                block.statements[1].kind,
                StmtKind::Expr(Expr {
                    kind: ExprKind::Call { .. },
                    ..
                })
            ));
            assert!(matches!(
                block.statements[2].kind,
                StmtKind::ForRange { .. }
            ));
            assert!(matches!(
                block.statements[3].kind,
                StmtKind::Assign {
                    op: AssignOp::Assign,
                    ..
                }
            ));
        }
        other => panic!("expected protect block, got {other:?}"),
    }
}

#[test]
fn if_header_does_not_swallow_the_block_as_a_literal() {
    let program = parse_source(
        "flow f\n\
             <- x: bool\n\
         {\n\
             if x {\n\
                 => 1\n\
             }\n\
         }",
    );
    let function = function(&program, "f");

    match &function.body.statements[0].kind {
        StmtKind::If {
            condition,
            then_block,
            else_branch,
        } => {
            assert_eq!(kind(condition), &ExprKind::Ident("x".to_string()));
            assert_eq!(then_block.statements.len(), 1);
            match &then_block.statements[0].kind {
                StmtKind::Return(Some(value)) => {
                    assert_eq!(kind(value), &ExprKind::Int("1".to_string()))
                }
                other => panic!("expected return, got {other:?}"),
            }
            assert_eq!(else_branch, &None);
        }
        other => panic!("expected if statement, got {other:?}"),
    }
}

#[test]
fn block_starting_with_typed_binding_is_not_a_shape_literal() {
    let program = parse_source(
        "flow f\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    if a != b {\n        x: i32 <- 3\n        => x\n    }\n    => 0\n}\n",
    );
    let flow = function(&program, "f");
    let StmtKind::If { then_block, .. } = &flow.body.statements[0].kind else {
        panic!("expected if statement");
    };
    assert!(matches!(then_block.statements[0].kind, StmtKind::Let { .. }));

    // A real shape literal that starts with `field: value` still parses.
    let program = parse_source(
        "shape P { x: i32 }\nflow f\n    => i32\n{\n    p <- P { x: 1 }\n    => p.x\n}\n",
    );
    let flow = function(&program, "f");
    let StmtKind::Let { value: Some(value), .. } = &flow.body.statements[0].kind else {
        panic!("expected let with a shape literal");
    };
    assert!(matches!(kind(value), ExprKind::InterfaceLiteral { name, .. } if name == "P"));
}

#[test]
fn parses_while_let_and_else_if() {
    let program = parse_source(
        "flow f {\n\
             x: i32 <- 0\n\
             while x < 3 {\n\
                 x += 1\n\
             }\n\
             if x == 3 {\n\
                 => 1\n\
             } else if x > 3 {\n\
                 => 2\n\
             } else {\n\
                 => 3\n\
             }\n\
         }",
    );
    let function = function(&program, "f");

    match &function.body.statements[0].kind {
        StmtKind::Let {
            mutable,
            name,
            ty,
            value,
        } => {
            assert!(!mutable);
            assert_eq!(name, "x");
            assert_eq!(ty, &Some(Type::named("i32")));
            assert_eq!(
                value.as_ref().map(kind),
                Some(&ExprKind::Int("0".to_string()))
            );
        }
        other => panic!("expected let statement, got {other:?}"),
    }

    assert!(matches!(
        function.body.statements[1].kind,
        StmtKind::While { .. }
    ));

    match &function.body.statements[2].kind {
        StmtKind::If {
            else_branch: Some(ElseBranch::If(inner)),
            ..
        } => match &inner.kind {
            StmtKind::If {
                else_branch: Some(ElseBranch::Block(_)),
                ..
            } => {}
            other => panic!("expected final else block, got {other:?}"),
        },
        other => panic!("expected else-if chain, got {other:?}"),
    }
}

#[test]
fn reports_missing_parameter_direction() {
    let tokens = tokenize("flow f(x: i32) {}", "<test>").unwrap();
    let error = parse(tokens).unwrap_err();
    assert!(error.message.contains("parameter direction"));
}

#[test]
fn reports_missing_statement_separator() {
    let tokens = tokenize("flow f { mut x: i32 mut y: i32 }", "<test>").unwrap();
    let error = parse(tokens).unwrap_err();
    assert!(error.message.contains("expected newline"));
}

#[test]
fn both_reference_files_describe_the_same_program() {
    let reference = parse_source(include_str!("../examples/particles.loi"));
    let flow = parse_source(include_str!("../examples/flow_syntax.loi"));

    assert_eq!(format_program(&reference), format_program(&flow));
}

#[test]
fn parses_flow_syntax_declarations() {
    let program = parse_source(include_str!("../examples/flow_syntax.loi"));

    let vec2 = interface(&program, "Vec2");
    // No visibility modifier means `sealed` (hidden is the default).
    assert_eq!(vec2.visibility, Visibility::Hidden);
    assert_eq!(vec2.fields.len(), 2);

    let world_new = function(&program, "world_new");
    assert_eq!(world_new.visibility, Visibility::Visible);
    assert_eq!(world_new.return_type, None);
    let directions: Vec<Direction> = world_new.params.iter().map(|p| p.direction).collect();
    assert_eq!(
        directions,
        vec![Direction::In, Direction::In, Direction::Out]
    );
    assert_eq!(world_new.params[0].name, "count");
    assert_eq!(world_new.params[2].name, "w");

    let clamp = function(&program, "clamp");
    assert_eq!(clamp.visibility, Visibility::Hidden);
    assert_eq!(clamp.return_type, Some(Type::named("f64")));

    let step = function(&program, "step");
    assert_eq!(step.params[0].direction, Direction::Inout);

    let main = function(&program, "main");
    assert_eq!(main.return_type, Some(Type::named("i32")));

    match &world_new.body.statements[0].kind {
        StmtKind::Let {
            mutable,
            name,
            ty,
            value,
        } => {
            assert!(*mutable);
            assert_eq!(name, "ps");
            assert_eq!(ty, &Some(Type::slice(Type::named("Particle"))));
            assert_eq!(value, &None);
        }
        other => panic!("expected flow binding, got {other:?}"),
    }

    match &world_new.body.statements[1].kind {
        StmtKind::Expr(Expr {
            kind: ExprKind::Alloc { target, .. },
            ..
        }) => assert_eq!(kind(target), &ExprKind::Ident("ps".to_string())),
        other => panic!("expected alloc expression, got {other:?}"),
    }

    match &world_new.body.statements[2].kind {
        StmtKind::ForRange { variable, .. } => assert_eq!(variable, "i"),
        other => panic!("expected for-range statement, got {other:?}"),
    }

    let StmtKind::ForRange { body, .. } = &world_new.body.statements[2].kind else {
        unreachable!()
    };
    match &body.statements[0].kind {
        StmtKind::Assign { value, .. } => match kind(value) {
            ExprKind::InterfaceLiteral { name, fields, .. } => {
                assert_eq!(name, "Particle");
                assert_eq!(fields.len(), 3);
                match kind(&fields[0].value) {
                    ExprKind::InterfaceLiteral { name, .. } => assert_eq!(name, "Vec2"),
                    other => panic!("expected Vec2 shape literal, got {other:?}"),
                }
            }
            other => panic!("expected Particle shape literal, got {other:?}"),
        },
        other => panic!("expected shape literal assignment, got {other:?}"),
    }

    match &step.body.statements[1].kind {
        StmtKind::ForEach {
            direction,
            variable,
            ..
        } => {
            assert_eq!(*direction, Direction::Inout);
            assert_eq!(variable, "p");
        }
        other => panic!("expected foreach statement, got {other:?}"),
    }

    let total_mass = function(&program, "total_mass");
    match &total_mass.body.statements[0].kind {
        StmtKind::Let {
            mutable,
            name,
            value,
            ..
        } => {
            assert!(*mutable);
            assert_eq!(name, "m");
            assert_eq!(
                value.as_ref().map(kind),
                Some(&ExprKind::Int("0".to_string()))
            );
        }
        other => panic!("expected `mut m: f64 <- 0`, got {other:?}"),
    }

    // `give` and `clone` map onto the ownership AST nodes.
    match &world_new.body.statements[3].kind {
        StmtKind::Assign { value, .. } => {
            assert!(matches!(kind(value), ExprKind::Move(_)));
        }
        other => panic!("expected ownership transfer, got {other:?}"),
    }
    match &world_new.body.statements[5].kind {
        StmtKind::Assign { value, .. } => {
            assert!(matches!(kind(value), ExprKind::Copy(_)));
        }
        other => panic!("expected clone, got {other:?}"),
    }
}

#[test]
fn parses_typed_slice_literals_in_flow_syntax() {
    let program = parse_source("flow f\n    => [i32]\n{\n    => [i32: 1, 2, 3]\n}\n");
    let function = function(&program, "f");

    match &function.body.statements[0].kind {
        StmtKind::Return(Some(value)) => match kind(value) {
            ExprKind::SliceLiteral {
                element_type,
                elements,
            } => {
                assert_eq!(element_type, &Some(Type::named("i32")));
                assert_eq!(elements.len(), 3);
            }
            other => panic!("expected typed slice literal, got {other:?}"),
        },
        other => panic!("expected return, got {other:?}"),
    }
}

#[test]
fn parses_bounded_type_params() {
    let program = parse_source(
        "shape Pair<T: Copy> [\n    first: T\n    second: T\n]\n\nflow find<T: Clone + Eq, U>\n    <- xs: [T]\n    <- needle: U\n{\n}\n",
    );

    let pair = interface(&program, "Pair");
    assert_eq!(pair.type_params.len(), 1);
    assert_eq!(pair.type_params[0].name, "T");
    assert_eq!(pair.type_params[0].bounds, vec![TypeBound::Copy]);

    let find = function(&program, "find");
    assert_eq!(find.type_params.len(), 2);
    assert_eq!(find.type_params[0].name, "T");
    assert_eq!(
        find.type_params[0].bounds,
        vec![TypeBound::Clone, TypeBound::Eq]
    );
    assert_eq!(find.type_params[1].name, "U");
    assert!(find.type_params[1].bounds.is_empty());
}

#[test]
fn parses_ord_and_rejects_unknown_type_param_bound() {
    let tokens = tokenize("flow f<T: Clone + Ord> {\n}\n", "<test>").expect("source should lex");
    let program = parse(tokens).expect("Ord is a valid constraint");
    let Item::Function(decl) = &program.items[0] else {
        panic!("expected a flow declaration");
    };
    assert_eq!(
        decl.type_params[0].bounds,
        vec![TypeBound::Clone, TypeBound::Ord]
    );

    let tokens = tokenize("flow f<T: Hash> {\n}\n", "<test>").expect("source should lex");
    let error = parse(tokens).expect_err("an unknown constraint should fail to parse");
    assert!(
        error.message.contains("unknown constraint 'Hash'"),
        "unexpected error: {error}"
    );
}

#[test]
fn parses_generic_shapes_flows_and_calls() {
    let program = parse_source(
        "shape Vec<T> [\n    data: [T]\n    len: u64\n]\n\nflow push<T>\n    <-> xs: Vec<T>\n    <- value: T\n{\n}\n\nflow main\n    => i32\n{\n    mut v <- Vec<i32>[ data: [i32:], len: 0 ]\n    push<i32>(<-> v, 7)\n    => 0\n}\n",
    );

    let vec = interface(&program, "Vec");
    assert_eq!(vec.type_params.len(), 1);
    assert_eq!(vec.type_params[0].name, "T");
    assert!(vec.type_params[0].bounds.is_empty());
    assert_eq!(vec.fields[0].ty, Type::slice(Type::named("T")));

    let push = function(&program, "push");
    assert_eq!(push.type_params.len(), 1);
    assert_eq!(push.type_params[0].name, "T");
    assert!(push.type_params[0].bounds.is_empty());
    assert_eq!(
        push.params[0].ty,
        Type::generic("Vec", vec![Type::named("T")])
    );

    let main = function(&program, "main");
    match &main.body.statements[0].kind {
        StmtKind::Let {
            value: Some(value), ..
        } => match kind(value) {
            ExprKind::InterfaceLiteral {
                name,
                type_args,
                fields,
            } => {
                assert_eq!(name, "Vec");
                assert_eq!(type_args, &vec![Type::named("i32")]);
                assert_eq!(fields.len(), 2);
            }
            other => panic!("expected generic shape literal, got {other:?}"),
        },
        other => panic!("expected let statement, got {other:?}"),
    }

    match &main.body.statements[1].kind {
        StmtKind::Expr(expr) => match kind(expr) {
            ExprKind::Call {
                type_args, args, ..
            } => {
                assert_eq!(type_args, &vec![Type::named("i32")]);
                assert_eq!(args.len(), 2);
            }
            other => panic!("expected generic call, got {other:?}"),
        },
        other => panic!("expected expression statement, got {other:?}"),
    }
}

#[test]
fn parses_nested_generic_types_with_shift_tokens() {
    let program = parse_source(
        "shape Vec<T> [\n    data: [T]\n    len: u64\n]\n\nflow f\n    <- xs: Vec<Vec<i32>>\n{\n}\n",
    );

    let f = function(&program, "f");
    assert_eq!(
        f.params[0].ty,
        Type::generic("Vec", vec![Type::generic("Vec", vec![Type::named("i32")])])
    );
}

#[test]
fn parses_comptime_flows_and_expressions() {
    let program = parse_source(
        "comptime flow twice\n    <- x: i32\n    => i32\n{\n    => x * 2\n}\n\nflow main\n    => i32\n{\n    => comptime twice(21)\n}\n",
    );

    let twice = function(&program, "twice");
    assert!(twice.comptime);

    let main = function(&program, "main");
    match &main.body.statements[0].kind {
        StmtKind::Return(Some(value)) => match kind(value) {
            ExprKind::Comptime(inner) => {
                assert!(matches!(kind(inner), ExprKind::Call { .. }));
            }
            other => panic!("expected comptime expression, got {other:?}"),
        },
        other => panic!("expected return, got {other:?}"),
    }
}

#[test]
fn parses_nested_generic_call_arguments_after_a_shift_split() {
    let program = parse_source(
        "shape Vec<T> [\n    data: [T]\n    len: u64\n]\n\nflow id<T>\n    <- x: T\n    => u64\n{\n    => 0\n}\n\nflow main\n    => i32\n{\n    v <- Vec<Vec<i32>>[ data: [Vec<i32>:], len: 0 ]\n    w <- id<Vec<Vec<i32>>>(v)\n    => w as i32\n}\n",
    );

    let main = function(&program, "main");
    let StmtKind::Let {
        value: Some(value), ..
    } = &main.body.statements[1].kind
    else {
        panic!("expected let statement");
    };
    match kind(value) {
        ExprKind::Call { type_args, .. } => {
            assert_eq!(
                type_args,
                &vec![Type::generic(
                    "Vec",
                    vec![Type::generic("Vec", vec![Type::named("i32")])]
                )]
            );
        }
        other => panic!("expected generic call, got {other:?}"),
    }
}

#[test]
fn comparisons_and_shifts_do_not_consume_generic_angle_brackets() {
    let program = parse_source(
        "flow f\n    <- a: i32\n    <- b: i32\n    <- x: i32\n    <- y: i32\n    <- z: i32\n    <- w: i32\n    => bool\n{\n    r <- a >> 1\n    s <- a << 2\n    => a < b and x < y and z > w and r > s\n}\n",
    );

    let f = function(&program, "f");
    let StmtKind::Let {
        value: Some(value), ..
    } = &f.body.statements[0].kind
    else {
        panic!("expected shift binding");
    };
    assert!(matches!(
        kind(value),
        ExprKind::Binary {
            op: BinaryOp::Shr,
            ..
        }
    ));

    let StmtKind::Return(Some(value)) = &f.body.statements[2].kind else {
        panic!("expected return");
    };
    // The top-level `and` chain keeps the comparisons as nested binaries.
    let mut seen = Vec::new();
    collect_binary_ops(value, &mut seen);
    for op in [BinaryOp::Lt, BinaryOp::Gt] {
        assert!(seen.contains(&op), "missing {op:?} in {seen:?}");
    }
}

#[test]
fn parses_mark_and_choice_declarations() {
    let program =
        parse_source("mark Color [ Red, Green, Blue ]\nchoice Result [ Ok: i32, Err: i64 ]\n");

    let Item::Mark(mark) = &program.items[0] else {
        panic!("expected a mark declaration");
    };
    assert_eq!(mark.name, "Color");
    assert_eq!(mark.visibility, Visibility::Hidden);
    assert_eq!(
        mark.variants
            .iter()
            .map(|v| v.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Red", "Green", "Blue"]
    );

    let Item::Choice(choice) = &program.items[1] else {
        panic!("expected a choice declaration");
    };
    assert_eq!(choice.name, "Result");
    assert_eq!(choice.variants.len(), 2);
    assert_eq!(choice.variants[0].name, "Ok");
    assert_eq!(choice.variants[0].ty, Some(Type::named("i32")));
    assert_eq!(choice.variants[1].name, "Err");
    assert_eq!(choice.variants[1].ty, Some(Type::named("i64")));
}

#[test]
fn parses_brace_mark_and_choice_declarations() {
    let program =
        parse_source("mark Color { Red, Green, Blue }\nchoice Result { Ok: i32, Err: i64 }\n");

    let Item::Mark(mark) = &program.items[0] else {
        panic!("expected a mark declaration");
    };
    assert_eq!(mark.name, "Color");
    assert_eq!(
        mark.variants
            .iter()
            .map(|v| v.name.as_str())
            .collect::<Vec<_>>(),
        vec!["Red", "Green", "Blue"]
    );

    let Item::Choice(choice) = &program.items[1] else {
        panic!("expected a choice declaration");
    };
    assert_eq!(choice.name, "Result");
    assert_eq!(choice.variants.len(), 2);
    assert_eq!(choice.variants[0].name, "Ok");
    assert_eq!(choice.variants[0].ty, Some(Type::named("i32")));
    assert_eq!(choice.variants[1].name, "Err");
    assert_eq!(choice.variants[1].ty, Some(Type::named("i64")));
}

#[test]
fn parses_generic_choice_and_payload_free_variants() {
    let program = parse_source(
        "open choice Option<T> { Some: T, None }\nchoice Result<T, E> { Ok: T, Err: E }\n",
    );
    let Item::Choice(option) = &program.items[0] else {
        panic!("expected choice Option");
    };
    assert_eq!(option.name, "Option");
    assert_eq!(option.visibility, Visibility::Visible);
    assert_eq!(option.type_params.len(), 1);
    assert_eq!(option.type_params[0].name, "T");
    assert_eq!(option.variants.len(), 2);
    assert_eq!(option.variants[0].name, "Some");
    assert!(matches!(
        &option.variants[0].ty,
        Some(Type::Named(name, _)) if name == "T"
    ));
    assert_eq!(option.variants[1].name, "None");
    assert_eq!(option.variants[1].ty, None);

    let Item::Choice(result) = &program.items[1] else {
        panic!("expected choice Result");
    };
    assert_eq!(result.type_params.len(), 2);
    assert_eq!(result.type_params[0].name, "T");
    assert_eq!(result.type_params[1].name, "E");
    assert_eq!(result.variants.len(), 2);
    assert!(matches!(
        &result.variants[0].ty,
        Some(Type::Named(name, _)) if name == "T"
    ));
    assert!(matches!(
        &result.variants[1].ty,
        Some(Type::Named(name, _)) if name == "E"
    ));
}

#[test]
fn parses_generic_choice_syntax_example() {
    let program = parse_source(include_str!("../examples/generic_choice_syntax.loi"));
    assert!(program.items.iter().any(|item| matches!(item, Item::Choice(choice) if choice.name == "Option" && choice.variants.len() == 2)));
}

#[test]
fn parses_generic_choice_variant_references() {
    let program = parse_source(
        "flow main {\n    a <- Option<i32>.Some(5)\n    b <- Option<i32>.None\n    if a is Option<i32>.Some {\n        print_int(a.Some)\n    }\n}\n",
    );
    let main = function(&program, "main");
    let StmtKind::Let {
        value: Some(value), ..
    } = &main.body.statements[0].kind
    else {
        panic!("expected a binding");
    };
    let ExprKind::Call { callee, .. } = &value.kind else {
        panic!("expected a constructor call");
    };
    let ExprKind::Member { base, field } = &callee.kind else {
        panic!("expected a member callee");
    };
    assert_eq!(field, "Some");
    let ExprKind::GenericType { name, type_args } = &base.kind else {
        panic!("expected a generic type base");
    };
    assert_eq!(name, "Option");
    assert_eq!(type_args, &vec![Type::named("i32")]);
}

#[test]
fn parses_mark_and_choice_with_newlines_and_visibility() {
    let program = parse_source(
        "open mark Flag [\n    On\n    Off\n]\nsealed choice Maybe [\n    Some: i32,\n    None: bool,\n]\n",
    );
    let Item::Mark(mark) = &program.items[0] else {
        panic!("expected mark");
    };
    assert_eq!(mark.visibility, Visibility::Visible);
    assert_eq!(mark.variants.len(), 2);
    let Item::Choice(choice) = &program.items[1] else {
        panic!("expected choice");
    };
    assert_eq!(choice.visibility, Visibility::Hidden);
    assert_eq!(choice.variants.len(), 2);
}

#[test]
fn parses_variant_reference_constructor_and_is() {
    let program = parse_source(
        "flow main {\n    c <- Color.Green\n    r <- Result.Ok(42)\n    if r is Result.Ok {\n        print_int(r.Ok)\n    }\n}\n",
    );
    let main = function(&program, "main");

    let StmtKind::Let {
        value: Some(value), ..
    } = &main.body.statements[0].kind
    else {
        panic!("expected binding");
    };
    assert!(matches!(
        kind(value),
        ExprKind::Member { field, .. } if field == "Green"
    ));

    let StmtKind::Let {
        value: Some(value), ..
    } = &main.body.statements[1].kind
    else {
        panic!("expected binding");
    };
    assert!(matches!(kind(value), ExprKind::Call { .. }));

    let StmtKind::If { condition, .. } = &main.body.statements[2].kind else {
        panic!("expected if");
    };
    assert!(matches!(
        kind(condition),
        ExprKind::Binary {
            op: BinaryOp::Is,
            ..
        }
    ));
}

#[test]
fn parses_open_import_reexports() {
    let program = parse_source("open import \"stdlib/core/option.loi\" as core\n");
    let Item::Import(import) = &program.items[0] else {
        panic!("expected an import");
    };
    assert!(import.public);
    let loi::ImportKind::Path { path, alias, .. } = &import.kind else {
        panic!("expected path import");
    };
    assert_eq!(path, "stdlib/core/option.loi");
    assert_eq!(alias.as_ref().map(|name| name.name.as_str()), Some("core"));
}

fn import_names(names: &[loi::ImportName]) -> Vec<&str> {
    names.iter().map(|name| name.name.as_str()).collect()
}

#[test]
fn parses_logical_and_grouped_imports() {
    let program = parse_source(
        "import std::fmt\nimport std::fmt as format\nimport std::{fmt, vec}\nimport std::{fmt as f, vec as v, str as string}\nopen import os::{file, path}\nimport std::fmt::{print as put}\n",
    );
    let Item::Import(a) = &program.items[0] else {
        panic!("expected import");
    };
    let loi::ImportKind::Logical { segments, alias } = &a.kind else {
        panic!("expected logical");
    };
    assert_eq!(import_names(segments), ["std", "fmt"]);
    assert_eq!(alias, &None);
    assert!(!a.public);

    let Item::Import(b) = &program.items[1] else {
        panic!("expected import");
    };
    let loi::ImportKind::Logical { segments, alias } = &b.kind else {
        panic!("expected logical");
    };
    assert_eq!(import_names(segments), ["std", "fmt"]);
    assert_eq!(
        alias.as_ref().map(|name| name.name.as_str()),
        Some("format")
    );

    let Item::Import(c) = &program.items[2] else {
        panic!("expected import");
    };
    let loi::ImportKind::Group { base, items } = &c.kind else {
        panic!("expected group");
    };
    assert_eq!(import_names(base), ["std"]);
    assert_eq!(items.len(), 2);
    assert_eq!(items[0].name.name, "fmt");
    assert_eq!(items[0].alias, None);
    assert_eq!(items[1].name.name, "vec");

    let Item::Import(d) = &program.items[3] else {
        panic!("expected import");
    };
    let loi::ImportKind::Group { base, items } = &d.kind else {
        panic!("expected group");
    };
    assert_eq!(import_names(base), ["std"]);
    assert_eq!(
        items
            .iter()
            .map(|item| item.alias.as_ref().map(|name| name.name.as_str()))
            .collect::<Vec<_>>(),
        [Some("f"), Some("v"), Some("string")]
    );
    assert_eq!(items[2].name.name, "str");

    let Item::Import(e) = &program.items[4] else {
        panic!("expected import");
    };
    assert!(e.public);
    let loi::ImportKind::Group { base, items } = &e.kind else {
        panic!("expected group");
    };
    assert_eq!(import_names(base), ["os"]);
    assert_eq!(items[0].name.name, "file");
    assert_eq!(items[1].name.name, "path");

    let Item::Import(f) = &program.items[5] else {
        panic!("expected import");
    };
    let loi::ImportKind::Group { base, items } = &f.kind else {
        panic!("expected group");
    };
    assert_eq!(import_names(base), ["std", "fmt"]);
    assert_eq!(items[0].name.name, "print");
    assert_eq!(
        items[0].alias.as_ref().map(|name| name.name.as_str()),
        Some("put")
    );
}

#[test]
fn import_names_and_declaration_spans_are_precise() {
    let program = parse_source("import std::fmt as format\nimport std::{fmt as f, vec}\n");

    let Item::Import(first) = &program.items[0] else {
        panic!("expected the first import");
    };
    let loi::ImportKind::Logical { segments, alias } = &first.kind else {
        panic!("expected a logical import");
    };
    assert_eq!(segments[0].name, "std");
    assert_eq!(segments[0].span.column, 8);
    assert_eq!(segments[0].span.end_column, Some(11));
    assert_eq!(segments[1].name, "fmt");
    assert_eq!(segments[1].span.column, 13);
    assert_eq!(segments[1].span.end_column, Some(16));
    let alias = alias.as_ref().expect("the first import has an alias");
    assert_eq!(alias.name, "format");
    assert_eq!(alias.span.column, 20);
    assert_eq!(alias.span.end_column, Some(26));
    assert_eq!(first.span.end_column, Some(26));

    let Item::Import(second) = &program.items[1] else {
        panic!("expected the second import");
    };
    let loi::ImportKind::Group { base, items } = &second.kind else {
        panic!("expected a grouped import");
    };
    assert_eq!(base[0].span.column, 8);
    assert_eq!(items[0].name.span.column, 14);
    assert_eq!(items[0].alias.as_ref().expect("alias").span.column, 21);
    assert_eq!(second.span.end_column, Some(28));
}

#[test]
fn rejects_malformed_grouped_imports() {
    for source in [
        "import std::{}\n",
        "import std::{fmt\n",
        "import std::{fmt vec}\n",
        "import std::{fmt as}\n",
    ] {
        let tokens = tokenize(source, "<test>").expect("source should lex");
        assert!(
            parse(tokens).is_err(),
            "malformed import accepted: {source}"
        );
    }
}

#[test]
fn parses_import_aliases_and_qualified_names() {
    let program = parse_source(
        r#"import "stdlib/math.loi" as m
import "stdlib/geo.loi"

flow main
    <- p: m::Point
    => i32
{
    v <- m::sum<i32>([i32: 1, 2])
    q <- m::Point[ x: 1 ]
    if v != geo::origin { => 1 }
    => v
}
"#,
    );

    let Item::Import(first) = &program.items[0] else {
        panic!("expected an import");
    };
    let loi::ImportKind::Path { path, alias, .. } = &first.kind else {
        panic!("expected path import");
    };
    assert_eq!(path, "stdlib/math.loi");
    assert_eq!(alias.as_ref().map(|name| name.name.as_str()), Some("m"));

    let Item::Import(second) = &program.items[1] else {
        panic!("expected a second import");
    };
    let loi::ImportKind::Path { path, alias, .. } = &second.kind else {
        panic!("expected path import");
    };
    assert_eq!(path, "stdlib/geo.loi");
    assert_eq!(alias, &None);

    let Item::Function(main) = &program.items[2] else {
        panic!("expected main");
    };
    assert_eq!(main.name, "main");
    assert_eq!(main.params[0].ty, Type::named("m::Point"));

    let StmtKind::Let {
        value: Some(value), ..
    } = &main.body.statements[0].kind
    else {
        panic!("expected the call binding");
    };
    let ExprKind::Call { callee, .. } = kind(value) else {
        panic!("expected a call");
    };
    assert_eq!(kind(callee), &ExprKind::Ident("m::sum".to_string()));

    let StmtKind::Let {
        value: Some(value), ..
    } = &main.body.statements[1].kind
    else {
        panic!("expected the shape literal");
    };
    match kind(value) {
        ExprKind::InterfaceLiteral { name, .. } => assert_eq!(name, "m::Point"),
        other => panic!("expected a shape literal, got {other:?}"),
    }

    let StmtKind::If { condition, .. } = &main.body.statements[2].kind else {
        panic!("expected an if");
    };
    assert!(format!("{:?}", kind(condition)).contains("geo::origin"));
}

fn collect_binary_ops(expr: &Expr, ops: &mut Vec<BinaryOp>) {
    if let ExprKind::Binary { op, left, right } = kind(expr) {
        ops.push(*op);
        collect_binary_ops(left, ops);
        collect_binary_ops(right, ops);
    }
}

#[test]
fn parses_quote_unquote_and_splice() {
    let program = parse_source(
        "comptime flow require_range\n    <- min: i32\n    => Code\n{\n    => quote {\n        if value < unquote(min) {\n            print_int(1)\n        }\n    }\n}\n\nflow main {\n    value <- 2\n    splice require_range(0)\n}\n",
    );

    let Item::Function(builder) = &program.items[0] else {
        panic!("expected a comptime flow");
    };
    assert!(builder.comptime);
    let StmtKind::Return(Some(quoted)) = &builder.body.statements[0].kind else {
        panic!("expected a quoted code value");
    };
    let ExprKind::Quote(block) = &quoted.kind else {
        panic!("expected quote to produce a code block");
    };
    assert!(matches!(block.statements[0].kind, StmtKind::If { .. }));

    let Item::Function(main) = &program.items[1] else {
        panic!("expected main flow");
    };
    assert!(matches!(main.body.statements[1].kind, StmtKind::Splice(_)));
}

#[test]
fn parses_with_blocks_on_declarations() {
    let program = parse_source(
        "with {\n    align: 16\n    packed: true\n}\nshape Packet {\n    tag: u8\n    value: u32\n}\n\nwith { align: 32 }\nCOUNT: i32 <- 7\n\nwith { inline: true }\nflow add\n    <- a: i32\n    <- b: i32\n    => i32\n{\n    => a + b\n}\n",
    );

    let Item::Interface(packet) = &program.items[0] else {
        panic!("expected the attributed shape");
    };
    let attrs = packet.with_attrs.as_ref().expect("shape with block");
    assert_eq!(attrs.attrs.len(), 2);
    assert_eq!(attrs.attrs[0].key, "align");
    assert_eq!(attrs.attrs[0].value, WithValue::Integer(16));
    assert_eq!(attrs.attrs[1].key, "packed");
    assert_eq!(attrs.attrs[1].value, WithValue::Bool(true));

    let Item::Global(count) = &program.items[1] else {
        panic!("expected the attributed global");
    };
    assert_eq!(
        count
            .with_attrs
            .as_ref()
            .expect("global with block")
            .int_attr("align"),
        Some(32)
    );

    let Item::Function(add) = &program.items[2] else {
        panic!("expected the attributed flow");
    };
    assert_eq!(
        add.with_attrs
            .as_ref()
            .expect("flow with block")
            .bool_attr("inline"),
        Some(true)
    );
}

#[test]
fn fmt_with_blocks_round_trip() {
    let source = "with {\n    align: 16\n    packed: true\n}\nshape Packet {\n    tag: u8\n    value: u32\n}\n\nwith { align: 32 }\nCOUNT: i32 <- 7\n";
    let formatted = format_program(&parse_source(source));
    assert!(formatted.contains("with {"), "{formatted}");
    assert!(formatted.contains("align: 16"), "{formatted}");
    assert!(formatted.contains("packed: true"), "{formatted}");
    assert!(formatted.contains("align: 32"), "{formatted}");

    let reparsed = parse_source(&formatted);
    assert_eq!(
        formatted,
        format_program(&reparsed),
        "formatting with blocks should be stable"
    );
}

#[test]
fn with_block_precedes_visibility_and_keeps_declaration_span() {
    let program = parse_source("with { align: 8 }\nopen shape Shared { x: i32 }\n");
    let Item::Interface(decl) = &program.items[0] else {
        panic!("expected the attributed shape");
    };
    assert!(matches!(decl.visibility, Visibility::Visible));
    assert_eq!(
        decl.with_attrs
            .as_ref()
            .expect("shape with block")
            .int_attr("align"),
        Some(8)
    );
    assert_eq!((decl.span.line, decl.span.column), (2, 1));

    let formatted = format_program(&program);
    assert!(
        formatted.contains("with {\n    align: 8\n}\nopen shape Shared"),
        "{formatted}"
    );
}

#[test]
fn rejects_misplaced_or_repeated_with_blocks() {
    let tokens = tokenize(
        "with { align: 8 }\nwith { align: 16 }\nshape Packet { tag: u8 }\n",
        "<test>",
    )
    .unwrap();
    let error = parse(tokens).unwrap_err();
    assert!(error.message.contains("only one with block"), "{error:?}");

    let tokens = tokenize(
        "open with { align: 8 }\nshape Packet { tag: u8 }\n",
        "<test>",
    )
    .unwrap();
    let error = parse(tokens).unwrap_err();
    assert!(error.message.contains("before 'open'"), "{error:?}");

    let tokens = tokenize("with { align: 8 }\nimport \"other.loi\"\n", "<test>").unwrap();
    let error = parse(tokens).unwrap_err();
    assert!(
        error
            .message
            .contains("imports cannot carry with attributes"),
        "{error:?}"
    );
}

#[test]
fn parses_with_blocks_on_mark_choice_and_opaque_declarations() {
    let program = parse_source(
        "with { inline: false }\nmark Color { Red }\n\nwith { align: 8 }\nchoice Result { Ok: i32 }\n\nwith {}\nopaque Handle\n",
    );

    let Item::Mark(mark) = &program.items[0] else {
        panic!("expected the attributed mark");
    };
    assert_eq!(
        mark.with_attrs
            .as_ref()
            .expect("mark with block")
            .bool_attr("inline"),
        Some(false)
    );

    let Item::Choice(choice) = &program.items[1] else {
        panic!("expected the attributed choice");
    };
    assert_eq!(
        choice
            .with_attrs
            .as_ref()
            .expect("choice with block")
            .int_attr("align"),
        Some(8)
    );

    let Item::Opaque(opaque) = &program.items[2] else {
        panic!("expected the attributed opaque");
    };
    assert!(
        opaque
            .with_attrs
            .as_ref()
            .expect("opaque with block")
            .attrs
            .is_empty()
    );
}

#[test]
fn parses_each_effect_modifier_and_terminates() {
    let program = parse_source(
        "protect flow allocate {}\n\
         unsafe flow raw_operation {}\n\
         pure flow calculate {}\n\
         io flow read_data {}\n\
         alloc flow make_buffer {}\n\
         comptime flow calculate_size {}\n",
    );

    assert!(function(&program, "allocate").protect);
    assert!(function(&program, "raw_operation").unsafe_);
    assert!(function(&program, "calculate").pure);
    assert!(function(&program, "read_data").io);
    assert!(function(&program, "make_buffer").allocates);
    assert!(function(&program, "calculate_size").comptime);
}

#[test]
fn parses_modifier_combinations_in_any_order() {
    let program = parse_source(
        "protect unsafe flow both {}\n\
         unsafe protect flow both_reversed {}\n\
         comptime protect flow generate {}\n\
         comptime protect unsafe flow generate_unsafe {}\n",
    );

    let both = function(&program, "both");
    assert!(both.protect && both.unsafe_);
    let both_reversed = function(&program, "both_reversed");
    assert!(both_reversed.protect && both_reversed.unsafe_);
    let generate = function(&program, "generate");
    assert!(generate.comptime_protect && generate.comptime);
    let generate_unsafe = function(&program, "generate_unsafe");
    assert!(generate_unsafe.comptime_protect && generate_unsafe.unsafe_);
}

#[test]
fn rejects_duplicate_and_incompatible_modifiers() {
    for (source, expected) in [
        ("protect protect flow invalid {}\n", "duplicate 'protect'"),
        ("unsafe unsafe flow invalid {}\n", "duplicate 'unsafe'"),
        (
            "comptime comptime flow invalid {}\n",
            "duplicate 'comptime'",
        ),
        ("pure pure flow invalid {}\n", "duplicate 'pure'"),
        (
            "pure io flow invalid {}\n",
            "'pure' cannot be combined with 'io'",
        ),
        (
            "pure protect flow invalid {}\n",
            "'pure' cannot be combined with 'protect'",
        ),
        (
            "pure unsafe flow invalid {}\n",
            "'pure' cannot be combined with 'unsafe'",
        ),
    ] {
        let tokens = tokenize(source, "<test>").expect("source should lex");
        let error = parse(tokens).expect_err("invalid modifiers must be rejected");
        assert!(
            error.message.contains(expected),
            "expected {expected:?} in {error:?}"
        );
    }
}

#[test]
fn incomplete_modifier_declarations_report_an_error_instead_of_looping() {
    for source in [
        "protect\n",
        "protect flow\n",
        "unsafe flow broken\n",
        "comptime protect\n",
        "comptime protect flow\n",
    ] {
        let tokens = tokenize(source, "<test>").expect("source should lex");
        assert!(parse(tokens).is_err(), "expected an error for {source:?}");
    }
}

#[test]
fn parses_repeated_and_explicit_fixed_arrays() {
    let program = parse_source(
        "flow main\n{\n\
            inferred <- [0; 10]\n\
            seven <- [7; 4]\n\
            items: [u8; 5] <- [u8; 5: 1, 2, 3, 4, 5]\n\
        }\n",
    );
    let main = function(&program, "main");

    let StmtKind::Let {
        value: Some(inferred),
        ..
    } = &main.body.statements[0].kind
    else {
        panic!("expected the inferred array binding");
    };
    match kind(inferred) {
        ExprKind::ArrayLiteral {
            element_type: None,
            kind: ArrayLiteralKind::Repeated(_, size),
        } => assert!(matches!(kind(size), ExprKind::Int(text) if text == "10")),
        other => panic!("expected a repeated array literal, got {other:?}"),
    }

    let StmtKind::Let {
        ty: Some(declared),
        value: Some(items),
        ..
    } = &main.body.statements[2].kind
    else {
        panic!("expected the typed array binding");
    };
    assert!(matches!(declared, Type::Array(array) if array.size.kind == ExprKind::Int("5".into())));
    match kind(items) {
        ExprKind::ArrayLiteral {
            element_type: Some(Type::Array(array)),
            kind: ArrayLiteralKind::Explicit(elements),
        } => {
            assert_eq!(array.size.kind, ExprKind::Int("5".into()));
            assert_eq!(elements.len(), 5);
        }
        other => panic!("expected an explicit fixed array literal, got {other:?}"),
    }
}

#[test]
fn rejects_invalid_fixed_array_literals() {
    for source in [
        "flow main { a <- [u8; 3: 1, 2] }\n",
        "flow main { a <- [u8; 3: 1, 2, 3, 4] }\n",
        "flow main { a <- [u8; -1: 1] }\n",
        "flow main { a <- [u8; 3: 1, 2\n",
    ] {
        let tokens = tokenize(source, "<test>").expect("source should lex");
        assert!(parse(tokens).is_err(), "expected an error for {source:?}");
    }
}

#[test]
fn fixed_array_type_equality_uses_the_length_not_the_source_span() {
    let size = |value: &str, line: usize| {
        Type::Array(ArrayType {
            element: Box::new(Type::named("u8")),
            size: Box::new(Expr::new(
                ExprKind::Int(value.to_string()),
                Span::new(line, 1),
            )),
            span: Span::new(line, 1),
        })
    };

    assert_eq!(size("4", 1), size("4", 9));
    assert_ne!(size("4", 1), size("8", 1));
}

#[test]
fn fmt_call_and_variadic_param_round_trip() {
    let source = "flow count(... xs: i32) => u64 {\n    => len(xs)\n}\n\nflow show {\n    print(fmt::(\"n={}\", count(1, 2)))\n}\n";
    let formatted = format_program(&parse_source(source));
    assert!(
        formatted.contains("... xs: i32"),
        "variadic parameters should round-trip canonically:\n{formatted}"
    );
    assert!(
        formatted.contains("fmt::(\"n={}\", count(1, 2))"),
        "fmt::(...) should round-trip canonically:\n{formatted}"
    );
}
