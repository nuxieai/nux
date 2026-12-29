//! The checker's work has one budget: a fixed number of units for each
//! byte it reads, and a floor ([`WORK_PER_BYTE`], [`WORK_FLOOR`]). Each
//! program here is well under a mebibyte and would cost work or memory
//! that grows as the product of two counts. Each is checked on a small
//! stack, never spends more than its budget, and either checks in work
//! linear in its size (where the checker has a linear way) or is refused
//! with `limit.work`, beside what was refused before the work ran out.

mod support;

use std::io::Write;

use primer_compile::checked::{Checked, trees_walked};
use primer_compile::limits::{MAX_LISTED, MAX_LOOKUPS, MAX_NAME_BYTES, MAX_PATH_BYTES, MAX_REFUSALS, MAX_REPEATS, WORK_FLOOR, WORK_PER_BYTE};
use primer_compile::refusals::Refused;
use primer_compile::{Work, check_with_work};

/// How much work a program that is a product of nothing may take, in
/// units a byte: what the linear checks here are held to.
const LINEAR_PER_BYTE: u64 = 16;

/// A count large enough that the product of two of them is many times a
/// program's size.
const MANY: usize = 3000;

type Files = Vec<(String, String)>;

fn main_only(source: String) -> Files {
    vec![("main.pr".to_string(), source)]
}

/// `main.pr` and its test file, `main.test.pr`.
fn with_tests(source: String, tests: String) -> Files {
    vec![("main.pr".to_string(), source), ("main.test.pr".to_string(), tests)]
}

fn bytes(files: &Files) -> u64 {
    files.iter().map(|(_, text)| text.len() as u64).sum()
}

/// Checks `files` on a thread with a small stack, and requires that it
/// spent no more than its budget, that it walked no two length trees
/// with `==` (which no meter pays for), and that a check that ran out
/// lists `limit.work` once, in the root file, beside what was refused
/// before it ran out.
fn within_budget(files: Files) -> (Result<Checked, Refused>, Work) {
    let size = bytes(&files);
    assert!(size < 1 << 20, "a program here is under a mebibyte: {size} bytes");
    let checking = std::thread::Builder::new()
        .stack_size(256 << 10)
        .spawn(move || {
            let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            let before = trees_walked();
            let (result, work) = check_with_work(&handed, "main");
            (result, work, trees_walked() - before)
        })
        .expect("a thread");
    let (result, work, walked) = checking.join().unwrap_or_else(|_| panic!("the checker panicked"));
    assert_eq!(walked, 0, "the check compared two length trees with `==`, which charges nothing");
    // Written to the test log, past the test harness's capture, to show how
    // near each program comes to its budget.
    let refused = if work.exhausted() { ", refused" } else { "" };
    let _ = writeln!(std::io::stderr(), "{} bytes: {} units spent of {}{refused}", read(work), work.spent, work.budget);
    // The budget is the stated function of every byte read: the files
    // handed in, and any library a `use` names.
    assert!(work.budget >= size * WORK_PER_BYTE + WORK_FLOOR, "{work:?}");
    assert_eq!((work.budget - WORK_FLOOR) % WORK_PER_BYTE, 0, "{work:?}");
    assert!(work.spent <= work.budget + 1, "{work:?}");
    if work.exhausted() {
        let refusals = &result.as_ref().expect_err("a check that ran out is refused").refusals;
        let out: Vec<_> = refusals.iter().filter(|refusal| refusal.id == "limit.work").collect();
        assert_eq!(out.len(), 1, "{refusals:#?}");
        assert_eq!(out[0].file, "main");
    } else if let Err(Refused { refusals, .. }) = &result {
        assert!(refusals.iter().all(|refusal| refusal.id != "limit.work"), "{refusals:#?}");
    }
    (result, work)
}

/// How many bytes a check read, from its budget.
fn read(work: Work) -> u64 {
    (work.budget - WORK_FLOOR) / WORK_PER_BYTE
}

/// As [`within_budget`], and the work was linear in what was read.
fn linear(files: Files) -> Result<Checked, Refused> {
    let (result, work) = within_budget(files);
    assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    result
}

/// Thousands of sends into one of a root's thousands of mutations: each
/// send finds its mutation once.
#[test]
fn mutations_times_sends() {
    let mutations: String = (0..MANY).map(|i| format!("  mutation m{i}: R\n")).collect();
    let sends: String = (0..MANY).map(|_| "    send m0 = ping()\n".to_string()).collect();
    let source = format!("shape R\n  ok: boolean\nsend ping(): R  needs client\ncomponent App\n{mutations}  action start\n{sends}");
    let checked = linear(main_only(source)).expect("checks clean");
    support::assert_whole(&checked);
}

/// An enum written in place with `values` as its members, each quoted:
/// `enum<"v0", "v1">`.
fn enum_of(values: impl Iterator<Item = String>) -> String {
    format!("enum<{}>", values.map(|value| format!("\"{value}\"")).collect::<Vec<_>>().join(", "))
}

/// Thousands of matches of an enum, each with one case: each is refused
/// for choosing by a value, with a fix built from its own case, so the
/// enum's values are not each looked over for the fix. Each message
/// prints the enum's type whole, so thousands of matches of an enum of
/// thousands of values are a product, held to the budget only; of an
/// enum of a few values, and one match of an enum of thousands, the work
/// is linear.
#[test]
fn values_times_matches() {
    let derives: String = (0..MANY).map(|i| format!("  derive d{i} =\n    match e\n      \"v0\" -> 1\n")).collect();
    let one = "  derive d =\n    match e\n      \"v0\" -> 1\n";
    let long = enum_of((0..MANY).map(|i| format!("v{i}")));
    let short = enum_of((0..16).map(|i| format!("v{i}")));
    for (members, derives, linear_work) in [(&short, derives.as_str(), true), (&long, one, true), (&long, derives.as_str(), false)] {
        let source = main_only(format!("component App\n  state e: {members} = \"v0\"\n{derives}"));
        let result = if linear_work { linear(source) } else { within_budget(source).0 };
        let refusals = result.expect_err("no match takes an enum").refusals;
        assert!(refusals.iter().all(|refusal| refusal.id == "match.subject" || refusal.id == "limit.work"), "{refusals:#?}");
    }
}

/// An enum of thousands of members, written where a state holds it: it
/// is made once, each member looked up once.
#[test]
fn an_enum_of_many_members() {
    let members = enum_of((0..MANY).map(|i| format!("v{i}")));
    linear(main_only(format!("component App\n  state e: {members} = \"v{}\"\n", MANY - 1))).expect("checks clean");
}

/// Thousands of enums, each written once with members of its own: each
/// is made once, in work linear in what is written.
#[test]
fn many_enums() {
    let states: String = (0..MANY).map(|i| format!("  state s{i}: enum<\"a{i}\", \"b{i}\"> = \"b{i}\"\n")).collect();
    linear(main_only(format!("component App\n{states}"))).expect("checks clean");
}

/// One enum used thousands of times: an enum of thousands of members held
/// by a state and compared with each of them, and an enum of sixteen
/// members written again at thousands of states, each finding the one
/// already made. Each use looks its member up once.
#[test]
fn one_enum_used_many_times() {
    let long = enum_of((0..MANY).map(|i| format!("v{i}")));
    let compared: String = (0..MANY).map(|i| format!("  derive d{i} = e == \"v{i}\"\n")).collect();
    let short = enum_of((0..16).map(|i| format!("v{i}")));
    let states: String = (0..MANY).map(|i| format!("  state s{i}: {short} = \"v{}\"\n", i % 16)).collect();
    for source in [format!("component App\n  state e: {long} = \"v0\"\n{compared}"), format!("component App\n{states}")] {
        linear(main_only(source)).expect("checks clean");
    }
}

/// A choice between two enums of thousands of members, each with members
/// the other lacks and the shared ones in the other order, gives their
/// union, made once for the choice; and a choice between two that hold
/// the same members in other orders gives one of them. Thousands of such
/// choices each join the two lists, the product of choices and members,
/// and are held to the budget.
#[test]
fn unions_of_large_enums() {
    let half = MANY / 2;
    let first = enum_of((0..MANY).map(|i| format!("v{i}")));
    let second = enum_of((half..MANY).rev().map(|i| format!("v{i}")).chain((0..half).map(|i| format!("w{i}"))));
    let reversed = enum_of((0..MANY).rev().map(|i| format!("v{i}")));
    let head = format!("component App\n  state flag = true\n  state a: {first} = \"v0\"\n  state b: {second} = \"w0\"\n  state r: {reversed} = \"v0\"\n");
    linear(main_only(format!("{head}  derive joined = flag ? a : b\n  derive same = flag ? a : r\n"))).expect("checks clean");
    let choices: String = (0..MANY).map(|i| format!("  derive c{i} = flag ? a : b\n")).collect();
    let _ = within_budget(main_only(format!("{head}{choices}")));
}

/// A `role=` that chooses between tens of thousands of roles with `if`s
/// fifteen deep: each role written in quotes finds its place among the
/// places the `role=` takes its role at once, in a set, so the check is
/// linear in the program.
#[test]
fn a_role_chosen_among_very_many_branches() {
    fn branches(depth: u32, at: &mut usize) -> String {
        if depth == 0 {
            *at += 1;
            return if *at % 2 == 0 { "\"image\"" } else { "\"group\"" }.to_string();
        }
        format!("(e ? {} : {})", branches(depth - 1, at), branches(depth - 1, at))
    }
    let role = branches(15, &mut 0);
    let source = format!(
        "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  state e = true\n  view\n    box role={role} label=\"Either\"\n"
    );
    linear(main_only(source)).expect("checks clean");
}

/// A long value matched over thousands of cases, as a value and as lines:
/// the choice by comparison would write the value once for each case, far
/// past what a source file holds, so none is built. The `match` is still
/// refused for choosing by a value, once, with no edit and a fix that
/// writes the value no more than three times (the lines' fix names the
/// `match` and two comparisons), in work linear in the program.
#[test]
fn a_long_value_matched_over_many_cases() {
    let subject = format!("\"{}\"", "x".repeat(400 << 10));
    let values: String = (0..MANY).map(|i| format!("      \"{i}\" -> {i}\n")).collect();
    let lines: String = (0..MANY).map(|i| format!("      \"{i}\" -> n = {i}\n")).collect();
    let programs = [
        format!("component App\n  derive d =\n    match {subject}\n{values}      else -> 0\n"),
        format!("component App\n  state n = 0\n  action a\n    match {subject}\n{lines}      else -> n = 0\n"),
    ];
    for source in programs {
        let refusals = linear(main_only(source)).expect_err("a `match` takes a value that may be `none`").refusals;
        let [refusal] = refusals.as_slice() else { panic!("one refusal: {:?}", refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>()) };
        assert_eq!(refusal.id, "match.subject");
        assert!(refusal.write.is_none(), "no edit is built");
        assert!(refusal.fix.len() < 3 * subject.len() + 1024,"the fix writes no choice of every case: {} bytes", refusal.fix.len());
    }
}

/// Many actions each run one that writes thousands of states.
#[test]
fn callees_times_writes() {
    let states: String = (0..MANY).map(|i| format!("  state s{i} = 1\n")).collect();
    let writes: String = (0..MANY).map(|i| format!("    s{i} = 2\n")).collect();
    let runs: String = (0..MANY).map(|i| format!("  action a{i}\n    w\n")).collect();
    let _ = within_budget(main_only(format!("component App\n{states}  action w\n{writes}{runs}")));
}

/// Many rows of the stack, each showing a component with thousands of
/// props and giving none of them.
#[test]
fn props_times_stack_rows() {
    let props: String = (0..MANY).map(|i| format!("    p{i}: number\n")).collect();
    let table: String = (0..MANY).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..MANY).map(|i| format!("      if e.name == \"r{i}\"\n        Many\n")).collect();
    let _ = within_budget(main_only(format!(
        "routes nav\n{table}\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n{rows}\ncomponent Many\n  props\n{props}"
    )));
}

/// Thousands of routes, and a page line for each but the last, each with
/// an `else` beneath it: each `else` is refused with a fix that names the
/// route no line names, which is found once, so the check is linear.
#[test]
fn elses_times_stack_routes() {
    let table: String = (0..MANY).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..MANY - 1).map(|i| format!("      if e.name == \"r{i}\"\n        Many\n      else\n        Many\n")).collect();
    let refused = linear(main_only(format!("routes nav\n{table}\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n{rows}\ncomponent Many\n")));
    let refusals = refused.expect_err("each `else` is refused").refusals;
    let last = format!("r{}", MANY - 1);
    assert!(refusals.iter().any(|refusal| refusal.id == "stack.row" && refusal.fix.contains(&format!("\"{last}\""))), "{:#?}", refusals.first());
}

/// Thousands of routes, and thousands of `match e.name` lines among the
/// stack's rows, each naming one route: each is refused for choosing by a
/// value, and keeps only the routes its own cases name, never one slot for
/// each route of the table, so the check is linear.
#[test]
fn matches_times_stack_routes() {
    let table: String = (0..MANY).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..MANY).map(|i| format!("      match e.name\n        r{i} -> Many\n")).collect();
    let refused = linear(main_only(format!("routes nav\n{table}\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n{rows}\ncomponent Many\n")));
    let refusals = refused.expect_err("each `match` is refused").refusals;
    assert!(refusals.iter().any(|refusal| refusal.id == "match.subject"), "{:#?}", refusals.first());
}

/// A `match` of lines on a value that is never `none`, beneath a case of
/// another, six deep, the innermost holding hundreds of lines: the reader
/// keeps where each case's lines are, not a copy of them for each `match`
/// they are beneath. No `match` here is written simply (each has a case
/// with more than one line beneath it), so none is given an edit and no
/// case's lines are written out. Each `match` matches a state of its own,
/// so each is listed, and each line writes a state of its own, so nothing
/// else is refused.
#[test]
fn matches_of_lines_beneath_cases_of_others() {
    let depth = 6;
    let count = 500;
    let states: String = (0..=depth).map(|level| format!("  state e{level}: enum<\"a\", \"b\"> = \"a\"\n")).collect();
    let written: String = (0..count).map(|i| format!("  state s{i} = 0\n")).collect();
    let mut source = format!("component App\n{states}{written}  state n = 0\n  action go\n");
    for level in 0..depth {
        let indent = " ".repeat(4 + level * 4);
        source.push_str(&format!("{indent}match e{level}\n{indent}  \"b\" -> n = {level}\n{indent}  \"a\"\n"));
    }
    let indent = " ".repeat(4 + depth * 4);
    source.push_str(&format!("{indent}match e{depth}\n{indent}  \"b\" -> n = 0\n{indent}  \"a\"\n"));
    let lines: String = (0..count).map(|i| format!("{indent}    s{i} = 1\n")).collect();
    source.push_str(&lines);
    let refusals = linear(main_only(source)).expect_err("each `match` takes an enum").refusals;
    assert!(refusals.iter().all(|refusal| refusal.id == "match.subject"), "{refusals:#?}");
    assert!(refusals.iter().all(|refusal| refusal.write.is_none()), "no `match` written over many lines is given an edit: {refusals:#?}");
}

/// A `switch` where a value is read, matching a long value over many
/// cases: the reader, which has no budget, writes no choice that repeats
/// the value for each case, so its fix is short beside the program.
#[test]
fn a_switch_on_a_long_value_over_many_cases() {
    let subject = format!("\"{}\"", "x".repeat(100 << 10));
    let cases: String = (0..40).map(|i| format!("      \"{i}\" -> {i}\n")).collect();
    let source = format!("component App\n  derive d =\n    switch {subject}\n{cases}");
    let size = source.len();
    let refusals = linear(main_only(source)).expect_err("a `switch` is refused").refusals;
    let refusal = refusals.iter().find(|refusal| refusal.id == "foreign.switch_keyword").unwrap_or_else(|| panic!("{refusals:#?}"));
    assert!(refusal.fix.len() < size, "the fix writes no choice of every case: {} bytes", refusal.fix.len());
}

/// A shape with thousands of fields, none needed, written out thousands of
/// times with none given.
#[test]
fn shape_fields_times_literals() {
    let fields: String = (0..MANY).map(|i| format!("  f{i}: option<number>\n")).collect();
    let literals: String = (0..MANY).map(|i| format!("derive d{i} = S()\n")).collect();
    let _ = within_budget(main_only(format!("shape S\n{fields}{literals}component App\n")));
}

/// A function with thousands of parameters, called thousands of times
/// with none; and a send whose answer has thousands of fields, sent into
/// a mutation thousands of times.
#[test]
fn parameters_times_calls() {
    let parameters: Vec<String> = (0..MANY).map(|i| format!("a{i}: number")).collect();
    let calls: String = (0..MANY).map(|i| format!("derive d{i} = f()\n")).collect();
    let _ = within_budget(main_only(format!("fn f({}): number = 1\n{calls}component App\n", parameters.join(", "))));

    let fields: String = (0..MANY).map(|i| format!("  x{i}: number\n")).collect();
    let sends: String = (0..MANY).map(|_| "    send got = ping()\n".to_string()).collect();
    let source = format!("shape R\n{fields}send ping(): R  needs client\ncomponent App\n  mutation got: R\n  action start\n{sends}");
    let _ = within_budget(main_only(source));
}

/// Thousands of lines each run an action that receives thousands of
/// values, giving none: only the values written are looked at.
#[test]
fn receives_times_lines() {
    let receives = (0..MANY).map(|i| format!("x{i}: number")).collect::<Vec<_>>().join(", ");
    let lines: String = (0..MANY).map(|_| "    take\n".to_string()).collect();
    let source = format!("component App\n  action start\n{lines}  action take({receives})\n    exit\n");
    let refusals = linear(main_only(source)).expect_err("every line gives too few").refusals;
    assert!(refusals.iter().all(|refusal| refusal.id == "call.arguments"));
}

/// A source that does not say what it answers, with thousands of
/// parameters, called with each by name and one more it has none of: the
/// message that says the read to write finds each name in the
/// declaration once.
#[test]
fn parameters_times_names_handed_to_a_source() {
    let parameters = (0..MANY).map(|i| format!("p{i}: number")).collect::<Vec<_>>().join(", ");
    let handed = (0..MANY).map(|i| format!("p{i}=1")).collect::<Vec<_>>().join(", ");
    let source = format!("source look({parameters})  needs server\ncomponent App\n  derive d = look({handed}, extra=1)\n");
    let refusals = linear(main_only(source)).expect_err("the call is handed a name it does not take").refusals;
    assert!(refusals.iter().any(|refusal| refusal.id == "call.arguments"), "{refusals:#?}");
}

/// Thousands of `for`s in a view, each a row of a component with
/// thousands of props, given none: each row says what it lacks once.
#[test]
fn props_times_rows() {
    let props: String = (0..MANY).map(|i| format!("    p{i}: number\n")).collect();
    let rows: String = (0..MANY).map(|i| format!("      for n{i} in [1] key=n{i}\n        Many\n")).collect();
    let source = format!("routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n{rows}\ncomponent Many\n  props\n{props}");
    let _ = within_budget(main_only(source));
}

/// Thousands of `for`s, each reading its item and its index in its key
/// and its row: each is checked once, in work linear in what it holds.
#[test]
fn rows_reading_their_item() {
    let rows: String = (0..MANY).map(|i| format!("      for n{i}, i{i} in [1, 2] key=n{i}\n        Row(value=n{i} + i{i})\n")).collect();
    let source = format!("routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n{rows}\ncomponent Row\n  props\n    value: number\n  view\n    text `${{value}}`\n");
    let checked = linear(main_only(source)).expect("checks clean");
    support::assert_whole(&checked);
}

/// An ordinary program costs a few units a byte, far inside its budget.
#[test]
fn an_ordinary_program_is_far_inside_its_budget() {
    let files: Files = [
        ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
        ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
        ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
        ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
        ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
        ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
    ]
    .iter()
    .map(|(path, text)| (path.to_string(), text.to_string()))
    .collect();
    let (result, work) = within_budget(files);
    assert!(result.is_ok(), "{result:?}");
    assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
}

/// Comments cost nothing past reading them: Stillwater with a comment
/// above every line, and a very long comment and very many more, checks
/// clean inside the same linear bound.
#[test]
fn comments_are_paid_for_as_bytes_read() {
    let commented = |text: &str| {
        let mut out = String::new();
        for line in text.lines() {
            let indent = line.len() - line.trim_start().len();
            if indent < line.len() {
                out.push_str(&format!("{}// {}\n", &line[..indent], "c".repeat(200)));
            }
            out.push_str(line);
            out.push('\n');
        }
        out
    };
    let mut files: Files = [
        ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
        ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
        ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
        ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
        ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
        ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
    ]
    .iter()
    .map(|(path, text)| (path.to_string(), commented(text)))
    .collect();
    files[0].1.push_str(&format!("//{}\n{}", "x".repeat(200_000), "// many\n".repeat(MANY * 10)));
    assert!(linear(files).is_ok());
}

/// A file's path is read once, however many refusals name the file. The
/// same program under a 4-byte path and one at the longest a path may be,
/// with 200 refusals, spends work that differs by the path's length once,
/// not 200 times, is given a budget that counts the path as bytes read,
/// and stays inside it, linear in what it read.
#[test]
fn a_long_path_is_paid_for_once() {
    let derives: String = (0..200).map(|i| format!("  derive d{i} = missing{i}\n")).collect();
    let source = format!("component App\n{derives}");
    let run = |path: &str| {
        let (result, work) = check_with_work(&[(path, source.as_str())], path);
        let refusals = result.expect_err("every derive reads a name nothing declares").refusals;
        assert_eq!(refusals.len(), MAX_REFUSALS, "{refusals:#?}");
        assert!(refusals.iter().all(|refusal| refusal.id == "name.unknown" && refusal.file == path));
        assert!(!work.exhausted(), "{work:?}");
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
        work
    };
    let short = "main";
    let long = "p".repeat(MAX_PATH_BYTES);
    let (short_work, long_work) = (run(short), run(&long));
    let longer = (long.len() - short.len()) as u64;
    assert_eq!(long_work.spent - short_work.spent, longer, "{short_work:?} {long_work:?}");
    assert_eq!(long_work.budget - short_work.budget, longer * WORK_PER_BYTE, "{short_work:?} {long_work:?}");
}

/// A path handed in past the longest a path may be is refused at the start
/// of its file, which is not read: one byte past it, and the reviewer's
/// 65,536 bytes.
#[test]
fn a_handed_path_past_its_limit_is_refused() {
    let source = "component App\n";
    for length in [MAX_PATH_BYTES + 1, 1 << 16] {
        let path = "p".repeat(length);
        let (result, work) = check_with_work(&[(path.as_str(), source)], &path);
        let refusals = result.expect_err("a path past the limit").refusals;
        assert_eq!(refusals.len(), 1, "{refusals:#?}");
        let refusal = &refusals[0];
        assert_eq!((refusal.id, refusal.file.as_str()), ("limit.path_bytes", path.as_str()));
        assert_eq!((refusal.at.start.line, refusal.at.start.column), (1, 1));
        assert_eq!(work.spent, 0, "{work:?}");
    }
    let path = "p".repeat(MAX_PATH_BYTES);
    assert!(check_with_work(&[(path.as_str(), source)], &path).0.is_ok());
}

/// A shape whose fields are named at the longest a name may be, none
/// given, written out thousands of times: no literal copies a field's name.
#[test]
fn longest_field_names_times_literals() {
    let fields: String = (0..16).map(|i| format!("  {:f<width$}: option<number>\n", format!("f{i}_"), width = MAX_NAME_BYTES)).collect();
    let literals: String = (0..MANY).map(|i| format!("derive d{i} = S()\n")).collect();
    let checked = linear(main_only(format!("shape S\n{fields}{literals}component App\n"))).expect("checks clean");
    support::assert_whole(&checked);
}

/// The reviewer's two programs, each with one name of half a mebibyte,
/// are refused where the name is written, and nothing else: the rest is
/// checked, in work linear in the text, and the declaration refused is
/// broken, so its thousand reads are refused nothing more.
#[test]
fn a_name_past_its_limit_is_refused_by_the_reader_alone() {
    let long = "v".repeat(1 << 19);
    let mut files: Files = (0..1000).map(|i| (format!("f{i}.pr"), format!("use E from \"main\"\ncomponent C{i}\n"))).collect();
    files.push(("main.pr".to_string(), format!("fn E(): number = {long}\ncomponent App\n")));
    let literals: String = (0..MANY).map(|i| format!("derive d{i} = S()\n")).collect();
    let shape = main_only(format!("shape S\n  {long}: option<number>\n{literals}component App\n"));
    for program in [files, shape] {
        let (result, work) = within_budget(program);
        let refusals = result.expect_err("a name past the limit").refusals;
        assert!(!refusals.is_empty() && refusals.iter().all(|refusal| refusal.id == "limit.name_bytes"), "{refusals:#?}");
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    }
}

/// A root whose stack has `routes` routes, each showing one component,
/// and a test file of `tests` tests, each named as long as a name may be
/// and tapping an `id` as long as a name may be.
fn quoted_names_times_stack_rows(routes: usize, tests: usize) -> Files {
    let id = "i".repeat(MAX_NAME_BYTES);
    let table: String = (0..routes).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..routes).map(|i| format!("      if e.name == \"r{i}\"\n        Home(close=leave)\n")).collect();
    let written: String = (0..tests)
        .map(|i| format!("test \"{:t<width$}\"\n  tap \"{id}\"\n", format!("t{i}_"), width = MAX_NAME_BYTES))
        .collect();
    let root = format!(
        "routes nav\n{table}\nevent client started()\n\ncomponent App\n  on started\n    open\n  action open\n    nav = push(nav, path(\"r0\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n{rows}\
\ncomponent Home\n  props\n    close: action\n  view\n    column\n      button id=\"{id}\" press=close\n        text \"Close\"\n"
    );
    with_tests(root, written)
}

/// Thousands of rows of the stack times thousands of tests: a test step's
/// quoted names are held to a name's bound, the components shown are
/// worked out once, and a tap looks its `id` up once in each component,
/// not once a route.
#[test]
fn longest_quoted_names_times_stack_rows() {
    linear(quoted_names_times_stack_rows(MANY, MANY)).expect("checks clean");
}

/// A test step's quoted name past a name's bound (the reviewer's `id` of
/// half a mebibyte against thousands of routes, an event, a test's name)
/// is refused where it is written, and nothing else: the
/// rest is checked in work linear in the text, and the step is looked up
/// nowhere.
#[test]
fn a_quoted_name_past_its_limit_is_refused_by_the_reader_alone() {
    let long = "q".repeat(1 << 19);
    let table: String = (0..MANY).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..MANY).map(|i| format!("      if e.name == \"r{i}\"\n        Home(close=leave)\n")).collect();
    let root = format!(
        "routes nav\n{table}\nevent client started()\n\ncomponent App\n  on started\n    open\n  action open\n    nav = push(nav, path(\"r0\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n{rows}\
\ncomponent Home\n  props\n    close: action\n  view\n    column\n      button id=\"close\" press=close\n        text \"Close\"\n"
    );
    for test in [
        format!("test \"t\"\n  tap \"{long}\"\n"),
        format!("test \"t\"\n  event {long}\n"),
        format!("test \"{long}\"\n  tap \"close\"\n"),
    ] {
        let (result, work) = within_budget(with_tests(root.clone(), test));
        let refusals = result.expect_err("a quoted name past the limit").refusals;
        assert!(!refusals.is_empty() && refusals.iter().all(|refusal| refusal.id == "limit.name_bytes"), "{refusals:#?}");
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    }
}

/// A long list of a value of an enum, quoted, in the `case none` of a
/// `match`: the option matched gives the list's type, and each item is
/// typed once against it.
#[test]
fn quoted_values_in_a_case() {
    let items: Vec<&str> = (0..MANY).map(|_| "\"standard\"").collect();
    let main = format!(
        "component App\n  state choices: option<enum<\"standard\", \"premium\">[]> = none\n  derive shown = match choices {{ case some(c) => c, case none => [{}] }}\n",
        items.join(", ")
    );
    linear(main_only(main)).expect("checks clean");
}

/// A file written in other languages: every line a form Nux does not
/// have, with blocks opened and closed by braces.
const FOREIGN: &str = include_str!("../fixtures/foreign/main.pr");

/// Forms from other languages are refused by the reader, and the checker
/// runs on what is left in work linear in the text: a file made only of
/// them, long runs of `;` and `{`, a block comment and a single quote left
/// open, and very many refusals that carry an edit, are each refused
/// without `limit.work`.
#[test]
fn forms_from_other_languages_are_checked_in_linear_work() {
    let cases = [
        FOREIGN.repeat(1000),
        ";".repeat(100 * MANY),
        ";\n".repeat(50 * MANY),
        "{".repeat(100 * MANY),
        "{\n".repeat(50 * MANY),
        "component A {\n}\n".repeat(10 * MANY),
        format!("/*{}\n", " a".repeat(50 * MANY)),
        format!("/*\n{}", "a\n".repeat(50 * MANY)),
        format!("derive x = '{}\n", "a".repeat(100 * MANY)),
        "derive x = '\n".repeat(10 * MANY),
        "derive x = a === b\n".repeat(10 * MANY),
        format!("component A\n  action a\n{}", "    if a == 1 || not (b && c)\n      exit\n".repeat(5 * MANY)),
        format!("component A {{\n{}", "  state s = 1\n".repeat(10 * MANY)),
    ];
    for source in cases {
        let (result, work) = within_budget(main_only(source));
        assert!(!result.expect_err("refused").refusals.is_empty());
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    }
}

/// A file whose every other line the reader refuses: each refused line
/// declares a name the line after it reads, at the top of the file and in
/// a component. The checker runs on the lines read in work linear in the
/// text, and refuses nothing the reader did not: each read of a broken
/// name is refused nothing more.
#[test]
fn every_other_line_refused_is_checked_in_linear_work() {
    let members: String = (0..MANY).map(|i| format!("  state s{i} = {i} ===\n  derive d{i} = s{i} + 1\n")).collect();
    let tops: String = (0..MANY).map(|i| format!("derive f{i} = {i} ===\nderive g{i} = f{i} * 2\n")).collect();
    for source in [format!("component App\n{members}"), format!("{tops}component App\n  derive total = g0 + f1\n")] {
        let (result, work) = within_budget(main_only(source));
        let refusals = result.expect_err("refused").refusals;
        assert!(refusals.iter().all(|refusal| refusal.id == "foreign.strict_equals"), "{refusals:#?}");
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    }
}

/// What refused lines leave is checked in work linear in the text: a
/// refused `use` that lists very many names, each read after it; and
/// members, props and rows of a `routes` table whose indentation is
/// refused, each declaring a name read after it. Nothing is refused that the reader did
/// not refuse.
#[test]
fn what_refused_lines_leave_is_checked_in_linear_work() {
    let names: Vec<String> = (0..MANY).map(|i| format!("n{i}")).collect();
    let reads: String = names.iter().map(|name| format!("  derive d{name} = {name}\n")).collect();
    let used = format!("use {} from \"levels\" ===\ncomponent App\n{reads}", names.join(", "));
    let members: String = (0..MANY).map(|i| format!("   state s{i} = {i}\n  derive d{i} = s{i} + 1\n")).collect();
    let props: String = (0..MANY).map(|i| format!("     p{i}: number\n")).collect();
    let given: String = (0..MANY).map(|i| format!("p{i}={i}")).collect::<Vec<_>>().join(", ");
    let rows: String = (0..MANY).map(|i| format!("   r{i} \"/r{i}\"\n")).collect();
    let routed = format!(
        "routes nav\n  home \"/home\"\n{rows}\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home({given})\n\ncomponent Home\n  props\n{props}"
    );
    for source in [used, format!("component App\n{members}"), routed] {
        let (result, work) = within_budget(main_only(source.clone()));
        let refusals = result.expect_err("refused").refusals;
        assert!(refusals.iter().all(|refusal| primer_compile::refusals::reader_gives(refusal.id)), "{refusals:#?}");
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    }
}

/// A root that presents `Home`, with `members` in the root, and `view`
/// beneath a column in `Home`'s view.
fn presenting(members: &str, view: &str) -> String {
    format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  state picked: option<string> = none\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n{members}\ncomponent Home\n  state open = false\n  action toggle\n    open = not open\n  view\n    column\n{view}"
    )
}

/// Programs that write `word` at one of the checker's places, many times
/// over: as a value and on a line of an action, as a type, as a tag and as
/// an attribute's name.
fn at_every_place(name: &str, ty: &str, tag: &str, attribute: &str) -> [(&'static str, String); 4] {
    let values: String = (0..MANY).map(|i| format!("  derive d{i} = match picked {{ case some(picked) => picked, case none => {name} }}\n")).collect();
    let lines: String = (0..MANY).map(|_| format!("    {name}\n")).collect();
    let types: String = (0..MANY).map(|i| format!("  state s{i}: option<{ty}> = none\n")).collect();
    let tags: String = (0..MANY).map(|_| format!("      {tag} \"a\"\n")).collect();
    let attributes: String = (0..MANY).map(|_| format!("      text \"b\" {attribute}=toggle\n")).collect();
    [
        ("a name", presenting(&format!("{values}  action run\n{lines}"), "      text \"a\"\n")),
        ("a type", presenting(&types, "      text \"a\"\n")),
        ("a tag", presenting("", &tags)),
        ("an attribute's name", presenting("", &attributes)),
    ]
}

/// Forms from other languages at the checker's places are looked up by a
/// binary search of the table's sorted index, charged to the meter: a
/// program whose names, types, tags or attributes' names are each a word
/// of the table, many times over, checks in work linear in its size, with
/// no `limit.work`, and is refused from the table; so does the same
/// program with words of the same length that no row spells, which the
/// lookups find nothing for.
#[test]
fn forms_from_other_languages_at_the_checker_are_looked_up_in_linear_work() {
    for (place, source) in at_every_place("null", "bool", "div", "onClick") {
        let refused = linear(main_only(source)).expect_err(place);
        // One form written again: three listed, and the rest counted.
        let found = refused.refusals.len() + refused.refusals.iter().map(|refusal| refusal.repeats).sum::<usize>() + refused.more;
        assert!(found > MAX_REFUSALS, "{place}: {found}");
        assert!(refused.refusals.iter().all(|refusal| refusal.id.starts_with("foreign.")), "{place}: {:?}", refused.refusals);
    }
    for (place, source) in at_every_place("nulq", "booq", "diq", "onClicq") {
        if let Err(refused) = linear(main_only(source)) {
            assert!(refused.refusals.iter().all(|refusal| !refusal.id.starts_with("foreign.")), "{place}: {:?}", refused.refusals);
        }
    }
}

/// Thousands of reads of names nothing declares, each one character from
/// one of thousands of states: no more names are looked over for one than
/// the limit on lookups allows ([`MAX_LOOKUPS`]), so the work is linear.
#[test]
fn many_unknown_names_over_a_large_scope() {
    let states: String = (0..MANY).map(|i| format!("  state state{i} = 1\n")).collect();
    let reads: String = (0..MANY).map(|i| format!("  derive d{i} = stxte{i}\n")).collect();
    assert!(MAX_LOOKUPS < MANY);
    let refusals = linear(main_only(format!("component App\n{states}{reads}"))).expect_err("nothing is named so").refusals;
    assert!(refusals.iter().all(|refusal| refusal.id == "name.unknown"), "{refusals:#?}");
}

/// Thousands of reads of a name as long as a name may be, which nothing
/// declares, against thousands of names as long: each comparison is
/// bounded by the name's length, and the lookups by their limit.
#[test]
fn a_very_long_unknown_name() {
    let long = |i: usize| format!("{:n<width$}", format!("n{i}_"), width = MAX_NAME_BYTES);
    let states: String = (0..MANY).map(|i| format!("  state {} = 1\n", long(i))).collect();
    let unknown = format!("{:u<width$}", "u_", width = MAX_NAME_BYTES);
    let reads: String = (0..MANY).map(|i| format!("  derive d{i} = {unknown}\n")).collect();
    let refusals = linear(main_only(format!("component App\n{states}{reads}"))).expect_err("nothing is named so").refusals;
    assert!(refusals.iter().all(|refusal| refusal.id == "name.unknown"), "{refusals:#?}");
}

/// Thousands of files each declare a function at their top, and a root
/// reads thousands of names each spelled near one of them, bringing none
/// in: a name is looked for among every file's names only while the
/// file's lookups last ([`MAX_LOOKUPS`]), so the work stays linear.
#[test]
fn many_names_spelled_near_what_other_files_declare() {
    let mut files: Files = (0..MANY).map(|i| (format!("f{i}.pr"), format!("fn shared{i}(): number = 1\n"))).collect();
    let reads: String = (0..MANY).map(|i| format!("  derive d{i} = sharedx{i}()\n")).collect();
    files.push(("main.pr".to_string(), format!("component App\n{reads}")));
    let refusals = linear(files).expect_err("nothing is brought in").refusals;
    assert!(refusals.iter().all(|refusal| refusal.id == "name.unknown"), "{refusals:#?}");
}

/// Sets of thousands, each read with a word near nothing in them: a
/// component's props given by thousands of route rows, an enum's values in
/// thousands of comparisons, a shape's fields in thousands of literals, a
/// send's parameters in thousands of sends. Each listing stops at its
/// limit ([`MAX_LISTED`]), so every message is bounded, and the work is
/// linear; but an enum's values, which a message lists whole, so that
/// what it prints can be written.
#[test]
fn very_long_sets() {
    let bound = (MAX_LISTED + 4) * (MAX_NAME_BYTES + 8) + 512;
    let props: String = (0..MANY).map(|i| format!("    p{i}: option<number>\n")).collect();
    let table: String = (0..MANY).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..MANY).map(|i| format!("      if e.name == \"r{i}\"\n        Many(zzzz=1)\n")).collect();
    let values = enum_of((0..MANY).map(|i| format!("v{i}")));
    let matches: String = (0..MANY).map(|i| format!("  derive m{i} = e == zzzz\n")).collect();
    let fields: String = (0..MANY).map(|i| format!("  f{i}: option<number>\n")).collect();
    let literals: String = (0..MANY).map(|i| format!("derive s{i} = S(zzzz=1)\n")).collect();
    let parameters: Vec<String> = (0..MANY).map(|i| format!("p{i}: option<number>")).collect();
    let sends: String = (0..MANY).map(|_| "    send got = ping(zzzz=1)\n".to_string()).collect();
    // Each route row also checks every prop it does not give, which is
    // the product of rows and props ([`props_times_routes`]): held to the
    // budget only.
    let (result, _) = within_budget(main_only(format!("routes nav\n{table}\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n{rows}\ncomponent Many\n  props\n{props}")));
    let refusals = result.expect_err("nothing is named so").refusals;
    assert!(refusals.iter().all(|refusal| refusal.message.len() <= bound), "{refusals:#?}");
    // So does each literal check every field ([`shape_fields_times_literals`]).
    let (result, _) = within_budget(main_only(format!("shape S\n{fields}{literals}component App\n")));
    let refusals = result.expect_err("nothing is named so").refusals;
    assert!(refusals.iter().all(|refusal| refusal.message.len() <= bound), "{refusals:#?}");
    let source = format!("shape R\n  ok: boolean\nsend ping({}): R  needs client\ncomponent App\n  mutation got: R\n  action start\n{sends}", parameters.join(", "));
    let refusals = linear(main_only(source)).expect_err("nothing is named so").refusals;
    assert!(refusals.iter().all(|refusal| refusal.message.len() <= bound), "{refusals:#?}");
    // A value that is none of an enum's lists the enum's values whole, so
    // its message is bounded by the enum as written, and thousands of them
    // are a product, held to the budget only.
    let (result, _) = within_budget(main_only(format!("component App\n  state e: {values} = \"v0\"\n{matches}")));
    let refusals = result.expect_err("nothing is named so").refusals;
    assert!(refusals.iter().all(|refusal| refusal.message.len() <= bound + values.len()), "{refusals:#?}");
}

/// An enum of thousands of values held by a state, and thousands of reads
/// of names near nothing where no enum is wanted: no lookup walks the
/// enum's values, so the work is linear.
#[test]
fn unknown_names_beside_a_large_enum() {
    let values = enum_of((0..MANY).map(|i| format!("v{i}")));
    let reads: String = (0..MANY).map(|i| format!("  derive d{i} = stxte{i}\n")).collect();
    let refusals = linear(main_only(format!("component App\n  state plan: {values} = \"v0\"\n{reads}"))).expect_err("nothing is named so").refusals;
    assert!(refusals.iter().all(|refusal| refusal.id == "name.unknown"), "{refusals:#?}");
}

/// A root that reads thousands of components other files declare, and
/// brings in none: a refusal for each word it lacks, kept to the shared
/// cap, each with its one line.
#[test]
fn many_names_a_file_lacks() {
    let table: String = (0..MANY).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..MANY).map(|i| format!("      if e.name == \"r{i}\"\n        C{i}\n")).collect();
    let mut files: Files = (0..MANY).map(|i| (format!("f{i}.pr"), format!("component C{i}\n"))).collect();
    files.push(("main.pr".to_string(), format!("routes nav\n{table}\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n{rows}")));
    let refused = linear(files).expect_err("nothing is brought in");
    assert_eq!(refused.refusals.len(), MAX_REFUSALS, "{refused:#?}");
    assert!(refused.more > 0, "{refused:#?}");
    assert!(refused.refusals.iter().all(|refusal| refusal.id == "use.missing" && refusal.write.is_some()), "{refused:#?}");
}

/// Many files declare one name at their top, and a root reads it as many
/// times without a `use`, as a component, as a function and as a type:
/// the word is refused once for the file and held back after, so the work
/// stays linear as both counts grow together.
#[test]
fn one_name_many_files_declare_read_many_times() {
    for many in [MANY / 4, MANY / 2, MANY] {
        let programs = [
            (
                "component Done\n",
                format!("routes nav\n{}\n", (0..many).map(|i| format!("  r{i} \"/r{i}\"\n")).collect::<String>()),
                (0..many).map(|i| format!("      if e.name == \"r{i}\"\n        Done\n")).collect::<String>(),
                "  view\n    for e in stack(nav) key=e.id\n",
            ),
            ("fn shared(): number = 1\n", String::new(), (0..many).map(|i| format!("  derive d{i} = shared()\n")).collect::<String>(), ""),
            ("shape Plan\n  id: string\n", String::new(), (0..many).map(|i| format!("  state s{i}: option<Plan> = none\n")).collect::<String>(), ""),
        ];
        for (declared, top, reads, head) in programs {
            let mut files: Files = (0..many).map(|i| (format!("f{i}.pr"), declared.to_string())).collect();
            files.push(("main.pr".to_string(), format!("{top}component App\n{head}{reads}")));
            let refusals = linear(files).expect_err("nothing is brought in").refusals;
            assert_eq!(refusals.iter().filter(|refusal| refusal.id == "use.missing").count(), 1, "{refusals:#?}");
            assert!(refusals.iter().all(|refusal| refusal.write.is_none() && refusal.also.len() <= MAX_LISTED), "{refusals:#?}");
        }
    }
}

/// Thousands of files declare one name at their top, and thousands of
/// other files each read it without a `use`: each reading file's refusal
/// lists at most [`MAX_LISTED`] of the declarations, and nothing is
/// copied for a file, so the work is linear, never the product.
#[test]
fn one_name_many_files_declare_and_many_read() {
    for many in [MANY / 4, MANY / 2, MANY] {
        let mut files: Files = (0..many).map(|i| (format!("d{i}.pr"), "fn shared(): number = 1\n".to_string())).collect();
        files.extend((0..many).map(|i| (format!("r{i}.pr"), format!("fn r{i}(): number = shared()\n"))));
        files.push(("main.pr".to_string(), "component App\n".to_string()));
        let refusals = linear(files).expect_err("nothing is brought in").refusals;
        assert!(refusals.iter().all(|refusal| refusal.id == "use.missing" && refusal.write.is_none()), "{refusals:#?}");
        assert!(refusals.iter().all(|refusal| refusal.also.len() <= MAX_LISTED), "{refusals:#?}");
    }
}

/// A program that lacks nothing never reads a library no `use` reaches:
/// its budget is what its own bytes give, and nothing more is read. A read
/// that names nothing in its file reads each library no `use` reaches
/// once, for the names it declares, and those bytes join the budget as
/// every byte read does; a library a `use` reaches is read once, as
/// before.
#[test]
fn a_program_that_lacks_nothing_reads_no_library() {
    let library = |path: &str| primer_compile::library(path).map_or(0, |text| (path.len() + text.len()) as u64);
    let all: u64 = primer_compile::library::LIBRARIES.iter().map(|(path, text)| (path.len() + text.len()) as u64).sum();
    let own = |source: &str| ("main.pr".len() + source.len()) as u64;
    let programs = [
        ("component App\n  state s = 1\n  derive x = s\n", true, 0),
        ("component App\n  state s = 1\n  derive x = nothing_named_so\n", false, all),
        ("use count from \"nuxie/person\"\ncomponent App\n  derive x = nothing_named_so\n", false, all),
        ("use count from \"nuxie/person\"\ncomponent App\n  resource x = count(\"opened\")\n", true, library("nuxie/person")),
    ];
    for (source, compiles, libraries) in programs {
        let (result, work) = within_budget(main_only(source.to_string()));
        assert_eq!(result.is_ok(), compiles, "{result:#?}");
        assert_eq!(read(work), own(source) + libraries, "{source}");
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    }
}

/// Many `${` in one quoted text, and in many: the reader refuses each text
/// once, and the checker refuses nothing more, in work linear in the text.
#[test]
fn many_templates_in_quotes() {
    let one = format!("component App\n  state x = 1\n  derive d = \"{}\"\n", "${x} ".repeat(50 * MANY));
    let many: String = (0..MANY).map(|i| format!("  derive d{i} = \"${{x}} ${{x}}\"\n")).collect();
    for source in [one, format!("component App\n  state x = 1\n{many}")] {
        let (result, work) = within_budget(main_only(source));
        let refusals = result.expect_err("a template in quotes").refusals;
        assert!(refusals.iter().all(|refusal| refusal.id == "text.template_in_quotes"), "{refusals:#?}");
        assert!(work.spent <= read(work) * LINEAR_PER_BYTE, "{work:?} for {} bytes", read(work));
    }
}

/// Forty thousand refusals of one mistake in one file: what is shown is
/// picked out in work linear in what was found, three listed and the rest
/// counted by the last.
#[test]
fn forty_thousand_of_one_mistake() {
    const FOUND: usize = 40_000;
    let states: String = (0..FOUND).map(|i| format!("  state s{i} = missing\n")).collect();
    let refused = linear(main_only(format!("component App\n{states}"))).expect_err("nothing is named so");
    assert_eq!(refused.refusals.len(), MAX_REPEATS, "{:#?}", refused.refusals.first());
    assert_eq!(refused.refusals.last().map(|refusal| refusal.repeats), Some(FOUND - MAX_REPEATS));
    assert_eq!(refused.more, 0);
}

/// Many files, each with many refusals: one listed from each of the first
/// files by path, in work linear in what was found.
#[test]
fn many_files_each_with_many_refusals() {
    let mut files: Files = (0..200)
        .map(|i| {
            let states: String = (0..200).map(|j| format!("  state s{j} = gone{j}\n")).collect();
            (format!("f{i}.pr"), format!("component C{i}\n{states}"))
        })
        .collect();
    files.push(("main.pr".to_string(), "component App\n".to_string()));
    let refused = linear(files).expect_err("nothing is named so");
    assert_eq!(refused.refusals.len(), MAX_REFUSALS);
    let listed: std::collections::BTreeSet<&str> = refused.refusals.iter().map(|refusal| refusal.file.as_str()).collect();
    assert_eq!(listed.len(), MAX_REFUSALS, "one from each file: {listed:?}");
    assert_eq!(refused.more, 200 * 200 - MAX_REFUSALS);
}

/// A program refused before its work runs out keeps what it found: each
/// refusal beside `limit.work` is one the same program gives with work to
/// spare, at the same place with the same id, and in every order the
/// files are handed in it is the same. The work to spare is a file of
/// comments, which nothing reads, handed in beside it.
#[test]
fn running_out_of_work_keeps_what_was_found() {
    let (main, many) = cut_short();
    let handed = [("main.pr", main.as_str()), ("many.pr", many.as_str())];
    let mut cut: Option<Refused> = None;
    for order in support::orders(&handed) {
        let (result, work) = check_with_work(&order, "main");
        assert!(work.exhausted(), "{work:?}");
        let refused = result.expect_err("a check that ran out is refused");
        match &cut {
            Some(first) => assert_eq!(&refused, first),
            None => cut = Some(refused),
        }
    }
    let cut = cut.expect("three orders");
    let kept: Vec<_> = cut.refusals.iter().filter(|refusal| refusal.id != "limit.work").collect();
    assert_eq!(cut.refusals.len(), kept.len() + 1, "{cut:#?}");
    assert!(kept.len() >= 3, "what was found before the work ran out: {cut:#?}");
    let pad = "// room to work\n".repeat(50_000);
    let padded = [handed[0], handed[1], ("zz_pad.pr", pad.as_str())];
    let (full, work) = check_with_work(&padded, "main");
    assert!(!work.exhausted(), "{work:?}");
    let full = full.expect_err("refused with work to spare");
    for one in kept {
        let same = full.refusals.iter().any(|other| other.file == one.file && other.id == one.id && other.at == one.at && other.write == one.write);
        assert!(same, "{one:#?} is not given with work to spare: {full:#?}");
    }
}

/// A root that presents a component with many props on many rows, a
/// product the check runs out of work on, after mistakes it found first
/// in both files: the root's text and the other file's (`many.pr`).
fn cut_short() -> (String, String) {
    // Each route is a line of the table and a `case` of the view, so the
    // rows' share of the budget grows with them; 2000 runs out of work.
    const COUNT: usize = 2000;
    let props: String = (0..COUNT).map(|i| format!("    p{i}: option<number>\n")).collect();
    let table: String = (0..COUNT).map(|i| format!("  r{i} \"/r{i}\"\n")).collect();
    let rows: String = (0..COUNT).map(|i| format!("      if e.name == \"r{i}\"\n        Many\n")).collect();
    let main = format!("use Many from \"many\"\nroutes nav\n{table}\ncomponent App\n  state count = 1\n  derive early = missing\n  derive near = cuont + 1\n  view\n    for e in stack(nav) key=e.id\n{rows}");
    let many = format!("component Many\n  state total = 1\n  derive later = totl + 1\n  props\n{props}");
    (main, many)
}

/// How many times each program here is compiled in one process. Every
/// hash map is seeded anew, so a walk of one in its hasher's order would
/// differ between them.
const COMPILES: usize = 16;

/// What a check that runs out of work keeps is the same in every compile
/// of one program: no walk of a hash map decides what is charged or
/// raised. A root reads many values another file derives under a long
/// path, and brings none of them in: the refusal of each word it
/// lacks is raised once the check of names is done, each charged its long
/// remedy, and for some count of reads the work runs out partway through
/// them. And the program of [`running_out_of_work_keeps_what_was_found`].
#[test]
fn a_check_that_runs_out_is_the_same_in_every_compile() {
    let long = format!("{}.pr", "x".repeat(MAX_PATH_BYTES - ".pr".len()));
    let mut partway = 0;
    for reads in [1500, 6000, 9000, 12000] {
        // Each value the other file declares is read once, forty to a
        // derive, so a read costs few bytes, as a bare value once did.
        let declared: String = (0..reads).map(|i| format!("derive v{i} = 1\n")).collect();
        let derives: String = (0..reads)
            .collect::<Vec<_>>()
            .chunks(40)
            .enumerate()
            .map(|(d, chunk)| format!("  derive d{d} = {}\n", chunk.iter().map(|i| format!("v{i}")).collect::<Vec<_>>().join(" + ")))
            .collect();
        let files: Files = vec![("main.pr".to_string(), format!("component App\n{derives}")), (long.clone(), declared)];
        let (first, work) = within_budget(files.clone());
        let first = first.expect_err("nothing is brought in");
        if work.exhausted() && first.refusals.iter().any(|refusal| refusal.id == "use.missing") {
            partway += 1;
        }
        for _ in 1..COMPILES {
            assert_eq!(within_budget(files.clone()).0.expect_err("refused"), first, "{reads} reads");
        }
    }
    assert!(partway > 0, "the work ran out while the words lacked were raised, for some count of reads");
    let (main, many) = cut_short();
    let handed = [("main.pr", main.as_str()), ("many.pr", many.as_str())];
    let first = check_with_work(&handed, "main").0.expect_err("refused");
    for _ in 1..COMPILES {
        assert_eq!(check_with_work(&handed, "main").0.expect_err("refused"), first);
    }
}

/// Twenty files with a mistake each sort before the root, whose check
/// runs out of work ([`cut_short`]): the cap is full of theirs, and the
/// refusal of the work running out is listed all the same, about the
/// root, and the value says the work ran out, in its JSON form too; in
/// every order and every compile.
#[test]
fn the_work_running_out_is_listed_past_a_full_cap() {
    let (main, many) = cut_short();
    let mistakes: Vec<(String, String)> = (0..MAX_REFUSALS).map(|i| (format!("a{i:02}.pr"), format!("component A{i}\n\tstate s = 1\n"))).collect();
    let mut handed: Vec<(&str, &str)> = mistakes.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    handed.extend([("main.pr", main.as_str()), ("many.pr", many.as_str())]);
    let mut first: Option<Refused> = None;
    for order in support::orders(&handed) {
        for _ in 0..COMPILES / 4 {
            let (result, work) = check_with_work(&order, "main");
            assert!(work.exhausted(), "{work:?}");
            let refused = result.expect_err("refused");
            assert!(refused.ran_out, "{refused:#?}");
            assert_eq!(refused.refusals.len(), MAX_REFUSALS, "{refused:#?}");
            let out: Vec<_> = refused.refusals.iter().filter(|refusal| refusal.id == "limit.work").collect();
            assert_eq!(out.len(), 1, "{refused:#?}");
            assert_eq!(out[0].file, "main");
            assert!(refused.more > 0, "{refused:#?}");
            assert!(refused.json().contains("\"ran_out\":true"), "{}", refused.json());
            match &first {
                Some(first) => assert_eq!(&refused, first),
                None => first = Some(refused),
            }
        }
    }
}

/// A `calc()` of `leaves` lengths `leaf` added two by two, so the tree
/// nests only as deep as the count of leaves has bits, well inside the
/// reader's limit on depth however many it holds.
fn added_two_by_two(leaf: &str, leaves: usize) -> String {
    if leaves <= 1 {
        return leaf.to_string();
    }
    let half = leaves / 2;
    format!("({} + {})", added_two_by_two(leaf, half), added_two_by_two(leaf, leaves - half))
}

/// A style whose `padding-top` is a `calc()` of `leaves` insets, named
/// `name`.
fn long_length(name: &str, leaves: usize) -> String {
    format!("style {name}\n  padding-top=\"calc({})\"\n\n", added_two_by_two("env(safe-area-inset-top)", leaves))
}

/// A `padding` and a `margin` in a style that starts from another, taken
/// by thousands of elements that each write a `padding` and a side after
/// it: each is placed as its four sides once in each style and once on
/// each element, so the check is linear in the program's size.
#[test]
fn sides_placed_on_many_elements_cost_linear_work() {
    let styles = "style Base\n  padding-top=1\n  padding=\"10 20\"\n  margin=\"1 2 3 4\"\n\nstyle S from Base\n  padding-top=2\n\n";
    let uses: String = (0..10_000).map(|_| "      box class=S padding=\"4 8\" padding-left=2\n".to_string()).collect();
    linear(main_only(format!("{styles}{}", presenting("", &uses)))).expect("checks clean");
}

/// One `calc()` of thousands of insets, in a style thousands of elements
/// take: each element holds the one tree, and compares it with itself by
/// where it is held, never by walking it, so the check is linear in the
/// program's size however large the tree and however many take it.
#[test]
fn one_long_length_taken_by_many_elements() {
    let uses: String = (0..10_000).map(|_| "      box class=S\n".to_string()).collect();
    let source = format!("{}{}", long_length("S", 16_384), presenting("", &uses));
    linear(main_only(source)).expect("checks clean");
}

/// One `calc()` of thousands of lengths in `rem`, in a style thousands of
/// elements take: whether it is below 0 at every text size is worked out
/// once, where the style is checked, a unit a node, so the check is
/// linear in the program's size however large the tree.
#[test]
fn one_long_length_in_rem_taken_by_many_elements() {
    let uses: String = (0..10_000).map(|_| "      box class=S\n".to_string()).collect();
    let source = format!("style S\n  padding-top=\"calc({})\"\n\n{}", added_two_by_two("1rem", 16_384), presenting("", &uses));
    linear(main_only(source)).expect("checks clean");
}

/// Two styles that each write the same long `calc()`, chosen between on
/// thousands of elements: the two trees are read apart, so whether they
/// agree is asked by walking them together, and the walk is charged a
/// unit a node for each element. Their product is many times the
/// program's size, so the check is refused as `limit.work`; a walk left
/// uncharged would check clean.
#[test]
fn two_long_lengths_written_alike_compared_on_many_elements() {
    let uses: String = (0..8192).map(|_| "      box class=(open ? A : B)\n".to_string()).collect();
    let source = format!("{}{}{}", long_length("A", 8192), long_length("B", 8192), presenting("", &uses));
    let (result, work) = within_budget(main_only(source));
    assert!(work.exhausted(), "{work:?}");
    result.expect_err("the work runs out");
}

/// A program whose `Home` shows a drawing, `lines` beneath its `svg`.
fn drawing(lines: &str) -> Files {
    main_only(format!(
        "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n      svg viewBox=\"0 0 48 48\" width=96\n{lines}"
    ))
}

/// An ordinary dashed stroke takes a small share of the work its program
/// is given: a ring of radius 20 in a 48 by 48 drawing, dashed `2 4`,
/// costs its dashes and gaps and their vertices, against the same ring
/// drawn whole. The share is written to the test log.
///
/// Oracle: the ring's length, 2 pi 20, about 126, makes 21 dashes and 21
/// gaps of a 6-long period; at a unit for each, and one for each vertex
/// of a dash, that is a few hundred units of a budget of over a million
/// ([`WORK_FLOOR`]), well under a thousandth.
#[test]
fn an_ordinary_dashed_stroke_costs_a_small_share_of_the_work() {
    let ring = |dashes: &str| drawing(&format!("        circle cx=24 cy=24 r=20 fill=\"none\" stroke=#000000 stroke-width=3{dashes}\n"));
    let (whole, plain) = within_budget(ring(""));
    whole.expect("the ring drawn whole checks clean");
    let (dashed, work) = within_budget(ring(" stroke-dasharray=\"2 4\""));
    dashed.expect("the dashed ring checks clean");
    let cost = work.spent.saturating_sub(plain.spent);
    let share = cost as f64 / work.budget as f64;
    let _ = writeln!(std::io::stderr(), "a ring of radius 20 dashed 2 4: {cost} units of {} ({:.4}% of the budget)", work.budget, share * 100.0);
    assert!(cost > 0, "the dashes are paid for: {plain:?} {work:?}");
    assert!(cost * 1000 < work.budget, "under a thousandth of the budget: {cost} of {}", work.budget);
}

/// A dashed stroke that would take more work than the program has left
/// is refused `limit.work` where its `stroke-dasharray` is written, and
/// the refusal names the part, by its `id`, and its pattern.
///
/// Oracle: a line 100000 long dashed `0.01 0.01` makes ten million dashes,
/// many times the budget a program of a few hundred bytes is given.
#[test]
fn dashes_past_the_work_left_name_their_part() {
    let (refused, work) = within_budget(drawing("        path id=\"rule\" d=\"M0 5 H100000\" stroke=#000000 stroke-dasharray=\"0.01 0.01\"\n"));
    assert!(work.exhausted(), "{work:?}");
    let refusals = refused.expect_err("the work runs out").refusals;
    let out = refusals.iter().find(|refusal| refusal.id == "limit.work").expect("limit.work");
    assert_eq!(out.at.start.line, 13, "at the path's line: {out:#?}");
    assert!(out.message.contains("`rule`") && out.message.contains("0.01 0.01"), "{}", out.message);
}

/// A long dash pattern written once on the `svg` is read again for each
/// part it strokes, and that is paid for: a pattern of 20000 bytes above
/// 2000 circles is read 40 million bytes over, more than the program's
/// size gives it, so it is refused `limit.work`, naming a circle by its
/// tag and line, rather than read without end.
///
/// Oracle: the budget, 64 units for each of the program's bytes (about
/// 150 thousand) and a floor of a mebibyte, about 11 million units, and
/// the pattern's 20000 bytes read for each of 2000 parts.
#[test]
fn a_long_pattern_above_many_parts_is_paid_for_each_part() {
    let pattern = "1 ".repeat(10_000);
    let circles: String = (0..2000).map(|_| "          circle cx=24 cy=24 r=10\n".to_string()).collect();
    let source = format!(
        "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n      svg viewBox=\"0 0 48 48\" width=96 fill=\"none\" stroke=#000000 stroke-dasharray=\"{pattern}\"\n        g\n{circles}"
    );
    let (refused, work) = within_budget(main_only(source));
    assert!(work.exhausted(), "{work:?}");
    let refusals = refused.expect_err("the work runs out").refusals;
    let out = refusals.iter().find(|refusal| refusal.id == "limit.work").expect("limit.work");
    assert!(out.message.contains("the `circle` on line"), "{}", out.message);
}

#[test]
fn limit_work_reports_active_span_stage_phase_and_top_phases() {
    use primer_compile::syntax::{Pos, Span};
    let uses: String = (0..8192).map(|_| "      box class=(open ? A : B)\n".to_string()).collect();
    let source = format!("{}{}{}", long_length("A", 8192), long_length("B", 8192), presenting("", &uses));
    let (result, work) = within_budget(main_only(source));
    assert!(work.exhausted(), "{work:?}");
    let refusals = result.expect_err("work exhausted").refusals;
    let out = refusals.iter().find(|r| r.id == "limit.work").expect("limit.work");
    assert_ne!(
        out.at,
        Span::new(Pos::new(1, 1), Pos::new(1, 1)),
        "expected exact active span rather than whole-file 1:1: {out:#?}"
    );
    assert!(out.message.contains("checking"), "expected stage: {}", out.message);
    assert!(out.message.contains("phase `"), "expected active phase: {}", out.message);
    assert!(out.message.contains("work units allowed"), "expected spent vs budget: {}", out.message);
    assert!(out.message.contains("top phases:"), "expected top-spending phases: {}", out.message);
}
