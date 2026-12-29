//! The emitter's work and stack are bounded. It spends from a budget of
//! its own, worked out from the bytes the check read as the checker's is,
//! and a program whose plan would cost more is refused with one
//! `limit.work`. It never panics, on a bounded stack: damaged
//! programs that happen to check clean, the deepest trees the reader
//! allows, and chains of values worked out in place.
//!
//! The stack: the emitter recurses once a level, each expression inside
//! another and each value worked out where it is read, to
//! `MAX_EMIT_DEPTH` levels. Each level is a few frames, so a thread of
//! 2 MiB holds the deepest program in an unoptimized build, the stack the
//! checker's own tests give the deepest trees.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use std::io::Write;

use primer_compile::limits::{MAX_LEVELS, MAX_REFUSALS, WORK_FLOOR, WORK_PER_BYTE};
use primer_compile::refusals::{self, Refused};
use primer_compile::{Header, Work, check, emit_for_host, emit_with_work};
use primer_plan::Plan;

/// The most lists around a number the checker takes: with the number,
/// `MAX_VALUE_DEPTH` levels.
const DEEPEST_LISTS: usize = primer_plan::limits::MAX_VALUE_DEPTH as usize - 1;

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };

/// The stack each program is emitted on (the module says why).
const STACK: usize = 2 << 20;

type Files = Vec<(String, String)>;

fn main_only(source: String) -> Files {
    vec![("main.pr".to_string(), source)]
}

/// Checks `files`, which must check clean, and emits the program on a
/// thread with a bounded stack. Requires that the emitter spent no more
/// than its budget, that a budget spent gives exactly one refusal,
/// `limit.work`, and that every refusal is one of the table's.
fn emitted(files: Files) -> (Result<Plan, Refused>, Work) {
    let emitting = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            let program = check(&handed, "main").unwrap_or_else(|refusals| panic!("the program checks clean: {refusals:#?}"));
            emit_with_work(&program, &HEADER)
        })
        .expect("a thread");
    let (result, work) = emitting.join().unwrap_or_else(|_| panic!("the emitter panicked"));
    let refused = if work.exhausted() { ", refused" } else { "" };
    let _ = writeln!(std::io::stderr(), "{} units spent of {}{refused}", work.spent, work.budget);
    assert!(work.spent <= work.budget + 1, "{work:?}");
    assert_eq!((work.budget - WORK_FLOOR) % WORK_PER_BYTE, 0, "{work:?}");
    if work.exhausted() {
        let refusals = &result.as_ref().expect_err("an emit that ran out is refused").refusals;
        assert_eq!(refusals.len(), 1, "{refusals:#?}");
        assert_eq!(refusals[0].id, "limit.work");
    }
    if let Err(Refused { refusals, faults, .. }) = &result {
        assert!(!refusals.is_empty() && refusals.len() <= MAX_REFUSALS, "{refusals:#?}");
        assert!(refusals.iter().all(|refusal| refusals::kind_of(refusal.id).is_some()), "{refusals:#?}");
        assert!(faults.is_empty(), "{faults:#?}");
    }
    (result, work)
}

/// A program refused for the limit `id`, once, and with nothing else.
fn too_large(files: Files, id: &str) {
    let (result, _) = emitted(files);
    let refusals = result.err().expect("the program is refused").refusals;
    assert_eq!(refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), [id], "{refusals:#?}");
}

/// What every program below starts with: the event its root starts on.
const STARTED: &str = "event client started()\n\n";

/// What every program below adds to its root: an `on` line that ends it.
const ENDING: &str = "  on started\n    leave\n  action leave\n    exit\n";

/// A root whose `on` line pushes the router's one route, shown by `Home`,
/// a component of its own, whose view is [`SHOWN`] and the lines after it.
const SHOWS: &str = "routes nav\n  home \"/\"\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\n";

/// The start of `Home`'s view, which [`SHOWS`] presents.
const SHOWN: &str = "component Home\n  view\n    column\n";

/// Expressions as deep as the reader reads, each in a root `derive`,
/// which is a row of its own written out whole.
#[test]
fn trees_as_deep_as_the_reader_reads() {
    let depth = 100;
    let programs = [
        format!("{STARTED}component App\n  derive d = {}true\n{ENDING}", "not ".repeat(depth)),
        // A list's value is as deep as the list and its number, which the
        // checker holds to `MAX_VALUE_DEPTH`.
        format!("{STARTED}component App\n  derive d = {}1{}\n{ENDING}", "[".repeat(DEEPEST_LISTS), "]".repeat(DEEPEST_LISTS)),
        // A bracket and the sum inside it are two levels of the reading.
        format!("{STARTED}component App\n  derive d = {}1{}\n{ENDING}", "(1 + ".repeat(depth / 2), ")".repeat(depth / 2)),
        format!("{STARTED}component App\n  derive d = {}1{}\n{ENDING}", "true ? ".repeat(depth / 4), " : 1".repeat(depth / 4)),
    ];
    for program in programs {
        let (result, _) = emitted(main_only(program));
        result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    }
}

/// A `derive` outside any component that the root's code reads is a row
/// made where it is first read, after every one it reads, so a chain of
/// them, each reading the one before, is followed as deep as the chain:
/// past `MAX_EMIT_DEPTH` the program is refused.
#[test]
fn a_chain_of_values_followed_where_read() {
    let count = 1000;
    let facts: String = (1..count).map(|i| format!("derive f{i} = f{} + 1\n", i - 1)).collect();
    let program = format!("{STARTED}derive f0 = 1\n{facts}component App\n  derive d = f{}\n{ENDING}", count - 1);
    too_large(main_only(program), "limit.read_depth");
    // A short chain is written out.
    let facts: String = (1..20).map(|i| format!("derive f{i} = f{} + 1\n", i - 1)).collect();
    let (result, _) = emitted(main_only(format!("{STARTED}derive f0 = 1\n{facts}component App\n  derive d = f19\n{ENDING}")));
    result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
}

/// Each `derive` outside a component reads the one before twice. Read by
/// the root's code, each is a derive row written once, so the chain costs
/// work linear in its length. Read by a component that is not the root,
/// in its view, each is worked out in place, and writing the last doubles
/// at each step: the budget runs out long before the plan would hold it.
#[test]
fn a_chain_that_doubles() {
    let count = 60;
    let facts: String = (1..count).map(|i| format!("derive f{i} = f{0} + f{0}\n", i - 1)).collect();
    let (result, work) = emitted(main_only(format!("{STARTED}derive f0 = 1\n{facts}component App\n  derive d = f{}\n{ENDING}", count - 1)));
    let plan = result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert_eq!(plan.tables().derives.len(), count + 1);
    assert!(work.spent * 8 < work.budget, "{work:?}");
    let shown = format!("{SHOWN}      if f{} > 0\n        text \"Many\"\n", count - 1);
    too_large(main_only(format!("{STARTED}derive f0 = 1\n{facts}{SHOWS}{shown}")), "limit.work");
}

/// A text of 32 KiB, as a literal and as a template's text, through ten
/// `derive`s outside a component, each reading the one before twice.
///
/// Read by the root's code, each is a derive row, and the text reaches
/// the plan's strings once, in work a small part of the budget.
///
/// Read by a component that is not the root, in its view, the last is
/// worked out in place, the text read 1024 times. A text is never copied for a
/// use: each is a search of the strings already written, charged by the
/// text's length. So the program is written with the text once, or
/// refused as too large, and either way the work spent covers at least a
/// unit for each 64 bytes compared.
#[test]
fn a_long_text_through_doubling_values() {
    let long = "a".repeat(32 << 10);
    let doubling: String = (1..=10).map(|i| format!("derive t{i} = true ? t{0} : t{0}\n", i - 1)).collect();
    let starts = [format!("derive t0 = \"{long}\"\n"), format!("derive s = \"b\"\nderive t0 = `${{s}}{long}`\n")];
    let copies = |plan: &Plan| plan.tables().strings.iter().filter(|text| text.len() >= long.len()).count();
    for start in starts {
        let (result, work) = emitted(main_only(format!("{STARTED}{start}{doubling}component App\n  derive d = t10\n{ENDING}")));
        let plan = result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
        assert_eq!(copies(&plan), 1);
        assert!(work.spent * 8 < work.budget, "{work:?}");

        let shown = format!("{SHOWN}      if t10 == \"\"\n        text \"Empty\"\n");
        let (result, work) = emitted(main_only(format!("{STARTED}{start}{doubling}{SHOWS}{shown}")));
        match result {
            Ok(plan) => assert_eq!(copies(&plan), 1),
            Err(refused) => assert_eq!(refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["limit.work"]),
        }
        let compared = 1024 * (long.len() as u64 / 64);
        assert!(work.spent >= compared.min(work.budget), "{work:?}");
    }
}

/// The plan's builder looks each name up in all the names before it, so a
/// program with very many names costs work that grows as their square,
/// and past its budget is refused.
#[test]
fn very_many_names_are_refused_as_too_large() {
    let states: String = (0..3000).map(|i| format!("  state s{i} = {i}\n")).collect();
    too_large(main_only(format!("{STARTED}component App\n{states}{ENDING}")), "limit.work");
}

/// A program with a few hundred names is written within its budget.
#[test]
fn a_few_hundred_names_are_written() {
    let states: String = (0..300).map(|i| format!("  state s{i} = {i}\n")).collect();
    let (result, work) = emitted(main_only(format!("{STARTED}component App\n{states}{ENDING}")));
    let plan = result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert_eq!(plan.tables().slots.len(), 300);
    assert!(!work.exhausted());
}

/// Oracle: the work of each widening. A value of an enum of 250 words
/// stored where an enum of those words and one more is needed is the same
/// word, and the emitter looks each of its words up in the wider set once:
/// about the narrow set's bytes for each place it is stored. Reading the
/// wider set for each word instead is about 250 times that, near 250,000
/// units a place, so a hundred such places would spend the program's whole
/// budget, a few hundred thousand units.
#[test]
fn widening_between_large_enums_is_one_look_a_word() {
    let words = |count: usize| (0..count).map(|i| format!("\"w{i}\"")).collect::<Vec<_>>().join(", ");
    let program = |places: usize| {
        let stores: String = (0..places).map(|i| format!("  action a{i}\n    wide = narrow\n")).collect();
        format!(
            "{STARTED}component App\n  state wide: enum<{}> = \"w0\"\n  state narrow: enum<{}> = \"w0\"\n{stores}{ENDING}",
            words(251),
            words(250)
        )
    };
    let narrow_bytes: u64 = (0..250).map(|i| format!("w{i}").len() as u64 + 1).sum();
    let (one, one_work) = emitted(main_only(program(1)));
    one.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let (many, many_work) = emitted(main_only(program(101)));
    many.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(!many_work.exhausted(), "{many_work:?}");
    let each = (many_work.spent - one_work.spent) / 100;
    assert!(each < 16 * narrow_bytes, "{each} units a place, {narrow_bytes} bytes of words: {many_work:?}");
}

/// A root presenting `Home`, and `Home` with a state `s` and this view.
fn with_view(view: &str) -> Files {
    main_only(format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  state s = true\n  view\n{view}"
    ))
}

/// A view nested as deep as the reader reads, an `if` held by each
/// element and the element each shows inside the next.
#[test]
fn a_view_as_deep_as_the_reader_reads() {
    let levels = 12;
    let view: String = (0..levels)
        .map(|level| {
            let indent = "  ".repeat(2 + 2 * level);
            format!("{indent}if s\n{indent}  box id=\"b{level}\" width=(s ? 10 : 20)\n")
        })
        .collect();
    let (result, _) = emitted(with_view(&view));
    let plan = result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert_eq!(plan.tables().regions.len(), levels);
    assert_eq!(plan.tables().bindings.len(), levels);
}

/// A view nested to the deepest line `limit.levels` allows (`MAX_LEVELS`
/// indentation levels: `component`, `view`, `MAX_LEVELS - 3` nested `column`
/// elements, and a leaf `text`) checks and emits its plan, scene records,
/// and editor map on a bounded 2 MiB stack without overflowing; one level
/// deeper is refused as `limit.levels`.
#[test]
fn limit_levels_deepest_view_checks_and_emits_scene() {
    let nested = |columns: usize| {
        let mut view = String::new();
        for level in 0..columns {
            view.push_str(&"  ".repeat(2 + level));
            view.push_str("column\n");
        }
        view.push_str(&"  ".repeat(2 + columns));
        view.push_str("text \"deep\"\n");
        with_view(&view)
    };
    let max_columns = MAX_LEVELS - 3;
    let deepest = nested(max_columns);
    let built = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let handed: Vec<(&str, &str)> = deepest.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            let program = check(&handed, "main").unwrap_or_else(|refusals| panic!("checks clean: {refusals:#?}"));
            emit_for_host(&program, &handed, &HEADER).unwrap_or_else(|refusals| panic!("emits clean: {refusals:#?}"))
        })
        .expect("a thread")
        .join()
        .expect("deep view checks and emits without overflowing the stack");
    assert!(built.scene.file.is_empty(), "wholly command-made deep view emits no .riv bytes");
    assert!(!built.plan.tables().elements.is_empty(), "command elements are written");
    assert!(!built.map.components.is_empty(), "the editor map is written");

    let too_deep = nested(max_columns + 1);
    let handed: Vec<(&str, &str)> = too_deep.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let refused = check(&handed, "main").expect_err("one level past MAX_LEVELS is refused");
    assert_eq!(refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["limit.levels"], "{refused:#?}");
    assert!(refused.faults.is_empty(), "{refused:#?}");
}

/// A `preview` reading the end of a long chain of top-level `derive`s (deep
/// enough to overflow a 2 MiB stack if the checker recursed per link) checks
/// without crashing and is refused with `limit.read_depth` during emit.
#[test]
fn preview_reading_deep_derive_chain_refuses_read_depth_on_bounded_stack() {
    use std::fmt::Write as _;

    let chain_len = 25_000usize;
    let mut main = String::from(
        "routes nav\n  card \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"card\"))\n  view\n    for e in stack(nav) key=e.id\n      Card(on=true)\n\n",
    );
    let mut card = String::from("derive d0 = true\n");
    for i in 1..chain_len {
        let _ = writeln!(card, "derive d{i} = not d{}", i - 1);
    }
    let _ = write!(
        card,
        "\ncomponent Card\n  props\n    on: boolean\n  view\n    text (on ? \"on\" : \"off\")\n\npreview \"Deep\"\n  Card(on=d{})\n",
        chain_len - 1
    );
    main.insert_str(0, "use Card from \"card\"\n\n");

    let files = vec![("main.pr".to_string(), main), ("card.pr".to_string(), card)];
    let refused = std::thread::Builder::new()
        .stack_size(STACK)
        .spawn(move || {
            let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
            let program = check(&handed, "main").unwrap_or_else(|refusals| panic!("checks clean before emit depth limit: {refusals:#?}"));
            emit_for_host(&program, &handed, &HEADER).expect_err("deep derive chain in preview is refused at emit")
        })
        .expect("a thread")
        .join()
        .expect("deep derive chain in preview does not overflow a 2 MiB stack");
    assert_eq!(refused.refusals.iter().map(|r| r.id).collect::<Vec<_>>(), ["limit.read_depth"], "{refused:#?}");
    assert!(refused.faults.is_empty(), "{refused:#?}");
}

/// The plan holds a component to 256 bindings and 64 regions: a view past
/// either is refused as too large, once.
#[test]
fn a_view_past_the_plan_s_limits_is_refused_as_too_large() {
    let bindings: String = (0..300).map(|_| "    box width=(s ? 10 : 20)\n").collect();
    too_large(with_view(&bindings), "limit.plan");
    let regions: String = (0..70).map(|_| "    if s\n      box\n").collect();
    too_large(with_view(&regions), "limit.plan");
}

/// More texts with no `font-size` than a component holds bindings: each
/// is `1rem`, worked out once, by one binding on the first, and every
/// other is a target of its address, not a row of the plan, so the view
/// is not too large.
#[test]
fn texts_with_no_size_past_the_binding_limit_share_one_binding() {
    let texts: String = (0..300).map(|_| "    text \"x\"\n").collect();
    let (result, _) = emitted(with_view(&texts));
    let plan = result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let t = plan.tables();
    let keys: Vec<Option<&str>> = t.bindings.iter().map(|binding| t.string(binding.key)).collect();
    assert_eq!(keys, [Some("font-size")], "one binding, of the first text's size");
}

const STILLWATER: &[(&str, &str)] = &[
    ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
    ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
    ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
];

const PAPER: &[(&str, &str)] = &[
    ("main.pr", include_str!("../fixtures/paper/onboarding.pr")),
    ("main.pr", include_str!("../fixtures/paper/purchase.pr")),
];

/// Stillwater is written well within its budget.
#[test]
fn stillwater_is_written_within_its_budget() {
    let files: Files = STILLWATER.iter().map(|(path, text)| (path.to_string(), text.to_string())).collect();
    let (result, work) = emitted(files);
    result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(work.spent * 8 < work.budget, "{work:?}");
}

/// Pieces a damaged program is built from.
const PIECES: &[&str] = &[
    "not ", "none", "true", "false", "1", "0", "\"text\"", "+ 1", "and true", "or false", "?? 1", "go(paywall)", "exit",
    "dismiss", "back", "once", "replace", "pending(purchase)", "[1]", "(", ")", ",", " ", "\n", "\n  ", "\n    ",
];

struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_f491_4f6c_dd1d)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound.max(1) as u64) as usize
    }
}

/// Damaged programs: each that still checks clean is emitted, and never
/// panics the emitter or passes its budget. Swapping whole lines and
/// words keeps many of them checking clean.
#[test]
fn damaged_programs_never_panic() {
    let mut rng = Rng(0x656d_6974_7465_7221);
    let bases: Vec<Files> = vec![
        STILLWATER.iter().map(|(p, t)| (p.to_string(), t.to_string())).collect(),
        vec![(PAPER[0].0.to_string(), PAPER[0].1.to_string())],
        vec![(PAPER[1].0.to_string(), PAPER[1].1.to_string())],
    ];
    let mut clean = 0;
    for round in 0..1500 {
        let mut files = bases[round % bases.len()].clone();
        for _ in 0..=rng.below(3) {
            let which = rng.below(files.len());
            let text = files[which].1.clone();
            let mut lines: Vec<String> = text.split('\n').map(str::to_string).collect();
            match rng.below(4) {
                0 => {
                    let (a, b) = (rng.below(lines.len()), rng.below(lines.len()));
                    lines.swap(a, b);
                }
                1 => {
                    let at = rng.below(lines.len());
                    lines.remove(at);
                }
                _ => {
                    let at = rng.below(lines.len());
                    let line = &mut lines[at];
                    let cut = rng.below(line.len().saturating_add(1));
                    if line.is_char_boundary(cut) {
                        line.insert_str(cut, PIECES[rng.below(PIECES.len())]);
                    }
                }
            }
            files[which].1 = lines.join("\n");
        }
        let handed: Vec<(&str, &str)> = files.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
        if check(&handed, "main").is_ok() {
            clean += 1;
            let _ = emitted(files);
        }
    }
    let _ = writeln!(std::io::stderr(), "{clean} damaged programs checked clean and were emitted");
    assert!(clean > 0);
}

/// A component of `MAX_CALLS` calls, every mutation and read a plan holds,
/// a derive `all` that is true while any of them is out, read through a
/// balanced `or` of one shallow derive each, and a task whose `when` is
/// `when`.
fn every_call(when: &str) -> String {
    use primer_compile::limits::MAX_CALLS;
    let mutations = primer_plan::limits::MAX_MUTATIONS as usize;
    let mut body = String::from("  state ready = false\n");
    for i in 0..MAX_CALLS {
        if i < mutations {
            body.push_str(&format!("  mutation m{i}: Checked\n  action s{i}\n    send m{i} = check(\"x\")\n  derive d{i} = pending(m{i})\n"));
        } else {
            body.push_str(&format!("  resource r{i} = free(name=\"ada\")\n  derive d{i} = pending(r{i})\n"));
        }
    }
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
    body.push_str(&format!("  derive all = {}\n", balanced(&names)));
    format!(
        "{STARTED}shape Checked\n  days: number\nsend check(code: string): Checked  needs client\n\nshape Free\n  taken: boolean\nsource free(name: string): Free  needs server\n\ncomponent App\n{body}{ENDING}  action arm\n    ready = true\n  task t  when {when}\n    change(arm)\n"
    )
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

/// A `when` as deep as the checker takes, `ready and` a chain of `not`
/// over `all`, whose part reads every call a plan holds: it checks, its
/// plan is written and loads, and its waiting condition, the part under
/// its guard, is deeper than `MAX_DEPTH` by at most `MAX_GUARD_DEPTH`.
#[test]
fn a_when_as_deep_as_the_checker_takes_over_every_call() {
    use primer_compile::limits::{MAX_DEPTH, MAX_GUARD_DEPTH};
    let when = |nots: usize| format!("ready and {}all", "not ".repeat(nots));
    let checks = |nots: usize| check(&[("main.pr", every_call(&when(nots)).as_str())], "main");
    let deepest = (0..=MAX_DEPTH).rev().find(|nots| checks(*nots).is_ok()).expect("some depth checks");
    let past = checks(deepest + 1).expect_err("one deeper is refused").refusals;
    assert_eq!(past.iter().map(|refusal| refusal.id).collect::<Vec<_>>(), ["limit.depth"], "{past:#?}");
    let program = checks(deepest).unwrap();
    let waits = &program.components[0].tasks[0].waits;
    assert!(height(waits) > MAX_DEPTH, "a waiting condition {} deep", height(waits));
    assert!(height(waits) <= MAX_DEPTH + MAX_GUARD_DEPTH, "a waiting condition {} deep", height(waits));
    let (result, _) = emitted(main_only(every_call(&when(deepest))));
    result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
}

/// A program whose task's `when` is `ready and`, `nots` of `not`, and a
/// chain of `chain` functions over `argument`, each handing it to the one
/// before under four `not`s, so each is several levels deep for one
/// parameter, and the chain reaches the emitter's limit before a body's
/// limit on values held at once; the source `free` answers the resource
/// `taken`.
fn through_functions(chain: usize, nots: usize, argument: &str) -> Files {
    let functions: String = (1..=chain).map(|i| format!("fn g{i}(x: boolean): boolean = not not not not g{}(x)\n", i - 1)).collect();
    main_only(format!(
        "{STARTED}shape Free\n  taken: boolean\nsource free(name: string): Free  needs server\n\nfn g0(x: boolean): boolean = x\n{functions}\ncomponent App\n  state ready = false\n  state flag = false\n  resource taken = free(name=\"ada\")\n{ENDING}  action arm\n    ready = true\n  task t  when ready and {}g{chain}({argument})\n    change(arm)\n",
        "not ".repeat(nots)
    ))
}

/// The program written, or where it is refused, each refusal
/// `limit.read_depth`, once for each body that goes too deep.
fn written(files: Files) -> Result<Plan, Vec<(u32, u32)>> {
    emitted(files).0.map_err(|refused| {
        assert!(refused.refusals.iter().all(|refusal| refusal.id == "limit.read_depth"), "{refused:#?}");
        refused.refusals.iter().map(|refusal| (refusal.at.start.line, refusal.at.start.column)).collect()
    })
}

/// A call part is written one level deeper in a task's waiting condition
/// than in its `when`, and the emitter writes a waiting condition that
/// level past its limit. With `flag`, state, as the argument, the `when` is
/// its own waiting condition, which finds the `when` at exactly
/// `MAX_EMIT_DEPTH`. With `current(taken)` in its place, a leaf as `flag`
/// is, that `when` is written and loads, and its waiting condition is the
/// part under its guard; one level deeper is refused as `limit.read_depth`
/// wherever the `flag` program one level deeper is, for the `when` itself,
/// and for its waiting condition besides.
#[test]
fn a_call_part_at_the_emitters_deepest_is_written() {
    use primer_compile::checked::{Call, ExprKind};
    use primer_compile::limits::MAX_EMIT_DEPTH;
    let chain = (0..MAX_EMIT_DEPTH).find(|chain| written(through_functions(*chain + 1, 0, "flag")).is_err()).expect("a chain too deep");
    // Short of the limit by less than one function: `not`s fill the rest,
    // a level each.
    let chain = chain.saturating_sub(1);
    let nots = (0..MAX_EMIT_DEPTH).find(|nots| written(through_functions(chain, *nots + 1, "flag")).is_err()).expect("nots too deep");
    written(through_functions(chain, nots, "current(taken)")).unwrap_or_else(|ids| panic!("refused at the limit: {ids:?}"));
    let program = through_functions(chain, nots, "current(taken)");
    let handed: Vec<(&str, &str)> = program.iter().map(|(path, text)| (path.as_str(), text.as_str())).collect();
    let checked = check(&handed, "main").unwrap();
    let mut waits = &checked.components[0].tasks[0].waits;
    let ExprKind::Binary { right, .. } = &waits.kind else { panic!("`ready and`: {:?}", waits.kind) };
    waits = right;
    for _ in 0..nots {
        let ExprKind::Not(inner) = &waits.kind else { panic!("a `not`: {:?}", waits.kind) };
        waits = inner;
    }
    let ExprKind::If { condition, otherwise, .. } = &waits.kind else { panic!("the guard's `if`: {:?}", waits.kind) };
    assert!(matches!(condition.kind, ExprKind::Call(Call::ReadPending(_))), "{:?}", condition.kind);
    assert!(matches!(otherwise.kind, ExprKind::Call(Call::Function { .. })), "{:?}", otherwise.kind);
    let past = written(through_functions(chain, nots + 1, "current(taken)")).err().expect("one deeper is refused");
    let control = written(through_functions(chain, nots + 1, "flag")).err().expect("the control one deeper is refused");
    assert!(control.iter().all(|at| past.contains(at)), "{past:?} and {control:?}");
}

/// A block of many frames whose curve passes `opacity`'s ends between
/// each two, keyed on many elements: each segment is cut where it passes,
/// and every key the cuts add is charged, so the program is written well
/// within its budget, the work linear in the frames and elements.
#[test]
fn many_frames_cut_where_their_curve_passes_stay_within_the_budget() {
    let frames: String = (0..=100).map(|percent| format!("  {percent}% opacity={}\n", percent % 2)).collect();
    let boxes: String = (0..16).map(|_| "      box width=4 height=4 animation=\"k 100s cubic-bezier(0, 2, 1, 2) infinite\"\n").collect();
    let (result, work) = emitted(main_only(format!("{STARTED}{SHOWS}keyframes k\n{frames}\n{SHOWN}{boxes}")));
    result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(work.spent * 2 < work.budget, "{work:?}");
}

/// Many frames whose values are worked out, each from a `fn`, are written
/// once each, worked out over one copy of the plan, and charged as any
/// value is: the program is written well within its budget.
#[test]
fn many_worked_frame_values_stay_within_the_budget() {
    let frames: String = (0..=100).map(|percent| format!("  {percent}% opacity=faded({})\n", percent % 4 + 1)).collect();
    let boxes: String = (0..40).map(|_| "      box width=4 height=4 animation=\"k 100s infinite\"\n").collect();
    let (result, work) = emitted(main_only(format!("{STARTED}{SHOWS}fn faded(x: number): number = 1 / x\n\nkeyframes k\n{frames}\n{SHOWN}{boxes}")));
    result.unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(work.spent * 2 < work.budget, "{work:?}");
}

/// A waiting condition whose guard goes deeper than its `when`: `ready and
/// all`, its part a derive read, waits on every call a plan holds through a
/// guard eight levels deep, and is written.
#[test]
fn a_guard_deeper_than_its_when_is_written() {
    let source = every_call("ready and all");
    let checked = check(&[("main.pr", source.as_str())], "main").unwrap();
    let task = &checked.components[0].tasks[0];
    assert!(height(&task.waits) > height(&task.when) + 1, "{} and {}", height(&task.waits), height(&task.when));
    written(main_only(source)).unwrap_or_else(|ids| panic!("{ids:?}"));
}

#[test]
fn limit_work_in_emitter_reports_active_span_stage_phase_and_top_phases() {
    use primer_compile::syntax::{Pos, Span};
    let count = 60;
    let facts: String = (1..count).map(|i| format!("derive f{i} = f{0} + f{0}\n", i - 1)).collect();
    let shown = format!("{SHOWN}      if f{} > 0\n        text \"Many\"\n", count - 1);
    let (result, work) = emitted(main_only(format!("{STARTED}derive f0 = 1\n{facts}{SHOWS}{shown}")));
    assert!(work.exhausted(), "{work:?}");
    let refusals = result.expect_err("emitter exhausted").refusals;
    let [out] = refusals.as_slice() else { panic!("expected 1 limit.work, got {refusals:#?}") };
    assert_eq!(out.id, "limit.work");
    assert_ne!(
        out.at,
        Span::new(Pos::new(1, 1), Pos::new(1, 1)),
        "expected active expression/component span rather than 1:1: {out:#?}"
    );
    assert!(out.message.contains("writing"), "expected stage `writing`: {}", out.message);
    assert!(out.message.contains("phase `"), "expected active phase: {}", out.message);
    assert!(out.message.contains("work units allowed"), "expected spent vs budget: {}", out.message);
    assert!(out.message.contains("top phases:"), "expected top phases breakdown: {}", out.message);
}

/// Many states and handlers driving `PlanTableSummary::from_tables` during final
/// plan loading: whenever the emitter's work meter is exhausted (even during
/// `PlanTableSummary::from_tables`), emission MUST refuse with `limit.work`
/// rather than succeeding or silently passing an exhausted meter to `load_plan`.
#[test]
fn meter_exhaustion_in_finish_and_plan_summary_never_succeeds() {
    let states: String = (0..120).map(|i| format!("  state s{i} = {i}\n")).collect();
    let actions: String = (0..120).map(|i| format!("  action a{i}\n    s{i} = s{i} + 1\n")).collect();
    let buttons: String = (0..120)
        .map(|i| format!("      button press=a{i}\n        text \"b{i}\"\n"))
        .collect();
    let source = format!(
        "{STARTED}routes nav\n  home \"/\"\ncomponent App\n{states}  on started\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n{actions}  view\n    for e in stack(nav) key=e.id\n      Home({})\ncomponent Home\n  props\n{}\n  view\n    column\n{buttons}",
        (0..120).map(|i| format!("a{i}=a{i}")).collect::<Vec<_>>().join(", "),
        (0..120).map(|i| format!("    a{i}: action")).collect::<Vec<_>>().join("\n"),
    );
    // `emitted` asserts the invariant: `work.exhausted() => Err([limit.work])`.
    let (result, work) = emitted(main_only(source));
    if work.exhausted() {
        let refusals = result.expect_err("exhausted emit must refuse").refusals;
        assert_eq!(refusals.len(), 1);
        assert_eq!(refusals[0].id, "limit.work");
    }
}
