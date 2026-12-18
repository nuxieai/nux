//! Rows of `routes` nested under one another, and `open`, checked and
//! written into the plan.
//!
//! A nested row keeps the row it is written under as its parent, and
//! fills each of that row's parameters from its own of the same name, by
//! position. A nested row whose path lacks one is refused
//! (`routes.parent_parameter`), and so is a program that nests a row and
//! never calls `open` (`routes.nesting_unused`). The deepest chain the
//! reader passes, 31 rows each under the one before, checks clean and
//! writes each row's parent; a 32nd level is the reader's own limit. An
//! `open` counts as many pages presented as its chain is long. An
//! author's own `action open` or `fn open` beside a table is what a call
//! of that name runs, and the program checks clean. An `open` in what an
//! `event server` runs is refused as a `push` there is.
//!
//! Oracle: the parents and positions worked out by hand from each
//! program's table, and the ids the approved rules name.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::{Header, check, compile};
use primer_plan::{Instr, Plan, RouterOp, StackRouteId};

const HEADER: Header<'static> = Header { app: "app", experience: "nested", version: 1 };

/// The plan of `main`, which must compile.
fn plan(main: &str) -> Plan {
    let files = [("main.pr", main)];
    compile(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)))
}

/// The ids `main` is refused with, in order, checked and then written.
fn refused(main: &str) -> Vec<&'static str> {
    match compile(&[("main.pr", main)], "main", &HEADER) {
        Ok(_) => panic!("expected refusals, and the program checked clean:\n{main}"),
        Err(refused) => refused.refusals.iter().map(|refusal| refusal.id).collect(),
    }
}

/// Each stack route's parent and fills, in the plan's order.
fn parents(plan: &Plan) -> Vec<(Option<StackRouteId>, Vec<u8>)> {
    plan.tables().stack_routes.iter().map(|row| (row.parent, row.fills.clone())).collect()
}

/// A root whose table is `rows`, whose `begin` writes `begin`, with each
/// of `routes` shown by `Card` from a row of the stack, and `members`
/// written before its actions.
fn program(rows: &str, begin: &str, routes: &[&str], members: &str) -> String {
    let mut cases = String::new();
    for route in routes {
        cases.push_str(&format!("      if e.name == \"{route}\"\n        Card(close=close)\n"));
    }
    format!(
        "routes nav\n{rows}\nevent client started()\n\ncomponent App\n  on started\n    begin\n{members}  action begin\n    {begin}\n  action close\n    nav = back(nav)\n  view\n    for e in stack(nav) key=e.id\n{cases}\ncomponent Card\n  props\n    close: action\n  view\n    button id=\"close\" press=close\n      text \"Close\"\n"
    )
}

/// A table of `rows` rows, each nested under the one before, every path
/// holding `:id`; `begin` opens the deepest.
fn chain(rows: usize, begin: &str) -> String {
    let mut table = String::new();
    let mut names = Vec::new();
    for row in 0..rows {
        table.push_str(&format!("{}r{row} \"/r{row}/:id\"\n", "  ".repeat(row + 1)));
        names.push(format!("r{row}"));
    }
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    program(&table, begin, &names, "")
}

#[test]
fn a_nested_row_names_the_row_above_it_and_fills_its_parameters_by_name() {
    let main = program(
        "  shop \"/shop/:a/:b\"\n    item \"/item/:b/:c/:a\"\n      part \"/part/:a/:b/:c\"\n  away \"/away\"\n",
        "nav = open(nav, path(\"part\", \"x\", \"y\", \"z\"))",
        &["shop", "item", "part", "away"],
        "",
    );
    let plan = plan(&main);
    assert_eq!(
        parents(&plan),
        vec![(None, vec![]), (Some(StackRouteId(0)), vec![2, 0]), (Some(StackRouteId(1)), vec![1, 2, 0]), (None, vec![])],
        "`item` under `shop` fills `a` and `b` from its third and first; `part` under `item` fills `b`, `c`, `a` from its second, third and first"
    );
    let tables = plan.tables();
    let begin = tables.actions.iter().find(|row| tables.string(row.name) == Some("begin")).expect("the plan has `begin`");
    assert!(tables.body(begin.body).is_some_and(|body| body.contains(&Instr::Router(RouterOp::Open))), "`open` is written as the plan's");
}

#[test]
fn a_nested_row_whose_path_lacks_a_parameter_of_the_row_above_is_refused() {
    let main = program(
        "  shop \"/shop/:id\"\n    item \"/item\"\n",
        "nav = open(nav, path(\"item\"))",
        &["shop", "item"],
        "",
    );
    assert_eq!(refused(&main), vec!["routes.parent_parameter"]);
    let files = [("main.pr", main.as_str())];
    let refusal = check(&files, "main").err().expect("refused").refusals.remove(0);
    assert_eq!(refusal.message, "A nested row's path holds every parameter of the row it is under; this one lacks `:id`.");
    assert_eq!(refusal.fix, "Add `:id` to the nested row's path, or move the row out from under it.");
}

#[test]
fn the_call_a_nested_row_is_told_to_write_holds_its_path_s_parameters() {
    let main = program(
        "  shop \"/shop/:id\"\n    item \"/shop/:id/item/:part\"\n",
        "nav = push(nav, path(\"item\", \"a\", \"b\"))",
        &["shop", "item"],
        "",
    );
    let files = [("main.pr", main.as_str())];
    let refusals = check(&files, "main").err().expect("refused").refusals;
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["routes.nesting_unused"]);
    assert_eq!(
        refusals[0].fix,
        "Call `open(nav, path(\"item\", id, part))` where the page should arrive with the ones beneath it, or write the row at the depth of the others."
    );
    // The call as told, with a value for each parameter, checks clean.
    let opened = main.replace("nav = push(nav, path(\"item\", \"a\", \"b\"))", "nav = open(nav, path(\"item\", \"a\", \"b\"))");
    plan(&opened);
}

#[test]
fn a_row_under_a_path_with_too_many_parameters_is_filled_from_none() {
    let mut above = String::from("/shop");
    for at in 0..40 {
        above.push_str(&format!("/:p{at}"));
    }
    let main = program(&format!("  shop \"{above}\"\n    item \"/item\"\n"), "nav = open(nav, path(\"item\"))", &["shop", "item"], "");
    assert_eq!(refused(&main), vec!["limit.plan"]);
}

#[test]
fn a_nested_row_where_nothing_calls_open_is_refused_once() {
    let main = program(
        "  shop \"/shop\"\n    item \"/item\"\n      part \"/part\"\n",
        "nav = push(nav, path(\"part\"))",
        &["shop", "item", "part"],
        "",
    );
    let files = [("main.pr", main.as_str())];
    let refusals = check(&files, "main").err().expect("refused").refusals;
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["routes.nesting_unused"]);
    assert_eq!(
        refusals[0].fix,
        "Call `open(nav, path(\"item\"))` where the page should arrive with the ones beneath it, or write the row at the depth of the others."
    );
    // An `open` uses the nesting.
    let opened = main.replace("nav = push(nav, path(\"part\"))", "nav = open(nav, path(\"part\"))");
    plan(&opened);
}

#[test]
fn the_deepest_chain_the_reader_passes_checks_clean_and_its_rows_name_their_parents() {
    let main = chain(31, "nav = open(nav, path(\"r30\", \"x\"))");
    let plan = plan(&main);
    let found = parents(&plan);
    assert_eq!(found.len(), 31);
    for (row, (parent, fills)) in found.iter().enumerate() {
        let expected = row.checked_sub(1).map(|above| StackRouteId(u32::try_from(above).unwrap()));
        assert_eq!((*parent, fills.as_slice()), (expected, if row == 0 { &[][..] } else { &[0][..] }), "row {row}");
    }
    // One level more is past what the reader reads.
    assert!(refused(&chain(32, "nav = open(nav, path(\"r31\", \"x\"))")).contains(&"limit.levels"));
}

#[test]
fn an_open_counts_as_many_pages_presented_as_its_chain_is_long() {
    // 31 pages, then one pushed over them: 32, the most one run presents.
    plan(&chain(31, "nav = push(open(nav, path(\"r30\", \"x\")), path(\"r0\", \"y\"))"));
    // A second push is the 33rd.
    let past = chain(31, "nav = push(push(open(nav, path(\"r30\", \"x\")), path(\"r0\", \"y\")), path(\"r0\", \"z\"))");
    assert_eq!(refused(&past), vec!["limit.per_run"]);
}

#[test]
fn an_authors_own_open_beside_a_table_is_what_the_call_runs() {
    let rows = "  shop \"/shop\"\n  item \"/item\"\n";
    // An action named `open`.
    let action = program(rows, "open", &["shop", "item"], "  action open\n    nav = push(nav, path(\"item\"))\n");
    let plan_of_action = plan(&action);
    let tables = plan_of_action.tables();
    assert!(
        !tables.actions.iter().any(|row| tables.body(row.body).is_some_and(|body| body.contains(&Instr::Router(RouterOp::Open)))),
        "no action is written with the router's `open`"
    );
    // A function named `open`.
    let function = program(rows, "nav = push(nav, path(\"shop\"))\n    n = open(1)", &["shop", "item"], "  state n = 0\n")
        .replace("event client started()\n", "event client started()\n\nfn open(x: number): number = x + 1\n");
    plan(&function);
    // With a row nested, the router's `open` cannot be reached past the
    // author's, so nothing calls it.
    let nested = program("  shop \"/shop\"\n    item \"/item\"\n", "open", &["shop", "item"], "  action open\n    nav = push(nav, path(\"item\"))\n");
    assert_eq!(refused(&nested), vec!["routes.nesting_unused"]);
}

#[test]
fn an_open_in_what_an_event_server_runs_is_refused_as_a_push_is() {
    let server = |line: &str| {
        program("  shop \"/shop\"\n    item \"/item\"\n", "nav = open(nav, path(\"shop\"))", &["shop", "item"], &format!("  on refunded\n    later\n  action later\n    {line}\n"))
            .replace("event client started()\n", "event client started()\n\nevent server refunded()\n")
    };
    let pushed = refused(&server("nav = push(nav, path(\"item\"))"));
    assert!(!pushed.is_empty());
    assert_eq!(refused(&server("nav = open(nav, path(\"item\"))")), pushed);
}

#[test]
fn the_line_a_navigate_call_is_told_to_write_checks_clean() {
    let main = program("  shop \"/shop\"\n", "navigate(shop)", &["shop"], "");
    let files = [("main.pr", main.as_str())];
    let refusals = check(&files, "main").err().expect("refused").refusals;
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), vec!["foreign.navigate"]);
    assert_eq!(refusals[0].message, "`navigate` is not a call in Nux; a route is presented with `nav = push(nav, path(\"<route>\"))`");
    assert_eq!(refusals[0].fix, "Write `nav = push(nav, path(\"shop\"))`.");
    // The line as told checks clean.
    plan(&main.replace("navigate(shop)", "nav = push(nav, path(\"shop\"))"));
}
