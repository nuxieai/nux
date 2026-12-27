//! The checker's work is linear in the program for each shape it adds.
//! Each program here has tens of thousands of one thing. Checked in linear
//! time each takes well under a second; checked in time that grows with
//! the square of its size, any one of them would take minutes and the test
//! would time out.

mod support;

use primer_compile::check;
use primer_compile::checked::Checked;
use primer_compile::limits::MAX_REFUSALS;
use primer_compile::refusals::Stage;

const MANY: usize = 40_000;

fn clean(source: &str) -> Checked {
    support::clean_once(&[("main.pr", source)], "main")
}

#[test]
fn very_many_states() {
    let states: String = (0..MANY).map(|i| format!("  state s{i} = {i}\n")).collect();
    let checked = clean(&format!("component App\n{states}"));
    assert_eq!(checked.components[0].states.len(), MANY);
}

#[test]
fn very_many_facts_and_functions() {
    let facts: String = (0..MANY).map(|i| format!("derive f{i} = g{i}({i})\nfn g{i}(x: number): number = x + 1\n")).collect();
    let checked = clean(&format!("{facts}component App\n"));
    assert_eq!(checked.facts.len(), MANY);
    assert_eq!(checked.functions.len(), MANY);
}

/// Each derive reads the one written after it, so the order they are
/// worked out in is the reverse of the order written.
#[test]
fn a_very_long_chain_of_derives() {
    let derives: String = (0..MANY)
        .map(|i| if i + 1 == MANY { format!("  derive d{i} = 1\n") } else { format!("  derive d{i} = d{} + 1\n", i + 1) })
        .collect();
    let checked = clean(&format!("component App\n{derives}"));
    assert_eq!(checked.components[0].value_order.len(), MANY);
}

#[test]
fn a_very_long_chain_of_facts() {
    let facts: String = (0..MANY)
        .map(|i| if i + 1 == MANY { format!("derive d{i} = 1\n") } else { format!("derive d{i} = d{} + 1\n", i + 1) })
        .collect();
    let checked = clean(&format!("{facts}component App\n"));
    assert_eq!(checked.fact_order.len(), MANY);
}

/// A read whose argument heads a very long chain of derives, then of
/// facts: whether it is prepared is settled along the whole chain, which
/// ends in a number, so it is.
#[test]
fn a_read_whose_argument_heads_a_very_long_chain() {
    let source = "shape Seats\n  left: number\n\nsource seats(plan: number): Seats  needs server\n\n";
    let derives: String = (0..MANY)
        .map(|i| if i + 1 == MANY { format!("  derive d{i} = 1\n") } else { format!("  derive d{i} = d{} + 1\n", i + 1) })
        .collect();
    let checked = clean(&format!("{source}component App\n{derives}  resource left = seats(plan=d0)\n"));
    assert!(checked.components[0].reads[0].prepared);

    let facts: String = (0..MANY)
        .map(|i| if i + 1 == MANY { format!("derive d{i} = 1\n") } else { format!("derive d{i} = d{} + 1\n", i + 1) })
        .collect();
    let checked = clean(&format!("{source}{facts}component App\n  resource left = seats(plan=d0)\n"));
    assert!(checked.components[0].reads[0].prepared);
}

/// A read whose argument is the sum of many derives, each the sum of many
/// more: each value is walked a fixed number of times however many it
/// reads, so settling whether the read is prepared stays linear.
#[test]
fn a_read_whose_argument_fans_out_to_very_many_derives() {
    const WIDE: usize = 100;
    let sum = |names: Vec<String>| names.join(" + ");
    let mut derives = String::new();
    for group in 0..WIDE {
        for leaf in 0..WIDE {
            derives.push_str(&format!("  derive l{group}_{leaf} = 1\n"));
        }
        derives.push_str(&format!("  derive g{group} = {}\n", sum((0..WIDE).map(|leaf| format!("l{group}_{leaf}")).collect())));
    }
    derives.push_str(&format!("  derive all = {}\n", sum((0..WIDE).map(|group| format!("g{group}")).collect())));
    let source = "shape Seats\n  left: number\n\nsource seats(plan: number): Seats  needs server\n\n";
    let checked = clean(&format!("{source}component App\n{derives}  resource left = seats(plan=all)\n"));
    assert!(checked.components[0].reads[0].prepared);
}

/// Each derive is a list of the one before, so each type would be one
/// level deeper than the last: past the limit the first is refused, and
/// none is built deeper or copied whole along the chain.
#[test]
fn a_very_long_chain_of_lists() {
    let derives: String = (1..MANY).map(|i| format!("  derive d{i} = [d{}]\n", i - 1)).collect();
    let refusals = check(&[("main.pr", &format!("component App\n  derive d0 = 1\n{derives}"))], "main").expect_err("too deep").refusals;
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(refusals[0].id, "limit.type_nesting");
}

#[test]
fn a_very_long_loop_of_derives() {
    let derives: String = (0..MANY).map(|i| format!("  derive d{i} = d{} + 1\n", (i + 1) % MANY)).collect();
    let refusals = check(&[("main.pr", &format!("component App\n{derives}"))], "main").expect_err("a loop").refusals;
    assert!(refusals.iter().any(|refusal| refusal.id == "derive.cycle"), "{refusals:#?}");
}

/// A task whose `when` reads the head of a very long chain of derives
/// checks, and its waiting condition is the head as written. Ending in
/// state, the chain reads no clock, so the condition the machine is asked
/// of is the head too; ending in a `since`, the head is a clock part, so
/// that condition is `true`.
#[test]
fn a_task_reading_a_very_long_chain_of_derives() {
    use primer_compile::checked::{ExprKind, Read};
    for (end, clock) in [("ready", false), ("(match made { case some(made) => since(made), case none => 0s }) < 1d", true)] {
        let derives: String =
            (0..MANY).map(|i| if i + 1 == MANY { format!("  derive d{i} = {end}\n") } else { format!("  derive d{i} = d{}\n", i + 1) }).collect();
        let source = format!(
            "event client started()\n\ncomponent App\n  state ready = false\n  state made: option<moment> = none\n{derives}  on started\n    arm\n  action arm\n    ready = true\n  task t  when d0\n    change(arm)\n"
        );
        let checked = clean(&source);
        let task = &checked.components[0].tasks[0];
        assert!(matches!(task.waits.kind, ExprKind::Read(Read::Derive(_))), "{end}: {:?}", task.waits.kind);
        if clock {
            assert!(matches!(task.open.kind, ExprKind::Boolean(true)), "{end}: {:?}", task.open.kind);
        } else {
            assert!(matches!(task.open.kind, ExprKind::Read(Read::Derive(_))), "{end}: {:?}", task.open.kind);
        }
    }
}

/// The most calls one part waits on: as many as a plan holds.
const MAX_CALLS: usize = (primer_plan::limits::MAX_MUTATIONS + primer_plan::limits::MAX_READS) as usize;

/// A component of `calls` resources, each asked of the same source, and a
/// task whose `when` is `when`, after the derives `derives`.
fn calls_program(calls: usize, derives: &str, when: &str) -> String {
    let resources: String = (0..calls).map(|i| format!("  resource r{i} = check(name=\"ada\")\n")).collect();
    format!(
        "event client started()\n\nshape Free\n  taken: boolean\nsource check(name: string): Free  needs server\n\ncomponent App\n  state ready = false\n{resources}{derives}  on started\n    arm\n  action arm\n    ready = true\n  task t  when {when}\n    change(arm)\n"
    )
}

/// A chain of derives, each reading one more call than the one before:
/// `d0 = pending(r0)`, `dN = dPrev or pending(rN)`.
fn chain_of_calls(calls: usize) -> String {
    calls_program(
        calls,
        &(0..calls)
            .map(|i| if i == 0 { "  derive d0 = pending(r0)\n".to_string() } else { format!("  derive d{i} = d{} or pending(r{i})\n", i - 1) })
            .collect::<String>(),
        &format!("ready and d{}", calls - 1),
    )
}

/// A chain that reaches as many calls as a plan holds checks within its
/// work, and its task waits while any of them is out.
#[test]
fn a_task_waiting_on_as_many_calls_as_a_plan_holds() {
    let checked = clean(&chain_of_calls(MAX_CALLS));
    let task = &checked.components[0].tasks[0];
    assert_eq!(pending_in(&task.waits), MAX_CALLS);
}

/// One call more than a plan holds is refused, as more work than the
/// program's size gives it, before the checker keeps any more of them.
#[test]
fn a_task_waiting_on_more_calls_than_a_plan_holds_is_refused() {
    let refused = check(&[("main.pr", &chain_of_calls(MAX_CALLS + 1))], "main").expect_err("too many calls");
    assert_eq!(refused.stage, Stage::Checking);
    let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids, ["limit.work"]);
}

/// A task that reaches as many calls as a plan holds through shallow
/// derives, read as one part under a tall `and`: its guard is a balanced
/// `or`, about log2 of the calls deep, and its waiting condition nests
/// within the limit.
#[test]
fn a_guard_of_many_calls_is_balanced() {
    use primer_compile::limits::MAX_DEPTH;
    let mut derives: String = (0..MAX_CALLS).map(|i| format!("  derive d{i} = pending(r{i})\n")).collect();
    // `(d0 or d1) or (d2 or d3)`, and so on: shallow as written.
    fn balanced(names: &[String]) -> String {
        match names {
            [one] => one.clone(),
            _ => {
                let (left, right) = names.split_at(names.len() / 2);
                format!("({} or {})", balanced(left), balanced(right))
            }
        }
    }
    let names: Vec<String> = (0..MAX_CALLS).map(|i| format!("d{i}")).collect();
    derives.push_str(&format!("  derive all = {}\n", balanced(&names)));
    let mut when = "all".to_string();
    let tall = 40;
    for _ in 0..tall {
        when = format!("ready and ({when})");
    }
    let checked = clean(&calls_program(MAX_CALLS, &derives, &when));
    let task = &checked.components[0].tasks[0];
    let guard = guard_in(&task.waits).expect("a guard");
    let log2 = usize::BITS - (MAX_CALLS - 1).leading_zeros();
    assert!(height(guard) <= log2 as usize + 1, "a guard {} deep", height(guard));
    assert!(height(&task.waits) <= MAX_DEPTH, "a waiting condition {} deep", height(&task.waits));
}

/// How many `pending` reads `expr` makes.
fn pending_in(expr: &primer_compile::checked::Expr) -> usize {
    use primer_compile::checked::{Call, ExprKind};
    match &expr.kind {
        ExprKind::Call(Call::ReadPending(_) | Call::Pending(_)) => 1,
        ExprKind::Not(inner) => pending_in(inner),
        ExprKind::Binary { left, right, .. } => pending_in(left) + pending_in(right),
        ExprKind::If { condition, then, otherwise } => pending_in(condition) + pending_in(then) + pending_in(otherwise),
        _ => 0,
    }
}

/// The test of the first `if` in `expr`: a call part's guard.
fn guard_in(expr: &primer_compile::checked::Expr) -> Option<&primer_compile::checked::Expr> {
    use primer_compile::checked::ExprKind;
    match &expr.kind {
        ExprKind::If { condition, .. } => Some(condition),
        ExprKind::Not(inner) => guard_in(inner),
        ExprKind::Binary { left, right, .. } => guard_in(left).or_else(|| guard_in(right)),
        _ => None,
    }
}

/// How deep `expr` nests through `not`, operators and `if`.
fn height(expr: &primer_compile::checked::Expr) -> usize {
    use primer_compile::checked::ExprKind;
    1 + match &expr.kind {
        ExprKind::Not(inner) => height(inner),
        ExprKind::Binary { left, right, .. } => height(left).max(height(right)),
        ExprKind::If { condition, then, otherwise } => height(condition).max(height(then)).max(height(otherwise)),
        _ => 0,
    }
}

/// Each action runs the next on a line; only the last writes.
#[test]
fn a_very_long_chain_of_actions() {
    let actions: String = (0..MANY)
        .map(|i| if i + 1 == MANY { format!("  action a{i}\n    s = 2\n") } else { format!("  action a{i}\n    a{}\n", i + 1) })
        .collect();
    let checked = clean(&format!("component App\n  state s = 1\n{actions}"));
    assert!(checked.components[0].actions.iter().all(|action| action.writes == [0]));
}

#[test]
fn very_many_reads_of_one_name() {
    let reads = vec!["s"; MANY].join(", ");
    clean(&format!("component App\n  state s = 1\n  derive all = [{reads}]\n"));
    let values = vec!["\"b\""; MANY].join(", ");
    clean(&format!("component App\n  state all: enum<\"a\", \"b\", \"c\">[] = [{values}]\n"));
    let derives: String = (0..MANY).map(|i| format!("  derive d{i} = s\n")).collect();
    clean(&format!("component App\n  state s = 1\n{derives}"));
}

/// An `if` chain as long as a chain is held to, comparing a state of a
/// very long enum with a value on each line and writing the state on a
/// path of its own.
#[test]
fn a_very_long_enum_compared_by_an_if_chain() {
    use primer_compile::limits::MAX_ELSE_IFS;
    let values: Vec<String> = (0..MANY).map(|i| format!("\"v{i}\"")).collect();
    let mut chain = String::from("    if e == \"v0\"\n      n = 0\n");
    for i in 1..=MAX_ELSE_IFS {
        chain.push_str(&format!("    else if e == \"v{i}\"\n      n = {i}\n"));
    }
    chain.push_str("    else\n      n = 0\n");
    clean(&format!("component App\n  state e: enum<{}> = \"v0\"\n  state n = 0\n  action pick\n{chain}", values.join(", ")));
}

#[test]
fn a_stack_row_with_very_many_props() {
    let props: String = (0..MANY).map(|i| format!("    p{i}: number\n")).collect();
    let given: Vec<String> = (0..MANY).map(|i| format!("p{i}={i}")).collect();
    clean(&format!(
        "routes nav\n  one \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Many({})\n\ncomponent Many\n  props\n{props}",
        given.join(", ")
    ));
}

#[test]
fn very_many_rows() {
    let rows: String = (0..MANY).map(|i| format!("      for n{i} in [{i}] key=n{i}\n        Row(value=n{i})\n")).collect();
    clean(&format!("routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n{rows}\ncomponent Row\n  props\n    value: number\n  view\n    text `${{value}}`\n"));
}

#[test]
fn very_many_refusals() {
    let states: String = (0..MANY).map(|i| format!("  state s{i} = missing{i}\n")).collect();
    let refused = check(&[("main.pr", &format!("component App\n{states}"))], "main").expect_err("refusals");
    // The rest are counted, and the checker is the stage that refused.
    assert_eq!((refused.more, refused.stage), (MANY - MAX_REFUSALS, Stage::Checking));
    let refusals = refused.refusals;
    assert_eq!(refusals.len(), MAX_REFUSALS);
    assert!(refusals.iter().all(|refusal| refusal.id == "name.unknown"));
    // The first in the file are the ones kept.
    assert_eq!(refusals[0].at.start.line, 2);
    assert_eq!(refusals[MAX_REFUSALS - 1].at.start.line, u32::try_from(MAX_REFUSALS + 1).unwrap());
}

#[test]
fn very_many_files() {
    let count = MANY / 10;
    let mut files: Vec<(String, String)> = (0..count)
        .map(|i| (format!("f{i}.pr"), format!("component C{i}\n  props\n    p: enum<\"a\", \"b\">\n")))
        .collect();
    let uses: String = (0..count).map(|i| format!("use C{i} from \"f{i}\"\n")).collect();
    let table: String = (0..count).map(|i| if i == 0 { "  r0 \"/\"\n".to_string() } else { format!("  r{i} \"/r{i}\"\n") }).collect();
    let rows: String = (0..count).map(|i| format!("      if e.name == \"r{i}\"\n        C{i}(p=\"a\")\n")).collect();
    files.push(("main.pr".to_string(), format!("{uses}routes nav\n{table}\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n{rows}")));
    let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    support::clean_once(&handed, "main");
}

/// A drawing of `count` groups in a routed page, each group playing one
/// block whose headings name every group's path.
fn parts_named_by_parts(count: usize) -> String {
    let headings: String = (0..count).map(|i| format!("  \"p{i}\"\n    0% opacity=0\n    100% opacity=1\n")).collect();
    let parts: String = (0..count)
        .map(|i| format!("        g id=\"g{i}\" animation=\"k 1s\"\n          path id=\"p{i}\" d=\"M0 0 L1 1\" stroke=#000000\n"))
        .collect();
    format!(
        "keyframes k\n{headings}\nroutes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n      svg viewBox=\"0 0 10 10\" width=10\n{parts}"
    )
}

/// Very many groups each playing a block that names every group's path
/// is a program of players times headings, a product of two counts: the
/// meter stops it, refused with `limit.work` beside the paths refused as
/// outside their group before the work ran out.
#[test]
fn very_many_parts_named_by_a_block_on_very_many_parts() {
    let (result, work) = primer_compile::check_with_work(&[("main.pr", parts_named_by_parts(250).as_str())], "main");
    assert!(work.exhausted(), "{work:?}");
    let refusals = result.expect_err("refused").refusals;
    let ids: Vec<&str> = refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids.iter().filter(|id| **id == "limit.work").count(), 1, "{ids:?}");
    assert!(ids.iter().all(|id| *id == "limit.work" || *id == "keyframes.heading_outside"), "{ids:?}");
}

/// A drawing of `count` paths in a routed page and an `svg` that plays one
/// block whose headings name each of them.
fn svg_names_its_parts(count: usize) -> String {
    let headings: String = (0..count).map(|i| format!("  \"p{i}\"\n    0% opacity=0\n    100% opacity=1\n")).collect();
    let parts: String = (0..count).map(|i| format!("        path id=\"p{i}\" d=\"M0 0 L1 1\" stroke=#000000\n")).collect();
    format!(
        "keyframes k\n{headings}\nroutes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n      svg viewBox=\"0 0 10 10\" width=10 animation=\"k 1s\"\n{parts}"
    )
}

/// An `svg` playing a block whose headings name very many of its parts
/// compiles, each heading finding its part in one lookup: the work playing
/// the block adds at twice the parts is about twice that at the parts. The
/// meter cannot see a scan it never charged; a scan of every part for each
/// heading would compare names some eight million times at the larger size.
#[test]
fn an_svg_plays_a_block_naming_very_many_of_its_parts() {
    let spent = |source: &str, count: usize| {
        let (result, work) = primer_compile::check_with_work(&[("main.pr", source)], "main");
        if let Err(refused) = &result {
            panic!("{count} parts: {:#?}", &refused.refusals[..refused.refusals.len().min(3)]);
        }
        work.spent
    };
    // What playing the block adds: the same program with the `svg` not
    // playing it is checked first. A block's headings are checked against
    // each other in work that grows as their square (UNIV-8002), so the
    // sizes stay under the budget that leaves.
    let added = |count: usize| {
        let played = svg_names_its_parts(count);
        let unplayed = played.replace(" animation=\"k 1s\"", "");
        let (unplayed_spent, played_spent) = (spent(&unplayed, count), spent(&played, count));
        played_spent - unplayed_spent
    };
    let (half, whole) = (added(2000), added(4000));
    assert!(whole <= half * 5 / 2, "{half} units added at 2000 parts, {whole} at 4000");
}
