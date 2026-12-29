//! The option forms: `option<T>`, `some(v)` and `none`, a `match` that
//! takes an option apart with `case some(v)` and `case none`, `first(xs)`
//! and `xs.at(i)`, and the forms they replaced, each refused with an edit
//! that writes it the way it is written now.
//!
//! The oracle of the first test is the compiler itself on the forms it
//! takes: one program is written the old way, a part at a time, refused,
//! and its edits followed, and must compile to the plan bytes of the same
//! program written the new way by hand. The others hold each form to what
//! it alone decides: which programs compile, and the id and place of each
//! refusal, found in the program's own text.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

use primer_compile::checked::{ExprKind, Read};
use primer_compile::refusals::{Refusal, Written};
use primer_compile::syntax::{Pos, Span};
use primer_compile::{Header, check, checks_run, compile, compile_with_server, emit};
use nux_machine::{State, run_action};
use primer_plan::{ActionId, DeriveId, Instr, Plan, SlotId, Value, encode_plan};

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };

/// The root of every program here: it opens the one page, `panel`, which
/// the file `panel.pr` draws.
const MAIN: &str = "\
use Panel from \"panel\"

routes nav
  panel \"/\"

event client opened()

component Root
  on opened
    open

  action open
    nav = push(nav, path(\"panel\"))

  view
    for e in stack(nav) key=e.id
      Panel()  presentation=\"cover\"
";

/// A page with a part left open in each of five places: `{type}`, the
/// type of `picked`; `{value}`, what follows `derive label =`; `{lines}`,
/// the lines of an action; `{view}`, an element of the view; and
/// `{compare}`, what follows `derive told =`.
const PROGRAM: &str = "\
component Panel
  state picked: {type} = none
  state beta: option<boolean> = none
  state plan: option<enum<\"free\", \"pro\">> = none
  state names: string[] = [\"a\", \"b\"]
  state n: number = 0
  state shown: string = \"\"
  derive label ={value}
  derive told ={compare}
  action act
    {lines}
  view
    column
      {view}
      text label
      text told
      button press=act
        text \"Go\"
";

/// What each open place holds when a row leaves it alone.
const PLAIN: [(&str, &str); 5] = [
    ("{type}", "option<string>"),
    ("{value}", " match picked { case some(p) => p, case none => \"nothing\" }"),
    ("{compare}", " picked == none ? \"none\" : \"some\""),
    ("{lines}", "n = n + 1"),
    ("{view}", "text \"here\""),
];

/// One part written the old way and the new way: the place it fills, a
/// name for the row, the two spellings, and the id the old spelling is
/// refused with, each time with an edit.
struct Row {
    place: &'static str,
    name: &'static str,
    old: &'static str,
    new: &'static str,
    id: &'static str,
}

const ROWS: &[Row] = &[
    Row { place: "{type}", name: "the type", old: "string?", new: "option<string>", id: "option.question_mark" },
    Row {
        place: "{value}",
        name: "a value match, `none` first",
        old: "\n    match picked\n      none -> \"nothing\"\n      else -> picked",
        new: " match picked { case none => \"nothing\", case some(p) => p }",
        id: "match.case_form",
    },
    Row {
        place: "{value}",
        name: "a value match, `some` first",
        old: "\n    match picked\n      else -> picked\n      none -> \"nothing\"",
        new: " match picked { case some(p) => p, case none => \"nothing\" }",
        id: "match.case_form",
    },
    Row {
        place: "{value}",
        name: "a value match binding the subject's own name",
        old: "\n    match picked\n      none -> \"nothing\"\n      else -> `${picked}!`",
        new: " match picked { case none => \"nothing\", case some(picked) => `${picked}!` }",
        id: "match.case_form",
    },
    Row {
        place: "{value}",
        name: "a value match on the line beneath `=`",
        old: "\n    match picked\n      none -> \"nothing\"\n      else -> picked",
        new: "\n    match picked { case none => \"nothing\", case some(p) => p }",
        id: "match.case_form",
    },
    Row {
        place: "{value}",
        name: "a value match on an enum, its other case quoted text",
        old: "\n    match plan\n      none -> \"free\"\n      else -> plan",
        new: " match plan { case none => \"free\", case some(p) => p }",
        id: "match.case_form",
    },
    Row {
        place: "{value}",
        name: "a value match on an enum, its case name compared with quoted text",
        old: "\n    match plan\n      none -> \"no\"\n      else -> \"pro\" == plan ? \"yes\" : \"no\"",
        new: " match plan { case none => \"no\", case some(p) => \"pro\" == p ? \"yes\" : \"no\" }",
        id: "match.case_form",
    },
    Row {
        place: "{view}",
        name: "a match in a view",
        old: "match picked\n        none -> text \"nothing\"\n        else -> text \"something\"",
        new: "match picked\n        case none => text \"nothing\"\n        case some(p) => text \"something\"",
        id: "match.case_form",
    },
    Row {
        place: "{compare}",
        name: "a string option compared with `some`",
        old: " picked == \"free\" ? \"free\" : \"other\"",
        new: " picked == some(\"free\") ? \"free\" : \"other\"",
        id: "option.value_needed",
    },
    Row {
        place: "{compare}",
        name: "an enum option compared with `some`",
        old: " plan == \"free\" ? \"free\" : \"other\"",
        new: " plan == some(\"free\") ? \"free\" : \"other\"",
        id: "option.value_needed",
    },
    Row {
        place: "{compare}",
        name: "a boolean option compared with `some`",
        old: " beta == true ? \"on\" : \"off\"",
        new: " beta == some(true) ? \"on\" : \"off\"",
        id: "option.value_needed",
    },
    Row {
        place: "{compare}",
        name: "an option told apart from `some` with `!=`",
        old: " picked != \"free\" ? \"other\" : \"free\"",
        new: " picked != some(\"free\") ? \"other\" : \"free\"",
        id: "option.value_needed",
    },
    Row {
        place: "{compare}",
        name: "a comparison with `some` inside `not`",
        old: " not (picked == \"free\") ? \"other\" : \"free\"",
        new: " not (picked == some(\"free\")) ? \"other\" : \"free\"",
        id: "option.value_needed",
    },
    Row {
        place: "{value}",
        name: "the first item",
        old: " match names[0] { case some(x) => x, case none => \"nothing\" }",
        new: " match first(names) { case some(x) => x, case none => \"nothing\" }",
        id: "list.index",
    },
    Row {
        place: "{value}",
        name: "an item at a place",
        old: " match names[n] { case some(x) => x, case none => \"nothing\" }",
        new: " match names.at(n) { case some(x) => x, case none => \"nothing\" }",
        id: "list.index",
    },
];

/// `PROGRAM` with `place` holding `part` and every other place its plain
/// part.
fn program(place: &str, part: &str) -> String {
    PLAIN.iter().fold(PROGRAM.to_owned(), |text, (open, plain)| text.replace(open, if *open == place { part } else { plain }))
}

/// The plan of the program whose root is [`MAIN`] and whose page is
/// `source`.
fn panel_plan(name: &str, source: &str) -> Plan {
    compile(&[("main.pr", MAIN), ("panel.pr", source)], "main", &HEADER).unwrap_or_else(|refused| panic!("{name}:\n{source}\n{refused:#?}"))
}

fn bytes(name: &str, source: &str) -> Vec<u8> {
    encode_plan(panel_plan(name, source).tables()).unwrap_or_else(|error| panic!("{name}: {error}"))
}

/// A read of a state: of the root's, or of a component's own.
fn state_read(instr: &Instr) -> bool {
    matches!(instr, Instr::Slot(_) | Instr::Own(_))
}

/// Each part written the old way is refused with its row's id alone, each
/// refusal with an edit; with every edit in place the program compiles,
/// to the plan bytes of the same program written the new way by hand. A
/// case name changes no plan, so the name an edit gives a case, the
/// value matched's own, gives the bytes of the one written by hand.
#[test]
fn each_old_form_is_refused_with_edits_that_give_the_new_forms_bytes() {
    let mut failures = Vec::new();
    for row in ROWS {
        let old = program(row.place, row.old);
        let refused = match check(&[("main.pr", MAIN), ("panel.pr", &old)], "main") {
            Ok(_) => {
                failures.push(format!("{}: the old spelling compiles", row.name));
                continue;
            }
            Err(refused) => refused.refusals,
        };
        if refused.is_empty() || refused.iter().any(|refusal| refusal.id != row.id || refusal.write.is_none() || refusal.file != "panel") {
            failures.push(format!("{}: refused {:?}", row.name, refused.iter().map(|refusal| (refusal.id, refusal.write.is_some())).collect::<Vec<_>>()));
            continue;
        }
        let mut edits: Vec<_> = refused.iter().filter_map(|refusal| refusal.write.clone()).collect();
        edits.sort_by_key(|edit| (edit.at.start.line, edit.at.start.column));
        let edited = edits.iter().rev().fold(old, |text, edit| support::with_edit(&text, edit));
        let edited = std::panic::catch_unwind(|| bytes(row.name, &edited));
        let new = std::panic::catch_unwind(|| bytes(row.name, &program(row.place, row.new)));
        match (edited, new) {
            (Ok(edited), Ok(new)) if edited == new => {}
            (Ok(_), Ok(_)) => failures.push(format!("{}: the edited spelling and the new one give different plans", row.name)),
            (edited, new) => failures.push(format!("{}: the edited spelling compiles {}, the new one {}", row.name, edited.is_ok(), new.is_ok())),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// `some(v)` on each side of `==` is two options compared, and gives the
/// plan of the plain values compared; `some(v)` beside a plain value is
/// an option compared with one, refused with the edit that writes the
/// plain value in `some( )`.
#[test]
fn some_on_each_side_is_the_plain_comparison() {
    let plain = bytes("plain", &program("{compare}", " shown == \"free\" ? \"free\" : \"other\""));
    let both = bytes("both", &program("{compare}", " some(shown) == some(\"free\") ? \"free\" : \"other\""));
    assert!(plain == both, "`some` on each side changed the plan");
    let one = program("{compare}", " some(shown) == \"free\" ? \"free\" : \"other\"");
    let refused = check(&[("main.pr", MAIN), ("panel.pr", &one)], "main").expect_err("an option compared with a plain value").refusals;
    let written: Vec<(&str, Option<&str>)> = refused.iter().map(|refusal| (refusal.id, refusal.write.as_ref().map(|edit| edit.text.as_str()))).collect();
    assert_eq!(written, [("option.value_needed", Some("some(\"free\")"))]);
}

/// Where the `nth` (from 0) `needle` starts in `source`: its line and its
/// column, counted in characters from one.
fn place(source: &str, needle: &str, nth: usize) -> (u32, u32) {
    let (offset, _) = source.match_indices(needle).nth(nth).unwrap_or_else(|| panic!("{needle:?} is not in the program"));
    let before = &source[..offset];
    let line = before.matches('\n').count() + 1;
    let column = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (u32::try_from(line).unwrap(), u32::try_from(column).unwrap())
}

/// `source` is refused with `id`, only, and once at the `nth` `needle`.
fn refused_at(source: &str, id: &str, needle: &str, nth: usize) {
    let refusals: Vec<Refusal> = support::refused(&[("main.pr", source)], "main");
    let (line, column) = place(source, needle, nth);
    assert!(refusals.iter().all(|refusal| refusal.id == id), "expected only {id}, found {refusals:#?}");
    assert!(
        refusals.iter().any(|refusal| refusal.at.start.line == line && refusal.at.start.column == column),
        "expected {id} at {line}:{column}, found {refusals:#?}"
    );
}

fn compiles(source: &str) {
    support::clean(&[("main.pr", source)], "main");
}

/// A map holds a value for every key, so it has no `.at`: `m.at(k)` is
/// refused where it is written, and `m[k]` gives the value itself.
#[test]
fn a_map_has_no_at() {
    let at = "resource prices: map(enum<\"small\", \"large\">, number)  needs client\ncomponent App\n  derive small = prices.at(\"small\") + 1\n";
    refused_at(at, "map.no_at", "prices.at", 0);
    compiles("resource prices: map(enum<\"small\", \"large\">, number)  needs client\ncomponent App\n  derive small = prices[\"small\"] + 1\n");
}

/// The maps every program below reads: one of plain values and one of
/// values that may be `none`, keyed by the state `size`.
const MAPS: &str = "\
resource prices: map(enum<\"small\", \"large\">, number)  needs client
resource offers: map(enum<\"small\", \"large\">, option<number>)  needs client
component App
  state size: enum<\"small\", \"large\"> = \"small\"
";

/// The `map.no_at` refusals of `MAPS` with `members` beneath it, which is
/// refused with that id alone.
fn map_at(members: &str) -> (String, Vec<Refusal>) {
    let source = format!("{MAPS}{members}");
    let refusals = support::refused(&[("main.pr", &source)], "main");
    assert!(refusals.iter().all(|refusal| refusal.id == "map.no_at"), "expected only map.no_at, found {refusals:#?}");
    (source, refusals)
}

/// Where the program with `m.at(k)` written `m[k]` checks clean, the
/// refusal carries that edit, and the program with it in place compiles:
/// the value read is no option, and nothing around it needs one; or the
/// map holds options, so `m[k]` is the option `.at` was meant to give.
/// Two reads in one program each carry their own edit, as the other's
/// refusal was there before.
#[test]
fn a_map_read_with_at_is_given_the_edit_where_the_program_with_it_checks() {
    let rows: [(&str, &[&str]); 5] = [
        ("  derive small = prices.at(\"small\") + 1\n", &["prices[\"small\"]"]),
        ("  derive chosen = prices.at(size)\n", &["prices[size]"]),
        ("  derive label = `${prices.at(size)}`\n", &["prices[size]"]),
        ("  derive missing = offers.at(size) == none\n", &["offers[size]"]),
        ("  derive both = prices.at(\"small\") + prices.at(\"large\")\n", &["prices[\"small\"]", "prices[\"large\"]"]),
    ];
    for (members, edits) in rows {
        let (source, refusals) = map_at(members);
        let written: Vec<&str> = refusals.iter().filter_map(|refusal| refusal.write.as_ref()).map(|edit| edit.text.as_str()).collect();
        assert_eq!(written, edits, "{members}: {refusals:#?}");
        let edited = refusals.iter().rev().fold(source, |text, refusal| support::with_edit(&text, refusal.write.as_ref().unwrap()));
        compiles(&edited);
    }
}

/// Where the program with `m.at(k)` written `m[k]` would be refused, no
/// edit is offered, and the refusal keeps its fix: where the option it
/// was meant to give is compared with `none`, taken apart with `match`,
/// or named and read as one elsewhere. The oracle is the checker on the
/// program with `m[k]` written by hand. Written with spaces inside its
/// parentheses, `m.at( k )` is given no edit either.
#[test]
fn a_map_read_with_at_is_given_no_edit_where_the_program_with_it_is_refused() {
    let rows: [(&str, &str, &str); 3] = [
        ("  derive missing = prices.at(\"small\") == none\n", "prices.at(\"small\")", "prices[\"small\"]"),
        ("  derive price = match prices.at(size) { case some(p) => p, case none => 0 }\n", "prices.at(size)", "prices[size]"),
        ("  derive small = prices.at(\"small\")\n  derive missing = small == none\n", "prices.at(\"small\")", "prices[\"small\"]"),
    ];
    for (members, wrong, right) in rows {
        let (_, refusals) = map_at(members);
        assert!(refusals.len() == 1 && refusals[0].write.is_none() && !refusals[0].general(), "{members}: {refusals:#?}");
        let by_hand = format!("{MAPS}{}", members.replace(wrong, right));
        let again = check(&[("main.pr", &by_hand)], "main").expect_err("the program with `m[k]` is refused");
        assert!(again.refusals.iter().all(|refusal| refusal.id != "map.no_at"), "{again:#?}");
    }
    let (_, refusals) = map_at("  derive small = prices.at( \"small\" ) + 1\n");
    assert!(refusals.len() == 1 && refusals[0].write.is_none(), "{refusals:#?}");
}

/// A program of `count` maps, `p0` on, each read with `.at` by a derive of
/// its own, `d0` on, as `read` writes it from the map's name.
fn many_maps(count: usize, read: impl Fn(usize) -> String) -> String {
    let maps: String = (0..count).map(|n| format!("resource p{n}: map(enum<\"small\", \"large\">, number)  needs client\n")).collect();
    let derives: String = (0..count).map(|n| format!("  derive d{n} = {}\n", read(n))).collect();
    format!("{maps}component App\n{derives}")
}

/// One check of `source`, which is refused: how many checks of a whole
/// program it ran, itself and each it tried with edits in place, and what
/// it was refused with.
fn checks_of(source: &str) -> (u64, primer_compile::refusals::Refused) {
    let before = checks_run();
    let refused = check(&[("main.pr", source)], "main").expect_err("the program is refused");
    (checks_run() - before, refused)
}

/// Reads whose edits all hold are tried together, in one more check, and
/// each is offered.
#[test]
fn reads_with_at_whose_edits_all_hold_are_tried_in_one_check() {
    let source = many_maps(6, |n| format!("p{n}.at(\"small\") + {n}"));
    let (checks, refused) = checks_of(&source);
    assert_eq!(checks, 2, "{refused:#?}");
    assert_eq!(refused.refusals.len(), 6, "{refused:#?}");
    assert!(refused.refusals.iter().all(|refusal| refusal.id == "map.no_at" && refusal.write.is_some()), "{refused:#?}");
}

/// Where the edits put in place together are refused, each is tried
/// alone, and only the one whose program is refused goes without.
#[test]
fn reads_with_at_are_tried_one_at_a_time_when_together_they_do_not_hold() {
    let source = many_maps(5, |n| if n == 2 { format!("p{n}.at(\"small\") == none") } else { format!("p{n}.at(\"small\") + 1") });
    let (checks, refused) = checks_of(&source);
    assert_eq!(checks, 1 + 1 + 5, "{refused:#?}");
    let offered: Vec<bool> = refused.refusals.iter().map(|refusal| refusal.write.is_some()).collect();
    assert_eq!(offered, [true, true, false, true, true], "{refused:#?}");
}

/// Past the refusals one check lists, every read still gets its edit:
/// the listed ones carry theirs, and once they are put in place the rest
/// are listed with theirs, until the program compiles.
#[test]
fn more_reads_with_at_than_are_listed_each_get_their_edit() {
    let mut source = many_maps(25, |n| format!("p{n}.at(\"large\") * 2"));
    let mut edited = 0;
    for _ in 0..3 {
        let Err(refused) = check(&[("main.pr", &source)], "main") else { break };
        assert!(refused.refusals.iter().all(|refusal| refusal.id == "map.no_at" && refusal.write.is_some()), "{refused:#?}");
        edited += refused.refusals.len();
        source = refused.refusals.iter().rev().fold(source, |text, refusal| support::with_edit(&text, refusal.write.as_ref().unwrap()));
    }
    assert_eq!(edited, 25);
    compiles(&source);
}

/// `case some(v)` on a value that is no path, such as an item of a list,
/// gives `v` the value it holds, which today's `else` after `none` does
/// not: that `match` has no spelling today, so it is held to compiling.
#[test]
fn some_names_what_a_value_that_is_no_path_holds() {
    let panel = PLAIN.iter().fold(PROGRAM.to_owned(), |text, (open, plain)| {
        text.replace(open, if *open == "{value}" { " match names.at(n) { case some(name) => name, case none => \"nothing\" }" } else { plain })
    });
    support::clean(&[("main.pr", MAIN), ("panel.pr", &panel)], "main");
}

/// An option of an option is refused where its inner option is written,
/// in a type and in `some`.
#[test]
fn an_option_inside_an_option_is_refused() {
    refused_at("component App\n  state picked: option<option<string>> = none\n", "option.nested", "option<string>", 0);
    refused_at(
        "component App\n  state maybe: option<string> = none\n  state picked: option<string> = none\n  action a\n    picked = some(maybe)\n",
        "option.nested",
        "maybe",
        1,
    );
}

/// `option<T>` with a `?` after it is refused: the type is said once.
#[test]
fn an_option_written_with_a_question_mark_is_refused() {
    let refusals = support::refused(&[("main.pr", "component App\n  state picked: option<string>? = none\n")], "main");
    assert!(!refusals.is_empty());
}

/// A `match` with `case some(v)` covers both cases, each once, and takes
/// apart only an option.
#[test]
fn a_match_on_an_option_has_both_cases_once() {
    let some_only = "component App\n  state picked: option<string> = none\n  derive d = match picked { case some(p) => p }\n";
    refused_at(some_only, "match.not_exhaustive", "match", 0);
    let none_only = "component App\n  state picked: option<string> = none\n  state n = 0\n  action a\n    match picked\n      case none => n = 1\n      case none => n = 2\n      case some(p) => n = 3\n";
    refused_at(none_only, "syntax.twice", "none", 2);
    let plain = "component App\n  state picked = \"a\"\n  derive d = match picked { case some(p) => p, case none => \"b\" }\n";
    refused_at(plain, "match.subject", "picked", 1);
    let other = "component App\n  state picked: option<string> = none\n  derive d = match picked { case some(p) => p, case \"a\" => \"b\" }\n";
    refused_at(other, "match.case_form", "\"a\" =>", 0);
    let unworded = "component App\n  state picked: option<string> = none\n  state n = 0\n  action a\n    match picked\n      case some(p) => n = 1\n      none -> n = 2\n";
    refused_at(unworded, "match.case_form", "none", 1);
}

/// A library function's option parameter takes a plain value, and one
/// left out is `none`: `product` of `nux/store` called each way gives
/// the same plan.
#[test]
fn a_library_option_parameter_takes_a_plain_value_and_is_none_when_left_out() {
    let plan = |call: &str| {
        let source = format!("use product from \"nux/store\"\n\ncomponent App\n  resource pro = {call}\n  derive title = pro.title\n");
        let plan = compile(&[("main.pr", source.as_str())], "main", &HEADER).unwrap_or_else(|refused| panic!("{source}\n{refused:#?}"));
        encode_plan(plan.tables()).unwrap_or_else(|error| panic!("{call}: {error}"))
    };
    let plain = plan("product(ios=\"app.pro\")");
    let none = plan("product(ios=\"app.pro\", android=none)");
    let some = plan("product(ios=some(\"app.pro\"), android=none)");
    assert!(plain == none, "a left-out option parameter is not `none`");
    assert!(plain == some, "a plain value is not the option holding it");
}

/// A case of a `match` that takes an option apart may hold nothing, in
/// lines and in a view.
#[test]
fn an_option_case_may_hold_nothing() {
    let panel = "component Panel\n  state picked: option<string> = none\n  state shown = \"\"\n  action a\n    match picked\n      case none\n      case some(p) => shown = p\n  view\n    column\n      match picked\n        case some(p) => text p\n        case none\n      button press=a\n        text \"Go\"\n";
    support::clean(&[("main.pr", MAIN), ("panel.pr", panel)], "main");
}

/// `first` takes a list.
#[test]
fn first_takes_a_list() {
    compiles("component App\n  state names: string[] = []\n  derive d = match first(names) { case some(name) => name, case none => \"nobody\" }\n");
    refused_at("component App\n  state n = 1\n  derive d = first(n)\n", "type.mismatch", "n)", 0);
    refused_at("component App\n  state n: option<number> = none\n  derive d = first(n)\n", "type.mismatch", "n)", 0);
}

/// An option of a list is taken apart with `match` before an item of it
/// is read: `first(xs)`, `xs.at(0)` and `xs[0]` on it are each refused
/// once, at `xs`, with the `match` that reads the list inside and no edit,
/// since the value to use when it is `none` is the author's.
#[test]
fn an_item_of_an_option_of_a_list_is_read_after_a_match() {
    for (read, inside) in [("first(xs)", "first(xs)"), ("xs.at(0)", "xs.at(…)"), ("xs[0]", "xs.at(…)")] {
        let source = format!("component App\n  state xs: option<string[]> = none\n  derive d = {read}\n");
        refused_at(&source, "optional.unguarded", "xs", 1);
        let refusals: Vec<Refusal> = support::refused(&[("main.pr", source.as_str())], "main");
        assert_eq!(refusals.len(), 1, "{read}: {refusals:#?}");
        let refusal = &refusals[0];
        assert!(refusal.write.is_none(), "{read}: an edit was offered: {refusal:#?}");
        let way = format!("Write `match xs {{ case some(xs) => {inside}, case none => none }}`.");
        assert_eq!(refusal.fix, way, "{read}");
        assert!(refusal.message.contains("take it apart with `match`"), "{read}: {}", refusal.message);
    }
}

/// An author's own function named `first` is called as written.
#[test]
fn an_authors_own_function_keeps_its_name() {
    compiles("fn first(x: number): number = x + 1\ncomponent App\n  derive d = first(2)\n");
}

/// An author's own shape named `first` is written out as written; `some`
/// is a word of the language, and no shape takes it.
#[test]
fn an_authors_own_shape_keeps_its_name() {
    compiles("shape first\n  amount: number\ncomponent App\n  derive d = first(amount=1).amount\n");
    refused_at("shape some\n  amount: number\ncomponent App\n", "name.reserved", "some\n", 0);
}

/// The name `case some(v)` gives is taken in its case: a `let` there may
/// not have it, as it may not have a `let`'s in reach.
#[test]
fn a_let_in_a_case_may_not_take_the_case_name() {
    let source = "component App\n  state picked: option<string> = none\n  state shown = \"\"\n  action a\n    match picked\n      case some(p)\n        let p = \"x\"\n        shown = p\n      case none\n        shown = \"\"\n";
    refused_at(source, "name.declared_twice", "p =", 0);
}

/// A `let` in a case may not take the name of the value matched, which
/// the case name hides there, either.
#[test]
fn a_let_in_a_case_may_not_take_the_subjects_name() {
    let source = "component App\n  state picked: option<string> = none\n  state shown = \"\"\n  action a\n    match picked\n      case some(picked)\n        let picked = \"x\"\n        shown = picked\n      case none\n        shown = \"\"\n";
    refused_at(source, "name.declared_twice", "picked = \"x\"", 0);
}

/// The plan bytes of the program `source`, all in `main.pr`.
fn main_bytes(source: &str) -> Vec<u8> {
    let plan = compile(&[("main.pr", source)], "main", &HEADER).unwrap_or_else(|refused| panic!("{source}\n{refused:#?}"));
    encode_plan(plan.tables()).unwrap_or_else(|error| panic!("{source}: {error}"))
}

/// The name `case some(v)` gives hides, for its case, whatever else has
/// it: a prop, a `derive` of the component or of the file, a `let`
/// before it, another case's name, the value an outer `match` reads, and
/// the `derive` it is written in. The oracle is the same program with
/// the case name changed to one nothing has: both give the same plan.
#[test]
fn a_case_name_hides_what_else_has_its_name() {
    let pairs: [(&str, String, String); 7] = [
        (
            "a prop, in a value and in a view",
            "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    Card(title=\"a\")\n\ncomponent Card\n  props\n    title: string\n  state picked: option<string> = none\n  derive d = match picked { case some(title) => title, case none => title }\n  view\n    column\n      text d\n      match picked\n        case some(title) => text title\n        case none => text title\n".into(),
            "routes nav\n  home \"/\"\n\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n  view\n    Card(title=\"a\")\n\ncomponent Card\n  props\n    title: string\n  state picked: option<string> = none\n  derive d = match picked { case some(t) => t, case none => title }\n  view\n    column\n      text d\n      match picked\n        case some(t) => text t\n        case none => text title\n".into(),
        ),
        (
            "a derive of the component and one of the file",
            "derive greeting = \"hi\"\n\ncomponent App\n  state picked: option<string> = none\n  derive label = \"x\"\n  derive d = match picked { case some(label) => label, case none => label }\n  derive e = match picked { case some(greeting) => greeting, case none => greeting }\n".into(),
            "derive greeting = \"hi\"\n\ncomponent App\n  state picked: option<string> = none\n  derive label = \"x\"\n  derive d = match picked { case some(l) => l, case none => label }\n  derive e = match picked { case some(g) => g, case none => greeting }\n".into(),
        ),
        (
            "a let before it, in reach again after its case",
            "component App\n  state picked: option<string> = none\n  state shown = \"\"\n  state after = \"\"\n  action a\n    let p = \"x\"\n    match picked\n      case some(p) => shown = p\n      case none => shown = p\n    after = p\n".into(),
            "component App\n  state picked: option<string> = none\n  state shown = \"\"\n  state after = \"\"\n  action a\n    let p = \"x\"\n    match picked\n      case some(q) => shown = q\n      case none => shown = p\n    after = p\n".into(),
        ),
        (
            "an outer case's name",
            "component App\n  state a: option<string> = none\n  state c: option<string> = none\n  derive d = match a { case some(p) => match c { case some(p) => p, case none => p }, case none => \"x\" }\n".into(),
            "component App\n  state a: option<string> = none\n  state c: option<string> = none\n  derive d = match a { case some(p) => match c { case some(q) => q, case none => p }, case none => \"x\" }\n".into(),
        ),
        (
            "the value an outer match reads",
            "component App\n  state a: option<string> = none\n  state c: option<string> = none\n  derive d = match a { case some(x) => match c { case some(a) => x, case none => x }, case none => \"m\" }\n".into(),
            "component App\n  state a: option<string> = none\n  state c: option<string> = none\n  derive d = match a { case some(x) => match c { case some(y) => x, case none => x }, case none => \"m\" }\n".into(),
        ),
        (
            "the derive it is written in",
            "component App\n  state picked: option<string> = none\n  derive label = match picked { case some(label) => label, case none => \"nothing\" }\n".into(),
            "component App\n  state picked: option<string> = none\n  derive label = match picked { case some(l) => l, case none => \"nothing\" }\n".into(),
        ),
        (
            "the derive of the file it is written in",
            "derive names = [\"a\"]\nderive label = match first(names) { case some(label) => label, case none => \"nothing\" }\n\ncomponent App\n".into(),
            "derive names = [\"a\"]\nderive label = match first(names) { case some(l) => l, case none => \"nothing\" }\n\ncomponent App\n".into(),
        ),
    ];
    let mut failures = Vec::new();
    for (name, hiding, renamed) in &pairs {
        let hiding = std::panic::catch_unwind(|| main_bytes(hiding));
        let renamed = std::panic::catch_unwind(|| main_bytes(renamed));
        match (hiding, renamed) {
            (Ok(hiding), Ok(renamed)) if hiding == renamed => {}
            (Ok(_), Ok(_)) => failures.push(format!("{name}: the two give different plans")),
            (hiding, renamed) => failures.push(format!("{name}: hiding compiles {}, renamed {}", hiding.is_ok(), renamed.is_ok())),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// A case name is a value the action reads, not a state, also where it
/// hides the state it matched: a line may not write it.
#[test]
fn a_line_may_not_write_a_case_name() {
    let source = "component App\n  state picked: option<string> = none\n  state shown = \"\"\n  action a\n    match picked\n      case some(p)\n        p = \"new\"\n        shown = p\n      case none\n        shown = \"\"\n";
    refused_at(source, "action.not_state", "p =", 0);
    let own = "component App\n  state picked: option<string> = none\n  state shown = \"\"\n  action a\n    match picked\n      case some(picked)\n        picked = \"new\"\n        shown = picked\n      case none\n        shown = \"\"\n";
    refused_at(own, "action.not_state", "picked =", 0);
}

/// A word of Nux is no case name.
#[test]
fn a_case_name_is_no_word_of_nux() {
    for word in ["none", "true", "since"] {
        let source = format!("component App\n  state picked: option<string> = none\n  derive d = match picked {{ case some({word}) => \"yes\", case none => \"no\" }}\n");
        refused_at(&source, "name.reserved", &format!("{word})"), 0);
    }
}

/// `some(v)` compared with `none` is an option compared with `none`, on
/// either side.
#[test]
fn some_compared_with_none_compiles() {
    compiles("component App\n  derive d = some(\"x\") == none\n");
    compiles("component App\n  derive d = none != some(\"x\")\n");
}

/// A `match` takes its cases in braces only when a `{` follows its whole
/// value: a value that holds a `match` in braces is read past, and the
/// braces of a `match` read inside an argument, a list or brackets close
/// there.
#[test]
fn a_match_in_braces_is_found_past_the_value_it_matches() {
    let component = |lines: &str| format!("fn twice(x: number): number = x * 2\ncomponent App\n  state picked: option<string> = none\n  state count: option<number> = none\n{lines}");
    compiles(&component(
        "  derive label =\n    match (match picked { case some(p) => some(p), case none => none })\n      case none => \"nothing\"\n      case some(q) => \"something\"\n",
    ));
    compiles(&component(
        "  derive label = match (match picked { case some(p) => some(p), case none => none }) { case some(q) => q, case none => \"nothing\" }\n",
    ));
    compiles(&component("  derive d = twice(match count { case some(v) => v, case none => 0 })\n"));
    compiles(&component("  derive xs = [match picked { case some(p) => p, case none => \"x\" }, \"y\"]\n"));
    let panel = "component Panel\n  state picked: option<string> = none\n  view\n    column\n      text (match picked { case some(p) => p, case none => \"nothing\" })\n";
    support::clean(&[("main.pr", MAIN), ("panel.pr", panel)], "main");
}

/// Quoted text in `some( )` compared with an option of an enum is held
/// to the enum's values: refused at the text.
#[test]
fn quoted_text_in_some_compared_with_an_enum_is_one_of_its_values() {
    let program = |compared: &str| format!("component App\n  state plan: option<enum<\"free\", \"pro\">> = none\n  derive told = plan == {compared}\n");
    refused_at(&program("some(\"typo\")"), "enum.not_member", "\"typo\"", 0);
}

/// A rule's name in `some( )` compared with `problem` is held to the
/// field's rules: refused at the text, on either side, and a rule the
/// field carries compiles.
#[test]
fn a_rule_in_some_compared_with_problem_is_one_of_the_fields_rules() {
    let program = |compared: &str| {
        format!("shape Intake\n  email: string  required  format=\"email\"\n\ncomponent App\n  state intake: Intake = Intake(email=\"\")\n  derive mistyped = {compared}\n")
    };
    refused_at(&program("problem(intake.email) == some(\"fromat\")"), "problem.rule", "\"fromat\"", 0);
    refused_at(&program("some(\"fromat\") == problem(intake.email)"), "problem.rule", "\"fromat\"", 0);
    compiles(&program("problem(intake.email) == some(\"format\")"));
}

/// The one `optional.unguarded` refusal of `source`.
fn unguarded(source: &str) -> Refusal {
    let mut refusals: Vec<Refusal> = support::refused(&[("main.pr", source)], "main");
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    let refusal = refusals.remove(0);
    assert_eq!(refusal.id, "optional.unguarded", "{refusal:#?}");
    refusal
}

/// An option of a map read with `[ ]` is taken apart first, and the map
/// inside is read with `[ ]`: the fix names the program's own option and
/// never sends a map to `.at`.
#[test]
fn an_option_of_a_map_read_by_key_is_taken_apart_and_read_with_brackets() {
    let refusal = unguarded("component App\n  state prices: option<map(enum<\"small\", \"large\">, number)> = none\n  derive cost = prices[\"small\"]\n");
    assert!(refusal.fix.contains("match prices { case some(m) => m[…], case none => … }"), "{}", refusal.fix);
    assert!(!refusal.fix.contains(".at("), "{}", refusal.fix);
}

/// An option of a list read with `[ ]` is taken apart first, and the list
/// inside is read with `.at`: the fix names the program's own option.
#[test]
fn an_option_of_a_list_read_by_place_is_taken_apart_and_read_with_at() {
    let refusal = unguarded("component App\n  state week: option<number[]> = none\n  derive monday = week[0]\n");
    assert!(refusal.fix.contains("match week { case some(xs) => xs.at(…), case none => none }"), "{}", refusal.fix);
}

/// A `match` in a view whose every case shows nothing shows nothing: the
/// plan is the one of the view without it.
#[test]
fn a_view_match_that_shows_nothing_is_no_part_of_the_view() {
    let panel = |shown: &str| format!("component Panel\n  state picked: option<string> = none\n  view\n    column\n{shown}      text \"here\"\n");
    let without = bytes("without", &panel(""));
    let with = bytes("with", &panel("      match picked\n        case some(p)\n        case none\n"));
    assert!(with == without, "a match that shows nothing changed the plan");
}

/// A `match` written as a value inside a template's `${ }` keeps its
/// braces: the template ends after them.
#[test]
fn a_value_match_reads_inside_a_template() {
    compiles("component App\n  state picked: option<string> = none\n  derive label = `${match picked { case some(p) => p, case none => \"nothing\" }}!`\n");
}

/// In lines, the name `case some(v)` gives reads the value matched,
/// whichever way its case is written: each program compiles to the plan
/// of the same lines with the case name changed to one nothing has. A
/// line of the case that
/// writes what was matched leaves the name as it was: it still reads the
/// value matched, never `none`, so `shown = p` after `picked = none`
/// compiles.
#[test]
fn a_case_name_in_lines_reads_the_value_matched() {
    let lines = [
        ("each case on its line", "match picked\n      case some(NAME) => shown = NAME\n      case none => n = 0"),
        ("each case's lines beneath it", "match picked\n      case none\n        n = 0\n      case some(NAME)\n        shown = NAME\n        n = 1"),
        ("what was matched written in the case", "match picked\n      case some(NAME)\n        picked = none\n        shown = NAME\n      case none => n = 0"),
    ];
    let mut failures = Vec::new();
    for (name, written) in lines {
        let named = |case: &str| std::panic::catch_unwind(|| bytes(name, &program("{lines}", &written.replace("NAME", case))));
        match (named("p"), named("q")) {
            (Ok(p), Ok(q)) if p == q => {}
            (Ok(_), Ok(_)) => failures.push(format!("{name}: the case name changed the plan")),
            (p, q) => failures.push(format!("{name}: compiles {} {}", p.is_ok(), q.is_ok())),
        }
    }
    assert!(failures.is_empty(), "{failures:#?}");
}

/// The ids and places of what `source` is refused, or none.
fn outcome(source: &str) -> Vec<(String, u32, u32)> {
    outcome_of(&[("main.pr", source)])
}

/// The ids and places of what the program of `files`, its root in
/// `main.pr`, is refused, or none.
fn outcome_of(files: &[(&str, &str)]) -> Vec<(String, u32, u32)> {
    match compile(files, "main", &HEADER) {
        Ok(_) => Vec::new(),
        Err(refused) => {
            let mut said: Vec<(String, u32, u32)> = refused.refusals.iter().map(|refusal| (refusal.id.to_string(), refusal.at.start.line, refusal.at.start.column)).collect();
            said.sort();
            said
        }
    }
}

/// What is known of a name outside a case, that it or a field of it is
/// not `none`, is not known of the case name that hides it: a guard of
/// `a.value` says nothing of the case's `a.value`. The oracle is the
/// same program with the case name changed to one of the same length
/// that nothing has, refused alike, at the same places.
#[test]
fn a_case_name_hides_what_is_known_of_the_name() {
    let tops = "shape Item\n  value: option<string>\n\nfn shout(s: string): string = s\n\ncomponent App\n  state a: Item = Item(value=none)\n  state b: option<Item> = none\n  state shown = \"\"\n";
    let value = |name: &str| format!("{tops}  derive d = a.value != none ? match b {{ case some({name}) => shout({name}.value), case none => \"\" }} : \"\"\n");
    let lines = |name: &str| format!("{tops}  action go\n    if a.value != none\n      match b\n        case some({name}) => shown = shout({name}.value)\n        case none => shown = \"\"\n");
    for (place, program) in [("a value", &value as &dyn Fn(&str) -> String), ("lines", &lines)] {
        let hiding = outcome(&program("a"));
        assert!(!hiding.is_empty(), "{place}: the outer guard reached the case name's field");
        assert_eq!(hiding, outcome(&program("z")), "{place}: hiding and renamed are refused differently");
    }
}

/// What the case knows of the value matched, that it is not `none`, is
/// not known of the case name's own field of the same path: in
/// `match parent.child { case some(parent) => … }` the case's
/// `parent.child` is the matched child's `child`, which may be `none`,
/// in a value, in lines and in a view. The oracle is the same program
/// with the case name changed to one of the same length that nothing
/// has, refused alike, at the same places.
#[test]
fn a_case_name_is_not_known_by_what_its_match_knows() {
    let tops = "shape Child\n  child: option<string>\n\nshape Parent\n  child: option<Child>\n\nfn shout(s: string): string = s\n\n";
    let value = |name: &str| {
        format!("{tops}component App\n  state parent: Parent = Parent(child=none)\n  derive d = match parent.child {{ case some({name}) => shout({name}.child), case none => \"\" }}\n")
    };
    let lines = |name: &str| {
        format!(
            "{tops}component App\n  state parent: Parent = Parent(child=none)\n  state shown = \"\"\n  action go\n    match parent.child\n      case some({name}) => shown = shout({name}.child)\n      case none => shown = \"\"\n"
        )
    };
    for (place, program) in [("a value", &value as &dyn Fn(&str) -> String), ("lines", &lines)] {
        let hiding = outcome(&program("parent"));
        assert!(!hiding.is_empty(), "{place}: the match's knowledge reached the case name's field");
        assert_eq!(hiding, outcome(&program("qarent")), "{place}: hiding and renamed are refused differently");
    }
    let view = |name: &str| {
        format!(
            "{tops}component Panel\n  state parent: Parent = Parent(child=none)\n  view\n    column\n      match parent.child\n        case some({name}) => text shout({name}.child)\n        case none => text \"\"\n"
        )
    };
    let (hiding, renamed) = (view("parent"), view("qarent"));
    let hiding = outcome_of(&[("main.pr", MAIN), ("panel.pr", &hiding)]);
    assert!(!hiding.is_empty(), "a view: the match's knowledge reached the case name's field");
    assert_eq!(hiding, outcome_of(&[("main.pr", MAIN), ("panel.pr", &renamed)]), "a view: hiding and renamed are refused differently");
}

/// A case name reads the value matched as the `match` read it, whatever
/// its case knows when the name is read: a guard of `picked` inside the
/// case of `match (picked == none ? none : picked)` leaves `p` the value
/// matched, in a value and in a view.
#[test]
fn a_case_name_reads_the_value_its_match_read() {
    compiles(
        "component App\n  state picked: option<string> = none\n  derive d = match (picked == none ? none : picked) { case some(p) => picked != none ? p : \"\", case none => \"\" }\n",
    );
    let panel = "component Panel\n  state picked: option<string> = none\n  view\n    column\n      match (picked == none ? none : picked)\n        case some(p) => text (picked != none ? p : \"\")\n        case none => text \"\"\n";
    support::clean(&[("main.pr", MAIN), ("panel.pr", panel)], "main");
}

/// In a view, a case name that hides the value an outer `match` reads
/// leaves the outer case name reading that value. The oracle is the same
/// view with the inner case name changed to one nothing has: both give
/// the same plan.
#[test]
fn a_view_case_name_hides_the_value_an_outer_match_reads() {
    let panel = |name: &str| {
        format!(
            "component Panel\n  state a: option<string> = none\n  state c: option<string> = none\n  view\n    column\n      match a\n        case some(x)\n          column\n            match c\n              case some({name}) => text x\n              case none => text x\n        case none => text \"m\"\n"
        )
    };
    assert!(bytes("hiding", &panel("a")) == bytes("renamed", &panel("y")), "the inner case name changed what the outer one reads");
}

/// `match`es written as values one inside another, each matching
/// `some(x + x)` of the case name around it and naming its own case `x`:
/// each read of a case name reads a local, so each level adds the same
/// code. The oracle is the plan's size at three depths: its growth from
/// ten levels to twenty is its growth from twenty to thirty, give or take
/// the wider numbers a longer body's jumps take. Were the value matched
/// written again at each read, each level would double the plan.
#[test]
fn nested_case_names_grow_the_plan_linearly() {
    let panel = |depth: usize| {
        let mut value = "x".to_string();
        for _ in 0..depth {
            value = format!("match some(x + x) {{ case some(x) => {value}, case none => 0 }}");
        }
        format!("component Panel\n  state s: option<number> = none\n  derive d = match s {{ case some(x) => {value}, case none => 0 }}\n  view\n    column\n      text `${{d}}`\n")
    };
    let size = |depth: usize| bytes(&format!("{depth} levels"), &panel(depth)).len();
    let (ten, twenty, thirty) = (size(10), size(20), size(30));
    let (first, second) = (twenty.saturating_sub(ten), thirty.saturating_sub(twenty));
    assert!(first > 0 && second.abs_diff(first) <= first / 4, "the plan is {ten}, {twenty} and {thirty} bytes at 10, 20 and 30 levels");
}

/// How many instructions of each kind all the plan's code holds.
fn kinds(plan: &Plan) -> std::collections::HashMap<std::mem::Discriminant<Instr>, usize> {
    let mut counted = std::collections::HashMap::new();
    for instr in &plan.tables().code {
        *counted.entry(std::mem::discriminant(instr)).or_insert(0) += 1;
    }
    counted
}

/// The value matched is worked out once however many times the case name
/// is read: read four times, the plan holds three reads of a local, three
/// unwrappings and three sums more than read once, and every other
/// instruction as often, the reads of the list and the taking of its
/// item among them.
#[test]
fn a_case_name_reads_the_value_matched_once() {
    let panel = |value: &str| {
        format!("component Panel\n  state names: number[] = [1, 2]\n  derive d = match first(names) {{ case some(v) => {value}, case none => 0 }}\n  view\n    column\n      text `${{d}}`\n")
    };
    let once = kinds(&panel_plan("once", &panel("v")));
    let four = kinds(&panel_plan("four times", &panel("v + v + v + v")));
    let mut expected = once;
    for instr in [Instr::Local(0), Instr::Unwrap, Instr::Add] {
        *expected.entry(std::mem::discriminant(&instr)).or_insert(0) += 3;
    }
    assert_eq!(four, expected);
}

/// The code of each binding of the plan that works out a value matched
/// into a local.
fn hoisting_bindings(plan: &Plan) -> Vec<Vec<Instr>> {
    let tables = plan.tables();
    tables
        .bindings
        .iter()
        .map(|binding| {
            let start = binding.value.start as usize;
            tables.code[start..start + binding.value.len as usize].to_vec()
        })
        .filter(|code| code.iter().any(|instr| matches!(instr, Instr::SetLocal(_))))
        .collect()
}

/// A view's text under three `match`es, reading the outermost case name:
/// it compiles, its plan is the plan with that name renamed to one of the
/// same length, and the one body that reads it works out `a`, the value
/// the outermost `match` matched, and nothing else of the state.
#[test]
fn a_view_body_reads_the_outermost_of_three_case_names() {
    let panel = |name: &str| {
        format!(
            "component Panel\n  state a: option<string> = none\n  state b: option<string> = none\n  state c: option<string> = none\n  view\n    column\n      match a\n        case some({name})\n          column\n            match b\n              case some(y)\n                column\n                  match c\n                    case some(z) => text {name}\n                    case none => text \"c\"\n              case none => text \"b\"\n        case none => text \"a\"\n"
        )
    };
    assert!(bytes("x", &panel("x")) == bytes("w", &panel("w")), "renaming the outermost case name changed the plan");
    let plan = panel_plan("x", &panel("x"));
    let [body] = hoisting_bindings(&plan).try_into().unwrap_or_else(|bodies: Vec<_>| panic!("{bodies:?}"));
    let states: Vec<&Instr> = body.iter().filter(|instr| state_read(instr)).collect();
    assert_eq!(states, [&Instr::Own(0)], "{body:?}");
}

/// A view's text under three `match`es, each matching a value made of the
/// case name around it, reading the innermost: its body works out each
/// value matched once, the outermost first, each before the one that
/// reads it. The oracle is the order of the body's instructions, and the
/// plan of the same view with every case name renamed.
#[test]
fn a_view_body_works_out_the_outermost_value_matched_first() {
    let panel = |[x, y, z]: [&str; 3]| {
        format!(
            "component Panel\n  state a: option<string> = none\n  view\n    column\n      match a\n        case some({x})\n          column\n            match some(`${{{x}}}!`)\n              case some({y})\n                column\n                  match some(`${{{y}}}?`)\n                    case some({z}) => text {z}\n                    case none => text \"c\"\n              case none => text \"b\"\n        case none => text \"a\"\n"
        )
    };
    assert!(bytes("xyz", &panel(["x", "y", "z"])) == bytes("uvw", &panel(["u", "v", "w"])), "renaming the case names changed the plan");
    let plan = panel_plan("xyz", &panel(["x", "y", "z"]));
    let bodies = hoisting_bindings(&plan);
    let body = bodies.iter().find(|code| code.iter().filter(|instr| matches!(instr, Instr::SetLocal(_))).count() == 3).unwrap_or_else(|| panic!("{bodies:?}"));
    let set: Vec<(usize, u16)> = body.iter().enumerate().filter_map(|(at, instr)| if let Instr::SetLocal(local) = instr { Some((at, *local)) } else { None }).collect();
    let first_read = |local: u16| body.iter().position(|instr| *instr == Instr::Local(local)).unwrap_or_else(|| panic!("local {local} is never read: {body:?}"));
    let state = body.iter().position(state_read).unwrap_or_else(|| panic!("`a` is never read: {body:?}"));
    // `a` is read first, then each value is set and read by the next.
    assert!(state < set[0].0, "{body:?}");
    assert!(set[0].0 < first_read(set[0].1) && first_read(set[0].1) < set[1].0, "{body:?}");
    assert!(set[1].0 < first_read(set[1].1) && first_read(set[1].1) < set[2].0, "{body:?}");
    assert!(set[2].0 < first_read(set[2].1), "{body:?}");
}

/// A case name whose `match` is not around it is a fault of the emitter,
/// never code that reads another body's local: a checked tree made by
/// hand, its one read given an id no `match` gives, is not written.
#[test]
fn a_case_name_read_out_of_reach_is_a_fault() {
    let panel = "component Panel\n  state picked: option<string> = none\n  derive d = match picked { case some(p) => p, case none => \"x\" }\n  view\n    column\n      text d\n";
    let mut checked = check(&[("main.pr", MAIN), ("panel.pr", panel)], "main").unwrap_or_else(|refused| panic!("{refused:#?}"));
    let component = checked.components.iter_mut().find(|component| component.name.text == "Panel").expect("the panel");
    let value = &mut component.derives[0].value;
    let ExprKind::Match { cases, .. } = &mut value.kind else { panic!("{value:?}") };
    let mut moved = 0;
    for case in cases.iter_mut() {
        if let ExprKind::Read(Read::Matched(id)) = &mut case.value.kind {
            *id += 1000;
            moved += 1;
        }
    }
    assert_eq!(moved, 1, "the case name's one read");
    let refused = emit(&checked, &HEADER).expect_err("a read out of reach is written");
    assert!(refused.faults.iter().any(|fault| fault.detail.contains("out of reach")), "{refused:#?}");
}

/// `submit` beneath a check, inside `case some(v)`, by the rules of
/// `submit.unchecked` and `submit.changed`: `v` is checked and no line
/// sets it, so `submit(v)` stands though a line sets what was matched;
/// and `answers` itself, an option, is never submitted: `submit(answers)`
/// is refused `submit.value`, whose message says to take it apart with
/// `match` (as `valid(answers)` is refused).
#[test]
fn a_case_name_is_checked_and_submitted_as_itself() {
    let program = |lines: &str| {
        format!(
            "use app_opened from \"nux/app\"\nuse submit from \"nuxie/responses\"\n\nshape Intake\n  email: string  required  format=\"email\"\n\ncomponent App\n  state answers: option<Intake> = none\n\n  on app_opened\n    finish\n\n  action finish\n    match answers\n      case some(v)\n{lines}      case none\n"
        )
    };
    compiles(&program("        if valid(v)\n          answers = some(Intake(email=\"\"))\n          submit(v)\n"));
    let other = program("        if valid(v)\n          answers = some(Intake(email=\"\"))\n          submit(answers)\n");
    refused_at(&other, "submit.value", "answers)", 0);
}

/// Steps that wait inside a case whose name hides a `let` of the steps:
/// after the wait the case reads its name, and after the case the steps
/// read the `let`. The oracle is the server program of the same steps
/// with the case name changed to one of the same length that nothing
/// has.
#[test]
fn steps_that_wait_inside_a_case_read_both_names_after() {
    let program = |name: &str| {
        format!(
            "shape Contact\n  id: string\n\nsend create_contact(email: string, source: string): Contact  needs server\nsend keep_text(t: string)  needs server\n\nsend probe(email: string, note: option<string>)  needs server\n  let tag = \"plain\"\n  match note\n    case some({name})\n      let made = create_contact(email=email, source={name})\n      keep_text(t=`${{made.id}} ${{{name}}}`)\n    case none\n      keep_text(t=tag)\n  keep_text(t=tag)\n\nevent client started()\n\ncomponent App\n  on started\n    leave\n  action leave\n    exit\n"
        )
    };
    let server = |source: &str| {
        let (_, server, _) = compile_with_server(&[("main.pr", source)], "main", &HEADER).unwrap_or_else(|refused| panic!("{source}\n{refused:#?}"));
        let server = server.expect("a server program");
        encode_plan(server.tables()).expect("the server program encodes")
    };
    assert!(server(&program("tag")) == server(&program("tog")), "a case name that hides a `let` changed what the steps read");
}

/// What compiling `source` as the program `main` gives: nothing when it
/// compiles, and otherwise the ids of what was refused, a fault as
/// `fault`, in order.
fn compiled(source: &str) -> Result<(), Vec<&'static str>> {
    compile(&[("main.pr", source)], "main", &HEADER).map(|_| ()).map_err(|refused| {
        let mut ids: Vec<&'static str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
        ids.extend(refused.faults.iter().map(|_| "fault"));
        ids.sort_unstable();
        ids
    })
}

/// A program whose root opens `Home`, a page of plans, with `{home}` the
/// lines of `Home`'s view and `{state}` a member line of `Card`, which
/// `Home` shows once with the prop `p` given.
const ANALYSED: &str = "\
routes nav
  home \"/\"

shape Plan
  id: string
  title: string

component App
  view
    for e in stack(nav) key=e.id
      Home(plans=[Plan(id=\"y\", title=\"Yearly\")])

component Home
  props
    plans: Plan[]
  state picked: option<string> = none
  view
    column
      Card(p=some(\"b\"))
{home}
component Card
  props
    p: option<string>
  {state}
  view
    column
      text \"card\"

component Row
  props
    title: string
  view
    text title
";

/// [`ANALYSED`] with its open places filled.
fn analysed(home: &str, state: &str) -> String {
    ANALYSED.replace("{home}", home).replace("{state}", state)
}

/// A read of a case name has every property of what its `match` matched:
/// each analysis that walks a value says of it what it says of that
/// value. The oracle is not the compiler's rule but the same program with
/// what was matched written out where the case name is read: each pair
/// compiles, or is refused the same ids. One row for each analysis a
/// program can reach with a case name; the rest are named in the PR.
#[test]
fn a_case_name_reads_as_what_its_match_matched() {
    let plain_home = "      text \"home\"\n";
    let plain_state = "state s = \"\"";
    // (analysis, the program reading a case name, the same with what was
    // matched written in its place)
    let rows: [(&str, String, String); 6] = [
        (
            "a state's start is fixed: a written value matched",
            "component App\n  state label = match some(\"x\") { case some(v) => v, case none => \"\" }\n".into(),
            "component App\n  state label = match some(\"x\") { case some(v) => \"x\", case none => \"\" }\n".into(),
        ),
        (
            "a state's start is fixed: a state matched is not",
            "component App\n  state other = \"a\"\n  state label = match some(other) { case some(v) => v, case none => \"\" }\n".into(),
            "component App\n  state other = \"a\"\n  state label = match some(other) { case some(v) => other, case none => \"\" }\n".into(),
        ),
        (
            "a state's start is fixed: a component's optional prop matched",
            analysed(plain_home, "state s = match p { case some(v) => v, case none => \"\" }"),
            analysed(plain_home, "state s = match p { case some(v) => match p { case some(w) => w, case none => \"\" }, case none => \"\" }"),
        ),
        (
            "a row's key reads its item: a field of the item matched in the key",
            analysed(
                "      for plan in plans key=(match some(plan.id) { case some(id) => id, case none => \"missing\" })\n        Row(title=plan.title)\n",
                plain_state,
            ),
            analysed(
                "      for plan in plans key=(match some(plan.id) { case some(id) => plan.id, case none => \"missing\" })\n        Row(title=plan.title)\n",
                plain_state,
            ),
        ),
        (
            "a row's key reads its item: a state a view's `match` matched",
            analysed(
                "      match picked\n        case some(x)\n          column\n            for plan in plans key=x\n              Row(title=plan.title)\n        case none => text \"none\"\n",
                plain_state,
            ),
            analysed(
                "      match picked\n        case some(x)\n          column\n            for plan in plans key=(match picked { case some(y) => y, case none => \"\" })\n              Row(title=plan.title)\n        case none => text \"none\"\n",
                plain_state,
            ),
        ),
        (
            "a row's key reads its item: what a view's `match` matched, written out",
            analysed(
                "      match some(\"k\")\n        case some(x)\n          column\n            for plan in plans key=x\n              Row(title=plan.title)\n        case none => text \"none\"\n",
                plain_state,
            ),
            analysed(
                "      match some(\"k\")\n        case some(x)\n          column\n            for plan in plans key=\"k\"\n              Row(title=plan.title)\n        case none => text \"none\"\n",
                plain_state,
            ),
        ),
    ];
    for (analysis, case_name, in_place) in &rows {
        assert_eq!(compiled(case_name), compiled(in_place), "{analysis}\n{case_name}");
    }
    // The table holds programs the rule takes and programs it refuses, so
    // it tells its two answers apart.
    assert!(rows.iter().any(|(_, _, in_place)| compiled(in_place).is_ok()));
    assert!(rows.iter().any(|(_, _, in_place)| compiled(in_place).is_err()));
}

/// A table program with a place for a type wherever one is written:
/// `{top}` above the root, `{members}` among the root's members, `{props}`
/// among `Page`'s props and `{use}` after `label` where the root uses
/// `Page`. `Box` holds an entry.
const TABLED: &str = r#"routes nav
  a "/a/:id"

event client started()

shape Box
  n: number
  at: Entry
{top}
component App
  on started
    begin

  state seen = ""
{members}
  action begin
    nav = push(nav, path("a", "x"))

  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      Page(close=close, label="x"{use})

component Page
  props
    close: action
    label: string
{props}
  view
    column
      text label id="label"
      button id="close" press=close
        text "Close"
"#;

/// [`TABLED`] with each of `holes` filled, a type written for `{T}` and
/// a value for `{V}` in each, and every other hole left empty.
fn tabled(holes: &[(&str, &str)], ty: &str, value: &str) -> String {
    let mut source = TABLED.to_string();
    for (hole, text) in holes {
        source = source.replace(hole, &text.replace("{T}", ty).replace("{V}", value));
    }
    for hole in ["{top}", "{members}", "{props}", "{use}"] {
        source = source.replace(hole, "");
    }
    source
}

/// Where `written` is, found first after `anchor` in `source`: from its
/// first character to just past its last.
fn span_after(source: &str, anchor: &str, written: &str) -> Span {
    let (from, _) = source.match_indices(anchor).next().unwrap_or_else(|| panic!("{anchor:?} is not in\n{source}"));
    let from = from + anchor.len();
    let offset = from + source[from..].find(written).unwrap_or_else(|| panic!("{written:?} is not after {anchor:?} in\n{source}"));
    let before = &source[..offset];
    let line = u32::try_from(before.matches('\n').count() + 1).unwrap();
    let column = u32::try_from(before.rsplit('\n').next().unwrap_or("").chars().count() + 1).unwrap();
    let length = u32::try_from(written.chars().count()).unwrap();
    Span::new(Pos::new(line, column), Pos::new(line, column + length))
}

fn shown_span(at: Span) -> String {
    format!("{}:{}-{}:{}", at.start.line, at.start.column, at.end.line, at.end.column)
}

/// One place a type is refused for what it is, wherever it is written:
/// the holes of [`TABLED`] it fills, the text the type is written after,
/// and each form of the type tried, with the value `{V}` takes.
struct Marked {
    what: &'static str,
    id: &'static str,
    holes: &'static [(&'static str, &'static str)],
    anchor: &'static str,
    forms: &'static [(&'static str, &'static str)],
}

const MARKED: &[Marked] = &[
    Marked {
        what: "a prop holds a router only as itself",
        id: "router.value",
        holes: &[("{props}", "    at: {T}\n"), ("{use}", ", at={V}")],
        anchor: "    at: ",
        forms: &[("option<Router>", "none"), ("option<Router>[]", "[]")],
    },
    Marked {
        what: "a read of a source that states no answer holds no entry",
        id: "entry.value",
        holes: &[("{top}", "source quote()  needs server\n"), ("{members}", "  resource held: {T} = quote()\n")],
        anchor: "resource held: ",
        forms: &[("option<Entry>", ""), ("option<Entry>[]", ""), ("option<Box>", "")],
    },
    Marked {
        what: "a read of a source that states no answer holds no router",
        id: "router.value",
        holes: &[("{top}", "source quote()  needs server\n"), ("{members}", "  resource held: {T} = quote()\n")],
        anchor: "resource held: ",
        forms: &[("option<Router>", "")],
    },
    Marked {
        what: "a send is handed no entry",
        id: "entry.value",
        holes: &[("{top}", "send tell(at: {T})  needs server\n")],
        anchor: "tell(at: ",
        forms: &[("option<Entry>", ""), ("option<Box>", "")],
    },
    Marked {
        what: "a shape holds no router",
        id: "router.value",
        holes: &[("{top}", "shape Held\n  at: {T}\n")],
        anchor: "shape Held\n  at: ",
        forms: &[("option<Router>", "")],
    },
    Marked {
        what: "a map holds no shape that holds an entry",
        id: "entry.value",
        holes: &[("{top}", "shape Outer\n  all: map(enum<\"a\", \"b\">, {T})\n")],
        anchor: "all: map(enum<\"a\", \"b\">, ",
        forms: &[("option<Box>", "")],
    },
    Marked {
        what: "a state holds no location",
        id: "location.value",
        holes: &[("{members}", "  state where: {T} = none\n")],
        anchor: "state where: ",
        forms: &[("option<Location>", "")],
    },
    Marked {
        what: "only a prop holds an action",
        id: "action.held",
        holes: &[("{members}", "  state go: {T} = none\n")],
        anchor: "state go: ",
        forms: &[("option<action>", "")],
    },
];

/// A type refused for where it stands is marked as written, the whole
/// of it: what an option holds is marked as the option, and inside a
/// list the option the list holds.
#[test]
fn a_type_an_option_holds_is_marked_as_the_whole_option() {
    let mut failures = Vec::new();
    for row in MARKED {
        for &(form, value) in row.forms {
            let source = tabled(row.holes, form, value);
            let refusals = support::refused(&[("main.pr", &source)], "main");
            // The option, which a list may hold.
            let at = span_after(&source, row.anchor, form.trim_end_matches("[]"));
            let marks = refusals.iter().filter(|refusal| refusal.id == row.id).map(|refusal| shown_span(refusal.at)).collect::<Vec<_>>();
            if !refusals.iter().any(|refusal| refusal.id == row.id && refusal.at == at) {
                failures.push(format!("{}, `{form}`: {} at {}, marked {marks:?}", row.what, row.id, shown_span(at)));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A word written as a type that is no type here is marked at the word
/// inside the option around it, so an edit of the word writes only the
/// word.
#[test]
fn a_word_that_is_no_type_is_marked_at_the_word_inside_an_option() {
    // (what, the word, the option written around it)
    let rows = [
        ("a shape's name misspelled", "Bxo", "option<Bxo>"),
        ("a state's name", "seen", "option<seen>"),
        ("`map` written alone", "map", "option<map>"),
    ];
    let mut failures = Vec::new();
    for (what, word, form) in rows {
        let holes: &[(&str, &str)] = &[("{members}", "  state kept: {T} = none\n")];
        let source = tabled(holes, form, "");
        let refusals = support::refused(&[("main.pr", &source)], "main");
        let at = span_after(&source, "state kept: ", word);
        let [refusal] = refusals.as_slice() else { panic!("{what}: one refusal of `{form}`\n{refusals:#?}") };
        if refusal.at != at {
            failures.push(format!("{what}: marked {}, not at `{word}`, {}", shown_span(refusal.at), shown_span(at)));
        }
        if let Some(edit) = refusal.write.as_ref().filter(|edit| edit.at != at) {
            failures.push(format!("{what}: the edit of `{form}` writes at {}, not at `{word}`", shown_span(edit.at)));
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// A page with a value of each type the rows below show: `{derive}` is
/// what `d` derives and `{content}` the content of the first `text`.
const SHOWN: &str = "routes nav
  page \"/\"

event client opened()

fn twice(x: number): number = x * 2

component App
  on opened
    open

  action open
    nav = push(nav, path(\"page\"))

  view
    for e in stack(nav) key=e.id
      Page()

component Page
  state guess: option<number> = none
  state maybe: option<string> = none
  state count = 0
  state counts: number[] = [1]
  state flag = false
  state note = \"\"
  state names: string[] = [\"a\"]
  derive d = {derive}
  action go
    note = \"x\"
  view
    column
      text {content}
      button press=go
        text \"Go\"
";

/// [`SHOWN`] with `hole` holding `text` and every other hole what it
/// holds when a row leaves it.
fn shown_with(hole: &str, text: &str) -> String {
    let mut source = SHOWN.replace(hole, text);
    for (hole, plain) in [("{derive}", "count"), ("{content}", "\"x\"")] {
        source = source.replace(hole, plain);
    }
    source
}

/// A number shown as text is offered the template that shows it, the
/// whole value as written in `${ }`, whatever form the value is written
/// in: a name, a call, and a `match` that takes an option apart, on its
/// own and handed to a call. One refusal each, with an edit that writes
/// the value as written inside the template, and the edited program
/// checks clean. (Set into a state, a `match` is refused at each case's
/// value, so that place has no row here.)
#[test]
fn a_number_a_match_gives_as_text_is_offered_the_template() {
    let rows = [
        "count",
        "twice(count)",
        "(match guess { case some(g) => g, case none => 5 })",
        "twice(match guess { case some(g) => g, case none => 5 })",
        "(match first(counts) { case some(c) => c, case none => 0 })",
        "(match counts.at(0) { case some(c) => c, case none => 0 })",
        "(match some(count) { case some(c) => c, case none => 0 })",
    ];
    let compiles = |source: &str| check(&[("main.pr", source)], "main").is_ok();
    assert!(compiles(&shown_with("{content}", "\"x\"")), "the plain program compiles");
    let mut failures = Vec::new();
    {
        for value in rows {
            let source = shown_with("{content}", value);
            let refusals = support::refused(&[("main.pr", &source)], "main");
            let inner = value.strip_prefix('(').and_then(|value| value.strip_suffix(')')).unwrap_or(value);
            let template = format!("`${{{inner}}}`");
            let at = span_after(&source, "text ", value);
            let [refusal] = refusals.as_slice() else {
                failures.push(format!("`{value}`: one refusal, found {refusals:#?}"));
                continue;
            };
            let edit = refusal.write.as_ref().map(|edit| (shown_span(edit.at), edit.text.as_str()));
            if refusal.id != "type.mismatch" || refusal.written != Some(Written::NumberAsText) || edit != Some((shown_span(at), template.as_str())) {
                failures.push(format!("`{value}`: {} ({:?}) with the edit {edit:?}, not {template} at {}", refusal.id, refusal.written, shown_span(at)));
                continue;
            }
            let edited = support::with_edit(&source, refusal.write.as_ref().unwrap());
            if !compiles(&edited) {
                failures.push(format!("`{value}`: the edited program is refused\n{edited}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Each edit that writes a value the author wrote back into the program
/// takes the option forms, `some(…)`, `first(xs)`, `xs.at(i)` and a
/// `match`, as it takes a name: a choice written with `if … then … else`
/// is offered the same choice with `?` and `:`, and a value asked as a
/// condition is offered the comparison that asks it. The oracle is the
/// same place with a name of the same type: the same refusals, an edit
/// where it has one, and each edit gives a program that checks clean.
/// (A `match` asked as a condition is refused at each case's value, so
/// it has no row here.)
#[test]
fn an_edit_that_writes_a_value_back_takes_the_option_forms() {
    // (what, hole, a name's form, an option form)
    let rows = [
        ("a choice of a `match`", "{derive}", "if flag then count else 0", "if flag then match guess { case some(g) => g, case none => 5 } else 0"),
        ("a choice of `first`", "{derive}", "if flag then maybe else none", "if flag then first(names) else none"),
        ("a choice of `.at`", "{derive}", "if flag then maybe else none", "if flag then names.at(0) else none"),
        ("a choice of `some`", "{derive}", "if flag then maybe else none", "if flag then some(note) else none"),
        ("a condition of `first`", "{derive}", "maybe ? 1 : 2", "first(names) ? 1 : 2"),
        ("a condition of `.at`", "{derive}", "maybe ? 1 : 2", "names.at(0) ? 1 : 2"),
        ("a condition of `some`", "{derive}", "maybe ? 1 : 2", "some(note) ? 1 : 2"),
    ];
    let mut failures = Vec::new();
    for (what, hole, today, option) in rows {
        let today_source = shown_with(hole, today);
        let option_source = shown_with(hole, option);
        let today_refusals = support::refused(&[("main.pr", &today_source)], "main");
        let option_refusals = support::refused(&[("main.pr", &option_source)], "main");
        let said = |refusals: &[Refusal]| refusals.iter().map(|refusal| (refusal.id, refusal.written, refusal.write.is_some())).collect::<Vec<_>>();
        if said(&today_refusals) != said(&option_refusals) {
            failures.push(format!("{what}: `{today}` is refused {:?}, `{option}` {:?}", said(&today_refusals), said(&option_refusals)));
        }
        for refusal in &option_refusals {
            let Some(edit) = &refusal.write else { continue };
            let edited = support::with_edit(&option_source, edit);
            if let Err(refused) = check(&[("main.pr", &edited)], "main") {
                let ids: Vec<&str> = refused.refusals.iter().map(|refusal| refusal.id).collect();
                failures.push(format!("{what}: the edit of {} writes {:?}, and the program is refused {ids:?}", refusal.id, edit.text));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

/// Whether the edit `refusal`, one of `refused`, the refusals of the one
/// file `source`, carries holds: the program with it in place compiles, or
/// is refused only what `source` was refused elsewhere, each place read
/// past the edit ([`support::moved`]); that refusal is not among them.
fn edit_holds(source: &str, refused: &[Refusal], refusal: &Refusal) -> Result<(), String> {
    let Some(edit) = &refusal.write else { return Ok(()) };
    let edited = support::with_edit(source, edit);
    let Err(after) = check(&[("main.pr", edited.as_str())], "main") else { return Ok(()) };
    let before: Vec<(&str, Pos)> = refused.iter().filter(|other| !std::ptr::eq(*other, refusal)).map(|other| (other.id, support::moved(other.at.start, edit))).collect();
    let new: Vec<String> = after
        .refusals
        .iter()
        .filter(|other| !before.contains(&(other.id, other.at.start)))
        .map(|other| format!("{} at {}:{}: {}", other.id, other.at.start.line, other.at.start.column, other.message))
        .collect();
    if new.is_empty() { Ok(()) } else { Err(format!("the edit `{}` gives\n{edited}\nrefused {new:?}", edit.text)) }
}

/// What a row of [`every_edit_an_option_form_offers_holds`] requires of
/// the refusal of its id: its edit, written so, or none, or either.
enum Offered {
    Edit(&'static str),
    NoEdit,
    Either,
}

/// A program of shapes `top`, then the component `App` with `members`.
fn app(top: &str, members: &str) -> String {
    format!("{top}component App\n{members}")
}

const USER: &str = "shape User\n  nick: option<string>\n  name: string\n\n";

/// Each edit an old option form is given holds ([`edit_holds`]): the
/// program with it in place is refused neither that refusal there nor
/// anything it was not refused already, the promise of every edit; where
/// it would not hold, the refusal keeps its fix and has no edit. The rows
/// are review round 1's failing inputs (a field that is an option already
/// read with `?.`; `??` with an option on the right, after a `?.`, after a
/// value that is never `none`, twice, and before `[]`; a name a case would
/// give that is a word of the language or names something else; a list in
/// brackets read at a place; an `else` whose lines set the value matched)
/// and their neighbors. Where the common form is written, the edit is
/// offered and is the one shown.
#[test]
fn every_edit_an_option_form_offers_holds() {
    let maybes = "  state a: option<string> = none\n  state b: option<string> = none\n  state c = \"c\"\n  state maybe: option<number> = none\n  state n = 0\n";
    let lists = "  state flag = true\n  state xs = [1, 2]\n  state ys = [3, 4]\n";
    let valid_rows: Vec<(&str, String)> = vec![
        ("a field that is an option, read with `?.`", app(USER, "  state who: option<User> = none\n  derive shown = who?.nick\n")),
        ("a field read with `?.`", app(USER, "  state who: option<User> = none\n  derive shown = who?.name\n")),
        ("`??` with a plain value on the right", app("", &format!("{maybes}  derive d = maybe ?? 0\n"))),
        ("`??` with an option on the right", app("", &format!("{maybes}  derive d = a ?? b\n"))),
        ("`??` after `?.` of a field that is an option", app(USER, "  state who: option<User> = none\n  derive shown = who?.nick ?? \"anon\"\n")),
        ("`??` after `?.` of a field that is an option with an option on the right", app(USER, "  state who: option<User> = none\n  state backup: option<string> = none\n  derive shown = who?.nick ?? backup\n")),
        ("`??` after `?.` of a plain field", app(USER, "  state who: option<User> = none\n  derive shown = who?.name ?? \"anon\"\n")),
        ("`??` after `?.` of a plain field with an option on the right", app(USER, "  state who: option<User> = none\n  state backup: option<string> = none\n  derive shown = who?.name ?? backup\n")),
        ("`??` twice", app("", &format!("{maybes}  derive d = a ?? b ?? c\n"))),
        ("`?.` then `??` twice", app(USER, "  state who: option<User> = none\n  state b: option<string> = none\n  derive d = who?.nick ?? b ?? \"anon\"\n")),
        ("chained `?.`", app(&format!("shape Outer\n  inner: option<User>\n\n{USER}"), "  state outer: option<Outer> = none\n  derive d = outer?.inner?.name\n")),
        ("chained `?.` before `??`", app(&format!("shape Outer\n  inner: option<User>\n\n{USER}"), "  state outer: option<Outer> = none\n  derive d = outer?.inner?.name ?? \"anon\"\n")),
        ("`??` before `[]` in an action", app("", "  state maybe_xs: option<number[]> = none\n  state xs: number[] = []\n  action act\n    xs = maybe_xs ?? []\n")),
        ("`??` on a field named by a word of the language", app("shape Record\n  exit: option<string>\n\n", "  state r = Record(exit=none)\n  derive a = r.exit ?? \"home\"\n")),
        ("`??` on a field whose name names a state", app(USER, "  state who = User(nick=none, name=\"x\")\n  state nick = \"x\"\n  derive a = who.nick ?? \"anon\"\n")),
        ("`??` after `?.` when right side reads the subject", app(USER, "  state who: option<User> = none\n  derive d = who?.nick ?? (who == none ? \"no\" : \"yes\")\n")),
        ("a parenthesized conditional before `?.`", app(USER, "  state flag = true\n  state a: option<User> = none\n  state b: option<User> = none\n  derive shown = (flag ? a : b)?.name\n")),
    ];
    for (what, source) in &valid_rows {
        check(&[("main.pr", source.as_str())], "main").unwrap_or_else(|refused| panic!("{what} should compile:\n{source}\n{refused:#?}"));
    }

    let rows: Vec<(&str, String, &str, Offered)> = vec![
        ("`??` with an option on the right, where a plain value is wanted", "fn pick(a: option<string>, b: option<string>): string = a ?? b\ncomponent App\n".to_string(), "optional.unguarded", Offered::Either),
        ("`?.` on a plain value, plain field", app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive shown = who?.name\n"), "option.question_dot", Offered::Edit("who.name")),
        ("`?.` on a plain value, option field", app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive shown = who?.nick\n"), "option.question_dot", Offered::Edit("who.nick")),
        ("`?.` on a parenthesized plain conditional", app(USER, "  state flag = true\n  state a = User(nick=none, name=\"Ada\")\n  state b = User(nick=none, name=\"Bob\")\n  derive shown = (flag ? a : b)?.name\n"), "option.question_dot", Offered::Edit("(flag ? a : b).name")),
        ("`??` after `?.` on a plain value, plain field", app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive shown = who?.name ?? \"anon\"\n"), "option.question_dot", Offered::NoEdit),
        ("`??` after `?.` on a plain value, plain field, option right", app(USER, "  state who = User(nick=none, name=\"Ada\")\n  state backup: option<string> = none\n  derive shown = who?.name ?? backup\n"), "option.question_dot", Offered::NoEdit),
        ("`??` after `?.` on a plain value, option field, plain right", app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive shown = who?.nick ?? \"anon\"\n"), "option.question_dot", Offered::Edit("who.nick")),
        ("`??` after `?.` on a plain value, option field, option right", app(USER, "  state who = User(nick=none, name=\"Ada\")\n  state backup: option<string> = none\n  derive shown = who?.nick ?? backup\n"), "option.question_dot", Offered::Edit("who.nick")),
        ("`??` after a value that is never `none`", app("", &format!("{maybes}  derive d = n ?? 0\n")), "optional.coalesce_subject", Offered::Edit("n")),
        ("`??` after a plain value with an option on the right", app("", &format!("{maybes}  derive d = n ?? maybe\n")), "optional.coalesce_subject", Offered::Edit("some(n)")),
        ("`??` after a plain value with a mismatched right side", app("", &format!("{maybes}  derive d = n ?? \"oops\"\n")), "optional.coalesce_subject", Offered::NoEdit),
        ("`?.` followed by `.` on an option", app(&format!("shape Outer\n  inner: User\n\n{USER}"), "  state outer: option<Outer> = none\n  derive d = outer?.inner.name\n"), "optional.unguarded", Offered::NoEdit),
        ("`?.` followed by `.` on a plain value", app(&format!("shape Outer\n  inner: User\n\n{USER}"), "  state outer = Outer(inner=User(nick=none, name=\"Ada\"))\n  derive d = outer?.inner.name\n"), "option.question_dot", Offered::Edit("outer.inner")),
        ("`??` before `[]` in a state start", app("", "  state maybe_xs: option<number[]> = none\n  state xs: number[] = maybe_xs ?? []\n"), "state.start_not_fixed", Offered::NoEdit),
        ("a list in brackets read at a place", app("", &format!("{lists}  derive second = (flag ? xs : ys)[1]\n")), "list.index", Offered::Edit("(flag ? xs : ys).at(1)")),
        ("a list in brackets read at 0", app("", &format!("{lists}  derive one = (flag ? xs : ys)[0]\n")), "list.index", Offered::Edit("first(flag ? xs : ys)")),
        ("a list read at 0 when the author declares `fn first`", app("fn first(xs: number[]): option<number> = some(999)\n\n", &format!("{lists}  derive one = xs[0]\n")), "list.index", Offered::Edit("xs.at(0)")),
        ("a list in brackets read at 0 when the author declares `fn first`", app("fn first(xs: number[]): option<number> = some(999)\n\n", &format!("{lists}  derive one = (flag ? xs : ys)[0]\n")), "list.index", Offered::Edit("(flag ? xs : ys).at(0)")),
        ("a list read at a place", app("", &format!("{lists}  derive third = xs[2]\n")), "list.index", Offered::Edit("xs.at(2)")),
        // The program is refused the read of `.name` already, at the same
        // place, so the edit adds nothing.
        ("a list's item read on", app(USER, "  state people: User[] = []\n  derive shown = people[0].name\n"), "list.index", Offered::Either),
        ("a list's item compared", app(USER, "  state people: User[] = []\n  derive alone = people[0] == none\n"), "list.index", Offered::Edit("first(people)")),
        (
            "an `else` whose lines set the value matched",
            app("", "  state picked: option<number> = none\n  action act\n    match picked\n      case none => picked = some(0)\n      else -> picked = none\n"),
            "match.case_form",
            Offered::Edit("case some(picked_value) =>"),
        ),
        (
            "an `else` whose lines read the value matched",
            app("", "  state picked: option<number> = none\n  state n = 0\n  action act\n    match picked\n      case none => n = 0\n      else -> n = picked + 1\n"),
            "match.case_form",
            Offered::Edit("case some(picked) =>"),
        ),
        (
            "cases with `=>` and their lines beneath",
            app("", "  state picked: option<number> = none\n  state n = 0\n  action act\n    match picked\n      case some(p) =>\n        n = p\n      case none =>\n        n = 0\n"),
            "match.case_form",
            Offered::Edit("case some(p)"),
        ),
        ("an option compared with a plain value", app("", &format!("{maybes}  derive same = a == c\n")), "option.value_needed", Offered::Edit("some(c)")),
        (
            "an option of an enum compared with a value of another enum",
            app("", "  state a: option<enum<\"x\", \"y\">> = none\n  state b: enum<\"y\", \"z\"> = \"y\"\n  derive same = a == b\n"),
            "option.value_needed",
            Offered::Edit("some(b)"),
        ),
        ("a plain value beside `none` in untyped `? :`", app("", &format!("{maybes}  derive d = true ? 2 : none\n")), "option.value_needed", Offered::Edit("some(2)")),
        ("a type with a `?` after it", app("", "  state s: string? = none\n"), "option.question_mark", Offered::Edit("option<string>")),
        ("a type with a `?` after it, read as plain", app("", "  state s: string? = none\n  derive t = s + \"!\"\n"), "option.question_mark", Offered::Either),
        // Round 2 findings: `prop.optional_action`, parenthesized `??`
        // subject, `send`/`refresh` in an `else` arm, `NumberAsText` and
        // enum member edits targeting `option<…>`.
        (
            "an optional action prop filled with a real action",
            ACTION_PROP.replace("{close}", "option<action>"),
            "prop.optional_action",
            Offered::Edit("action"),
        ),
        (
            "an optional action prop filled with `none`",
            ACTION_PROP.replace("{close}", "option<action>").replace("Home(close=leave)", "Home(close=none)"),
            "prop.optional_action",
            Offered::NoEdit,
        ),
        (
            "an optional action prop holding an action parameter",
            ACTION_PROP.replace("{close}", "option<action(action)>"),
            "prop.optional_action",
            Offered::NoEdit,
        ),
        (
            "an unparenthesized `??` inside `? :`",
            app("", "  state flag = true\n  derive d = (flag ? true : false) ?? false ? false : true\n"),
            "syntax.expected",
            Offered::NoEdit,
        ),
        (
            "an `else` arm that sends into the matched mutation",
            "shape Receipt\n  id: string\n\nsend purchase(): Receipt  needs client\n\ncomponent App\n  mutation bought: Receipt\n  action act\n    match bought\n      case none => exit\n      else\n        send bought = purchase()\n".to_string(),
            "match.case_form",
            Offered::Edit("case some(bought_value)"),
        ),
        (
            "an `else` arm that refreshes the matched resource",
            "shape Account\n  id: string\n\nsource fetch(): option<Account>  needs server\n\ncomponent App\n  resource account: option<Account> = fetch()\n  action act\n    match account\n      case none => exit\n      else\n        refresh account\n".to_string(),
            "match.case_form",
            Offered::Edit("case some(account_value)"),
        ),
        (
            "a number where `option<string>` is wanted",
            app("", "  state note: option<string> = 42\n"),
            "type.mismatch",
            Offered::Edit("`${42}`"),
        ),
        (
            "a misspelled enum string where `option<enum<…>>` is wanted",
            app("", "  state plan: option<enum<\"free\", \"pro\">> = \"fro\"\n"),
            "enum.not_member",
            Offered::Edit("\"pro\""),
        ),
        (
            "a bare enum member where `option<enum<…>>` is wanted",
            app("", "  state plan: option<enum<\"free\", \"pro\">> = pro\n"),
            "value.unquoted",
            Offered::Edit("\"pro\""),
        ),
        (
            "a misspelled bare enum member where `option<enum<…>>` is wanted",
            app("", "  state plan: option<enum<\"free\", \"pro\">> = fro\n"),
            "enum.not_member",
            Offered::Edit("\"pro\""),
        ),
        (
            "an option of an enum compared with a misspelled plain member",
            app("", "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive same = plan == \"fro\"\n"),
            "enum.not_member",
            Offered::Edit("some(\"pro\")"),
        ),
        (
            "an option of an enum compared with `some` of a misspelled member",
            app("", "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive same = plan == some(\"fro\")\n"),
            "enum.not_member",
            Offered::Edit("\"pro\""),
        ),
    ];
    let mut failures = Vec::new();
    let mut offered = 0;
    for (what, source, id, want) in &rows {
        let refused = match check(&[("main.pr", source.as_str())], "main") {
            Ok(_) => {
                failures.push(format!("{what}: compiles"));
                continue;
            }
            Err(refused) => refused.refusals,
        };
        for refusal in &refused {
            offered += usize::from(refusal.write.is_some());
            if let Err(problem) = edit_holds(source, &refused, refusal) {
                failures.push(format!("{what}: the edit of {} does not hold: {problem}", refusal.id));
            }
        }
        let Some(first) = refused.iter().find(|refusal| refusal.id == *id) else {
            let ids: Vec<&str> = refused.iter().map(|refusal| refusal.id).collect();
            failures.push(format!("{what}: no {id}, but {ids:?}"));
            continue;
        };
        let written = first.write.as_ref().map(|edit| edit.text.as_str());
        match want {
            Offered::Edit(text) if written != Some(*text) => failures.push(format!("{what}: the edit is {written:?}, not {text:?}: {first:#?}")),
            Offered::NoEdit if written.is_some() => failures.push(format!("{what}: an edit is offered, {written:?}")),
            _ => {}
        }
    }
    assert!(offered > 0, "an edit is offered");
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
}

/// `??` before `[]` or `none` types the right side from the left's inner type.
#[test]
fn the_right_of_a_fallback_is_typed_as_its_place_wants() {
    compiles("component App\n  state maybe_xs: option<number[]> = none\n  derive xs = maybe_xs ?? []\n");
    compiles("component App\n  state maybe: option<number> = none\n  derive picked = maybe ?? none\n");
}

/// An `else` on an option, whose lines set the value matched, does not
/// hide the state it reads: the one refusal is the case's form.
#[test]
fn an_else_that_sets_the_value_matched_hides_no_state() {
    let source = "component App\n  state picked: option<number> = none\n  action act\n    match picked\n      case none => picked = some(0)\n      else -> picked = none\n";
    refused_at(source, "match.case_form", "else", 0);
}

/// In an action or a view a case of a `match` on an option with its lines
/// beneath it is written `case some(v)` or `case none` alone: `=>` with
/// nothing after it on its line is refused, with the edit that drops it,
/// and so is `case none =>` holding nothing.
#[test]
fn a_case_with_its_lines_beneath_has_no_arrow() {
    let block = "component App\n  state picked: option<number> = none\n  state n = 0\n  action act\n    match picked\n      case some(p) =>\n        n = p\n      case none =>\n        n = 0\n";
    let refused: Vec<Refusal> = support::refused(&[("main.pr", block)], "main");
    assert_eq!(refused.len(), 2, "{refused:#?}");
    assert!(refused.iter().all(|refusal| refusal.id == "match.case_form"), "{refused:#?}");
    let edits: Vec<Option<&str>> = refused.iter().map(|refusal| refusal.write.as_ref().map(|edit| edit.text.as_str())).collect();
    assert_eq!(edits, [Some("case some(p)"), Some("case none")]);
    let empty = "component App\n  state picked: option<number> = none\n  state n = 0\n  action act\n    match picked\n      case some(p)\n        n = p\n      case none =>\n";
    refused_at(empty, "match.case_form", "case none", 0);
    compiles("component App\n  state picked: option<number> = none\n  state n = 0\n  action act\n    match picked\n      case some(p)\n        n = p\n      case none\n");
    compiles("component App\n  state picked: option<number> = none\n  state n = 0\n  action act\n    match picked\n      case some(p) => n = p\n      case none => n = 0\n");
}

/// An option of an enum compared with a value of another enum is compared
/// with `some(…)`, as with a value of its own enum.
#[test]
fn an_option_of_an_enum_is_compared_with_some_of_a_value_of_another() {
    refused_at("component App\n  state a: option<enum<\"x\", \"y\">> = none\n  state b: enum<\"y\", \"z\"> = \"y\"\n  derive same = a == b\n", "option.value_needed", "b\n", 0);
    compiles("component App\n  state a: option<enum<\"x\", \"y\">> = none\n  state b: enum<\"y\", \"z\"> = \"y\"\n  derive same = a == some(b)\n");
}

/// A program whose page `Home` takes the action prop `close`, typed `{close}`.
const ACTION_PROP: &str = "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    open\n  action open\n    nav = push(nav, path(\"home\"))\n  action leave\n    exit\n  view\n    for e in stack(nav) key=e.id\n      Home(close=leave)\n\ncomponent Home\n  props\n    close: {close}\n";

/// A type with `??` after it, or `?` after `?`, is an option inside an
/// option (`option.nested`), never a `?` to write as `option<…>`.
#[test]
fn a_question_mark_after_a_question_mark_is_an_option_inside_an_option() {
    for (close, needle) in [("action??", "action??"), ("action? ?", "action?"), ("option<action>??", "option<action>??")] {
        let source = ACTION_PROP.replace("{close}", close);
        let refused: Vec<Refusal> = support::refused(&[("main.pr", source.as_str())], "main");
        let (line, column) = place(&source, needle, 0);
        let first = refused.first().expect("a refusal");
        assert_eq!((first.id, first.at.start.line, first.at.start.column), ("option.nested", line, column), "{close}: {refused:#?}");
        assert!(refused.iter().all(|refusal| refusal.id != "option.question_mark"), "{close}: {refused:#?}");
    }
    let refused: Vec<Refusal> = support::refused(&[("main.pr", "component App\n  state s: string?? = none\n")], "main");
    assert_eq!(refused.first().map(|refusal| refusal.id), Some("option.nested"), "{refused:#?}");
}

/// An `else` on a mutation or optional resource whose lines `send` into or
/// `refresh` it does not hide the member: the one refusal is the case's
/// form, with no spurious `name.wrong_role`.
#[test]
fn an_else_that_sends_or_refreshes_the_value_matched_hides_no_member() {
    let sent = "shape Receipt\n  id: string\n\nsend purchase(): Receipt  needs client\n\ncomponent App\n  mutation bought: Receipt\n  action act\n    match bought\n      case none => exit\n      else\n        send bought = purchase()\n";
    refused_at(sent, "match.case_form", "else", 0);
    let refreshed = "shape Account\n  id: string\n\nsource fetch(): option<Account>  needs server\n\ncomponent App\n  resource account: option<Account> = fetch()\n  action act\n    match account\n      case none => exit\n      else\n        refresh account\n";
    refused_at(refreshed, "match.case_form", "else", 0);
}

/// `shape.rule_type` points authors to `option<T>`, never the removed `T?`
/// form; `steps.answer` shows `case some(v) => value`, never `->`;
/// `parameter.type_missing` for `n?` says `option<number>`, never `number?`;
/// and `option.question_dot` on a plain value says it is never `none` and
/// its field is read with `.`, never `match`.
#[test]
fn refusals_never_tell_authors_to_write_removed_option_forms() {
    let form = "shape Form\n  age: number  required\n\ncomponent App\n  state f = Form(age=0)\n";
    let refused = support::refused(&[("main.pr", form)], "main");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0].id, "shape.rule_type", "{refused:#?}");
    assert!(refused[0].message.contains("age: option<number>  required"), "{refused:#?}");
    assert!(!refused[0].message.contains("number?"), "{refused:#?}");

    let steps = "shape Answer\n  n: number\n\nsend compute(x: option<number>): Answer  needs server\n  match x\n    case some(v)\n      let y = v\n    case none\n      let y = 0\n\ncomponent App\n";
    let refused = support::refused(&[("main.pr", steps)], "main");
    let answer = refused.iter().find(|r| r.id == "steps.answer").expect("steps.answer");
    assert!(answer.message.contains("case some(v) => value"), "{answer:#?}");
    assert!(!answer.message.contains("->"), "{answer:#?}");

    let action_param = "component App\n  action pick(n?)\n    exit\n";
    let refused = support::refused(&[("main.pr", action_param)], "main");
    let param = refused.iter().find(|r| r.id == "parameter.type_missing").expect("parameter.type_missing");
    assert!(param.message.contains("pick(n: option<number>)"), "{param:#?}");
    assert!(!param.message.contains("number?"), "{param:#?}");
    assert!(param.write.is_none(), "{param:#?}");

    let fn_param = "fn double(n?): number = 2\ncomponent App\n";
    let refused = support::refused(&[("main.pr", fn_param)], "main");
    let param = refused.iter().find(|r| r.id == "parameter.type_missing").expect("parameter.type_missing");
    assert!(param.message.contains("double(n: option<number>)"), "{param:#?}");
    assert!(!param.message.contains("number?"), "{param:#?}");

    let plain_dot = app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive shown = who?.name\n");
    let refused = support::refused(&[("main.pr", plain_dot.as_str())], "main");
    assert_eq!(refused.len(), 1, "{refused:#?}");
    assert_eq!(refused[0].id, "option.question_dot");
    assert!(refused[0].message.contains("never `none`") && refused[0].message.contains("`.`"), "{refused:#?}");
    assert!(!refused[0].message.contains("match") && !refused[0].fix.contains("match"), "{refused:#?}");
    assert_eq!(refused[0].write.as_ref().map(|e| e.text.as_str()), Some("who.name"));
}

/// Option refusal wordings name the right value and avoid words the author
/// shadowed:
/// - `??` on a plain left side whose right side does not join still says
///   the left value is never `none` without offering an edit or pointing
///   to `match`.
/// - `?.` on a plain subject names the subject (not "it") in its fix, even
///   when the field itself is an option.
/// - `list.index` (and list field reads) omit `first(xs)` from both message
///   and fix when the author declared their own `first`.
#[test]
fn option_refusal_wording_names_the_right_value_and_form() {
    let rows: &[(&str, String, &str, &str, &str, Option<&str>)] = &[
        (
            "plain ?? mismatched option",
            app("", "  state n = 0\n  state backup: option<string> = none\n  derive d = n ?? backup\n"),
            "optional.coalesce_subject",
            "`n` is never `none`: `??` only applies to an `option<T>`",
            "Write `n` in place of `n ?? backup`: `n` is never `none`.",
            None,
        ),
        (
            "plain ?? mismatched plain",
            app("", "  state n = 0\n  derive d = n ?? \"oops\"\n"),
            "optional.coalesce_subject",
            "`n` is never `none`: `??` only applies to an `option<T>`",
            "Write `n` in place of `n ?? \"oops\"`: `n` is never `none`.",
            None,
        ),
        (
            "plain?.plain ?? mismatched plain",
            app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive d = who?.name ?? 0\n"),
            "option.question_dot",
            "`who` is never `none`: read its field with `.` instead of `?.`",
            "Write `who.name` in place of `who?.name`: `who` is never `none`.",
            None,
        ),
        (
            "plain?.plain ?? mismatched option",
            app(USER, "  state who = User(nick=none, name=\"Ada\")\n  state backup: option<number> = none\n  derive d = who?.name ?? backup\n"),
            "option.question_dot",
            "`who` is never `none`: read its field with `.` instead of `?.`",
            "Write `who.name` in place of `who?.name`: `who` is never `none`.",
            None,
        ),
        (
            "plain?.unknown ?? right",
            app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive d = who?.nope ?? \"anon\"\n"),
            "option.question_dot",
            "`who` is never `none`: read its field with `.` instead of `?.`",
            "Write `who.nope` in place of `who?.nope`: `who` is never `none`.",
            None,
        ),
        (
            "plain?.optional_field names subject in fix",
            app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive d = who?.nick\n"),
            "option.question_dot",
            "`who` is never `none`: read its field with `.` instead of `?.`",
            "Write `who.nick` in place of `who?.nick`: `who` is never `none`.",
            Some("who.nick"),
        ),
        (
            "plain?.plain_field names subject in fix",
            app(USER, "  state who = User(nick=none, name=\"Ada\")\n  derive d = who?.name\n"),
            "option.question_dot",
            "`who` is never `none`: read its field with `.` instead of `?.`",
            "Write `who.name` in place of `who?.name`: `who` is never `none`.",
            Some("who.name"),
        ),
        (
            "xs[0] with author's own first omits first from message and fix",
            app("fn first(xs: number[]): option<number> = none\n\n", "  state xs: number[] = [1, 2]\n  derive d = xs[0]\n"),
            "list.index",
            "a list is read with `xs.at(i)`, an option, and brackets read a map",
            "Write `xs.at(0)` in place of `xs[0]`.",
            Some("xs.at(0)"),
        ),
        (
            "xs[i] with author's own first omits first from message",
            app("fn first(xs: number[]): option<number> = none\n\n", "  state xs: number[] = [1, 2]\n  state i = 1\n  derive d = xs[i]\n"),
            "list.index",
            "a list is read with `xs.at(i)`, an option, and brackets read a map",
            "Write `xs.at(i)` in place of `xs[i]`.",
            Some("xs.at(i)"),
        ),
        (
            "xs[0] without user first names first(xs) and xs.at(i)",
            app("", "  state xs: number[] = [1, 2]\n  derive d = xs[0]\n"),
            "list.index",
            "a list is read with `first(xs)` or `xs.at(i)`, each an option, and brackets read a map",
            "Write `first(xs)` in place of `xs[0]`.",
            Some("first(xs)"),
        ),
        (
            "xs.length with author's own first omits first from fix",
            app("fn first(xs: number[]): option<number> = none\n\n", "  state xs: number[] = [1, 2]\n  derive d = xs.length\n"),
            "type.mismatch",
            "a `number[]` has no fields",
            "Read an item of `xs` with `xs.at(i)`, `none` past the end: `xs.at(0) == none` asks whether it is empty.",
            None,
        ),
    ];

    for (what, source, id, message, fix, edit) in rows {
        let refused = support::refused(&[("main.pr", source.as_str())], "main");
        assert_eq!(refused.len(), 1, "{what}: expected 1 refusal, got {refused:#?}");
        let r = &refused[0];
        assert_eq!(r.id, *id, "{what}: {r:#?}");
        assert_eq!(r.message, *message, "{what}: {r:#?}");
        assert_eq!(r.fix, *fix, "{what}: {r:#?}");
        assert_eq!(r.write.as_ref().map(|e| e.text.as_str()), *edit, "{what}: {r:#?}");
    }
}

fn plan_action(plan: &Plan, name: &str) -> ActionId {
    let tables = plan.tables();
    let at = tables.actions.iter().position(|row| tables.string(row.name) == Some(name)).unwrap_or_else(|| panic!("no action `{name}`"));
    ActionId(u32::try_from(at).unwrap())
}

fn plan_derive(plan: &Plan, name: &str) -> DeriveId {
    let tables = plan.tables();
    let at = tables.derives.iter().position(|row| tables.string(row.name) == Some(name)).unwrap_or_else(|| panic!("no derive `{name}`"));
    DeriveId(u32::try_from(at).unwrap())
}

fn plan_slot(plan: &Plan, name: &str) -> SlotId {
    let tables = plan.tables();
    let at = tables.slots.iter().position(|row| tables.string(row.name) == Some(name)).unwrap_or_else(|| panic!("no slot `{name}`"));
    SlotId(u32::try_from(at).unwrap())
}

/// Applies every offered edit in `source` (up to `rounds` rounds) until the
/// program checks clean, requiring `expected_id` with an edit in the first
/// round.
fn follow_edits(what: &str, source: &str, expected_id: &str, rounds: usize) -> String {
    let mut current = source.to_string();
    for round in 0..rounds {
        let Err(refused) = check(&[("main.pr", current.as_str())], "main") else {
            assert!(round > 0, "{what}: compiled before any edit");
            return current;
        };
        if round == 0 {
            assert!(
                refused.refusals.iter().any(|r| r.id == expected_id && r.write.is_some()),
                "{what}: expected `{expected_id}` with an edit, got {:#?}",
                refused.refusals
            );
        }
        let mut edits: Vec<_> = refused.refusals.iter().filter_map(|r| r.write.clone()).collect();
        assert!(!edits.is_empty(), "{what} (round {round}): no edit left, refused {:#?}\n{current}", refused.refusals);
        edits.sort_by_key(|e| (e.at.start.line, e.at.start.column));
        current = edits.iter().rev().fold(current, |text, edit| support::with_edit(&text, edit));
    }
    check(&[("main.pr", current.as_str())], "main").unwrap_or_else(|refused| panic!("{what}: did not compile after {rounds} rounds:\n{current}\n{refused:#?}"));
    current
}

/// Compiles `source`, runs `set` with each row of `inputs`, and reads either
/// the derive `out` (when `step` is `None`) or runs `step` and reads the
/// state `out`.
fn run_program(what: &str, source: &str, step: Option<&str>, inputs: &[Vec<Value>]) -> Vec<Value> {
    let plan = compile(&[("main.pr", source)], "main", &HEADER).unwrap_or_else(|refused| panic!("{what}:\n{source}\n{refused:#?}"));
    let set = plan_action(&plan, "set");
    let mut outputs = Vec::with_capacity(inputs.len());
    for args in inputs {
        let mut state = State::new(&plan).unwrap_or_else(|fault| panic!("{what}: start fault: {fault:?}"));
        run_action(&plan, &mut state, set, args.clone()).unwrap_or_else(|fault| panic!("{what}: set({args:?}) fault: {fault:?}"));
        let value = match step {
            None => state.derive(plan_derive(&plan, "out")).expect("derive `out`").clone(),
            Some(act) => {
                run_action(&plan, &mut state, plan_action(&plan, act), Vec::new()).unwrap_or_else(|fault| panic!("{what}: {act} fault: {fault:?}"));
                state.slot(plan_slot(&plan, "out")).expect("slot `out`").clone()
            }
        };
        outputs.push(value);
    }
    outputs
}

/// Every offered option edit compiles to a program that produces the exact
/// same values as the old form's meaning (written by hand as nested `match`,
/// plain field read, `some(…)`, or `.at(…)`), across inputs chosen to tell
/// `some` and `none` apart on every side that can be `none`.
#[test]
fn every_option_edit_means_what_the_old_form_meant() {
    let num = |n: f64| Value::number(n).unwrap();
    let txt = |s: &str| Value::text(s);
    let opt_txt = |s: Option<&str>| s.map_or(Value::None, |s| Value::some(txt(s)));
    let opt_num = |n: Option<f64>| n.map_or(Value::None, |x| Value::some(num(x)));
    let list = |xs: &[f64]| Value::List(xs.iter().map(|&x| num(x)).collect());
    let user = |nick: Option<&str>, name: &str, active: bool| Value::Record(vec![opt_txt(nick), txt(name), Value::Bool(active)]);
    let opt_user = |u: Option<Value>| u.map_or(Value::None, Value::some);
    let outer = |inner: Option<Value>, plain_inner: Value| Value::Record(vec![inner.map_or(Value::None, Value::some), plain_inner]);
    let rec = |here: Option<&str>| Value::Record(vec![opt_txt(here)]);

    const SHAPES: &str = "\
shape User
  nick: option<string>
  name: string
  active: boolean

shape Outer
  inner: option<User>
  plain_inner: User

shape Record
  here: option<string>

fn wrap(s: string): string = `[${s}]`
fn take_opt(s: option<string>): string = match s { case some(v) => v, case none => \"<none>\" }
";

    struct MeaningRow {
        what: &'static str,
        id: &'static str,
        rounds: usize,
        old: String,
        oracle: String,
        step: Option<&'static str>,
        inputs: Vec<Vec<Value>>,
        expected: Vec<Value>,
    }

    let derive_prog = |extra_top: &str, states: &str, params: &str, sets: &str, expr: &str| -> String {
        format!("{SHAPES}{extra_top}component App\n{states}  derive out = {expr}\n  action set({params})\n{sets}")
    };
    let action_prog = |extra_top: &str, states: &str, params: &str, sets: &str, act_body: &str| -> String {
        format!("{SHAPES}{extra_top}component App\n{states}  action set({params})\n{sets}  action run\n{act_body}")
    };

    let ada = user(None, "Ada", true);
    let ada_nick = user(Some("A"), "Ada", false);
    let bob = user(Some("B"), "Bob", true);

    let rows: Vec<MeaningRow> = vec![
        // ---- `??` (valid forms execute directly, invalid plain-left forms follow edits) ----
        MeaningRow {
            what: "option ?? plain",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state a: option<string> = none\n", "va: option<string>", "    a = va\n", "a ?? \"anon\""),
            oracle: derive_prog("", "  state a: option<string> = none\n", "va: option<string>", "    a = va\n", "match a { case some(v) => v, case none => \"anon\" }"),
            step: None,
            inputs: vec![vec![opt_txt(None)], vec![opt_txt(Some("ada"))]],
            expected: vec![txt("anon"), txt("ada")],
        },
        MeaningRow {
            what: "option ?? option",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state a: option<string> = none\n  state b: option<string> = none\n", "va: option<string>, vb: option<string>", "    a = va\n    b = vb\n", "a ?? b"),
            oracle: derive_prog("", "  state a: option<string> = none\n  state b: option<string> = none\n", "va: option<string>, vb: option<string>", "    a = va\n    b = vb\n", "match a { case some(v) => some(v), case none => b }"),
            step: None,
            inputs: vec![
                vec![opt_txt(None), opt_txt(None)],
                vec![opt_txt(None), opt_txt(Some("b"))],
                vec![opt_txt(Some("a")), opt_txt(None)],
                vec![opt_txt(Some("a")), opt_txt(Some("b"))],
            ],
            expected: vec![opt_txt(None), opt_txt(Some("b")), opt_txt(Some("a")), opt_txt(Some("a"))],
        },
        MeaningRow {
            what: "plain ?? plain",
            id: "optional.coalesce_subject",
            rounds: 1,
            old: derive_prog("", "  state n = 0\n", "vn: number", "    n = vn\n", "n ?? 99"),
            oracle: derive_prog("", "  state n = 0\n", "vn: number", "    n = vn\n", "n"),
            step: None,
            inputs: vec![vec![num(0.0)], vec![num(7.0)]],
            expected: vec![num(0.0), num(7.0)],
        },
        MeaningRow {
            what: "plain ?? option (keeps option<T> type and value)",
            id: "optional.coalesce_subject",
            rounds: 1,
            old: derive_prog("", "  state n = 0\n  state b: option<number> = none\n", "vn: number, vb: option<number>", "    n = vn\n    b = vb\n", "n ?? b"),
            oracle: derive_prog("", "  state n = 0\n  state b: option<number> = none\n", "vn: number, vb: option<number>", "    n = vn\n    b = vb\n", "some(n)"),
            step: None,
            inputs: vec![vec![num(7.0), opt_num(None)], vec![num(7.0), opt_num(Some(99.0))]],
            expected: vec![opt_num(Some(7.0)), opt_num(Some(7.0))],
        },
        MeaningRow {
            what: "opt?.plain ?? plain",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "who?.name ?? \"anon\""),
            oracle: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "match who { case some(u) => u.name, case none => \"anon\" }"),
            step: None,
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))]],
            expected: vec![txt("anon"), txt("Ada")],
        },
        MeaningRow {
            what: "opt?.plain ?? option",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n  state backup: option<string> = none\n", "vw: option<User>, vb: option<string>", "    who = vw\n    backup = vb\n", "who?.name ?? backup"),
            oracle: derive_prog("", "  state who: option<User> = none\n  state backup: option<string> = none\n", "vw: option<User>, vb: option<string>", "    who = vw\n    backup = vb\n", "match who { case some(u) => some(u.name), case none => backup }"),
            step: None,
            inputs: vec![
                vec![opt_user(None), opt_txt(None)],
                vec![opt_user(None), opt_txt(Some("b"))],
                vec![opt_user(Some(ada.clone())), opt_txt(None)],
                vec![opt_user(Some(ada.clone())), opt_txt(Some("b"))],
            ],
            expected: vec![opt_txt(None), opt_txt(Some("b")), opt_txt(Some("Ada")), opt_txt(Some("Ada"))],
        },
        MeaningRow {
            what: "opt?.opt ?? plain",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "who?.nick ?? \"anon\""),
            oracle: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "match who { case some(u) => match u.nick { case some(k) => k, case none => \"anon\" }, case none => \"anon\" }"),
            step: None,
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))], vec![opt_user(Some(ada_nick.clone()))]],
            expected: vec![txt("anon"), txt("anon"), txt("A")],
        },
        // Finding 1: opt?.opt ?? option
        MeaningRow {
            what: "opt?.opt ?? option (Finding 1)",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n  state backup: option<string> = none\n", "vw: option<User>, vb: option<string>", "    who = vw\n    backup = vb\n", "who?.nick ?? backup"),
            oracle: derive_prog("", "  state who: option<User> = none\n  state backup: option<string> = none\n", "vw: option<User>, vb: option<string>", "    who = vw\n    backup = vb\n", "match who { case some(u) => match u.nick { case some(k) => some(k), case none => backup }, case none => backup }"),
            step: None,
            inputs: vec![
                vec![opt_user(None), opt_txt(None)],
                vec![opt_user(None), opt_txt(Some("b"))],
                vec![opt_user(Some(ada.clone())), opt_txt(None)],
                vec![opt_user(Some(ada.clone())), opt_txt(Some("b"))],
                vec![opt_user(Some(ada_nick.clone())), opt_txt(None)],
                vec![opt_user(Some(ada_nick.clone())), opt_txt(Some("b"))],
            ],
            expected: vec![
                opt_txt(None),
                opt_txt(Some("b")),
                opt_txt(None),
                opt_txt(Some("b")),
                opt_txt(Some("A")),
                opt_txt(Some("A")),
            ],
        },
        // Finding 2 in fallback: plain?.opt ?? right (1 edit fixes `?.` -> `.`, leaving valid `??`)
        MeaningRow {
            what: "plain?.opt ?? plain (Finding 2)",
            id: "option.question_dot",
            rounds: 1,
            old: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n", "vw: User", "    who = vw\n", "who?.nick ?? \"anon\""),
            oracle: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n", "vw: User", "    who = vw\n", "match who.nick { case some(k) => k, case none => \"anon\" }"),
            step: None,
            inputs: vec![vec![ada.clone()], vec![ada_nick.clone()]],
            expected: vec![txt("anon"), txt("A")],
        },
        MeaningRow {
            what: "plain?.opt ?? option (Finding 2)",
            id: "option.question_dot",
            rounds: 1,
            old: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n  state backup: option<string> = none\n", "vw: User, vb: option<string>", "    who = vw\n    backup = vb\n", "who?.nick ?? backup"),
            oracle: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n  state backup: option<string> = none\n", "vw: User, vb: option<string>", "    who = vw\n    backup = vb\n", "match who.nick { case some(k) => some(k), case none => backup }"),
            step: None,
            inputs: vec![
                vec![ada.clone(), opt_txt(None)],
                vec![ada.clone(), opt_txt(Some("b"))],
                vec![ada_nick.clone(), opt_txt(None)],
                vec![ada_nick.clone(), opt_txt(Some("b"))],
            ],
            expected: vec![opt_txt(None), opt_txt(Some("b")), opt_txt(Some("A")), opt_txt(Some("A"))],
        },
        MeaningRow {
            what: "non-atomic option ?? plain",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state flag = false\n  state a: option<string> = none\n  state b: option<string> = none\n", "vf: boolean, va: option<string>, vb: option<string>", "    flag = vf\n    a = va\n    b = vb\n", "(flag ? a : b) ?? \"anon\""),
            oracle: derive_prog("", "  state flag = false\n  state a: option<string> = none\n  state b: option<string> = none\n", "vf: boolean, va: option<string>, vb: option<string>", "    flag = vf\n    a = va\n    b = vb\n", "match (flag ? a : b) { case some(v) => v, case none => \"anon\" }"),
            step: None,
            inputs: vec![
                vec![Value::Bool(true), opt_txt(Some("a")), opt_txt(Some("b"))],
                vec![Value::Bool(true), opt_txt(None), opt_txt(Some("b"))],
                vec![Value::Bool(false), opt_txt(Some("a")), opt_txt(None)],
                vec![Value::Bool(false), opt_txt(None), opt_txt(Some("b"))],
            ],
            expected: vec![txt("a"), txt("anon"), txt("anon"), txt("b")],
        },
        MeaningRow {
            what: "non-atomic plain?.opt ?? option",
            id: "option.question_dot",
            rounds: 1,
            old: derive_prog("", "  state flag = false\n  state u1 = User(nick=none, name=\"Ada\", active=true)\n  state u2 = User(nick=some(\"B\"), name=\"Bob\", active=true)\n  state backup: option<string> = none\n", "vf: boolean, vb: option<string>", "    flag = vf\n    backup = vb\n", "(flag ? u1 : u2)?.nick ?? backup"),
            oracle: derive_prog("", "  state flag = false\n  state u1 = User(nick=none, name=\"Ada\", active=true)\n  state u2 = User(nick=some(\"B\"), name=\"Bob\", active=true)\n  state backup: option<string> = none\n", "vf: boolean, vb: option<string>", "    flag = vf\n    backup = vb\n", "match (flag ? u1 : u2).nick { case some(v) => some(v), case none => backup }"),
            step: None,
            inputs: vec![
                vec![Value::Bool(true), opt_txt(None)],
                vec![Value::Bool(true), opt_txt(Some("fallback"))],
                vec![Value::Bool(false), opt_txt(None)],
                vec![Value::Bool(false), opt_txt(Some("fallback"))],
            ],
            expected: vec![opt_txt(None), opt_txt(Some("fallback")), opt_txt(Some("B")), opt_txt(Some("B"))],
        },
        MeaningRow {
            what: "field named by reserved word `here` with ??",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state r = Record(here=none)\n", "vr: Record", "    r = vr\n", "r.here ?? \"home\""),
            oracle: derive_prog("", "  state r = Record(here=none)\n", "vr: Record", "    r = vr\n", "match r.here { case some(v) => v, case none => \"home\" }"),
            step: None,
            inputs: vec![vec![rec(None)], vec![rec(Some("work"))]],
            expected: vec![txt("home"), txt("work")],
        },
        MeaningRow {
            what: "who?.nick ?? nick does not shadow state `nick`",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n  state nick = \"state_nick\"\n", "vw: option<User>", "    who = vw\n", "who?.nick ?? nick"),
            oracle: derive_prog("", "  state who: option<User> = none\n  state nick = \"state_nick\"\n", "vw: option<User>", "    who = vw\n", "match who { case some(u) => match u.nick { case some(k) => k, case none => nick }, case none => nick }"),
            step: None,
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))], vec![opt_user(Some(ada_nick.clone()))]],
            expected: vec![txt("state_nick"), txt("state_nick"), txt("A")],
        },
        MeaningRow {
            what: "right-associative chain a ?? b ?? \"c\"",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state a: option<string> = none\n  state b: option<string> = none\n", "va: option<string>, vb: option<string>", "    a = va\n    b = vb\n", "a ?? b ?? \"c\""),
            oracle: derive_prog("", "  state a: option<string> = none\n  state b: option<string> = none\n", "va: option<string>, vb: option<string>", "    a = va\n    b = vb\n", "match a { case some(x) => x, case none => match b { case some(y) => y, case none => \"c\" } }"),
            step: None,
            inputs: vec![
                vec![opt_txt(None), opt_txt(None)],
                vec![opt_txt(None), opt_txt(Some("b"))],
                vec![opt_txt(Some("a")), opt_txt(None)],
                vec![opt_txt(Some("a")), opt_txt(Some("b"))],
            ],
            expected: vec![txt("c"), txt("b"), txt("a"), txt("a")],
        },
        MeaningRow {
            what: "?? in an `if` condition",
            id: "",
            rounds: 0,
            old: action_prog("", "  state who: option<User> = none\n  state out = \"\"\n", "vw: option<User>", "    who = vw\n", "    if who?.active ?? false\n      out = \"yes\"\n    else\n      out = \"no\"\n"),
            oracle: action_prog("", "  state who: option<User> = none\n  state out = \"\"\n", "vw: option<User>", "    who = vw\n", "    if match who { case some(u) => u.active, case none => false }\n      out = \"yes\"\n    else\n      out = \"no\"\n"),
            step: Some("run"),
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))], vec![opt_user(Some(ada_nick.clone()))]],
            expected: vec![txt("no"), txt("yes"), txt("no")],
        },
        MeaningRow {
            what: "?? as a function argument",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "wrap(who?.nick ?? \"anon\")"),
            oracle: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "wrap(match who { case some(u) => match u.nick { case some(k) => k, case none => \"anon\" }, case none => \"anon\" })"),
            step: None,
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))], vec![opt_user(Some(ada_nick.clone()))]],
            expected: vec![txt("[anon]"), txt("[anon]"), txt("[A]")],
        },
        MeaningRow {
            what: "option ?? [] in an action",
            id: "",
            rounds: 0,
            old: action_prog("", "  state maybe_xs: option<number[]> = none\n  state out: number[] = []\n", "vxs: option<number[]>", "    maybe_xs = vxs\n", "    out = maybe_xs ?? []\n"),
            oracle: action_prog("", "  state maybe_xs: option<number[]> = none\n  state out: number[] = []\n", "vxs: option<number[]>", "    maybe_xs = vxs\n", "    out = match maybe_xs { case some(xs) => xs, case none => [] }\n"),
            step: Some("run"),
            inputs: vec![vec![Value::None], vec![Value::some(list(&[1.0, 2.0]))]],
            expected: vec![list(&[]), list(&[1.0, 2.0])],
        },
        // ---- `?.` ----
        MeaningRow {
            what: "opt?.plain",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "who?.name"),
            oracle: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "match who { case some(u) => some(u.name), case none => none }"),
            step: None,
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))]],
            expected: vec![opt_txt(None), opt_txt(Some("Ada"))],
        },
        MeaningRow {
            what: "opt?.opt",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "who?.nick"),
            oracle: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "match who { case some(u) => u.nick, case none => none }"),
            step: None,
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))], vec![opt_user(Some(ada_nick.clone()))]],
            expected: vec![opt_txt(None), opt_txt(None), opt_txt(Some("A"))],
        },
        MeaningRow {
            what: "plain?.plain (Finding 2)",
            id: "option.question_dot",
            rounds: 1,
            old: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n", "vw: User", "    who = vw\n", "who?.name"),
            oracle: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n", "vw: User", "    who = vw\n", "who.name"),
            step: None,
            inputs: vec![vec![ada.clone()], vec![bob.clone()]],
            expected: vec![txt("Ada"), txt("Bob")],
        },
        MeaningRow {
            what: "plain?.opt (Finding 2)",
            id: "option.question_dot",
            rounds: 1,
            old: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n", "vw: User", "    who = vw\n", "who?.nick"),
            oracle: derive_prog("", "  state who = User(nick=none, name=\"init\", active=false)\n", "vw: User", "    who = vw\n", "who.nick"),
            step: None,
            inputs: vec![vec![ada.clone()], vec![ada_nick.clone()]],
            expected: vec![opt_txt(None), opt_txt(Some("A"))],
        },
        MeaningRow {
            what: "a.b?.c with plain outer and option inner",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state o = Outer(inner=none, plain_inner=User(nick=none, name=\"init\", active=false))\n", "vo: Outer", "    o = vo\n", "o.inner?.name"),
            oracle: derive_prog("", "  state o = Outer(inner=none, plain_inner=User(nick=none, name=\"init\", active=false))\n", "vo: Outer", "    o = vo\n", "match o.inner { case some(u) => some(u.name), case none => none }"),
            step: None,
            inputs: vec![vec![outer(None, bob.clone())], vec![outer(Some(ada.clone()), bob.clone())]],
            expected: vec![opt_txt(None), opt_txt(Some("Ada"))],
        },
        MeaningRow {
            what: "a?.b.c with plain outer and plain inner (Finding 2)",
            id: "option.question_dot",
            rounds: 1,
            old: derive_prog("", "  state o = Outer(inner=none, plain_inner=User(nick=none, name=\"init\", active=false))\n", "vo: Outer", "    o = vo\n", "o?.plain_inner.name"),
            oracle: derive_prog("", "  state o = Outer(inner=none, plain_inner=User(nick=none, name=\"init\", active=false))\n", "vo: Outer", "    o = vo\n", "o.plain_inner.name"),
            step: None,
            inputs: vec![vec![outer(None, ada.clone())], vec![outer(None, bob.clone())]],
            expected: vec![txt("Ada"), txt("Bob")],
        },
        MeaningRow {
            what: "?. in an `if` condition and as an argument",
            id: "",
            rounds: 0,
            old: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "take_opt(who?.nick)"),
            oracle: derive_prog("", "  state who: option<User> = none\n", "vw: option<User>", "    who = vw\n", "take_opt(match who { case some(u) => u.nick, case none => none })"),
            step: None,
            inputs: vec![vec![opt_user(None)], vec![opt_user(Some(ada.clone()))], vec![opt_user(Some(ada_nick.clone()))]],
            expected: vec![txt("<none>"), txt("<none>"), txt("A")],
        },
        // ---- list.index (`xs[i]`) ----
        MeaningRow {
            what: "xs[0] without user `first`",
            id: "list.index",
            rounds: 1,
            old: derive_prog("", "  state xs: number[] = []\n", "vxs: number[]", "    xs = vxs\n", "xs[0]"),
            oracle: derive_prog("", "  state xs: number[] = []\n", "vxs: number[]", "    xs = vxs\n", "xs.at(0)"),
            step: None,
            inputs: vec![vec![list(&[])], vec![list(&[10.0, 20.0])]],
            expected: vec![opt_num(None), opt_num(Some(10.0))],
        },
        // Finding 3: xs[0] with author's own `fn first`
        MeaningRow {
            what: "xs[0] with author's own `fn first` (Finding 3)",
            id: "list.index",
            rounds: 1,
            old: derive_prog("fn first(xs: number[]): option<number> = some(999)\n", "  state xs: number[] = []\n", "vxs: number[]", "    xs = vxs\n", "xs[0]"),
            oracle: derive_prog("fn first(xs: number[]): option<number> = some(999)\n", "  state xs: number[] = []\n", "vxs: number[]", "    xs = vxs\n", "xs.at(0)"),
            step: None,
            inputs: vec![vec![list(&[])], vec![list(&[10.0, 20.0])]],
            expected: vec![opt_num(None), opt_num(Some(10.0))],
        },
        MeaningRow {
            what: "(flag ? xs : ys)[0] with author's own `fn first` (Finding 3)",
            id: "list.index",
            rounds: 1,
            old: derive_prog("fn first(xs: number[]): option<number> = some(999)\n", "  state flag = false\n  state xs: number[] = []\n  state ys: number[] = [42]\n", "vf: boolean, vxs: number[]", "    flag = vf\n    xs = vxs\n", "(flag ? xs : ys)[0]"),
            oracle: derive_prog("fn first(xs: number[]): option<number> = some(999)\n", "  state flag = false\n  state xs: number[] = []\n  state ys: number[] = [42]\n", "vf: boolean, vxs: number[]", "    flag = vf\n    xs = vxs\n", "(flag ? xs : ys).at(0)"),
            step: None,
            inputs: vec![
                vec![Value::Bool(true), list(&[])],
                vec![Value::Bool(true), list(&[7.0, 8.0])],
                vec![Value::Bool(false), list(&[])],
            ],
            expected: vec![opt_num(None), opt_num(Some(7.0)), opt_num(Some(42.0))],
        },
        MeaningRow {
            what: "xs[n] at dynamic index",
            id: "list.index",
            rounds: 1,
            old: derive_prog("", "  state xs: number[] = [10, 20]\n  state n = 0\n", "vn: number", "    n = vn\n", "xs[n]"),
            oracle: derive_prog("", "  state xs: number[] = [10, 20]\n  state n = 0\n", "vn: number", "    n = vn\n", "xs.at(n)"),
            step: None,
            inputs: vec![vec![num(0.0)], vec![num(1.0)], vec![num(2.0)], vec![num(-1.0)]],
            expected: vec![opt_num(Some(10.0)), opt_num(Some(20.0)), opt_num(None), opt_num(None)],
        },
        // ---- option.value_needed ----
        MeaningRow {
            what: "option == plain comparison",
            id: "option.value_needed",
            rounds: 1,
            old: derive_prog("", "  state a: option<string> = none\n  state c = \"\"\n", "va: option<string>, vc: string", "    a = va\n    c = vc\n", "a == c"),
            oracle: derive_prog("", "  state a: option<string> = none\n  state c = \"\"\n", "va: option<string>, vc: string", "    a = va\n    c = vc\n", "a == some(c)"),
            step: None,
            inputs: vec![
                vec![opt_txt(None), txt("x")],
                vec![opt_txt(Some("x")), txt("x")],
                vec![opt_txt(Some("y")), txt("x")],
            ],
            expected: vec![Value::Bool(false), Value::Bool(true), Value::Bool(false)],
        },
        MeaningRow {
            what: "plain branch beside option branch in `? :`",
            id: "option.value_needed",
            rounds: 1,
            old: derive_prog("", "  state flag = false\n  state a: option<number> = none\n", "vf: boolean, va: option<number>", "    flag = vf\n    a = va\n", "flag ? 1 : a"),
            oracle: derive_prog("", "  state flag = false\n  state a: option<number> = none\n", "vf: boolean, va: option<number>", "    flag = vf\n    a = va\n", "flag ? some(1) : a"),
            step: None,
            inputs: vec![
                vec![Value::Bool(true), opt_num(None)],
                vec![Value::Bool(false), opt_num(None)],
                vec![Value::Bool(false), opt_num(Some(5.0))],
            ],
            expected: vec![opt_num(Some(1.0)), opt_num(None), opt_num(Some(5.0))],
        },
        // ---- option.question_mark (`T?`) ----
        MeaningRow {
            what: "T? state type",
            id: "option.question_mark",
            rounds: 1,
            old: derive_prog("", "  state a: string? = none\n", "va: option<string>", "    a = va\n", "match a { case some(v) => v, case none => \"none\" }"),
            oracle: derive_prog("", "  state a: option<string> = none\n", "va: option<string>", "    a = va\n", "match a { case some(v) => v, case none => \"none\" }"),
            step: None,
            inputs: vec![vec![opt_txt(None)], vec![opt_txt(Some("hi"))]],
            expected: vec![txt("none"), txt("hi")],
        },
        // ---- match.case_form ----
        MeaningRow {
            what: "match value with none -> and else ->",
            id: "match.case_form",
            rounds: 1,
            old: derive_prog("", "  state picked: option<string> = none\n", "vp: option<string>", "    picked = vp\n", "\n    match picked\n      none -> \"nothing\"\n      else -> `${picked}!`"),
            oracle: derive_prog("", "  state picked: option<string> = none\n", "vp: option<string>", "    picked = vp\n", "match picked { case none => \"nothing\", case some(v) => `${v}!` }"),
            step: None,
            inputs: vec![vec![opt_txt(None)], vec![opt_txt(Some("hi"))]],
            expected: vec![txt("nothing"), txt("hi!")],
        },
        MeaningRow {
            what: "match action where else sets the matched state",
            id: "match.case_form",
            rounds: 1,
            old: action_prog("", "  state picked: option<number> = none\n  state out: option<number> = none\n", "vp: option<number>", "    picked = vp\n", "    match picked\n      case none => out = none\n      else\n        picked = none\n        out = picked\n"),
            oracle: action_prog("", "  state picked: option<number> = none\n  state out: option<number> = none\n", "vp: option<number>", "    picked = vp\n", "    match picked\n      case none => out = none\n      case some(v)\n        picked = none\n        out = picked\n"),
            step: Some("run"),
            inputs: vec![vec![opt_num(None)], vec![opt_num(Some(5.0))]],
            expected: vec![opt_num(None), opt_num(Some(5.0))],
        },
        // ---- other edits targeting option<T> ----
        MeaningRow {
            what: "value.unquoted into option<enum<...>>",
            id: "value.unquoted",
            rounds: 1,
            old: action_prog("", "  state out: option<enum<\"free\", \"pro\">> = none\n", "dummy: number", "    out = none\n", "    out = pro\n"),
            oracle: action_prog("", "  state out: option<enum<\"free\", \"pro\">> = none\n", "dummy: number", "    out = none\n", "    out = some(\"pro\")\n"),
            step: Some("run"),
            inputs: vec![vec![num(0.0)]],
            expected: vec![opt_txt(Some("pro"))],
        },
        MeaningRow {
            what: "type.mismatch NumberAsText into option<string>",
            id: "type.mismatch",
            rounds: 1,
            old: action_prog("", "  state out: option<string> = none\n", "dummy: number", "    out = none\n", "    out = 42\n"),
            oracle: action_prog("", "  state out: option<string> = none\n", "dummy: number", "    out = none\n", "    out = some(`${42}`)\n"),
            step: Some("run"),
            inputs: vec![vec![num(0.0)]],
            expected: vec![opt_txt(Some("42"))],
        },
    ];

    for row in &rows {
        let edited = if row.rounds == 0 { row.old.clone() } else { follow_edits(row.what, &row.old, row.id, row.rounds) };
        let got = run_program(row.what, &edited, row.step, &row.inputs);
        let oracle = run_program(row.what, &row.oracle, row.step, &row.inputs);
        assert_eq!(got, oracle, "{}: edited program disagrees with oracle\nedited:\n{edited}\noracle:\n{}", row.what, row.oracle);
        assert_eq!(got, row.expected, "{}: unexpected values\nedited:\n{edited}", row.what);
    }

    // View attribute / component prop with `?.` and `??`, and `prop.optional_action`:
    // edited plan bytes equal the hand-written oracle's plan bytes.
    let view_old = "\
shape User
  nick: option<string>
  name: string

routes nav
  home \"/\"

component App
  state who: option<User> = none
  state plain_who = User(nick=none, name=\"Ada\")
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Card(title=(who?.nick ?? \"anon\"), note=who?.nick, sub=plain_who?.name, close=leave)

component Card
  props
    title: string
    note: option<string>
    sub: string
    close: option<action>
  view
    column
      text title
      text sub
      button press=close
        text \"Close\"
";
    let view_oracle = "\
shape User
  nick: option<string>
  name: string

routes nav
  home \"/\"

component App
  state who: option<User> = none
  state plain_who = User(nick=none, name=\"Ada\")
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Card(title=(match who { case some(u) => match u.nick { case some(k) => k, case none => \"anon\" }, case none => \"anon\" }), note=match who { case some(u) => u.nick, case none => none }, sub=plain_who.name, close=leave)

component Card
  props
    title: string
    note: option<string>
    sub: string
    close: action
  view
    column
      text title
      text sub
      button press=close
        text \"Close\"
";
    let view_edited = follow_edits("view props and optional action", view_old, "option.question_dot", 1);
    assert!(!main_bytes(&view_edited).is_empty(), "view edited:\n{view_edited}");
    assert!(!main_bytes(view_oracle).is_empty());
}

#[test]
fn wave1_type_aliases_and_exhaustive_enum_match_compile_and_execute() {
    // 1. Structural `type` aliases across files (`export type`, `export use`, `as`, `map(Alias, V)`).
    let types_pr = r#"export type Plan = enum<"free", "pro", "team">
export type MaybeText = option<string>
export type PriceMap = map(Plan, number)
"#;
    let barrel_pr = r#"export use Plan as Tier, MaybeText, PriceMap from "types"
"#;
    let main_pr = r#"use Tier, MaybeText, PriceMap from "barrel"

fn lookup_price(prices: PriceMap, tier: Tier): number = prices[tier]

component App
  state tier: Tier = "free"
  state note: MaybeText = none
  state count = 0

  derive inline_label = match tier { case "free" => "Free", case "pro", "team" => "Paid" }
  derive block_label =
    match tier
      case "free" => "Free"
      case "pro" => "Pro"
      case "team" => "Team"
  derive fallback = note ?? "none"

  action set(t: Tier, n: MaybeText)
    tier = t
    note = n

  action bump
    match tier
      case "free"
      case "pro", "team"
        count = count + 1
"#;
    let plan = compile(
        &[("main.pr", main_pr), ("barrel.pr", barrel_pr), ("types.pr", types_pr)],
        "main",
        &HEADER,
    )
    .unwrap_or_else(|r| panic!("Wave 1 multi-file alias + enum match failed:\n{r:#?}"));

    let set = plan_action(&plan, "set");
    let bump = plan_action(&plan, "bump");
    let inline_label = plan_derive(&plan, "inline_label");
    let block_label = plan_derive(&plan, "block_label");
    let fallback = plan_derive(&plan, "fallback");
    let count = plan_slot(&plan, "count");

    let mut state = State::new(&plan).expect("state init");
    for (tier, note, exp_inline, exp_block, exp_fallback, exp_count) in [
        ("free", Value::None, "Free", "Free", "none", 0.0),
        ("pro", Value::some(Value::text("hi")), "Paid", "Pro", "hi", 1.0),
        ("team", Value::None, "Paid", "Team", "none", 2.0),
    ] {
        run_action(&plan, &mut state, set, vec![Value::text(tier), note]).expect("set");
        run_action(&plan, &mut state, bump, vec![]).expect("bump");
        assert_eq!(state.derive(inline_label), Some(&Value::text(exp_inline)));
        assert_eq!(state.derive(block_label), Some(&Value::text(exp_block)));
        assert_eq!(state.derive(fallback), Some(&Value::text(exp_fallback)));
        assert_eq!(state.slot(count), Some(&Value::number(exp_count).unwrap()));
    }

    // 2. `type` alias refusals: recursive cycles (direct & mutual), nested option,
    //    declaration inside component, and placement constraints (`Router`/`Entry`/`Location`).
    let alias_refusals = [
        ("direct cycle", "type Loop = Loop\ncomponent App\n", "type.recursive_alias"),
        ("mutual cycle", "type A = B\ntype B = A\ncomponent App\n", "type.recursive_alias"),
        ("nested option via alias", "type Maybe = option<string>\ncomponent App\n  state x: option<Maybe> = none\n", "option.nested"),
        ("type inside component", "component App\n  type Local = string\n", "declaration.in_component"),
        ("Location alias in state", "type Loc = Location\ncomponent App\n  state x: option<Loc> = none\n", "location.value"),
        ("Router alias in state", "routes nav\n  home \"/\"\ntype R = Router\ncomponent App\n  state x: option<R> = none\n", "router.value"),
        ("Entry alias in send", "routes nav\n  home \"/\"\ntype E = Entry\nsend ping(e: E)  needs server\ncomponent App\n", "entry.value"),
    ];
    for (what, src, expected_id) in alias_refusals {
        let refused = support::refused(&[("main.pr", src)], "main");
        assert!(
            refused.iter().any(|r| r.id == expected_id),
            "{what}: expected `{expected_id}`, got {refused:#?}"
        );
    }

    // 3. Closed-enum `match` refusals: missing case names missing quoted variants,
    //    duplicate case, unknown case with typo edit, and `_` / `else` wildcards.
    let missing_src = r#"type Mood = enum<"calm", "busy", "tired">
component App
  state m: Mood = "calm"
  derive d = match m { case "calm" => 1 }
"#;
    let refused = support::refused(&[("main.pr", missing_src)], "main");
    let [only] = refused.as_slice() else { panic!("expected 1 refusal, got {refused:#?}") };
    assert_eq!(only.id, "match.not_exhaustive");
    assert!(only.message.contains("\"busy\"") && only.message.contains("\"tired\""), "{only:#?}");

    let dup_src = r#"type Mood = enum<"calm", "busy">
component App
  state m: Mood = "calm"
  derive d = match m { case "calm" => 1, case "calm", "busy" => 2 }
"#;
    assert!(support::refused(&[("main.pr", dup_src)], "main").iter().any(|r| r.id == "match.duplicate_case"));

    let unknown_src = r#"type Mood = enum<"calm", "busy">
component App
  state m: Mood = "calm"
  derive d = match m { case "clm" => 1, case "busy" => 2 }
"#;
    let refused = support::refused(&[("main.pr", unknown_src)], "main");
    let unk = refused.iter().find(|r| r.id == "match.unknown_case").expect("match.unknown_case");
    assert_eq!(unk.write.as_ref().map(|e| e.text.as_str()), Some("\"calm\""));

    for (what, wild) in [
        ("underscore", "case _ => 2"),
        ("else", "case else => 2"),
    ] {
        let src = format!(
            "type Mood = enum<\"calm\", \"busy\">\ncomponent App\n  state m: Mood = \"calm\"\n  derive d = match m {{ case \"calm\" => 1, {wild} }}\n"
        );
        let refused = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(refused.iter().any(|r| r.id == "match.enum_wildcard"), "{what}: {refused:#?}");
    }

    // 4. Export operation with exhaustive enum `match` and multi-case arms compiles & refuses wildcards/missing.
    let op_ok = r#"type Status = enum<"open", "closed", "archived">
shape Out
  text: string

export operation label(s: Status): Out
  match s
    case "open"
      Out(text="Open")
    case "closed", "archived"
      Out(text="Done")

component App
"#;
    compiles(op_ok);

    let op_missing = r#"type Status = enum<"open", "closed", "archived">
shape Out
  text: string

export operation label(s: Status): Out
  match s
    case "open"
      Out(text="Open")

component App
"#;
    let refused = support::refused(&[("main.pr", op_missing)], "main");
    assert!(refused.iter().any(|r| r.id == "match.not_exhaustive" && r.message.contains("\"closed\"") && r.message.contains("\"archived\"")), "{refused:#?}");

    // 5. Chained `?.` and right-associative `??` with ternary parentheses.
    let chain_src = r#"shape Leaf
  tag: option<string>
shape Mid
  leaf: option<Leaf>
shape Top
  mid: option<Mid>

component App
  state top: option<Top> = none
  state b: option<string> = none
  state flag = true
  derive deep = top?.mid?.leaf?.tag ?? b ?? "fallback"
  derive paren1 = (b ?? "x") == "x" ? 1 : 2
  derive paren2 = flag ? "yes" : (b ?? "no")
"#;
    compiles(chain_src);
}

#[test]
fn wave1_review_regressions() {
    // 1. Long forward type-alias chain resolves iteratively without deep recursion.
    let mut forward = String::new();
    for i in 0..1000 {
        forward.push_str(&format!("type A{i} = A{}\n", i + 1));
    }
    forward.push_str("type A1000 = number\ncomponent App\n  state x: A0 = 1\n");
    let handle = std::thread::Builder::new()
        .stack_size(512 << 10)
        .spawn(move || {
            let checked = check(&[("main.pr", forward.as_str())], "main");
            assert!(checked.is_ok(), "1000-deep forward alias chain failed: {:?}", checked.err());
        })
        .expect("spawn thread");
    handle.join().expect("forward alias thread panicked");

    // 2. Aliased map holding an entry-containing shape is refused (`entry.value`).
    let entry_alias_map = r#"routes nav
  home "/"

shape Wrapped
  e: Entry

type WrappedMap = map(enum<"a", "b">, Wrapped)
type WrappedList = Wrapped[]

shape HolderDirect
  m: WrappedMap

shape HolderNested
  m: map(enum<"a", "b">, WrappedList)

component App
"#;
    let refused = support::refused(&[("main.pr", entry_alias_map)], "main");
    let entry_refusals = refused.iter().filter(|r| r.id == "entry.value").count();
    assert_eq!(entry_refusals, 2, "expected 2 entry.value refusals, got {refused:#?}");

    // 3. Expanded type-alias value-depth limits are enforced at use sites after `shape_depths()`.
    let lists_31 = "[]".repeat(31);
    let lists_30 = "[]".repeat(30);
    let too_deep_alias = format!(
        "shape S\n  a: number\n\ntype Deep = S{lists_31}\n\ncomponent App\n  action go(x: Deep)\n"
    );
    let refused = support::refused(&[("main.pr", too_deep_alias.as_str())], "main");
    assert!(
        refused.iter().any(|r| r.id == "limit.type_nesting"),
        "expected limit.type_nesting for 31-list shape alias, got {refused:#?}"
    );
    let ok_depth_alias = format!(
        "shape S\n  a: number\n\ntype DeepOk = S{lists_30}\n\ncomponent App\n  action go(x: DeepOk)\n"
    );
    compiles(&ok_depth_alias);

    // 4. Chained `?.` works inside `export operation` for both optional and plain intermediate fields.
    let op_chain = r#"shape Profile
  nick: option<string>

shape PlainProfile
  nick: string

shape User
  profile: option<Profile>
  plain: PlainProfile

shape Out
  a: string
  b: string

export operation greetings(u: option<User>): Out
  Out(a=u?.profile?.nick ?? "guest", b=u?.plain?.nick ?? "anon")

component App
"#;
    compiles(op_chain);

    // 5. Coalesce fallback uses wider expected enum type (`Small` ?? `"c"` where `Big` is expected),
    //    and chained `?.` executes properly for both optional and non-optional intermediate fields.
    let wider_and_chain = r#"type Small = enum<"a", "b">
type Big = enum<"a", "b", "c">

shape Inner
  nick: option<string>
  tag: string

shape Outer
  opt_inner: option<Inner>
  plain_inner: Inner

fn widen(x: option<Small>): Big = x ?? "c"
fn widen_opt(x: option<Small>): option<Big> = x ?? some("c")

component App
  state s: option<Small> = none
  state o: option<Outer> = none

  derive widened = widen(s)
  derive widened_opt = widen_opt(s)
  derive opt_nick = o?.opt_inner?.nick ?? "guest"
  derive plain_tag = o?.plain_inner?.tag ?? "none"

  action set_s(v: option<Small>)
    s = v

  action set_o(v: option<Outer>)
    o = v
"#;
    let plan = compile(&[("main.pr", wider_and_chain)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("wider enum coalesce + chained `?.` failed:\n{r:#?}"));
    let set_s = plan_action(&plan, "set_s");
    let set_o = plan_action(&plan, "set_o");
    let widened = plan_derive(&plan, "widened");
    let widened_opt = plan_derive(&plan, "widened_opt");
    let opt_nick = plan_derive(&plan, "opt_nick");
    let plain_tag = plan_derive(&plan, "plain_tag");

    let mut state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(widened), Some(&Value::text("c")));
    assert_eq!(state.derive(widened_opt), Some(&Value::some(Value::text("c"))));
    assert_eq!(state.derive(opt_nick), Some(&Value::text("guest")));
    assert_eq!(state.derive(plain_tag), Some(&Value::text("none")));

    run_action(&plan, &mut state, set_s, vec![Value::some(Value::text("b"))]).expect("set_s");
    assert_eq!(state.derive(widened), Some(&Value::text("b")));
    assert_eq!(state.derive(widened_opt), Some(&Value::some(Value::text("b"))));

    let inner_val = Value::Record(vec![Value::some(Value::text("zed")), Value::text("vip")]);
    let outer_val = Value::Record(vec![Value::some(inner_val.clone()), inner_val]);
    run_action(&plan, &mut state, set_o, vec![Value::some(outer_val)]).expect("set_o");
    assert_eq!(state.derive(opt_nick), Some(&Value::text("zed")));
    assert_eq!(state.derive(plain_tag), Some(&Value::text("vip")));
}

#[test]
fn wave2_shorthand_defaults_and_auto_wrapping_compile_and_execute() {
    // 1. End-to-end execution: shape & prop shorthand, shape & prop compile-time defaults
    //    (including chained shape defaults, `??` defaults instantiated twice, rules + defaults,
    //    omitted `option<T>` props/fields/params orthogonal to `required`, auto-wrapping `T -> option<T>`
    //    across all supply sites, and positional+named `fn` calls staying positional).
    let src = r#"type Status = enum<"neutral", "warm", "alert">

shape Inner
  code: string = "ok"

shape Config
  limit: number = 50 min=1
  tone: Status = "neutral"
  inner: Inner = Inner()
  note: option<string>

shape Intake
  email: option<string> required
  tag: string = "" required

fn pick_opt(x: option<number>): option<number> = x ?? 99
fn positional_check(a: number, b: number): number = a * 10 + b
fn helper_opt(): option<string> = none

send save_note(title: string, note: option<string>)  needs server

routes nav
  home "/"

component App
  state limit = 25
  state tone: Status = "warm"
  state b = 7
  state picked: option<string> = "initial"
  state nums: option<number>[] = [1, none, 2]
  state cfg: Config = Config()
  state intake: Intake = Intake()
  state clicks = 0

  derive shorthand_cfg = Config(limit, tone)
  derive explicit_cfg = Config(limit=limit, tone=tone)
  derive cfg_equal = shorthand_cfg == explicit_cfg
  derive cfg_valid = valid(cfg)
  derive blank_valid = valid(intake)
  derive blank_problem = problem(intake.email)
  derive filled_intake = Intake(email="hi@example.com", tag="pro")
  derive filled_valid = valid(filled_intake)
  derive fn_wrapped = pick_opt(5)
  derive fn_omitted = pick_opt()
  derive pos_result = positional_check(b, b=3)

  action bump
    clicks = clicks + 1
    picked = "updated"
    save_note(title="Hello")
    save_note(title="Hello", note="World")

  action set_picked(v: option<string>)
    picked = v

  action invoke_auto
    set_picked("from-action")

  view
    for e in stack(nav) key=e.id
      Home(tone, bump)

component Home
  props
    tone: Status = "neutral"
    bump: action

  view
    column
      Badge(tone, bump)
      Badge(bump)
      Badge(tone="alert", label="Custom", bump)

component Badge
  props
    tone: Status = "neutral"
    label: string = helper_opt() ?? "Default"
    subtitle: option<string>
    bump: action

  view
    button press=bump
      text `${tone}:${label}:${subtitle ?? "none"}`
"#;
    let plan = compile(&[("main.pr", src)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("Wave 2 program failed:\n{r:#?}"));

    let cfg_equal = plan_derive(&plan, "cfg_equal");
    let blank_valid = plan_derive(&plan, "blank_valid");
    let blank_problem = plan_derive(&plan, "blank_problem");
    let filled_valid = plan_derive(&plan, "filled_valid");
    let fn_wrapped = plan_derive(&plan, "fn_wrapped");
    let fn_omitted = plan_derive(&plan, "fn_omitted");
    let pos_result = plan_derive(&plan, "pos_result");
    let picked = plan_slot(&plan, "picked");
    let cfg_slot = plan_slot(&plan, "cfg");
    let nums_slot = plan_slot(&plan, "nums");
    let bump = plan_action(&plan, "bump");
    let invoke_auto = plan_action(&plan, "invoke_auto");

    let mut state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(cfg_equal), Some(&Value::Bool(true)));
    assert_eq!(state.derive(blank_valid), Some(&Value::Bool(false)));
    assert_eq!(state.derive(blank_problem), Some(&Value::some(Value::text("required"))));
    assert_eq!(state.derive(filled_valid), Some(&Value::Bool(true)));
    assert_eq!(state.derive(fn_wrapped), Some(&Value::some(Value::number(5.0).unwrap())));
    assert_eq!(state.derive(fn_omitted), Some(&Value::some(Value::number(99.0).unwrap())));
    // `positional_check(b, b=3)` binds `b` (7) to parameter 0 (`a`) and `b=3` to parameter 1 (`b`) -> 73!
    assert_eq!(state.derive(pos_result), Some(&Value::number(73.0).unwrap()));
    assert_eq!(state.slot(picked), Some(&Value::some(Value::text("initial"))));
    assert_eq!(
        state.slot(cfg_slot),
        Some(&Value::Record(vec![
            Value::number(50.0).unwrap(),
            Value::text("neutral"),
            Value::Record(vec![Value::text("ok")]),
            Value::None,
        ]))
    );
    assert_eq!(
        state.slot(nums_slot),
        Some(&Value::List(vec![
            Value::some(Value::number(1.0).unwrap()),
            Value::None,
            Value::some(Value::number(2.0).unwrap()),
        ]))
    );

    run_action(&plan, &mut state, bump, vec![]).expect("bump");
    assert_eq!(state.slot(picked), Some(&Value::some(Value::text("updated"))));
    run_action(&plan, &mut state, invoke_auto, vec![]).expect("invoke_auto");
    assert_eq!(state.slot(picked), Some(&Value::some(Value::text("from-action"))));

    // 2. Bare component use with all props defaulted/optional compiles without parentheses,
    //    and `export operation` supports shorthand, defaults, and optional auto-wrapping.
    let op_and_bare = r#"shape Card
  title: string = "Hello"
  note: option<string>

export operation make_card(note: string): Card
  Card(note)

routes nav
  home "/"

component App
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column
      Pill

component Pill
  props
    label: string = "New"
    tag: option<string>
  view
    text label
"#;
    compiles(op_and_bare);

    // 3. Refusal edge cases:
    //    - `option == T` stays strictly refused (`option.value_needed`)
    //    - non-fixed prop/shape defaults refuse (`state.start_not_fixed`)
    //    - action prop default refuses (`action.held`)
    //    - cyclic shape defaults refuse (`type.recursive_shape`)
    //    - non-name positional arg in shape/component refuses (`call.arguments`)
    //    - duplicate shorthand + named arg refuses (`call.arguments` / `props.twice`)
    //    - non-optional prop without default still refuses (`props.missing`)
    let refusals = [
        (
            "strict option == plain",
            "component App\n  state x: option<number> = 1\n  derive eq = x == 1\n",
            "option.value_needed",
        ),
        (
            "non-fixed shape default",
            "resource client n: number\nshape Bad\n  x: number = n\ncomponent App\n",
            "state.start_not_fixed",
        ),
        (
            "non-fixed prop default",
            "resource client n: number\nroutes nav\n  home \"/\"\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Child\ncomponent Child\n  props\n    x: number = n\n  view\n    text `${x}`\n",
            "state.start_not_fixed",
        ),
        (
            "action prop default",
            "routes nav\n  home \"/\"\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Child\ncomponent Child\n  props\n    tap: action = 1\n  view\n    text \"hi\"\n",
            "action.held",
        ),
        (
            "cyclic shape default",
            "shape A\n  x: number = B().y\nshape B\n  y: number = A().x\ncomponent App\n",
            "type.recursive_shape",
        ),
        (
            "positional literal in shape",
            "shape Pair\n  a: number\ncomponent App\n  derive p = Pair(1)\n",
            "call.arguments",
        ),
        (
            "positional literal in component",
            "routes nav\n  home \"/\"\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Child(1)\ncomponent Child\n  props\n    a: number\n  view\n    text `${a}`\n",
            "call.arguments",
        ),
        (
            "duplicate shorthand in shape",
            "shape Pair\n  a: number\ncomponent App\n  state a = 1\n  derive p = Pair(a, a=2)\n",
            "call.arguments",
        ),
        (
            "duplicate shorthand in component",
            "routes nav\n  home \"/\"\ncomponent App\n  state a = 1\n  view\n    for e in stack(nav) key=e.id\n      Child(a, a=2)\ncomponent Child\n  props\n    a: number\n  view\n    text `${a}`\n",
            "props.twice",
        ),
        (
            "missing required non-optional prop",
            "routes nav\n  home \"/\"\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Child\ncomponent Child\n  props\n    a: number\n    b: option<number>\n  view\n    text `${a}`\n",
            "route.prop_not_given",
        ),
        (
            "missing required non-optional prop in child view",
            "routes nav\n  home \"/\"\ncomponent App\n  view\n    for e in stack(nav) key=e.id\n      Home\ncomponent Home\n  view\n    Child\ncomponent Child\n  props\n    a: number\n    b: option<number>\n  view\n    text `${a}`\n",
            "props.missing",
        ),
    ];
    for (what, source, expected_id) in refusals {
        let got = support::refused(&[("main.pr", source)], "main");
        assert!(
            got.iter().any(|r| r.id == expected_id),
            "{what}: expected `{expected_id}`, got {got:#?}"
        );
    }
}

#[test]
fn wave2_default_graph_depth_metering_and_tag_guard() {
    // 1. Non-cyclic mutual reference where A supplies B's field explicitly compiles and evaluates to 3.
    let mutual_ok = r#"shape A
  x: number = B(y=3).y

shape B
  y: number = A().x

component App
  derive ax = A().x
  derive by = B().y
"#;
    let plan = compile(&[("main.pr", mutual_ok)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("non-cyclic mutual shape default should compile:\n{r:#?}"));
    let state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(plan_derive(&plan, "ax")), Some(&Value::number(3.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "by")), Some(&Value::number(3.0).unwrap()));

    // 2. Indirect default cycle routed through a top-level function refuses with `type.recursive_shape`.
    let fn_cycle = r#"shape A
  x: number = helper()

fn helper(): number = A().x

component App
  derive ax = A().x
"#;
    let got = support::refused(&[("main.pr", fn_cycle)], "main");
    assert!(
        got.iter().any(|r| r.id == "type.recursive_shape"),
        "indirect default cycle via fn should refuse with type.recursive_shape, got {got:#?}"
    );

    // 3. Deep acyclic default chain (> MAX_DEPTH) refuses cleanly with `limit.depth` without stack overflow.
    let mut deep = String::new();
    for i in 0..140 {
        deep.push_str(&format!("shape S{i}\n"));
        if i + 1 < 140 {
            deep.push_str(&format!("  x: number = S{}().x\n\n", i + 1));
        } else {
            deep.push_str("  x: number = 1\n\n");
        }
    }
    deep.push_str("component App\n  derive out = S0().x\n");
    let deep_refused = support::refused(&[("main.pr", &deep)], "main");
    assert!(
        deep_refused.iter().any(|r| r.id == "limit.depth"),
        "deep default chain should refuse with limit.depth, got {deep_refused:#?}"
    );

    // 4. Huge string default instantiated many times is metered and refuses with `limit.work`.
    let big = "a".repeat(20_000);
    let mut amp = format!("shape Big\n  s: string = \"{big}\"\n\ncomponent App\n  derive xs = [\n");
    for i in 0..400 {
        let sep = if i + 1 < 400 { "," } else { "" };
        amp.push_str(&format!("    Big().s{sep}\n"));
    }
    amp.push_str("  ]\n");
    let amp_err = check(&[("main.pr", &amp)], "main").expect_err("large string default amplification must hit limit.work");
    assert!(
        amp_err.ran_out || amp_err.refusals.iter().any(|r| r.id == "limit.work"),
        "expected limit.work, got {amp_err:#?}"
    );

    // 5. Library `tag` fields must NOT accept `= <default>` syntax.
    let tag_default = "tag Box\n  pad: number = 4\n";
    let read_res = primer_compile::read(tag_default);
    assert!(
        !read_res.refusals.is_empty(),
        "tag field default syntax must be refused by reader"
    );

    // 6. Enclosing expression depth + default depth > MAX_DEPTH refuses cleanly
    //    with `limit.depth` on a 2 MiB thread instead of overflowing the stack.
    let mut nested = String::from("fn id(n: number): number = n\n\n");
    for i in 0..64 {
        nested.push_str(&format!("shape S{i}\n"));
        if i + 1 < 64 {
            nested.push_str(&format!("  x: number = S{}().x\n\n", i + 1));
        } else {
            nested.push_str("  x: number = 1\n\n");
        }
    }
    let mut call_chain = String::from("S0().x");
    for _ in 0..50 {
        call_chain = format!("id({call_chain})");
    }
    nested.push_str(&format!("component App\n  derive out = {call_chain}\n"));
    let handle = std::thread::Builder::new()
        .stack_size(2 * 1024 * 1024)
        .spawn(move || support::refused(&[("main.pr", &nested)], "main"))
        .expect("spawn 2MiB stack thread");
    let nested_refused = handle.join().expect("checker must not overflow 2MiB stack");
    assert!(
        nested_refused.iter().any(|r| r.id == "limit.depth"),
        "expected limit.depth for 50 nested id() + 64-shape default chain, got {nested_refused:#?}"
    );

    // 7. `case some(B)` shadowing must be scoped only to its own arm, never
    //    hiding `B()` in the match subject or sibling arms.
    let match_shadow_ok = r#"shape A
  x: number = match B().y { case some(B) => B, case none => 0 }

shape B
  y: option<number> = 22

component App
  derive out = A().x
"#;
    let plan = compile(&[("main.pr", match_shadow_ok)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("scoped match shadow should compile:\n{r:#?}"));
    let state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(plan_derive(&plan, "out")), Some(&Value::number(22.0).unwrap()));

    let match_shadow_cycle = r#"shape A
  x: number = match helper() { case some(helper) => helper, case none => 0 }

fn helper(): option<number> = some(A().x)

component App
  derive out = A().x
"#;
    let cycle_refused = support::refused(&[("main.pr", match_shadow_cycle)], "main");
    assert!(
        cycle_refused.iter().any(|r| r.id == "type.recursive_shape"),
        "match arm shadowing must not hide function cycle in match subject, got {cycle_refused:#?}"
    );
}

#[test]
fn wave3_mutations_then_else_warnings_and_parse_builtins() {
    // 1. `refreshes` before `then(val)` and `else(err)`, plus standalone `else`.
    let ok_src = r#"shape Res
  label: string

source status(): Res  needs client
send save(name: string): Res  needs client

component App
  resource cur = status()
  state out = ""
  state err_code = ""
  state standalone_err = false

  mutation saved: Res  queue  refreshes cur  then on_saved  else on_failed
  mutation only_else: Res  else on_only_else

  action go
    send saved = save("a")
    send only_else = save("b")

  action on_saved(res: Res)
    out = res.label

  action on_failed(err: Failure)
    err_code = err.code

  action on_only_else
    standalone_err = true
"#;
    let checked = primer_compile::check(&[("main.pr", ok_src)], "main")
        .unwrap_or_else(|r| panic!("Wave 3 mutation should check clean:\n{r:#?}"));
    let (emitted, warnings) = primer_compile::emit_with_warnings(&checked, &[("main.pr", ok_src)], &HEADER);
    let (plan, _, _, _) = emitted.unwrap_or_else(|r| panic!("emit failed:\n{r:#?}"));
    assert!(warnings.is_empty(), "expected zero warnings, got {warnings:?}");
    assert!(plan.tables().mutations[0].then_takes_value);
    assert!(plan.tables().mutations[0].else_takes_failure);
    assert!(plan.tables().mutations[1].then.is_none());
    assert!(plan.tables().mutations[1].else_action.is_some());
    assert!(!plan.tables().mutations[1].else_takes_failure);

    // 2. `action.recursive` cycle through `else` is refused.
    let cycle_else = r#"shape Res
  ok: boolean
send ping(): Res  needs client
component App
  mutation m: Res  else retry
  action retry
    send m = ping()
"#;
    let refused = support::refused(&[("main.pr", cycle_else)], "main");
    assert!(
        refused.iter().any(|r| r.id == "action.recursive"),
        "expected action.recursive through else, got {refused:#?}"
    );

    // 3. `parallel` with `else` is refused (`mutation.parallel_else`), wrong `then`/`else`
    //    parameter types refused (`mutation.then_params`, `mutation.else_params`).
    let parallel_else = r#"shape Res
  ok: boolean
send ping(): Res  needs client
component App
  mutation m: Res  parallel  else on_err
  action on_err
    exit
"#;
    refused_at(parallel_else, "mutation.parallel_else", "else on_err", 0);

    let bad_else = r#"shape Res
  ok: boolean
send ping(): Res  needs client
component App
  state s = ""
  mutation m: Res  else on_err
  action on_err(msg: string)
    s = msg
"#;
    refused_at(bad_else, "mutation.else_params", "on_err", 0);

    let bad_then = r#"shape Res
  ok: boolean
send ping(): Res  needs client
component App
  state s = ""
  mutation m: Res  then on_ok
  action on_ok(a: Res, b: Res)
    s = a.ok ? "y" : "n"
"#;
    refused_at(bad_then, "mutation.then_params", "on_ok", 0);

    // 4. Shared `then` handler does NOT trigger `mutation.dead_none`.
    let shared_then = r#"shape Res
  ok: boolean
send ping(): Res  needs client
event client kicked()
component App
  state ok = false
  state err = false
  mutation m: Res  then handle  else on_fail
  on kicked
    handle
  action handle
    match m
      case some(r)
        ok = r.ok
      case none
        err = true
  action on_fail
    err = true
"#;
    let shared_checked = primer_compile::check(&[("main.pr", shared_then)], "main").expect("shared checks");
    let (_, shared_warnings) = primer_compile::emit_with_warnings(&shared_checked, &[("main.pr", shared_then)], &HEADER);
    assert!(
        !shared_warnings.warnings.iter().any(|w| w.id == "mutation.dead_none"),
        "shared then handler must not trigger mutation.dead_none: {shared_warnings:?}"
    );

    // 4b. Clearing a mutation (`m = none`) inside an exclusive `then` handler
    //     queues a post-action clear while the action still reads the pre-action
    //     snapshot, so a subsequent `match m` with a non-empty `case none` is
    //     still dead and MUST emit `mutation.dead_none`.
    let cleared_before_match = r#"shape Res
  ok: boolean
send ping(): Res  needs client
component App
  state ok = false
  state err = false
  mutation m: Res  then handle  else on_fail
  action handle
    m = none
    match m
      case some(r)
        ok = r.ok
      case none
        err = true
  action on_fail
    err = true
"#;
    let cleared_checked = primer_compile::check(&[("main.pr", cleared_before_match)], "main").expect("cleared checks");
    let (_, cleared_warnings) =
        primer_compile::emit_with_warnings(&cleared_checked, &[("main.pr", cleared_before_match)], &HEADER);
    assert!(
        cleared_warnings.warnings.iter().any(|w| w.id == "mutation.dead_none"),
        "m = none before match m in exclusive then handler must still warn mutation.dead_none: {cleared_warnings:?}"
    );

    // 5. Global `parse_digits`, `parse_int`, `parse_number` runtime evaluation + shadowing.
    let parse_src = r#"component App
  derive a = parse_digits("04", 2) ?? -1
  derive b = parse_digits("4", 2) ?? -1
  derive c = parse_int("-0") ?? -1
  derive d = parse_int("9007199254740991") ?? -1
  derive e = parse_int("9007199254740992") ?? -1
  derive f = parse_number("-12.5") ?? -1
  derive g = parse_number("1e3") ?? -1
  derive h = parse_number(" 42") ?? -1
"#;
    let plan = compile(&[("main.pr", parse_src)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("parse builtins failed:\n{r:#?}"));
    let state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(plan_derive(&plan, "a")), Some(&Value::number(4.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "b")), Some(&Value::number(-1.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "c")), Some(&Value::number(0.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "d")), Some(&Value::number(9_007_199_254_740_991.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "e")), Some(&Value::number(-1.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "f")), Some(&Value::number(-12.5).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "g")), Some(&Value::number(-1.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "h")), Some(&Value::number(-1.0).unwrap()));

    // Author's own `fn parse_int` shadows the global builtin cleanly.
    let shadowed = r#"fn parse_int(s: string): number = 777
component App
  derive out = parse_int("abc")
"#;
    let shadowed_plan = compile(&[("main.pr", shadowed)], "main", &HEADER).expect("shadowed parse_int compiles");
    let shadowed_state = State::new(&shadowed_plan).expect("shadowed state");
    assert_eq!(shadowed_state.derive(plan_derive(&shadowed_plan, "out")), Some(&Value::number(777.0).unwrap()));
}

/// Wave D (#11): Option-boundary parity matrix covering ALL 5 fixed compiler
/// option-lifting gaps plus strict `option.value_needed` preservation.
#[test]
fn wave_d_option_boundary_parity_matrix() {
    use primer_compile::{CatalogSpec, CheckOptions, ExternalPackages, check_with_options};

    // ---- Gap 1: External-library host widget props (`library_widget_prop_attr`) ----
    let ui_lib = "\
export shape Row
  id: string

export tag ui-panel host=\"acme-ui\"
  title: string
  subtitle: option<string>
  count: option<number>
  active: option<boolean>
  kind: option<enum<\"a\", \"b\", \"c\">>
  row: option<Row>
  items: option<string>[]
";
    let widget_ok = "\
use Row, ui-panel from \"acme/ui\"

routes nav
  home \"/\"

component App
  view
    for e in stack(nav) key=e.id
      Panel

component Panel
  state flag = true
  state narrow: enum<\"a\", \"b\"> = \"a\"
  view
    column
      ui-panel title=narrow subtitle=\"plain\" count=42 active=true kind=narrow row=Row(id=\"r1\") items=[\"x\", none]
      ui-panel title=\"ok\" subtitle=(flag ? \"yes\" : none) count=(flag ? 7 : none) kind=(flag ? \"b\" : none) items=(flag ? [\"y\", none] : [])
";
    let ext = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/ui", ui_lib)],
        ..ExternalPackages::default()
    };
    let sandboxed = CheckOptions {
        external: ext,
        catalog: CatalogSpec::SANDBOXED,
        declared_capabilities: Some(&[]),
        ..CheckOptions::default()
    };
    check_with_options(&[("main.pr", widget_ok)], sandboxed, "main")
        .unwrap_or_else(|r| panic!("Gap 1 widget option lifting must succeed:\n{}", r.text(&[("main.pr", widget_ok)])));

    // Mismatched type and unguarded optional on library widget prop are still refused.
    let widget_bad_type = "\
use ui-panel from \"acme/ui\"
routes nav
  home \"/\"
component App
  view
    for e in stack(nav) key=e.id
      Panel
component Panel
  view
    ui-panel title=\"ok\" count=\"not-a-number\"
";
    let bad = check_with_options(&[("main.pr", widget_bad_type)], sandboxed, "main")
        .expect_err("wrong type on widget prop must be refused");
    assert!(bad.refusals.iter().any(|r| r.id == "type.mismatch"), "{bad:#?}");

    let widget_unguarded = "\
use ui-panel from \"acme/ui\"
routes nav
  home \"/\"
component App
  view
    for e in stack(nav) key=e.id
      Panel
component Panel
  state opt: option<string> = none
  view
    ui-panel title=opt
";
    let unguarded = check_with_options(&[("main.pr", widget_unguarded)], sandboxed, "main")
        .expect_err("unguarded optional into required widget prop must be refused");
    assert!(unguarded.refusals.iter().any(|r| r.id == "optional.unguarded"), "{unguarded:#?}");

    // ---- Gap 2: `export operation` typed `let` & `operation_extern_return_type` ----
    let ops_lib = "\
shape Item
  id: string

source fetch_item(id: string): Item  needs data.read
source list_items(): Item[]  needs data.read
";
    let ops_ok = "\
use Item, fetch_item, list_items from \"acme/data\"

shape Out
  label: option<string>
  found: option<string>
  nums: option<number>[]
  rows: option<Item>[]

export operation check_typed_lets(flag: boolean): Out  needs data.read
  let a: option<string> = \"plain\"
  let b: option<string> = flag ? \"yes\" : none
  let xs: option<number>[] = [1, none]
  let maybe_item: option<Item> = fetch_item(id=\"1\")
  let found_id: option<string> = match maybe_item { case some(it) => it.id, case none => none }
  let all = list_items()
  let opt_rows: option<Item>[] = map(all, it => Item(id=it.id))
  Out(label=(b ?? a), found=found_id, nums=xs, rows=opt_rows)

component App
  derive ok = true
";
    let ops_ext = ExternalPackages {
        prefixes: &["acme"],
        modules: &[("acme/data", ops_lib)],
        ..ExternalPackages::default()
    };
    let ops_opts = CheckOptions {
        external: ops_ext,
        catalog: CatalogSpec::SANDBOXED,
        declared_capabilities: Some(&["data.read"]),
        ..CheckOptions::default()
    };
    check_with_options(&[("main.pr", ops_ok)], ops_opts, "main")
        .unwrap_or_else(|r| panic!("Gap 2 operation typed lets must succeed:\n{}", r.text(&[("main.pr", ops_ok)])));

    let ops_bad = "\
shape Out
  ok: boolean
export operation bad_let(): Out
  let x: option<number> = \"nope\"
  Out(ok=true)
component App
  derive ok = true
";
    let bad_op = check_with_options(&[("main.pr", ops_bad)], ops_opts, "main")
        .expect_err("wrong type on operation typed let must be refused");
    assert!(bad_op.refusals.iter().any(|r| r.id == "type.mismatch"), "{bad_op:#?}");

    // ---- Gap 3: `source`/`send ... needs server` answer expression ----
    let steps_ok = "\
use picture from \"nuxie/media\"

shape Art
  url: option<string>

source always_art(): option<string>  needs server
  let pic = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"sunrise\")
  pic.address

source maybe_art(show: boolean): option<string>  needs server
  let pic = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"sunset\")
  show ? pic.address : none

source maybe_shape(show: boolean): option<Art>  needs server
  let pic = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"dawn\")
  show ? Art(url=pic.address) : none

send wrap_art(): Art  needs server
  let pic = picture(model=\"xai/grok-imagine-image-2.0\", prompt=\"dusk\")
  Art(url=pic.address)

component App
  derive ok = true
";
    check(&[("main.pr", steps_ok)], "main")
        .unwrap_or_else(|r| panic!("Gap 3 server source/send option answer must succeed:\n{}", r.text(&[("main.pr", steps_ok)])));

    // ---- Gap 4: `map(xs, x => ...)` lambda body propagates Want::Need ----
    let map_ok = "\
fn lift_all(xs: string[]): option<string>[] = map(xs, x => x)
fn lift_mixed(xs: string[]): option<string>[] = map(xs, x => x == \"\" ? none : x)
fn lift_opt_list(xs: string[]): option<option<string>[]> = map(xs, x => x == \"\" ? none : x)

component App
  state xs: string[] = [\"a\", \"\", \"b\"]
  derive lifted = lift_all(xs)
  derive mixed = lift_mixed(xs)
  derive opt_list = lift_opt_list(xs)
";
    let plan = compile(&[("main.pr", map_ok)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("Gap 4 map option lifting must compile:\n{}", r.text(&[("main.pr", map_ok)])));
    let state = State::new(&plan).expect("state init");
    assert_eq!(
        state.derive(plan_derive(&plan, "lifted")),
        Some(&Value::List(vec![
            Value::some(Value::text("a")),
            Value::some(Value::text("")),
            Value::some(Value::text("b")),
        ]))
    );
    assert_eq!(
        state.derive(plan_derive(&plan, "mixed")),
        Some(&Value::List(vec![
            Value::some(Value::text("a")),
            Value::None,
            Value::some(Value::text("b")),
        ]))
    );

    // Wrong map element type refuses once cleanly against the item type.
    let map_bad = "\
fn bad_lift(xs: string[]): option<number>[] = map(xs, x => x)
component App
  state xs: string[] = [\"a\"]
  derive bad = bad_lift(xs)
";
    let map_refused = support::refused(&[("main.pr", map_bad)], "main");
    assert_eq!(map_refused.len(), 1, "expected single refusal, got {map_refused:#?}");
    assert_eq!(map_refused[0].id, "type.mismatch");

    // ---- Gap 5: `want_needs_some` no longer suggests `some(...)` on Want::Hint enum typos ----
    let hint_typo = "\
fn pick(plan: option<enum<\"free\", \"pro\">>): option<enum<\"free\", \"pro\">> = plan ?? fro
component App
  state plan: option<enum<\"free\", \"pro\">> = none
  derive chosen = pick(plan)
";
    let hint_refused = support::refused(&[("main.pr", hint_typo)], "main");
    assert_eq!(hint_refused.len(), 1, "{hint_refused:#?}");
    assert_eq!(hint_refused[0].id, "enum.not_member");
    assert_eq!(hint_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("\"pro\""));

    let hint_bare = "\
fn pick(plan: option<enum<\"free\", \"pro\">>): option<enum<\"free\", \"pro\">> = plan ?? pro
component App
  state plan: option<enum<\"free\", \"pro\">> = none
  derive chosen = pick(plan)
";
    let bare_refused = support::refused(&[("main.pr", hint_bare)], "main");
    assert_eq!(bare_refused.len(), 1, "{bare_refused:#?}");
    assert_eq!(bare_refused[0].id, "value.unquoted");
    assert_eq!(bare_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("\"pro\""));

    // Strict comparison and untyped agreement hints STILL preserve `some("pro")` machine-applicable edits.
    let strict_eq_bare = app(
        "",
        "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive eq = plan == pro\n",
    );
    let eq_bare_refused = support::refused(&[("main.pr", strict_eq_bare.as_str())], "main");
    assert_eq!(eq_bare_refused.len(), 1, "{eq_bare_refused:#?}");
    assert_eq!(eq_bare_refused[0].id, "value.unquoted");
    assert_eq!(eq_bare_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("some(\"pro\")"));

    let strict_eq_typo = app(
        "",
        "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive eq = plan == fro\n",
    );
    let eq_typo_refused = support::refused(&[("main.pr", strict_eq_typo.as_str())], "main");
    assert_eq!(eq_typo_refused.len(), 1, "{eq_typo_refused:#?}");
    assert_eq!(eq_typo_refused[0].id, "enum.not_member");
    assert_eq!(eq_typo_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("some(\"pro\")"));

    let strict_agree_bare = app(
        "",
        "  state plan: option<enum<\"free\", \"pro\">> = none\n  state flag = true\n  derive pick = flag ? plan : pro\n",
    );
    let agree_refused = support::refused(&[("main.pr", strict_agree_bare.as_str())], "main");
    assert_eq!(agree_refused.len(), 1, "{agree_refused:#?}");
    assert_eq!(agree_refused[0].id, "value.unquoted");
    assert_eq!(agree_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("some(\"pro\")"));

    // Coalescing subject (`pro ?? plan`) and strict-comparison coalescing fallback (`plan == (none ?? pro)`)
    // preserve machine-applicable `some("pro")` edits, while plain-enum agreement & quoted comparison
    // (`(plan ?? pro) == "free"`, `flag ? basic : (plan ?? pro)`, `flag ? basic : pro`) preserve `"pro"`.
    let coalesce_subject_bare = app(
        "",
        "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive pick = pro ?? plan\n",
    );
    let coal_subj_refused = support::refused(&[("main.pr", coalesce_subject_bare.as_str())], "main");
    assert_eq!(coal_subj_refused.len(), 1, "{coal_subj_refused:#?}");
    assert_eq!(coal_subj_refused[0].id, "value.unquoted");
    assert_eq!(coal_subj_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("some(\"pro\")"));

    let strict_eq_none_coalesce_bare = app(
        "",
        "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive eq = plan == (none ?? pro)\n",
    );
    let eq_none_coal_refused = support::refused(&[("main.pr", strict_eq_none_coalesce_bare.as_str())], "main");
    assert_eq!(eq_none_coal_refused.len(), 1, "{eq_none_coal_refused:#?}");
    assert_eq!(eq_none_coal_refused[0].id, "value.unquoted");
    assert_eq!(eq_none_coal_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("some(\"pro\")"));

    let coalesce_eq_quoted_bare = app(
        "",
        "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive eq = (plan ?? pro) == \"free\"\n",
    );
    let coal_eq_quoted_refused = support::refused(&[("main.pr", coalesce_eq_quoted_bare.as_str())], "main");
    assert_eq!(coal_eq_quoted_refused.len(), 1, "{coal_eq_quoted_refused:#?}");
    assert_eq!(coal_eq_quoted_refused[0].id, "value.unquoted");
    assert_eq!(coal_eq_quoted_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("\"pro\""));

    let plain_agree_coalesce_bare = app(
        "",
        "  state basic: enum<\"free\", \"pro\"> = \"free\"\n  state plan: option<enum<\"free\", \"pro\">> = none\n  state flag = true\n  derive pick = flag ? basic : (plan ?? pro)\n",
    );
    let plain_agree_coal_refused = support::refused(&[("main.pr", plain_agree_coalesce_bare.as_str())], "main");
    assert_eq!(plain_agree_coal_refused.len(), 1, "{plain_agree_coal_refused:#?}");
    assert_eq!(plain_agree_coal_refused[0].id, "value.unquoted");
    assert_eq!(plain_agree_coal_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("\"pro\""));

    let plain_agree_direct_bare = app(
        "",
        "  state basic: enum<\"free\", \"pro\"> = \"free\"\n  state flag = true\n  derive pick = flag ? basic : pro\n",
    );
    let plain_agree_direct_refused = support::refused(&[("main.pr", plain_agree_direct_bare.as_str())], "main");
    assert_eq!(plain_agree_direct_refused.len(), 1, "{plain_agree_direct_refused:#?}");
    assert_eq!(plain_agree_direct_refused[0].id, "value.unquoted");
    assert_eq!(plain_agree_direct_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("\"pro\""));

    // Agreement with `option<enum>[]` preserves `some("pro")` for list elements,
    // while agreement with plain `enum[]` suggests plain `"pro"`.
    let opt_list_agree_bare = app(
        "",
        "  state plans: option<enum<\"free\", \"pro\">>[] = []\n  state flag = true\n  derive pick = flag ? plans : [pro]\n",
    );
    let opt_list_refused = support::refused(&[("main.pr", opt_list_agree_bare.as_str())], "main");
    assert_eq!(opt_list_refused.len(), 1, "{opt_list_refused:#?}");
    assert_eq!(opt_list_refused[0].id, "value.unquoted");
    assert_eq!(opt_list_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("some(\"pro\")"));

    let plain_list_agree_bare = app(
        "",
        "  state basics: enum<\"free\", \"pro\">[] = []\n  state flag = true\n  derive pick = flag ? basics : [pro]\n",
    );
    let plain_list_refused = support::refused(&[("main.pr", plain_list_agree_bare.as_str())], "main");
    assert_eq!(plain_list_refused.len(), 1, "{plain_list_refused:#?}");
    assert_eq!(plain_list_refused[0].id, "value.unquoted");
    assert_eq!(plain_list_refused[0].write.as_ref().map(|e| e.text.as_str()), Some("\"pro\""));

    // Plain enum comparison with coalescing fallback still compiles cleanly (`(plan ?? "pro") == "free"`).
    compiles(&app(
        "",
        "  state plan: option<enum<\"free\", \"pro\">> = none\n  derive eq = (plan ?? \"pro\") == \"free\"\n",
    ));

    // ---- Intentionally strict `option.value_needed` preserved ----
    let strict_cases = [
        ("option == plain", app("", "  state opt: option<string> = none\n  derive eq = opt == \"free\"\n")),
        ("plain == option", app("", "  state opt: option<string> = none\n  derive eq = \"free\" == opt\n")),
        ("option != plain", app("", "  state opt: option<string> = none\n  derive eq = opt != \"free\"\n")),
        ("untyped derive ternary", app("", "  state flag = true\n  derive d = flag ? \"a\" : none\n")),
        ("untyped derive list", app("", "  derive xs = [1, none]\n")),
        ("untyped action let", app("", "  state flag = true\n  action go\n    let x = flag ? \"a\" : none\n    let _y = x == none\n")),
    ];
    for (label, src) in strict_cases {
        let refused = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            refused.iter().any(|r| r.id == "option.value_needed"),
            "{label}: expected option.value_needed, got {refused:#?}"
        );
    }

    // ---- Compiler-checked `collect_redundant_some` flag ----
    let redundant_src = "\
shape S
  x: option<string>

fn drop_map_fn(): option<string>[] = map([\"e\"], s => some(s))

component App
  state opt: option<string> = some(\"a\")
  derive keep_untyped = some(\"b\")
  derive keep_eq = opt == some(\"a\")
  derive keep_coalesce = opt ?? some(\"c\")
  derive drop_shape = S(x=some(\"d\"))
  derive drop_map = drop_map_fn()
";
    let default_checked = check(&[("main.pr", redundant_src)], "main").expect("default check");
    assert!(
        default_checked.redundant_somes.is_empty(),
        "collect_redundant_some defaults to false"
    );
    let collected = check_with_options(
        &[("main.pr", redundant_src)],
        CheckOptions { collect_redundant_some: true, verify_edits: false, ..CheckOptions::default() },
        "main",
    )
    .expect("collected check");
    assert_eq!(
        collected.redundant_somes.len(),
        3,
        "expected exactly 3 redundant some() calls (state opt, S(x=...), map body), got: {:#?}",
        collected.redundant_somes
    );
}

#[test]
fn wave_a1_collections_runtime_non_shadowing_and_refusals() {
    // 1. Runtime execution of all 6 bounded collection builtins (`find`, `any`, `all`, `count`,
    //    `contains`, `remove`) including `option<T>[]` flattening, vacuous `all([])`, empty
    //    lists, duplicate removal preserving order, typed option lifting in `contains`/`remove`,
    //    and non-shadowing alongside `state count`, `derive all`, `action remove`.
    let src = r#"shape Item
  id: string
  active: boolean
  score: number

fn target_val(x: number): number = x + 1

component App
  state count = 99
  state items: Item[] = [
    Item(id="a", active=false, score=10),
    Item(id="b", active=true, score=20),
    Item(id="c", active=true, score=30)
  ]
  state empty_items: Item[] = []
  state nums: number[] = [1, 2, 2, 3, 2]
  state opt_words: option<string>[] = [none, some("beta"), some("gamma")]
  state opt_only_none: option<string>[] = [none, none]
  derive all = false

  derive found_id = match find(items, i => i.active) { case some(i) => i.id, case none => "none" }
  derive found_none = match find(items, i => i.score > 100) { case some(i) => i.id, case none => "missing" }
  derive found_flat = find(opt_words, w => w != none) ?? "empty"
  derive found_flat_none = find(opt_only_none, w => w != none) ?? "empty"
  derive found_empty = match find(empty_items, i => i.active) { case some(i) => i.id, case none => "empty" }

  derive has_active = any(items, i => i.active)
  derive has_huge = any(items, i => i.score > 100)
  derive has_empty = any(empty_items, i => i.active)

  derive all_pos = all(items, i => i.score > 0)
  derive all_active = all(items, i => i.active)
  derive all_empty = all(empty_items, i => i.active)

  derive active_count = count(items, i => i.active)
  derive huge_count = count(items, i => i.score > 100)
  derive empty_count = count(empty_items, i => i.active)

  derive has_two = contains(nums, target_val(1))
  derive has_nine = contains(nums, 9)
  derive empty_contains = contains([], 1 + 2)
  derive opt_contains_plain = contains(opt_words, "beta")
  derive opt_contains_missing = contains(opt_words, "delta")
  derive opt_contains_none = contains(opt_words, none)

  derive removed_twos = remove(nums, target_val(1))
  derive removed_absent = remove(nums, 99)
  derive removed_empty = remove([], 1)

  action remove
    count = count + 1
"#;
    let plan = compile(&[("main.pr", src)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("collections runtime failed:\n{r:#?}"));
    // Wave C2a bumped PRMP to 44 (`ReadRow::retry` for declarative resource retries).
    let bytes = encode_plan(plan.tables()).expect("encode plan");
    assert_eq!(primer_plan::PLAN_FORMAT_VERSION, 44);
    assert_eq!(u16::from_le_bytes([bytes[4], bytes[5]]), 44);

    // Verify `contains(nums, target_val(1))` evaluates `target_val(1)` ONCE into a local (`SetLocal`)
    // before entering `Instr::Filter`.
    let has_two_id = plan_derive(&plan, "has_two");
    let has_two_body = plan.tables().derives[has_two_id.0 as usize].body;
    let slice = &plan.tables().code[has_two_body.start as usize..(has_two_body.start + has_two_body.len) as usize];
    let set_local_pos = slice.iter().position(|i| matches!(i, Instr::SetLocal(_)));
    let filter_pos = slice.iter().position(|i| matches!(i, Instr::Filter { .. }));
    assert!(
        set_local_pos.is_some() && filter_pos.is_some() && set_local_pos < filter_pos,
        "expected SetLocal before Filter for single-eval `contains` value: {slice:?}"
    );

    let state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(plan_derive(&plan, "found_id")), Some(&Value::text("b")));
    assert_eq!(state.derive(plan_derive(&plan, "found_none")), Some(&Value::text("missing")));
    assert_eq!(state.derive(plan_derive(&plan, "found_flat")), Some(&Value::text("beta")));
    assert_eq!(state.derive(plan_derive(&plan, "found_flat_none")), Some(&Value::text("empty")));
    assert_eq!(state.derive(plan_derive(&plan, "found_empty")), Some(&Value::text("empty")));

    assert_eq!(state.derive(plan_derive(&plan, "has_active")), Some(&Value::Bool(true)));
    assert_eq!(state.derive(plan_derive(&plan, "has_huge")), Some(&Value::Bool(false)));
    assert_eq!(state.derive(plan_derive(&plan, "has_empty")), Some(&Value::Bool(false)));

    assert_eq!(state.derive(plan_derive(&plan, "all_pos")), Some(&Value::Bool(true)));
    assert_eq!(state.derive(plan_derive(&plan, "all_active")), Some(&Value::Bool(false)));
    assert_eq!(state.derive(plan_derive(&plan, "all_empty")), Some(&Value::Bool(true)));

    assert_eq!(state.derive(plan_derive(&plan, "active_count")), Some(&Value::number(2.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "huge_count")), Some(&Value::number(0.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "empty_count")), Some(&Value::number(0.0).unwrap()));

    assert_eq!(state.derive(plan_derive(&plan, "has_two")), Some(&Value::Bool(true)));
    assert_eq!(state.derive(plan_derive(&plan, "has_nine")), Some(&Value::Bool(false)));
    assert_eq!(state.derive(plan_derive(&plan, "empty_contains")), Some(&Value::Bool(false)));
    assert_eq!(state.derive(plan_derive(&plan, "opt_contains_plain")), Some(&Value::Bool(true)));
    assert_eq!(state.derive(plan_derive(&plan, "opt_contains_missing")), Some(&Value::Bool(false)));
    assert_eq!(state.derive(plan_derive(&plan, "opt_contains_none")), Some(&Value::Bool(true)));

    assert_eq!(
        state.derive(plan_derive(&plan, "removed_twos")),
        Some(&Value::List(vec![Value::number(1.0).unwrap(), Value::number(3.0).unwrap()]))
    );
    assert_eq!(
        state.derive(plan_derive(&plan, "removed_absent")),
        Some(&Value::List(vec![
            Value::number(1.0).unwrap(),
            Value::number(2.0).unwrap(),
            Value::number(2.0).unwrap(),
            Value::number(3.0).unwrap(),
            Value::number(2.0).unwrap(),
        ]))
    );
    assert_eq!(state.derive(plan_derive(&plan, "removed_empty")), Some(&Value::List(vec![])));

    // 2. Shadowing precedence: user `fn find`, `shape All`, and `use count from "nuxie/person"`
    //    keep full precedence over the collection builtins.
    let shadowed_person = r#"use count from "nuxie/person"

component App
  resource bought = count(event="purchased")
  derive total = bought + 1
"#;
    let _ = compile_with_server(&[("main.pr", shadowed_person)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("shadowed nuxie/person::count failed:\n{r:#?}"));

    let shadowed_user = r#"fn find(x: number): number = x * 10
shape All
  v: number

component App
  derive f = find(4)
  derive s = All(v=f).v
"#;
    let shadowed_plan = compile(&[("main.pr", shadowed_user)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("shadowed user fn/shape failed:\n{r:#?}"));
    let shadowed_state = State::new(&shadowed_plan).expect("shadowed state");
    assert_eq!(shadowed_state.derive(plan_derive(&shadowed_plan, "f")), Some(&Value::number(40.0).unwrap()));
    assert_eq!(shadowed_state.derive(plan_derive(&shadowed_plan, "s")), Some(&Value::number(40.0).unwrap()));

    // 3. Refusals: `option<T[]>` -> `optional.unguarded`, non-list -> `type.mismatch`,
    //    `contains(str_list, opt_str)` -> `optional.unguarded`, enum typo -> `enum.not_member`,
    //    non-comparable element types (`Entry` / `Router` / `Action`).
    let opt_list = r#"component App
  state xs: option<number[]> = none
  derive d = any(xs, x => x > 0)
"#;
    let r = support::refused(&[("main.pr", opt_list)], "main");
    assert!(r.iter().any(|e| e.id == "optional.unguarded"), "expected optional.unguarded: {r:#?}");

    let non_list = r#"component App
  state n = 42
  derive d = count(n, x => x > 0)
"#;
    let r = support::refused(&[("main.pr", non_list)], "main");
    assert!(r.iter().any(|e| e.id == "type.mismatch"), "expected type.mismatch: {r:#?}");

    let opt_val_in_plain_list = r#"component App
  state xs: string[] = ["a"]
  state v: option<string> = some("a")
  derive d = contains(xs, v)
"#;
    let r = support::refused(&[("main.pr", opt_val_in_plain_list)], "main");
    assert!(r.iter().any(|e| e.id == "optional.unguarded"), "expected optional.unguarded: {r:#?}");

    let enum_typo = r#"type Status = enum<"active", "paused">
component App
  state xs: Status[] = ["active"]
  derive d = contains(xs, "actve")
"#;
    let r = support::refused(&[("main.pr", enum_typo)], "main");
    assert!(r.iter().any(|e| e.id == "enum.not_member"), "expected enum.not_member: {r:#?}");

    let entry_list = r#"routes nav
  home "/"
component App
  derive bad = match top(nav) { case some(e) => contains([e], e), case none => false }
  view
    for e in stack(nav) key=e.id
      text "hi"
"#;
    let r = support::refused(&[("main.pr", entry_list)], "main");
    assert!(r.iter().any(|e| e.id == "entry.compared"), "expected entry.compared: {r:#?}");
}

#[test]
fn wave_a1_open_value_match_all_sites_runtime_and_refusals() {
    // 1. All 5 sites compile and execute accurately:
    //    inline braced expr, block expr, action step (with empty no-op arm), server step, view,
    //    plus negative numbers and `-0.0` matching `0.0`.
    let src = r#"routes nav
  home "/"

shape CodeResult
  value: string

send notify(msg: string)  needs server

send handle_code(code: number): CodeResult  needs server
  match code
    case 0
    case 404, 410
      notify(msg="gone")
    case _
      notify(msg="other")
  CodeResult(value=match code { case -1, -2 => "neg", case 0 => "zero", case _ => "pos" })

component App
  state tier: string = "enterprise"
  state code: number = -0.0
  state log: string = ""

  derive inline_str = match tier { case "free", "trial" => "starter", case "pro", "enterprise" => "paid", case _ => "unknown" }
  derive block_num =
    match code
      case -1, -2 => "negative"
      case 0 => "zero"
      case 200 => "ok"
      case _ => "other"

  action classify(next_code: number, next_tier: string)
    code = next_code
    tier = next_tier
    match next_code
      case 0
      case 404, 500
        log = "err"
      case _
        log = "ok"

  view
    for e in stack(nav) key=e.id
      Screen(tier=tier, code=code)

component Screen
  props
    tier: string
    code: number
  view
    column
      match tier
        case "free", "trial" => text "Starter"
        case "pro", "enterprise" => text "Paid"
        case _ => text "Unknown"
      match code
        case 0 => text "Zero"
        case -1 => text "NegOne"
        case _ => text "Other"
"#;
    let (plan, server_plan, _) = compile_with_server(&[("main.pr", src)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("open-value match all sites failed:\n{r:#?}"));
    assert!(server_plan.is_some(), "expected server plan for server step open-value match");
    let mut state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(plan_derive(&plan, "inline_str")), Some(&Value::text("paid")));
    assert_eq!(state.derive(plan_derive(&plan, "block_num")), Some(&Value::text("zero")));

    // Run `classify(404, "custom")`: updates `log` to "err", `inline_str` to "unknown", `block_num` to "other".
    let classify_id = plan
        .tables()
        .actions
        .iter()
        .enumerate()
        .find_map(|(i, a)| (plan.tables().string(a.name) == Some("classify")).then_some(ActionId(u32::try_from(i).unwrap())))
        .expect("classify action");
    let _ = run_action(&plan, &mut state, classify_id, vec![Value::number(404.0).unwrap(), Value::text("custom")]).expect("run classify 404");
    assert_eq!(state.derive(plan_derive(&plan, "inline_str")), Some(&Value::text("unknown")));
    assert_eq!(state.derive(plan_derive(&plan, "block_num")), Some(&Value::text("other")));
    let log_slot = plan
        .tables()
        .slots
        .iter()
        .enumerate()
        .find_map(|(i, s)| (plan.tables().string(s.name) == Some("log")).then_some(SlotId(u32::try_from(i).unwrap())))
        .expect("log slot");
    assert_eq!(state.slot(log_slot), Some(&Value::text("err")));

    // Run `classify(0, "trial")`: empty no-op `case 0` leaves `log` unchanged at "err"!
    let _ = run_action(&plan, &mut state, classify_id, vec![Value::number(0.0).unwrap(), Value::text("trial")]).expect("run classify 0");
    assert_eq!(state.slot(log_slot), Some(&Value::text("err")));
    assert_eq!(state.derive(plan_derive(&plan, "inline_str")), Some(&Value::text("starter")));
    assert_eq!(state.derive(plan_derive(&plan, "block_num")), Some(&Value::text("zero")));

    // Run `classify(-2, "free")`: hits `case -1, -2` OR arm and `case _` action arm!
    let _ = run_action(&plan, &mut state, classify_id, vec![Value::number(-2.0).unwrap(), Value::text("free")]).expect("run classify -2");
    assert_eq!(state.slot(log_slot), Some(&Value::text("ok")));
    assert_eq!(state.derive(plan_derive(&plan, "block_num")), Some(&Value::text("negative")));

    // 2. Refusals: missing trailing `case _`, duplicate strings/numbers including `-0.0` vs `0.0`
    //    highlighting both arms via `also`, `_` before last arm, `_` inside OR list, `case else`,
    //    wrong/mixed literal types, and closed `enum`/`option` still rejecting `case _`.
    let dup_str = r#"component App
  state s = "a"
  derive d = match s { case "a", "b" => 1, case "b" => 2, case _ => 3 }
"#;
    let r = support::refused(&[("main.pr", dup_str)], "main");
    let dup = r.iter().find(|e| e.id == "match.duplicate_case").expect("expected match.duplicate_case");
    assert!(!dup.also.is_empty(), "expected duplicate case to point to first occurrence via `also`: {dup:#?}");

    let dup_neg_zero = r#"component App
  state n = 0
  derive d = match n { case 0 => 1, case -0.0 => 2, case _ => 3 }
"#;
    let r = support::refused(&[("main.pr", dup_neg_zero)], "main");
    let dup = r.iter().find(|e| e.id == "match.duplicate_case").expect("expected match.duplicate_case for -0.0 vs 0");
    assert!(!dup.also.is_empty(), "expected -0.0 duplicate to highlight first 0 via `also`: {dup:#?}");

    let missing_wild = r#"component App
  state s = "a"
  derive d = match s { case "a" => 1, case "b" => 2 }
"#;
    let r = support::refused(&[("main.pr", missing_wild)], "main");
    assert!(r.iter().any(|e| e.id == "match.not_exhaustive"), "expected match.not_exhaustive: {r:#?}");

    let wild_before_last = r#"component App
  state s = "a"
  derive d = match s { case _ => 1, case "a" => 2 }
"#;
    let r = support::refused(&[("main.pr", wild_before_last)], "main");
    assert!(r.iter().any(|e| e.id == "match.case_form"), "expected match.case_form for non-trailing _: {r:#?}");

    let wild_in_or = r#"component App
  state s = "a"
  derive d = match s { case "a", _ => 1 }
"#;
    let r = support::refused(&[("main.pr", wild_in_or)], "main");
    assert!(r.iter().any(|e| e.id == "match.case_form"), "expected match.case_form for _ in OR list: {r:#?}");

    let else_on_open = r#"component App
  state s = "a"
  derive d = match s { case "a" => 1, case else => 2 }
"#;
    let r = support::refused(&[("main.pr", else_on_open)], "main");
    assert!(r.iter().any(|e| e.id == "match.case_form"), "expected match.case_form for else on open subject: {r:#?}");

    let wrong_lit = r#"component App
  state n = 1
  derive d = match n { case "one" => 1, case _ => 2 }
"#;
    let r = support::refused(&[("main.pr", wrong_lit)], "main");
    assert!(r.iter().any(|e| e.id == "match.case_form"), "expected match.case_form for string arm on number: {r:#?}");

    let opt_on_str = r#"component App
  state s = "a"
  derive d = match s { case some(v) => v, case none => "b" }
"#;
    let r = support::refused(&[("main.pr", opt_on_str)], "main");
    assert!(r.iter().any(|e| e.id == "match.subject"), "expected match.subject for option patterns on string: {r:#?}");

    let enum_wild = r#"type Mood = enum<"calm", "busy">
component App
  state m: Mood = "calm"
  derive d = match m { case "calm" => 1, case _ => 2 }
"#;
    let r = support::refused(&[("main.pr", enum_wild)], "main");
    assert!(r.iter().any(|e| e.id == "match.enum_wildcard"), "closed enum must still refuse case _: {r:#?}");
}

#[test]
fn wave_a1_shape_spread_same_cross_runtime_and_refusals() {
    // 1. Same-shape update, cross-shape projection (with source-only dropped, override winning over
    //    mismatched source field type, destination defaults & option->none), constant folding in
    //    state init, and single-eval of spread base via `SetLocal`.
    let src = r#"shape Profile
  id: string
  name: string
  age: number

shape Overview
  mrr: number
  churn: number
  extra_only: string
  status: number

shape RevenueHealthSummary
  mrr: number
  churn: number
  status: string
  tier: string = "standard"
  note: option<string>

fn make_profile(n: string): Profile = Profile(id="p1", name=n, age=30)

component App
  state folded = Profile(..Profile(id="0", name="Old", age=10), name="Folded")
  state profile = Profile(id="1", name="Alice", age=25)
  state overview = Overview(mrr=1200, churn=2.5, extra_only="ignored", status=99)

  derive updated = Profile(..profile, name="Levi")
  derive updated_name = updated.name
  derive updated_age = updated.age
  derive updated_id = updated.id
  derive folded_name = folded.name
  derive folded_age = folded.age

  derive from_fn = Profile(..make_profile("Base"), age=42)
  derive from_fn_name = from_fn.name
  derive from_fn_age = from_fn.age

  derive summary = RevenueHealthSummary(..overview, status="healthy")
  derive sum_mrr = summary.mrr
  derive sum_churn = summary.churn
  derive sum_status = summary.status
  derive sum_tier = summary.tier
  derive sum_note = summary.note ?? "none"
"#;
    let plan = compile(&[("main.pr", src)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("shape spread runtime failed:\n{r:#?}"));

    // Verify `from_fn` emits `SetLocal` for single-eval of `make_profile("Base")`.
    let from_fn_id = plan_derive(&plan, "from_fn");
    let from_fn_body = plan.tables().derives[from_fn_id.0 as usize].body;
    let slice = &plan.tables().code[from_fn_body.start as usize..(from_fn_body.start + from_fn_body.len) as usize];
    assert!(
        slice.iter().any(|i| matches!(i, Instr::SetLocal(_))),
        "expected SetLocal for single-eval spread base: {slice:?}"
    );

    let state = State::new(&plan).expect("state init");
    assert_eq!(state.derive(plan_derive(&plan, "updated_id")), Some(&Value::text("1")));
    assert_eq!(state.derive(plan_derive(&plan, "updated_name")), Some(&Value::text("Levi")));
    assert_eq!(state.derive(plan_derive(&plan, "updated_age")), Some(&Value::number(25.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "folded_name")), Some(&Value::text("Folded")));
    assert_eq!(state.derive(plan_derive(&plan, "folded_age")), Some(&Value::number(10.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "from_fn_name")), Some(&Value::text("Base")));
    assert_eq!(state.derive(plan_derive(&plan, "from_fn_age")), Some(&Value::number(42.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "sum_mrr")), Some(&Value::number(1200.0).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "sum_churn")), Some(&Value::number(2.5).unwrap()));
    assert_eq!(state.derive(plan_derive(&plan, "sum_status")), Some(&Value::text("healthy")));
    assert_eq!(state.derive(plan_derive(&plan, "sum_tier")), Some(&Value::text("standard")));
    assert_eq!(state.derive(plan_derive(&plan, "sum_note")), Some(&Value::text("none")));

    // 2. Refusals: multiple spreads, non-leading spread, named spread, non-shape base,
    //    `option<Shape>` base, cross-shape type mismatch (naming both shapes/field/types +
    //    override fix), zero-copied cross-shape spread, spread on non-shape calls, and infix `..`.
    let multi_spread = r#"shape P
  a: number
component App
  state p = P(a=1)
  derive d = P(..p, ..p)
"#;
    let r = support::refused(&[("main.pr", multi_spread)], "main");
    assert!(r.iter().any(|e| e.id == "call.arguments"), "multiple spreads: {r:#?}");

    let non_leading = r#"shape P
  a: number
  b: number
component App
  state p = P(a=1, b=2)
  derive d = P(a=3, ..p)
"#;
    let r = support::refused(&[("main.pr", non_leading)], "main");
    assert!(r.iter().any(|e| e.id == "call.arguments"), "non-leading spread: {r:#?}");

    let named_spread = r#"shape P
  a: number
component App
  state p = P(a=1)
  derive d = P(a=..p)
"#;
    let r = support::refused(&[("main.pr", named_spread)], "main");
    assert!(r.iter().any(|e| e.id == "call.arguments"), "named spread: {r:#?}");

    let non_shape_base = r#"shape P
  a: number
component App
  derive d = P(..42, a=1)
"#;
    let r = support::refused(&[("main.pr", non_shape_base)], "main");
    assert!(r.iter().any(|e| e.id == "type.mismatch"), "non-shape base: {r:#?}");

    let opt_shape_base = r#"shape P
  a: number
component App
  state p: option<P> = none
  derive d = P(..p, a=1)
"#;
    let r = support::refused(&[("main.pr", opt_shape_base)], "main");
    assert!(r.iter().any(|e| e.id == "optional.unguarded"), "option<Shape> base: {r:#?}");

    let cross_type_mismatch = r#"shape Src
  mrr: string
  churn: number
shape Dst
  mrr: number
  churn: number
component App
  state s = Src(mrr="100", churn=1)
  derive d = Dst(..s)
"#;
    let r = support::refused(&[("main.pr", cross_type_mismatch)], "main");
    let mm = r.iter().find(|e| e.id == "type.mismatch").expect("cross-shape mismatch");
    assert!(
        mm.message.contains("Src")
            && mm.message.contains("Dst")
            && mm.message.contains("mrr")
            && mm.message.contains("string")
            && mm.message.contains("number")
            && mm.fix.contains("mrr="),
        "expected targeted cross-shape mismatch diagnostic: {mm:#?}"
    );

    let zero_overlap = r#"shape A
  x: number
shape B
  y: string
component App
  state a = A(x=1)
  derive b = B(..a, y="ok")
"#;
    let r = support::refused(&[("main.pr", zero_overlap)], "main");
    assert!(r.iter().any(|e| e.id == "call.arguments"), "zero-overlap cross-shape spread: {r:#?}");

    let spread_on_fn = r#"shape A
  x: number
fn f(x: number): number = x
component App
  state a = A(x=1)
  derive d = f(..a)
"#;
    let r = support::refused(&[("main.pr", spread_on_fn)], "main");
    assert!(r.iter().any(|e| e.id == "call.arguments"), "spread on fn call: {r:#?}");

    let spread_on_builtin = r#"component App
  state xs = [1, 2]
  derive d = contains(..xs, 1)
"#;
    let r = support::refused(&[("main.pr", spread_on_builtin)], "main");
    assert!(r.iter().any(|e| e.id == "call.arguments"), "spread on builtin: {r:#?}");

    let infix_double_dot = r#"component App
  derive d = 1 .. 5
"#;
    let r = support::refused(&[("main.pr", infix_double_dot)], "main");
    assert!(r.iter().any(|e| e.id == "foreign.double_dot"), "infix .. must remain foreign.double_dot: {r:#?}");
}

#[test]
fn wave_a1_export_operation_lowering_short_circuit_and_hoisting() {
    use primer_plan::operations::{OperationExpr, OperationStep};

    // 1. `count` preserves `CountWhere`, `any`/`all`/`contains`/`remove` lower cleanly,
    //    computed `val` in unconditional `contains` hoists into a preceding synthetic `Let`,
    //    computed `val` inside an `if` branch stays branch-local, open-value `match` works in
    //    both step and expr positions with unconditional hoisting, and `..ov` + `map(..x)` work.
    let ok_src = r#"shape Row
  id: string
  status: string
  amount: number

shape Overview
  mrr: number
  churn: number
  extra: string

shape Summary
  mrr: number
  churn: number
  label: string

shape RowOut
  id: string
  status: string
  tag: string

shape Out
  active_count: number
  high_count: number
  has_high: boolean
  all_pos: boolean
  has_target: boolean
  trimmed: number[]
  summary: Summary
  rows: RowOut[]
  tier: string
  branch_ok: boolean

export operation analyze(rows: Row[], nums: number[], ov: Overview, divisor: number, code: number): Out
  let active_count = count(rows, r => r.status == "active")
  let high_count = count(rows, r => r.amount > 10)
  let has_high = any(rows, r => r.amount > 10)
  let all_pos = all(rows, r => r.amount > 0)
  let has_target = contains(nums, 10 / divisor)
  let trimmed = remove(nums, 10 / divisor)
  let summary = Summary(..ov, label="ok")
  let projected = map(rows, r => RowOut(..r, tag="v1"))
  let tier = match code + 1 { case 1, 2 => "low", case _ => "high" }
  if divisor != 0
    let branch_ok = contains(nums, 100 / divisor)
    match tier
      case "low"
        Out(active_count=active_count, high_count=high_count, has_high=has_high, all_pos=all_pos, has_target=has_target, trimmed=trimmed, summary=summary, rows=projected, tier="L", branch_ok=branch_ok)
      case _
        Out(active_count=active_count, high_count=high_count, has_high=has_high, all_pos=all_pos, has_target=has_target, trimmed=trimmed, summary=summary, rows=projected, tier="H", branch_ok=branch_ok)
  else
    Out(active_count=active_count, high_count=high_count, has_high=has_high, all_pos=all_pos, has_target=has_target, trimmed=trimmed, summary=summary, rows=projected, tier="Z", branch_ok=false)

component App
"#;
    let checked = check(&[("main.pr", ok_src)], "main")
        .unwrap_or_else(|r| panic!("export operation Wave A1 failed:\n{r:#?}"));
    let op = checked
        .compiled_operations
        .programs
        .first()
        .expect("analyze operation");

    // Verify `active_count` uses `OperationExpr::CountWhere` optimization.
    let active_let = op
        .steps
        .iter()
        .find_map(|s| match s {
            OperationStep::Let { bind, value } if bind == "active_count" => Some(value),
            _ => None,
        })
        .expect("active_count let");
    assert!(
        matches!(active_let, OperationExpr::CountWhere { field, .. } if field == "status"),
        "expected CountWhere optimization for `count(rows, r => r.status == \"active\")`, got: {active_let:?}"
    );

    // Verify `contains(nums, 10 / divisor)` hoisted `10 / divisor` to a synthetic `Let` BEFORE `has_target`.
    let has_target_idx = op
        .steps
        .iter()
        .position(|s| matches!(s, OperationStep::Let { bind, .. } if bind == "has_target"))
        .expect("has_target step");
    assert!(
        has_target_idx > 0
            && matches!(&op.steps[has_target_idx - 1], OperationStep::Let { bind, value: OperationExpr::Binary { .. } } if bind.starts_with("op_val_")),
        "expected hoisted synthetic Let before `has_target`: {:?}",
        &op.steps[..=has_target_idx]
    );

    // Verify the `if divisor != 0` branch's `contains(nums, 100 / divisor)` hoisted INSIDE `then_steps`,
    // NOT before the `if` step!
    let if_step = op
        .steps
        .iter()
        .find_map(|s| match s {
            OperationStep::If { then_steps, .. } => Some(then_steps),
            _ => None,
        })
        .expect("if step");
    assert!(
        matches!(if_step.first(), Some(OperationStep::Let { bind, value: OperationExpr::Binary { .. } }) if bind.starts_with("op_val_")),
        "expected branch-local hoisted Let inside `if` then_steps, got: {if_step:?}"
    );

    // Verify trivial `val` inside lazy `and`/`? :`/`??` is allowed.
    let trivial_lazy = r#"shape Out
  ok: boolean
export operation check_trivial(flag: boolean, xs: number[], target: number): Out
  let ok = flag and contains(xs, target)
  Out(ok=ok)
component App
"#;
    check(&[("main.pr", trivial_lazy)], "main")
        .unwrap_or_else(|r| panic!("trivial val inside lazy `and` must compile: {r:#?}"));

    // 2. Refusals: computed `val` in `contains`/`remove` or computed `match` subject inside
    //    lazy `and`/`or`/`? :`/`??` or nested `filter` lambda, `find` in `export operation`,
    //    and computed spread base `..make()` in `export operation`.
    for (what, body) in [
        ("computed contains in lazy `and`", "let ok = flag and contains(xs, 10 / d)\n  Out(ok=ok)"),
        ("computed contains in lazy `or`", "let ok = flag or contains(xs, 10 / d)\n  Out(ok=ok)"),
        ("computed contains in lazy ternary", "let ok = flag ? contains(xs, 10 / d) : false\n  Out(ok=ok)"),
        ("computed remove in lazy ternary", "let ys = flag ? remove(xs, 10 / d) : xs\n  Out(ok=length(ys) > 0)"),
        ("computed match subject in lazy `and`", "let ok = flag and (match (d + 1) { case 1 => true, case _ => false })\n  Out(ok=ok)"),
        ("computed contains inside filter lambda", "let ys = filter(xs, x => contains(xs, x + 1))\n  Out(ok=length(ys) > 0)"),
        ("`find` in export operation", "let found = find(xs, x => x > 0)\n  Out(ok=found != none)"),
    ] {
        let src = format!(
            "shape Out\n  ok: boolean\nexport operation bad(flag: boolean, xs: number[], d: number): Out\n  {body}\ncomponent App\n"
        );
        let r = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            r.iter().any(|e| e.id == "operation.body"),
            "{what}: expected operation.body refusal, got: {r:#?}"
        );
    }

    let computed_spread = r#"shape A
  x: number
  y: number
shape Out
  x: number
  y: number
export operation bad_spread(flag: boolean, a: A, b: A): Out
  Out(..(flag ? a : b), y=2)
component App
"#;
    let r = support::refused(&[("main.pr", computed_spread)], "main");
    assert!(
        r.iter().any(|e| e.id == "operation.body" && e.message.contains("let")),
        "computed spread base in export operation must refuse cleanly: {r:#?}"
    );
}

#[test]
fn wave_a1_review_regressions_budgets_headers_spreads_reserved_and_neg_literals() {
    use primer_plan::operations::{OperationExpr, OperationStep};

    // 1. Long string literal subject in open-value match hoists once instead of cloning per OR arm,
    //    and an oversized OR expansion is cleanly refused by the IR byte/node budget.
    let long_subj = "x".repeat(64);
    let hoisted_long_src = format!(
        r#"shape Out
  tag: string
export operation check_long(): Out
  let e = match "{long_subj}" {{ case "a", "b", "c" => "hit", case _ => "miss" }}
  match "{long_subj}"
    case "a", "b", "c"
      Out(tag=e)
    case _
      Out(tag="fallback")
component App
"#
    );
    let checked = check(&[("main.pr", hoisted_long_src.as_str())], "main")
        .unwrap_or_else(|r| panic!("long string subject open-value match failed:\n{r:#?}"));
    let op = checked.compiled_operations.programs.first().expect("check_long op");
    let hoisted_count = op
        .steps
        .iter()
        .filter(|s| {
            matches!(
                s,
                OperationStep::Let { bind, value: OperationExpr::String(v) }
                    if bind.starts_with("op_match_") && v == &long_subj
            )
        })
        .count();
    assert_eq!(
        hoisted_count, 2,
        "expected both expr and step long-string matches to hoist `op_match_*` once: {:?}",
        op.steps
    );

    // Oversized OR-pattern expansion in an operation step exceeds MAX_OPERATION_IR_BYTES cleanly.
    let mut big_arms = String::new();
    for i in 0..40 {
        let lit = format!("{}_{}", "p".repeat(120), i);
        big_arms.push_str(&format!("    case \"{lit}_a\", \"{lit}_b\", \"{lit}_c\", \"{lit}_d\"\n      Out(tag=\"ok\")\n"));
    }
    let huge_open_match = format!(
        "shape Out\n  tag: string\nexport operation huge(code: string): Out\n  match code\n{big_arms}    case _\n      Out(tag=\"other\")\ncomponent App\n"
    );
    let r = support::refused(&[("main.pr", huge_open_match.as_str())], "main");
    assert!(
        r.iter().any(|e| e.id == "operation.body"),
        "oversized open-value match in export operation must hit budget cleanly: {r:#?}"
    );

    // 2. Malformed case headers in exported operation matches (`"a" -> ...`, `_ -> ...`, `case "a": ...`)
    //    must be refused with `match.case_form` on both open values and enums.
    for (what, body) in [
        ("bare arrow on open string", "match s\n    \"a\" -> Out(ok=true)\n    _ -> Out(ok=false)"),
        ("colon header on open string", "match s\n    case \"a\": Out(ok=true)\n    case _ => Out(ok=false)"),
        ("missing case on wildcard", "match s\n    case \"a\" => Out(ok=true)\n    _ => Out(ok=false)"),
    ] {
        let src = format!(
            "shape Out\n  ok: boolean\nexport operation bad_hdr(s: string): Out\n  {body}\ncomponent App\n"
        );
        let r = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            r.iter().any(|e| e.id == "match.case_form"),
            "{what}: expected match.case_form, got: {r:#?}"
        );
    }
    let bad_enum_hdr = r#"type Tier = enum<"free", "pro">
shape Out
  ok: boolean
export operation bad_enum(t: Tier): Out
  match t
    "free" -> Out(ok=false)
    "pro" -> Out(ok=true)
component App
"#;
    let r = support::refused(&[("main.pr", bad_enum_hdr)], "main");
    assert!(
        r.iter().any(|e| e.id == "match.case_form"),
        "malformed enum header in export operation must refuse with match.case_form: {r:#?}"
    );

    // 3. Spread arguments in non-shape call paths (action props and `stack(..nav)`).
    let spread_action_prop = r#"routes nav
  home "/"

component App
  state n = 0
  action set(v: number)
    n = v
  view
    for e in stack(nav) key=e.id
      Screen(go=set(..42))

component Screen
  props
    go: action
  view
    button press=go
      text "Go"
"#;
    let r = support::refused(&[("main.pr", spread_action_prop)], "main");
    assert!(
        r.iter().any(|e| e.id == "call.arguments"),
        "spread in action prop call `set(..42)` must refuse with call.arguments: {r:#?}"
    );

    let spread_stack = r#"routes nav
  home "/"

component App
  view
    for e in stack(..nav) key=e.id
      text "Home"
"#;
    let r = support::refused(&[("main.pr", spread_stack)], "main");
    assert!(
        r.iter().any(|e| e.id == "call.arguments"),
        "spread in `stack(..nav)` must refuse with call.arguments: {r:#?}"
    );

    let main_for_test = r#"source fetch_note(): string  needs server

component App
  resource check = fetch_note()
"#;
    for status_call in ["pending(..check)", "failed(..check)", "current(..check)"] {
        let test_file = format!(
            "test \"check_spread\"\n  expect state {status_call}\n"
        );
        let r = support::refused(&[("main.pr", main_for_test), ("main.test.pr", test_file.as_str())], "main");
        assert!(
            r.iter().any(|e| e.id == "call.arguments"),
            "spread in `expect state {status_call}` must refuse with call.arguments: {r:#?}"
        );
    }

    // 4. Reserved words as collection lambda parameters must be refused with `name.reserved`.
    for (what, expr) in [
        ("count with true param", "count([false], true => true)"),
        ("any with none param", "any([1], none => true)"),
        ("filter with true param", "length(filter([false], true => true))"),
        ("map with false param", "length(map([1], false => 2))"),
    ] {
        let src = format!("component App\n  derive d = {expr}\n");
        let r = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            r.iter().any(|e| e.id == "name.reserved"),
            "{what}: expected name.reserved, got: {r:#?}"
        );
    }

    // 5. Negative numeric literals are trivial in `export operation` lazy expressions,
    //    while computed negations (`-d`, `-(10 / d)`) remain computed and refused in lazy positions.
    let neg_literal_ok = r#"shape Out
  has_neg: boolean
  rem_len: number
  matched: boolean
export operation neg_lit(flag: boolean, xs: number[]): Out
  let has_neg = flag and contains(xs, -1)
  let trimmed = flag ? remove(xs, -1) : xs
  let matched = flag and (match -1 { case -1 => true, case _ => false })
  Out(has_neg=has_neg, rem_len=length(trimmed), matched=matched)
component App
"#;
    check(&[("main.pr", neg_literal_ok)], "main")
        .unwrap_or_else(|r| panic!("negative numeric literal in lazy operation expr must compile:\n{r:#?}"));

    for (what, expr) in [
        ("computed -d in lazy contains", "flag and contains(xs, -d)"),
        ("computed -(10 / d) in lazy remove", "length(flag ? remove(xs, -(10 / d)) : xs) > 0"),
    ] {
        let src = format!(
            "shape Out\n  ok: boolean\nexport operation neg_computed(flag: boolean, xs: number[], d: number): Out\n  let ok = {expr}\n  Out(ok=ok)\ncomponent App\n"
        );
        let r = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            r.iter().any(|e| e.id == "operation.body"),
            "{what}: expected operation.body refusal for computed negation, got: {r:#?}"
        );
    }
}

#[test]
fn wave_b1_append_and_toggle_runtime_non_shadowing_and_refusals() {
    use primer_plan::Builtin;

    // 1. Runtime semantics: `append`, `toggle` (present -> remove, absent -> append),
    //    `option<T>[]` auto-lifting, shapes, tagged enums, plus bytecode verification:
    //    `append` emits `Instr::Call(Builtin::Append)`, `toggle` uses single-eval `SetLocal`.
    let src = r#"enum Tag
  plain
  labeled(name: string)

shape Item
  id: string

component App
  state nums: number[] = [1, 2]
  state words: string[] = ["a"]
  state opts: option<number>[] = []
  state items: Item[] = []
  state tags: Tag[] = [plain]

  action do_append
    nums = append(nums, 3)
    opts = append(opts, 9)
    items = append(items, Item(id="x"))
    tags = append(tags, labeled("hi"))

  action do_toggle(w: string)
    words = toggle(words, w)

  action do_toggle_tag(t: Tag)
    tags = toggle(tags, t)
"#;
    let plan = compile(&[("main.pr", src)], "main", &HEADER)
        .unwrap_or_else(|r| panic!("append/toggle fixture must compile:\n{}", r.text(&[("main.pr", src)])));
    let tables = plan.tables();
    let do_append_id = ActionId(
        tables
            .actions
            .iter()
            .position(|a| tables.string(a.name) == Some("do_append"))
            .unwrap() as u32,
    );
    let do_toggle_id = ActionId(
        tables
            .actions
            .iter()
            .position(|a| tables.string(a.name) == Some("do_toggle"))
            .unwrap() as u32,
    );
    let do_toggle_tag_id = ActionId(
        tables
            .actions
            .iter()
            .position(|a| tables.string(a.name) == Some("do_toggle_tag"))
            .unwrap() as u32,
    );

    // Bytecode check: `do_append` emits `Builtin::Append`; `do_toggle` evaluates `xs` and `val`
    // once into locals before branching (`SetLocal` + `Builtin::Append`).
    let append_code = tables.body(tables.actions[do_append_id.0 as usize].body).unwrap();
    assert!(
        append_code.iter().any(|i| matches!(i, Instr::Call(n) if *n == Builtin::Append.number())),
        "append must lower to Instr::Call(Builtin::Append)"
    );
    let toggle_code = tables.body(tables.actions[do_toggle_id.0 as usize].body).unwrap();
    assert!(
        toggle_code.iter().filter(|i| matches!(i, Instr::SetLocal(_))).count() >= 2,
        "toggle must cache list and value in locals for single evaluation"
    );
    assert!(
        toggle_code.iter().any(|i| matches!(i, Instr::Call(n) if *n == Builtin::Append.number())),
        "toggle absent branch must lower to Builtin::Append"
    );

    let mut state = State::new(&plan).unwrap();
    run_action(&plan, &mut state, do_append_id, vec![]).unwrap();
    assert_eq!(
        state.slot(SlotId(0)),
        Some(&Value::List(vec![
            Value::number(1.0).unwrap(),
            Value::number(2.0).unwrap(),
            Value::number(3.0).unwrap(),
        ]))
    );
    assert_eq!(
        state.slot(SlotId(2)),
        Some(&Value::List(vec![Value::some(Value::number(9.0).unwrap())]))
    );
    assert_eq!(
        state.slot(SlotId(4)),
        Some(&Value::List(vec![
            Value::Record(vec![Value::text("plain")]),
            Value::Record(vec![Value::text("labeled"), Value::text("hi")]),
        ]))
    );

    // Toggle present removes; toggle absent appends.
    run_action(&plan, &mut state, do_toggle_id, vec![Value::text("a")]).unwrap();
    assert_eq!(state.slot(SlotId(1)), Some(&Value::List(vec![])));
    run_action(&plan, &mut state, do_toggle_id, vec![Value::text("b")]).unwrap();
    assert_eq!(state.slot(SlotId(1)), Some(&Value::List(vec![Value::text("b")])));
    run_action(
        &plan,
        &mut state,
        do_toggle_tag_id,
        vec![Value::Record(vec![Value::text("labeled"), Value::text("hi")])],
    )
    .unwrap();
    assert_eq!(
        state.slot(SlotId(4)),
        Some(&Value::List(vec![Value::Record(vec![Value::text("plain")])]))
    );

    // 2. Non-shadowing: author-declared `state append`, `action append`, `state toggle`, `action toggle` win!
    let non_shadowing = r#"component App
  state append = 1
  state toggle = 2
  derive sum = append + toggle

component Other
  state n = 0
  action append
    n = n + 1
  action toggle
    n = n + 2
  view
    column
      button press=append
        text "A"
      button press=toggle
        text "T"
"#;
    check(&[("main.pr", non_shadowing)], "main")
        .unwrap_or_else(|r| panic!("non-shadowing state/action append/toggle must compile:\n{r:#?}"));

    // 3. Refusals: wrong type, wrong arity, toggle on Entry list, and both refused in export operation.
    let bad_op_append = r#"shape Out
  len: number
export operation grow(xs: number[]): Out
  Out(len=length(append(xs, 1)))
component App
"#;
    let r = support::refused(&[("main.pr", bad_op_append)], "main");
    assert!(
        r.iter().any(|e| e.id == "operation.body"),
        "append in export operation must refuse with operation.body: {r:#?}"
    );

    let bad_op_toggle = r#"shape Out
  len: number
export operation flip(xs: number[]): Out
  Out(len=length(toggle(xs, 1)))
component App
"#;
    let r = support::refused(&[("main.pr", bad_op_toggle)], "main");
    assert!(
        r.iter().any(|e| e.id == "operation.body"),
        "toggle in export operation must refuse with operation.body: {r:#?}"
    );

    let bad_append_ty = r#"component App
  state xs: number[] = [1]
  action go
    xs = append(xs, "oops")
"#;
    let r = support::refused(&[("main.pr", bad_append_ty)], "main");
    assert!(
        r.iter().any(|e| e.id == "type.mismatch"),
        "append with wrong element type must refuse with type.mismatch: {r:#?}"
    );

    let bad_append_arity = r#"component App
  state xs: number[] = [1]
  action go
    xs = append(xs)
"#;
    let r = support::refused(&[("main.pr", bad_append_arity)], "main");
    assert!(
        r.iter().any(|e| e.id == "syntax.expected" && e.message.contains("append(xs, val)")),
        "append with wrong arity must refuse with syntax.expected: {r:#?}"
    );

    let bad_toggle_entry = r#"routes nav
  home "/"
component App
  derive bad = toggle(stack(nav), top(nav) ?? first(stack(nav))!)
"#;
    let r = support::refused(&[("main.pr", bad_toggle_entry)], "main");
    assert!(
        !r.is_empty(),
        "toggle on Entry list must be refused: {r:#?}"
    );
}

#[test]
fn wave_b1_tagged_enum_all_refusal_contracts() {
    let base_panel = r#"enum Panel
  closed
  creating(draft: string)
  searching(query: string)
  running(label: string, seconds: number)
"#;

    // 1. Missing payload on bare & qualified payload constructor.
    for (label, rhs) in [("bare", "creating"), ("qualified", "Panel.creating")] {
        let src = format!("{base_panel}\ncomponent App\n  state panel: Panel = {rhs}\n");
        let r = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            r.iter().any(|e| e.id == "call.arguments"),
            "missing payload ({label}) must refuse with call.arguments: {r:#?}"
        );
    }

    // 2. Wrong payload type (`creating(42)`).
    let wrong_ty = format!("{base_panel}\ncomponent App\n  state panel: Panel = creating(42)\n");
    let r = support::refused(&[("main.pr", wrong_ty.as_str())], "main");
    assert!(r.iter().any(|e| e.id == "type.mismatch"), "wrong payload type: {r:#?}");

    // 3. Wrong payload arity (`searching("a", "b")`, `closed(1)`, `Panel.closed(1)`).
    for rhs in ["searching(\"a\", \"b\")", "closed(1)", "Panel.closed(1)"] {
        let src = format!("{base_panel}\ncomponent App\n  state panel: Panel = {rhs}\n");
        let r = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            r.iter().any(|e| e.id == "call.arguments"),
            "wrong arity `{rhs}` must refuse with call.arguments: {r:#?}"
        );
    }

    // 4. Declaration syntax/name refusals: empty parens `closed()`, 0 variants, duplicate variant,
    //    duplicate field, component-local `enum`, reserved variant `none`, reserved field `case`.
    let empty_parens = "enum Bad\n  closed()\ncomponent App\n";
    assert!(support::refused(&[("main.pr", empty_parens)], "main").iter().any(|e| e.id == "syntax.expected"));

    let zero_variants = "enum Empty\ncomponent App\n";
    assert!(support::refused(&[("main.pr", zero_variants)], "main").iter().any(|e| e.id == "syntax.nothing_beneath"));

    let dup_variant = "enum Dup\n  closed\n  closed\ncomponent App\n";
    assert!(support::refused(&[("main.pr", dup_variant)], "main").iter().any(|e| e.id == "name.declared_twice"));

    let dup_field = "enum DupF\n  creating(draft: string, draft: number)\ncomponent App\n";
    assert!(support::refused(&[("main.pr", dup_field)], "main").iter().any(|e| e.id == "name.declared_twice"));

    let local_enum = "component App\n  enum Local\n    a\n";
    assert!(!support::refused(&[("main.pr", local_enum)], "main").is_empty());

    let reserved_variant = "enum ResV\n  none\ncomponent App\n";
    assert!(support::refused(&[("main.pr", reserved_variant)], "main").iter().any(|e| e.id == "name.reserved"));

    let reserved_case_field = "enum ResF\n  open(case: string)\ncomponent App\n";
    assert!(support::refused(&[("main.pr", reserved_case_field)], "main").iter().any(|e| e.id == "name.reserved"));

    // 5. Bare payload case in match (`case creating => ...`) shows both `creating(draft)` and `creating(_)`.
    let bare_match_case = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive s =\n    match panel\n      case closed => \"\"\n      case creating => \"\"\n      case searching(q) => q\n      case running(l, _) => l\n"
    );
    let r = support::refused(&[("main.pr", bare_match_case.as_str())], "main");
    assert!(
        r.iter().any(|e| e.message.contains("creating(draft)") && e.message.contains("creating(_)")),
        "bare payload case must suggest both `creating(draft)` and `creating(_)`: {r:#?}"
    );

    // 6. Mismatched shared-arm binder names, extra bindings after a zero-binder case,
    //    and mismatched binder types (both expression match and export operation match).
    let mismatch_names = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive s = match panel {{ case searching(q), creating(d) => q, case closed => \"\", case running(l, _) => l }}\n"
    );
    let r = support::refused(&[("main.pr", mismatch_names.as_str())], "main");
    assert!(!r.is_empty(), "mismatched shared-arm binder names must be refused");

    let extra_after_unit = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive s = match panel {{ case closed, creating(x) => \"yes\", case searching(y) => y, case running(l, _) => l }}\n"
    );
    let r = support::refused(&[("main.pr", extra_after_unit.as_str())], "main");
    assert!(
        r.iter().any(|e| e.id == "match.case_form" && e.message.contains("bind nothing")),
        "shared arm introducing bindings after a zero-binder case must refuse with match.case_form: {r:#?}"
    );

    let extra_after_unit_op = format!(
        "{base_panel}\nshape Out\n  s: string\nexport operation bad_shared(flag: boolean): Out\n  let p: Panel = flag ? creating(\"A\") : closed\n  match p\n    case closed, creating(x)\n      Out(s=\"yes\")\n    case searching(y)\n      Out(s=y)\n    case running(l, _)\n      Out(s=l)\ncomponent App\n"
    );
    let r = support::refused(&[("main.pr", extra_after_unit_op.as_str())], "main");
    assert!(
        r.iter().any(|e| e.id == "match.case_form" && e.message.contains("bind nothing")),
        "export operation shared arm introducing bindings after zero-binder case must refuse: {r:#?}"
    );

    let unit_empty_parens_pat = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive s = match panel {{ case closed() => \"\", case creating(d) => d, case searching(q) => q, case running(l, _) => l }}\n"
    );
    let r = support::refused(&[("main.pr", unit_empty_parens_pat.as_str())], "main");
    assert!(!r.is_empty(), "empty parens on unit variant pattern `case closed()` must be refused");

    let mismatch_types = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive s = match panel {{ case searching(x), running(_, x) => \"\", case closed => \"\", case creating(_) => \"\" }}\n"
    );
    let r = support::refused(&[("main.pr", mismatch_types.as_str())], "main");
    assert!(
        r.iter().any(|e| e.message.contains("shared `case` binding")),
        "mismatched shared-arm binder types must be refused clearly: {r:#?}"
    );

    // 7. Top-level `case _` and `case else` on closed tagged enum list missing cases.
    let wildcard_closed = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive s = match panel {{ case closed => \"a\", case _ => \"b\" }}\n"
    );
    let r = support::refused(&[("main.pr", wildcard_closed.as_str())], "main");
    assert!(
        r.iter().any(|e| e.message.contains("creating") && e.message.contains("searching") && e.message.contains("running")),
        "top-level `case _` on closed tagged enum must list missing cases: {r:#?}"
    );

    // 8. Dot access `panel.draft` and `panel?.draft` names carrying variant(s) and suggests `if case` / `match`.
    for expr in ["panel.draft", "panel?.draft"] {
        let src = format!("{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive d = {expr}\n");
        let r = support::refused(&[("main.pr", src.as_str())], "main");
        assert!(
            r.iter().any(|e| e.message.contains("creating") && e.message.contains("if case") && e.message.contains("match")),
            "dot access `{expr}` must explain carrying variant and suggest `if case`/`match`: {r:#?}"
        );
    }

    // 9. Duplicate case arm & cross-file missing case when new variant is added to imported enum.
    let dup_case = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive s = match panel {{ case closed => \"a\", case closed => \"b\", case creating(d) => d, case searching(q) => q, case running(l, _) => l }}\n"
    );
    assert!(support::refused(&[("main.pr", dup_case.as_str())], "main").iter().any(|e| e.id == "match.duplicate_case"));

    let imported_panel = "export enum Panel\n  closed\n  creating(draft: string)\n  extra_seventh\n";
    let consumer = "use Panel from \"./panel\"\ncomponent App\n  state panel: Panel = closed\n  derive s = match panel { case closed => \"a\", case creating(d) => d }\n";
    let r = support::refused(&[("panel.pr", imported_panel), ("main.pr", consumer)], "main");
    assert!(
        r.iter().any(|e| e.id == "match.not_exhaustive" && e.message.contains("extra_seventh")),
        "missing newly added imported variant must refuse with match.not_exhaustive: {r:#?}"
    );

    // 10. `action.written_twice` across `match` / `if case` arms.
    let written_twice = format!(
        "{base_panel}\ncomponent App\n  state panel: Panel = closed\n  state count = 0\n  action bad\n    count = 1\n    if case creating(_) = panel\n      count = 2\n"
    );
    let r = support::refused(&[("main.pr", written_twice.as_str())], "main");
    assert!(r.iter().any(|e| e.id == "action.written_twice"), "written twice across if case: {r:#?}");

    // 11. Direct recursion (`type.recursive_enum`), mutual recursion (`shape S -> enum E -> shape S`),
    //     and depth > MAX_VALUE_DEPTH.
    let direct_rec = "enum Node\n  leaf\n  branch(child: Node)\ncomponent App\n";
    let r = support::refused(&[("main.pr", direct_rec)], "main");
    assert!(r.iter().any(|e| e.id == "type.recursive_enum"), "direct recursion: {r:#?}");

    let mutual_rec = "shape Box\n  item: Node\nenum Node\n  leaf\n  wrap(box_val: Box)\ncomponent App\n";
    let r = support::refused(&[("main.pr", mutual_rec)], "main");
    assert!(
        r.iter().any(|e| e.id == "type.recursive_enum" || e.id == "type.recursive_shape"),
        "mutual Shape <-> Enum recursion must be refused: {r:#?}"
    );

    // 12. Retained `keep if case` with payload binder is refused; zero-binder & wildcard forms compile!
    let keep_with_binder = format!(
        "{base_panel}\nroutes nav\n  home \"/\"\ncomponent App\n  state panel: Panel = closed\n  view\n    for e in stack(nav) key=e.id\n      Screen(panel=panel)\ncomponent Screen\n  props\n    panel: Panel\n  view\n    column\n      keep if case creating(draft) = panel\n        text draft\n"
    );
    let r = support::refused(&[("main.pr", keep_with_binder.as_str())], "main");
    assert!(
        !r.is_empty() && r.iter().any(|e| e.message.contains("keep if")),
        "keep if case with payload binder must be refused: {r:#?}"
    );

    // 13. Host-boundary refusal (`Handing::Sent` in send/source/resource/event and export operation
    //     params/returns, both direct and nested inside shape/list/option/alias) + non-storable payloads.
    let host_send = format!("{base_panel}\nsend server report(p: Panel)  needs server\ncomponent App\n");
    assert!(!support::refused(&[("main.pr", host_send.as_str())], "main").is_empty());

    let host_nested_shape = format!(
        "{base_panel}\nshape Wrap\n  inner: option<Panel[]>\nsend server report(w: Wrap)  needs server\ncomponent App\n"
    );
    assert!(!support::refused(&[("main.pr", host_nested_shape.as_str())], "main").is_empty());

    let host_resource = format!("{base_panel}\nresource cur: Panel  needs server\ncomponent App\n");
    assert!(!support::refused(&[("main.pr", host_resource.as_str())], "main").is_empty());

    let host_event = format!("{base_panel}\nevent client changed(p: Panel)\ncomponent App\n");
    assert!(!support::refused(&[("main.pr", host_event.as_str())], "main").is_empty());

    let host_op_param = format!(
        "{base_panel}\nshape Out\n  ok: boolean\nexport operation bad_in(p: Panel): Out\n  Out(ok=p is closed)\ncomponent App\n"
    );
    assert!(!support::refused(&[("main.pr", host_op_param.as_str())], "main").is_empty());

    let host_op_ret = format!(
        "{base_panel}\nexport operation bad_out(): Panel\n  closed\ncomponent App\n"
    );
    assert!(!support::refused(&[("main.pr", host_op_ret.as_str())], "main").is_empty());

    let non_storable_payload = "enum BadPay\n  cb(go: action)\ncomponent App\n";
    assert!(!support::refused(&[("main.pr", non_storable_payload)], "main").is_empty());

    // 14. Ordering operators refused; `panel is creating(d)` refused; nominal invariance across identical enums.
    let ordering = format!("{base_panel}\ncomponent App\n  state a: Panel = closed\n  state b: Panel = closed\n  derive c = a < b\n");
    assert!(!support::refused(&[("main.pr", ordering.as_str())], "main").is_empty());

    let is_with_args = format!("{base_panel}\ncomponent App\n  state panel: Panel = closed\n  derive c = panel is creating(d)\n");
    assert!(!support::refused(&[("main.pr", is_with_args.as_str())], "main").is_empty());

    let nominal = r#"enum Left
  closed
  creating(draft: string)
enum Right
  closed
  creating(draft: string)
component App
  state l: Left = Left.closed
  state r: Right = l
"#;
    let r = support::refused(&[("main.pr", nominal)], "main");
    assert!(r.iter().any(|e| e.id == "type.mismatch"), "nominally distinct enums must not assign: {r:#?}");
}

#[test]
fn wave_b1_tagged_enum_all_five_match_sites_is_if_case_and_diff() {
    use primer_compile::diff::diff_programs;

    let panel_pr = r#"export enum Panel
  closed
  creating(draft: string)
  searching(query: string)
  running(label: string, seconds: number)
"#;
    let main_pr = r#"use Panel as Sheet from "./panel"

type PanelAlias = Sheet

send log_note(msg: string)  needs server

routes nav
  home "/"

event client opened()

shape OpOut
  label: string

// Site 5: `export operation` internal `let` + exhaustive match over tagged enum
export operation summarize_flag(flag: boolean): OpOut
  let p: PanelAlias = flag ? Sheet.creating("OpDraft") : closed
  let label =
    match p
      case closed => "idle"
      case creating(d) => d
      case searching(q) => q
      case running(l, _) => l
  OpOut(label=label)

fn describe(p: PanelAlias): string =
  match p
    case closed => "closed"
    case creating(d), searching(d) => d
    case running(l, _) => l

component App
  state panel: PanelAlias = Sheet.creating("Notes")  persist
  state closed = "shadowed_state"
  state is = true
  state last = ""

  // Site 1 (block expr) & Site 2 (inline braced expr) + `is` + `==`/`!=` + non-shadowing `closed`
  derive is_open = not (panel is closed)
  derive is_qual = panel is Sheet.creating
  derive eq_test = panel == Sheet.creating("Notes") and panel != Sheet.closed
  derive shadowed_val = closed
  derive inline_desc = match panel { case searching(q), creating(q) => q, case closed => "", case running(l, _) => l }
  derive block_desc =
    match panel
      case closed => "none"
      case creating(d) => d
      case searching(q) => q
      case running(l, _) => l
  derive fn_desc = describe(panel)

  on opened
    start

  action start
    nav = push(nav, path("home"))

  // Site 3: action step match + `if case` + `else if case` + server `send`
  action step_panel
    if case creating(draft) = panel
      log_note(draft)
      panel = searching(draft)
    else if case searching(q) = panel
      panel = running(q, 5)
    else
      panel = Sheet.closed
    match panel
      case closed
        last = "closed"
      case creating(d), searching(d)
        last = d
      case running(l, _)
        last = l

  view
    for e in stack(nav) key=e.id
      Screen(panel=panel, on_step=step_panel)

component Screen
  props
    panel: PanelAlias
    on_step: action
  view
    column
      // Site 4: view match + `if case` + zero-binder / wildcard `keep if case`
      if case creating(draft) = panel
        text draft id="v_draft"
      else if case searching(q) = panel
        text q id="v_search"
      else
        text "other" id="v_other"
      keep if case closed = panel
        text "kept_closed" id="k_closed"
      keep if case creating(_) = panel
        text "kept_creating" id="k_creating"
      match panel
        case closed => text "Closed" id="m_closed"
        case creating(d), searching(d) => text d id="m_text"
        case running(l, _) => text l id="m_run"
      button id="step" press=on_step
        text "Step"
"#;

    let test_pr = r#"test "story state and saved tagged enum assertions"
  event opened
  expect state panel is creating
  expect state panel is Sheet.creating
  expect state panel == creating("Notes")
  expect state panel == Sheet.creating("Notes")
  expect saved panel is creating
  expect saved panel == Sheet.creating("Notes")
"#;
    let files_before = [("panel.pr", panel_pr), ("main.pr", main_pr), ("main.test.pr", test_pr)];
    let checked_before = check(&files_before, "main")
        .unwrap_or_else(|r| panic!("all 5 tagged enum match sites must compile:\n{r:#?}"));
    // Also verify full plan emission, test emission, & loading succeed!
    compile_with_server(&files_before, "main", &HEADER)
        .unwrap_or_else(|r| panic!("all 5 tagged enum match sites must emit valid PRMP v43:\n{}", r.text(&files_before)));
    primer_compile::emit_with_tests(&checked_before, &HEADER)
        .unwrap_or_else(|r| panic!("story state/saved tagged enum assertions must emit tests:\n{r:#?}"));

    // Semantic diff: renaming a match binder ONLY (`draft` -> `renamed_draft`, `q` -> `renamed_q`)
    // MUST produce an empty SemanticDiff!
    let main_renamed_binders = main_pr
        .replace("if case creating(draft) = panel\n      log_note(draft)\n      panel = searching(draft)", "if case creating(renamed_draft) = panel\n      log_note(renamed_draft)\n      panel = searching(renamed_draft)");
    assert_ne!(main_renamed_binders, main_pr);
    let checked_binders = check(&[("panel.pr", panel_pr), ("main.pr", main_renamed_binders.as_str())], "main")
        .expect("binder-renamed program must compile");
    let diff_binders = diff_programs(&checked_before, &checked_binders);
    assert!(
        diff_binders.is_empty(),
        "renaming an if-case payload binder must produce empty SemanticDiff, got:\n{diff_binders:#?}"
    );

    // Semantic diff: adding a new reachable server send inside a `case searching` arm MUST show up!
    let main_new_send = main_pr.replace(
        "else if case searching(q) = panel\n      panel = running(q, 5)",
        "else if case searching(q) = panel\n      log_note(q)\n      panel = running(q, 5)",
    );
    let checked_new_send = check(&[("panel.pr", panel_pr), ("main.pr", main_new_send.as_str())], "main")
        .expect("new-send program must compile");
    let diff_send = diff_programs(&checked_before, &checked_new_send);
    assert!(
        !diff_send.is_empty(),
        "adding a reachable send in `else if case searching(q)` must produce non-empty SemanticDiff"
    );

    // Semantic diff: changing a persisted enum's schema MUST show up in `schema.changed_persist`!
    let panel_v2 = panel_pr.replace("searching(query: string)", "searching(query: string, limit: number)");
    let main_v2 = main_pr
        .replace("panel = searching(draft)", "panel = searching(draft, 10)")
        .replace("case searching(q) => q", "case searching(q, _) => q")
        .replace("case creating(d), searching(d) => d", "case creating(d), searching(d, _) => d")
        .replace("case searching(q), creating(q) => q", "case searching(q, _), creating(q) => q")
        .replace("else if case searching(q) = panel", "else if case searching(q, _) = panel")
        .replace("case creating(d), searching(d)\n", "case creating(d), searching(d, _)\n")
        .replace("case creating(d), searching(d) => text d", "case creating(d), searching(d, _) => text d");
    let checked_v2 = check(&[("panel.pr", panel_v2.as_str()), ("main.pr", main_v2.as_str())], "main")
        .expect("persisted enum v2 must compile");
    let diff_schema = diff_programs(&checked_before, &checked_v2);
    assert!(
        !diff_schema.schema.changed_persist.is_empty(),
        "changing a persisted tagged enum variant must appear in schema.changed_persist: {diff_schema:#?}"
    );

    // Semantic diff: changing WHICH payload field is consumed in BOTH an action `match`
    // and a derive/expression `match` MUST produce a non-empty SemanticDiff, while
    // renaming binders or dropping an unused sibling binder stays empty!
    let pair_base = r#"enum Pair
  both(first: string, second: string)
  empty

send report(msg: string)  needs server

event client go()

component App
  state pair: Pair = both("a", "b")
  derive picked = match pair { case both(a, b) => a, case empty => "" }
  on go
    run
  action run
    report(picked)
    match pair
      case both(a, _)
        report(a)
      case empty
"#;
    let pair_renamed_unused = pair_base
        .replace("case both(a, b) => a", "case both(x, _) => x")
        .replace("case both(a, _)\n        report(a)", "case both(y, _)\n        report(y)");
    let pair_action_swap = pair_base.replace("case both(a, _)\n        report(a)", "case both(_, a)\n        report(a)");
    let pair_expr_swap = pair_base.replace("case both(a, b) => a", "case both(_, a) => a");

    let c_pair_base = check(&[("main.pr", pair_base)], "main").unwrap();
    let c_pair_ren = check(&[("main.pr", pair_renamed_unused.as_str())], "main").unwrap();
    let c_pair_act = check(&[("main.pr", pair_action_swap.as_str())], "main").unwrap();
    let c_pair_expr = check(&[("main.pr", pair_expr_swap.as_str())], "main").unwrap();

    assert!(
        diff_programs(&c_pair_base, &c_pair_ren).is_empty(),
        "renaming binders and ignoring unused sibling field must produce empty SemanticDiff"
    );
    assert!(
        !diff_programs(&c_pair_base, &c_pair_act).is_empty(),
        "changing which payload field an action match consumes (`both(a, _)` -> `both(_, a)`) must produce non-empty SemanticDiff"
    );
    assert!(
        !diff_programs(&c_pair_base, &c_pair_expr).is_empty(),
        "changing which payload field an expression match consumes (`both(a, b) => a` -> `both(_, a) => a`) must produce non-empty SemanticDiff"
    );

    // Nested 3-deep `Pair` matches: dropping an unused outer binder (`both(a, b)` -> `both(a, _)`)
    // MUST stay empty, and simultaneously switching the innermost result from the middle match's
    // first field (`c`) to the inner match's first field (`e`) MUST produce a non-empty SemanticDiff!
    let nested_base = r#"enum Pair
  both(first: string, second: string)
  empty

send report(msg: string)  needs server

event client go()

component App
  state p1: Pair = both("1a", "1b")
  state p2: Pair = both("2a", "2b")
  state p3: Pair = both("3a", "3b")
  derive res =
    match p1
      case both(a, b) => match p2 { case both(c, d) => match p3 { case both(e, f) => c, case empty => "" }, case empty => "" }
      case empty => ""
  on go
    run
  action run
    report(res)
"#;
    let nested_drop_unused = nested_base.replace("case both(a, b) =>", "case both(a, _) =>");
    let nested_drop_and_retarget = nested_drop_unused.replace("case both(e, f) => c", "case both(e, f) => e");

    let c_nest_base = check(&[("main.pr", nested_base)], "main").unwrap();
    let c_nest_drop = check(&[("main.pr", nested_drop_unused.as_str())], "main").unwrap();
    let c_nest_swap = check(&[("main.pr", nested_drop_and_retarget.as_str())], "main").unwrap();

    assert!(
        diff_programs(&c_nest_base, &c_nest_drop).is_empty(),
        "dropping an unused outer binder in nested matches must NOT produce a spurious SemanticDiff"
    );
    assert!(
        !diff_programs(&c_nest_base, &c_nest_swap).is_empty(),
        "dropping an unused outer binder while retargeting innermost return from middle match to inner match MUST produce a non-empty SemanticDiff"
    );
}
