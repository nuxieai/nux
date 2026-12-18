//! Refusal checks for the `router` family.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

#[allow(unused_imports)]
use primer_compile::checked::{FaceDecl, ImageFit, Picture, ViewNode};
#[allow(unused_imports)]
use primer_compile::refusals::{self, Refusal};
#[allow(unused_imports)]
use primer_compile::syntax::{Pos, Span};
#[allow(unused_imports)]
use primer_compile::{Asset, AssetKind, Drawing, Header, check, check_in, emit};
#[allow(unused_imports)]
use support::refusals::*;
/// A table program of three pages pushed one over another, `intro`,
/// `steps` and `goal`, then a sheet `paywall` over them, which may push
/// `terms` inside it. `{terms_row}` is the row of `terms`, `{goal_row}`
/// the row of `goal`, and `{more}` any component a case adds.
const SWIPE_ROWS: &str = r#"routes nav
  intro "/intro"
  steps "/steps"
  goal "/goal"
  paywall "/paywall"
  terms "/terms"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("intro"))

  action next_steps
    nav = push(nav, path("steps"))

  action next_goal
    nav = push(nav, path("goal"))

  action offer
    nav = push(nav, path("paywall"))

  action open_terms
    nav = push(nav, path("terms"))

  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "intro"
        Page(title="Intro", next=next_steps)
      if e.name == "steps"
        Page(title="Steps", next=next_goal)
      if e.name == "goal"
{goal_row}
      if e.name == "paywall"
        Paywall(terms=open_terms, close=close)  presentation="sheet" swipe="close"
      if e.name == "terms"
{terms_row}

component Page
  props
    title: string
    next: action

  view
    column
      text title
      button id="next" press=next
        text "Next"

component Paywall
  props
    terms: action
    close: action

  view
    column
      button id="terms" press=terms
        text "Terms"
      button id="close" press=close
        text "Close"

component Terms
  props
    close: action

  view
    column
      text "The terms"
      button id="done" press=close
        text "Done"
{more}"#;

/// [`SWIPE_ROWS`] with its rows of `goal` and `terms`, and `more`.
fn swipe_rows(goal_row: &str, terms_row: &str, more: &str) -> String {
    SWIPE_ROWS.replace("{goal_row}", goal_row).replace("{terms_row}", terms_row).replace("{more}", more)
}

/// `swipe=` is checked against the row's own component only: a sheet's
/// against the sheet's page, a push's against the pushed page. Three
/// pages pushed and then a paywall sheet compile, and so does a page
/// pushed inside the sheet without the sheet's control: a swipe down over
/// it closes the sheet. A push row may say nothing, `swipe=none`, or name
/// a control its component has; one naming a control its component lacks
/// is refused (`swipe.unknown_control`), with the controls it has. A
/// cover's row says no swipe (`swipe.place`).
#[test]
fn a_swipe_s_control_is_checked_on_the_row_s_own_component() {
    let goal = "        Page(title=\"Goal\", next=offer)";
    let terms = "        Terms(close=close)";
    let clean_cases = [
        swipe_rows(goal, terms, ""),
        swipe_rows(goal, "        Terms(close=close)  swipe=none", ""),
        swipe_rows(goal, "        Terms(close=close)  swipe=\"done\"", ""),
        swipe_rows(goal, "        Terms(close=close)  presentation=\"push\" swipe=\"done\"", ""),
    ];
    for source in &clean_cases {
        assert!(check(&[("main.pr", source)], "main").is_ok(), "{source}\n{:#?}", refusals_of(&[("main.pr", source)]));
    }
    let lacking = swipe_rows(goal, "        Terms(close=close)  swipe=\"back\"", "");
    refused(&lacking, "swipe.unknown_control", "\"back\"");
    let found = refusals_of(&[("main.pr", &lacking)]);
    assert!(found.iter().all(|refusal| refusal.fix.contains("`Terms` has these controls: `done`.")), "{found:#?}");
    let covered = swipe_rows(goal, "        Terms(close=close)  presentation=\"cover\" swipe=\"done\"", "");
    refused(&covered, "swipe.place", "swipe=\"done\"");
}

/// A row of the stack may be `"fade"`, `"none"` or `"move"`: `terms`
/// drawn inside the sheet's page, and `goal` inside the
/// page of `steps`, check clean. Such a row is inside the page beneath it,
/// whose row says the swipe, so `swipe=` on it is refused
/// (`swipe.place`), and so is `detent=`, which only a sheet's row says
/// (`detent.place`).
#[test]
fn a_fade_or_none_row_is_drawn_inside_the_page_beneath_it() {
    let goal = "        Page(title=\"Goal\", next=offer)";
    let clean_cases = [
        swipe_rows(goal, "        Terms(close=close)  presentation=\"fade\"", ""),
        swipe_rows(goal, "        Terms(close=close)  presentation=\"none\"", ""),
        swipe_rows(goal, "        Terms(close=close)  presentation=\"move\"", ""),
        swipe_rows("        Page(title=\"Goal\", next=offer)  presentation=\"fade\"", "        Terms(close=close)", ""),
        swipe_rows("        Page(title=\"Goal\", next=offer)  presentation=\"none\"", "        Terms(close=close)", ""),
    ];
    for source in &clean_cases {
        assert!(check(&[("main.pr", source)], "main").is_ok(), "{source}\n{:#?}", refusals_of(&[("main.pr", source)]));
    }
    let swiped = swipe_rows(goal, "        Terms(close=close)  presentation=\"fade\" swipe=\"done\"", "");
    refused(&swiped, "swipe.place", "swipe=\"done\"");
    let swiped_none = swipe_rows(goal, "        Terms(close=close)  presentation=\"none\" swipe=none", "");
    refused(&swiped_none, "swipe.place", "swipe=none");
    let rested = swipe_rows(goal, "        Terms(close=close)  presentation=\"none\" detent=\"medium\"", "");
    refused(&rested, "detent.place", "detent=\"medium\"");
    let moved = swipe_rows(goal, "        Terms(close=close)  presentation=\"move\" swipe=\"done\"", "");
    refused(&moved, "swipe.place", "swipe=\"done\"");
    let moved_rested = swipe_rows(goal, "        Terms(close=close)  presentation=\"move\" detent=\"medium\"", "");
    refused(&moved_rested, "detent.place", "detent=\"medium\"");
}

/// A row takes the words of `presentation=` and `detent=` in quotes. One
/// of them written bare that names nothing, `none` among them, is
/// refused with the edit that quotes it; a word that is none of them is
/// refused, with the one spelled near it as the edit when there is one;
/// one that names a state is that state, and the fix says to quote it. A
/// sheet's height is also a number of points, written bare, and a
/// percent, quoted; a percent or `fit-content` written bare is quoted by
/// the edit.
#[test]
fn a_row_takes_its_words_in_quotes() {
    let paywall = "Paywall(terms=open_terms, close=close)  presentation=\"sheet\" swipe=\"close\"";
    let with = |words: &str| swipe_rows("        Page(title=\"Goal\", next=offer)", "        Terms(close=close)", "").replace(paywall, &format!("Paywall(terms=open_terms, close=close)  {words}"));
    let edit_of = |source: &str| {
        let found = refusals_of(&[("main.pr", source)]);
        assert_eq!(found.len(), 1, "{source}\n{found:#?}");
        (found[0].id, found[0].write.as_ref().map(|edit| edit.text.clone()))
    };
    let quoted = |text: &str| Some(text.to_string());
    for (words, id, edit) in [
        ("presentation=sheet swipe=\"close\"", "value.unquoted", quoted("\"sheet\"")),
        ("presentation=cover", "value.unquoted", quoted("\"cover\"")),
        ("presentation=none", "value.unquoted", quoted("\"none\"")),
        ("presentation=shet swipe=\"close\"", "enum.not_member", quoted("\"sheet\"")),
        ("presentation=\"modal\" swipe=\"close\"", "enum.not_member", None),
        ("presentation=modal swipe=\"close\"", "enum.not_member", None),
        ("presentation=\"sheet\" swipe=\"close\" detent=medium", "value.unquoted", quoted("\"medium\"")),
        ("presentation=\"sheet\" swipe=\"close\" detent=50%", "value.unquoted", quoted("\"50%\"")),
        ("presentation=\"sheet\" swipe=\"close\" detent=fit-content", "value.unquoted", quoted("\"fit-content\"")),
        ("presentation=\"sheet\" swipe=\"close\" detent=\"medium tall\"", "enum.not_member", None),
    ] {
        assert_eq!(edit_of(&with(words)), (id, edit), "{words}");
    }
    for words in [
        "presentation=\"sheet\" swipe=\"close\" detent=300",
        "presentation=\"sheet\" swipe=\"close\" detent=\"medium 50%\"",
        "presentation=\"sheet\" swipe=\"close\" detent=\"fit-content\"",
    ] {
        let source = with(words);
        assert!(check(&[("main.pr", &source)], "main").is_ok(), "{source}\n{:#?}", refusals_of(&[("main.pr", &source)]));
    }
    // A word that names a state is the state.
    let named = with("presentation=sheet swipe=\"close\"").replacen("  action close\n", "  state sheet = true\n\n  action close\n", 1);
    let found = refusals_of(&[("main.pr", &named)]);
    assert_eq!(found.iter().map(|refusal| (refusal.id, refusal.write.is_some())).collect::<Vec<_>>(), [("type.mismatch", false)], "{found:#?}");
    let says = "`presentation` takes one of \"push\", \"sheet\", \"cover\", \"fade\", \"none\" and \"move\", and `sheet` is the state `sheet`, a `boolean`";
    assert_eq!((found[0].message.as_str(), found[0].fix.as_str()), (says, "To give the word, quote it: `presentation=\"sheet\"`."), "{found:#?}");
}

/// Two entries, or two `params`, compared with `==` or `!=`, directly or
/// inside a list, in an action, a derive or a row, are refused at the
/// comparison (`entry.compared`); `top(nav)` compared with `none`, and
/// what identifies an entry compared, check clean.
#[test]
fn an_entry_is_compared_by_what_identifies_it() {
    let clean_cases = [
        "    seen = (top(nav) == none ? \"none\" : \"some\")\n",
        "    seen = (match top(nav) { case some(t) => t.id == t.id ? \"same\" : \"other\", case none => \"none\" })\n",
    ];
    for lines in clean_cases {
        let source = entry_read("", lines, "\"x\"");
        assert!(check(&[("main.pr", &source)], "main").is_ok(), "{source}");
    }
    let refused_cases: [(&str, &str, &str, &str); 5] = [
        ("", "    seen = (top(nav) == top(nav) ? \"same\" : \"other\")\n", "\"x\"", "top(nav) == top(nav)"),
        ("", "    seen = (match top(nav) { case some(t) => t.params != t.params ? \"other\" : \"same\", case none => \"none\" })\n", "\"x\"", "t.params != t.params"),
        ("\n  derive same = [top(nav)] == [none]\n", "", "\"x\"", "[top(nav)] == [none]"),
        ("", "", "(some(e) == top(nav) ? \"top\" : \"under\")", "some(e) == top(nav)"),
        ("", "", "(e.params != e.params ? \"a\" : \"b\")", "e.params != e.params"),
    ];
    for (members, lines, label, needle) in refused_cases {
        refused(&entry_read(members, lines, label), "entry.compared", needle);
    }
}

/// A table program whose `Page` has a prop of type `action` named like a
/// function of the router, `{prop}`, and runs `{line}` in an action of
/// its own.
const PROP_NAMED: &str = r#"routes nav
  a "/a"

event client started()

component App
  on started
    begin

  action begin
    nav = push(nav, path("a"))

  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      Page({prop}=close)

component Page
  props
    {prop}: action

  action shut
{line}
  view
    column
      button id="close" press=shut
        text "Close"
"#;

/// A prop of type `action` named like a function of the router is what a
/// call of that name in its component resolves to, as an author's own
/// function or action is: run as a line it checks clean, and a call that
/// does not fit it is refused exactly as the same call of a prop of
/// another name of the same length, never as the router's.
#[test]
fn an_action_prop_is_what_its_name_calls() {
    let program = |prop: &str, line: &str| PROP_NAMED.replace("{prop}", prop).replace("{line}", line);
    let source = program("empty", "    empty\n");
    assert!(check(&[("main.pr", &source)], "main").is_ok(), "{source}");
    let places = |source: &str| {
        let mut found: Vec<(&str, u32, u32)> =
            refusals_of(&[("main.pr", source)]).into_iter().map(|refusal| (refusal.id, refusal.at.start.line, refusal.at.start.column)).collect();
        found.sort();
        found
    };
    let wrong = [("empty", "blank", "    empty(nav)\n", "    blank(nav)\n"), ("push", "pish", "    push(nav)\n", "    pish(nav)\n")];
    for (own, other, line, other_line) in wrong {
        let (source, other) = (program(own, line), program(other, other_line));
        let (got, want) = (places(&source), places(&other));
        assert!(!got.is_empty(), "{own}: refused\n{source}");
        assert!(got.iter().all(|(id, _, _)| !id.starts_with("router.")), "{own}: {got:?}");
        assert_eq!(got, want, "{own}: refused as the same call of another prop is\n{source}");
    }
}

/// A table program whose page reads `{read}` where the root's router is
/// out of reach.
const ROUTER_OUT_OF_REACH: &str = r#"event client started()

{fn}routes nav
  a "/a"

component App
  on started
    begin

  action begin
    nav = push(nav, path("a"))

  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      Page(close=close)

component Page
  props
    close: action

  state seen = 0

  action look
    seen = {action}

  view
    column
      text {text} id="depth"
      button id="close" press=close
        text "Close"
"#;

/// `top(nav)` and `depth(nav)` read the router, a state of the root, so
/// where a state of the root is out of reach (a component's own binding
/// and action, a function's body) the router's name is refused as any
/// name out of reach is (`name.unknown`), at the name.
#[test]
fn the_router_is_read_only_where_the_root_s_state_is_in_reach() {
    let program = |function: &str, action: &str, text: &str| {
        ROUTER_OUT_OF_REACH.replace("{fn}", function).replace("{action}", action).replace("{text}", text)
    };
    refused(&program("", "1", "`${depth(nav) + 1}`"), "name.unknown", "nav) + 1");
    refused(&program("", "1", "`${match top(nav) { case some(t) => t.name, case none => \"\" }}`"), "name.unknown", "nav) {");
    refused(&program("", "depth(nav) + 1", "\"Page\""), "name.unknown", "nav) + 1");
    refused(&program("fn deep(): boolean = depth(nav) > 1\n\n", "1", "\"Page\""), "name.unknown", "nav) > 1");
    let right = program("", "1", "\"Page\"");
    assert!(check(&[("main.pr", &right)], "main").is_ok(), "{right}");
}

/// A table program in which `{name}`, spelled as the router is or not,
/// names something other than the router. Each hole is filled by a case:
/// `{fn}` at the top, `{action}` among the root's actions, `{fill}` on the
/// root's row, and `{props}`, `{derive}`, `{local}` and `{rows}` in a
/// component's props, derives, action and view, and `{badge}` after it.
const ROUTER_SHADOWED: &str = r#"event client started()

{fn}routes nav
  a "/a"

component App
  on started
    begin

  state count = 0

  action begin
    nav = push(nav, path("a"))

  action close
    nav = back(nav)
{action}
  view
    for e in stack(nav) key=e.id
      Page(close=close{fill})

component Page
  props
    close: action
{props}{derive}
  state seen = 0

  action look
{local}
  view
    column
      button id="close" press=close
        text "Close"
{rows}{badge}"#;

/// The holes of [`ROUTER_SHADOWED`], and what each holds when a case
/// leaves it.
const SHADOW_HOLES: [(&str, &str); 8] =
    [("{fn}", ""), ("{action}", ""), ("{fill}", ""), ("{props}", ""), ("{derive}", ""), ("{local}", "    seen = 1\n"), ("{rows}", ""), ("{badge}", "")];

/// A component that shows the text it is handed, and the list a `for`
/// over it reads.
const BADGE: &str = "\ncomponent Badge\n  props\n    label: string\n\n  view\n    text label\n";

const ALL: &str = "\n  derive all = [1, 2]\n";

/// Only the root's router state is the router: a function's parameter,
/// an action's parameter, a `for`'s item, a prop, or a local that has the
/// router's name is some other value, and `top`, `depth` and a change on
/// a line of its own handed it are refused as they are handed any other
/// value: the same program with the name spelled `num` gives the same
/// refusals, at the same places. A change on a line of its own is a
/// router's change stored nowhere, whatever it is handed.
#[test]
fn a_name_of_the_router_s_spelling_that_is_something_else_is_no_router() {
    let program = |name: &str, fill: &[(&str, &str)]| {
        let mut source = ROUTER_SHADOWED.to_string();
        for (hole, left) in SHADOW_HOLES {
            let text = fill.iter().find(|(at, _)| *at == hole).map_or(left, |(_, text)| *text);
            source = source.replace(hole, text);
        }
        source.replace("{name}", name)
    };
    let cases: [(&str, &[(&str, &str)], &str, &str); 7] = [
        ("a function's parameter", &[("{fn}", "fn size({name}: number): number = depth({name}) + 1\n\n")], "router.value", "nav) + 1"),
        ("an action's parameter", &[("{action}", "\n  action size({name}: number)\n    count = depth({name}) + 1\n")], "router.value", "nav) + 1"),
        (
            "an action's parameter read by `top`",
            &[("{action}", "\n  action size({name}: number)\n    count = top({name}) == none ? 0 : 1\n")],
            "router.value",
            "nav) == none",
        ),
        (
            "a `for`'s item",
            &[("{derive}", ALL), ("{rows}", "      for {name} in all key={name}\n        Badge(label=`${depth({name})}`)\n"), ("{badge}", BADGE)],
            "router.value",
            "nav)}`",
        ),
        (
            "a prop",
            &[("{fill}", ", {name}=1"), ("{props}", "    {name}: number\n"), ("{rows}", "      text `${depth({name})}` id=\"depth\"\n")],
            "router.value",
            "nav)}`",
        ),
        ("a local", &[("{local}", "    let {name} = 1\n    seen = depth({name}) + 1\n")], "router.value", "nav) + 1"),
        ("a change on a line of its own", &[("{action}", "\n  action size({name}: number)\n    replace({name}, path(\"a\"))\n")], "router.line", "replace(nav"),
    ];
    let places = |source: &str| {
        let mut found: Vec<(&str, u32, u32)> =
            refusals_of(&[("main.pr", source)]).into_iter().map(|refusal| (refusal.id, refusal.at.start.line, refusal.at.start.column)).collect();
        found.sort();
        found
    };
    for (what, fill, id, needle) in cases {
        let shadowed = program("nav", fill);
        let (got, want) = (places(&shadowed), places(&program("num", fill)));
        assert_eq!(got, want, "{what}: the router's spelling is refused as any other name is\n{shadowed}");
        refused(&shadowed, id, needle);
    }
    let right = program("nav", &[]);
    assert!(check(&[("main.pr", &right)], "main").is_ok(), "{right}");
}

/// A table program in which `{fn}` and `{action}` may declare a function
/// or an action named like a function of the router, `{lines}` begin an
/// action of the root, and `{push}`, `{path}` and `{stack}` are the names
/// its change and its root's view call.
const AUTHORED: &str = r#"event client started()

{fn}routes nav
  a "/a"

component App
  on started
    begin

  state count = 0
{action}
  action begin
{lines}    nav = {push}(nav, {path}("a"))

  action close
    nav = back(nav)

  view
    for e in {stack}(nav) key=e.id
      Page(close=close)

component Page
  props
    close: action

  view
    column
      button id="close" press=close
        text "Close"
"#;

/// The holes of [`AUTHORED`], and what each holds when a case leaves it.
const AUTHORED_HOLES: [(&str, &str); 6] = [("{fn}", ""), ("{action}", ""), ("{lines}", ""), ("{push}", "push"), ("{path}", "path"), ("{stack}", "stack")];

/// An author's own function or action named like a function of the
/// router is what a call of that name resolves to: the router's function
/// is not reached where it is in reach. A call that fits it checks clean.
/// A call that does not is refused exactly as the same call of a function
/// or an action with another name of the same length is, at the same
/// places, and never as the router's.
#[test]
fn an_author_s_own_function_is_what_its_name_calls() {
    let program = |fill: &[(&str, &str)]| {
        let mut source = AUTHORED.to_string();
        for (hole, left) in AUTHORED_HOLES {
            let text = fill.iter().find(|(at, _)| *at == hole).map_or(left, |(_, text)| *text);
            source = source.replace(hole, text);
        }
        source
    };
    let none_declared = program(&[]);
    assert!(check(&[("main.pr", &none_declared)], "main").is_ok(), "{none_declared}");
    let top = "fn top(x: number): number = x + 1\n\n";
    let tip = "fn tip(x: number): number = x + 1\n\n";
    let empty = "\n  action empty\n    count = 0\n";
    let blank = "\n  action blank\n    count = 0\n";
    let fits: [(&str, &[(&str, &str)]); 3] = [
        ("`top(3)` of the author's `top`", &[("{fn}", top), ("{lines}", "    count = top(3)\n")]),
        ("`depth(3)` of the author's `depth`", &[("{fn}", "fn depth(x: number): number = x\n\n"), ("{lines}", "    count = depth(3)\n")]),
        ("the author's `empty` run as a line", &[("{action}", empty), ("{lines}", "    empty\n")]),
    ];
    for (what, fill) in fits {
        let source = program(fill);
        assert!(check(&[("main.pr", &source)], "main").is_ok(), "{what}\n{source}");
    }
    let places = |source: &str| {
        let mut found: Vec<(&str, u32, u32)> =
            refusals_of(&[("main.pr", source)]).into_iter().map(|refusal| (refusal.id, refusal.at.start.line, refusal.at.start.column)).collect();
        found.sort();
        found
    };
    let wrong: [(&str, &[(&str, &str)], &[(&str, &str)]); 6] = [
        ("`top(nav)`", &[("{fn}", top), ("{lines}", "    count = top(nav)\n")], &[("{fn}", tip), ("{lines}", "    count = tip(nav)\n")]),
        ("`top(\"x\")`", &[("{fn}", top), ("{lines}", "    count = top(\"x\")\n")], &[("{fn}", tip), ("{lines}", "    count = tip(\"x\")\n")]),
        ("`empty(nav)` on a line", &[("{action}", empty), ("{lines}", "    empty(nav)\n")], &[("{action}", blank), ("{lines}", "    blank(nav)\n")]),
        ("the router assigned from the author's `push`", &[("{fn}", "fn push(x: number): number = x\n\n")], &[("{fn}", "fn pish(x: number): number = x\n\n"), ("{push}", "pish")]),
        ("a place from the author's `path`", &[("{fn}", "fn path(x: string): string = x\n\n")], &[("{fn}", "fn pith(x: string): string = x\n\n"), ("{path}", "pith")]),
        ("the root's `for` over the author's `stack`", &[("{fn}", "fn stack(x: number): number = x\n\n")], &[("{fn}", "fn stick(x: number): number = x\n\n"), ("{stack}", "stick")]),
    ];
    for (what, own, other) in wrong {
        let (source, other) = (program(own), program(other));
        let (got, want) = (places(&source), places(&other));
        assert!(!got.is_empty(), "{what}: refused\n{source}");
        assert_eq!(got, want, "{what}: refused as the same call of another name is\n{source}");
    }
}

/// A table program whose root may declare `{fn}` and `{action}`, runs
/// `{lines}` when it begins, and whose `Page` takes the prop `{prop}`.
const ROUTER_NAMED: &str = r#"event client started()

{fn}routes nav
  a "/a"

component App
  on started
    begin

  state count = 0
{action}
  action begin
{lines}    nav = push(nav, path("a"))

  action close
    nav = empty(nav)

  view
    for e in stack(nav) key=e.id
      Page(close=close{fill})

component Page
  props
    close: action
{prop}
  action shut
{shut}
  view
    column
      button id="close" press=shut
        text "Close"
"#;

/// In a table program `go`, `back` and `replace` are functions of the
/// router, as `push` is: a function, an action or a prop of type `action`
/// declared with one of those names is the author's own, and what a call
/// of that name in its reach runs. Without a table each is any other name,
/// and declaring it is clean.
#[test]
fn go_back_and_replace_are_the_author_s_in_a_table_program() {
    for name in ["go", "back", "replace"] {
        let holes = |fill: &[(&str, String)]| {
            let mut source = ROUTER_NAMED.to_string();
            for hole in ["{fn}", "{action}", "{lines}", "{fill}", "{prop}"] {
                let text = fill.iter().find(|(at, _)| *at == hole).map_or(String::new(), |(_, text)| text.clone());
                source = source.replace(hole, &text);
            }
            let shut = fill.iter().find(|(at, _)| *at == "{shut}").map_or("    close\n".to_string(), |(_, text)| text.clone());
            source.replace("{shut}", &shut)
        };
        let cases = [
            ("a function", holes(&[("{fn}", format!("fn {name}(x: number): number = x + 1\n\n")), ("{lines}", format!("    count = {name}(3)\n"))])),
            ("an action", holes(&[("{action}", format!("\n  action {name}\n    count = 1\n")), ("{lines}", format!("    {name}\n"))])),
            (
                "a prop of type `action`",
                holes(&[("{fill}", format!(", {name}=close")), ("{prop}", format!("    {name}: action\n")), ("{shut}", format!("    {name}\n"))]),
            ),
        ];
        for (what, source) in cases {
            clean_router(&source, &format!("{what} named `{name}`"));
        }
        let without_table = [
            format!("fn {name}(x: number): number = x\ncomponent App\n"),
            format!("component App\n  action {name}\n    exit\n"),
            format!("component App\n  props\n    {name}: action\n"),
        ];
        for source in without_table {
            clean(&[("main.pr", &source)]);
        }
    }
}

/// A table program whose `begin` runs `line`, the root's view drawing
/// the stack, with `tests` as its test file when given.
fn with_table(line: &str) -> String {
    format!(
        "routes nav\n  home \"/home\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    {line}\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n"
    )
}

/// The same program with no table and no view.
fn without_table(line: &str) -> String {
    format!("event client started()\n\ncomponent App\n  state n = 0\n  on started\n    begin\n  action begin\n    {line}\n\ncomponent Home\n")
}

/// The refusals of `main` and its test file `tests`.
fn tested_refusals(main: &str, tests: &str) -> Vec<Refusal> {
    refusals_of(&[("main.pr", main), ("main.test.pr", tests)])
}

/// Each line of the old routing form gets what a new author typing the
/// same text would get, with a table and without one: nothing says the
/// form it was, and nothing reads it as that form.
#[test]
fn an_old_routing_line_gets_what_a_new_author_typing_it_gets() {
    let unnamed = "`routes` takes the router's name: `routes nav`, then a row for each route beneath it.";
    // `routes` alone inside the root, rows and their words beneath it.
    let inside = "event client started()\n\ncomponent App\n  routes\n    home  Home sheet\n  on started\n    begin\n  action begin\n    exit\n\ncomponent Home\n";
    let refusals = refusals_of(&[("main.pr", inside)]);
    assert!(refusals.iter().any(|refusal| refusal.id == "syntax.expected" && refusal.message == unnamed && refusal.at.start.line == 4), "{refusals:#?}");
    // `routes` alone at the top.
    let top = "routes\n  home \"/home\"\n\ncomponent App\n  state n = 0\n";
    let refusals = refusals_of(&[("main.pr", top)]);
    assert!(refusals.iter().any(|refusal| refusal.id == "syntax.expected" && refusal.message == unnamed && refusal.at.start.line == 1), "{refusals:#?}");
    // Requests of the old form, as lines: `router.line` with a table, a
    // name nothing in reach has without one.
    for (line, fix) in [
        ("go(home)", "Store what it gives: `nav = go(nav, path(\"home\"))`."),
        ("back", "Store what it gives: `nav = back(nav)`."),
        ("back(nav)", "Store what it gives: `nav = back(nav)`."),
        ("replace(\"/home\")", "Store what it gives: `nav = replace(nav, path(\"home\"))`."),
        ("go(home, replace)", "Store what it gives: `nav = go(nav, path(\"home\"))`."),
    ] {
        let refusals = refusals_of(&[("main.pr", &with_table(line))]);
        let [refusal] = refusals.as_slice() else { panic!("{line}: {refusals:#?}") };
        assert_eq!((refusal.id, refusal.fix.as_str()), ("router.line", fix), "{line}");
        let refusals = refusals_of(&[("main.pr", &without_table(line))]);
        assert!(!refusals.is_empty() && refusals.iter().all(|refusal| refusal.id == "name.unknown"), "{line}: {refusals:#?}");
    }
    // A change handed a change of the router is stored as it is written:
    // the fix keeps `empty(nav)`, which a `push(nav, …)` would drop.
    let refusals = refusals_of(&[("main.pr", &with_table("push(empty(nav), path(\"home\"))"))]);
    let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
    assert_eq!((refusal.id, refusal.fix.as_str()), ("router.line", "Store what it gives: `nav = push(empty(nav), path(\"home\"))`."));
    clean(&[("main.pr", &with_table("nav = push(empty(nav), path(\"home\"))"))]);
    // `dismiss` is a name nothing in reach has, with a table and without.
    for program in [with_table("dismiss(\"done\")"), without_table("dismiss(\"done\")")] {
        let refusals = refusals_of(&[("main.pr", &program)]);
        let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
        assert_eq!(refusal.id, "name.unknown");
        assert!(refusal.message.starts_with("nothing in reach is named `dismiss`"), "{refusal:#?}");
    }
    // A root's `view` draws the stack: clean with a table, refused without.
    clean(&[("main.pr", &with_table("exit"))]);
    let viewed = "event client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    exit\n  view\n    text \"Hi\"\n";
    let refusals = refusals_of(&[("main.pr", viewed)]);
    assert!(refusals.iter().map(|refusal| refusal.id).eq(["root.view_without_routes"]), "{refusals:#?}");
    // `expect route` names a row of the table: one it has not is
    // `path.unknown`, with the rows to write or, with no table, the table
    // to add. `expect route none` is clean either way.
    let expects = |route: &str| format!("test \"it opens\"\n  event started\n  expect route {route}\n");
    let refusals = tested_refusals(&with_table("nav = push(nav, path(\"home\"))"), &expects("hom"));
    let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
    assert_eq!((refusal.id, refusal.fix.as_str()), ("path.unknown", "Write one of: `home`; or add a row for it to `routes`."));
    let refusals = tested_refusals(&without_table("n = 1"), &expects("home"));
    let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
    assert_eq!((refusal.id, refusal.fix.as_str()), ("path.unknown", "Add `routes` at the top of the root's file, with a row named `home`."));
    for main in [with_table("exit"), without_table("exit")] {
        clean(&[("main.pr", &main), ("main.test.pr", &expects("none"))]);
    }
    // `expect state` of a route: the route is no state, with a table; a
    // name nothing has, without one.
    let state_of = "test \"it opens\"\n  event started\n  expect state home == 1\n";
    let refusals = tested_refusals(&with_table("exit"), state_of);
    assert!(refusals.iter().map(|refusal| refusal.id).eq(["name.wrong_role"]), "{refusals:#?}");
    let refusals = tested_refusals(&without_table("exit"), state_of);
    assert!(refusals.iter().map(|refusal| refusal.id).eq(["name.unknown"]), "{refusals:#?}");
    // A state named `go` and an action named `back` are the author's.
    for program in [with_table("back"), without_table("back")] {
        let program = program.replace("  action begin\n", "  state go = 1\n  action back\n    go = 2\n  action begin\n");
        clean(&[("main.pr", &program)]);
    }
}

/// The code a refusal's message or fix shows checks clean where it says
/// to write it: `line.not_a_call`'s `nav = back(nav)` and `finish()`, and
/// `router.line`'s `nav = push(nav, path("paywall"))`.
#[test]
fn the_code_the_router_s_refusals_show_checks_clean() {
    clean(&[("main.pr", &with_table("nav = back(nav)"))]);
    clean(&[("main.pr", &with_table("finish()").replace("  action begin\n", "  action finish\n    exit\n  action begin\n"))]);
    let paywall = with_table("nav = push(nav, path(\"paywall\"))").replace("  home \"/home\"\n", "  home \"/home\"\n  paywall \"/paywall\"\n");
    clean(&[("main.pr", &paywall.replace("      Home\n", "      if e.name == \"home\"\n        Home\n      if e.name == \"paywall\"\n        Home\n"))]);
}

/// An action read as a value is told the two places an action is written:
/// a line of an action, and a prop a row of the stack hands it to.
#[test]
fn an_action_read_as_a_value_is_told_where_an_action_is_written() {
    let source = with_table("exit").replace("  action begin\n", "  derive d = begin\n  action begin\n");
    let refusals = refusals_of(&[("main.pr", &source)]);
    let [refusal] = refusals.as_slice() else { panic!("{refusals:#?}") };
    assert_eq!(
        (refusal.id, refusal.message.as_str()),
        ("name.wrong_role", "`begin` is an action: a line of an action runs it, or a stack's row hands it to a prop")
    );
}

/// `source`, a table program, checks clean.
fn clean_router(source: &str, what: &str) {
    if let Err(refused) = check(&[("main.pr", source)], "main") {
        panic!("{what}: checks clean\n{source}\n{refused:#?}");
    }
}

/// `path` takes its route in order like its values: a name written on the
/// route is refused where it stands, not read as if it were not there.
#[test]
fn path_takes_its_route_in_order_not_by_name() {
    let source = r#"routes nav
  home "/home"
  detail "/detail/:id"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(route="detail", "a1"))
  action close
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Card(title="Hi", close=close)  presentation="sheet" swipe="close"
      if e.name == "detail"
        Card(title=e.params.id, close=close)

component Card
  props
    title: string
    close: action
  view
    column
      text title
      button id="close" press=close
        text "Close"
"#;
    refused(source, "call.arguments", "route=");
    clean_router(&source.replace("route=", ""), "the route in order");
}

/// A table program whose root's view is `{view}`, the rows of the stack
/// written at the depth `{view}` puts them.
const ROOT_VIEW: &str = r#"routes nav
  home "/home"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action close
    nav = back(nav)
  view
{view}
component Card
  props
    close: action
  view
    column
      button id="close" press=close
        text "Close"
"#;

/// [`ROOT_VIEW`] with its view's lines `lines`.
fn root_view(lines: &str) -> String {
    ROOT_VIEW.replace("{view}", lines)
}

/// The `for` over the stack and its row, indented `depth` levels under
/// `view`.
fn stack_lines(depth: usize) -> String {
    let pad = "  ".repeat(depth + 1);
    format!("{pad}for e in stack(nav) key=e.id\n{pad}  Card(close=close)  presentation=\"sheet\" swipe=\"close\"\n")
}

/// The one refusal of `source`: its id, where it starts, and its fix.
fn only_refusal(source: &str) -> Refusal {
    let refusals = refusals_of(&[("main.pr", source)]);
    let [refusal] = refusals.as_slice() else { panic!("one refusal:\n{source}\n{refusals:#?}") };
    refusal.clone()
}

/// The root's view of a table program is the `for` over the stack, with
/// nothing around it. That checks clean. An element around the `for`,
/// bare, with attributes or two deep, is one `stack.place` at the `for`,
/// whose fix names the element holding it, and nothing is said about
/// the element's attributes. A line beside the `for` is `root.draws` at
/// that line; no `for` is `stack.not_listed`, whose fix names the router;
/// a second `for` is `stack.twice` at the second, whose fix writes the
/// line of the table's first route with the first `for`'s item.
#[test]
fn the_root_s_view_is_the_for_over_the_stack() {
    let alone = root_view(&stack_lines(1));
    clean_router(&alone, "the `for` alone under `view`");

    let held = |holders: &[&str]| {
        let mut lines = String::new();
        for (depth, holder) in holders.iter().enumerate() {
            lines.push_str(&format!("{}{holder}\n", "  ".repeat(depth + 2)));
        }
        lines.push_str(&stack_lines(holders.len() + 1));
        root_view(&lines)
    };
    let behind = [
        (held(&["column"]), "column"),
        (held(&["box width=\"100%\" height=\"100%\" padding=16"]), "box"),
        (held(&["column gap=8", "box width=\"100%\""]), "box"),
    ];
    for (source, holder) in &behind {
        let refusal = only_refusal(source);
        let (line, column) = place(source, "for e", 0);
        assert!(refusal.id == "stack.place" && refusal.at.start.line == line && refusal.at.start.column == column, "{source}\n{refusal:#?}");
        let fix = format!("Write the `for` straight under `view`, and move the `{holder}`'s layout into the component each row shows.");
        assert_eq!(refusal.fix, fix, "{source}");
    }

    let beside = root_view(&format!("    text \"Hi\"\n{}", stack_lines(1)));
    let refusal = only_refusal(&beside);
    let (line, column) = place(&beside, "text \"Hi\"", 0);
    assert!(refusal.id == "root.draws" && refusal.at.start.line == line && refusal.at.start.column == column, "{refusal:#?}");

    let none = root_view("    text \"Hi\"\n").replace("  view\n    text \"Hi\"\n", "");
    let refusal = only_refusal(&none);
    let (line, column) = place(&none, "App", 0);
    assert!(refusal.id == "stack.not_listed" && refusal.at.start.line == line && refusal.at.start.column == column, "{refusal:#?}");
    assert_eq!(refusal.fix, "Write, as the root's view, `for e in stack(nav) key=e.id` with the component for each route beneath it.");

    let twice = root_view(&format!("{}{}", stack_lines(1), stack_lines(1).replace("for e", "for f").replace("e.id", "f.id")));
    let refusal = only_refusal(&twice);
    let (line, column) = place(&twice, "for f", 0);
    assert!(refusal.id == "stack.twice" && refusal.at.start.line == line && refusal.at.start.column == column, "{refusal:#?}");
    assert_eq!(refusal.fix, "Remove this `for`, and give the first one an `if e.name == \"home\"` line for each route, naming that route.");

    // The fix names the first route of the table and the item of the
    // first `for`.
    let first = "    for f in stack(nav) key=f.id\n      if f.name == \"detail\"\n        Card(close=close)\n      if f.name == \"home\"\n        Card(close=close)\n";
    let routed = root_view(&format!("{first}{}", stack_lines(1))).replace("routes nav\n  home \"/home\"\n", "routes nav\n  detail \"/detail\"\n  home \"/home\"\n");
    let refusal = only_refusal(&routed);
    let (line, column) = place(&routed, "for e", 0);
    assert!(refusal.id == "stack.twice" && refusal.at.start.line == line && refusal.at.start.column == column, "{refusal:#?}");
    assert_eq!(refusal.fix, "Remove this `for`, and give the first one an `if f.name == \"detail\"` line for each route, naming that route.");
}
