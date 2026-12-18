//! How deep a value nests: the checker counts a type's deepest value as
//! the machine counts a value (`primer_plan::Value::measure`), and holds every
//! type to the machine's bound, `MAX_VALUE_DEPTH` (`limit.type_nesting`).
//!
//! The agreement test builds the deepest value of each kind of type here,
//! by the machine's own layout of it, and measures it; the bound tests
//! compile programs whose state is at the bound, run them in the machine,
//! and read the value back, and refuse each one level past it.
//!
//! The places the machine holds a value one level deeper than its type,
//! which the emitter counts, are run at the bound through the harness and
//! refused past it in `nux-machine-harness/tests/value_depth.rs`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use primer_compile::checked::{Checked, Ty};
use primer_compile::refusals::{LIMIT_TYPE_NESTING, Refusal};
use primer_compile::{Header, check, emit};
use nux_machine::{State, run_action};
use primer_plan::limits::MAX_VALUE_DEPTH;
use primer_plan::{ActionId, Plan, SlotId, Value};

const HEADER: Header<'static> = Header { app: "app", experience: "depth", version: 1 };

/// The bound, as a count of levels.
const MAX: usize = MAX_VALUE_DEPTH as usize;

/// A program that checks clean, and its plan, written and loaded.
fn compiled(source: &str) -> (Checked, Plan) {
    let checked = check(&[("main.pr", source)], "main").unwrap_or_else(|refused| panic!("checks clean\n{source}\n{refused:#?}"));
    let plan = emit(&checked, &HEADER).unwrap_or_else(|refused| panic!("its plan is written and loads\n{source}\n{refused:#?}"));
    (checked, plan)
}

/// What the checker refuses `source` with: one or more refusals, each
/// `limit.type_nesting`, and no fault.
fn too_deep(source: &str) -> Vec<Refusal> {
    let refused = check(&[("main.pr", source)], "main").err().unwrap_or_else(|| panic!("refused\n{source}"));
    assert!(refused.faults.is_empty(), "{source}\n{refused:#?}");
    assert!(!refused.refusals.is_empty(), "{source}");
    assert!(refused.refusals.iter().all(|refusal| refusal.id == "limit.type_nesting"), "only limit.type_nesting\n{source}\n{:#?}", refused.refusals);
    refused.refusals
}

fn action(plan: &Plan, name: &str) -> ActionId {
    let tables = plan.tables();
    let at = tables.actions.iter().position(|row| tables.string(row.name) == Some(name)).unwrap_or_else(|| panic!("an action `{name}`"));
    ActionId(u32::try_from(at).unwrap())
}

fn slot(plan: &Plan, name: &str) -> SlotId {
    let tables = plan.tables();
    let at = tables.slots.iter().position(|row| tables.string(row.name) == Some(name)).unwrap_or_else(|| panic!("a slot `{name}`"));
    SlotId(u32::try_from(at).unwrap())
}

fn depth_of(value: &Value) -> u32 {
    value.measure().expect("inside the limits").depth
}

/// The type of the root's state `name`.
fn state_type<'c>(checked: &'c Checked, name: &str) -> &'c Ty {
    let root = &checked.components[checked.root.0];
    &root.states.iter().find(|state| state.name.text == name).unwrap_or_else(|| panic!("a state `{name}`")).ty
}

// ---- The deepest values, as the machine lays each out ------------------

fn number() -> Value {
    Value::number(1.0).unwrap()
}

fn some(value: Value) -> Value {
    Value::some(value)
}

fn list(value: Value) -> Value {
    Value::List(vec![value])
}

fn record(values: Vec<Value>) -> Value {
    Value::Record(values)
}

/// An entry of the stack, as `nux_machine::router` makes one:
/// `{id, route, params, query}`, its parameter values a list of texts.
fn entry() -> Value {
    record(vec![number(), Value::number(0.0).unwrap(), list(Value::text("x")), Value::text("q")])
}

/// The router: `{entries, next}`.
fn router() -> Value {
    record(vec![list(entry()), number()])
}

/// A place, as `path` makes one: `{route, params, query}`.
fn place() -> Value {
    record(vec![number(), list(Value::text("x")), Value::text("")])
}

/// `Leaf`, `Pair`, `Outer` and `Row` of [`KINDS`], at their deepest.
fn leaf() -> Value {
    record(vec![number()])
}

fn outer() -> Value {
    record(vec![record(vec![number(), list(number())]), some(number())])
}

fn row() -> Value {
    record(vec![some(entry()), number()])
}

/// A program with a field of each type the agreement test asks of, in
/// the shape `Every`, and the states `kept` and `rows`, which `make` sets
/// to an entry of the stack the machine made and a list of a row of it.
const KINDS: &str = r#"routes nav
  a "/a/:id"

event client started()

shape Leaf
  n: number

shape Pair
  a: number
  b: number[]

shape Outer
  p: Pair
  m: option<number>

shape Row
  e: option<Entry>
  n: number

shape Every
  f0: number
  f1: boolean
  f2: string
  f3: duration
  f4: moment
  f5: enum<"x", "y">
  f6: option<number>
  f7: number[]
  f8: map(enum<"x", "y">, number)
  f9: Leaf
  f10: Outer
  f11: option<number>[]
  f12: Leaf[]
  f13: option<Leaf>
  f14: map(enum<"x", "y">, number[])
  f15: option<map(enum<"x", "y">, option<Leaf>)>
  f16: option<Outer[]>
  f17: option<Entry>
  f18: option<Entry>[]
  f19: Row
  f20: Row[]
  f21: option<Row>
  f22: option<number[][]>[]

component App
  state kept: option<Entry> = none
  state rows: Row[] = []
  on started
    begin
  action begin
    nav = push(nav, path("a", "x"))
  action make
    kept = top(nav)
    rows = [Row(e=top(nav), n=1)]
  view
    for e in stack(nav) key=e.id
      Home

component Home
"#;

/// The checker's count of a type is the depth of its deepest value, as
/// the machine measures it: each leaf kind, an option, a list, a map (a record
/// of a value for each key), a shape (a record of its fields), a shape in
/// a shape, an entry, `option<Entry>`, a router, a place, an entry's `params`,
/// an action (called with a record of what it takes), and lists, maps
/// and shapes of each. The entry and the router are also measured as the
/// machine made them, after a push.
#[test]
fn the_checker_counts_a_type_as_the_machine_counts_its_deepest_value() {
    let (checked, plan) = compiled(KINDS);
    let every = checked.shapes.iter().find(|shape| shape.name.text == "Every").expect("the shape `Every`");
    let deepest: [Value; 23] = [
        number(),
        Value::Bool(true),
        Value::text("abc"),
        Value::Duration(1000),
        Value::Moment(1000),
        Value::text("y"),
        some(number()),
        list(number()),
        record(vec![number(), number()]),
        leaf(),
        outer(),
        list(some(number())),
        list(leaf()),
        some(leaf()),
        record(vec![list(number()), list(number())]),
        some(record(vec![some(leaf()), some(leaf())])),
        some(list(outer())),
        some(entry()),
        list(some(entry())),
        row(),
        list(row()),
        some(row()),
        list(some(list(list(number())))),
    ];
    assert_eq!(every.fields.len(), deepest.len());
    let mut counted = Vec::new();
    for (field, value) in every.fields.iter().zip(&deepest) {
        assert_eq!(checked.depth(&field.ty), depth_of(value), "`{}`: {:?} and {value:?}", field.name.text, field.ty);
        counted.push(checked.depth(&field.ty));
    }
    assert_eq!(counted, [1, 1, 1, 1, 1, 1, 2, 2, 2, 2, 4, 3, 3, 3, 3, 5, 6, 4, 5, 5, 6, 6, 5]);
    // The router's own kinds, and an action, which is called with a record
    // of the values it takes (`Record` then `CallProp`).
    let direct: [(Ty, Value); 6] = [
        (Ty::Entry, entry()),
        (Ty::Params, entry()),
        (Ty::Router, router()),
        (Ty::Place, place()),
        (Ty::Action(Vec::new()), record(Vec::new())),
        (Ty::Action(vec![Ty::List(Box::new(Ty::Number))]), record(vec![list(number())])),
    ];
    for (ty, value) in &direct {
        assert_eq!(checked.depth(ty), depth_of(value), "{ty:?} and {value:?}");
    }
    // An entry is three levels and the router five: the numbers the
    // refusal's message gives.
    assert_eq!((checked.depth(&Ty::Entry), checked.depth(&Ty::Router)), (3, 5));
    // As the machine made them: the router after one push, the entry on
    // its top, and a list of a row that holds it.
    let mut state = State::new(&plan).expect("starts");
    run_action(&plan, &mut state, action(&plan, "begin"), Vec::new()).expect("pushes");
    run_action(&plan, &mut state, action(&plan, "make"), Vec::new()).expect("keeps the top entry");
    for (name, ty) in [("nav", Ty::Router), ("kept", state_type(&checked, "kept").clone()), ("rows", state_type(&checked, "rows").clone())] {
        let made = state.slot(slot(&plan, name)).expect("a value");
        assert_eq!(checked.depth(&ty), depth_of(made), "`{name}`: {made:?}");
    }
    let made = state.slot(slot(&plan, "nav")).expect("the router");
    assert_eq!(made, &record(vec![list(record(vec![number(), Value::number(0.0).unwrap(), list(Value::text("x")), Value::text("")])), Value::number(2.0).unwrap()]));
}

// ---- At the bound and one past it --------------------------------------

/// One kind of nesting, at the bound and one level past it.
struct AtBound {
    name: &'static str,
    /// Whether it holds an entry of the stack, which a push makes first.
    entry: bool,
    at: Form,
    past: Form,
}

/// The declarations a program needs, its state's type and start, and how
/// `make` makes its deepest value, or, for a value no program writes
/// out (a map), the value `hand` is handed.
struct Form {
    shapes: String,
    ty: String,
    start: String,
    full: Made,
}

fn form(shapes: String, ty: String, start: &str, full: Made) -> Form {
    Form { shapes, ty, start: start.to_string(), full }
}

fn written(full: String) -> Made {
    Made::Written(full)
}

enum Made {
    /// Written out in `make`.
    Written(String),
    /// Handed to `hand(v: T)` as this value, whose type is `T`, and kept
    /// in an option of it.
    Handed(String, Value),
}

/// `count` shapes, each holding the one before: `S1` holds `first`.
fn chain(count: usize, first: &str) -> String {
    let mut out = format!("shape S1\n  {first}\n\n");
    for at in 2..=count {
        out.push_str(&format!("shape S{at}\n  s: S{}\n\n", at - 1));
    }
    out
}

/// `S{count}` made, each holding the one before, `S1` made with `leaf`.
fn chained(count: usize, leaf: &str) -> String {
    (2..=count).fold(format!("S1({leaf})"), |inner, at| format!("S{at}(s={inner})"))
}

fn lists(count: usize, inner: &str) -> String {
    format!("{}{inner}{}", "[".repeat(count), "]".repeat(count))
}

fn maps(count: usize, inner: &str) -> String {
    format!("{}{inner}{}", "map(enum<\"x\">, ".repeat(count), ")".repeat(count))
}

/// `count` lists, each in an option, around `ty`: the type, and the value
/// that holds `inner` in each, `some([…])` for each.
fn optional_lists(count: usize, ty: &str, inner: &str) -> (String, String) {
    (0..count).fold((ty.to_string(), inner.to_string()), |(ty, value), _| (format!("option<{ty}[]>"), format!("some([{value}])")))
}

fn kinds() -> Vec<AtBound> {
    // An `option<Entry>` is four levels, the first shape holding one five.
    let entry_lists = MAX - 4;
    // Each `option<…[]>` is two levels.
    let optionals = (MAX - 2) / 2;
    let entry_optionals = (MAX - 4) / 2;
    // A map keyed by an enum of one value holds one value, so its deepest
    // value stays small.
    let map_value = |count: usize| (0..count).fold(number(), |inner, _| record(vec![inner]));
    let none = String::new;
    let (optional_at, optional_at_value) = optional_lists(optionals, "number[]", "[1]");
    let (optional_past, optional_past_value) = optional_lists(optionals, "option<number>[]", "[some(1)]");
    let (entry_at, entry_at_value) = optional_lists(entry_optionals, "option<Entry>", "top(nav)");
    let (entry_past, entry_past_value) = optional_lists(entry_optionals, "option<Entry>[]", "[top(nav)]");
    vec![
        AtBound {
            name: "lists",
            entry: false,
            at: form(none(), format!("number{}", "[]".repeat(MAX - 1)), "[]", written(lists(MAX - 1, "1"))),
            past: form(none(), format!("number{}", "[]".repeat(MAX)), "[]", written(lists(MAX, "1"))),
        },
        AtBound {
            name: "lists with an entry",
            entry: true,
            at: form(none(), format!("option<Entry>{}", "[]".repeat(entry_lists)), "[]", written(lists(entry_lists, "top(nav)"))),
            past: form(none(), format!("option<Entry>{}", "[]".repeat(entry_lists + 1)), "[]", written(lists(entry_lists + 1, "top(nav)"))),
        },
        AtBound {
            name: "options",
            entry: false,
            at: form(none(), optional_at, "none", written(optional_at_value)),
            past: form(none(), optional_past, "none", written(optional_past_value)),
        },
        AtBound {
            name: "options with an entry",
            entry: true,
            at: form(none(), entry_at, "none", written(entry_at_value)),
            past: form(none(), entry_past, "none", written(entry_past_value)),
        },
        AtBound {
            name: "a chain of shapes",
            entry: false,
            at: form(chain(MAX - 1, "n: number"), format!("S{}", MAX - 1), &chained(MAX - 1, "n=0"), written(chained(MAX - 1, "n=1"))),
            past: form(chain(MAX, "n: number"), format!("S{MAX}"), &chained(MAX, "n=0"), written(chained(MAX, "n=1"))),
        },
        AtBound {
            name: "a chain of shapes with an entry",
            entry: true,
            at: form(chain(MAX - 4, "e: option<Entry>"), format!("S{}", MAX - 4), &chained(MAX - 4, "e=none"), written(chained(MAX - 4, "e=top(nav)"))),
            past: form(chain(MAX - 3, "e: option<Entry>"), format!("S{}", MAX - 3), &chained(MAX - 3, "e=none"), written(chained(MAX - 3, "e=top(nav)"))),
        },
        AtBound {
            name: "a chain of maps",
            entry: false,
            at: form(none(), format!("option<{}>", maps(MAX - 2, "number")), "none", Made::Handed(maps(MAX - 2, "number"), map_value(MAX - 2))),
            past: form(none(), format!("option<{}>", maps(MAX - 1, "number")), "none", Made::Handed(maps(MAX - 1, "number"), map_value(MAX - 1))),
        },
    ]
}

/// The program of one kind: its state `grid` of the form's type, `again`
/// of the same, `make` (or `hand`) that makes the deepest value in
/// `grid`, and `keep`, which copies it into `again`.
fn program(entry: bool, form: &Form) -> String {
    let Form { shapes, ty, start, full } = form;
    let made = match full {
        Made::Written(full) => format!("  action make\n    grid = {full}\n"),
        Made::Handed(taken, _) => format!("  action hand(v: {taken})\n    grid = some(v)\n"),
    };
    let (routes, begin, view) = if entry {
        (
            "routes nav\n  a \"/a/:id\"\n\n",
            "  on started\n    begin\n  action begin\n    nav = push(nav, path(\"a\", \"x\"))\n",
            "  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n",
        )
    } else {
        ("", "  on started\n    keep\n", "")
    };
    format!(
        "{routes}event client started()\n\n{shapes}component App\n  state grid: {ty} = {start}\n  state again: {ty} = {start}\n{begin}{made}  action keep\n    again = grid\n{view}"
    )
}

/// Each kind at the bound checks clean, its plan loads, and it makes its
/// deepest value, exactly the bound deep, and reads it back, with no trip;
/// one level past it the checker refuses it with `limit.type_nesting`.
#[test]
fn every_kind_of_nesting_at_the_bound_runs_and_one_past_it_is_refused() {
    for kind in kinds() {
        let source = program(kind.entry, &kind.at);
        let (checked, plan) = compiled(&source);
        assert_eq!(checked.depth(state_type(&checked, "grid")), MAX_VALUE_DEPTH, "{}: at the bound\n{source}", kind.name);
        let mut state = State::new(&plan).unwrap_or_else(|fault| panic!("{}: starts: {fault:?}", kind.name));
        if kind.entry {
            run_action(&plan, &mut state, action(&plan, "begin"), Vec::new()).unwrap_or_else(|fault| panic!("{}: pushes: {fault:?}", kind.name));
        }
        let made = match &kind.at.full {
            Made::Written(_) => run_action(&plan, &mut state, action(&plan, "make"), Vec::new()),
            Made::Handed(_, value) => run_action(&plan, &mut state, action(&plan, "hand"), vec![value.clone()]),
        };
        made.unwrap_or_else(|fault| panic!("{}: makes its deepest value: {fault:?}\n{source}", kind.name));
        run_action(&plan, &mut state, action(&plan, "keep"), Vec::new()).unwrap_or_else(|fault| panic!("{}: reads it back: {fault:?}", kind.name));
        let grid = state.slot(slot(&plan, "grid")).expect("grid").clone();
        assert_eq!(depth_of(&grid), MAX_VALUE_DEPTH, "{}: its deepest value is the bound deep: {grid:?}", kind.name);
        assert_eq!(state.slot(slot(&plan, "again")), Some(&grid), "{}: read back", kind.name);
        let source = program(kind.entry, &kind.past);
        let refusals = too_deep(&source);
        let entry = refusals.iter().any(|refusal| refusal.message.ends_with("; an `Entry` is 3 of them"));
        assert_eq!(entry, kind.entry, "{}: the message says what an entry is when one is inside\n{refusals:#?}", kind.name);
    }
}

/// A map holds no entry, so a chain of maps with one inside is refused for
/// the entry, not for its depth.
#[test]
fn a_map_that_holds_an_entry_is_refused_for_the_entry() {
    let source = "routes nav\n  a \"/a/:id\"\n\nevent client started()\n\ncomponent App\n  state grid: option<map(enum<\"x\">, option<Entry>)> = none\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"a\", \"x\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n";
    let refused = check(&[("main.pr", source)], "main").err().expect("refused");
    assert!(refused.faults.is_empty());
    assert!(refused.refusals.iter().all(|refusal| refusal.id == "entry.value"), "{:#?}", refused.refusals);
}

/// The refusal's message says how deep the type is and the bound, and,
/// where the type holds an entry, how many of the levels the entry is.
#[test]
fn the_refusal_says_how_deep_and_how_much_of_it_an_entry_is() {
    let plain = too_deep(&format!("component App\n  state grid: number{} = []\n", "[]".repeat(MAX)));
    assert_eq!(plain[0].message, format!("this type is {} levels deep, and a value is at most {MAX} levels deep", MAX + 1));
    let routed = format!(
        "routes nav\n  a \"/a/:id\"\n\nevent client started()\n\ncomponent App\n  state grid: option<Entry>{} = []\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"a\", \"x\"))\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n",
        "[]".repeat(MAX - 3)
    );
    let entry = too_deep(&routed);
    assert_eq!(entry[0].message, format!("this type is {} levels deep, and a value is at most {MAX} levels deep; an `Entry` is 3 of them", MAX + 1));
}

/// The number the rule gives is the machine's bound.
#[test]
fn the_rule_gives_the_machine_s_bound() {
    assert!(LIMIT_TYPE_NESTING.rule.starts_with(&format!("A value is at most {MAX} levels deep")), "{}", LIMIT_TYPE_NESTING.rule);
}

/// A shape is a level: a shape that holds the deepest list is one past it,
/// refused at the shape's name; a field whose own type is past it, at the
/// field's type; and what holds a refused shape is not refused again.
#[test]
fn a_shape_is_refused_where_it_passes_the_bound() {
    let source = format!("shape Grid\n  cells: number{}\n\nshape Outer\n  g: Grid\n\ncomponent App\n  state o: option<Outer> = none\n", "[]".repeat(MAX - 1));
    let refusals = too_deep(&source);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!(refusals[0].at.start.line, 1, "at `Grid`: {refusals:#?}");
    let source = format!("shape Cell\n  n: number\n\nshape Grid\n  cells: Cell{}\n\ncomponent App\n", "[]".repeat(MAX - 1));
    let refusals = too_deep(&source);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    assert_eq!((refusals[0].at.start.line, refusals[0].at.start.column), (5, 10), "at the field's type: {refusals:#?}");
}

/// Program 25a of the audit of facts decided twice: sixty-five shapes,
/// each holding the one before, the first an `option<Entry>`, made in an action
/// and handed to a function. Made eight shapes to a `let`, it once checked
/// clean and made a plan that did not load (a compiler fault); the
/// checker now refuses it at the first shape past the bound, `S29`, and
/// once.
#[test]
fn a_long_chain_of_shapes_around_an_entry_is_refused_by_the_checker() {
    let count = 65;
    let mut made = String::new();
    for start in (1..=count).step_by(8) {
        let end = (start + 7).min(count);
        let first = if start == 1 { "S1(e=top(nav))".to_string() } else { format!("S{start}(s=a{})", start - 1) };
        let value = (start + 1..=end).fold(first, |inner, at| format!("S{at}(s={inner})"));
        made.push_str(&format!("    let a{end} = {value}\n"));
    }
    let source = format!(
        "routes nav\n  a \"/a/:id\"\n\nevent client started()\n\n{}fn first(x: S{count}): number = 1\n\ncomponent App\n  state count = 0\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"a\", \"x\"))\n{made}    count = first(a{count})\n  view\n    for e in stack(nav) key=e.id\n      Home\n\ncomponent Home\n",
        chain(count, "e: option<Entry>")
    );
    let refusals = too_deep(&source);
    assert_eq!(refusals.len(), 1, "{refusals:#?}");
    let first_past = MAX - 3;
    let line = source.lines().position(|line| line == format!("shape S{first_past}")).unwrap() + 1;
    assert_eq!((refusals[0].at.start.line, refusals[0].at.start.column), (u32::try_from(line).unwrap(), 7), "{refusals:#?}");
    assert!(refusals[0].message.ends_with("; an `Entry` is 3 of them"), "{refusals:#?}");
}
