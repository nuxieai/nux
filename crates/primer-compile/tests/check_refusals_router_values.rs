//! Refusal checks for the `router_values` family.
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
/// [`ENTRY_READ`] with `{members}`, `{lines}` and `{label}` filled, and
/// beside it an action `pick` of the root, a shape `Box` and a function
/// `f`, each taking text, for an entry to be handed to.
fn entry_formed(members: &str, lines: &str, label: &str) -> String {
    let source = entry_read(members, lines, label).replace("  action close\n", "  action pick(x: string)\n    seen = x\n\n  action close\n");
    format!("{source}\nshape Box\n  x: string\n\nfn f(x: string): string = x\n")
}

/// `source` is refused once, with `id`, at the `|` of `marked`, which is
/// written once after `anchor` (with the `|` taken out); and the checker
/// meets no fault of its own.
fn refused_marked(source: &str, id: &str, anchor: &str, marked: &str) {
    let (line, column) = marked_at(source, anchor, marked);
    let refused = check(&[("main.pr", source)], "main").err().unwrap_or_else(|| panic!("{id} at {line}:{column}, and it checked clean:\n{source}"));
    assert!(refused.faults.is_empty(), "no fault:\n{source}\n{refused:#?}");
    let [refusal] = refused.refusals.as_slice() else { panic!("one refusal, {id} at {line}:{column}:\n{source}\n{refused:#?}") };
    assert!(
        refusal.id == id && refusal.at.start.line == line && refusal.at.start.column == column,
        "{id} at {line}:{column}:\n{source}\n{refusal:#?}"
    );
}

/// `source` is refused with `id` at the `|` of `marked`, as
/// [`refused_marked`] says, first among what it is refused, whatever
/// follows from that; and the checker meets no fault of its own.
fn refused_first_marked(source: &str, id: &str, anchor: &str, marked: &str) {
    let (line, column) = marked_at(source, anchor, marked);
    let refused = check(&[("main.pr", source)], "main").err().unwrap_or_else(|| panic!("{id} at {line}:{column}, and it checked clean:\n{source}"));
    assert!(refused.faults.is_empty(), "no fault:\n{source}\n{refused:#?}");
    let Some(refusal) = refused.refusals.first() else { panic!("{id} at {line}:{column}:\n{source}\n{refused:#?}") };
    assert!(
        refusal.id == id && refusal.at.start.line == line && refusal.at.start.column == column,
        "{id} at {line}:{column} first:\n{source}\n{refused:#?}"
    );
}

/// The line and column of the `|` of `marked`, written once after
/// `anchor` in `source` (with the `|` taken out).
fn marked_at(source: &str, anchor: &str, marked: &str) -> (u32, u32) {
    let (start, _) = source.match_indices(anchor).next().unwrap_or_else(|| panic!("{anchor:?} is not in\n{source}"));
    let needle = marked.replace('|', "");
    let start = start + anchor.len();
    let found = source[start..].find(&needle).unwrap_or_else(|| panic!("{needle:?} is not after {anchor:?} in\n{source}"));
    let offset = start + found + marked.find('|').unwrap_or(0);
    let before = &source[..offset];
    let line = u32::try_from(before.matches('\n').count() + 1).unwrap();
    let column = u32::try_from(before.rsplit('\n').next().unwrap_or("").chars().count() + 1).unwrap();
    (line, column)
}

/// An entry is an ordinary value: in a `let`, a `derive`, a state, an
/// `if`, a `match`, a list and parentheses it checks clean, and its plan
/// is written and loads. Joined into a text, given `persist`, or declared
/// where a host is handed it, it is refused (`entry.value`). A shape's
/// field may be one, and a shape that holds one is refused where an entry
/// would be.
#[test]
fn an_entry_is_a_value_and_is_not_joined_saved_or_sent() {
    const HEADER: Header<'static> = Header { app: "app", experience: "entry", version: 1 };
    let clean = [
        entry_formed("\n  derive current = top(nav)\n  derive named = match current { case some(c) => c.name, case none => \"\" }\n", "", "\"x\""),
        entry_formed(
            "\n  state kept: option<Entry> = none\n",
            "    let t = top(nav)\n    kept = t\n    seen = match t { case some(s) => s.name, case none => \"\" }\n",
            "\"x\"",
        ),
        entry_formed("", "", "(match top(nav) { case some(t) => t, case none => e }).name"),
        entry_formed("", "", "(true ? e : e).name"),
        entry_formed("", "", "(true ? e.params : e.params).id"),
        entry_formed("", "", "match first([e]) { case some(f) => f.name, case none => \"\" }"),
        entry_formed("", "", "(e).name"),
        entry_formed("\n  derive all = [top(nav)]\n", "", "\"x\""),
        entry_formed("", "    seen = match (true ? top(nav) : none) { case some(t) => t.name, case none => \"\" }\n", "\"x\""),
        entry_formed("", "    seen = (top(nav) != none ? \"a\" : \"b\")\n", "(none == top(nav) ? \"a\" : \"b\")"),
    ];
    for source in clean {
        let checked = check(&[("main.pr", &source)], "main").unwrap_or_else(|refused| panic!("checks clean\n{source}\n{refused:#?}"));
        if let Err(refused) = emit(&checked, &HEADER) {
            panic!("the plan is written and loads\n{source}\n{refused:#?}");
        }
    }
    // (where, members, lines, label, marked).
    let refused_cases: [(&str, &str, &str, &str, &str); 4] = [
        ("label=", "", "", "`At ${e}`", "${|e}"),
        ("label=", "", "", "`At ${e.params}`", "${|e.params}"),
        ("action begin", "", "    seen = `${top(nav)}`\n", "\"x\"", "${|top(nav)}"),
        ("state kept", "\n  state kept: option<Entry> = none  persist\n", "", "\"x\"", "|persist"),
    ];
    for (anchor, members, lines, label, marked) in refused_cases {
        refused_marked(&entry_formed(members, lines, label), "entry.value", anchor, marked);
    }
    let sent = entry_read("", "", "\"x\"").replace("component App\n", "send tell(at: Entry)  needs server\n\ncomponent App\n");
    refused_marked(&sent, "entry.value", "tell(at: ", "|Entry");
    // What a source is handed: refused where the host is handed it.
    let asked = entry_read("", "", "\"x\"").replace("component App\n", "source told(at: Entry): string  needs server\n\ncomponent App\n");
    refused_first_marked(&asked, "entry.value", "told(at: ", "|Entry");
    // A shape's field may be an entry, and a shape that holds one, itself
    // or in a shape it holds, is what an entry is: it checks clean and is
    // written and loads, and it is refused where it is sent, saved,
    // compared, joined into a text or held in a map.
    let boxed = |members: &str, lines: &str, label: &str| {
        entry_formed(members, lines, label).replace("shape Box\n  x: string\n", "shape Box\n  x: string\n  at: option<Entry>\n\nshape Outer\n  inner: Box\n")
    };
    let shaped = [
        boxed("\n  derive held = Box(x=\"a\", at=top(nav))\n", "", "\"x\""),
        boxed(
            "\n  derive held = Outer(inner=Box(x=\"a\", at=top(nav)))\n  derive at = match held.inner.at { case some(a) => a.name, case none => \"\" }\n",
            "",
            "\"x\"",
        ),
        boxed("", "", "match Box(x=\"a\", at=some(e)).at { case some(a) => a.name, case none => \"\" }"),
    ];
    for source in shaped {
        let checked = check(&[("main.pr", &source)], "main").unwrap_or_else(|refused| panic!("checks clean\n{source}\n{refused:#?}"));
        if let Err(refused) = emit(&checked, &HEADER) {
            panic!("the plan is written and loads\n{source}\n{refused:#?}");
        }
    }
    let sent = boxed("", "", "\"x\"").replace("component App\n", "send tell(at: Outer)  needs server\n\ncomponent App\n");
    refused_marked(&sent, "entry.value", "tell(at: ", "|Outer");
    let kept = boxed("\n  state kept: Box = Box(x=\"a\")  persist\n", "", "\"x\"");
    refused_marked(&kept, "entry.value", "state kept", "|persist");
    let compared = boxed("", "    seen = (Box(x=\"a\") == Box(x=\"b\") ? \"a\" : \"b\")\n", "\"x\"");
    refused_marked(&compared, "entry.compared", "action begin", "(|Box(x=\"a\") ==");
    let joined = boxed("", "    seen = `${Box(x=\"a\")}`\n", "\"x\"");
    refused_marked(&joined, "entry.value", "action begin", "${|Box");
    let mapped = boxed("\n  state kept: option<map(enum<\"a\", \"b\">, Box)> = none\n", "", "\"x\"");
    refused_first_marked(&mapped, "entry.value", "state kept: ", "map(enum<\"a\", \"b\">, |Box)");
    let shape_mapped = boxed("", "", "\"x\"").replace("shape Outer\n  inner: Box\n", "shape Outer\n  inner: Box\n  all: map(enum<\"a\", \"b\">, Box)\n");
    refused_first_marked(&shape_mapped, "entry.value", "all: ", "map(enum<\"a\", \"b\">, |Box)");
}

/// A router is compared with nothing, joined into no text, held in no
/// list, optional or shape, and sent to no host (`router.value`); the
/// root's router is written only from a router. A router handed to a
/// component as a prop, kept in its state and handed back through an
/// action prop checks clean, and its plan is written and loads.
#[test]
fn a_router_is_handed_on_and_not_compared_held_or_sent() {
    const HEADER: Header<'static> = Header { app: "app", experience: "router", version: 1 };
    let handed = entry_read("", "", "\"x\"")
        .replace("      Page(close=close, label=\"x\")\n", "      Page(close=close, label=\"x\", nav=nav, commit=commit)\n")
        .replace("  action close\n", "  action commit(value: Router)\n    nav = value\n\n  action close\n")
        .replace(
            "    label: string\n",
            "    label: string\n    nav: Router\n    commit: action(Router)\n\n  state saved = nav\n\n  action keep\n    saved = nav\n",
        )
        .replace("      button id=\"close\" press=close\n", "      button id=\"more\" press=commit(push(saved, path(\"a\", \"y\")))\n        text \"More\"\n      button id=\"close\" press=close\n");
    let checked = check(&[("main.pr", &handed)], "main").unwrap_or_else(|refused| panic!("checks clean\n{handed}\n{refused:#?}"));
    if let Err(refused) = emit(&checked, &HEADER) {
        panic!("the plan is written and loads\n{handed}\n{refused:#?}");
    }
    // (anchor, members, lines, marked).
    let cases: [(&str, &str, &str, &str); 6] = [
        ("action begin", "", "    seen = (nav == nav ? \"a\" : \"b\")\n", "(|nav == nav"),
        ("action begin", "", "    seen = `${nav}`\n", "${|nav}"),
        ("derive all", "\n  derive all = [nav]\n", "", "= |[nav]"),
        ("derive maybe", "\n  derive maybe = true ? nav : none\n", "", ": |none"),
        ("action begin", "", "    nav = top(nav)\n", "nav = |top(nav)"),
        ("action begin", "", "    nav = push(seen, path(\"a\", \"x\"))\n", "push(|seen"),
    ];
    for (anchor, members, lines, marked) in cases {
        refused_marked(&entry_read(members, lines, "\"x\""), "router.value", anchor, marked);
    }
    let declared: [(&str, &str, &str); 4] = [
        ("send tell(at: Router)  needs server\n\n", "tell(at: ", "|Router"),
        ("shape Box\n  at: Router\n\n", "shape Box", "|Router"),
        ("source f(at: Router): number  needs server\n\n", "f(at: ", "|Router"),
        ("source f(at: number): Router  needs client\n\n", "f(at: number): ", "|Router"),
    ];
    for (top, anchor, marked) in declared {
        let source = entry_read("", "", "\"x\"").replace("component App\n", &format!("{top}component App\n"));
        refused_marked(&source, "router.value", anchor, marked);
    }
    let option = entry_read("", "", "\"x\"")
        .replace("    label: string\n", "    label: string\n    at: option<Router>\n")
        .replace("      Page(close=close, label=\"x\")\n", "      Page(close=close, label=\"x\", at=none)\n");
    refused_marked(&option, "router.value", "at: ", "|option<Router>");
}

/// A read of a source that does not say what it answers states the type a
/// host gives it, so the type it writes is held to what a host may give: a
/// router is refused there (`router.value`), and so are an entry, an entry
/// in an optional or a list, and a shape that holds one (`entry.value`),
/// each at the type written, with the edit that hands the host's value.
#[test]
fn a_read_states_no_router_or_entry() {
    let read = |ty: &str| {
        entry_read(&format!("\n  resource held: {ty} = quote()\n"), "", "\"x\"")
            .replace("component App\n", "source quote()  needs server\n\nshape Box\n  n: number\n  at: Entry\n\ncomponent App\n")
    };
    use refusals::Written::{EntryValueHost, RouterValueHost};
    let cases = [
        ("Router", "router.value", RouterValueHost),
        ("Entry", "entry.value", EntryValueHost),
        ("option<Entry>", "entry.value", EntryValueHost),
        ("Entry[]", "entry.value", EntryValueHost),
        ("Box", "entry.value", EntryValueHost),
    ];
    for (ty, id, fix) in cases {
        let source = read(ty);
        refused_marked(&source, id, "resource held: ", &format!("|{ty}"));
        let refusal = &refusals_of(&[("main.pr", &source)])[0];
        assert_eq!(refusal.written, Some(fix), "{ty}: the fix that hands the host's value\n{refusal:#?}");
    }
}

/// A table program with a place for a value in each part of it: the root's
/// members (`{members}`), the end
/// of an action of the root that pushes (`{lines}`) and the whole of one
/// that changes the router nowhere else (`{again}`), where the router (`nav`) and
/// `top(nav)` are in reach; a row's `label`, `entry`, `nav`, `row`,
/// `lots` and `commit` props (`{label}`, `{entry}`, `{nav}`, `{row}`,
/// `{lots}`, `{commit}`), where the row's entry `e` is too; and the members
/// of `Page` (`{page}`) and its view (`{press}`), where its props
/// `nav: Router`, `entry: Entry` and `row: Row` and its states
/// `own: option<Entry>` and `mine: Row` are. Functions taking and giving each
/// type are declared (`listed` gives an `Entry[]`), shapes that hold an
/// entry, actions and action props that take each, and states and a prop
/// of a list of optional entries, of a list of those, and of optional rows,
/// where a list of entries or of rows is written as a `map` over it.
const EVERY_PLACE: &str = r#"event client started()

routes nav
  a "/a/:id"
  b "/b/:id"

shape Row
  e: option<Entry>
  n: number

shape Rows
  row: Row
  all: Row[]

fn same_entry(x: Entry): Entry = x
fn same_maybe(x: option<Entry>): option<Entry> = x
fn same_list(x: option<Entry>[]): option<Entry>[] = x
fn listed(x: Entry): Entry[] = [x]
fn same_router(x: Router): Router = x
fn ahead(x: Router): Router = push(x, path("b", "z"))
fn named(x: option<Entry>): string = match x { case some(y) => y.name, case none => "" }
fn either(x: option<Entry>, y: option<Entry>): option<Entry> = match x { case some(z) => some(z), case none => y }
fn same_row(x: Row): Row = x
fn row_of(x: option<Entry>): Row = Row(e=x, n=1)

component App
  on started
    begin

  state seen = ""
  state count = 0
  state kept: option<Entry> = none
  state many: option<Entry>[] = []
  state box: Row = Row(n=0)
  state boxes: Row[] = []
  state some_boxes: option<Row>[] = []
{members}
  action begin
    nav = push(nav, path("a", "x"))
{lines}
  action again
{again}
  action pick(x: option<Entry>)
    kept = x

  action put(x: Row)
    box = x

  action commit(value: Router)
    nav = value

  action hold(x: option<Entry>, value: Router)
    kept = x
    nav = value

  action hold_row(x: Row, value: Router)
    box = x
    nav = value

  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "a"
        Page(close=close, label={label}, entry={entry}, nav={nav}, row={row}, lots={lots}, commit={commit}, pass=pick, give=put)
      if e.name == "b"
        Page(close=close, label={label}, entry={entry}, nav={nav}, row={row}, lots={lots}, commit={commit}, pass=pick, give=put)

component Page
  props
    close: action
    label: string
    entry: Entry
    nav: Router
    row: Row
    lots: option<Entry>[]
    commit: action(Router)
    pass: action(option<Entry>)
    give: action(Row)

  state own: option<Entry> = none
  state mine: Row = Row(n=0)
  state held: option<Entry>[] = []
  state deep: option<Entry>[][] = []
{page}
  view
    column
      text label id="label"
      button id="close" press=close
        text "Close"
{press}"#;

/// [`EVERY_PLACE`] with each hole of `fill` filled and the others left
/// as a program that checks clean leaves them.
fn every_place(fill: &[(&str, &str)]) -> String {
    let mut source = EVERY_PLACE.to_string();
    let holes = [
        ("{members}", ""),
        ("{lines}", ""),
        ("{again}", "    nav = back(nav)\n"),
        ("{label}", "\"x\""),
        ("{entry}", "e"),
        ("{nav}", "nav"),
        ("{row}", "Row(e=some(e), n=0)"),
        ("{lots}", "[]"),
        ("{commit}", "commit"),
        ("{page}", ""),
        ("{press}", ""),
    ];
    for (hole, left) in holes {
        let text = fill.iter().find(|(at, _)| *at == hole).map_or(left, |(_, text)| *text);
        source = source.replace(hole, text);
    }
    source
}

/// `{v}` inside `n` lists.
fn listed_in(n: usize) -> String {
    format!("{}{{v}}{}", "[".repeat(n), "]".repeat(n))
}

/// `{v}` inside `n` lists, each inside an optional.
fn listed_maybe(n: usize) -> String {
    (0..n).fold("{v}".to_string(), |inner, _| format!("(true ? some([{inner}]) : none)"))
}

/// Every form the language makes a value with, a router or an entry put
/// inside it, in every place of [`EVERY_PLACE`] a value is written: what
/// checks clean also has its plan written and loaded, with no fault, so
/// the checker accepts nothing the emitter or the loader then refuses.
/// The places include a task's `when` and key, whose reads are saved. The forms are those an entry was once kept out of (an `if`, a `match`
/// that takes it apart, a list, parentheses, `first`, a comparison with `none`, a field read,
/// a function's argument and result, an action's argument), a `match` on
/// one and with one in its cases, the router's own calls on one, a change
/// of a router anywhere in an action's lines, lists nested to the type's
/// bound and past it, bare and each in an optional, and a shape that
/// holds an entry: a field of one, a shape in a shape, a list of them, a
/// function's parameter and result, a `match` on one and with one in its
/// cases. Each value is a router, an entry, an optional entry, a list of
/// entries, a shape that holds one, or `none` or `[]`, which hold nothing
/// and stand where an optional entry or a list of them is wanted, as each
/// place has one in reach; the places include a local that is read, an
/// `if` that asks it for `none`, a view's `for`, a row's action handed a fixed value
/// ahead of the prop's own, and the action the entry starts. A list of
/// entries, of lists of them, or of rows that hold one, where a list of
/// their optionals is wanted, is written as a `map` over it, in an
/// action's lines, a function's argument and a row's fill. What is refused
/// is refused by the checker alone, with no fault of its own; a list's
/// `length` and the stack read as a value are refused with the checker's
/// own refusals. Two axes run across all of it: every way of writing
/// `none` on either side of `==` and `!=` ([`NONE_SIDES`]) against each
/// value the machine does not compare ([`GIVEN_SUBJECTS`]), and in a
/// `match`, which asks whether it is given.
#[test]
fn every_value_a_router_or_an_entry_makes_that_checks_clean_is_written_and_loads() {
    const HEADER: Header<'static> = Header { app: "app", experience: "every", version: 1 };
    // The most lists around `top(nav)`, an `Entry?` four levels deep, that
    // keep its deepest value inside the machine's bound.
    let deep = primer_plan::limits::MAX_VALUE_DEPTH as usize - 4;
    let mut forms: Vec<String> = [
        "{v}",
        "({v})",
        "true ? {v} : {v}",
        "true ? {v} : none",
        "true ? none : {v}",
        "true ? some({v}) : none",
        "match {v} { case some(x) => some(x), case none => {v} }",
        "match {v} { case some(x) => some(x), case none => none }",
        "match {v} { case none => none, case some(x) => some(x) }",
        "[{v}]",
        "first([{v}])",
        "[{v}, {v}]",
        "{v} == none",
        "{v} != none",
        "none == {v}",
        "{v} == none ? \"a\" : \"b\"",
        "match {v} { case some(x) => x.name, case none => \"\" }",
        "{v}.name",
        "{v}.id",
        "match {v} { case some(x) => x.params.id, case none => \"\" }",
        "{v}.params.id",
        "same_entry({v})",
        "same_maybe({v})",
        "same_maybe(same_maybe({v}))",
        "same_list({v})",
        "same_router({v})",
        "ahead({v})",
        "named({v})",
        "named(same_maybe({v}))",
        "either({v}, none)",
        "either(none, {v})",
        "depth(same_router({v}))",
        "top(ahead({v}))",
        "top({v})",
        "match top({v}) { case some(x) => x.name, case none => \"\" }",
        "depth({v})",
        "push({v}, path(\"b\", \"z\"))",
        "back({v})",
        "depth(push({v}, path(\"b\", \"z\")))",
        "match top(push({v}, path(\"a\", \"y\"))) { case some(x) => x.name, case none => \"\" }",
        "`At ${{v}}`",
        "{v} + 1",
        "not {v}",
        // A shape that holds an entry.
        "Row(e={v}, n=1)",
        "Row(e={v}, n=1).e",
        "match Row(e={v}, n=1).e { case some(x) => x.name, case none => \"\" }",
        "Row(n=1).e",
        "Rows(row=Row(e={v}, n=1), all=[]).row",
        "Rows(row=Row(e={v}, n=1), all=[]).row.e",
        "Rows(row=Row(n=1), all=[Row(e={v}, n=2)]).all",
        "match first(Rows(row=Row(n=1), all=[Row(e={v}, n=2)]).all) { case some(r) => r.e, case none => none }",
        "[Row(e={v}, n=1)]",
        "match first([Row(e={v}, n=1)]) { case some(r) => r.e, case none => none }",
        "same_row(Row(e={v}, n=1))",
        "same_row(Row(e={v}, n=1)).e",
        "row_of({v})",
        "row_of({v}).e",
        "true ? Row(e={v}, n=1) : Row(n=2)",
        "(true ? some(Row(e={v}, n=1)) : none) == none",
        "match (true ? some(Row(e={v}, n=1)) : none) { case some(r) => r, case none => Row(n=2) }",
        "{v}.e",
        "match {v}.e { case some(x) => x.name, case none => \"\" }",
        "{v}.n",
        "same_row({v})",
        "{v} == {v}",
        // A list of entries, as a function gives one, and its length.
        "listed({v})",
        "same_list(listed({v}))",
        "[listed({v})]",
        "length({v})",
        "{v}.length",
        "stack({v})",
        "depth(stack({v}))",
    ]
    .iter()
    .map(|form| (*form).to_string())
    .collect();
    // Each way of writing `none` on the other side of `==` and `!=`, on the
    // left and on the right, against an optional entry, its `params`, an
    // optional row that holds one and an optional list of them: each asks
    // whether the value is given.
    for side in NONE_SIDES {
        for subject in GIVEN_SUBJECTS {
            forms.push(format!("{subject} == {side}"));
            forms.push(format!("{side} != {subject}"));
        }
        forms.push(format!("{{v}} != {side}"));
        forms.push(format!("{side} == {{v}}"));
        forms.push(format!("{{v}} != {side} ? \"a\" : \"b\""));
    }
    for n in [2, 3, deep - 1, deep, deep + 1] {
        forms.push(listed_in(n));
    }
    // A list in an optional is read several levels deep, so the reader's
    // own bound ([`primer_compile::limits::MAX_DEPTH`]) stops these before
    // the type's: half the type's bound is the deepest required written.
    for n in [2, deep / 2, deep, deep + 1] {
        forms.push(listed_maybe(n));
    }
    // (where, the values in reach there, the hole, the text with `{f}` for
    // the formed value, whether only the value itself is put there).
    let root = ["nav", "top(nav)", "[top(nav)]", "none", "[]", "box", "Row(e=top(nav), n=1)"];
    let page = ["nav", "entry", "own", "[entry]", "none", "[]", "row", "mine"];
    let row = ["e", "top(nav)", "nav", "none", "[]", "Row(e=some(e), n=1)"];
    let fixed = ["none", "[]", "Row(n=1)", "Row(e=none, n=1)"];
    let places: Vec<(&str, &[&str], &str, &str, bool, &str)> = vec![
        ("a derive of the root", &root[..], "{members}", "  derive d = {f}\n", false, ""),
        ("a task's `when`", &root[..], "{members}", "  task w  when {f}\n    after(1h, close)\n", false, ""),
        ("a task's key", &root[..], "{members}", "  task w  when seen != \"\"  key={f}\n    after(1h, close)\n", false, ""),
        ("a `let`", &root[..], "{lines}", "    let t = {f}\n", false, ""),
        ("a `let` read as an entry", &root[..], "{lines}", "    let t = {f}\n    kept = t\n", false, ""),
        ("a `let` read as a list", &root[..], "{lines}", "    let t = {f}\n    many = t\n", false, ""),
        ("a `let` read as a row", &root[..], "{lines}", "    let t = {f}\n    box = t\n", false, ""),
        ("a `let` read as the router", &root[..], "{again}", "    let t = {f}\n    nav = t\n", false, ""),
        ("a `let` asked for `none`", &root[..], "{lines}", "    let t = {f}\n    if t != none\n      kept = t\n", false, ""),
        ("a `let` asked for `none` and listed", &root[..], "{lines}", "    let t = {f}\n    match t\n      case some(v)\n        let u = [v]\n        many = u\n      case none\n", false, ""),
        ("a text state", &root[..], "{lines}", "    seen = {f}\n", false, ""),
        ("a number state", &root[..], "{lines}", "    count = {f}\n", false, ""),
        ("an entry's state", &root[..], "{lines}", "    kept = {f}\n", false, ""),
        ("a list's state", &root[..], "{lines}", "    many = {f}\n", false, ""),
        ("a row's state", &root[..], "{lines}", "    box = {f}\n", false, ""),
        ("a list of rows' state", &root[..], "{lines}", "    boxes = {f}\n", false, ""),
        ("a list of optional rows' state", &root[..], "{lines}", "    some_boxes = {f}\n", false, ""),
        ("a `let` read as optional rows", &root[..], "{lines}", "    let t = {f}\n    some_boxes = t\n", false, ""),
        ("the router", &root[..], "{again}", "    nav = {f}\n", false, ""),
        ("an action's argument", &root[..], "{lines}", "    pick({f})\n", false, ""),
        ("a row action's argument", &root[..], "{lines}", "    put({f})\n", false, ""),
        ("a router action's argument", &root[..], "{again}", "    commit({f})\n", false, ""),
        ("a condition", &root[..], "{lines}", "    if {f}\n      seen = \"a\"\n", false, ""),
        ("a match's value", &root[..], "{lines}", "    seen =\n      match {f}\n        case none => \"a\"\n        case some(x) => \"b\"\n", false, ""),
        ("a match's value in a component", &page[..], "{page}", "  derive d =\n    match {f}\n      case none => \"a\"\n      case some(x) => \"b\"\n", false, ""),
        (
            "a comparison with a match that is none",
            &root[..],
            "{lines}",
            "    let t =\n      match top(nav)\n        case none => none\n        case some(x) => none\n    if {f} == t\n      seen = \"a\"\n",
            false,
            "",
        ),
        ("a match's cases", &root[..], "{lines}", "    kept =\n      match top(nav)\n        case none => {f}\n        case some(x) => {f}\n", false, ""),
        ("a match's case and none", &root[..], "{lines}", "    kept =\n      match top(nav)\n        case none => {f}\n        case some(x) => none\n", false, ""),
        ("a match's cases of rows", &root[..], "{lines}", "    box =\n      match top(nav)\n        case none => {f}\n        case some(x) => box\n", false, ""),
        ("a derive of a component", &page[..], "{page}", "  derive d = {f}\n", false, ""),
        ("a component's state", &page[..], "{page}", "  action keep\n    own = {f}\n", false, ""),
        ("a component's row state", &page[..], "{page}", "  action keep\n    mine = {f}\n", false, ""),
        ("a component's list state", &page[..], "{page}", "  action keep\n    held = {f}\n", false, ""),
        ("a component's `let` read as a list", &page[..], "{page}", "  action keep\n    let t = {f}\n    held = t\n", false, ""),
        ("a component's nested list state", &page[..], "{page}", "  action keep\n    deep = {f}\n", false, ""),
        ("a component's `let` read as a nested list", &page[..], "{page}", "  action keep\n    let t = {f}\n    deep = t\n", false, ""),
        ("an action prop's argument", &page[..], "{page}", "  action hand\n    commit({f})\n", false, ""),
        ("an entry prop's argument", &page[..], "{page}", "  action hand\n    pass({f})\n", false, ""),
        ("a row prop's argument", &page[..], "{page}", "  action hand\n    give({f})\n", false, ""),
        ("an action prop's argument pressed", &page[..], "{press}", "      button id=\"go\" press=commit({f})\n        text \"Go\"\n", false, ""),
        ("an entry prop's argument pressed", &page[..], "{press}", "      button id=\"go\" press=pass({f})\n        text \"Go\"\n", false, ""),
        ("a view's `for`", &page[..], "{page}", "  derive listed = {f}\n", false, "      for x in listed key=x.id\n        Tag(at=x)\n\ncomponent Tag\n  props\n    at: Entry\n\n  view\n    text \"t\"\n"),
        ("a row's label", &row[..], "{label}", "{f}", false, ""),
        ("a row's entry", &row[..], "{entry}", "{f}", false, ""),
        ("a row's router", &row[..], "{nav}", "{f}", false, ""),
        ("a row's row", &row[..], "{row}", "{f}", false, ""),
        ("a row's list", &row[..], "{lots}", "{f}", false, ""),
        ("a row's action handed an entry first", &fixed[..], "{commit}", "hold({f})", true, ""),
        ("a row's action handed a row first", &fixed[..], "{commit}", "hold_row({f})", true, ""),
    ];
    // The table program as the holes are left writes no `map`, so one
    // found in a program's plan is its value's.
    let left = every_place(&[]);
    let plan = check(&[("main.pr", &left)], "main").map(|checked| emit(&checked, &HEADER));
    let Ok(Ok(plan)) = plan else { panic!("the table program checks clean and is written\n{left}\n{plan:#?}") };
    assert!(!plan.dump().contains("map local="), "no map\n{}", plan.dump());
    let mut clean = 0;
    let mut written: Vec<String> = Vec::new();
    let mut mapped: Vec<String> = Vec::new();
    let mut refusals: Vec<(String, &'static str)> = Vec::new();
    for (place, values, hole, text, bare, also) in &places {
        for value in values.iter() {
            for form in &forms {
                if *bare && form != "{v}" {
                    continue;
                }
                let formed = form.replace("{v}", value);
                let filled = text.replace("{f}", &formed);
                let mut fill = vec![(*hole, filled.as_str())];
                if !also.is_empty() {
                    fill.push(("{press}", *also));
                }
                let source = every_place(&fill);
                match check(&[("main.pr", &source)], "main") {
                    Ok(checked) => {
                        let plan = emit(&checked, &HEADER).unwrap_or_else(|refused| {
                            panic!("{place}, `{formed}`: it checks clean, so its plan is written and loads\n{source}\n{refused:#?}")
                        });
                        clean += 1;
                        if plan.dump().contains("map local=") {
                            mapped.push(format!("{place}: {formed}"));
                        }
                        written.push(format!("{place}: {formed}"));
                    }
                    Err(refused) => {
                        assert!(refused.faults.is_empty(), "{place}, `{formed}`: refused with no fault\n{source}\n{refused:#?}");
                        if let Some(first) = refused.refusals.first() {
                            refusals.push((format!("{place}: {formed}"), first.id));
                        }
                    }
                }
            }
        }
    }
    // What reviews found the emitter or the loader refusing, the deepest
    // lists, and an empty value and a shape in each kind of place, each
    // among those written.
    let found: Vec<String> = vec![
        "a match's value: top(nav)".to_string(),
        format!("a derive of the root: {}", listed_in(3).replace("{v}", "top(nav)")),
        "a number state: depth(push(nav, path(\"b\", \"z\")))".to_string(),
        format!("a derive of the root: {}", listed_in(deep).replace("{v}", "top(nav)")),
        format!("a derive of the root: {}", listed_maybe(deep / 2).replace("{v}", "top(nav)")),
        "an entry's state: same_maybe(none)".to_string(),
        "an entry's state: same_maybe(same_maybe(none))".to_string(),
        "a list's state: same_list([])".to_string(),
        "an entry's state: either(none, top(nav))".to_string(),
        "a `let` read as an entry: same_maybe(none)".to_string(),
        "a `let` read as an entry: Row(e=none, n=1).e".to_string(),
        "a `let` read as a list: same_list([])".to_string(),
        "the router: same_router(nav)".to_string(),
        "a `let` read as the router: nav".to_string(),
        "a router action's argument: back(nav)".to_string(),
        "a `let` asked for `none`: top(nav)".to_string(),
        "an entry's state: true ? none : top(nav)".to_string(),
        "an entry's state: match top(nav) { case none => none, case some(x) => some(x) }".to_string(),
        "a match's case and none: top(nav)".to_string(),
        "an action's argument: none".to_string(),
        "an entry prop's argument: none".to_string(),
        "a view's `for`: [entry]".to_string(),
        "a row's action handed an entry first: none".to_string(),
        "a row's action handed a row first: Row(n=1)".to_string(),
        "a row's state: Row(e=top(nav), n=1)".to_string(),
        "an entry's state: Row(e=top(nav), n=1).e".to_string(),
        "an entry's state: Row(n=1).e".to_string(),
        "an entry's state: Rows(row=Row(e=top(nav), n=1), all=[]).row.e".to_string(),
        "a list of rows' state: Rows(row=Row(n=1), all=[Row(e=top(nav), n=2)]).all".to_string(),
        "a list of rows' state: [Row(e=top(nav), n=1)]".to_string(),
        "a row's state: same_row(Row(e=top(nav), n=1))".to_string(),
        "a match's cases of rows: Row(e=top(nav), n=1)".to_string(),
        "a match's value: true ? some(Row(e=top(nav), n=1)) : none".to_string(),
        "a condition: (true ? some(Row(e=top(nav), n=1)) : none) == none".to_string(),
        "a row prop's argument: mine".to_string(),
        "a row's row: Row(e=some(e), n=1)".to_string(),
        "a component's row state: row".to_string(),
    ];
    for found in &found {
        assert!(written.iter().any(|w| w == found), "{found} checks clean and is written\n{written:#?}");
    }
    // A list of entries, a list of lists of them and a list of rows that
    // hold one, each where a list of their optionals is wanted: the plan
    // writes a `map` over it, and loads.
    let maps = [
        "a component's `let` read as a list: [entry]",
        "a component's list state: listed(entry)",
        "a component's nested list state: [listed(entry)]",
        "a component's `let` read as a nested list: [[entry]]",
        "a component's `let` read as a nested list: [listed(entry)]",
        "a `let` asked for `none` and listed: top(nav)",
        "a list of optional rows' state: Rows(row=Row(n=1), all=[Row(e=top(nav), n=2)]).all",
        "a `let` read as optional rows: [Row(e=top(nav), n=1)]",
        "a `let` read as optional rows: [box]",
        "a row's list: listed(e)",
        "a component's list state: same_list(listed(entry))",
        "a row's list: same_list(listed(e))",
    ];
    for map in maps {
        let near: Vec<&String> = written.iter().filter(|w| w.contains("list") && !mapped.contains(w)).collect();
        assert!(mapped.iter().any(|m| m == map), "{map} is written with a map, and loads\n{mapped:#?}\n{near:#?}");
    }
    // `length` over lists of entries compiles cleanly and loads; passing an
    // optional entry directly (not a list) is refused with `type.mismatch`,
    // and reading `stack(nav)` as a value is refused with `router.value`.
    for program in [
        "a derive of a component: length([entry])",
        "a derive of the root: length([top(nav)])",
    ] {
        assert!(
            written.iter().any(|w| w == program),
            "{program} checks clean and is written\n{:#?}",
            refusals.iter().find(|(p, _)| p == program)
        );
    }
    let refused = [
        ("a number state: length(top(nav))", "type.mismatch"),
        ("a derive of a component: [entry].length", "type.mismatch"),
        ("a derive of the root: stack(nav)", "router.value"),
        ("a number state: depth(stack(nav))", "router.value"),
        ("a list's state: stack(nav)", "router.value"),
    ];
    for (program, id) in refused {
        let found = refusals.iter().find(|(p, _)| p == program).map(|(_, id)| *id);
        let near: Vec<&(String, &str)> = refusals.iter().filter(|(p, _)| p.contains("length") || p.contains("stack(")).collect();
        assert_eq!(found, Some(id), "{program}\n{near:#?}");
    }
    // Each way of writing `none` beside a value the machine does not
    // compare asks whether it is given: each checks clean, is written and
    // loads.
    let mut given = 0;
    for side in NONE_SIDES {
        for subject in GIVEN_SUBJECTS {
            for form in [format!("{subject} == {side}"), format!("{side} != {subject}")] {
                for (place, value) in [("a condition", "top(nav)"), ("a derive of the root", "top(nav)"), ("a derive of a component", "own")] {
                    let program = format!("{place}: {}", form.replace("{v}", value));
                    assert!(written.iter().any(|w| *w == program), "{program} checks clean and is written\n{:#?}", refusals.iter().find(|(p, _)| *p == program));
                    given += 1;
                }
            }
        }
        for program in [format!("a condition: top(nav) != {side}"), format!("a condition: {side} == top(nav)"), format!("a text state: top(nav) != {side} ? \"a\" : \"b\"")] {
            assert!(written.iter().any(|w| *w == program), "{program} checks clean and is written\n{:#?}", refusals.iter().find(|(p, _)| *p == program));
            given += 1;
        }
    }
    for program in ["a match's value: top(nav)", "a match's value in a component: own", "a match's value: true ? some(Row(e=top(nav), n=1)) : none", "a match's value: true ? none : top(nav)"] {
        assert!(written.iter().any(|w| w == program), "{program} checks clean and is written\n{:#?}", refusals.iter().find(|(p, _)| p == program));
        given += 1;
    }
    eprintln!("{clean} programs checked clean, each written and loaded");
    eprintln!("{given} comparisons with `none` written as the checker decided, each loaded");
}

/// `none` as written beside a comparison: in parentheses, an `if` each of
/// whose branches is `none`, and those nested.
const NONE_SIDES: [&str; 5] = [
    "none",
    "(none)",
    "(true ? none : none)",
    "(false ? (none) : none)",
    "(true ? (false ? none : none) : (false ? none : (none)))",
];

/// What a comparison with `none` asks is given, `{v}` standing for the
/// value: the value itself, its `params` taken out with `match`, an
/// optional row that holds it, and an optional list of it.
const GIVEN_SUBJECTS: [&str; 4] =
    ["{v}", "(match {v} { case some(x) => some(x.params), case none => none })", "(true ? some(Row(e={v}, n=1)) : none)", "(true ? some([{v}]) : none)"];

/// A table program for [`whether_an_action_presents_is_what_its_plan_says`]:
/// the root keeps what `{members}` declares, `act` takes what `{params}`
/// says and runs `{body}`, `runner` runs it on a line (`{run}`), `reader`
/// reads a router the root keeps and runs it (`{reader}`), `peek` reads
/// one (`{peek}`), and `{on}` and `{task}` start one of them, or nothing.
const HANDED: &str = r#"routes nav
  a "/a/:id"
  b "/b/:id"

event client started()

event server refunded()

fn same_router(x: Router): Router = x
fn ahead(x: Router): Router = push(x, path("b", "z"))

component App
  on started
    begin
{on}
  state seen = ""
  state deep = false
  state count = 0
  state other = 0
  state peeked = 0
  state ready = false
{members}{task}
  action begin
    nav = push(nav, path("a", "x"))

  action close
    nav = back(nav)

  action measure(value: Router)
    count = depth(value)
{peek}
  action act{params}
    seen = "x"
{body}
  action runner
{run}
  action reader
{reader}
  view
    for e in stack(nav) key=e.id
      if e.name == "a"
        Page(close=close)
      if e.name == "b"
        Page(close=close)

component Page
  props
    close: action

  view
    column
      button id="close" press=close
        text "Close"
"#;

/// What starts an action in a program of [`HANDED`]: nothing, a task, or
/// an `event server`'s handler; and the action it starts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Started {
    Plain,
    Task(&'static str),
    Event(&'static str),
}

/// Whether the checker says an action of the root needs the person's
/// phone because it may show a component that was not showing, decided
/// from the action, is what the plan says of the same action: each root
/// action's home is `Client` exactly where the loaded plan marks it as
/// presenting (`Plan::presents`: a `go`, a `push`, `replace` or `go` of
/// the router, or a router it was handed stored in the router's slot,
/// the plan's `stores_handed`). The table runs every value written to the
/// root's router (none; the router with entries taken away, written
/// several ways; a change that pushes; an action run on a line that takes
/// entries away or pushes; a router the root keeps or the action
/// receives, bare and through a change, an `if` and a function);
/// what else the root keeps (nothing, or a `derive` of the router); what
/// the body reads of a kept or received router (nothing; before the write,
/// after it, beneath an `if`, in an `if`'s condition, through a function,
/// through a `let`, as a line's argument, and in an action run on a line);
/// and where the action runs (nothing starts it, a task, a server event's
/// handler, and each of those running it from another action on a line).
/// A program that checks clean is written and loads; one the checker
/// refuses is refused only with `task.here` or `event.away`, and only
/// where the plan says what it starts presents.
#[test]
fn whether_an_action_presents_is_what_its_plan_says() {
    const HEADER: Header<'static> = Header { app: "app", experience: "handed", version: 1 };
    // (members, the routers they keep).
    let kept: [(&str, &[&str]); 2] = [("", &[]), ("  derive snapshot = nav\n", &["snapshot"])];
    let mut checked_programs = 0usize;
    let mut presenting = 0usize;
    let mut not_presenting = 0usize;
    let mut refused_here = 0usize;
    for (members, keeps) in kept {
        for receives in [false, true] {
            let mut sources: Vec<&str> = keeps.to_vec();
            if receives {
                sources.push("value");
            }
            // The lines that write the root's router, or none.
            let mut writes: Vec<String> = [
                "",
                "    nav = back(nav)\n",
                "    nav = empty(nav)\n",
                "    nav = back(back(nav))\n",
                "    nav = ready ? nav : back(nav)\n",
                "    nav = same_router(back(nav))\n",
                "    let r = back(nav)\n    nav = r\n",
                "    nav = push(nav, path(\"a\", \"y\"))\n",
                "    nav = ahead(nav)\n",
                "    nav = ready ? back(nav) : push(nav, path(\"b\", \"y\"))\n",
                "    close\n",
                "    begin\n",
            ]
            .iter()
            .map(|line| (*line).to_string())
            .collect();
            for source in &sources {
                writes.push(format!("    nav = {source}\n"));
                writes.push(format!("    nav = back({source})\n"));
                writes.push(format!("    nav = ready ? back(nav) : {source}\n"));
                writes.push(format!("    nav = same_router({source})\n"));
                writes.push(format!("    let r = {source}\n    nav = back(r)\n"));
            }
            // (the lines read before the write, the lines read after it).
            let mut reads: Vec<(String, String)> = vec![(String::new(), String::new())];
            for source in &sources {
                reads.push((format!("    count = depth({source})\n"), String::new()));
                reads.push((String::new(), format!("    count = depth({source})\n")));
                reads.push((String::new(), format!("    if ready\n      count = depth({source})\n")));
                reads.push((String::new(), format!("    if ready\n      deep = true\n    else\n      count = depth({source})\n")));
                reads.push((String::new(), format!("    if depth({source}) > 1\n      deep = true\n")));
                reads.push((String::new(), format!("    count = depth(same_router({source}))\n")));
                reads.push((String::new(), format!("    let m = {source}\n    count = depth(m)\n")));
                reads.push((String::new(), format!("    measure({source})\n")));
            }
            if !keeps.is_empty() {
                reads.push((String::new(), "    peek\n".to_string()));
                reads.push(("    peek\n".to_string(), String::new()));
            }
            let peek = keeps.first().map_or(String::new(), |kept| format!("\n  action peek\n    peeked = depth({kept})\n"));
            let params = if receives { "(value: Router)" } else { "" };
            let run = if receives { "    act(nav)\n" } else { "    act\n" };
            let reader = match (keeps.first(), receives) {
                (Some(kept), false) => format!("    other = depth({kept})\n    act\n"),
                (Some(kept), true) => format!("    act({kept})\n"),
                (None, false) => "    other = 1\n    act\n".to_string(),
                (None, true) => "    act(nav)\n".to_string(),
            };
            let mut starts = vec![
                Started::Plain,
                Started::Task("runner"),
                Started::Event("runner"),
                Started::Task("reader"),
                Started::Event("reader"),
            ];
            if !receives {
                starts.extend([Started::Task("act"), Started::Event("act")]);
            }
            for write in &writes {
                for (before, after) in &reads {
                    let body = format!("{before}{write}{after}");
                    let program = |started: Started| {
                        let (on, task) = match started {
                            Started::Plain => (String::new(), String::new()),
                            Started::Task(action) => (String::new(), format!("  task w  when ready\n    after(1h, {action})\n")),
                            Started::Event(action) => (format!("  on refunded\n    {action}\n"), String::new()),
                        };
                        HANDED
                            .replace("{on}", &on)
                            .replace("{members}", members)
                            .replace("{task}", &task)
                            .replace("{peek}", &peek)
                            .replace("{params}", params)
                            .replace("{body}", &body)
                            .replace("{run}", run)
                            .replace("{reader}", &reader)
                    };
                    // The plan's answer for each action, from the program
                    // that nothing starts.
                    let plain = program(Started::Plain);
                    let presents = agree(&plain, &HEADER);
                    checked_programs += 1;
                    if presents.iter().any(|(name, presents)| name == "act" && *presents) {
                        presenting += 1;
                    } else {
                        not_presenting += 1;
                    }
                    for started in &starts[1..] {
                        let (action, id) = match *started {
                            Started::Task(action) => (action, "task.here"),
                            Started::Event(action) => (action, "event.away"),
                            Started::Plain => continue,
                        };
                        let source = program(*started);
                        checked_programs += 1;
                        let needs = presents.iter().any(|(name, presents)| name == action && *presents);
                        if needs {
                            let refusals = refusals_of(&[("main.pr", &source)]);
                            assert!(
                                !refusals.is_empty() && refusals.iter().all(|refusal| refusal.id == id),
                                "the plan says `{action}` presents, so its start is refused with {id} alone\n{source}\n{refusals:#?}"
                            );
                            refused_here += 1;
                        } else {
                            agree(&source, &HEADER);
                        }
                    }
                }
            }
        }
    }
    // The round 5 case: a root that keeps the router in a `derive`, and a
    // task and a server event's handler that only close a page, which the
    // plan runs away from the phone.
    let closes = HANDED
        .replace("{on}", "  on refunded\n    act\n")
        .replace("{members}", "  derive snapshot = nav\n")
        .replace("{task}", "  task w  when ready\n    after(1h, act)\n")
        .replace("{peek}", "")
        .replace("{params}", "")
        .replace("{body}", "    nav = back(nav)\n")
        .replace("{run}", "    act\n")
        .replace("{reader}", "    other = 1\n    act\n");
    assert!(agree(&closes, &HEADER).iter().any(|(name, presents)| name == "act" && !*presents), "{closes}");
    // A root's state starts from what is fixed when the plan is made, and
    // no router is, so the root keeps no router in a state but its own:
    // the plan's "another slot of the router's type" has no program.
    let in_state = closes.replace("  derive snapshot = nav\n", "  state saved: Router = nav\n");
    assert!(!refusals_of(&[("main.pr", &in_state)]).is_empty(), "{in_state}");
    // 770 bodies, each with nothing starting it and with 4 or 6 starts:
    // 4,248 programs. `act` presents in 702 bodies and not in 68; 2,576
    // of the 3,478 started programs are refused, the rest load.
    assert_eq!((checked_programs, presenting, not_presenting, refused_here), (4248, 702, 68, 2576));
}

/// The checker keeps no list of its own of the changes of a router that
/// can show a component: each change is written as one op of the plan, a
/// different op for each, and the checker asks that op whether it grows
/// the stack (`RouterOp::grows`) and how many values it takes. The walk
/// meets every change (a new one does not compile here until it is placed
/// in it). For each, an action that writes it alone is written as that op,
/// takes the op's count of arguments and no other, and needs a client
/// exactly where the op grows the stack and the plan marks it presenting.
#[test]
fn every_change_of_a_router_is_one_op_of_the_plan_and_presents_as_it_says() {
    use primer_compile::checked::Change;
    use primer_plan::Instr;
    const HEADER: Header<'static> = Header { app: "app", experience: "handed", version: 1 };
    // Each change, its word, and the change after it in the walk.
    fn after(change: Option<Change>) -> Option<Change> {
        match change {
            None => Some(Change::Push),
            Some(Change::Push) => Some(Change::Replace),
            Some(Change::Replace) => Some(Change::Go),
            Some(Change::Go) => Some(Change::Back),
            Some(Change::Back) => Some(Change::Empty),
            Some(Change::Empty) => Some(Change::Open),
            Some(Change::Open) => None,
        }
    }
    fn word(change: Change) -> &'static str {
        match change {
            Change::Push => "push",
            Change::Replace => "replace",
            Change::Go => "go",
            Change::Back => "back",
            Change::Empty => "empty",
            Change::Open => "open",
        }
    }
    let program = |line: &str| {
        HANDED
            .replace("{on}", "")
            .replace("{members}", "")
            .replace("{task}", "")
            .replace("{peek}", "")
            .replace("{params}", "")
            .replace("{body}", &format!("    nav = {line}\n"))
            .replace("{run}", "    act\n")
            .replace("{reader}", "    other = 1\n    act\n")
    };
    let mut ops = Vec::new();
    let mut at = after(None);
    while let Some(change) = at {
        let op = change.op();
        assert!(!ops.contains(&op), "{change:?} is written as {op:?}, as another change is");
        ops.push(op);
        let Some((takes, 1)) = Instr::Router(op).stack_effect() else {
            panic!("{change:?} is written as {op:?}, which gives one value");
        };
        let mut arguments = vec!["nav", "path(\"a\", \"y\")"];
        arguments.truncate(takes as usize);
        let source = program(&format!("{}({})", word(change), arguments.join(", ")));
        let presents = agree(&source, &HEADER).iter().any(|(name, presents)| name == "act" && *presents);
        assert_eq!(presents, op.grows(), "{change:?} presents exactly where {op:?} grows the stack\n{source}");
        let checked = check(&[("main.pr", &source)], "main").expect("checks clean");
        let plan = emit(&checked, &HEADER).expect("loads");
        let tables = plan.tables();
        let act = tables.actions.iter().find(|row| tables.string(row.name) == Some("act")).expect("the plan has `act`");
        assert!(tables.body(act.body).is_some_and(|body| body.contains(&Instr::Router(op))), "{change:?} is written as {op:?}\n{source}");
        // One argument more or fewer than the op takes is refused.
        let mut more = vec!["nav", "path(\"a\", \"y\")", "path(\"b\", \"y\")"];
        more.truncate(takes as usize + 1);
        let fewer = &more[..takes as usize - 1];
        for wrong in [more.join(", "), fewer.join(", ")] {
            let source = program(&format!("{}({wrong})", word(change)));
            let refusals = refusals_of(&[("main.pr", &source)]);
            assert!(refusals.iter().any(|refusal| refusal.id == "call.arguments"), "{source}\n{refusals:#?}");
        }
        at = after(at);
    }
    assert_eq!(ops.len(), 6, "the walk meets every change");
}

/// A program with a router whose root action `act` writes `{body}`;
/// `late` and `tag` are known only to the person's device, and `{on}` and
/// `{task}` are what may start an action.
const PHONE_IN_ROUTER: &str = r#"use app from "nux/app"

routes nav
  a "/a/:id"

event client started()

event server refunded()

resource late: boolean  needs client
resource tag: string  needs client

component App
  on started
    begin
{on}
  state count = 0
  state ready = false
{task}
  action begin
    nav = push(nav, path("a", "x"))

  action close
    nav = back(nav)

  action act
{body}
  view
    for e in stack(nav) key=e.id
      Page(close=close)

component Page
  props
    close: action

  view
    column
      button id="close" press=close
        text "Close"
"#;

/// What only the person's device knows is found where a router function's
/// router reads it, a change's router inside one too, and in a change's
/// location, as anywhere else: an action that reads `late` there needs her
/// phone, so a server event's handler or a task that runs it is refused
/// (`event.reads_device`, `task.here`), and a task whose `when` reads `tag` in a
/// change's location, only while she is here, runs with `change`
/// (`task.device_timer`).
#[test]
fn what_only_the_phone_knows_is_read_inside_a_router_function_s_parts() {
    let program = |body: &str, on: &str, task: &str| PHONE_IN_ROUTER.replace("{body}", body).replace("{on}", on).replace("{task}", task);
    let bodies = [
        ("    count = depth(late ? back(nav) : nav)\n", "state:count = depth((resource:late ? Back(state:nav) : state:nav))"),
        (
            "    count = depth(back(late ? nav : back(nav)))\n",
            "state:count = depth(Back((resource:late ? state:nav : Back(state:nav))))",
        ),
    ];
    for (body, shown) in bodies {
        let plain = program(body, "", "");
        let checked = check(&[("main.pr", &plain)], "main").unwrap_or_else(|refused| panic!("checks clean\n{plain}\n{refused:#?}"));
        let root = &checked.components[checked.root.0];
        let act = root.actions.iter().find(|action| action.name.text == "act").expect("act");
        assert_eq!(act.home, primer_compile::checked::Home::Client, "{plain}");
        assert_eq!(support::show_steps(&checked, root, &act.steps), [shown]);
        for (source, id) in [
            (program(body, "  on refunded\n    act\n", ""), "event.reads_device"),
            (program(body, "", "  task w  when ready\n    after(1h, act)\n"), "task.here"),
        ] {
            let refusals = refusals_of(&[("main.pr", &source)]);
            assert!(!refusals.is_empty() && refusals.iter().all(|refusal| refusal.id == id), "{id}\n{source}\n{refusals:#?}");
        }
    }
    // `and app.open`: what only her device knows is read only while she is
    // in the app, so what is left is the timer nobody runs while she is away.
    let located = program("    count = 1\n", "", "  task w  when depth(push(nav, path(\"a\", tag))) > 1 and app.open\n    after(1h, close)\n");
    refused(&located, "task.device_timer", "after(1h, close)");
}

/// A table program whose root's `on` line runs `{entry}`, that declares
/// `{top}` above it, `{members}` among its root's and `{actions}` among its
/// actions, and `{page}` in the component its stack shows. Its root's
/// `take` receives a value of type `{T}`.
const HANDED_PLACES: &str = r#"event client started()

routes nav
  a "/a/:id"

shape Row
  e: option<Entry>
  n: number

shape Answer
  ok: boolean
{top}
component App
  on started
{entry}
  state seen = ""
  state kept: option<Entry> = none
  state many: option<Entry>[] = []
  state box: Row = Row(n=0)
{members}
  action begin
    nav = push(nav, path("a", "x"))
    kept = top(nav)
    many = [top(nav)]
    box = Row(e=top(nav), n=1)

  action settle
    seen = "b"

  action take(x: {T})
    seen = "a"
{actions}
  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      Page(close=close)

component Page
  props
    close: action
{page}
  view
    column
      button id="close" press=close
        text "Close"
"#;

/// Each place the loader refuses an entry or a router in, written from
/// source with each type that holds one: what the action a task or a
/// mutation's `then` runs receives, what an event an `on` hears gives, a resource's type on either side, what a source, a
/// send or a function a host answers gives back, what a host is handed,
/// a state marked `persist`, and a state a task's `when` or key reads,
/// which is saved. Each is refused by the checker alone,
/// with no fault, so no program that checks clean is written into a plan
/// the loader refuses. A task and a `then` run an action that receives
/// nothing (`call.arguments`, `mutation.then_params`), and neither hands a
/// value to the action it names: a task's action is runnable only as a
/// bare name (`name.wrong_role` where values are written), and
/// the reader reads a `then` as a name alone (`syntax.after_end`). A map
/// that holds an entry is refused wherever it is written, an action's
/// parameter too, so it is put only in the places a type is declared. No
/// state starts from a fixed entry or a router other than the root's own,
/// which is never marked `persist`: a component's state given `persist`
/// is refused for that first.
#[test]
fn every_place_the_loader_refuses_an_entry_or_a_router_the_checker_refuses_first() {
    const HEADER: Header<'static> = Header { app: "app", experience: "handed", version: 1 };
    // (the type, what `take` receives with it, its start in a state where
    // one is fixed, what refuses it where a host is handed it).
    let types: [(&str, &str, Option<&str>, &str); 7] = [
        ("Entry", "Entry", None, "entry.value"),
        ("option<Entry>", "option<Entry>", Some("none"), "entry.value"),
        ("option<Entry>[]", "option<Entry>[]", Some("[]"), "entry.value"),
        ("Router", "Router", None, "router.value"),
        ("Row", "Row", Some("Row(n=0)"), "entry.value"),
        ("Row[]", "Row[]", Some("[]"), "entry.value"),
        ("option<map(enum<\"a\", \"b\">, option<Entry>)>", "option<Entry>", Some("none"), "entry.value"),
    ];
    let program = |taken: &str, fill: &[(&str, &str)]| {
        let mut source = HANDED_PLACES.replace("{T}", taken);
        for (hole, left) in [("{top}", ""), ("{entry}", "    begin\n"), ("{members}", ""), ("{actions}", ""), ("{page}", "")] {
            let text = fill.iter().find(|(at, _)| *at == hole).map_or(left, |(_, text)| *text);
            source = source.replace(hole, text);
        }
        source
    };
    let outcome = |source: &str| -> String {
        match check(&[("main.pr", source)], "main") {
            Err(refused) if !refused.faults.is_empty() => format!("fault {:?}", refused.faults),
            Err(refused) => refused.refusals.first().map_or_else(|| "refused with nothing".to_string(), |first| first.id.to_string()),
            Ok(checked) => match emit(&checked, &HEADER) {
                Ok(_) => "loads".to_string(),
                Err(refused) => format!("checks clean and fails to load {:?} {:?}", refused.faults, refused.refusals.iter().map(|r| &r.message).collect::<Vec<_>>()),
            },
        }
    };
    let asked = "send ask(): Answer  needs server\n";
    let asking = "  action ask_now\n    send got = ask()\n";
    // (the place, its fill with `{T}` for the type and `{start}` for its
    // start, whether it needs a start, what refuses it: `None` for the
    // host's refusal of the type).
    let places: [(&str, &[(&str, &str)], bool, Option<&str>); 17] = [
        ("nothing", &[], false, Some("loads")),
        ("a task's action", &[("{members}", "  task w  when seen != \"\"\n    after(1h, take)\n")], false, Some("call.arguments")),
        ("a task's action handed the kept entry", &[("{members}", "  task w  when seen != \"\"\n    after(1h, take(kept))\n")], false, Some("name.wrong_role")),
        ("a task's action handed the router", &[("{members}", "  task w  when seen != \"\"\n    change(take(nav))\n")], false, Some("name.wrong_role")),
        ("a mutation's `then`", &[("{top}", asked), ("{members}", "  mutation got: Answer  then take\n"), ("{actions}", asking)], false, Some("mutation.then_params")),
        (
            "a mutation's `then` handed the router",
            &[("{top}", asked), ("{members}", "  mutation got: Answer  then take(nav)\n"), ("{actions}", asking)],
            false,
            Some("syntax.after_end"),
        ),
        ("an event an `on` hears", &[("{top}", "event client went(at: {T})\n"), ("{members}", "  on went\n    take\n")], false, None),
        ("a resource of the device", &[("{top}", "resource held: {T}  needs client\n")], false, None),
        ("a resource of the server", &[("{top}", "resource held: {T}  needs server\n")], false, None),
        ("a source's answer", &[("{top}", "source look(): {T}  needs server\n")], false, None),
        ("a send's answer", &[("{top}", "send save(): {T}  needs server\n")], false, None),
        ("a device send's answer", &[("{top}", "send save(): {T}  needs client\n")], false, None),
        ("a device source's answer", &[("{top}", "source look(): {T}  needs client\n")], false, None),
        ("what a send hands the server", &[("{top}", "send tell(at: Answer, row: {T})  needs server\n")], false, None),
        ("a state of the root marked `persist`", &[("{members}", "  state held: {T} = {start}  persist\n")], true, None),
        ("a state of a component marked `persist`", &[("{page}", "  state held: {T} = {start}  persist\n")], true, Some("persist.root")),
        ("a second router state of the root marked `persist`", &[("{members}", "  state other: Router = nav  persist\n")], false, Some("state.start_not_fixed")),
    ];
    let mut found: Vec<(String, String, String, String)> = Vec::new();
    for (ty, taken, start, host) in types {
        for (place, fill, started, wanted) in places {
            let Some(start) = start.or((!started).then_some("")) else { continue };
            let fill: Vec<(&str, String)> = fill.iter().map(|(hole, text)| (*hole, text.replace("{T}", ty).replace("{start}", start))).collect();
            let fill: Vec<(&str, &str)> = fill.iter().map(|(hole, text)| (*hole, text.as_str())).collect();
            // A map that holds an entry is refused in a component's state
            // as anywhere, before its `persist` is.
            let wanted = match wanted {
                Some("persist.root") if ty.contains("map(") => host,
                Some(wanted) => wanted,
                None => host,
            };
            found.push((place.to_string(), ty.to_string(), wanted.to_string(), outcome(&program(taken, &fill))));
        }
    }
    // The router read by a task's condition is not saved with what the
    // condition reads.
    let read = program("option<Entry>", &[("{members}", "  task w  when depth(nav) > 1\n    after(1h, settle)\n")]);
    found.push(("a task's condition reads the router".to_string(), "Router".to_string(), "loads".to_string(), outcome(&read)));
    // What a task's `when` and key read is saved, so
    // one that reads a state holding an entry, itself, through a derive or
    // through a field of a shape that holds one elsewhere, is refused; a
    // state holding a router other than the root's own is refused where
    // it is declared.
    let task = |when: &str| format!("  task w  when {when}\n    after(1h, settle)\n");
    let conditions: [(&str, String, &str, &str); 6] = [
        ("a task's `when` reads a state holding an entry", task("kept != none"), "{members}", "entry.value"),
        ("a task's `when` reads a field of a shape holding an entry", task("box.n > 0"), "{members}", "entry.value"),
        (
            "a task's `when` reads a derive of a state holding an entry",
            format!("  derive named = match kept {{ case some(k) => k.name, case none => \"\" }}\n{}", task("named != \"\"")),
            "{members}",
            "entry.value",
        ),
        ("a task's key reads a state holding an entry", task("seen != \"\"  key=(match kept { case some(k) => k.name, case none => \"\" })"), "{members}", "entry.value"),
        ("a task's `when` reads a second router state", format!("  state other: option<Router> = none\n{}", task("other != none")), "{members}", "router.value"),
        ("a task's `when` reads a second router state started from the router", format!("  state other: Router = nav\n{}", task("depth(other) > 1")), "{members}", "state.start_not_fixed"),
    ];
    for (place, text, hole, wanted) in conditions {
        let source = program("option<Entry>", &[(hole, text.as_str())]);
        found.push((place.to_string(), "option<Entry>".to_string(), wanted.to_string(), outcome(&source)));
    }
    let wrong: Vec<&(String, String, String, String)> = found.iter().filter(|(_, _, wanted, got)| wanted != got).collect();
    let table: String = found.iter().map(|(place, ty, wanted, got)| format!("{place} | {ty} | wanted {wanted} | got {got}\n")).collect();
    assert!(wrong.is_empty(), "{} of {} differ\n{table}", wrong.len(), found.len());
    eprintln!("{} places refused by the checker first, none written into a plan the loader refuses", found.len());
}

/// A table program whose root reads states in `{members}` and
/// `{actions}`: `kept`, an entry, and
/// `box`, a shape that holds one in `e`, beside `seen` and `plain`, of
/// the same forms holding none, and `flag` and `note`, which no row reads
/// for itself. `look` is a source of the server.
const CONDITION_READS: &str = r#"event client started()

routes nav
  a "/a/:id"

shape Row
  e: option<Entry>
  n: number

shape Plain
  s: string
  n: number

shape Answer
  ok: boolean

source look(q: string): Answer  needs server

fn same(x: string): string = x

component App
  on started
    begin

  state flag = false
  state note = ""
  state seen = ""
  state plain: Plain = Plain(s="", n=0)
  state kept: option<Entry> = none
  state box: Row = Row(n=0)
{members}
  action begin
    nav = push(nav, path("a", "x"))
    kept = top(nav)
    box = Row(e=top(nav), n=1)
    seen = "a"
    plain = Plain(s="a", n=1)

  action settle
    flag = true
{actions}
  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      Page(close=close)

component Page
  props
    close: action

  view
    column
      button id="close" press=close
        text "Close"
"#;

/// The checker's walk of what a condition whose reads are saved reads
/// (`Checker::reads_unsaved`) and the plan's (`slots_read`, under
/// `save_what_conditions_read`) are two lists, so they are held to each
/// other: each way of reading a state, written once with a state that
/// holds an entry and once with its twin of the same form that holds
/// none, is refused by the checker (`entry.value`) exactly where the plan
/// of the twin saves the twin. A state is read by a task's `when` and by
/// its key, each itself, through a derive, a derive of a
/// derive, a function's argument, a resource's argument and its `when`,
/// and its `pending`; and not saved where a derive or a resource no
/// condition reads reads it (a task's action that reads such a state is
/// refused, `persist.missing`). The
/// router's own state is read by a condition and never saved.
#[test]
fn what_a_condition_reads_is_refused_where_the_plan_would_save_it() {
    const HEADER: Header<'static> = Header { app: "app", experience: "conditions", version: 1 };
    let program = |fill: &[(&str, String)]| {
        let mut source = CONDITION_READS.to_string();
        for hole in ["{members}", "{actions}"] {
            let text = fill.iter().find(|(at, _)| *at == hole).map_or("", |(_, text)| text.as_str());
            source = source.replace(hole, text);
        }
        source
    };
    let task = |when: &str| format!("  task w  when {when}\n    after(1h, settle)\n");
    // (the way it is read, its holes with `{b}` for a boolean that reads
    // the state and `{t}` for a text that does).
    let ways: Vec<(&str, Vec<(&str, String)>)> = vec![
        ("a task's `when`", vec![("{members}", task("{b}"))]),
        ("a task's `when` after the next nine", vec![("{members}", "  task w  when {b}\n    after(next 18:00, settle)\n".to_string())]),
        ("a task's key", vec![("{members}", task("flag  key={t}"))]),
        ("a derive a `when` reads", vec![("{members}", format!("  derive d = {{t}}\n{}", task("d != \"\"")))]),
        ("a derive of a derive a `when` reads", vec![("{members}", format!("  derive d = {{t}}\n  derive dd = d\n{}", task("dd != \"\"")))]),
        ("a function's argument in a `when`", vec![("{members}", task("same({t}) != \"\""))]),
        ("a resource's argument a `when` reads", vec![("{members}", format!("  resource answer = look(q={{t}})\n{}", task("answer.ok")))]),
        ("a resource's argument a key reads", vec![("{members}", format!("  resource answer = look(q={{t}})\n{}", task("flag  key=answer.ok")))]),
        ("a resource's `when` a `when` reads", vec![("{members}", format!("  resource answer = look(q=\"a\")  when {{b}}\n{}", task("answer.ok")))]),
        ("a resource's argument a `when` reads `pending` of", vec![("{members}", format!("  resource answer = look(q={{t}})\n{}", task("pending(answer)")))]),
        ("a derive no condition reads", vec![("{members}", format!("  derive d = {{t}}\n{}", task("flag")))]),
        ("a resource no condition reads", vec![("{members}", format!("  resource answer = look(q={{t}})\n{}", task("flag")))]),
    ];
    // (the state that holds an entry, its twin, each's boolean and text).
    let subjects = [
        (("kept", "kept != none", "(match kept { case some(k) => k.name, case none => \"\" })"), ("seen", "seen != \"\"", "seen")),
        (("box", "box.n > 0", "(match box.e { case some(k) => k.name, case none => \"\" })"), ("plain", "plain.n > 0", "plain.s")),
        (("box", "box.n > 0", "`${box.n}`"), ("plain", "plain.n > 0", "`${plain.n}`")),
    ];
    let fill = |holes: &[(&str, String)], b: &str, t: &str| -> Vec<(&'static str, String)> {
        holes
            .iter()
            .map(|(hole, text)| {
                let hole: &'static str = match *hole {
                    "{members}" => "{members}",
                    _ => "{actions}",
                };
                (hole, text.replace("{b}", b).replace("{t}", t))
            })
            .collect()
    };
    let mut rows = Vec::new();
    let mut differ = Vec::new();
    let mut saved_count = 0;
    for (way, holes) in &ways {
        for ((kept, kept_b, kept_t), (twin, twin_b, twin_t)) in subjects {
            let twin_source = program(&fill(holes, twin_b, twin_t));
            let checked = check(&[("main.pr", &twin_source)], "main").unwrap_or_else(|refused| panic!("{way}: the twin checks clean\n{twin_source}\n{refused:#?}"));
            let plan = emit(&checked, &HEADER).unwrap_or_else(|refused| panic!("{way}: the twin's plan is written and loads\n{twin_source}\n{refused:#?}"));
            let t = plan.tables();
            let slot = |name: &str| t.slots.iter().find(|row| t.string(row.name) == Some(name)).unwrap_or_else(|| panic!("{way}: no slot `{name}`"));
            let saved = slot(twin).saved;
            assert!(!slot("nav").saved, "{way}: the router's slot is never saved");
            let source = program(&fill(holes, kept_b, kept_t));
            let refused = match check(&[("main.pr", &source)], "main") {
                Ok(checked) => {
                    emit(&checked, &HEADER).unwrap_or_else(|refused| panic!("{way}, `{kept}`: it checks clean, so its plan is written and loads\n{source}\n{refused:#?}"));
                    false
                }
                Err(refused) => {
                    assert!(refused.faults.is_empty(), "{way}, `{kept}`: refused with no fault\n{source}\n{refused:#?}");
                    assert!(refused.refusals.iter().all(|refusal| refusal.id == "entry.value"), "{way}, `{kept}`: refused only as read\n{source}\n{refused:#?}");
                    true
                }
            };
            saved_count += usize::from(saved);
            rows.push(format!("{way} | {kept} | refused {refused} | {twin} saved {saved}"));
            if refused != saved {
                differ.push(format!("{way} | {kept} | refused {refused} | {twin} saved {saved}\n{source}"));
            }
        }
    }
    assert!(differ.is_empty(), "the checker and the plan differ:\n{}\n\n{}", differ.join("\n"), rows.join("\n"));
    assert!(saved_count > 0 && saved_count < rows.len(), "both kinds of row are met\n{}", rows.join("\n"));
    // The router's own state, read by a condition, is not saved, and the
    // program loads.
    let read = program(&[("{members}", task("depth(nav) > 1"))]);
    let checked = check(&[("main.pr", &read)], "main").unwrap_or_else(|refused| panic!("{read}\n{refused:#?}"));
    emit(&checked, &HEADER).unwrap_or_else(|refused| panic!("{read}\n{refused:#?}"));
}
