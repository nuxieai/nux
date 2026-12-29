//! Text that cannot be read is refused with one of the reader's kinds at
//! the place it goes wrong, with a message that says what was expected, and
//! reading goes on past it.

mod common;

use common::{component, members, read_placed, span};
use primer_compile::refusals::{self, LIMIT_DEPTH};
use primer_compile::syntax::{Chooser, File, Member, Node, Span};

/// Where each refusal of `source` is, and its message.
fn refused(source: &str) -> Vec<(Span, String)> {
    let parsed = read_placed(source);
    for refusal in &parsed.refusals {
        assert!(refusals::reader_gives(refusal.id), "{refusal:?}");
    }
    parsed.refusals.into_iter().map(|refusal| (refusal.at, refusal.message)).collect()
}

/// The one refusal of `source`: the text it covers, from line and column
/// to line and column, and that its message says `expected`.
fn one(source: &str, (line, column, end_line, end_column): (u32, u32, u32, u32), expected: &str) {
    let all = refused(source);
    let [(at, message)] = all.as_slice() else { panic!("one refusal expected in:\n{source}\ngot {all:?}") };
    assert_eq!(*at, span(line, column, end_line, end_column), "{message}");
    assert!(message.contains(expected), "`{message}` does not say `{expected}`");
}

#[test]
fn an_unknown_declaration_at_the_top_of_a_file() {
    one("component A\nwidget Card\n", (2, 1, 2, 12), "expected a declaration");
}

#[test]
fn a_component_member_at_the_top_says_where_it_belongs() {
    one("state x = 1\n", (1, 1, 1, 12), "`state` belongs inside a component");
}

#[test]
fn a_top_level_declaration_inside_a_component_says_where_it_belongs() {
    one("component A\n  shape B\n", (2, 3, 2, 10), "`shape` belongs at the top of a file");
}

#[test]
fn a_use_without_from() {
    one("use a, b \"x\"\n", (1, 10, 1, 13), "expected `from`");
}

/// A `resource` line ends with its type, `transient` or `persist`; any
/// other text after the type is refused at its first word, as any line's
/// trailing text is.
#[test]
fn a_resource_line_ends_after_its_type() {
    one("resource seen: boolean from server  needs server\n", (1, 24, 1, 28), "expected the end of the line, found `from`");
    let parsed = read_placed("resource seen: boolean from server  needs server\n");
    assert!(parsed.refusals.iter().map(|refusal| refusal.id).eq(["syntax.after_end"]), "{:?}", parsed.refusals);
}

/// A parameter written `…name` is refused where it is written, with the
/// line rewritten to take one value.
#[test]
fn a_rest_parameter() {
    one("send log(name: string, …fields)  needs server\n", (1, 24, 1, 31), "`send log(name: string, props)  needs server`");
}

#[test]
fn an_unclosed_bracket_is_refused_where_the_value_runs_out() {
    one("component A\n  derive x = f(a,\n  state y = 1\n", (2, 17, 2, 18), "expected a value");
}

#[test]
fn an_unclosed_quote() {
    one("component A\n  derive x = \"free\n", (2, 14, 2, 19), "never closed");
}

#[test]
fn a_bad_indent() {
    one("component A\n   state x = 1\n", (2, 4, 2, 15), "two spaces");
    one("component A\n\t\tstate x = 1\n", (2, 3, 2, 14), "no tabs");
}

#[test]
fn a_time_of_day_out_of_range() {
    one("component A\n  task w  when here\n    after(next 24:00, a)\n", (3, 16, 3, 21), "a time of day");
    one("component A\n  task w  when here\n    after(next 18:00pm, a)\n", (3, 16, 3, 21), "a time of day");
}

#[test]
fn after_next_without_a_time_of_day() {
    one("component A\n  task w  when here\n    after(next 6h, a)\n", (3, 16, 3, 18), "expected a time of day");
}

#[test]
fn a_task_with_two_schedules() {
    one("component A\n  task w  when here\n    after(1d, a)\n    every(2d, a)\n", (4, 5, 4, 17), "a task has one schedule");
}

#[test]
fn a_task_with_no_schedule() {
    one("component A\n  task w  when here\n", (2, 8, 2, 9), "expected a schedule");
}

#[test]
fn a_task_with_no_when() {
    one("component A\n  task w\n    after(1d, a)\n", (2, 8, 2, 9), "expected `when`");
}

#[test]
fn after_without_a_length_of_time() {
    one("component A\n  task w  when here\n    after(soon, a)\n", (3, 11, 3, 15), "expected a length of time");
}

#[test]
fn a_schedule_of_no_time_at_all() {
    one("component A\n  task w  when here\n    after(0s, a)\n", (3, 11, 3, 13), "no time at all");
}

#[test]
fn every_with_a_time_of_day() {
    one("component A\n  task w  when here\n    every(next 18:00, a)\n", (3, 11, 3, 21), "takes a length of time");
}

/// A block that is no declaration, and lines beneath a task that are no
/// schedule, are refused as any such line is: one refusal each, at the
/// line, and nothing beneath it refused again.
#[test]
fn lines_no_declaration_or_schedule_starts() {
    one("component A\n  wait w\n    while here\n    for 1d\n    then go(a)\n", (2, 3, 2, 9), "expected a declaration inside a component");
    one("component A\n  task w  when here\n    while here\n", (3, 5, 3, 15), "expected a schedule beneath the task");
    one("component A\n  task w  when here\n    then a within 1h else b\n", (3, 5, 3, 28), "expected a schedule beneath the task");
}

/// A line in the root that starts with a word no component takes is
/// refused as any such line is: one refusal, at the whole line, naming
/// the words a component's lines start with, and with the general fix of
/// its kind.
#[test]
fn a_line_a_component_does_not_take_is_refused() {
    let source = "component App\n  platforms ios android\n";
    let files = [("main.pr", source)];
    let Err(refused) = primer_compile::check(&files, "main") else { panic!("expected a refusal of:\n{source}") };
    assert!(refused.faults.is_empty(), "{refused:#?}");
    let said: Vec<(&str, Span, &str, &str)> = refused.refusals.iter().map(|refusal| (refusal.id, refusal.at, refusal.message.as_str(), refusal.fix.as_str())).collect();
    assert_eq!(
        said,
        [(
            "syntax.unknown_declaration",
            span(2, 3, 2, 24),
            "expected a declaration inside a component: `props`, `state`, `derive`, `mutation`, `action`, `slot`, `view`, `animator`, `on` or `task`",
            "Start the line with a declaration its place takes, or take the line out; a value worked out from others is a `derive`.",
        )]
    );
    assert_eq!(
        refused.text(&files),
        "\
main.pr:2:3 syntax.unknown_declaration
  2 |   platforms ios android
    |   ^^^^^^^^^^^^^^^^^^^^^
  expected a declaration inside a component: `props`, `state`, `derive`, `mutation`, `action`, `slot`, `view`, `animator`, `on` or `task`
  fix: Start the line with a declaration its place takes, or take the line out; a value worked out from others is a `derive`.

syntax.unknown_declaration: Top-level lines start with `use`, `component`, `enum`, `shape`, `type`, `resource`, `send`, `source`, `event`, `goal`, `fn`, `operation`, `derive`, `style`, `theme`, `font`, `keyframes`, `haptic`, `take`, `preview`, `person` or `routes`, or `test` (in test files); component lines start with `props`, `state`, `derive`, `mutation`, `action`, `slot`, `view`, `animator`, `on` or `task`.

1 refusal. Read and checked; the plan is written once this is fixed.
`nux explain syntax.unknown_declaration` shows a program refused with that id and the same program corrected.
"
    );
}

/// A line that starts with no word of Nux, words after a send's
/// parameters, and words after a name on a line beneath a send are refused
/// as any such line is: one refusal each, at the text, with the general
/// message and fix of its kind, and nothing beneath it refused again.
#[test]
fn lines_no_send_form_starts_or_ends() {
    let after_end = ("syntax.after_end", "Remove what follows, or put it on a line of its own.");
    let cases = [
        (
            "extern ping() runs client\n  outcomes ok, failed\n\ncomponent App\n",
            ("syntax.unknown_declaration", "Start the line with a declaration its place takes, or take the line out; a value worked out from others is a `derive`."),
            (1, 1, 1, 26),
            "expected a declaration: `use`, `component`, `enum`, `shape`, `type`, `resource`, `send`, `source`, `event`, `goal`, `fn`, `operation`, `derive`, `style`, `theme`, `font`, `keyframes`, `haptic`, `take`, `preview`, `person` or `routes`, and in a test file `test`",
        ),
        ("send ping() runs client\n\ncomponent App\n", after_end, (1, 13, 1, 17), "expected the end of the line, found `runs`"),
        (
            "shape Pong\n  ok: boolean\n\nsend ping(): Pong  needs client\n  outcomes ok, failed\n\ncomponent App\n",
            after_end,
            (5, 12, 5, 14),
            "expected the end of the line, found `ok`",
        ),
    ];
    for (source, (id, fix), (line, column, end_line, end_column), message) in cases {
        let Err(refused) = primer_compile::check(&[("main.pr", source)], "main") else { panic!("expected a refusal of:\n{source}") };
        assert!(refused.faults.is_empty(), "{refused:#?}");
        let said: Vec<(&str, Span, &str, &str)> = refused.refusals.iter().map(|refusal| (refusal.id, refusal.at, refusal.message.as_str(), refusal.fix.as_str())).collect();
        assert_eq!(said, [(id, span(line, column, end_line, end_column), message, fix)], "{source}");
    }
}

#[test]
fn a_line_beneath_a_task_that_is_no_schedule() {
    one("component A\n  task w  when here\n    go(a)\n", (3, 5, 3, 10), "expected a schedule");
}

/// The one refusal of `source`, read: its id, the text it covers, and its
/// edit's place and text, when it has one.
fn only(source: &str) -> (&'static str, Span, Option<(Span, String)>) {
    let parsed = read_placed(source);
    let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected in:\n{source}\ngot {:#?}", parsed.refusals) };
    (refusal.id, refusal.at, refusal.write.as_ref().map(|edit| (edit.at, edit.text.clone())))
}

/// An `if` whose lines are written after `then` on its own line, in an
/// action or a view, is the block form: each branch on a line of its own
/// beneath it, and `else` a line of its own. The refusal covers the
/// `then` and what follows it, and the edit writes the branches beneath.
#[test]
fn an_if_with_then_on_its_line_is_written_as_a_block() {
    let action = |line: &str| format!("component A\n  action start\n    {line}\n");
    // `if owns then go(thanks) else go(paywall)`: `then` at 13, the end at 45.
    assert_eq!(
        only(&action("if owns then go(thanks) else go(paywall)")),
        ("line.if_then", span(3, 13, 3, 45), Some((span(3, 12, 3, 45), "\n      go(thanks)\n    else\n      go(paywall)".to_string())))
    );
    // A condition in brackets keeps them.
    assert_eq!(
        only(&action("if (owns) then go(thanks) else go(paywall)")),
        ("line.if_then", span(3, 15, 3, 47), Some((span(3, 14, 3, 47), "\n      go(thanks)\n    else\n      go(paywall)".to_string())))
    );
    // A branch with an `if` anywhere in it is given no edit, and its fix
    // quotes no branch: it says how to write each, an `if … then` branch
    // among them.
    let nested = "Write the `if` with its condition alone on its line, what runs or shows when the condition holds on a line of its own indented beneath it, and what runs otherwise beneath an `else` line of its own at the `if`'s indent. A branch that is itself an `if … then` line is written the same way, beneath.";
    let fix_of = |source: &str| {
        let parsed = read_placed(source);
        let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected in:\n{source}\ngot {:#?}", parsed.refusals) };
        (refusal.id, refusal.write.clone(), refusal.fix.as_str().to_string())
    };
    for line in [
        "if owns then go(thanks) else if trial then go(offer) else go(paywall)",
        "if a then if b then x else y else z",
        "if seen then if if flag then true else false then exit else mark",
        "if seen then note(if flag then 1 else 2) else mark",
        "if seen then n = (if flag then 1 else 2) else mark",
    ] {
        assert_eq!(fix_of(&action(line)), ("line.if_then", None, nested.to_string()), "{line}");
    }
    // With no `else`, one branch.
    assert_eq!(only(&action("if owns then go(thanks)")), ("line.if_then", span(3, 13, 3, 28), Some((span(3, 12, 3, 28), "\n      go(thanks)".to_string()))));
    // An `else` inside a branch's brackets is the branch's own.
    assert_eq!(
        only(&action("if seen then exit else tell(sorry=go(sorry))")),
        ("line.if_then", span(3, 13, 3, 49), Some((span(3, 12, 3, 49), "\n      exit\n    else\n      tell(sorry=go(sorry))".to_string())))
    );
    // A state written on a branch is a line of its own too.
    assert_eq!(
        only(&action("if seen then exit else seen = true")),
        ("line.if_then", span(3, 13, 3, 39), Some((span(3, 12, 3, 39), "\n      exit\n    else\n      seen = true".to_string())))
    );
    // In a view, each branch is an element beneath the `if`.
    assert_eq!(
        only("component A\n  view\n    if open then text \"Open\" else text \"Shut\"\n"),
        ("line.if_then", span(3, 13, 3, 46), Some((span(3, 12, 3, 46), "\n      text \"Open\"\n    else\n      text \"Shut\"".to_string())))
    );
    // `then` with nothing after it has no line to write beneath.
    assert_eq!(only(&action("if owns then")), ("line.if_then", span(3, 13, 3, 17), None));
}

/// A case of a `match` in a view that gives a value where the view takes
/// an element is held by the reader over the first such case, with no
/// edit, for the checker to refuse where the value matched may be `none`
/// (a `match` on any other value is refused as a whole). Beneath
/// an element that shows nothing, its fix says to declare a `derive`
/// before the view with the `match` beneath it, and offers one name for
/// it: what is matched and the element's tag, whatever the element's
/// `id`, or `chosen` when the `match` reads more than a name. Otherwise it
/// offers the element the case shows, a `text` of its value, or a
/// `derive`.
#[test]
fn a_match_where_a_view_takes_an_element_is_refused_with_a_derive_to_write() {
    let screen = |head: &str, matched: &str| {
        format!("component A\n  state mood = calm\n  view\n    column\n      {head}\n        match {matched}\n          case calm => \"Calm\"\n          case busy => \"Busy\"\n")
    };
    let content = |name: &str, tag: &str| {
        format!(
            "Declare a `derive` in the component, before `view`, with this `match` beneath it, and write its name as the element's content, after `{tag}`: such as `derive {name} =`, then `{tag} {name}`."
        )
    };
    let elsewhere = |case: &str| {
        format!("Write the element the case shows, `{case}`; or choose the value in a `derive` and show its name in an element.")
    };
    let refused = |source: &str| {
        let parsed = read_placed(source);
        assert!(parsed.refusals.is_empty(), "{:#?}", parsed.refusals);
        let held = &view_match(&parsed.file).expect("a `match`").held;
        let [refusal] = held.as_slice() else { panic!("one refusal held expected in:\n{source}\ngot {held:#?}") };
        (refusal.id, refusal.at, refusal.write.clone(), refusal.fix.as_str().to_string())
    };
    // The element's `id`, empty or not, names nothing in the fix.
    for head in ["text id=\"\"", "text id=\"feeling\"", "text", "text id=\"mood\""] {
        assert_eq!(refused(&screen(head, "mood")), ("view.match", span(7, 11, 7, 30), None, content("mood_text", "text")), "{head}");
    }
    // A `match` over more than a name.
    assert_eq!(refused(&screen("text id=\"\"", "pick(mood)")), ("view.match", span(7, 11, 7, 30), None, content("chosen", "text")));
    // An element that already shows something, by its content or its
    // `text` attribute, and a `match` beneath no element.
    let shows = "component A\n  view\n    text \"Hi\"\n      match mood\n        case calm => \"Calm\"\n";
    assert_eq!(refused(shows), ("view.match", span(5, 9, 5, 28), None, elsewhere("case calm => text \"Calm\"")));
    let attribute = "component A\n  view\n    text text=\"Hi\"\n      match mood\n        case calm => \"Calm\"\n";
    assert_eq!(refused(attribute), ("view.match", span(5, 9, 5, 28), None, elsewhere("case calm => text \"Calm\"")));
    let alone = "component A\n  view\n    match mood\n      case calm => text \"Calm\"\n      case busy => \"Busy\"\n";
    assert_eq!(refused(alone), ("view.match", span(5, 7, 5, 26), None, elsewhere("case busy => text \"Busy\"")));
    // A number is shown in a template; a case that gives `none` shows
    // nothing, so its fix offers an `if` or a `derive`.
    let number = "component A\n  view\n    match mood\n      case calm => -5\n";
    assert_eq!(refused(number), ("view.match", span(4, 7, 4, 22), None, elsewhere("case calm => text `${-5}`")));
    let nothing = "component A\n  view\n    match mood\n      case calm => none\n";
    let nothing_fix = "A case shows an element, and `none` shows nothing: where only some cases show an element, write an `if` in place of the `match`; or choose the value in a `derive` and show its name in an element.";
    assert_eq!(refused(nothing), ("view.match", span(4, 7, 4, 24), None, nothing_fix.to_string()));
    let empty = "component A\n  view\n    text\n      match mood\n        case calm => none\n";
    assert_eq!(refused(empty), ("view.match", span(5, 9, 5, 26), None, nothing_fix.to_string()));
    // A `match` whose cases show elements is no such `match`: it reads.
    let shows = "component A\n  view\n    match mood\n      case calm => text \"Calm\"\n";
    let parsed = read_placed(shows);
    assert!(parsed.refusals.is_empty(), "{:#?}", parsed.refusals);
    assert!(view_match(&parsed.file).expect("a `match`").held.is_empty());
}

/// The first `match` of a view of `file`, at any depth, as written.
fn view_match(file: &File) -> Option<&Chooser> {
    fn within(nodes: &[Node]) -> Option<&Chooser> {
        nodes.iter().find_map(|node| match node {
            Node::Match { chooser, .. } => Some(chooser.as_ref()),
            Node::Element(element) => within(&element.children),
            Node::If { then, .. } | Node::IfCase { then, .. } => within(then),
            Node::For { body, .. } => within(body),
        })
    }
    component(file).members.iter().find_map(|member| match member {
        Member::View { nodes, .. } => within(nodes),
        _ => None,
    })
}

#[test]
fn an_action_line_that_is_not_a_call() {
    one("component A\n  action a\n    1 + 2\n", (3, 5, 3, 6), "expected an action's name or a call");
}

#[test]
fn an_else_with_no_if() {
    one("component A\n  action a\n    go(x)\n    else\n      back\n", (4, 5, 4, 9), "expected `else` straight after an `if`");
}

#[test]
fn a_view_attribute_with_an_operator_needs_brackets() {
    one("component A\n  view\n    box width=base + 8\n", (3, 20, 3, 21), "expected an attribute");
}

#[test]
fn a_test_step_that_is_not_one() {
    one("test \"t\"\n  \"close\"\n", (2, 3, 2, 10), "expected a step of a test");
    one("test \"t\"\n  purchase\n", (2, 3, 2, 11), "expected a step of a test");
    // A send and a word that is neither `answers` nor `fails`, as an
    // outcome was once written: refused at that word.
    one("test \"t\"\n  purchase completed reason\n", (2, 12, 2, 21), "`completed` is neither");
    // The answer it shows writes the value quoted, as a value of an enum is.
    one("test \"t\"\n  purchase completed reason\n", (2, 12, 2, 21), "`purchase answers status=\"completed\"`");
}

#[test]
fn a_clock_step_without_a_time_or_a_length() {
    one("test \"t\"\n  clock to 9:00\n", (2, 12, 2, 16), "a time of day");
    one("test \"t\"\n  clock 2d\n", (2, 9, 2, 11), "expected `to 18:00` or `+2d`");
}

#[test]
fn an_expectation_that_is_not_one() {
    one("test \"t\"\n  expect joined headline\n", (2, 10, 2, 16), "expected `route`, `held`, `ended`, `state`, `saved`, `text`, `has`, `missing`, `sent`, `not sent`, `called`, `not called`, `haptic` or `not haptic`");
    one("test \"t\"\n  expect held phone\n", (2, 15, 2, 20), "expected `client` or `server`");
}

#[test]
fn a_type_with_an_unclosed_map() {
    one("component A\n  props\n    a: map(Plan boolean)\n", (3, 17, 3, 24), "expected `,`");
}

#[test]
fn a_number_running_into_a_word() {
    one("component A\n  state x = 3items\n", (2, 13, 2, 19), "runs straight into a word");
    one("component A\n  state x = 3px\n", (2, 13, 2, 16), "a length is a bare number of points");
}

/// A unit of CSS that is a share of a font's size is no length here, and
/// the length that follows the person's text size is said in its place.
#[test]
fn a_number_running_into_a_unit_of_a_font_s_size() {
    let said = "is not a length here: a length is a number of points, `24`, or a number of the person's text size in quotes,";
    one("component A\n  state x = 2em\n", (2, 13, 2, 16), &format!("`2em` {said} `\"2rem\"`"));
    one("component A\n  state x = 1.5ex\n", (2, 13, 2, 18), &format!("`1.5ex` {said} `\"1.5rem\"`"));
    one("component A\n  state x = 3ch\n", (2, 13, 2, 16), &format!("`3ch` {said} `\"3rem\"`"));
    one("component A\n  state x = 2remx\n", (2, 13, 2, 18), "runs straight into a word");
}

#[test]
fn nesting_past_the_limit_is_refused_not_overflowed() {
    let deep = format!("derive x = {}1{}", "(".repeat(500), ")".repeat(500));
    let parsed = read_placed(&deep);
    let [refusal] = parsed.refusals.as_slice() else { panic!("{:?}", parsed.refusals) };
    assert_eq!(refusal.at.start.line, 1);
    assert_eq!(refusal.id, LIMIT_DEPTH.id, "{refusal:?}");
}

#[test]
fn reading_goes_on_after_a_bad_line() {
    let source = "\
component A
  state x = = 1
  state y = 2
  action go
    z = )
    y = 3
  derive w = 1
";
    let parsed = read_placed(source);
    let at: Vec<Span> = parsed.refusals.iter().map(|refusal| refusal.at).collect();
    assert_eq!(at, [span(2, 13, 2, 14), span(5, 9, 5, 10)]);
    let names: Vec<&str> = members(&parsed.file)
        .iter()
        .map(|member| match member {
            Member::State(state) => state.name.text.as_str(),
            Member::Action(action) => {
                assert_eq!(action.steps.len(), 1);
                action.name.text.as_str()
            }
            Member::Derive(derive) => derive.name.text.as_str(),
            _ => "other",
        })
        .collect();
    assert_eq!(names, ["y", "go", "w"]);
    // What follows a bad line keeps its place in the file.
    let Member::Derive(derive) = &members(&parsed.file)[2] else { panic!() };
    assert_eq!(derive.span, span(7, 3, 7, 15));
}

/// The first refusal of a form from another language in `source`: its
/// id, and the text of the edit it carries.
fn first_foreign(source: &str) -> (&'static str, Option<String>) {
    let parsed = read_placed(source);
    let refused = parsed.refusals.iter().find(|refused| refused.id.starts_with("foreign.")).unwrap_or_else(|| panic!("refused as a form from another language:\n{source}\n{:?}", parsed.refusals));
    (refused.id, refused.write.as_ref().map(|edit| edit.text.clone()))
}

/// An edit is decided by the form alone, and promises nothing about the
/// block around it: a `;` that ends its line is given its edit whether the
/// line, without it, keeps its block's rules (a `task` has one schedule,
/// an `else` pairs with an `if`) or breaks them.
/// The block's own refusal comes with the next compile.
#[test]
fn an_edit_promises_nothing_about_the_block_around_it() {
    let task = |lines: &str| format!("component App\n  task w  when here\n{lines}  action start\n    exit\n");
    let action = |lines: &str| format!("component App\n  state lit = true\n  action a\n{lines}");
    let view = |lines: &str| format!("component App\n  state lit = true\n  view\n{lines}");
    let cases = [
        ("a second schedule", task("    after(1h, start)\n    after(2h, start);\n"), task("    after(2h, start);\n")),
        ("an `else` with no `if` in an action", action("    else;\n      exit\n"), action("    if lit\n      exit\n    else;\n      exit\n")),
        ("an `else` with no `if` in a view", view("    else;\n      spacer\n"), view("    if lit\n      spacer\n    else;\n      spacer\n")),
    ];
    for (case, breaks, keeps) in cases {
        for source in [breaks, keeps] {
            assert_eq!(first_foreign(&source), ("foreign.semicolon", Some(String::new())), "{case}:\n{source}");
        }
    }
}

/// Each form whose Nux spelling depends on what is written around it, or
/// that has two, is refused with its own id and given no edit, wherever
/// it stands; each form with one spelling is given that one.
#[test]
fn an_edit_is_given_only_where_the_form_alone_decides_it() {
    let component = |lines: &str| format!("component App\n  state lit = true\n  state open = true\n  state name = \"Ada\"\n{lines}");
    let none = [
        ("foreign.double_pipe", component("  action a\n    if lit || open\n      exit\n")),
        ("foreign.double_pipe", component("  derive shown = name || (\"Guest\")\n")),
        ("foreign.double_ampersand", component("  action a\n    if lit && open\n      exit\n")),
        ("foreign.double_ampersand", component("  derive both = lit && open\n")),
        ("foreign.leading_dot", component("  state plan: enum<\"annual\", \"monthly\"> = .annual\n")),
        ("foreign.leading_dot", component("  state plan: enum<\"annual\", \"monthly\"> = .init()\n")),
        ("foreign.this_dot", component("  action a\n    this.lit = false\n")),
        ("foreign.function_keyword", component("  function reset()\n    lit = false\n")),
        ("foreign.open_brace", component("  view\n    column {\n      spacer\n")),
        ("foreign.open_brace", component("  action a\n    if lit {\n      exit\n")),
        ("foreign.open_brace", component("  derive config = {\n    open\n")),
        ("foreign.open_brace", component("  action go\n    exit\n  view\n    button press={go}\n      text \"Go\"\n")),
        ("foreign.open_brace", component("  derive config = {open}\n")),
        ("foreign.double_plus", component("  action a\n    lit++\n")),
        ("foreign.plus_equals", component("  state n = 1\n  action a\n    n += 1\n")),
        ("foreign.const_keyword", component("  const total = 1\n")),
        ("foreign.var_keyword", component("  var count = 1\n")),
        ("foreign.import_keyword", "import Level from \"levels\"\ncomponent App\n".to_string()),
    ];
    for (id, source) in none {
        assert_eq!(first_foreign(&source), (id, None), "no edit:\n{source}");
    }
    let one = [
        ("foreign.strict_equals", component("  derive same = lit === open\n"), "=="),
        ("foreign.strict_not_equals", component("  derive other = lit !== open\n"), "!="),
        ("foreign.tilde_equals", component("  derive other = lit ~= open\n"), "!="),
        ("foreign.semicolon", component("  state count = 1;\n"), ""),
        ("foreign.single_quote", component("  state who = 'Ada'\n"), "\"Ada\""),
        ("foreign.hash_comment", component("  # how many\n  state count = 1\n"), "// how many"),
    ];
    for (id, source, text) in one {
        assert_eq!(first_foreign(&source), (id, Some(text.to_string())), "one edit:\n{source}");
    }
}

/// The programs Codex's fifth review raised, and what is still true of
/// them: a `.catch` with a line under it is refused at its dot with no
/// edit; an `exit;` with lines under it is given the edit that removes
/// its `;`, which promises nothing about those lines; a `# note` after a
/// space other than an ASCII space or tab is not where a comment starts,
/// so it is given none.
#[test]
fn the_fifth_review_programs_are_refused_once() {
    let action = |lines: &str| format!("component App\n  action a\n{lines}");
    let dot = action("    .catch\n      exit\n");
    assert_eq!(first_foreign(&dot), ("foreign.leading_dot", None));
    let semicolon = action("    exit;\n      exit\n");
    assert_eq!(first_foreign(&semicolon), ("foreign.semicolon", Some(String::new())));
    let hash = format!("component App\n  \u{a0}# note\n  state count = 1\n");
    let ids: Vec<&str> = read_placed(&hash).refusals.iter().map(|refused| refused.id).collect();
    assert_eq!(ids, ["foreign.hash_comment"], "{hash}");
    assert_eq!(first_foreign(&hash), ("foreign.hash_comment", None));
}

/// `&&` and `||` are given no edit anywhere: where they join two
/// conditions Nux writes `and` and `or`, but in other languages `name ||
/// fallback` gives a value (`??` in Nux), and which is meant is not told
/// by the mark. Each program here is refused at its `&&` or `||`.
#[test]
fn a_join_is_given_no_edit() {
    let component = |lines: &str| {
        format!("component App\n  state lit = true\n  state open = true\n  state name = \"Ada\"\n  state fallback = \"Guest\"\n{lines}  action start\n    exit\n")
    };
    let cases = [
        component("  action a\n    if lit || open\n      exit\n"),
        component("  view\n    if lit && open\n      spacer\n"),
        component("  task w  when lit && open\n    after(1h, start)\n"),
        component("  derive shown = lit || open ? 1 : 2\n"),
        component("  derive shut = not (lit || open)\n"),
        component("  derive both = name == \"Ada\" && fallback != \"\"\n"),
        component("  derive shown = name || fallback\n"),
        component("  derive shown = lit && \"Try again\"\n"),
        component("  view\n    button \"a\" disabled=(lit || open)\n"),
        component("  action a\n    dismiss(lit || open)\n"),
        component("  derive shown = name ?? fallback || name\n"),
    ];
    for source in cases {
        let parsed = read_placed(&source);
        let first = parsed.refusals.first().unwrap_or_else(|| panic!("refused:\n{source}"));
        assert!(first.id == "foreign.double_ampersand" || first.id == "foreign.double_pipe", "refused at its join:\n{source}\n{first:?}");
        assert!(first.write.is_none(), "no edit:\n{source}");
    }
}

/// A name that starts with a word the reader looks for, by the table of
/// forms from other languages or by how an `else` pairs with its `if`,
/// is a name like any other: `else-reset`, `if_ready`, `forward`,
/// `returned`. There is one rule for where a name ends, and every place
/// that asks what a line's first word is asks it. Each such name, as an
/// action, a state, a prop and a route, written wherever each can stand,
/// gives the same plan as a name no rule looks at.
#[test]
fn a_name_that_starts_with_a_looked_for_word_is_any_name() {
    let mut words: std::collections::BTreeSet<&str> = std::collections::BTreeSet::new();
    for row in primer_compile::foreign::TABLE {
        for word in row.form.split(' ').chain(row.follows.iter().copied()) {
            let name: String = word.chars().take_while(|c| c.is_alphanumeric() || *c == '_').collect();
            if name.chars().next().is_some_and(char::is_alphabetic) {
                words.insert(word.get(..name.len()).unwrap_or_default());
            }
        }
    }
    words.extend(["if", "else", "when", "after", "every", "change", "goal", "not", "and", "or", "then"]);
    let header = primer_compile::Header { app: "app", experience: "names", version: 1 };
    let plan = |source: &str| -> String {
        match primer_compile::compile(&[("main.pr", source)], "main", &header) {
            Ok(plan) => plan.dump(),
            Err(refused) => panic!("refused:\n{source}\n{}", refused.text(&[("main.pr", source)])),
        }
    };
    let mut checked = 0usize;
    for word in &words {
        for suffix in ["-reset", "_reset", "ward", "-2"] {
            let name = format!("{word}{suffix}");
            // The same name with its first word's letters each `q`: a name
            // as long, that no rule looks at.
            let neutral = format!("{}{suffix}", "q".repeat(word.chars().count()));
            let roles: [(&str, fn(&str) -> String); 4] =
                [("an action", action_named), ("a state", state_named), ("a prop", prop_named), ("a route", route_named)];
            for (role, program) in roles {
                let (source, plain) = (program(&name), program(&neutral));
                assert_eq!(plan(&source).replace(&name, &neutral), plan(&plain), "`{name}` as {role}:\n{source}");
                checked += 1;
            }
        }
    }
    assert!(checked > 100, "{checked} programs");
}

/// Each character the reader passes over between tokens, written past a
/// line's indentation before an `if`, before its `else`, and before an
/// ordinary line (a call in an action, a tag in a view), in an action and
/// in a view, changes nothing: the program compiles to the plan it has
/// without it. A line's first word is read past the same characters
/// wherever it is asked, so an `else` still pairs with its `if`.
#[test]
fn what_the_reader_passes_over_before_a_first_word_changes_nothing() {
    let header = primer_compile::Header { app: "app", experience: "spaces", version: 1 };
    let plan = |source: &str| -> String {
        match primer_compile::compile(&[("main.pr", source)], "main", &header) {
            Ok(plan) => plan.dump(),
            Err(refused) => panic!("refused:\n{source:?}\n{}", refused.text(&[("main.pr", source)])),
        }
    };
    let program = |before_if: &str, before_else: &str, before_line: &str| -> String {
        let view = format!(
            "  state seen = false\n  view\n    column\n      {before_if}if seen\n        {before_line}text \"a\"\n      {before_else}else\n        {before_line}text \"b\"\n      {before_line}text \"c\"\n"
        );
        format!(
            "routes nav\n  home \"/\"\n\ncomponent App\n  state done = false\n  state noted = false\n  action finish\n    done = true\n  action note\n    noted = true\n  action other\n    {before_if}if done\n      {before_line}finish\n    {before_else}else\n      {before_line}finish\n    {before_line}note\n  view\n    for e in stack(nav) key=e.id\n      Home(close=finish)\n{}",
            home(&view)
        )
    };
    let plain = plan(&program("", "", ""));
    // Line breaks end a line, and spaces and tabs are its indentation;
    // every other character Rust calls whitespace the tokens pass over.
    let passed: Vec<char> =
        (0..=u32::from(char::MAX)).filter_map(char::from_u32).filter(|c| c.is_whitespace() && !matches!(c, ' ' | '\t' | '\n')).collect();
    assert!(passed.contains(&'\u{a0}'), "{passed:?}");
    for c in &passed {
        let one = c.to_string();
        for (place, source) in [
            ("before `if`", program(&one, "", "")),
            ("before `else`", program("", &one, "")),
            ("before a line", program("", "", &one)),
            ("before each", program(&one, &one, &one)),
        ] {
            assert_eq!(plan(&source), plain, "{c:?} {place}:\n{source:?}");
        }
    }
}

/// The component a route opens, with `lines` of its own.
fn home(lines: &str) -> String {
    format!("\ncomponent Home\n  props\n    close: action\n{lines}")
}

/// `name` as an action: a route's fill, the action an `on` line runs, a task's action,
/// a line of an action alone and beneath `if` and `else`, and, as an
/// action of the component a route opens, a button's `press` beneath a
/// view's `if` and `else`.
fn action_named(name: &str) -> String {
    let view = format!(
        "  state seen = false\n  action {name}\n    seen = true\n  view\n    column\n      button press={name}\n        text \"Go\"\n      if seen\n        button press={name}\n          text \"Again\"\n      else\n        text \"None\"\n"
    );
    format!(
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  state done = false\n  on started\n    {name}\n  task w  when done\n    change({name})\n  action {name}\n    done = true\n  action site\n    {name}\n  action other\n    if done\n      {name}\n    else\n      {name}\n  view\n    for e in stack(nav) key=e.id\n      Home(close={name})\n{}",
        home(&view)
    )
}

/// `name` as a state: a task's `when`, set and read by
/// lines of an action and beneath `if` and `else`, the condition of `if
/// then else`, and, as a state of the component a route opens, an
/// attribute's value and the condition of a view's `if`.
fn state_named(name: &str) -> String {
    let view = format!(
        "  state {name} = false\n  view\n    column\n      button \"a\" press=close disabled={name}\n      if {name}\n        text \"b\"\n      else\n        text \"c\"\n"
    );
    format!(
        "routes nav\n  home \"/\"\n\ncomponent App\n  state {name} = false\n  task w  when {name}\n    after(3d, leave)\n  derive shown = {name} ? 1 : 2\n  action leave\n    {name} = not {name}\n  action flip\n    if {name}\n      {name} = false\n    else\n      {name} = true\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n{}",
        home(&view)
    )
}

/// `name` as a prop: given by a route's fill, read by a value, an
/// attribute and the condition of a view's `if`.
fn prop_named(name: &str) -> String {
    let view = format!(
        "    {name}: boolean\n  derive shown = {name}\n  view\n    column\n      button \"a\" press=close disabled={name}\n      if {name}\n        text \"b\"\n      else\n        text \"c\"\n"
    );
    format!("routes nav\n  home \"/\"\n\ncomponent App\n  state done = false\n  action leave\n    done = true\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave, {name}=true)\n{}", home(&view))
}

/// `name` as a route: a row of the table and a case of the stack's row,
/// pushed by lines of an action, alone and beneath `if` and `else`, the
/// first of them the action an `on` line runs.
fn route_named(name: &str) -> String {
    let push = format!("nav = push(nav, path(\"{name}\"))");
    format!(
        "routes nav\n  home \"/home\"\n  {name} \"/{name}\"\n\nevent client started()\n\ncomponent App\n  state done = false\n  on started\n    begin\n  action begin\n    {push}\n  action leave\n    {push}\n  action other\n    if done\n      {push}\n    else\n      {push}\n  view\n    for e in stack(nav) key=e.id\n      if e.name == \"home\"\n        Home(close=leave)\n      if e.name == \"{name}\"\n        Home(close=leave)\n{}",
        home("")
    )
}

/// The words the checker looks up in the table of forms from other
/// languages: the form of each row found at one of the checker's places.
fn checker_words() -> Vec<&'static str> {
    let mut words: Vec<&str> = primer_compile::foreign::TABLE
        .iter()
        .filter(|row| row.found.iter().any(|place| !place.reader()))
        .map(|row| row.form)
        .collect();
    words.sort_unstable();
    words.dedup();
    words
}

/// A plan's dump with the name `from` in its strings written `to`, where
/// it stands as a whole name: a name is held in the plan's table of
/// strings, one to a line.
fn renamed(dump: &str, from: &str, to: &str) -> String {
    let in_name = |c: Option<char>| c.is_some_and(|c| c.is_alphanumeric() || c == '_' || c == '-');
    let rename = |line: &str| -> String {
        let mut out = String::new();
        let mut done = 0;
        for (at, _) in line.match_indices(from) {
            let (before, after) = (line[..at].chars().next_back(), line[at + from.len()..].chars().next());
            if at < done || in_name(before) || in_name(after) {
                continue;
            }
            out.push_str(&line[done..at]);
            out.push_str(to);
            done = at + from.len();
        }
        out.push_str(&line[done..]);
        out
    };
    dump.split('\n').map(|line| if line.starts_with("string ") { rename(line) } else { line.to_string() }).collect::<Vec<_>>().join("\n")
}

/// `source` with the text the role programs show written apart from any
/// word of the table: a name the same as a text is held once in a plan.
fn texts_apart(source: String) -> String {
    [("a", "first"), ("b", "second"), ("c", "third"), ("Go", "Onward"), ("Again", "Once more"), ("None", "Neither")]
        .iter()
        .fold(source, |source, (from, to)| {
            source
                .replace(&format!("text \"{from}\""), &format!("text \"{to}\""))
                .replace(&format!("button \"{from}\""), &format!("button \"{to}\""))
        })
}

/// A word the checker looks up is the author's wherever the author
/// declares it: the table is consulted only once the checker's own lookup
/// finds nothing. Each such word, as an action, a state, a prop and a
/// route, written wherever each can stand, and as a shape written as a
/// type, and as a component used in a view, gives the same plan as a name
/// no rule looks at, of the same length; as a state written as a tag, it
/// is given the answer such a name is given.
#[test]
fn a_word_of_the_checker_the_author_declares_is_theirs() {
    let header = primer_compile::Header { app: "app", experience: "names", version: 1 };
    let plan = |source: &str| -> String {
        match primer_compile::compile(&[("main.pr", source)], "main", &header) {
            Ok(plan) => plan.dump(),
            Err(refused) => panic!("refused:\n{source}\n{}", refused.text(&[("main.pr", source)])),
        }
    };
    let answer = |source: &str| -> Vec<(String, String)> {
        match primer_compile::compile(&[("main.pr", source)], "main", &header) {
            Ok(_) => panic!("compiles:\n{source}"),
            Err(refused) => refused.refusals.iter().map(|refusal| (refusal.id.to_string(), format!("{:?}", refusal.at))).collect(),
        }
    };
    let shape_named: fn(&str) -> String = |name| format!("shape {name}\n  low: boolean\n\ncomponent App\n  state level: option<{name}> = none\n  derive raised = level == none\n");
    let component_as_tag: fn(&str) -> String = |name| {
        format!(
            "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent {name}\n  view\n    text \"a\"\n\ncomponent Home\n  view\n    column\n      {name}\n"
        )
    };
    let state_as_tag: fn(&str) -> String = |name| {
        format!(
            "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  state {name} = false\n  view\n    column\n      {name}\n"
        )
    };
    let mut checked = 0usize;
    for word in checker_words() {
        // A name as long, that no rule looks at.
        let neutral = "q".repeat(word.chars().count());
        let roles: [(&str, fn(&str) -> String); 4] =
            [("an action", action_named), ("a state", state_named), ("a prop", prop_named), ("a route", route_named)];
        for (role, program) in roles {
            let (source, plain) = (texts_apart(program(word)), texts_apart(program(&neutral)));
            assert_eq!(renamed(&plan(&source), word, &neutral), plan(&plain), "`{word}` as {role}:\n{source}");
            checked += 1;
        }
        let (source, plain) = (shape_named(word), shape_named(&neutral));
        assert_eq!(renamed(&plan(&source), word, &neutral), plan(&plain), "`{word}` as a type:\n{source}");
        let (source, plain) = (texts_apart(component_as_tag(word)), texts_apart(component_as_tag(&neutral)));
        assert_eq!(renamed(&plan(&source), word, &neutral), plan(&plain), "`{word}` as a component used in a view:\n{source}");
        let (source, plain) = (state_as_tag(word), state_as_tag(&neutral));
        assert_eq!(answer(&source), answer(&plain), "`{word}` as a state written as a tag:\n{source}");
        checked += 3;
    }
    assert!(checked > 300, "{checked} programs");
}

/// An `else` pairs only with an `if`: after a line that calls an action
/// whose name starts with `if`, it is refused, and the lines beneath it
/// are not taken as anything's.
#[test]
fn an_else_after_a_name_that_starts_with_if_is_refused() {
    let header = primer_compile::Header { app: "app", experience: "names", version: 1 };
    for name in ["if-ready", "if_ready", "iffy"] {
        let source = format!("component App\n  state done = false\n  action {name}\n    done = true\n  action a\n    {name}\n    else\n      done = false\n");
        let refused = primer_compile::compile(&[("main.pr", source.as_str())], "main", &header).err();
        let ids: Vec<&str> = refused.iter().flat_map(|refused| refused.refusals.iter().map(|refusal| refusal.id)).collect();
        assert_eq!(ids, ["else.without_if"], "`else` after `{name}` is refused:\n{source}");
    }
}

/// The lines after a refused form that belong to it (a `try`'s `catch`)
/// are told by their whole first name: a call of `catch-all` is a line of
/// its own, read and refused for what it holds, and a `catch` is not.
#[test]
fn a_line_belongs_to_the_form_above_by_its_whole_first_name() {
    let ids = |last: &str| -> Vec<&'static str> {
        let source = format!("component App\n  action catch-all\n    exit\n  action a\n    try\n      exit\n    {last}\n");
        read_placed(&source).refusals.iter().map(|refused| refused.id).collect()
    };
    assert_eq!(ids("catch-all;"), ["foreign.try_keyword", "foreign.semicolon"]);
    assert_eq!(ids("catch;"), ["foreign.try_keyword"]);
}

/// A form that is told from another of the same characters by whether a
/// value ends straight before it (`!busy` and `name!`, `.annual` and
/// `plan.annual`) is told so by the expression reader's own grammar:
/// after every word and mark that leaves an expression wanting a value, it
/// stands before a value, and after every token that ends one, it stands
/// after a value. A mark looked up only in a type is told by standing in a
/// type, and is not looked up in an expression at all.
#[test]
fn a_form_before_or_after_a_value_is_told_by_what_ends_a_value() {
    let wanting = [
        ("", ""),
        ("(", ")"),
        ("[", "]"),
        ("[lit, ", "]"),
        ("lit ? ", " : 2"),
        ("lit ? lit : ", ""),
        ("lit ? lit :", ""),
        ("not ", ""),
        ("not", ""),
        ("lit and ", ""),
        ("lit and", ""),
        ("lit or ", ""),
        ("lit or", ""),
        ("lit == ", ""),
        ("lit ?? ", ""),
        ("1 + ", ""),
    ];
    let ending = [("lit", ""), ("(lit)", ""), ("[lit]", ""), ("\"a\"", ""), ("1", "")];
    let mut failures = Vec::new();
    for row in primer_compile::foreign::TABLE {
        if row.found.iter().all(|place| *place == primer_compile::foreign::Found::TypeMark) {
            continue;
        }
        let before = match row.side {
            primer_compile::foreign::Side::BeforeValue => true,
            primer_compile::foreign::Side::AfterValue => false,
            _ => continue,
        };
        let contexts = wanting.iter().map(|context| (context, true)).chain(ending.iter().map(|context| (context, false)));
        for ((prefix, suffix), wants) in contexts {
            let source = format!("component App\n  state lit = true\n  derive x = {prefix}{}annual{suffix}\n", row.form);
            let ids: Vec<&str> = primer_compile::read(&source).refusals.iter().map(|refused| refused.id).collect();
            let given = ids.contains(&row.kind.id);
            if given != (before == wants) {
                failures.push(format!("{} after {prefix:?}: {}, refused {ids:?}", row.kind.id, if given { "given" } else { "not given" }));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// The spaces a line may hold between two tokens: none, one, several and
/// a tab.
const SPACINGS: [&str; 4] = ["", " ", "   ", "\t"];

/// `template` with `{b}` and `{a}` written as `before` and `after`, and
/// where the mark written between them starts.
fn spaced(template: &str, before: &str, after: &str) -> (String, primer_compile::syntax::Pos) {
    let prefix = &template[..template.find("{b}").expect("a template marks the space before its mark")];
    let line = prefix.matches('\n').count() + 1;
    let column = prefix.rsplit('\n').next().unwrap_or_default().chars().count() + before.chars().count() + 1;
    let at = primer_compile::syntax::Pos::new(line.try_into().unwrap(), column.try_into().unwrap());
    (template.replace("{b}", before).replace("{a}", after), at)
}

/// A mark of a type is told by where the type reader stands, as the type
/// reader reads, where spaces between tokens mean nothing, and by nothing
/// written after it: `[` and `(` where a type starts, whatever follows,
/// `<` straight after one. Each, with no space, one,
/// several or a tab on either side of it, is refused once, by its row, at
/// the mark; and the types Nux has, written with the same spaces, give the
/// plan they give written tight.
#[test]
fn a_mark_of_a_type_is_told_whatever_the_spaces_around_it() {
    let header = primer_compile::Header { app: "app", experience: "spaces", version: 1 };
    let compiled = |source: &str| primer_compile::compile(&[("main.pr", source)], "main", &header);
    let function = "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  action choose(name: string)\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(pick=choose)\n\ncomponent Home\n  props\n    pick:{b}({a}name: string) => void\n  view\n    text \"Plans\"\n";
    let unnamed = function.replace("({a}name: string)", "({a}string)");
    let marks = [
        ("foreign.bracketed_type", "component App\n  state names:{b}[{a}string] = []\n"),
        ("foreign.bracketed_type", "component App\n  state names:{b}[{a}] = []\n"),
        ("foreign.angle_type", "component App\n  state names: Array{b}<{a}string> = []\n"),
        ("foreign.function_type", function),
        ("foreign.function_type", unnamed.as_str()),
    ];
    let mut failures = Vec::new();
    for (id, template) in marks {
        assert!(primer_compile::foreign::TABLE.iter().any(|row| row.kind.id == id && row.found.contains(&primer_compile::foreign::Found::TypeMark)));
        for before in SPACINGS {
            for after in SPACINGS {
                let (source, at) = spaced(template, before, after);
                let answers: Vec<(&str, primer_compile::syntax::Pos)> = match compiled(&source) {
                    Ok(_) => Vec::new(),
                    Err(refused) => refused.refusals.iter().map(|refusal| (refusal.id, refusal.at.start)).collect(),
                };
                if answers != [(id, at)] {
                    failures.push(format!("{id} with {before:?} before and {after:?} after: {answers:?}"));
                }
            }
        }
    }
    let plan = |source: &str| match compiled(source) {
        Ok(plan) => Ok(plan.dump()),
        Err(refused) => Err(refused.refusals.iter().map(|refusal| refusal.id).collect::<Vec<_>>()),
    };
    let action_type = function.replace("({a}name: string) => void", "action({a}string{a})");
    let types = [
        "component App\n  state names:{b}string{a}[] = []\n",
        "component App\n  state names: string{b}[{a}] = []\n",
        "component App\n  state picked: option<{b}string{a}> = none\n",
        "component App\n  state picked: option<{b}string{a}>[] = []\n",
        action_type.as_str(),
    ];
    for template in types {
        let tight = plan(&spaced(template, "", "").0);
        assert!(tight.is_ok(), "{template:?} written tight: {tight:?}");
        for before in SPACINGS {
            for after in SPACINGS {
                let (source, _) = spaced(template, before, after);
                let given = plan(&source);
                if given != tight {
                    failures.push(format!("{template:?} with {before:?} and {after:?}: {:?}", given.map(|_| "a different plan")));
                }
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A run of marks longer than a form it starts with is refused once, as
/// the tokenizer reads it: from the run's start. Each run here, between
/// two values, gives one refusal, of the kind it is listed with: the form
/// the run's start spells, or, where the tokenizer reads the run as marks
/// Nux has (`====` as `==` and `==`, `!===` as `!=` and `==`), the
/// reader's own answer that a value was expected.
#[test]
fn a_run_longer_than_a_form_is_refused_once() {
    let runs = [
        ("|||", "foreign.double_pipe"),
        ("&&&", "foreign.double_ampersand"),
        ("====", "syntax.expected"),
        ("!===", "syntax.expected"),
        ("+++", "foreign.double_plus"),
        ("---", "comment.dashes"),
        ("...", "foreign.double_dot"),
        ("<!---", "foreign.angle_comment"),
        ("/**", "foreign.slash_star_comment"),
        ("\'\'\'", "foreign.single_quote"),
        ("##", "foreign.hash_comment"),
        (";;", "foreign.semicolon"),
        ("{{", "foreign.open_brace"),
        ("}}", "foreign.close_brace"),
    ];
    let mut failures = Vec::new();
    for (run, id) in runs {
        let source = format!("component App\n  state a = true\n  state b = true\n  derive x = a {run} b\n");
        let ids: Vec<&str> = primer_compile::read(&source).refusals.iter().map(|refused| refused.id).collect();
        if ids != [id] {
            failures.push(format!("{run:?}: {ids:?}"));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A value written `if c then a else b` is refused at its `then`, and the
/// edit writes the whole value with `?` and `:`. An `if` value inside it
/// is written so in the same edit, and a condition that is a choice
/// itself is put in brackets, so it stays the condition.
#[test]
fn a_value_written_with_if_then_else_is_written_with_a_question_mark_and_a_colon() {
    // `  derive x = ` puts the value at column 14 of line 3.
    let derive = |value: &str| only(&format!("component App\n  state lit = true\n  derive x = {value}\n"));
    assert_eq!(derive("if lit then 1 else 2"), ("value.if_then", span(3, 21, 3, 25), Some((span(3, 14, 3, 34), "lit ? 1 : 2".to_string()))));
    assert_eq!(
        derive("if lit then 1 else if not lit then 2 else 3"),
        ("value.if_then", span(3, 21, 3, 25), Some((span(3, 14, 3, 57), "lit ? 1 : not lit ? 2 : 3".to_string())))
    );
    assert_eq!(
        derive("if lit then if not lit then 1 else 2 else 3"),
        ("value.if_then", span(3, 21, 3, 25), Some((span(3, 14, 3, 57), "lit ? not lit ? 1 : 2 : 3".to_string())))
    );
    assert_eq!(
        derive("if if lit then false else true then 1 else 2"),
        ("value.if_then", span(3, 45, 3, 49), Some((span(3, 14, 3, 58), "(lit ? false : true) ? 1 : 2".to_string())))
    );
    assert_eq!(
        derive("(if lit then 1 else 2) + 1"),
        ("value.if_then", span(3, 22, 3, 26), Some((span(3, 15, 3, 35), "lit ? 1 : 2".to_string())))
    );
}

/// A choice whose `:` is written with no space around it, `on ? 10:20`,
/// reads its two values as one time of day, and the `:` the choice waits
/// for is not there: refused as `choice.colon_spaces` over that time of
/// day, a well-formed one or one refused as one (`25:99`), naming the
/// author's own text. The edit writes the `:` with a space on each side,
/// and the fix the choice so written when it is on one line. A choice
/// whose `:` is spaced keeps what it is refused for, and a time of day
/// out of range outside a choice keeps `time_of_day.form`.
#[test]
fn a_choice_with_its_colon_written_tight_is_refused_naming_the_time_of_day() {
    // `  derive x = ` puts the value at column 14 of line 2.
    let said = |value: &str| {
        let parsed = read_placed(&format!("component App\n  derive x = {value}\n"));
        let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected for {value}, got {:#?}", parsed.refusals) };
        (refusal.id, refusal.at, refusal.message.clone(), refusal.fix.as_str().to_string(), refusal.write.as_ref().map(|edit| (edit.at, edit.text.clone())))
    };
    assert_eq!(
        said("true ? 10:20"),
        (
            "choice.colon_spaces",
            span(2, 21, 2, 26),
            "`10:20` reads as a time of day, and a choice's `:` takes a space on each side".to_string(),
            "Write `true ? 10 : 20`.".to_string(),
            Some((span(2, 21, 2, 26), "10 : 20".to_string()))
        )
    );
    assert_eq!(
        said("true ? 25:99"),
        (
            "choice.colon_spaces",
            span(2, 21, 2, 26),
            "`25:99` reads as a time of day, and a choice's `:` takes a space on each side".to_string(),
            "Write `true ? 25 : 99`.".to_string(),
            Some((span(2, 21, 2, 26), "25 : 99".to_string()))
        )
    );
    // Over two lines, the fix names only the value and its `:`.
    let parsed = read_placed("component App\n  derive x = (true\n    ? 10:20)\n");
    let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected, got {:#?}", parsed.refusals) };
    assert_eq!((refusal.id, refusal.at, refusal.fix.as_str()), ("choice.colon_spaces", span(3, 7, 3, 12), "Write `10 : 20`, with a space on each side of the `:`."));
    assert_eq!(said("25:99").0, "time_of_day.form");
    assert_eq!(said("true ? 25:99 : 1").0, "time_of_day.form");
    assert_eq!(said("true ? 25:99 + 1 : 2").0, "time_of_day.form");
    assert!(read_placed("component App\n  derive x = true ? 1:2\n").refusals.is_empty(), "`1:2` is no time of day");
    assert!(read_placed("component App\n  derive x = true ? 10 : 20\n").refusals.is_empty());
}

/// An `if` value holding many `if` values side by side is given one edit
/// that writes each of them with `?` and `:`, every place found in one
/// walk of the line.
#[test]
fn a_value_written_with_if_then_else_holding_thousands_of_others_is_rewritten_whole() {
    let many = 3000;
    let inner = vec!["if true then 1 else 2"; many].join(", ");
    let source = format!("component App\n  derive x = if true then [{inner}] else []\n");
    let parsed = read_placed(&source);
    let [refusal] = parsed.refusals.as_slice() else { panic!("one refusal expected, got {}", parsed.refusals.len()) };
    assert_eq!(refusal.id, "value.if_then");
    let edit = refusal.write.as_ref().expect("an edit");
    assert_eq!(edit.text, format!("true ? [{}] : []", vec!["true ? 1 : 2"; many].join(", ")));
}
