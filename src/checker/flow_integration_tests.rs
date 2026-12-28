use super::*;
use crate::{parse, tokenize};

fn checker_for(source: &str) -> Checker {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    let mut checker = Checker::new();
    checker.collect_names(&program);
    checker.resolve_interfaces(&program);
    checker.resolve_marks_and_choices(&program);
    checker.resolve_functions(&program);
    checker.analyze_flow_summaries(&program);
    checker
}

fn check_program_for(source: &str) -> Vec<Diagnostic> {
    let tokens = tokenize(source, "<test>").expect("source should lex");
    let program = parse(tokens).expect("source should parse");
    check(&program)
}

#[test]
fn legacy_effects_are_exposed_by_one_flow_summary() {
    let checker = checker_for(
        r#"shape Pair {
    left: [i32]
    right: [i32]
}

flow consume
    <-> p: Pair
{
    p.left[0] = 0
    gone <- give(p.left)
}

flow read_right
    <- p: Pair
    => i32
{
    => p.right[0]
}

flow clone_it
    <- xs: [i32]
    -> out: [i32]
{
    out = clone(xs)
}

flow head2
    <- xs: [u8]
    => [u8]
{
    => view(xs, 0, 2)
}

flow fill
    <- xs: [u8]
    -> out: [u8]
{
    out = view(xs, 0, 2)
}
"#,
    );

    let consume = checker.summary("consume").expect("consume summary");
    assert_eq!(consume.consumed_paths(0), vec!["left"]);
    let read_right = checker.summary("read_right").expect("read_right summary");
    assert_eq!(read_right.read_paths(0), vec!["right[0]"]);
    let clone_it = checker.summary("clone_it").expect("clone_it summary");
    assert!(clone_it.allocations);
    assert!(clone_it.unguarded_allocations);
    assert!(clone_it.clone_allocations);
    let head2 = checker.summary("head2").expect("head2 summary");
    assert!(head2.view_returns().contains(&0));
    let fill = checker.summary("fill").expect("fill summary");
    assert!(
        fill.view_out()
            .get(&1)
            .is_some_and(|sources| sources.contains(&0))
    );
}

#[test]
fn one_visitor_produces_transitive_effects_for_independent_paths() {
    let checker = checker_for(
        r#"shape Pair {
    left: [i32]
    right: i32
}

flow consume_left
    <-> p: Pair
{
    gone <- give(p.left)
}

flow forward_consume
    <-> p: Pair
{
    consume_left(<-> p)
}

flow read_right
    <- p: Pair
    => i32
{
    => p.right
}

flow forward_read
    <- p: Pair
    => i32
{
    => read_right(p)
}

flow head2
    <- xs: [u8]
    => [u8]
{
    => view(xs, 0, 2)
}

flow forward_view
    <- xs: [u8]
    => [u8]
{
    => head2(xs)
}
"#,
    );

    let consume_left = checker.summary("consume_left").expect("consume_left");
    assert_eq!(consume_left.consumed_paths(0), vec!["left"]);
    let forward_consume = checker.summary("forward_consume").expect("forward_consume");
    assert_eq!(forward_consume.consumed_paths(0), vec!["left"]);

    let read_right = checker.summary("read_right").expect("read_right");
    assert_eq!(read_right.read_paths(0), vec!["right"]);
    let forward_read = checker.summary("forward_read").expect("forward_read");
    assert_eq!(forward_read.read_paths(0), vec!["right"]);

    let head2 = checker.summary("head2").expect("head2");
    assert!(head2.view_returns().contains(&0));
    let forward_view = checker.summary("forward_view").expect("forward_view");
    assert!(forward_view.view_returns().contains(&0));
}

/// Teste A: o contrato inferido cobre efeitos além de leitura e movimento,
/// preservando caminhos independentes e a propagação entre flows.
#[test]
fn inferred_contract_records_writes_inits_production_and_escape() {
    let checker = checker_for(
        r#"shape Pair {
    left: [i32]
    right: i32
}

flow write_left
    <-> p: Pair
    <- value: i32
{
    p.left[0] = value
}

flow forward_write
    <-> p: Pair
    <- value: i32
{
    write_left(<-> p, <- value)
}

flow init_out
    -> out: [i32]
{
    alloc(-> out, i32, 2)
    out[1] = 7
}

flow escape_left
    <- p: Pair
    -> out: [i32]
{
    out = view(p.left, 0, 1)
}

flow forward_escape
    <- p: Pair
    -> out: [i32]
{
    escape_left(<- p, -> out)
}
"#,
    );

    let write_left = checker.summary("write_left").expect("write_left");
    assert_eq!(
        write_left.params[0].writes.relative_strings(),
        vec!["left[0]"]
    );
    let forward_write = checker.summary("forward_write").expect("forward_write");
    assert_eq!(
        forward_write.params[0].writes.relative_strings(),
        vec!["left[0]"]
    );

    let init_out = checker.summary("init_out").expect("init_out");
    assert_eq!(init_out.params[0].inits.relative_strings(), vec![""]);

    let escape_left = checker.summary("escape_left").expect("escape_left");
    let forward_escape = checker.summary("forward_escape").expect("forward_escape");
    assert!(escape_left.result.produces);
    // The borrowed place is `p.left`, not the whole parameter.
    assert_eq!(
        escape_left.params[0].escapes.relative_strings(),
        vec!["left"]
    );
    assert!(forward_escape.result.produces);
    assert_eq!(
        forward_escape.params[0].escapes.relative_strings(),
        vec!["left"]
    );
}

/// FASE 2: a value delivered to the caller is a `PRODUCE` with a path,
/// not only a `produces` boolean. Both the `alloc` destination and the
/// assigned field must be visible in the durable contract.
#[test]
fn produced_paths_record_the_destination_written_by_the_flow() {
    let checker = checker_for(
        r#"shape Pair {
    left: [i32]
    right: i32
}

flow fill_out
    -> out: Pair
{
    alloc(-> out.left, i32, 2)
    out.right = 7
}
"#,
    );

    let summary = checker.summary("fill_out").expect("fill_out");
    assert!(summary.result.produces);
    let produced: Vec<&DataPath> = summary.result.paths.iter().collect();
    assert!(
        produced
            .iter()
            .any(|path| path.root == "out" && path.relative_string() == "left"),
        "expected out.left in produced paths, got {produced:?}"
    );
    assert!(
        produced
            .iter()
            .any(|path| path.root == "out" && path.relative_string() == "right"),
        "expected out.right in produced paths, got {produced:?}"
    );
}

/// FASE 2: a produced path must follow the caller's destination, including
/// the field selected by the callee, not only the `produces` boolean.
#[test]
fn produced_paths_propagate_through_calls() {
    let checker = checker_for(
        r#"shape Pair {
    left: [i32]
    right: i32
}

flow make_left
    -> out: Pair
{
    alloc(-> out.left, i32, 2)
}

flow relay_left
    -> dst: Pair
{
    make_left(-> dst)
}

flow make_whole
    -> out: [i32]
{
    alloc(-> out, i32, 2)
}

flow relay_whole
    -> dst: [i32]
{
    make_whole(-> dst)
}
"#,
    );

    let relay_left = checker.summary("relay_left").expect("relay_left");
    assert!(relay_left.result.produces);
    assert!(
        relay_left
            .result
            .paths
            .iter()
            .any(|path| { path.root == "dst" && path.relative_string() == "left" }),
        "expected dst.left, got {:?}",
        relay_left.result.paths
    );

    let relay_whole = checker.summary("relay_whole").expect("relay_whole");
    assert!(
        relay_whole
            .result
            .paths
            .iter()
            .any(|path| path.root == "dst" && path.is_whole()),
        "expected whole dst, got {:?}",
        relay_whole.result.paths
    );
}

/// FASE 2: an escape records the borrowed *field*, not the whole source.
#[test]
fn escaped_source_keeps_its_relative_path() {
    let checker = checker_for(
        r#"shape Pair {
    left: [i32]
    right: [i32]
}

flow escape_left
    <- p: Pair
    -> out: [i32]
{
    out = view(p.left, 0, 1)
}

flow relay_left
    <- q: Pair
    -> dst: [i32]
{
    escape_left(<- q, -> dst)
}
"#,
    );

    let direct = checker.summary("escape_left").expect("escape_left");
    assert_eq!(direct.params[0].escapes.relative_strings(), vec!["left"]);
    let relayed = checker.summary("relay_left").expect("relay_left");
    assert_eq!(relayed.params[0].escapes.relative_strings(), vec!["left"]);
}

/// FASE 2: field components compose across nested paths and forwarding.
#[test]
fn escaped_source_keeps_nested_relative_paths() {
    let checker = checker_for(
        r#"shape Inner {
    leaf: [i32]
}

shape Outer {
    inner: Inner
}

flow escape_nested
    <- p: Outer
    -> out: [i32]
{
    out = view(p.inner.leaf, 0, 1)
}

flow relay_nested
    <- q: Outer
    -> dst: [i32]
{
    escape_nested(<- q, -> dst)
}
"#,
    );

    let direct = checker.summary("escape_nested").expect("escape_nested");
    assert_eq!(
        direct.params[0].escapes.relative_strings(),
        vec!["inner.leaf"]
    );
    let relayed = checker.summary("relay_nested").expect("relay_nested");
    assert_eq!(
        relayed.params[0].escapes.relative_strings(),
        vec!["inner.leaf"]
    );
}

/// FASE 2: a produced field is re-rooted on the caller's nested destination.
#[test]
fn produced_paths_keep_the_call_site_nested_path() {
    let checker = checker_for(
        r#"shape Pair {
    left: [i32]
    right: i32
}

shape Holder {
    nested: Pair
}

flow make_left
    -> out: Pair
{
    alloc(-> out.left, i32, 2)
}

flow relay_nested
    -> dst: Holder
{
    make_left(-> dst.nested)
}
"#,
    );

    let summary = checker.summary("relay_nested").expect("relay_nested");
    assert!(
        summary
            .result
            .paths
            .iter()
            .any(|path| { path.root == "dst" && path.relative_string() == "nested.left" }),
        "expected dst.nested.left, got {:?}",
        summary.result.paths
    );
}

/// FASE 2: consumption summarized for a field must be applied to the
/// caller's nested argument, not to a concatenated field name.
#[test]
fn nested_consumption_is_applied_at_the_call_site() {
    let source = r#"shape Inner {
    leaf: [i32]
    other: [i32]
}

shape Outer {
    inner: Inner
}

flow consume_leaf
    <- n: u64
    <-> x: Inner
{
    alloc(-> x.leaf, i32, n)
    mut gone: [i32] <- give(x.leaf)
}

flow consume_nested
    <- n: u64
    <-> o: Outer
{
    consume_leaf(<- n, <-> o.inner)
    print_int(o.inner.leaf.len)
}
"#;
    let summary = checker_for(source).summary("consume_leaf").unwrap().clone();
    assert!(
        summary.consumed_paths(1).iter().any(|path| path == "leaf"),
        "expected leaf in consumed paths, got {:?}",
        summary.consumed_paths(1)
    );
    let diagnostics = check_program_for(source);

    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("use of moved value")),
        "expected use of moved value, got {diagnostics:?}"
    );
}

/// FASE 2: a read summary must be re-rooted on the caller's nested
/// argument before it is compared with moved paths.
#[test]
fn nested_read_summary_detects_a_moved_field() {
    let source = r#"shape Inner {
    leaf: [i32]
    other: [i32]
}

shape Outer {
    inner: Inner
}

flow read_leaf
    <- x: Inner
    => u64
{
    => x.leaf.len
}

flow read_nested
    => u64
{
    mut o: Outer <- Outer {
        inner: Inner {
            leaf: [i32: 1]
            other: [i32: 2]
        }
    }
    mut gone: [i32] <- give(o.inner.leaf)
    => read_leaf(<- o.inner)
}
"#;
    let summary = checker_for(source).summary("read_leaf").unwrap().clone();
    assert!(
        summary.read_paths(0).iter().any(|path| path == "leaf.len"),
        "expected leaf.len in read paths, got {:?}",
        summary.read_paths(0)
    );
    let diagnostics = check_program_for(source);

    assert!(
        diagnostics
            .iter()
            .any(|diagnostic| diagnostic.message.contains("use of moved value")),
        "expected use of moved value, got {diagnostics:?}"
    );
}

/// FASE 2: the durable loan also names the holder slot, not just the
/// `->` parameter root.
#[test]
fn escaped_loan_keeps_the_holder_slot() {
    let checker = checker_for(
        r#"shape Holder {
    a: [i32]
    b: [i32]
}

flow slot_out
    <- p: [i32]
    -> out: Holder
{
    out.a = view(p, 0, 1)
}
"#,
    );

    let summary = checker.summary("slot_out").expect("slot_out");
    let loans = summary.escaped_loans();
    assert!(
        loans.iter().any(|loan| {
            matches!(loan.destination, LoanDestination::OutParam(1))
                && loan
                    .source_path()
                    .is_some_and(|path| path.relative_string().is_empty())
                && loan.holder.relative_string() == "a"
        }),
        "expected a loan of p into out.a, got {loans:?}"
    );
}

/// FASE 2: silence in an extern body is not evidence of no effects. The
/// summary must flag the uncertainty and stay conservative by direction.
#[test]
fn extern_flow_marks_unknown_effects_and_propagates_them() {
    let checker = checker_for(
        r#"extern flow foreign
    -> out: [i32]
    <-> both: [i32]

flow relay
    -> dst: [i32]
{
    foreign(-> dst)
}
"#,
    );

    let foreign = checker.summary("foreign").expect("foreign");
    assert!(foreign.unknown_effects);
    assert!(foreign.params[0].inits.iter().any(DataPath::is_whole));
    assert!(foreign.params[1].writes.iter().any(DataPath::is_whole));

    let relay = checker.summary("relay").expect("relay");
    assert!(relay.unknown_effects);
    assert!(relay.params[0].inits.iter().any(DataPath::is_whole));
}

/// FASE 2: a call with no summary cannot be treated as effect-free.
#[test]
fn call_without_summary_marks_unknown_effects() {
    let checker = checker_for(
        r#"flow relay_unknown
    -> dst: [i32]
{
    mystery(-> dst)
}
"#,
    );

    let summary = checker.summary("relay_unknown").expect("relay_unknown");
    assert!(summary.unknown_effects);
    assert!(summary.params[0].inits.iter().any(DataPath::is_whole));
}
