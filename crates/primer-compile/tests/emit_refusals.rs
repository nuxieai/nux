//! Each refusal the emitter gives, earned by a small program written for
//! it. Each program checks clean, and its plan is refused with that
//! refusal's id, at the place the one thing is written, and with nothing
//! else. The place is found in the program's own text.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

use primer_compile::refusals::{self, Refusal, Refused, Stage};
use primer_compile::{Header, check, emit, emit_with_tests};

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };

/// Where the `nth` (from 0) `needle` starts in `source`: its line and its
/// column, counted in characters from one.
fn place(source: &str, needle: &str, nth: usize) -> (u32, u32) {
    let (offset, _) = source.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("{needle:?} is not in the program"));
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (u32::try_from(line).unwrap(), u32::try_from(column).unwrap())
}

/// The emitter's refusals of `files`, whose root is `main` and which
/// check clean, the same each time.
fn emit_refusals(files: &[(&str, &str)]) -> Vec<Refusal> {
    let program = check(files, "main").unwrap_or_else(|refusals| panic!("the program checks clean: {refusals:#?}"));
    let first = match emit(&program, &HEADER) {
        Ok(_) => panic!("expected refusals, and the plan was written"),
        Err(refused) => refused,
    };
    for _ in 0..4 {
        assert!(emit(&program, &HEADER).err() == Some(first.clone()), "one program emitted twice gave two results");
    }
    assert_eq!(first.stage, Stage::Writing);
    assert!(first.faults.is_empty(), "{first:#?}");
    support::assert_places(&first, files, "main");
    first.refusals
}

/// `files` are refused by the emitter with `id` only, once at the `nth`
/// `needle` of the file named `path`.
fn refused_in(files: &[(&str, &str)], id: &str, path: &str, needle: &str, nth: usize) -> Vec<Refusal> {
    let refusals = emit_refusals(files);
    let source = files.iter().find(|(file, _)| file.strip_suffix(".pr") == Some(path)).map(|(_, text)| *text).expect("the file");
    let (line, column) = place(source, needle, nth);
    assert!(refusals.iter().all(|refusal| refusal.id == id), "expected only {id}, found {refusals:#?}");
    assert!(
        refusals.iter().any(|refusal| refusal.file == path && refusal.at.start.line == line && refusal.at.start.column == column),
        "expected {id} at {path}:{line}:{column}, found {refusals:#?}"
    );
    let kind = refusals::kind_of(id).expect("a kind in the table");
    // A kind raised at many places gives each its own remedy or an edit.
    let at_each = refusals::AT_EACH_PLACE.contains(&kind);
    assert!(refusals.iter().all(|refusal| !refusal.fix.is_empty() && !(at_each && refusal.general() && refusal.write.is_none())), "{refusals:#?}");
    refusals
}

/// `source` is refused by the emitter with `id` only, once at the `nth`
/// `needle`.
fn refused_nth(source: &str, id: &str, needle: &str, nth: usize) {
    refused_in(&[("main.pr", source)], id, "main", needle, nth);
}

fn refused(source: &str, id: &str, needle: &str) {
    refused_nth(source, id, needle, 0);
}

/// A plan shows text, numbers and enum values in a template. A boolean
/// and a duration are refused at the value; a number and an enum value
/// are shown. What each refusal says to write is followed in
/// `followed.rs`.
#[test]
fn template_not_text() {
    let template = |ty: &str, start: &str| {
        format!(
            "\
event client started()

component App
  state shown: {ty} = {start}
  state tries = 0
  state note = \"\"
  on started
    leave
  action leave
    note = `closed ${{tries}} with ${{shown}}`
"
        )
    };
    for (ty, start) in [("boolean", "false"), ("duration", "2s")] {
        let source = template(ty, start);
        refused_in(&[("main.pr", source.as_str())], "template.not_text", "main", "shown}", 0);
    }
    for (ty, start) in [("number", "2.5"), ("enum<\"free\", \"paid\">", "\"free\"")] {
        let source = template(ty, start);
        let program = check(&[("main.pr", source.as_str())], "main").expect("the template checks");
        assert!(emit(&program, &HEADER).is_ok(), "a template shows a {ty}");
    }
}

/// Two files each declare `resource value: number`, one answered by the
/// client and one by the server, and each reads it in a `derive` the
/// root reads. The host knows each by the name `value`, so the plan would
/// hold one of them: the second read is refused, naming both.
#[test]
fn host_one_name_across_files() {
    let a = "resource value: number  needs client\nderive first = value\n";
    let b = "resource value: number  needs server\nderive second = value\n";
    let main = "\
use first from \"a\"
use second from \"b\"

event client started()

component App
  derive one = first
  derive two = second
  on started
    leave
  action leave
    exit
";
    let refusals = refused_in(&[("main.pr", main), ("a.pr", a), ("b.pr", b)], "host.one_name", "b", "value", 1);
    let message = &refusals[0].message;
    assert!(message.contains("declared in `a`") && message.contains("declared in `b`"), "{message}");
}

/// Reads of `nuxie/person`'s `count` that differ (in the event, in the
/// span, or a span left out or given as `none`) are two rows with two
/// names, or the second is refused (`host.one_name`): every pair,
/// generated. A row is found by the read's structure, and its name is the
/// read's call written out in full, so two names are equal only for two
/// reads the host could not tell apart, which is refused. What a count is
/// handed is fixed (a literal), so no read reads state
/// (`fact.history_args`).
#[test]
fn calls_that_differ_never_share_a_name() {
    let calls = [
        "count(\"a\")",
        "count(\"b\")",
        "count(\"a, b\")",
        "count(\" a\")",
        "count(\"\")",
        "count(\"a\", within=7d)",
        "count(\"a\", within=30d)",
        "count(\"b\", within=7d)",
        "count(\"a\", within=1h)",
        "count(\"a\", within=none)",
    ];
    let program = |reads: &[&str]| {
        let lines: String = reads.iter().enumerate().map(|(at, read)| format!("  resource r{at} = {read}\n  derive d{at} = r{at}\n")).collect();
        format!("use count from \"nuxie/person\"\n\nevent client started()\n\ncomponent App\n{lines}  on started\n    leave\n  action leave\n    exit\n")
    };
    let names = |plan: &primer_plan::Plan| -> Vec<String> {
        let tables = plan.tables();
        tables.facts.iter().map(|fact| tables.string(fact.name).unwrap_or_default().to_string()).collect()
    };
    let (mut pairs, mut refused) = (0, 0);
    for (at, first) in calls.iter().enumerate() {
        for second in &calls[at + 1..] {
            pairs += 1;
            let main = program(&[first, second]);
            let files = [("main.pr", main.as_str())];
            let checked = check(&files, "main").unwrap_or_else(|refusals| panic!("{first} and {second} check clean: {refusals:#?}"));
            match emit(&checked, &HEADER) {
                Ok(plan) => {
                    let names = names(&plan);
                    assert_eq!(names.len(), 2, "{first} and {second}: {names:?}");
                    assert_ne!(names[0], names[1], "{first} and {second} share a name");
                }
                Err(Refused { refusals, faults, .. }) => {
                    assert!(faults.is_empty(), "{first} and {second}: {faults:#?}");
                    assert!(refusals.iter().all(|refusal| refusal.id == "host.one_name"), "{first} and {second}: {refusals:#?}");
                    refused += 1;
                }
            }
        }
    }
    // One library declares `count`, so the host tells every pair apart.
    assert_eq!((pairs, refused), (calls.len() * (calls.len() - 1) / 2, 0));
}

/// An action made for a request that runs later is named by the request
/// as written: `exit` is a word no action may be named.
#[test]
fn no_action_is_named_as_a_request() {
    for word in ["exit"] {
        let source = format!("component App\n  action {word}\n    exit\n");
        let refusals = check(&[("main.pr", source.as_str())], "main").expect_err("the name is refused").refusals;
        assert!(refusals.iter().any(|refusal| refusal.id == "name.reserved"), "{word}: {refusals:#?}");
    }
}

/// A duration scaled by a number: the checker takes it, and the machine
/// multiplies and divides numbers only, with no instruction between a
/// duration and a number. Refused where it is written, never a plan that
/// loads and then faults when the action runs.
#[test]
fn plan_no_instruction() {
    let times = "\
event client started()

component App
  state delay = 2s
  on started
    slower
  action slower
    delay = delay * 2
";
    refused_nth(times, "plan.no_instruction", "delay", 2);
    let divided = "\
event client started()

component App
  state delay = 2s
  on started
    faster
  action faster
    delay = delay / 2
";
    refused_nth(divided, "plan.no_instruction", "delay", 2);
}

/// `Card`, given two root actions as its action props `a` and `b`, with an
/// own state `on`, and the action `press` whose lines are `press`.
fn card(press: &str) -> String {
    format!(
        "\
routes nav
  home \"/\"

event client started()

component App
  state n = 0
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action bump
    n = n + 1
  view
    for e in stack(nav) key=e.id
      Card(a=bump, b=bump)

component Card
  props
    a: action
    b: action
  state on = true
{press}"
    )
}

/// One run of a component's action calls one action prop: the second, on
/// any path through its lines and the lines of the actions it runs in
/// place, is refused at the line that makes it, never a plan that loads
/// and then ends the Experience with `action.check` when it runs.
#[test]
fn action_per_run_props() {
    // The same, with the second in another action run in place: blamed on
    // the line of `press` that runs it.
    refused(&card("  action press\n    a\n    more\n  action more\n    b\n"), "action.per_run", "more\n");
    // After an `if`, on the path through it.
    refused(&card("  action press\n    if on\n      a\n    b\n"), "action.per_run", "b\n");
    // After an `if` with an `else` that calls one on each path.
    refused_nth(&card("  action press\n    if on\n      a\n    else\n      b\n    a\n"), "action.per_run", "a\n", 1);
}

/// One run of an action makes at most 64 requests, and presents at most
/// 32 routes at once: one more on some path is refused at its line.
#[test]
fn action_per_run_limits() {
    let lines = "    note(\"x\")\n".repeat(65);
    let notes = format!(
        "event client started()\n\nsend note(t: string)  needs server\ncomponent App\n  on started\n    many\n  action many\n{lines}"
    );
    refused_nth(&notes, "limit.per_run", "note(\"x\")", 64);
    // Pages pushed in one run, each `let` a page more than the one
    // before: the 33rd passes the 32 presented at once.
    let lets: String = (1..=32)
        .map(|n| if n == 1 { "    let s1 = push(nav, path(\"home\"))\n".to_string() } else { format!("    let s{n} = push(s{}, path(\"home\"))\n", n - 1) })
        .collect();
    let routes = format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    many\n  action many\n{lets}    nav = push(s32, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n"
    );
    refused(&routes, "limit.per_run", "nav = push(s32, path(\"home\"))");
}

/// A root whose action `many` runs `lines`, with a mutation `asked`
/// written `mode` and no `then`, and a send that answers into it.
fn sends_into(mode: &str, lines: &str) -> String {
    format!(
        "event client started()\n\nshape Lamp\n  lamp: number\nsend ask(): Lamp  needs client\n\ncomponent App\n  mutation asked: Lamp{mode}\n  on started\n    many\n  action many\n{lines}"
    )
}

/// `source` checks clean and its plan is written.
fn written(source: &str) {
    let program = check(&[("main.pr", source)], "main").unwrap_or_else(|refusals| panic!("the program checks clean: {refusals:#?}"));
    if let Err(refused) = emit(&program, &HEADER) {
        panic!("expected a plan, and it was refused: {refused:#?}");
    }
}

/// One run of an action leaves at most 32 sends out or waiting in the
/// root's mutations, as the machine holds them: a send into a `parallel`
/// or a `queue` mutation adds one, a send into one that keeps the newest
/// replaces the one out, and `none` assigned lets go of those out. One
/// more on some path is refused at its line, never a plan that loads and
/// then ends the Experience when the action runs.
#[test]
fn sends_held_per_run() {
    let send = "    send asked = ask()\n";
    for mode in [" parallel", " queue"] {
        refused_nth(&sends_into(mode, &send.repeat(33)), "limit.per_run", "send asked = ask()", 32);
        let cleared = format!("{}    asked = none\n{send}", send.repeat(32));
        written(&sends_into(mode, &cleared));
    }
    written(&sends_into("", &send.repeat(33)));
}

/// A root whose action `many` runs `lines`, with a `parallel` mutation
/// `a`, a mutation `b` that keeps the newest, and a send that answers into
/// either.
fn sends_into_two(lines: &str) -> String {
    format!(
        "event client started()\n\nshape Lamp\n  lamp: number\nsend ask(): Lamp  needs client\n\ncomponent App\n  state on = false\n  mutation a: Lamp parallel\n  mutation b: Lamp\n  on started\n    many\n  action many\n{lines}"
    )
}

/// Where two paths meet, each mutation is taken to hold the most it holds
/// on either, and the sends held are the sum of those: a send after the
/// paths meet is refused when one path would hold more than 32 with it,
/// though the path holding the most into another mutation holds none in
/// this one.
#[test]
fn sends_held_where_paths_meet() {
    let branches = |sent: usize| {
        format!(
            "    if on\n{}    else\n      send b = ask()\n    send b = ask()\n",
            "      send a = ask()\n".repeat(sent)
        )
    };
    refused_nth(&sends_into_two(&branches(32)), "limit.per_run", "send b = ask()", 1);
    written(&sends_into_two(&branches(10)));
}

/// `none` assigned to a mutation is a request of its own: one run of an
/// action makes at most 64, and one more is refused at its line.
#[test]
fn clears_per_run() {
    refused_nth(&sends_into("", &"    asked = none\n".repeat(65)), "limit.per_run", "asked = none", 64);
}

/// A root whose test, in `WITH_TEST_TESTS`, is the one step `{step}`.
/// The program reads `who.plan` as an `option<string>`, never reads the fact
/// `late`, and makes no send.
const WITH_TEST: &str = "\
use customer from \"nuxie/person\"
use purchase from \"nux/store\"

routes nav
  home \"/\"

event client started()

resource late: boolean  needs client
shape Customer
  plan: option<string>

component App
  resource who: Customer = customer()
  on started
    open
  action open
    if who.plan == none or who.plan == some(\"free\")
      nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  view
    column
      button id=\"close\" press=close
        text \"Close\"
";

/// `WITH_TEST`'s test file: one test of the one step `{step}`.
const WITH_TEST_TESTS: &str = "test \"one step\"\n  {step}\n";

/// `source` as `main.pr`, beside its test file `tests`.
fn with_test<'a>(source: &'a str, tests: &'a str) -> [(&'a str, &'a str); 2] {
    [("main.pr", source), ("main.test.pr", tests)]
}

/// The test of `WITH_TEST` with `step` is refused by the emitter with `id`
/// only, at `needle`; its plan alone is written, as it is without the
/// test.
fn test_refused(step: &str, id: &str, needle: &str) {
    let tests = WITH_TEST_TESTS.replace("{step}", step);
    let program = check(&with_test(WITH_TEST, &tests), "main").unwrap_or_else(|refusals| panic!("the program checks clean: {refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "the plan alone is written");
    let refused = emit_with_tests(&program, &HEADER).err().expect("the tests are refused");
    assert!(refused.faults.is_empty(), "{refused:#?}");
    let refusals = refused.refusals;
    let (line, column) = place(&tests, needle, 0);
    assert!(refusals.iter().all(|refusal| refusal.id == id), "expected only {id}, found {refusals:#?}");
    assert!(
        refusals.iter().any(|refusal| refusal.file == "main.test" && refusal.at.start.line == line && refusal.at.start.column == column),
        "expected {id} at {line}:{column}, found {refusals:#?}"
    );
    let kind = refusals::kind_of(id).expect("a kind in the table");
    // A kind raised at many places gives each its own remedy or an edit.
    let at_each = refusals::AT_EACH_PLACE.contains(&kind);
    assert!(refusals.iter().all(|refusal| !refusal.fix.is_empty() && !(at_each && refusal.general() && refusal.write.is_none())), "{refusals:#?}");
}

/// A `given` of what the program never reads has no row of the plan to
/// give, and an answer to a send it never makes no send to answer.
#[test]
fn test_not_answered() {
    test_refused("given late = true", "test.not_answered", "given late");
    test_refused("purchase fails", "test.not_answered", "purchase fails");
}

/// `expect sent` and `expect not sent` of a send in reach that no line
/// of the program makes: the plan has no row for it, and the step is
/// refused where it is written, with its two ways.
#[test]
fn test_sent_never_made() {
    for step in ["expect sent track name=\"x\"", "expect not sent track"] {
        let source = WITH_TEST.replace("use customer from", "use customer, track from");
        let tests = WITH_TEST_TESTS.replace("{step}", step);
        let program = check(&with_test(&source, &tests), "main").unwrap_or_else(|refusals| panic!("the program checks clean: {refusals:#?}"));
        assert!(emit(&program, &HEADER).is_ok(), "the plan alone is written");
        let refused = emit_with_tests(&program, &HEADER).err().expect("the tests are refused");
        assert!(refused.faults.is_empty(), "{refused:#?}");
        let (line, column) = place(&tests, step, 0);
        let [refusal] = refused.refusals.as_slice() else { panic!("{step}: {refused:#?}") };
        assert_eq!((refusal.id, refusal.file.as_str(), refusal.at.start.line, refusal.at.start.column), ("test.sent", "main.test", line, column), "{step}: {refusal:#?}");
        assert_eq!((refusal.written, refusal.ways), (Some(refusals::Written::SentNotMade), 2), "{step}: {refusal:#?}");
    }
}

/// `expect called` and `expect not called` of a send with an answer type
/// in reach that no line of the program makes: the plan has no row for it, and the step is
/// refused where it is written, with its two ways.
#[test]
fn test_called_never_made() {
    for step in ["expect called purchase", "expect not called purchase"] {
        let tests = WITH_TEST_TESTS.replace("{step}", step);
        let program = check(&with_test(WITH_TEST, &tests), "main").unwrap_or_else(|refusals| panic!("the program checks clean: {refusals:#?}"));
        assert!(emit(&program, &HEADER).is_ok(), "the plan alone is written");
        let refused = emit_with_tests(&program, &HEADER).err().expect("the tests are refused");
        assert!(refused.faults.is_empty(), "{refused:#?}");
        let (line, column) = place(&tests, step, 0);
        let [refusal] = refused.refusals.as_slice() else { panic!("{step}: {refused:#?}") };
        assert_eq!((refusal.id, refusal.file.as_str(), refusal.at.start.line, refusal.at.start.column), ("test.called", "main.test", line, column), "{step}: {refusal:#?}");
        assert_eq!((refusal.written, refusal.ways), (Some(refusals::Written::CalledNotMade), 2), "{step}: {refusal:#?}");
    }
}

/// Every value a count read in the root is handed is written into the
/// plan's fact as a constant: a value the plan cannot hold as one is refused where it is
/// written (`fact.history_args`), here an event's name chosen by an `if`,
/// and below one worked out by a function with a body.
#[test]
fn a_lifted_calls_value_the_plan_cannot_hold_is_refused() {
    let source = "\
use count from \"nuxie/person\"

event client started()

component App
  resource shown = count(true ? \"a\" : \"b\")
  derive many = shown > 1
  on started
    leave
  action leave
    exit
";
    refused(source, "fact.history_args", "true ?");
}

#[test]
fn a_lifted_calls_value_a_function_works_out_is_refused() {
    let source = "\
use count from \"nuxie/person\"

event client started()

fn label(): string = \"a\"

component App
  resource shown = count(label())
  derive many = shown > 1
  on started
    leave
  action leave
    exit
";
    // `label()` is written first where it is declared.
    refused_nth(source, "fact.history_args", "label()", 1);
}

/// A component handed `value` of the type `ty` by its route, beside a
/// root `derive` that compares `away` with a fixed length.
fn handed(value: &str, ty: &str) -> String {
    format!(
        "use away from \"nuxie/person\"\nuse app from \"nux/app\"\n\nroutes nav\n  welcome \"/\"\n\nevent client started()\n\ncomponent App\n  derive long_away = away >= 3d\n\n  on started\n    show\n\n  action show\n    nav = push(nav, path(\"welcome\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Welcome(value={value})  presentation=\"sheet\" swipe=none\n\ncomponent Welcome\n  props\n    value: {ty}\n"
    )
}

/// What a route gives a component is worked out as it is shown and again
/// only at a step that changes what it reads, and the machine wakes for no
/// answer of a route's, so a reading of the clock there would stop
/// counting: `since`, a derive that is a length of time from it, and a
/// comparison of either are refused where they are handed. A root derive
/// that compares one is read again when its answer changes, and is handed
/// on.
#[test]
fn a_route_hands_no_reading_of_the_clock() {
    for (value, ty) in [
        ("away", "duration"),
        ("away >= 3d", "boolean"),
        ("match since(app.open) { case some(d) => d, case none => 0s }", "duration"),
        ("(match since(app.open) { case some(d) => d, case none => 0s }) > 1h", "boolean"),
    ] {
        let source = handed(value, ty);
        let refusals = refused_in(&[("main.pr", &source)], "since.shown", "main", &format!("{value})"), 0);
        assert_eq!(refusals.len(), 1, "{value}: {refusals:#?}");
    }
    let program = check(&[("main.pr", &handed("long_away", "boolean"))], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok());
}

/// A view in `Home` beside its `styles`, its own `declared` lines, and
/// `view`, presented by a root.
fn viewed(styles: &str, declared: &str, view: &str) -> String {
    format!(
        "{styles}routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: action\n{declared}  view\n{view}"
    )
}

/// A text's look on an element that shows no text has nothing to draw:
/// refused where it is written, on the element or in its style, whether
/// it is written out or read as the view runs. On a `text` it is drawn.
/// `color` is not one: it goes on any tag, and the texts beneath take it.
#[test]
fn a_text_s_look_goes_on_a_text() {
    let view = "    column font-size=14\n      button press=close\n        text \"Close\"\n";
    refused(&viewed("", "", view), "style.text_only", "font-size=14");
    let view = "    column font-size=size\n      button press=close\n        text \"Close\"\n";
    refused(&viewed("", "  state size = 14\n", view), "style.text_only", "font-size=size");
    let view = "    column class=Card\n      button press=close\n        text \"Close\"\n";
    // From a style, it is refused at the element that takes it.
    refused(&viewed("style Card\n  padding=16 text-align=\"center\"\n\n", "", view), "style.text_only", "column class=Card");
    let view = "    column\n      button press=close\n        text \"Close\" color=#eef3f1 font-size=14\n";
    let program = check(&[("main.pr", &viewed("", "", view))], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok());
    let declared = "  state ink = \"#eef3f1\"\n";
    for view in ["    column color=#eef3f1\n      button press=close\n        text \"Close\"\n", "    column color=ink\n      box\n"] {
        let program = check(&[("main.pr", &viewed("", declared, view))], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
        assert!(emit(&program, &HEADER).is_ok(), "{view}");
    }
}

/// Two properties of one element that set the same record (`flex` and
/// `flex-grow`), one of them worked out as the view runs, would be two
/// writers of one value: refused at the later, on an element and where a
/// use is placed. Both written out, the later wins, as in CSS.
#[test]
fn two_writers_of_one_value_are_refused() {
    let declared = "  state p = 4\n  state on = true\n";
    let view = "    column\n      box flex=p flex-grow=4\n        button press=close\n          text \"Close\"\n";
    refused(&viewed("", declared, view), "style.two_writers", "flex-grow=4");
    let view = "    column\n      box flex-shrink=2 flex=p\n        button press=close\n          text \"Close\"\n";
    refused(&viewed("", declared, view), "style.two_writers", "flex=p");
    let view = "    column\n      box flex=1 flex-grow=2\n        button press=close\n          text \"Close\"\n";
    let program = check(&[("main.pr", &viewed("", declared, view))], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "both written out");
    let tile = "\ncomponent Tile\n  view\n    column\n";
    let used = |line: &str| format!("{}{tile}", viewed("", declared, &format!("    row\n      button press=close\n        text \"Close\"\n      {line}\n")));
    refused(&used("Tile flex=p flex-grow=1"), "style.two_writers", "flex-grow=1");
    let program = check(&[("main.pr", &used("Tile flex=1 flex-grow=2"))], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "a use's, both written out");
}

/// A `padding` or `margin` and one of its sides are never two writers:
/// each is placed as its four sides, the one written later winning, so
/// each side has one writer however the two are written, worked out as
/// the view runs or written out, on an element, under a style chosen as
/// the view runs, and where a use is placed. Each side holds the value
/// written last.
///
/// Oracle: CSS Cascade 4: a shorthand sets each of its longhands, and over
/// one longhand the later declaration wins; an element's own declaration
/// wins over its class's.
#[test]
fn a_side_written_with_its_padding_or_margin_is_one_writer() {
    use primer_compile::checked::{ExprKind, Shown, ViewNode};
    let declared = "  state p = 4\n  state on = true\n";
    let styles = "style A\n  padding=4\nstyle B\n  padding=8\n\n";
    let tile = "\ncomponent Tile\n  view\n    column\n";
    // Each program, and what each side of the `column`'s padding or margin,
    // or of the use's margin, holds: a number, `p` as the view runs (the
    // one value read so), or the choice.
    let cases: [(&str, &str, &str, &str, [&str; 4]); 6] = [
        ("", "    column padding=p padding-top=4\n", "padding", "", ["4", "p", "p", "p"]),
        ("", "    column padding-top=4 padding=p\n", "padding", "", ["p", "p", "p", "p"]),
        ("", "    column padding=4 margin=p margin-left=2\n", "margin", "", ["p", "p", "p", "2"]),
        (styles, "    column class=(on ? A : B) padding-left=2\n", "padding", "", ["chosen", "chosen", "chosen", "2"]),
        ("", "    column padding=\"4 8\" padding-top=2 margin=1 margin-top=3\n", "margin", "", ["3", "1", "1", "1"]),
        ("", "    column\n      Tile margin=p margin-top=0\n", "margin", "Tile", ["0", "p", "p", "p"]),
    ];
    for (styles, view, property, used, sides) in cases {
        let view = format!("{view}      button press=close\n        text \"Close\"\n");
        let source = if used.is_empty() { viewed(styles, declared, &view) } else { format!("{}{tile}", viewed(styles, declared, &view)) };
        let program = check(&[("main.pr", &source)], "main").unwrap_or_else(|refusals| panic!("{view}: {refusals:#?}"));
        assert!(emit(&program, &HEADER).is_ok(), "{view}: one writer of each side");
        let home = program.components.iter().find(|component| component.name.text == "Home").expect("Home");
        let Some(ViewNode::Element(column)) = home.view.first() else { panic!("a column") };
        let attributes = match column.children.first() {
            Some(ViewNode::Use(placed)) if !used.is_empty() => &placed.attributes,
            _ => &column.attributes,
        };
        let held: Vec<String> = ["top", "right", "bottom", "left"]
            .iter()
            .map(|side| {
                let name = format!("{property}-{side}");
                let found: Vec<_> = attributes.iter().filter(|attribute| attribute.name.text == name).collect();
                let [one] = found[..] else { panic!("{view}: `{name}` once: {found:#?}") };
                match &one.value {
                    Shown::Fixed(expr) => match &expr.kind {
                        ExprKind::Number(number) => format!("{number}"),
                        other => format!("{other:?}"),
                    },
                    Shown::Bound(_) => "p".to_string(),
                    Shown::Chosen { .. } => "chosen".to_string(),
                    other => format!("{other:?}"),
                }
            })
            .collect();
        assert_eq!(held, sides, "{view}");
        assert!(attributes.iter().all(|attribute| attribute.name.text != property), "{view}: `{property}` is placed as its sides");
    }
}

/// A resource asking `check_username` with `waited`, of the type `ty`, as
/// `waited`, while `when` holds.
fn asked_with_time(ty: &str, waited: &str, when: &str) -> String {
    format!(
        "use app from \"nux/app\"\nroutes nav\n  home \"/\"\n\nevent client started()\n\nshape Availability\n  taken: boolean\n\nshape Box\n  elapsed: duration\n\nsource check_username(name: string, waited: {ty}): Availability  needs server\n\ncomponent Signup\n  state name = \"ada\"\n  resource check = check_username(name=name, waited={waited})  when {when}\n  on started\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    column\n      text \"Pick a name\"\n"
    )
}

/// A resource's `when` and what it asks with are read again as time
/// passes, as a derive's value and an exit's condition are, so a length of
/// time from `since` in them is under the same rule: compared with a fixed
/// length of time where it is read, never put in a record or handed to the
/// source as it is now (`since.stale`), which would keep the length of one
/// moment and never ask when it turns. Compared, it is accepted, and the
/// machine wakes at the moment the comparison turns.
#[test]
fn a_resource_reads_the_clock_as_a_derive_does() {
    let away = "match since(app.open) { case some(d) => d, case none => 0s }";
    let boxed = format!("Box(elapsed={away}).elapsed >= 1s");
    let refusals = refused_in(&[("main.pr", &asked_with_time("boolean", "true", &boxed))], "since.stale", "main", &boxed, 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    let refusals = refused_in(&[("main.pr", &asked_with_time("duration", away, "name != \"\""))], "since.stale", "main", away, 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    let compared = asked_with_time("boolean", &format!("({away}) >= 1s"), &format!("({away}) < 1d"));
    let program = check(&[("main.pr", &compared)], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok());
}

/// `Welcome`, presented by a route that hands it a moment, using
/// `Badge` and handing its prop `value` of the type `ty` the value
/// `value`, and its action prop `pick` its own `picked` with `handed`
/// ahead.
fn used(value: &str, ty: &str, handed: &str) -> String {
    format!(
        "routes nav\n  welcome \"/\"\n\nevent client opened()\n\ncomponent App\n  state at: option<moment> = none\n  on opened\n    show\n\n  action show\n    nav = push(nav, path(\"welcome\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Welcome(started=at)  presentation=\"sheet\" swipe=none\n\ncomponent Welcome\n  props\n    started: option<moment>\n  state waited: duration = 0s\n  action picked(gone: duration)\n    waited = gone\n  view\n    column\n      Badge(value={value}, pick=picked({handed}))\n\ncomponent Badge\n  props\n    value: {ty}\n    pick: action\n  view\n    button press=pick\n      text \"Pick\"\n"
    )
}

/// A value handed to a use is written in the view of the component that
/// holds it, whose own code reads only its props and its own state, and
/// never the clock: `since` there is refused `component.reads_root` where
/// it is written, as in the rest of a component's code, whether it is a
/// prop's value or a value handed ahead of an action. The root, whose code
/// may read the clock, has no view, so no use is handed a reading of it;
/// the `since.shown` check a handed value goes through is the route's, and
/// guards the same path. A value with no reading of the clock is written.
#[test]
fn a_use_hands_no_reading_of_the_clock_to_a_prop() {
    for (value, ty, handed) in [
        ("match started { case some(started) => since(started), case none => 0s }", "duration", "1s"),
        ("(match started { case some(started) => since(started), case none => 0s }) > 1h", "boolean", "1s"),
        ("true", "boolean", "match started { case some(started) => since(started), case none => 0s }"),
    ] {
        let source = used(value, ty, handed);
        let refusals = refused_in(&[("main.pr", &source)], "component.reads_root", "main", "since(started)", 0);
        assert_eq!(refusals.len(), 1, "{value}, {handed}: {refusals:#?}");
    }
    let source = used("true", "boolean", "1s");
    let program = check(&[("main.pr", &source)], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "a use handed no reading of the clock");
}

/// A `for` over a list fixed when the plan is made, here a derive that
/// is a list written out, shows at most `MAX_ROWS` rows: one item more is
/// refused `limit.rows` at the `for`'s list, and exactly that many is
/// written. The checker refuses a list written out on the `for` line
/// itself (`tests/check_refusals.rs`); this is the emitter's half.
#[test]
fn a_for_over_a_list_fixed_past_its_rows_is_refused() {
    let source = |count: usize| {
        let items = (0..count).map(|n| n.to_string()).collect::<Vec<_>>().join(", ");
        format!(
            "\
routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  derive all = [{items}]
  view
    column
      for n in all key=n
        Badge(label=`${{n}}`)

component Badge
  props
    label: string
  view
    text label
"
        )
    };
    let past = source(primer_compile::limits::MAX_ROWS + 1);
    refused(&past, "limit.rows", "all key");
    let at = source(primer_compile::limits::MAX_ROWS);
    let program = check(&[("main.pr", &at)], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "a list of exactly the bound is written");
}

/// A row of a `for` is placed directly into its parent container, so its
/// root can take a share of its parent's space (`flex`, `flex-grow`,
/// `flex-shrink`, `flex-basis`, `align-self`, directly or via `class=`).
#[test]
fn a_row_s_root_can_take_a_share_of_the_list_s_space() {
    let source = |root: &str, plain: bool| {
        let plain = if plain { "      Card(name=\"Lone\")\n" } else { "" };
        format!(
            "\
routes nav
  home \"/\"

event client started()

style Grows
  flex-grow=2 align-self=\"flex-end\"

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column gap=12
{plain}      for name in [\"A\", \"B\", \"C\"] key=name
        Card(name=name)

component Card
  props
    name: string
  view
    {root}
      text name
"
        )
    };
    for root in [
        "column flex=1",
        "column flex-grow=1",
        "column flex-shrink=0",
        "column flex-basis=40",
        "column align-self=\"center\"",
        "column flex-grow=1 flex-shrink=0",
        "column class=Grows",
        "column height=44 margin-top=8",
    ] {
        for plain in [false, true] {
            let text = source(root, plain);
            let program = check(&[("main.pr", &text)], "main").unwrap_or_else(|refusals| panic!("{root}: {refusals:#?}"));
            assert!(emit(&program, &HEADER).is_ok(), "{root} (plain={plain}): written");
        }
    }
}

/// A program whose page, `Home`, has `view` beneath its `view` line, with
/// `styles` before it.
fn scrolled(styles: &str, view: &str) -> String {
    format!(
        "\
{styles}routes nav
  home \"/\"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
{view}"
    )
}

/// A `scroll` with no height of its own is refused `scroll.unbounded`
/// once, at its tag, written on it or with a style that gives none. Each
/// way to a height, written or from a style, is on both sides:
/// - a `row` with a height around it, or a `column` or `box` whose
///   `flex-direction` makes it one, that stretches it, not one that
///   places it with `align-items` or `align-self`; a `row` whose
///   `flex-direction` makes it a column stacks it;
/// - a `height` or a `max-height`, in percent only of a height that
///   reaches the element around it, or at the root;
/// - a `flex` or `flex-grow` above zero in a column with a height that
///   reaches it, growing from a basis that is not what it holds (`flex=N`
///   grows from 0%), or shrinking; not `flex-grow` with `flex-shrink=0`,
///   which grows from what it holds and stays as tall as that;
/// - in a column, a `flex-basis` that is a length, zero points included,
///   in percent only of a height that reaches the column, but not
///   `flex=0`, `flex-grow=0` or `flex-basis=0%`; in a `row` the basis is a
///   width, and in a block it means nothing;
/// - both `top` and `bottom` as a child that floats in a `stack`;
/// - an `aspect-ratio` other than 0;
/// - a column around it with a height that reaches it, which it shrinks
///   to fit as a scroller's automatic minimum height is zero, with or
///   without a `min-height` of its own; not with `flex-shrink=0`, or as a
///   child that floats in a `stack`;
/// - a height reaches it only through elements that each have one: a
///   column in between with a `height`, or one that grows or shrinks with
///   a `min-height` (`flex=1 min-height=0`), or a `row` with a height that
///   stretches it;
/// - a `max-height` on an element in between is a limit, not a height:
///   what shrinks in a column with one keeps to it, with or without a
///   `height=100%` or a column in between, and a `row` with one stretches
///   the `scroll` to it; growing with `flex-shrink=0` does not, and a
///   percent in it with `flex-shrink=0` is a share of no known height.
///
/// A `flex` at a component's root gives it no height, nor does `flex` or
/// `flex-basis` in a block such as a `scroll`. The message names why no
/// height reaches the `scroll`: `flex` in a `column` with no height to share, a `column` in
/// between that grows to fit what it holds, a percent `height`,
/// `max-height` or `flex-basis` of a height the element around it does
/// not have, or a `row` with no height; anything else says nothing gives
/// it one.
///
/// Oracle: Chrome's layout of the same pages, built as the compiler writes
/// the scene: a `scroll` a block with `overflow-y: auto`; the artboard a
/// 390 by 844 block; in a use, the artboard a flex column whose root fills
/// it, the host holding the root's `flex` and `flex-basis` (Chrome 158 and
/// Chrome for Testing 156, the same numbers; 152 is the reference and was
/// not on the machine measured). And the engine's, from
/// `nux-scene-driver`'s `tests/scroll.rs`, which agrees with Chrome on
/// every shape measured in both. Each refused shape the engine was
/// measured on says what it measured: it never scrolls.
#[test]
fn a_scroll_has_a_height_of_its_own() {
    const NOTHING: &str = "nothing gives this `scroll` a height, so it is as tall as what it holds and never scrolls";
    const NO_SHARE: &str = "the `column` around this `scroll` has no height to share, so `flex` gives the `scroll` none and it never scrolls";
    const GROWS: &str = "the `column` around this `scroll` grows to fit what it holds, so the `scroll` does too and never scrolls";
    const ROW: &str = "the `row` around this `scroll` has no height, so the `scroll` is as tall as what it holds and never scrolls";
    let percent = |written: &str, around: &str| format!("`{written}` is a share of a height the `{around}` around this `scroll` does not have, so the `scroll` never scrolls");
    // Each: the styles, the view, which `scroll` is refused, and what the
    // refusal says.
    let unbounded = [
        ("", "    scroll\n      column\n", 0, NOTHING.to_owned()),
        ("", "    scroll padding=24 width=\"100%\"\n      column\n", 0, NOTHING.to_owned()),
        ("style Page\n  width=\"100%\" padding=24\n\n", "    scroll class=Page\n      column\n", 0, NOTHING.to_owned()),
        ("", "    row flex-direction=\"column\"\n      scroll\n        column\n", 0, NOTHING.to_owned()),
        ("", "    column\n      scroll flex=0\n        column\n", 0, NOTHING.to_owned()),
        ("", "    column\n      scroll flex-grow=0\n        column\n", 0, NOTHING.to_owned()),
        ("", "    column\n      scroll flex-basis=\"0%\"\n        column\n", 0, NOTHING.to_owned()),
        ("", "    stack\n      box height=200\n      scroll top=0\n        column\n", 0, NOTHING.to_owned()),
        ("", "    column\n      scroll aspect-ratio=0\n        column\n", 0, NOTHING.to_owned()),
        ("", "    column height=320\n      scroll flex-shrink=0\n        column\n", 0, NOTHING.to_owned()),
        ("style Kept\n  flex-shrink=0\n\n", "    column height=320\n      scroll class=Kept\n        column\n", 0, NOTHING.to_owned()),
        ("", "    stack height=320\n      box height=200\n      scroll\n        column\n", 0, NOTHING.to_owned()),
        // Measured over 1200 points: 1200 tall, centered at -440, no range
        // (Chrome: 1200, at -440).
        ("", "    row height=320 align-items=\"center\"\n      scroll\n        column\n", 0, NOTHING.to_owned()),
        ("", "    row height=320\n      scroll align-self=\"center\"\n        column\n", 0, NOTHING.to_owned()),
        // `flex` in a block. Measured: the inner one 1200 tall over 1200, no
        // range (Chrome: 1200); the outer one 844, a range of 356.
        ("", "    scroll height=\"100%\"\n      scroll flex=1\n        column\n", 1, NOTHING.to_owned()),
        // `flex-basis` in a block.
        ("", "    scroll height=\"100%\"\n      scroll flex-basis=200\n        column\n", 1, NOTHING.to_owned()),
        // Growing from what it holds with no shrinking, in a column with a
        // height: as tall as what it holds. Measured (Codex, the middle
        // `column` form): 1200 over 1200, no range.
        ("", "    column height=320\n      scroll flex-grow=1 flex-shrink=0\n        column\n", 0, NOTHING.to_owned()),
        ("", "    column height=320\n      column flex-grow=1 flex-shrink=0 min-height=0\n        scroll\n          column\n", 0, NOTHING.to_owned()),
        // Growing in a column with only a limit. Measured: 1200 tall over
        // 1200, no range (Chrome: 1200 over 1200, the column 320).
        ("", "    column max-height=320\n      scroll flex=1 flex-shrink=0\n        column\n", 0, NOTHING.to_owned()),
        // A root's `flex`. Measured shown by a route: 1200 tall over 1200,
        // no range; used with `flex=1` or nothing, the same; used with
        // `height=200`, 794 tall, a range of 406 (Chrome: the same in each).
        ("", "    scroll flex=1\n      column\n", 0, NOTHING.to_owned()),
        // A root's `flex-basis`. Measured shown by a route: 1200 tall over
        // 1200, no range; used with `flex=1` or nothing, the same; used
        // with `height=200`, 200 tall, a range of 1000 (Chrome: the same in
        // each, used with `flex=1` not measured there).
        ("", "    scroll flex-basis=200\n      column\n", 0, NOTHING.to_owned()),
        // Measured (test 11 of `scroll.rs` before): 2044 tall over 2044 of
        // content, no range, a drag moves nothing (Chrome: 1200 over 1200).
        ("", "    column\n      box height=100\n      scroll flex=1\n        column\n", 0, NO_SHARE.to_owned()),
        ("", "    column\n      scroll flex=1\n        column\n", 0, NO_SHARE.to_owned()),
        ("", "    column\n      scroll flex-grow=1\n        column\n", 0, NO_SHARE.to_owned()),
        // A root `column flex=1`. Measured shown by a route:
        // 1200 tall over 1200, no range (Chrome: 1200 over 1200).
        ("", "    column flex=1\n      scroll flex=1\n        column\n", 0, NO_SHARE.to_owned()),
        // Measured: 1200 tall over 1200, no range (Chrome: 1200 over 1200).
        ("", "    column height=\"100%\"\n      column flex=1\n        scroll flex=1\n          column\n", 0, GROWS.to_owned()),
        ("", "    column height=320\n      column\n        scroll\n          column\n", 0, GROWS.to_owned()),
        // Measured: 1200 tall over 1200, no range (Chrome: 1200 over 1200).
        ("", "    column\n      scroll height=\"100%\"\n        column\n", 0, percent("height=\"100%\"", "column")),
        // Measured: 1200 tall over 1200, no range (Chrome: 1200 over 1200).
        ("", "    column\n      scroll max-height=\"40%\"\n        column\n", 0, percent("max-height=\"40%\"", "column")),
        ("", "    box\n      scroll height=\"50%\"\n        column\n", 0, percent("height=\"50%\"", "box")),
        // A share of a column with only a limit. Measured: 1200 tall over
        // 1200, no range (Chrome: 1200 over 1200, the column 320).
        ("", "    column max-height=320\n      scroll height=\"100%\" flex-shrink=0\n        column\n", 0, percent("height=\"100%\"", "column")),
        // Measured: 1200 tall over 1200, no range (Chrome: 1200 over 1200).
        ("", "    column\n      scroll flex-basis=\"50%\"\n        column\n", 0, percent("flex-basis=\"50%\"", "column")),
        // Measured: 1200 tall over 1200, no range (Chrome: 1200 over 1200).
        ("", "    row\n      scroll\n        column\n", 0, ROW.to_owned()),
        ("", "    column flex-direction=\"row\"\n      scroll\n        column\n", 0, ROW.to_owned()),
        // In a `row`, `flex-basis` is a width. Measured (Codex): a viewport
        // of 1200, no range.
        ("", "    row\n      column flex-basis=200 min-height=0\n        scroll\n          column\n", 0, ROW.to_owned()),
    ];
    for (styles, view, nth, message) in unbounded {
        let indent = " ".repeat(view.lines().last().map_or(0, |line| line.len() - line.trim_start().len()) + 2);
        let source = scrolled(styles, &format!("{view}{indent}text \"Terms of use\"\n"));
        let refusals = refused_in(&[("main.pr", &source)], "scroll.unbounded", "main", "scroll", nth);
        assert_eq!(refusals.len(), 1, "{view}: once: {refusals:#?}");
        assert_eq!(refusals[0].message, message, "{view}");
    }
    let bounded = [
        ("", "    scroll height=\"100%\"\n      column\n"),
        ("", "    scroll height=320\n      column\n"),
        ("", "    scroll max-height=320\n      column\n"),
        ("", "    scroll max-height=\"40%\"\n      column\n"),
        ("", "    scroll aspect-ratio=1\n      column\n"),
        ("style Page\n  height=\"100%\" padding=24\n\n", "    scroll class=Page\n      column\n"),
        ("", "    row height=200\n      scroll\n        column\n"),
        ("", "    row height=320 align-items=\"stretch\"\n      scroll align-self=\"auto\"\n        column\n"),
        ("", "    column height=320 flex-direction=\"row\"\n      scroll\n        column\n"),
        ("", "    box height=320 flex-direction=\"row\"\n      scroll\n        column\n"),
        ("style Across\n  height=320 flex-direction=\"row\"\n\n", "    column class=Across\n      scroll\n        column\n"),
        ("", "    column height=\"100%\"\n      scroll flex=1\n        column\n"),
        ("", "    column height=\"100%\"\n      scroll flex-grow=1\n        column\n"),
        ("", "    column\n      scroll flex-basis=200\n        column\n"),
        ("", "    column\n      scroll flex-basis=0\n        column\n"),
        ("", "    column height=320\n      scroll flex-basis=\"50%\"\n        column\n"),
        ("", "    row height=320\n      column flex-basis=200 min-height=0\n        scroll\n          column\n"),
        // Growing from 0% fills the column's height, shrinking or not: the
        // 0% basis is a share of the column's known 320. Measured: 320 tall
        // over 1200, a range of 880 (Chrome: 320 over 1200).
        ("", "    column height=320\n      scroll flex=1 flex-shrink=0\n        column\n"),
        // The same with a `column` in between: accepted on reasoning, not
        // measured.
        ("", "    column height=320\n      column flex=1 flex-shrink=0 min-height=0\n        scroll\n          column\n"),
        ("", "    column height=320\n      column flex-grow=1 min-height=0\n        scroll\n          column\n"),
        ("", "    stack height=\"100%\"\n      box height=200\n      scroll top=0 bottom=0\n        column\n"),
        ("", "    column\n      scroll aspect-ratio=1 width=\"100%\"\n        column\n"),
        ("", "    column\n      scroll aspect-ratio=1\n        column\n"),
        ("", "    column height=320\n      scroll\n        column\n"),
        // A limit what shrinks keeps to, or a `row` stretches to. Measured:
        // each 320 tall over 1200, a range of 880 (Chrome: 320 over 1200).
        ("", "    column max-height=320\n      scroll\n        column\n"),
        ("", "    column max-height=320\n      scroll height=\"100%\"\n        column\n"),
        ("", "    row max-height=320\n      scroll\n        column\n"),
        ("", "    column max-height=320\n      column min-height=0\n        scroll\n          column\n"),
        ("style Frame\n  height=320\n\n", "    column class=Frame\n      scroll\n        column\n"),
        ("", "    column height=320\n      scroll min-height=0 flex-shrink=2\n        column\n"),
        ("", "    row flex-direction=\"column\" height=320\n      scroll\n        column\n"),
        ("", "    column height=320\n      column min-height=0\n        scroll\n          column\n"),
        ("", "    stack height=320\n      scroll\n        column\n"),
        // The shapes `scroll.rs` plays: each 320 or 844 tall over 1200, as
        // in Chrome.
        ("", "    column height=320\n      scroll min-height=100\n        column\n"),
        ("", "    column height=320\n      scroll flex=1 min-height=100\n        column\n"),
        ("", "    row height=320\n      column\n        scroll\n          column\n"),
        ("", "    row height=320\n      column min-height=0\n        scroll\n          column\n"),
        ("", "    row height=320\n      column\n        scroll flex=1\n          column\n"),
        ("", "    row height=320\n      column height=\"100%\"\n        scroll\n          column\n"),
        ("", "    row height=320\n      scroll\n        column\n"),
        ("", "    column height=\"100%\"\n      column flex=1 min-height=0\n        scroll flex=1\n          column\n"),
        ("", "    scroll height=\"100%\"\n      scroll height=\"50%\"\n        column\n"),
    ];
    for (styles, view) in bounded {
        let indent = " ".repeat(view.lines().last().map_or(0, |line| line.len() - line.trim_start().len()) + 2);
        let source = scrolled(styles, &format!("{view}{indent}text \"Terms of use\"\n"));
        let program = check(&[("main.pr", &source)], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
        assert!(emit(&program, &HEADER).is_ok(), "{view}: written");
    }
}

/// What a style's `:disabled` part gives an element, for whether a height
/// reaches a `scroll` through it, is what the element shows as it is
/// drawn: where its `disabled=` is written out as `true`, the part's value
/// always; where it is `false` or not given, the starting value always;
/// and where it is worked out as the view runs, either, so the value is
/// worked out as the view runs and counts as giving a height, as any such
/// value does. A `button` root whose `height=320` comes only from the
/// part gives a `scroll flex=1` in it a height when `disabled=true`, none
/// when `disabled=false` or with no `disabled=`, and is written when
/// `disabled=` reads a state. A `button min-height=0` in a
/// `column height=320` whose `flex-shrink=0` comes only from the part,
/// with `disabled=` reading a state, is written, as it shrinks while it is
/// not disabled; the same `flex-shrink=0` in the style's look is refused.
#[test]
fn a_disabled_part_is_read_as_the_element_shows_it() {
    const NO_SHARE: &str = "the `column` around this `scroll` has no height to share, so `flex` gives the `scroll` none and it never scrolls";
    let source = |look: &str, view: &str| {
        format!(
            "\
routes nav
  home \"/\"

event client started()

style Kept
  padding=8
{look}
component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state busy = false
  action stop
    busy = true
  view
{view}"
        )
    };
    let written = |source: &str, case: &str| {
        let program = check(&[("main.pr", source)], "main").unwrap_or_else(|refusals| panic!("{case}: {refusals:#?}"));
        assert!(emit(&program, &HEADER).is_ok(), "{case}: written");
    };
    // A height from the part.
    let tall = "  :disabled\n    height=320\n";
    let root = |disabled: &str| format!("    button class=Kept{disabled} press=stop\n      scroll flex=1\n        column\n          text \"Terms of use\"\n");
    written(&source(tall, &root(" disabled=true")), "`disabled=true`");
    written(&source(tall, &root(" disabled=busy")), "`disabled=` worked out");
    for (disabled, case) in [(" disabled=false", "`disabled=false`"), ("", "no `disabled=`")] {
        let refusals = refused_in(&[("main.pr", &source(tall, &root(disabled)))], "scroll.unbounded", "main", "scroll", 0);
        assert!(refusals.len() == 1 && refusals[0].message == NO_SHARE, "{case}: {refusals:#?}");
    }
    // A `flex-shrink=0` from the part, `disabled=` worked out.
    let kept = "    column height=320\n      button class=Kept disabled=busy min-height=0 press=stop\n        scroll\n          column\n            text \"Terms of use\"\n";
    written(&source("  :disabled\n    flex-shrink=0\n", kept), "the part's `flex-shrink=0`");
    let refusals = refused_in(&[("main.pr", &source("  flex-shrink=0\n", kept))], "scroll.unbounded", "main", "scroll", 0);
    assert_eq!(refusals.len(), 1, "the look's `flex-shrink=0`: {refusals:#?}");
}

/// What lays out a flex box, `gap`, `flex-direction`, `justify-content`
/// or `align-items`, on a `scroll` spaces nothing, as a `scroll` is a
/// block: refused `scroll.look` once, at the first such attribute written
/// on it, or at the `class=` whose style gives it. On a `column` inside,
/// each is written. (`flex-wrap` and `align-content` are refused before,
/// as properties a view's look is not written with: `style.property`.)
#[test]
fn a_scroll_lays_out_no_flex_box() {
    let body = "      text \"Terms of use\"\n      text \"Privacy\"\n";
    for written in ["gap=12", "flex-direction=\"row\"", "justify-content=\"center\"", "align-items=\"center\""] {
        let source = scrolled("", &format!("    scroll height=\"100%\" {written}\n{body}"));
        let refusals = refused_in(&[("main.pr", &source)], "scroll.look", "main", written, 0);
        let name = written.split('=').next().unwrap();
        assert!(refusals.len() == 1 && refusals[0].message.contains(&format!("`{name}`")), "{refusals:#?}");
    }
    let source = scrolled("", &format!("    scroll height=\"100%\" gap=12 align-items=\"center\"\n{body}"));
    let refusals = refused_in(&[("main.pr", &source)], "scroll.look", "main", "gap=12", 0);
    assert_eq!(refusals.len(), 1, "once, at the first: {refusals:#?}");
    let source = scrolled("style Page\n  gap=12 justify-content=\"center\"\n\n", &format!("    scroll height=\"100%\" class=Page\n{body}"));
    let refusals = refused_in(&[("main.pr", &source)], "scroll.look", "main", "class=Page", 0);
    assert_eq!(refusals.len(), 1, "once, at the `class=`: {refusals:#?}");
    let inside = "    scroll height=\"100%\"\n      column gap=12 justify-content=\"center\" align-items=\"center\"\n        text \"Terms of use\"\n";
    let program = check(&[("main.pr", &scrolled("", inside))], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "a `column` inside is written");
}

/// A page, `Home`, with a field: `styles` before it, and `field` written
/// after the `input`'s own attributes, in a `row` that takes `row`.
fn fielded(styles: &str, row: &str, field: &str) -> String {
    let view = format!("    row {row}\n      input id=\"name\" value=name change=keep label=\"Name\" height=44 {field}\n");
    scrolled(styles, &view).replace("component Home\n  view\n", "component Home\n  state name = \"\"\n  action keep(text: string)\n    name = text\n  view\n")
}

/// What lays out a flex box, `gap`, `flex-direction`, `justify-content`
/// or `align-items`, on an `input` places nothing, as an `input` centers
/// its own line in its content box: refused `input.look` once, at the
/// first such attribute written on it, or at the `class=` whose style
/// gives it, and not on a `row` given the same style. What places the
/// `input` in its `row`, `align-self` and `flex`, is written.
#[test]
fn an_input_places_its_own_line() {
    for written in ["gap=12", "flex-direction=\"row\"", "justify-content=\"center\"", "align-items=\"center\""] {
        let source = fielded("", "", written);
        let refusals = refused_in(&[("main.pr", &source)], "input.look", "main", written, 0);
        let name = written.split('=').next().unwrap();
        assert!(refusals.len() == 1 && refusals[0].message.contains(&format!("`{name}`")), "{refusals:#?}");
    }
    let source = fielded("", "", "justify-content=\"center\" align-items=\"center\"");
    let refusals = refused_in(&[("main.pr", &source)], "input.look", "main", "justify-content=\"center\"", 0);
    assert_eq!(refusals.len(), 1, "once, at the first: {refusals:#?}");
    let source = fielded("style Centered\n  align-items=\"center\"\n\n", "class=Centered", "class=Centered");
    let refusals = refused_in(&[("main.pr", &source)], "input.look", "main", "class=Centered", 1);
    assert_eq!(refusals.len(), 1, "once, at the `input`'s `class=`: {refusals:#?}");
    let program = check(&[("main.pr", &fielded("", "align-items=\"center\"", "align-self=\"flex-start\" flex=1"))], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "what places the `input` is written");
}

/// A `scroll` and an `input` own their `overflow`: writing `overflow=` on
/// either (directly or through `class=`) is refused with `overflow.own`,
/// while putting `overflow="hidden"` on a surrounding `box` compiles.
#[test]
fn scroll_and_input_refuse_overflow() {
    let on_scroll = scrolled("", "    scroll height=\"100%\" overflow=\"hidden\"\n      text \"Terms of use\"\n");
    let refusals = refused_in(&[("main.pr", &on_scroll)], "overflow.own", "main", "overflow=\"hidden\"", 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");

    let styled_scroll = scrolled("style Clipped\n  overflow=\"hidden\"\n\n", "    scroll height=\"100%\" class=Clipped\n      text \"Terms of use\"\n");
    let refusals = refused_in(&[("main.pr", &styled_scroll)], "overflow.own", "main", "class=Clipped", 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");

    let on_input = fielded("", "", "overflow=\"hidden\"");
    let refusals = refused_in(&[("main.pr", &on_input)], "overflow.own", "main", "overflow=\"hidden\"", 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");

    let styled_input = fielded("style Clipped\n  overflow=\"hidden\"\n\n", "", "class=Clipped");
    let refusals = refused_in(&[("main.pr", &styled_input)], "overflow.own", "main", "class=Clipped", 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");

    let wrapped = scrolled("", "    box height=\"100%\" overflow=\"hidden\" border-radius=12\n      scroll height=\"100%\"\n        text \"Terms of use\"\n");
    let program = check(&[("main.pr", &wrapped)], "main").unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    assert!(emit(&program, &HEADER).is_ok(), "clipping a surrounding box compiles");
}

/// `text-transform` applies only to `text`: on a non-text container it is
/// refused `style.text_only`, and on an `input` (directly or via `class=`)
/// it is refused `input.look` because a field shows what the person typed.
#[test]
fn text_transform_is_refused_on_containers_and_inputs() {
    let on_column = viewed("", "", "    column text-transform=\"uppercase\"\n      text \"Hi\"\n");
    refused(&on_column, "style.text_only", "text-transform=\"uppercase\"");
    let styled_column = viewed("style Caps\n  text-transform=\"uppercase\"\n\n", "", "    column class=Caps\n      text \"Hi\"\n");
    refused(&styled_column, "style.text_only", "column class=Caps");

    let on_input = fielded("", "", "text-transform=\"uppercase\"");
    let refusals = refused_in(&[("main.pr", &on_input)], "input.look", "main", "text-transform=\"uppercase\"", 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(refusals[0].message.contains("`text-transform`"), "{refusals:#?}");

    let styled_input = fielded("style Caps\n  text-transform=\"uppercase\"\n\n", "", "class=Caps");
    let refusals = refused_in(&[("main.pr", &styled_input)], "input.look", "main", "class=Caps", 0);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert!(refusals[0].message.contains("`text-transform`"), "{refusals:#?}");
}

#[test]
fn limit_plan_reports_field_bound_observed_count_and_attribution() {
    // 1. 65 tasks exceed `MAX_TASKS` (64): reports observed count, concrete bound,
    //    field/table, and attributed task source location.
    let tasks: String = (0..65)
        .map(|i| format!("  task t{i}  when ready\n    change(done)\n"))
        .collect();
    let too_many_tasks = format!(
        "event client started()\n\ncomponent App\n  state ready = false\n  on started\n    arm\n  action arm\n    ready = true\n  action done\n    exit\n{tasks}"
    );
    let refusals = emit_refusals(&[("main.pr", &too_many_tasks)]);
    let plan_refusal = refusals.iter().find(|r| r.id == "limit.plan").expect("limit.plan");
    assert!(
        plan_refusal.message.contains("65") && plan_refusal.message.contains("64"),
        "expected observed count 65 and bound 64: {}",
        plan_refusal.message
    );
    assert!(
        plan_refusal.message.contains("Tasks"),
        "expected table name in limit.plan: {}",
        plan_refusal.message
    );

    // 2. 65 props on a component exceed `MAX_PROPS` (64): reports `props` field,
    //    observed 65, limit 64, and component attribution (`Page`).
    let prop_decls: String = (0..65).map(|i| format!("    p{i}: number\n")).collect();
    let prop_args: String = (0..65).map(|i| format!("p{i}=1")).collect::<Vec<_>>().join(", ");
    let too_many_props = format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Page({prop_args})\n\ncomponent Page\n  props\n{prop_decls}  view\n    text \"hi\"\n"
    );
    let prop_refusals = emit_refusals(&[("main.pr", &too_many_props)]);
    let prop_plan = prop_refusals.iter().find(|r| r.id == "limit.plan").expect("limit.plan");
    assert!(
        prop_plan.message.contains("65")
            && prop_plan.message.contains("64")
            && prop_plan.message.contains("`props`")
            && prop_plan.message.contains("component `Page`"),
        "expected field `props`, observed 65, limit 64, and component `Page`: {}",
        prop_plan.message
    );
}

#[test]
fn limit_per_run_reports_observed_count_alongside_bound() {
    // 65 `send` calls in one action exceed `MAX_REQUESTS` (64): reports both 65 and 64.
    let calls: String = (0..65).map(|_| "    ping()\n").collect();
    let source = format!(
        "send ping()  needs client\n\nevent client started()\n\ncomponent App\n  on started\n    burst\n  action burst\n{calls}"
    );
    let refusals = emit_refusals(&[("main.pr", &source)]);
    let per_run = refusals.iter().find(|r| r.id == "limit.per_run").expect("limit.per_run");
    assert!(
        per_run.message.contains("65") && per_run.message.contains("64"),
        "expected observed count 65 alongside bound 64: {}",
        per_run.message
    );
}
