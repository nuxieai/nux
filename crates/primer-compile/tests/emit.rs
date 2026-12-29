//! Small programs compiled to plans, each against a plan built with the
//! plan format's builder: the form the language's rules say each part
//! takes, row for row, in the order the compiler makes rows (the module
//! documentation of `emit` gives that order). Equal plans dump equally.
//!
//! Then Stillwater: it compiles, loads, and holds the rows its source
//! says; and the same program gives the same plan every
//! time.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

mod support;

use primer_compile::syntax::Pos;
use primer_compile::{Header, compile, compile_with_names};
use nux_machine_session::{Refused, Session};
use primer_plan::{
    Arm, Builder, ComponentId, DeriveId, Does, EnvField, FactRef, Frequency, Home, Instr, LoadError, Malformed, ObjectId, On, Place, Plan,
    Presentation, Problem, Provides, RegionId, RegionKind, RouterOp, RowId, Shows, Table, Tables, TaskSchedule, TypeKind, Value, encode_plan,
};

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };

fn plan_of(files: &[(&str, &str)]) -> Plan {
    compile(files, "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"))
}

/// The tables built, loaded with a host that performs every send with an
/// answer type they name.
fn load(b: Builder) -> Plan {
    let tables: Tables = b.finish();
    let performed: Vec<(String, Place)> =
        tables.externs.iter().map(|x| (tables.string(x.name).unwrap_or_default().to_owned(), x.place)).collect();
    Plan::load(tables, &Provides::nothing().performing(performed)).expect("the oracle loads")
}

fn same(source: &str, oracle: Plan) {
    let plan = plan_of(&[("main.pr", source)]);
    assert_eq!(plan.dump(), oracle.dump(), "\ncompiled:\n{}\noracle:\n{}", plan.dump(), oracle.dump());
}

/// A root `derive` choosing by a state of an enum with `?` and `:`: a
/// slot of the enum's type starting at its first value, and a derive whose
/// body reads the state for each comparison, each choice's value after
/// `:` the next choice, and the last value taken without a test.
#[test]
fn a_choice_over_an_enum_state_is_a_chain_of_tests() {
    let source = "\
event client started()

component App
  state mood: enum<\"calm\", \"busy\", \"sleepy\"> = \"calm\"
  derive label = mood == \"calm\" ? \"calm\" : mood == \"busy\" ? \"busy\" : \"sleepy\"
  on started
    leave
  action leave
    exit
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let mood_ty = b.enumeration(&["calm", "busy", "sleepy"]);
    // An enum's value is its word.
    let mood = b.slot("mood", mood_ty, |e| {
        e.text("calm");
    });
    let text = b.text();
    b.derive("label", text, |e| {
        let end = e.label();
        let busy = e.label();
        e.slot(mood).text("calm").equal().jump_if_false(busy);
        e.text("calm").jump(end);
        e.place(busy);
        let after = e.label();
        let sleepy = e.label();
        e.slot(mood).text("busy").equal().jump_if_false(sleepy);
        e.text("busy").jump(after);
        e.place(sleepy);
        e.text("sleepy");
        e.place(after);
        e.place(end);
    });
    let leave = b.action("leave", &[], &[], |e| {
        e.exit();
    });
    let entry = b.entry(leave, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    same(source, load(b));
}

/// What the server says of the person is a read of the root, named as
/// written: `who` asks `customer`, which says no answer of its own, and
/// answers the shape the read states, `plan` its one field; `pro` asks
/// `access` with the name `"pro"` and answers a boolean. No fact is made
/// for either.
#[test]
fn what_the_server_says_of_the_person_is_a_read_named_as_written() {
    let source = "\
use customer, access from \"nuxie/person\"

event client started()

shape Customer
  plan: option<string>

component App
  resource who: Customer = customer()
  resource pro = access(\"pro\")
  on started
    leave
  action leave
    if (who.plan == none or who.plan == some(\"free\")) and not pro
      exit
";
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    assert!(t.facts.is_empty(), "{}", plan.dump());
    let reads: Vec<(&str, &str)> = t
        .reads
        .iter()
        .map(|row| (t.string(row.name).unwrap_or_default(), t.externs.get(row.source.index()).and_then(|ext| t.string(ext.name)).unwrap_or_default()))
        .collect();
    assert_eq!(reads, [("who", "customer"), ("pro", "access")], "{}", plan.dump());
    let who = t.read_answer(primer_plan::ReadId(0)).expect("the read states its answer");
    let fields: Vec<&str> = t.fields_of(who).unwrap_or_default().iter().map(|field| t.string(field.name).unwrap_or_default()).collect();
    assert_eq!(fields, ["plan"]);
    let pro = t.read_answer(primer_plan::ReadId(1)).expect("access says its answer");
    assert_eq!(t.types.get(pro.index()), Some(&primer_plan::TypeKind::Boolean));
}

/// A send into a mutation whose `then` runs an action, a send with no
/// answer type, a component with state of its own whose action calls its
/// action prop, and a request written in place on a stack's row: such a
/// request is an action of its own after the root's, named by the
/// request as written.
#[test]
fn sends_props_and_requests_written_in_place() {
    let source = "\
use exposed from \"nuxie/experiments\"

routes nav
  form \"/\"
  done \"/done\"

event client started()

shape Checked
  days: number
send check(code: string): Checked  needs client

component App
  state days = 0
  mutation checked: Checked  then granted
  on started
    begin
  action submit(code: string)
    exposed(\"form\")
    send checked = check(code)
  action granted
    days = 1
  action begin
    nav = push(nav, path(\"form\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"form\"
        Form(submit=submit)
      if e.name == \"done\"
        Done(close=exit)

component Form
  props
    submit: action(string)
  state tries = 0
  action press
    tries = tries + 1
    submit(\"x\")

component Done
  props
    close: action
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let num = b.number();
    let checked_ty = b.shape(&[("days", num)]);
    // A mutation is read as its type's optional.
    b.ty(TypeKind::Optional(checked_ty));
    // The root's actions are 0 to 2; the one made for a request follows:
    // `exit`.
    let granted = primer_plan::ActionId(1);
    let checked = b.mutation("checked", checked_ty, primer_plan::Mode::Drop, Some(granted));
    // The router's name is named before its types are made, and its slot
    // is the first.
    b.string("nav");
    let nav = b.router("nav");
    let days = b.slot("days", num, |e| {
        e.number(0.0);
    });
    let form_component = b.component("Form");
    b.canvas(form_component, 0xFFFF_FFFF);
    let text = b.text();
    b.action_prop(form_component, "submit", &[("0", text)]);
    b.own_slot(form_component, "tries", num, |e| {
        e.number(0.0);
    });
    b.component_action(form_component, "press", &[], |e| {
        e.own(0).number(1.0).add().store_own(0);
        e.text("x").call_prop(0, 1);
    });
    let done_component = b.component("Done");
    b.canvas(done_component, 0xFFFF_FFFF);
    b.action_prop(done_component, "close", &[]);
    let form = b.stack_route("form", "/", &[], form_component, Presentation::Push);
    let done = b.stack_route("done", "/done", &[], done_component, Presentation::Push);
    let exposed = b.declare_told("exposed", &[("name", text)], Place::Server);
    // `nuxie/experiments` declares it, so that library answers it.
    b.answered_by_library(exposed, "nuxie/experiments");
    let check = b.declare_answered("check", &[("code", text)], Place::Client, checked_ty);
    let submit = b.action("submit", &[("code", text)], &[], |e| {
        e.text("form").send(exposed, 1);
        e.param(0).send_into(check, checked, 1);
    });
    b.action("granted", &[], &[days], |e| {
        e.number(1.0).store(days);
    });
    let begin = b.action("begin", &[], &[nav], |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(form, 0);
        });
    });
    let exit = b.action("exit", &[], &[], |e| {
        e.exit();
    });
    b.stack_fill_action(form, 0, submit, &[]);
    b.stack_fill_action(done, 0, exit, &[]);
    let entry = b.entry(begin, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    // A program with a table names its location type on the router's row,
    // made after every other type.
    b.location_type();
    same(source, load(b));
}

/// A task armed while a state holds, that runs its action at the next
/// 18:00 on the person's clock (a moment the client answers, named by its
/// text).
#[test]
fn a_task_after_the_next_time_of_day() {
    let source = "\
event client started()

component App
  state due = false
  on started
    arm
  action arm
    due = true
  task later  when due
    after(next 18:00, fire)
  action fire
    due = false
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let boolean = b.boolean();
    let due = b.slot("due", boolean, |e| {
        e.boolean(false);
    });
    // The task's `when` reads it, so it is saved as she goes.
    b.slot_saved(due);
    let arm = b.action("arm", &[], &[due], |e| {
        e.boolean(true).store(due);
    });
    let fire = b.action("fire", &[], &[due], |e| {
        e.boolean(false).store(due);
    });
    let moment = b.moment();
    let six = b.resource("next 18:00", moment, Place::Client, true);
    let at = |e: &mut primer_plan::Emitter<'_>| {
        e.resource(six);
    };
    let later = b.task(
        "later",
        |e| {
            e.slot(due);
        },
        TaskSchedule::AfterMoment(&at),
        fire,
    );
    let entry = b.entry(arm, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    // It reads only state, so it waits on its own `when`.
    b.task_waits(later, |e| {
        e.slot(due);
    });
    same(source, load(b));
}

/// Every row of a compiled plan that a holder of a record keeps its own
/// of, listed by walking the plan: `here` and `clear`, which every record
/// has, then each row marked holder-owned. Here they are the fact of
/// `nuxie/person`'s `last_seen`, the fact of its `count`, which each
/// holder counts in a tally of its own, and `device`, which only her
/// device knows. `next 18:00`, which the task's `after` reads, is a next time her
/// device tells the server, and is not one. A new kind of row the mark
/// misses shows here.
#[test]
fn a_compiled_plan_marks_every_row_a_holder_keeps_its_own_of() {
    let source = "\
use count, last_seen from \"nuxie/person\"
use device from \"nux/app\"

event client started()

component App
  resource seen = count(\"shown\")
  state due = false
  state long = 0s
  state connected = false
  state shown = 0
  on started
    arm
  action arm
    due = true
    long = match last_seen { case some(last_seen) => since(last_seen), case none => 0s }
    connected = device.onLine
    shown = seen
  task later  when due
    after(next 18:00, fire)
  action fire
    due = false
";
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    let name = |name| t.string(name).unwrap_or_default().to_owned();
    let mut owned = vec!["here".to_owned(), "clear".to_owned()];
    owned.extend(t.facts.iter().filter(|row| row.holder).map(|row| format!("fact {}", name(row.name))));
    owned.extend(t.resources.iter().filter(|row| row.holder).map(|row| format!("resource {}", name(row.name))));
    assert_eq!(owned, ["here", "clear", "fact last_seen", "fact count(\"shown\")", "resource device"], "{}", plan.dump());
    let rows: Vec<String> = t.facts.iter().map(|row| name(row.name)).chain(t.resources.iter().map(|row| name(row.name))).collect();
    assert_eq!(rows, ["last_seen", "count(\"shown\")", "device", "next 18:00"], "{}", plan.dump());
}

/// A task that runs its action a length of time after it is armed, and
/// starts again from now when its key changes: a pause after the last
/// change.
#[test]
fn a_task_after_a_length_with_a_key() {
    let source = "\
event client started()

component App
  state name = \"\"
  state asked = \"\"
  on started
    ask
  action ask
    asked = name
  task settle  when name != asked  key=name
    after(300ms, ask)
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let text = b.text();
    let name = b.slot("name", text, |e| {
        e.text("");
    });
    let asked = b.slot("asked", text, |e| {
        e.text("");
    });
    // The task's `when` reads both, and its key `name`: both are saved as
    // she goes.
    b.slot_saved(name).slot_saved(asked);
    let ask = b.action("ask", &[], &[asked], |e| {
        e.slot(name).store(asked);
    });
    let settle = b.task(
        "settle",
        |e| {
            e.slot(name).slot(asked).not_equal();
        },
        TaskSchedule::After(300),
        ask,
    );
    b.task_key(settle, |e| {
        e.slot(name);
    });
    let entry = b.entry(ask, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    // It reads only state, so it waits on its own `when`.
    b.task_waits(settle, |e| {
        e.slot(name).slot(asked).not_equal();
    });
    same(source, load(b));
}

/// A task that runs its action again each length of time while it is
/// armed.
#[test]
fn a_task_every_length() {
    let source = "\
event client started()

component App
  state running = false
  state steps = 0  persist
  on started
    start
  action start
    running = true
  task tick  when running
    every(1m, step)
  action step
    steps = steps + 1
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let boolean = b.boolean();
    let number = b.number();
    let running = b.slot("running", boolean, |e| {
        e.boolean(false);
    });
    let steps = b.slot("steps", number, |e| {
        e.number(0.0);
    });
    // The task's `when` reads `running`, so it is saved as she goes;
    // `steps` only its action reads, and it is marked `persist`, which
    // the plan says beside its being saved.
    b.slot_saved(running).slot_saved(steps).slot_persist(steps);
    let start = b.action("start", &[], &[running], |e| {
        e.boolean(true).store(running);
    });
    let step = b.action("step", &[], &[steps], |e| {
        e.slot(steps).number(1.0).add().store(steps);
    });
    let tick = b.task(
        "tick",
        |e| {
            e.slot(running);
        },
        TaskSchedule::Every(60_000),
        step,
    );
    let entry = b.entry(start, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    // It reads only state, so it waits on its own `when`.
    b.task_waits(tick, |e| {
        e.slot(running);
    });
    same(source, load(b));
}

/// A task that runs its action as soon as its `when` becomes true, here
/// only while the person is in the app.
#[test]
fn a_task_on_change() {
    let source = "\
event client started()

component App
  state ready = false
  on started
    arm
  action arm
    ready = true
  task show  when ready  needs ui
    change(seen)
  action seen
    ready = false
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let boolean = b.boolean();
    let ready = b.slot("ready", boolean, |e| {
        e.boolean(false);
    });
    // The task's `when` reads it, so it is saved as she goes.
    b.slot_saved(ready);
    let arm = b.action("arm", &[], &[ready], |e| {
        e.boolean(true).store(ready);
    });
    let seen = b.action("seen", &[], &[ready], |e| {
        e.boolean(false).store(ready);
    });
    let show = b.task(
        "show",
        |e| {
            e.and(
                |e| {
                    e.slot(ready);
                },
                |e| {
                    e.here_fact();
                },
            );
        },
        TaskSchedule::Change,
        seen,
    );
    let entry = b.entry(arm, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    // Its `when` reads `here`, so it is judged on her device with no
    // Experience open, through the side's `on rest` row and its empty
    // action.
    let nothing = b.action("at rest", &[], &[], |_| {});
    let rest = b.entry(nothing, &[]);
    b.entry_on(rest, Place::Client, On::Rest(None));
    b.task_starts(show, rest);
    // It waits on `ready`, `here` taken as true.
    b.task_waits(show, |e| {
        e.slot(ready);
    });
    same(source, load(b));
}

/// Each rest row and each task's `starts`, by the task's name: the side
/// of the row it starts through, or none.
fn starting_sides(plan: &Plan) -> Vec<(String, Option<(On, Place)>)> {
    let t = plan.tables();
    t.tasks
        .iter()
        .map(|task| {
            let row = task.starts.map(|entry| &t.entries[entry.0 as usize]);
            (t.string(task.name).unwrap_or_default().to_owned(), row.map(|row| (row.on, row.starts)))
        })
        .collect()
}

/// A task that starts an Experience is judged at rest on the side that
/// runs it while she is away: the server, for one that can run then; her
/// device, for one that holds only while she is here. So `left when not
/// here` rises on the server once she has left, and `greet when here` on
/// her device while she is in the app. A program with a task the server
/// judges needs the server.
#[test]
fn a_task_that_can_run_while_she_is_away_starts_on_the_server() {
    let left = "\
use app from \"nux/app\"

component App
  state times = 0  persist
  task left  when not app.open
    change(note)
  action note
    times = times + 1
";
    let plan = plan_of(&[("main.pr", left)]);
    assert_eq!(starting_sides(&plan), [("left".to_owned(), Some((On::Rest(None), Place::Server)))]);
    assert!(plan.tables().header.needs_server);
    let both = "\
use app from \"nux/app\"

event client started()

component App
  state ready = false
  on started
    arm
  action arm
    ready = true
  task show  when ready  needs ui
    change(seen)
  task lapse  when ready and not app.open
    change(missed)
  action seen
    ready = false
  action missed
    ready = false
";
    let plan = plan_of(&[("main.pr", both)]);
    assert_eq!(
        starting_sides(&plan),
        [("show".to_owned(), Some((On::Rest(None), Place::Client))), ("lapse".to_owned(), Some((On::Rest(None), Place::Server)))]
    );
    // `come-back`'s `gone`: `away` is the server's to work out, and it can
    // hold while she is away, so the server judges it, as before.
    let gone = "\
use away from \"nuxie/person\"

event client started()

component App
  state finished = false
  on started
    finish
  action finish
    finished = true
  task gone  when finished and away >= 3d
    change(mark_back)
  action mark_back
    finished = false
";
    let plan = plan_of(&[("main.pr", gone)]);
    assert_eq!(starting_sides(&plan), [("gone".to_owned(), Some((On::Rest(None), Place::Server)))]);
}

/// A compiled component's row carries the canvas a host clears a surface
/// presenting it to: CSS's `Canvas`, opaque white.
#[test]
fn a_compiled_components_row_carries_a_white_canvas() {
    let source = "\
routes nav
  offer \"/\"

event client started()

component App
  on started
    show
  action show
    nav = push(nav, path(\"offer\"))
  view
    for e in stack(nav) key=e.id
      Offer  presentation=\"sheet\" swipe=none

component Offer
";
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    let offer = t.components.iter().find(|row| t.string(row.name) == Some("Offer")).expect("Offer's row");
    assert_eq!(offer.canvas, 0xFFFF_FFFF, "{}", plan.dump());
}

/// Two `on` lines: an entry row each, in the order written, each with its
/// own event and how often it starts.
#[test]
fn on_lines_are_entry_rows_in_the_order_written() {
    let source = "\
event client opened()
event client push_opened()

component App
  on opened
    once(welcome)
  on push_opened
    offer
  action welcome
    exit
  action offer
    exit
";
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    let rows: Vec<(String, Place, Frequency, String)> = t
        .entries
        .iter()
        .map(|row| {
            let On::Event(name) = row.on else { panic!("{:?}\n{}", row.on, plan.dump()) };
            let action = t.actions.get(row.action.index()).and_then(|action| t.string(action.name)).unwrap_or("");
            (t.string(name).unwrap_or("").to_owned(), row.starts, row.frequency, action.to_owned())
        })
        .collect();
    assert_eq!(
        rows,
        [
            ("opened".to_owned(), Place::Client, Frequency::Once, "welcome".to_owned()),
            ("push_opened".to_owned(), Place::Client, Frequency::Always, "offer".to_owned()),
        ],
        "{}",
        plan.dump()
    );
}

/// A count of an event whose quoted name holds `\$` before `{`: the
/// fact is named by the read's call as the plan writer prints it, which is the
/// text the quotes read, with only an escape mark, a new line and a quote
/// mark escaped. The text read here is `${literal}`.
#[test]
fn a_fact_named_by_a_read_holding_an_escaped_value_mark() {
    let source = "\
use count from \"nuxie/person\"

event client started()

component App
  resource marked = count(\"\\${literal}\")
  on started
    leave
  action leave
    if marked >= 1
      exit
";
    let read = "${literal}";
    let mut quoted = String::from('"');
    for c in read.chars() {
        match c {
            '\\' => quoted.push_str("\\\\"),
            '\n' => quoted.push_str("\\n"),
            '"' => quoted.push_str("\\\""),
            c => quoted.push(c),
        }
    }
    quoted.push('"');
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    let facts: Vec<(&str, Option<Vec<Value>>)> = t
        .facts
        .iter()
        .map(|row| (t.string(row.name).unwrap_or(""), row.call.and_then(|call| t.leading(call.arguments)).map(<[Value]>::to_vec)))
        .collect();
    let named = format!("count({quoted})");
    assert_eq!(facts, [(named.as_str(), Some(vec![Value::text(read), Value::None]))], "{}", plan.dump());
}

/// A `derive` outside any component that the root's code reads twice is
/// one derive row, made where it is first read and before the row that
/// reads it, and each read is a read of that row.
#[test]
fn a_derive_outside_the_root_read_twice_is_one_row() {
    let source = "\
event client started()

derive total = 1 + 2

component App
  derive a = total
  derive b = total + 1
  on started
    leave
  action leave
    exit
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let num = b.number();
    let total = b.derive("total", num, |e| {
        e.number(1.0).number(2.0).add();
    });
    b.derive("a", num, |e| {
        e.derive(total);
    });
    b.derive("b", num, |e| {
        e.derive(total).number(1.0).add();
    });
    let leave = b.action("leave", &[], &[], |e| {
        e.exit();
    });
    let entry = b.entry(leave, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    same(source, load(b));
}

/// Shapes of one name in two files are two types: a type is known by its
/// declaration, and the plan names no type. An enum in each file, of other
/// members, is a type of each.
#[test]
fn shapes_of_one_name_in_two_files_are_two_types() {
    let a = "shape Offer\n  id: string\n\nderive first = Offer(id=\"a\")\n\ncomponent Lib\n  state p: enum<\"x\", \"y\"> = \"x\"\n";
    let b = "shape Offer\n  price: number\n\nderive second = Offer(price=1)\n";
    let main = "\
use first from \"a\"
use second from \"b\"

event client started()

component App
  state plan: enum<\"annual\", \"monthly\"> = \"annual\"
  derive one = first
  derive two = second
  on started
    leave
  action leave
    exit
";
    let plan = plan_of(&[("main.pr", main), ("a.pr", a), ("b.pr", b)]);
    let tables = plan.tables();
    let enums = tables.types.iter().filter(|ty| matches!(ty, TypeKind::Enum { .. })).count();
    assert_eq!(enums, 2, "{}", plan.dump());
    let shape_of = |name: &str| tables.fields.iter().find(|field| tables.string(field.name) == Some(name)).map(|field| field.shape);
    let (id, price) = (shape_of("id").expect("a field `id`"), shape_of("price").expect("a field `price`"));
    assert_ne!(id, price, "{}", plan.dump());
}

/// Components of one name in two files are two components: a component
/// is known by its declaration, as a type is, and the plan looks no
/// component up by its name. Each has its own objects, so the same `id` in
/// each names one object of each, and the route shows the one its file
/// brought in.
#[test]
fn components_of_one_name_in_two_files_are_two_components() {
    let card = "\
component Card
  props
    label: string
  view
    text label id=\"title\"
";
    let other = "\
component Card
  state on = true
  view
    column
      box id=\"title\" width=(on ? 10 : 20)
";
    let main = "\
use Card from \"card\"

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
      Card(label=\"Hi\")
";
    let (plan, names) =
        compile_with_names(&[("main.pr", main), ("card.pr", card), ("other.pr", other)], "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let tables = plan.tables();
    let cards: Vec<ComponentId> = (0..tables.components.len())
        .filter(|&c| tables.string(tables.components[c].name) == Some("Card"))
        .map(|c| ComponentId(u32::try_from(c).unwrap()))
        .collect();
    assert_eq!(cards.len(), 2, "{}", plan.dump());
    let shown = tables.stack_routes[0].component;
    assert!(cards.contains(&shown));
    let with_label = tables.props.iter().filter(|prop| prop.component == shown).count();
    assert_eq!(with_label, 1, "the stack's row shows `card`'s Card, which takes `label`");
    for card in cards {
        let title = names.object(card, "title").expect("each Card names its own `title`");
        assert_eq!(names.name(card, title), Some("title"));
        assert!(tables.bindings.iter().any(|binding| binding.component == card && binding.object == title));
    }
    // One file brings in one thing for each name.
    let both = "use Card from \"card\"\nuse Card from \"other\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Card(label=\"Hi\")\n";
    let refusals = compile(&[("main.pr", both), ("card.pr", card), ("other.pr", other)], "main", &HEADER).expect_err("two `Card`s in one file").refusals;
    assert!(refusals.iter().all(|refusal| refusal.id == "name.declared_twice"), "{refusals:#?}");
}

/// A plain read of what the client answers is its value, or the empty
/// value of its type until it is ready: `owned["annual"]` reads the map's
/// field, the map a resource of the client's. An action that reads it
/// runs on the person's device: the server is never told it.
#[test]
fn a_plain_read_of_a_client_resource_is_its_value_or_empty() {
    let source = "\
event client started()

resource owned: map(enum<\"annual\", \"monthly\">, boolean)  needs client

component App
  state paid = false
  on started
    check
  action check
    paid = owned[\"annual\"]
";
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let boolean = b.boolean();
    let paid = b.slot("paid", boolean, |e| {
        e.boolean(false);
    });
    let plan = b.enumeration(&["annual", "monthly"]);
    let map = b.ty(TypeKind::Map { key: plan, value: boolean });
    let owns = b.resource("owned", map, Place::Client, true);
    b.resource_holder(owns);
    let check = b.action("check", &[], &[paid], |e| {
        e.or_else(
            |e| {
                e.resource(owns);
            },
            |e| {
                e.constant(Value::Record(vec![Value::Bool(false), Value::Bool(false)]));
            },
        )
        .field(0)
        .store(paid);
    });
    b.home(check, Home::Client);
    let entry = b.entry(check, &[]);
    b.entry_on_event(entry, Place::Client, "started");
    same(source, load(b));
}

/// A view: an object for each element with a binding, a handler or an
/// `id`, the element an `if` sits in and each side of the `if`, in the
/// view's order and named by its `id`; then a binding for each value read
/// as the view runs (content under `text`, an attribute under its name),
/// a tap handler for each `press`, with a value for each the action
/// takes, and a resetting `if` region held by the element it sits in.
/// What is fixed when the plan is made is not written. No text here has
/// a `font-size`, so each is `1rem`: one binding on the first, `title`,
/// the person's text size times 1, which every other text takes as one
/// more target of its address, not as a row of the plan.
#[test]
fn a_view_is_objects_bindings_handlers_and_regions() {
    let source = "\
routes nav
  home \"/\"

event client started()

component App
  state picked = 0
  on started
    begin
  action leave
    exit
  action pick(n: number)
    picked = n
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home(title=\"Hi\", close=leave, choose=pick)

component Home
  props
    title: string
    close: action
    choose: action(number)
  state expanded = false
  action expand
    expanded = not expanded
  view
    column
      text title id=\"title\"
      text \"Fixed\" color=#1d1d1f width=\"50%\"
      button id=\"close\" press=close
        text \"Close\"
      button press=choose(2) label=title
      button press=expand label=\"Expand\"
      if expanded
        text \"Open\"
      else
        box
          text \"Shut\"
";
    let created_plan = plan_of(&[("main.pr", source)]);
    let t = created_plan.tables();
    let home_c = (0..t.components.len())
        .map(|i| ComponentId(u32::try_from(i).unwrap()))
        .find(|c| t.string(t.components[c.index()].name) == Some("Home"))
        .expect("Home component");
    assert_eq!(t.bindings_of(home_c).unwrap().len(), 3, "font-size, title text, choose label");
    assert_eq!(t.handlers.iter().filter(|h| h.component == home_c).count(), 3, "close, choose, expand");
    assert_eq!(t.regions_of(home_c).unwrap().len(), 1, "if expanded region");
    assert_eq!(t.arms.len(), 2);
    assert!(t.arms.iter().all(|arm| arm.route == primer_plan::ArmRoute::Created));
    assert!(!t.elements.is_empty(), "wholly command-made Home emits elements");
}

/// An `if` at the top of a view is held by the component's root object,
/// an `if` with no `else` has one arm, and an element with nothing the
/// plan writes about is no object; the names given are each element's
/// `id`, or empty text. Both texts have no `font-size`: the created arm's
/// text binds on the root object (`ObjectId(0)`), and the file-held text
/// binds on the dedicated unconditional file-sizer object (`ObjectId(2)`).
#[test]
fn an_if_at_the_top_of_a_view_is_held_by_the_root_object() {
    let source = "\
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
  state shown = true
  view
    if shown
      column id=\"body\"
        text \"Hello\"
    text \"Bye\"
";
    let (plan, names) = compile_with_names(&[("main.pr", source)], "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let tables = plan.tables();
    let home = ComponentId(0);
    let regions = tables.regions_of(home).expect("its regions");
    assert_eq!(regions.len(), 1);
    assert_eq!(regions[0].object, ObjectId(0));
    assert_eq!(regions[0].kind, RegionKind::If);
    assert!(regions[0].reset);
    assert_eq!(regions[0].arms.len, 1);
    assert_eq!(tables.components[0].objects, 2);
    assert_eq!(names.object(home, "body"), Some(ObjectId(1)));
    assert_eq!(names.name(home, ObjectId(1)), Some("body"));
    let sizes: Vec<ObjectId> = tables.bindings.iter().filter(|binding| tables.string(binding.key) == Some("font-size")).map(|binding| binding.object).collect();
    assert_eq!(
        sizes,
        [ObjectId(0)],
        "unconditional made sizer on the root object for both the created arm and the instance-made text"
    );
    // The builder names the root object `root`, the name no `id` takes.
    assert_eq!(names.name(home, ObjectId(0)), Some("root"));
}

/// A view's `match` is one region of the `match` kind, with one arm for
/// each case, in the order written, each case's element an object of its
/// own. Its subject is a number: the position of the case that holds.
#[test]
fn a_match_in_a_view_is_one_region_with_an_arm_for_each_case() {
    let source = "\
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
  state mood: enum<\"calm\", \"busy\", \"away\"> = \"calm\"
  view
    column
      if mood == \"calm\"
        text \"Calm\" id=\"calm\"
      else if mood == \"busy\"
        row id=\"busy\"
          text \"Busy\"
      else
        text \"Away\" id=\"away\"
";
    let (plan, names) = compile_with_names(&[("main.pr", source)], "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let tables = plan.tables();
    let home = ComponentId(0);
    let regions = tables.regions_of(home).expect("its regions");
    assert_eq!(regions.len(), 1);
    assert_eq!((regions[0].kind, regions[0].arms.len, regions[0].reset), (RegionKind::Match, 3, true));
    let region = RegionId(tables.components[0].regions.start);
    let shown: Vec<Shows> = tables.arms_of(region).expect("its arms").iter().map(|arm| arm.shows.clone()).collect();
    let objects: Vec<Shows> = ["calm", "busy", "away"].iter().map(|id| Shows::Object(names.object(home, id).expect(id))).collect();
    assert_eq!(shown, objects);
}

/// A `for` is a region of its own, in the view's order: its list is the
/// subject, its key reads the item, its item's type is the list's, and its
/// one arm shows the component written under it, the item and its index
/// handed in. The object it controls is the keyed list its rows mount in,
/// an object of its own. A `for` inside an element on a side of an `if`
/// gives its list as it is, and its list sits beneath that side: the
/// plan's `object_arms` names the side's arm for it, so the machine shows
/// no rows while the side does not show.
#[test]
fn a_for_is_a_region_over_its_list_with_its_key_and_one_arm() {
    let source = "\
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
  state shown = true
  view
    column
      for name in [\"A\", \"B\"] key=name
        Badge(label=name)
      if shown
        column id=\"side\"
          for name, at in [\"C\"] key=name
            Badge(label=`${at} ${name}`)

component Badge
  props
    label: string
  view
    text label
";
    let (plan, names) = compile_with_names(&[("main.pr", source)], "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let t = plan.tables();
    let named = |name: &str| {
        (0..t.components.len()).map(|at| ComponentId(u32::try_from(at).unwrap())).find(|one| t.string(t.components[one.0 as usize].name) == Some(name)).expect(name)
    };
    let (home, badge) = (named("Home"), named("Badge"));
    let regions = t.regions_of(home).expect("its regions");
    let kinds: Vec<RegionKind> = regions.iter().map(|region| region.kind).collect();
    assert_eq!(kinds, [RegionKind::For, RegionKind::If, RegionKind::For], "in the view's order");
    let start = t.components[home.0 as usize].regions.start;
    for (at, region) in regions.iter().enumerate().filter(|(_, region)| region.kind == RegionKind::For) {
        assert!(region.subject.is_some() && region.key.is_some(), "{region:?}");
        let item = region.item.expect("the item's type");
        assert_eq!(t.type_kind(item), Some(&TypeKind::Text));
        assert!(region.reset, "a removed row's state goes with it");
        assert_ne!(region.object, ObjectId(0), "the list is an object of its own");
        let arms = t.arms_of(primer_plan::RegionId(start + u32::try_from(at).unwrap())).expect("its arms");
        let [arm] = arms else { panic!("one arm: {arms:?}") };
        assert!(matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == badge), "{arm:?}");
    }
    let tests = |region: &primer_plan::RegionRow| {
        let code = region.subject.expect("a subject");
        t.code[code.start as usize..(code.start + code.len) as usize].iter().filter(|instr| matches!(instr, Instr::JumpIfFalse(_))).count()
    };
    assert_eq!(tests(&regions[0]), 0, "a list under no side is given as it is");
    assert_eq!(tests(&regions[2]), 0, "a list under a side is given as it is too");
    let for_a = primer_plan::RegionId(start);
    let for_b = primer_plan::RegionId(start + 2);
    assert_eq!(plan.region_under(for_a), None, "a list under no side sits beneath no arm");
    assert_eq!(plan.region_under(for_b), Some(primer_plan::ArmAt { region: 1, arm: 0 }), "a list under a side sits beneath its arm");
    assert!(names.object(home, "side").is_some());
}

const STILLWATER: &[(&str, &str)] = &[
    ("main.pr", include_str!("../fixtures/stillwater/main.pr")),
    ("main.test.pr", include_str!("../fixtures/stillwater/main.test.pr")),
    ("paywall.pr", include_str!("../fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../fixtures/stillwater/done.pr")),
];

/// Stillwater compiles to a plan that loads, with the rows its source
/// declares.
#[test]
fn stillwater_compiles_and_loads() {
    let plan = plan_of(STILLWATER);
    let tables = plan.tables();
    let name = |id| tables.string(id).unwrap_or_default().to_owned();
    let slots: Vec<String> = tables.slots.iter().map(|row| name(row.name)).collect();
    assert_eq!(slots, ["nav", "plan", "asked", "offer_due", "ready", "offer_ahead", "offer_live", "purchase_failed"]);
    assert_eq!(tables.router.map(|router| router.slot), Some(primer_plan::SlotId(0)));
    let routes: Vec<String> = tables.stack_routes.iter().map(|row| name(row.name)).collect();
    assert_eq!(routes, ["paywall", "offer", "thanks", "done"]);
    assert!(tables.routes.is_empty());
    let actions: Vec<String> = tables.actions.iter().map(|row| name(row.name)).collect();
    assert_eq!(
        actions,
        [
            "start",
            "decide",
            "choose",
            "buy",
            "buy_offer",
            "restore_purchases",
            "purchased",
            "close",
            "skip_offer",
            "begin_offer",
            "end_offer",
            "offer_ready",
            "show_offer",
            "give_up",
            "decline",
            "finish",
            "at rest",
        ]
    );
    let tasks: Vec<String> = tables.tasks.iter().map(|row| name(row.name)).collect();
    assert_eq!(tasks, ["begin", "offer_missed", "offer_starts", "offer_ends", "offer_time", "evening_offer", "offer_lapses"]);
    // Its entry, then the `on rest` rows of the three tasks that read
    // `here`: the client's for `begin` and `evening_offer`, which hold
    // only while she is here, and the server's for `offer_lapses`, which
    // can run while she is away.
    let rest: Vec<(On, Place)> = tables.entries.iter().skip(1).map(|row| (row.on, row.starts)).collect();
    assert_eq!(rest, [(On::Rest(None), Place::Client), (On::Rest(None), Place::Server)]);
    let starts: Vec<Option<primer_plan::EntryId>> = tables.tasks.iter().map(|row| row.starts).collect();
    let (client, server) = (Some(primer_plan::EntryId(1)), Some(primer_plan::EntryId(2)));
    assert_eq!(starts, [client, None, None, None, None, client, server]);
    // Its goal is the top-level goal line on the root file.
    assert_eq!(tables.goal(), Some(primer_plan::Goal { event: "$purchase_completed", within_ms: 1_209_600_000 }));
}

/// One run for a host writes what the runs it stands for write apart:
/// the plan, the server program, the tests, the names and the warnings
/// as `emit_with_warnings` writes them, and the records as
/// `emit_with_scene` writes them; and a program refused as its plan is
/// written is refused the same. Oracle: those two entries.
#[test]
fn one_run_for_a_host_writes_what_the_separate_runs_write() {
    use primer_compile::{check, emit_for_host, emit_with_scene, emit_with_warnings};

    let program = check(STILLWATER, "main").unwrap_or_else(|refused| panic!("{}", refused.text(STILLWATER)));
    let host = emit_for_host(&program, STILLWATER, &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(STILLWATER)));
    let (written, warnings) = emit_with_warnings(&program, STILLWATER, &HEADER);
    let (plan, server, tests, names) = written.unwrap_or_else(|refused| panic!("{}", refused.text(STILLWATER)));
    let (_, _, scene) = emit_with_scene(&program, &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(STILLWATER)));
    assert_eq!((host.plan, host.server, host.tests, host.names, host.warnings), (plan, server, tests, names, warnings));
    assert!(scene.file.is_empty(), "wholly command-made Stillwater emits no .riv scene bytes");
    assert_eq!(host.scene, scene);

    // Checks clean, and is refused as its plan is written: a `scroll`
    // with no height.
    let unbounded: &[(&str, &str)] = &[(
        "main.pr",
        "routes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Page\n\ncomponent Page\n  view\n    scroll\n      column gap=12\n        text \"Terms of use\"\n",
    )];
    let program = check(unbounded, "main").unwrap_or_else(|refused| panic!("{}", refused.text(unbounded)));
    let refused = emit_for_host(&program, unbounded, &HEADER).expect_err("refused as its plan is written");
    assert_eq!(Err(refused), emit_with_warnings(&program, unbounded, &HEADER).0.map(|_| ()));
}

/// The same program gives the same plan every time.
#[test]
fn the_same_program_gives_the_same_plan() {
    let first = plan_of(STILLWATER).dump();
    for _ in 0..8 {
        assert_eq!(plan_of(STILLWATER).dump(), first);
    }
}

/// `since` read where a step reads it once: an action reads `away`, keeps
/// `since(last_seen)` in a state and reads `since` of a fact. The fact `ready` is a derive row marked as a
/// fact, so the record keeps when it last became true, and `since(ready)`
/// reads that; `since(last_seen)` takes the moment the server answers.
#[test]
fn since_reads_a_moment_and_a_fact_where_a_step_reads_once() {
    let source = "\
use last_seen, away from \"nuxie/person\"
use app from \"nux/app\"

derive ready = app.open

event client started()

component App
  state long = 0s
  on started
    note
  action note
    if away < 30d
      long = match last_seen { case some(last_seen) => since(last_seen), case none => 0s }
    if match since(ready) { case some(d) => d, case none => 0s } > 1h
      exit
";
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    let ready = t.derives.iter().position(|row| t.string(row.name) == Some("ready")).expect("a row for `ready`");
    assert!(t.derives[ready].fact);
    let body = |code| t.body(code).unwrap_or(&[]).to_vec();
    let note = body(t.actions[0].body);
    assert!(note.contains(&Instr::Since), "{note:?}");
    assert!(note.contains(&Instr::SinceFact(FactRef::Derive(DeriveId(u32::try_from(ready).unwrap())))), "{note:?}");
}

/// A router program whose rows name the controls `close` (the sheet) and
/// `back` (a push). `Sheet` has `close` on an `if`'s else, disabled by its
/// prop, and `back` written `disabled=true`; `Page` has `back` on the
/// `if`'s first side, and `close` only inside a use and inside a row of a
/// `for`; `Terms` has a `close` with no `press`.
const SWIPE_CONTROLS: &str = "\
routes nav
  plans \"/plans\"
  step \"/step\"
  terms \"/terms\"

event client started()

component App
  on started
    begin

  state locked = false

  action begin
    nav = push(nav, path(\"plans\"))

  action close
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == \"plans\"
        Sheet(locked=locked, close=close)  presentation=\"sheet\" swipe=\"close\"
      if e.name == \"step\"
        Page(close=close)  swipe=\"back\"
      if e.name == \"terms\"
        Terms()

component Sheet
  props
    locked: boolean
    close: action

  state open = true

  view
    column
      if open
        text \"Up\"
      else
        button id=\"close\" press=close disabled=locked
          text \"Close\"
      button id=\"back\" press=close disabled=true
        text \"Back\"

component Page
  props
    close: action

  state shown = true

  view
    column
      if shown
        button id=\"back\" press=close
          text \"Back\"
      Inner(close=close)
      for n in [\"a\"] key=n
        Inner(close=close)

component Inner
  props
    close: action

  view
    button id=\"close\" press=close
      text \"Close\"

component Terms
  view
    text \"Terms\" id=\"close\"
";

/// Each pair of a component a row of the stack shows and an `id` a row
/// names in `swipe=`, where that component's own view has an element of
/// that `id` with a `press` outside any use and any row of a `for`, is a
/// row of `swipe_controls`: its object, the handler of its `tap`, each
/// side of a view `if` above it, and its `disabled` (never, always for a
/// fixed `disabled=true`, or the binding its `disabled=` is written to).
/// Oracle: the program as written, read by the plan format's rule for
/// the table.
#[test]
fn a_swipes_controls_are_rows_with_their_sides_and_disabled() {
    let (plan, names) = compile_with_names(&[("main.pr", SWIPE_CONTROLS)], "main", &HEADER).unwrap_or_else(|refusals| panic!("{refusals:#?}"));
    let t = plan.tables();
    let named = |name: &str| {
        (0..t.components.len()).map(|at| ComponentId(u32::try_from(at).unwrap())).find(|one| t.string(t.components[one.0 as usize].name) == Some(name)).expect(name)
    };
    let (sheet, page) = (named("Sheet"), named("Page"));
    let rows: Vec<(ComponentId, &str)> = t.swipe_controls.iter().map(|row| (row.component, t.string(row.id).unwrap())).collect();
    // `Page`'s `close` is inside a use and a row of a `for`; `Terms`'s has
    // no `press`; `Inner` is no row's component: none is a row.
    assert_eq!(rows, [(sheet, "close"), (sheet, "back"), (page, "back")], "{:#?}", t.swipe_controls);
    let tap = |row: &primer_plan::SwipeControlRow| {
        let handler = &t.handlers[row.handler.0 as usize];
        assert_eq!((handler.component, handler.object, t.string(handler.event)), (row.component, row.object, Some("tap")), "{row:?}");
    };
    let if_of = |component: ComponentId| {
        let regions = t.regions_of(component).expect("its regions");
        let at = regions.iter().position(|region| region.kind == RegionKind::If).expect("an `if`");
        primer_plan::RegionId(t.components[component.0 as usize].regions.start + u32::try_from(at).unwrap())
    };
    let sides = |at: usize| t.swipe_sides_of(primer_plan::SwipeControlId(u32::try_from(at).unwrap())).unwrap().iter().map(|side| (side.region, side.arm)).collect::<Vec<_>>();

    // Under the `if`'s else, disabled by the prop it is handed.
    let close = &t.swipe_controls[0];
    assert_eq!(close.object, names.object(sheet, "close").unwrap());
    tap(close);
    assert_eq!(sides(0), [(if_of(sheet), 1)]);
    let primer_plan::SwipeDisabled::Bound(binding) = close.disabled else { panic!("{close:?}") };
    let binding = &t.bindings[binding.0 as usize];
    assert_eq!((binding.component, binding.object, t.string(binding.key)), (sheet, close.object, Some("disabled")));

    // On no side of an `if`, written `disabled=true`.
    let back = &t.swipe_controls[1];
    assert_eq!(back.object, names.object(sheet, "back").unwrap());
    tap(back);
    assert_eq!(sides(1), []);
    assert_eq!(back.disabled, primer_plan::SwipeDisabled::Always);

    // Under the `if`'s first side, with no `disabled=`.
    let back = &t.swipe_controls[2];
    assert_eq!(back.object, names.object(page, "back").unwrap());
    tap(back);
    assert_eq!(sides(2), [(if_of(page), 0)]);
    assert_eq!(back.disabled, primer_plan::SwipeDisabled::Never);
}

/// Each fact that answers a count read in the root says what the read
/// asks: the library that declares the source, its name, its
/// parameters, and what the read gives each by position, `none` for a
/// span left out and the length of time as written for one given. Each
/// row's name, type and start are what they were.
#[test]
fn a_fact_that_answers_a_call_says_what_it_asks() {
    let source = "\
use count from \"nuxie/person\"

event client started()

component App
  resource shown = count(\"offer_shown\")
  resource closed = count(\"offer_closed\", within=7d)
  on started
    leave
  action leave
    if shown < 3 and closed < 1
      exit
";
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    let row = |name: &str| {
        t.facts.iter().find(|row| t.string(row.name) == Some(name)).unwrap_or_else(|| panic!("no fact {name}\n{}", plan.dump()))
    };
    let call = |name: &str| {
        let call = row(name).call.unwrap_or_else(|| panic!("{name} answers no call\n{}", plan.dump()));
        let params: Vec<&str> = t.fields_of(call.params).unwrap().iter().map(|field| t.string(field.name).unwrap()).collect();
        (t.string(call.library).unwrap(), t.string(call.function).unwrap(), params, t.leading(call.arguments).unwrap().to_vec())
    };
    assert_eq!(
        call("count(\"offer_shown\")"),
        ("nuxie/person", "count", vec!["event", "within"], vec![Value::text("offer_shown"), Value::None])
    );
    assert_eq!(
        call("count(\"offer_closed\", 7d)"),
        ("nuxie/person", "count", vec!["event", "within"], vec![Value::text("offer_closed"), Value::Duration(7 * 86_400_000)])
    );
}

/// The rows the host functions `when` (a `moment?` the client answered)
/// and `year` (a `number` the server answered), which took no
/// parameters and had no body, made before that form was removed, the
/// handed-in resources of their sides make now: a resource
/// the client hands in, of type `moment?`, that the host sets and each
/// holder keeps its own of; and a fact of type `number` that starts at
/// `0`, held by no holder.
///
/// Two things differ from that plan, and only these: the row is named
/// `when` and `year`, where the call's row was named `when()` and
/// `year()`; and the server's fact names no call, where the function's
/// named itself in the program's own file (`main.pr`, `year`), which no
/// host of a program's own file ever answered by.
#[test]
fn a_handed_in_resource_makes_the_row_a_host_function_with_no_parameters_made() {
    let source = "resource when: option<moment>  needs client
resource year: number  needs server

event client started()

component App
  derive seen = when
  derive next_year = year + 1
  on started
    leave
  action leave
    if next_year > 1 and seen != none
      exit
";
    let plan = plan_of(&[("main.pr", source)]);
    let t = plan.tables();
    let [when] = t.resources.as_slice() else { panic!("{}", plan.dump()) };
    assert_eq!(t.string(when.name), Some("when"));
    assert!(matches!(t.type_kind(when.ty), Some(TypeKind::Optional(inner)) if t.type_kind(*inner) == Some(&TypeKind::Moment)));
    assert_eq!((when.from, when.host_sets, when.holder), (Place::Client, true, true));
    let [year] = t.facts.as_slice() else { panic!("{}", plan.dump()) };
    assert_eq!(t.string(year.name), Some("year"));
    assert_eq!(t.type_kind(year.ty), Some(&TypeKind::Number));
    assert_eq!(t.data[year.start.0 as usize], Value::number(0.0).unwrap());
    assert!(!year.holder);
    assert!(year.call.is_none());
}

/// What a body does, instruction by instruction, a constant given as the
/// value it pushes: two bodies of one plan that do the same compare equal.
fn written(t: &Tables, code: primer_plan::Code) -> Vec<String> {
    t.body(code)
        .unwrap()
        .iter()
        .map(|instr| match instr {
            Instr::Const(data) => format!("{:?}", t.data[data.0 as usize]),
            other => format!("{other:?}"),
        })
        .collect()
}

/// The task named `name`'s row in `t`.
fn task_named<'t>(t: &'t Tables, name: &str) -> &'t primer_plan::TaskRow {
    t.tasks.iter().find(|task| t.string(task.name) == Some(name)).unwrap_or_else(|| panic!("no task {name}"))
}

/// A program with the lines `top` before its component, the states
/// `states`, and a task `t` armed while `when` holds. With `waits`, a
/// second task `probe` armed while that holds, whose `when` is what `t`
/// should wait on.
fn waiting_program(top: &str, states: &str, when: &str, waits: Option<&str>) -> String {
    let probe = waits.map_or(String::new(), |waits| format!("  task probe  when {waits}\n    change(arm)\n"));
    format!(
        "{top}\nevent client started()\n\ncomponent App\n{states}  on started\n    arm\n  action arm\n    ready = true\n  task t  when {when}\n    change(arm)\n{probe}"
    )
}

/// `t`'s waiting condition in the program [`waiting_program`] writes: the
/// same body as `probe`'s `when`, or none for a standing task.
fn waits_as(top: &str, states: &str, when: &str, waits: Option<&str>) {
    let source = waiting_program(top, states, when, waits);
    // The checked program is whole, its waiting condition reading no fact
    // outside `since`: the compiler's rule, which the loader leaves to it.
    support::clean(&[("main.pr", &source)], "main");
    let plan = plan_of(&[("main.pr", &source)]);
    let t = plan.tables();
    let found = task_named(t, "t").waits;
    match waits {
        Some(_) => {
            let found = found.unwrap_or_else(|| panic!("`{when}` is standing\n{}", plan.dump()));
            assert_eq!(written(t, found), written(t, task_named(t, "probe").when), "`{when}`\n{source}\n{}", plan.dump());
        }
        None => assert_eq!(found, None, "`{when}` waits\n{}", plan.dump()),
    }
}

const READY: &str = "  state ready = false\n";

/// The four programs of UNIV-7067: each task waits on what its program
/// switched on, what it waits for given the answer that helps. A fact
/// read as it is (`here`, a resource's boolean field) is a fact part.
#[test]
fn a_task_waits_on_what_its_program_switched_on() {
    waits_as("use app from \"nux/app\"\n", READY, "ready and app.open", Some("ready"));
    waits_as("use app from \"nux/app\"\n", "  state ready = false\n  state came_back = false\n", "came_back and app.open", Some("came_back"));
    let waiting = "  state ready = false\n  state waiting = false\n";
    waits_as("use app, device from \"nux/app\"\n", waiting, "waiting and app.open and device.onLine", Some("waiting"));
}

/// A task whose `when` could come true with every slot at its starting
/// value is standing, and has no waiting condition: a fact alone can make
/// it true, or the state it reads starts where it helps.
#[test]
fn a_task_that_could_run_from_the_start_is_standing() {
    waits_as("use app, device from \"nux/app\"\n", READY, "device.onLine and app.open", None);
    waits_as("use app from \"nux/app\"\n", READY, "app.open", None);
    let thanked = "  state ready = false\n  state thanked = false\n";
    waits_as("use app, device from \"nux/app\"\n", thanked, "not thanked and device.onLine and app.open", None);
    // An `or`: the fact alone can make it true.
    waits_as("use app from \"nux/app\"\n", "  state ready = false\n  state a = false\n", "a or app.open", None);
    // State that starts true, read alone.
    waits_as("", "  state ready = false\n  state waiting = true\n", "waiting", None);
    // A `match` over a host fact whose cases can be true at start is
    // standing; one gated on a state that starts false waits on that state.
    waits_as(
        "use last_seen from \"nuxie/person\"\nresource started_at: moment  needs server\n",
        READY,
        "match last_seen { case some(t) => since(t) >= 3d, case none => since(started_at) >= 3d }",
        None,
    );
    waits_as(
        "use last_seen from \"nuxie/person\"\nuse app from \"nux/app\"\n",
        READY,
        "match last_seen { case some(t) => since(t) >= 3d, case none => app.open }",
        None,
    );
    waits_as(
        "use last_seen from \"nuxie/person\"\n",
        READY,
        "match last_seen { case some(t) => ready, case none => true }",
        None,
    );
    waits_as(
        "use last_seen from \"nuxie/person\"\n",
        READY,
        "match last_seen { case some(t) => since(t) >= 3d and ready, case none => false }",
        Some("match last_seen { case some(t) => since(t) >= 3d and ready, case none => false }"),
    );
}

/// `not` turns round the answer that helps: `ready and not app.open` waits on
/// `ready`, `app.open` taken false. A comparison with `false` written out is
/// read the same way; a comparison of a fact with state is a fact part as
/// a whole; an `if` over state carries the answer into its branches.
#[test]
fn the_answer_that_helps_follows_each_not() {
    waits_as("use app from \"nux/app\"\n", READY, "ready and not app.open", Some("ready"));
    waits_as("use app from \"nux/app\"\n", READY, "ready and not (not app.open)", Some("ready"));
    waits_as("use app from \"nux/app\"\n", READY, "ready and app.open == false", Some("ready"));
    waits_as("use app from \"nux/app\"\n", READY, "not (ready or app.open)", None);
    waits_as("use app from \"nux/app\"\n", "  state ready = false\n  state gone = true\n", "ready and not (gone and app.open)", Some("ready"));
    waits_as("resource paid: option<boolean>  needs server\n", READY, "ready and (paid == some(true)) == ready", Some("ready"));
    waits_as("use app from \"nux/app\"\n", READY, "(ready ? app.open : false)", Some("(ready ? true : false)"));
}

/// A clock part is kept as written, whatever `since` is handed: of a
/// stored moment, of a resource, and through `away`, a derive over
/// `since(last_seen)`.
#[test]
fn a_clock_part_is_kept_as_written() {
    let made = "  state ready = false\n  state made: option<moment> = none\n";
    waits_as(
        "use app from \"nux/app\"\n",
        made,
        "ready and app.open and (match made { case some(made) => since(made), case none => 0s }) < 1d",
        Some("ready and (match made { case some(made) => since(made), case none => 0s }) < 1d"),
    );
    let seen = "resource seen_at: moment  needs server\n";
    waits_as(seen, READY, "ready and since(seen_at) < 2h", Some("ready and since(seen_at) < 2h"));
    let finished = "  state ready = false\n  state finished = false\n";
    waits_as("use away from \"nuxie/person\"\n", finished, "finished and away >= 3d", Some("finished and away >= 3d"));
    // A clock part alone is open with every slot at its start.
    waits_as(seen, READY, "since(seen_at) < 2h", None);
}

/// `away >= 3d` never closes: `away` is `match last_seen { case
/// some(last_seen) => since(last_seen), case none => 0s }`, a clock part, so the waiting condition reads it as `when` does, the same body.
/// The step reads that comparison as false until the moment it turns,
/// which it gives as its horizon, and true from then on, since `since`
/// only grows. So the task still waits while `finished` holds.
#[test]
fn away_is_a_clock_part_that_once_true_stays_true() {
    let finished = "  state ready = false\n  state finished = false\n";
    let source = waiting_program("use away from \"nuxie/person\"\n", finished, "finished and away >= 3d", None);
    let plan = plan_of(&[("main.pr", &source)]);
    let t = plan.tables();
    let row = task_named(t, "t");
    let waits = row.waits.unwrap_or_else(|| panic!("standing\n{}", plan.dump()));
    assert_eq!(written(t, waits), written(t, row.when));
    let body = t.body(waits).unwrap();
    let Some(Instr::Derive(away)) = body.iter().find(|instr| matches!(instr, Instr::Derive(_))) else { panic!("{}", plan.dump()) };
    assert!(body.contains(&Instr::GreaterOrEqual), "{}", plan.dump());
    let derive = t.body(t.derives[away.0 as usize].body).unwrap();
    assert!(derive.contains(&Instr::Since), "{}", plan.dump());
}

const FINISHED: &str = "  state ready = false\n  state finished = false\n";

/// `nuxie/person`'s `last_seen` and `away` as the library writes them,
/// with `away` taking `last_seen` apart with `match`.
const PERSON_MATCH: &str =
    "resource last_seen: option<moment>  needs server\nderive away = match last_seen { case some(last_seen) => since(last_seen), case none => 0s }\n";

/// The plan of [`waiting_program`] with `when` and the states
/// [`FINISHED`], reading `away` from `person`, a file of the program, or
/// with none from `nuxie/person`. The program checks clean.
fn person_plan(person: Option<&str>, when: &str) -> Plan {
    let top = if person.is_some() { "use away from \"person\"\n" } else { "use away from \"nuxie/person\"\n" };
    let source = waiting_program(top, FINISHED, when, None);
    let mut files = vec![("main.pr", source.as_str())];
    files.extend(person.map(|person| ("person.pr", person)));
    support::clean(&files, "main");
    plan_of(&files)
}

/// `away` written with `match`, as the library writes it, is a clock
/// part: the library's `away` and the same lines written in a file of the
/// program wait alike. Alone, `away >= 3d` is standing; beside `finished`
/// the task waits on its `when` as written, which reads the derive, and
/// the derive reads `since`; and the server judges it at rest.
#[test]
fn away_written_with_match_is_a_clock_part() {
    for when in ["finished and away >= 3d", "away >= 3d"] {
        let plans = [person_plan(None, when), person_plan(Some(PERSON_MATCH), when)];
        let found: Vec<_> = plans
            .iter()
            .map(|plan| {
                let t = plan.tables();
                let row = task_named(t, "t");
                (row.waits.map(|waits| written(t, waits)), written(t, row.when), starting_sides(plan))
            })
            .collect();
        let [library, matched] = found.as_slice() else { panic!("two plans") };
        assert_eq!(matched, library, "`{when}`\n{}", plans[1].dump());
        assert_eq!(library.2, [("t".to_owned(), Some((On::Rest(None), Place::Server)))]);
        let (waits, written_when, _) = matched;
        match when {
            "away >= 3d" => assert_eq!(*waits, None, "standing\n{}", plans[1].dump()),
            _ => assert_eq!(waits.as_ref(), Some(written_when), "{}", plans[1].dump()),
        }
    }
    let plan = person_plan(Some(PERSON_MATCH), "finished and away >= 3d");
    let t = plan.tables();
    let body = t.body(task_named(t, "t").waits.unwrap()).unwrap();
    let Some(Instr::Derive(away)) = body.iter().find(|instr| matches!(instr, Instr::Derive(_))) else { panic!("{}", plan.dump()) };
    assert!(body.contains(&Instr::GreaterOrEqual), "{}", plan.dump());
    let derive = t.body(t.derives[away.0 as usize].body).unwrap();
    assert!(derive.contains(&Instr::Since), "{}", plan.dump());
}

/// How a task's waiting condition reads its `when`: as written, every
/// part a clock or state part, or changed, a part that reads a fact as it
/// is given the answer that helps, or a call part wrapped in `pending`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Waits {
    AsWritten,
    Changed,
}

/// Task `t`'s waiting condition in [`waiting_program`], checked clean:
/// what it does, and how it reads `when`. Never standing here: `when`
/// reads `finished`, false at the start.
fn waits_of(top: &str, states: &str, when: &str) -> (Vec<String>, Waits) {
    let source = waiting_program(top, states, when, None);
    support::clean(&[("main.pr", &source)], "main");
    let plan = plan_of(&[("main.pr", &source)]);
    let t = plan.tables();
    let row = task_named(t, "t");
    let waits = written(t, row.waits.unwrap_or_else(|| panic!("`{when}` is standing\n{}", plan.dump())));
    let read = if waits == written(t, row.when) { Waits::AsWritten } else { Waits::Changed };
    (waits, read)
}

/// One program taken apart with `match`, and, where the language has one,
/// the same program with its parts written as a comparison with `none`.
struct TwoWays<'a> {
    name: &'a str,
    /// How the waiting condition reads `when`.
    waits: Waits,
    /// The program written with a comparison with `none`, whose waiting
    /// condition does the same, instruction for instruction: where `when`
    /// reads the `match` only through a derive, or the part holding it is
    /// changed whole.
    compared: Option<(&'a str, &'a str, &'a str)>,
    matched: (&'a str, &'a str, &'a str),
}

/// A `match` reads what it matched where its case names are read.
/// `since(t)` in `case some(t)` is a clock part, kept as written; a `case
/// some(t)` that never reads `t` reads whether the value is there, and a
/// case that reads `t` outside `since` reads it as it is, so either is a
/// fact part. So in a task's `when`, in a derive it reads, nested, and in
/// a resource's `when`, which only the resource's call part reads. Where
/// the same `when` can be written comparing with `none`, that program is
/// the oracle, instruction for instruction.
#[test]
fn a_match_reads_what_it_matched_where_its_case_names_are_read() {
    let seen_option = "resource last_seen: option<moment>  needs server\n";
    let two_option = "resource last_seen: option<moment>  needs server\nresource first_seen: option<moment>  needs server\n";
    let made_option = format!("{FINISHED}  state made: option<moment> = none\n");
    let visit_option = "shape Visit\n  at: option<moment>\nresource visit: option<Visit>  needs server\n";
    let late_match = format!("{FINISHED}  derive late = match last_seen {{ case some(l) => since(l), case none => 0s }}\n");
    let there = format!("{FINISHED}  derive there = last_seen != none ? 1d : 0s\n");
    let there_match = format!("{FINISHED}  derive there = match last_seen {{ case some(l) => 1d, case none => 0s }}\n");
    let ask = "shape Availability\n  taken: boolean\nsource check_username(name: string): Availability  needs server\n";
    let asks_option = format!("{ask}{seen_option}");
    let asked_match = format!(
        "{FINISHED}  resource taken = check_username(name=\"ada\")  when (match last_seen {{ case some(l) => since(l), case none => 0s }}) >= 3d\n"
    );
    let rows = [
        TwoWays {
            name: "since of the case name, in a task's when",
            waits: Waits::AsWritten,
            compared: None,
            matched: (seen_option, FINISHED, "finished and (match last_seen { case some(l) => since(l), case none => 0s }) >= 3d"),
        },
        TwoWays {
            name: "since of the case name, in a derive",
            waits: Waits::AsWritten,
            compared: None,
            matched: (seen_option, &late_match, "finished and late >= 3d"),
        },
        TwoWays {
            name: "a case that never reads its name, in a task's when",
            waits: Waits::Changed,
            compared: Some((seen_option, FINISHED, "finished and (last_seen != none ? 1d : 0s) >= 3d")),
            matched: (seen_option, FINISHED, "finished and (match last_seen { case some(l) => 1d, case none => 0s }) >= 3d"),
        },
        TwoWays {
            name: "a case that never reads its name, in a derive",
            waits: Waits::Changed,
            compared: Some((seen_option, &there, "finished and there >= 3d")),
            matched: (seen_option, &there_match, "finished and there >= 3d"),
        },
        TwoWays {
            name: "the case name in since and read as it is",
            waits: Waits::Changed,
            compared: None,
            matched: (
                seen_option,
                &made_option,
                "finished and (match last_seen { case some(l) => (some(l) == made ? 0s : since(l)), case none => 0s }) >= 3d",
            ),
        },
        TwoWays {
            name: "nested, the inner matching a field of the outer case name",
            waits: Waits::AsWritten,
            compared: None,
            matched: (
                visit_option,
                FINISHED,
                "finished and (match visit { case some(v) => match v.at { case some(a) => since(a), case none => 0s }, case none => 0s }) >= 3d",
            ),
        },
        TwoWays {
            name: "nested, the inner case never reading its name",
            waits: Waits::Changed,
            compared: None,
            matched: (
                two_option,
                FINISHED,
                "finished and (match last_seen { case some(l) => match first_seen { case some(f) => since(l), case none => 0s }, case none => 0s }) >= 3d",
            ),
        },
        TwoWays {
            name: "in a resource's when",
            waits: Waits::Changed,
            compared: None,
            matched: (&asks_option, &asked_match, "finished and taken.taken"),
        },
    ];
    for row in rows {
        let (top, states, when) = row.matched;
        let matched = waits_of(top, states, when);
        assert_eq!(matched.1, row.waits, "{}", row.name);
        if let Some((top, states, when)) = row.compared {
            let compared = waits_of(top, states, when);
            assert_eq!(compared, matched, "{}: the oracle", row.name);
        }
    }
}

/// A program's lines before its component for the call parts: a send and
/// a source it asks.
const CALLS: &str = "shape Checked\n  days: number\nsend check(code: string): Checked  needs client\n\nshape Availability\n  taken: boolean\nsource check_username(name: string): Availability  needs server\n";

/// The states for the call parts: a mutation `checked` an action sends
/// into, and a resource `taken` the root asks.
const CALL_STATES: &str = "  state ready = false\n  state redeeming = false\n  mutation checked: Checked\n  resource taken = check_username(name=\"ada\")\n  action submit\n    send checked = check(\"x\")\n";

/// A part that reads a call's answer has none while the call is out, so
/// it is the answer that helps while a send into the mutation is out or
/// waits its turn, or the resource's ask is out, and the part as written
/// once the answer is in. Nothing is out at the start, so the part has its
/// own answer there: `checked != none` is false then, and the task is not
/// standing.
#[test]
fn a_part_that_reads_a_call_waits_while_the_call_is_out() {
    let thank = "(pending(checked) ? true : checked != none)";
    waits_as(CALLS, CALL_STATES, "checked != none", Some(thank));
    waits_as(CALLS, CALL_STATES, "redeeming and checked != none", Some(&format!("redeeming and {thank}")));
    waits_as(CALLS, CALL_STATES, "taken.taken", Some("(pending(taken) ? true : taken.taken)"));
    // A part that reads two calls is open while either is out.
    waits_as(
        CALLS,
        CALL_STATES,
        "failed(checked) != taken.taken",
        Some("(pending(checked) or pending(taken) ? true : failed(checked) != taken.taken)"),
    );
    // As written, `failed(checked)` is false at the start and `taken.taken`
    // is `taken`'s empty value before any answer, false: so their
    // comparison is true then, and the task is standing.
    waits_as(CALLS, CALL_STATES, "failed(checked) == taken.taken", None);
    // A part that reads a fact as well is a fact part, replaced whole.
    let fact = format!("resource paid: option<boolean>  needs server\n{CALLS}");
    waits_as(&fact, CALL_STATES, "ready and (paid == some(true)) == (checked != none)", Some("ready"));
    // `checked == none` is true at the start, so the task is standing.
    waits_as(CALLS, CALL_STATES, "checked == none", None);
}

/// The answer that helps follows each `not` into a call part too.
/// `pending(checked)` comes true while a send is out, so it waits on that
/// with `true` given while it is. `not pending(checked)` comes true once
/// the send is in, so while it is out the part is given `false`, and `not`
/// makes that `true`. With nothing out at the start that `when` is true
/// then, so the task is standing; beside `ready`, it waits.
#[test]
fn the_answer_that_helps_a_call_part_follows_each_not() {
    waits_as(CALLS, CALL_STATES, "pending(checked)", Some("(pending(checked) ? true : pending(checked))"));
    waits_as(CALLS, CALL_STATES, "not pending(checked)", None);
    waits_as(
        CALLS,
        CALL_STATES,
        "ready and not pending(checked)",
        Some("ready and not (pending(checked) ? false : pending(checked))"),
    );
}

/// Derives that share what they read are worked out once each for the
/// start: `d24` reads `d23` twice, and so on down to `d0 = ready`, which
/// is false at the start. The program checks within its work, and the task
/// waits on `d24` as written, as it would with each derive written once.
#[test]
fn shared_derives_are_worked_out_once_for_the_start() {
    let mut states = String::from("  state ready = false\n  derive d0 = ready\n");
    for n in 1..=24 {
        states.push_str(&format!("  derive d{n} = d{} and d{}\n", n - 1, n - 1));
    }
    waits_as("", &states, "d24", Some("d24"));
    waits_as("", "  state ready = false\n  derive d0 = ready\n  derive d1 = d0\n", "d1", Some("d1"));
}

/// A derive outside any component is followed for the start as one inside
/// is: `away`, which takes `last_seen` apart with `match` and reads
/// `since` of it, is a clock part alone, so `when
/// away >= 3d` is standing, and beside `finished`, false at the start, it
/// still waits. `derive always = true` is true at the start. One that reads
/// a fact as it is is a fact part, given the answer that helps.
#[test]
fn a_derive_outside_any_component_is_followed_for_the_start() {
    let person = "use away from \"nuxie/person\"\n";
    waits_as(person, READY, "away >= 3d", None);
    let finished = "  state ready = false\n  state finished = false\n";
    waits_as(person, finished, "finished and away >= 3d", Some("finished and away >= 3d"));
    waits_as("derive always = true\n", READY, "always", None);
    waits_as("derive always = true\n", READY, "ready and always", Some("ready and always"));
    let pro = "resource paid: option<boolean>  needs server\nderive pro = paid == some(true)\n";
    waits_as(pro, READY, "ready and pro", Some("ready"));
    waits_as(pro, READY, "pro", None);
}

/// A call part is judged as written for whether a task is standing,
/// without the `pending` that its waiting condition adds. The root asks
/// `taken` from the start, so it is owed then, and `pending(taken)` is
/// true; but `taken.taken` as written has no answer at the start, so the
/// task waits, on the condition with `pending`.
#[test]
fn a_read_asked_from_the_start_is_judged_as_written() {
    waits_as(CALLS, CALL_STATES, "taken.taken", Some("(pending(taken) ? true : taken.taken)"));
    waits_as(CALLS, CALL_STATES, "not pending(checked)", None);
}

/// A read whose arguments read a fact is not known at the start, so
/// whatever a part reads of it trips there: `not taken.taken` is judged
/// no more true at the start than `taken.taken`, and the task waits.
#[test]
fn a_read_whose_arguments_read_a_fact_is_not_known_at_the_start() {
    let top = format!("use device from \"nux/app\"\n{CALLS}source server check_pro(pro: boolean): Availability\n");
    let states = "  state ready = false\n  resource taken = check_pro(pro=device.onLine)\n";
    waits_as(&top, states, "not taken.taken", Some("not (pending(taken) ? false : taken.taken)"));
    waits_as(&top, states, "taken.taken", Some("(pending(taken) ? true : taken.taken)"));
}

/// Each derive is judged on its own at the start, wherever it is declared:
/// `done`, `step == 0`, is true at the start whether a clock derive or a
/// fact derive comes before or after it. A program holding a derive that
/// cannot be worked out at the start is refused, as a phone refuses it
/// ([`compiled_as_a_phone_opens`]), wherever that derive is declared.
#[test]
fn each_derive_is_judged_at_the_start_whatever_comes_before_it() {
    let step = "  state ready = false\n  state step = 0\n";
    let done = "  derive done = step == 0\n";
    let late = "  state made: option<moment> = none\n  derive late = (match made { case some(made) => since(made), case none => 0s }) > 1d\n";
    let person = "use away from \"nuxie/person\"\n";
    let pro = "use device from \"nux/app\"\nderive pro = device.onLine\n";
    for top in [person, pro] {
        waits_as(top, &format!("{step}{done}"), "done", None);
    }
    waits_as("", &format!("{step}{late}{done}"), "done", None);
    waits_as("", &format!("{step}{done}{late}"), "done", None);
    let big = doubling(DOUBLED_PAST_THE_LARGEST);
    for states in [format!("{step}{big}{done}"), format!("{step}{done}{big}")] {
        compiled_as_a_phone_opens(DOUBLED_PAST_THE_LARGEST, &states, "done", None);
    }
    let both = format!("  derive both = d{DOUBLED_PAST_THE_LARGEST} == \"\" or done\n");
    for states in [format!("{step}{big}{done}{both}"), format!("{step}{done}{both}{big}")] {
        compiled_as_a_phone_opens(DOUBLED_PAST_THE_LARGEST, &states, "both", Some("both"));
    }
}

/// The machine judges a task standing with its own evaluator, so what it
/// works out at the start is what the device works out. Two equal large
/// numbers squared both saturate to the largest number, so their
/// difference is 0 and the task waits.
#[test]
fn the_start_is_worked_out_as_the_machine_works_it_out() {
    let large = format!("1{}", "0".repeat(200));
    let states = format!("  state ready = false\n  state a = {large}\n  state b = {large}\n");
    waits_as("", &states, "a * a - b * b != 0", Some("a * a - b * b != 0"));
}

/// Whatever the machine knows at the start can make a task standing: a
/// list, a field of a shape, and a `match`, each at its starting value.
#[test]
fn a_list_a_field_and_a_match_at_their_start_can_make_a_task_standing() {
    waits_as("", "  state ready = false\n  state names: string[] = []\n", "names == []", None);
    waits_as("", "  state ready = false\n  state names: string[] = []\n", "ready and names == []", Some("ready and names == []"));
    let flags = "shape Flags\n  on: boolean\n";
    let states = "  state ready = false\n  state flags = Flags(on=true)\n";
    waits_as(flags, states, "flags.on", None);
    waits_as(flags, "  state ready = false\n  state flags = Flags(on=false)\n", "flags.on", Some("flags.on"));
}

/// A task whose condition reads a derive that cannot be worked out at the
/// start: `d30` doubles a text thirty times, past the largest value. A
/// phone refuses the program when it opens it, as admission works its
/// derives out over a new record, so the compiler refuses it too, with
/// `limit.plan`. A chain short enough to be worked out builds, and its
/// task waits on its condition.
#[test]
fn a_condition_that_trips_at_the_start_is_refused() {
    for links in [FIRST_PAST_THE_LARGEST as usize - 1, DOUBLED_PAST_THE_LARGEST] {
        let states = format!("  state ready = false\n{}", doubling(links));
        let when = format!("d{links} == \"\"");
        compiled_as_a_phone_opens(links, &states, &when, Some(&when));
    }
}

/// A derive outside any component that cannot be worked out at the start
/// is refused at its name, in the file that declares it, as a phone
/// refuses the same chain; its fix keeps it in a state of the component
/// instead, as no state is declared outside one.
#[test]
fn a_derive_outside_a_component_that_cannot_start_is_refused_at_it() {
    let past = FIRST_PAST_THE_LARGEST as usize;
    assert!(doubling_on_a_phone(past).is_err(), "a phone refuses the chain");
    let chain: String = doubling(past).lines().map(|line| format!("{}\n", line.trim_start())).collect();
    let main = "use d16 from \"chain\"\n\nevent client started()\n\ncomponent App\n  derive shown = d16\n  on started\n    leave\n  action leave\n    exit\n";
    let refusals = compile(&[("main.pr", main), ("chain.pr", &chain)], "main", &HEADER).expect_err("refused as a phone refuses it").refusals;
    let ids: Vec<&str> = refusals.iter().map(|refusal| refusal.id).collect();
    assert_eq!(ids, ["limit.plan"], "{refusals:#?}");
    let refusal = &refusals[0];
    assert_eq!((refusal.file.as_str(), refusal.at.start), ("chain", written_at(&chain, "derive d16 = ", "d16")));
    assert_eq!(
        refusal.message,
        "`d16` cannot be worked out when the Experience starts: working it out from the values the Experience starts with passes one of the machine's limits. The most common cause is a value that grows too large (65,535 bytes of text at most)"
    );
    assert_eq!(
        refusal.fix,
        "Make `d16` smaller at the start: build it from fewer or shorter values, or keep it in a state of the component instead, one that starts small and grows when the Experience needs it."
    );
}

/// Where `name` is written in `source`, on the one line that starts with
/// `line`: its line and column, each from one.
fn written_at(source: &str, line: &str, name: &str) -> Pos {
    let found: Vec<(usize, &str)> = source.lines().enumerate().filter(|(_, text)| text.starts_with(line)).collect();
    assert_eq!(found.len(), 1, "`{line}` starts one line of:\n{source}");
    let (index, text) = found[0];
    let column = text.find(name).expect("the line names it");
    Pos::new(u32::try_from(index + 1).unwrap(), u32::try_from(column + 1).unwrap())
}

/// How many times [`doubling`] doubles its text in the programs above:
/// thirty, past the largest value.
const DOUBLED_PAST_THE_LARGEST: usize = 30;

/// The derive of [`doubling`] a phone first cannot work out at the start:
/// `d16` is 65,536 characters, past the largest value.
const FIRST_PAST_THE_LARGEST: u32 = 16;

/// Derives that double a text `links` times: `d0` is `"x"` and each next
/// derive is the one before written twice, so `d{n}` is 2^n characters.
fn doubling(links: usize) -> String {
    let mut chain = String::from("  derive d0 = \"x\"\n");
    for n in 1..=links {
        chain.push_str(&format!("  derive d{n} = `${{d{}}}${{d{}}}`\n", n - 1, n - 1));
    }
    chain
}

/// The derives of [`doubling`] written with the plan builder, alone in a
/// plan, and opened as a phone opens a plan and its views
/// ([`Session::open`]): whether a phone takes the chain, or why not.
fn doubling_on_a_phone(links: usize) -> Result<(), Refused> {
    let mut b = Builder::new("app", "x", 1);
    b.needs_server(false);
    let text = b.text();
    let mut before = b.derive("d0", text, |e| {
        e.text("x");
    });
    for n in 1..=links {
        let last = before;
        before = b.derive(&format!("d{n}"), text, |e| {
            e.derive(last).derive(last).concat();
        });
    }
    let tables = b.finish();
    let plan = encode_plan(&tables).expect("the chain's plan is written");
    // The tables alone load: what a phone refuses is what admission finds.
    let _loaded = Plan::load(tables, &Provides::nothing()).expect("the chain's tables load");
    Session::open(&plan).map(|_| ())
}

/// A phone takes a text doubled fifteen times, and refuses one doubled
/// sixteen times at `d16`, which cannot be worked out over a new record.
#[test]
fn a_phone_refuses_a_text_doubled_past_the_largest_value() {
    let fits = FIRST_PAST_THE_LARGEST as usize - 1;
    assert_eq!(doubling_on_a_phone(fits), Ok(()));
    let past = FIRST_PAST_THE_LARGEST as usize;
    let Err(Refused::Load(LoadError::Malformed(Malformed { table, row, problem, .. }))) = doubling_on_a_phone(past) else {
        panic!("{:?}", doubling_on_a_phone(past));
    };
    assert_eq!((table, row, problem), (Table::Derives, FIRST_PAST_THE_LARGEST, Problem::StartTrips));
}

/// A program of [`waiting_program`] holding the derives of
/// [`doubling`]`(links)`, compiled as a phone opens that chain, the
/// oracle: where a phone refuses the chain ([`doubling_on_a_phone`]), the
/// compiler refuses the program with `limit.plan` and nothing else, at the
/// name of the first derive past the largest value as the source writes
/// it, naming it; where a phone takes it, the program builds and its task
/// waits as [`waits_as`] says.
fn compiled_as_a_phone_opens(links: usize, states: &str, when: &str, waits: Option<&str>) {
    match doubling_on_a_phone(links) {
        Ok(()) => waits_as("", states, when, waits),
        Err(phone) => {
            assert!(
                matches!(&phone, Refused::Load(LoadError::Malformed(Malformed { problem: Problem::StartTrips, .. }))),
                "a phone refuses the chain as it cannot start: {phone:?}"
            );
            let source = waiting_program("", states, when, waits);
            let refusals = compile(&[("main.pr", &source)], "main", &HEADER).expect_err("refused as a phone refuses it").refusals;
            let ids: Vec<&str> = refusals.iter().map(|refusal| refusal.id).collect();
            assert_eq!(ids, ["limit.plan"], "{refusals:#?}");
            let refusal = &refusals[0];
            let name = format!("d{FIRST_PAST_THE_LARGEST}");
            assert_eq!((refusal.file.as_str(), refusal.at.start), ("main", written_at(&source, &format!("  derive {name} = "), &name)));
            assert_eq!(
                refusal.message,
                format!(
                    "`{name}` cannot be worked out when the Experience starts: working it out from the values the Experience starts with passes one of the machine's limits. The most common cause is a value that grows too large (65,535 bytes of text at most)"
                )
            );
            assert_eq!(
                refusal.fix,
                format!("Make `{name}` smaller at the start: build it from fewer or shorter values, or keep it in a state that starts small and grows when the Experience needs it.")
            );
        }
    }
}

/// Many derives naming one large text check within the compiler's work,
/// and the task waits on `ready`, false at the start.
#[test]
fn many_derives_of_one_large_text_check_within_the_work() {
    let mut states = format!("  state ready = false\n  state big = \"{}\"\n", "x".repeat(4000));
    let mut parts = Vec::new();
    for n in 0..24 {
        states.push_str(&format!("  derive d{n} = big\n"));
        parts.push(format!("d{n} == big"));
    }
    let when = format!("ready and {}", parts.join(" and "));
    waits_as("", &states, &when, Some(&when));
}

/// `since` of anything is a clock part, so whatever fact its operand reads,
/// a field of a resource, a resource taken apart with `match` or `here`
/// in an `if`, the part is kept, and the plan loads as compiled.
#[test]
fn a_clock_part_over_any_operand_is_kept_and_loads() {
    let profile = "shape Profile\n  created_at: moment\nresource profile: Profile  needs server\n";
    let when = "ready and since(profile.created_at) < 2h";
    waits_as(profile, READY, when, Some(when));
    let maybe = "use app from \"nux/app\"\nshape Profile\n  created_at: option<moment>\nresource profile: Profile  needs server\n";
    let made = "  state ready = false\n  state made: option<moment> = none\n";
    let when = "ready and (match profile.created_at { case some(c) => since(c), case none => match made { case some(m) => since(m), case none => 0s } }) < 2h";
    waits_as(maybe, made, when, Some(when));
    let when = "ready and (match (app.open ? made : profile.created_at) { case some(m) => since(m), case none => 0s }) < 2h";
    waits_as(maybe, made, when, Some(when));
}

/// A `when` that reads no fact is its own waiting condition.
#[test]
fn a_when_that_reads_no_fact_is_its_own_waiting_condition() {
    let source = waiting_program("", READY, "ready", None);
    let plan = plan_of(&[("main.pr", &source)]);
    let t = plan.tables();
    let row = task_named(t, "t");
    assert_eq!(written(t, row.waits.unwrap()), written(t, row.when));
}

/// As [`waiting_program`], with a router `nav` that the root's view lists:
/// the lines `top` before its component, the states `states`, a task `t`
/// armed while `when` holds and, with `waits`, a task `probe` armed while
/// that holds.
fn router_waiting_program(top: &str, states: &str, when: &str, waits: Option<&str>) -> String {
    let probe = waits.map_or(String::new(), |waits| format!("  task probe  when {waits}\n    change(arm)\n"));
    format!(
        "routes nav\n  a \"/a/:id\"\n\n{top}\nevent client started()\n\ncomponent App\n{states}  on started\n    arm\n  action arm\n    ready = true\n  action close\n    nav = back(nav)\n  task t  when {when}\n    change(arm)\n{probe}  view\n    for e in stack(nav) key=e.id\n      Page(close=close)\n\ncomponent Page\n  props\n    close: action\n\n  view\n    column\n      button id=\"close\" press=close\n        text \"Close\"\n"
    )
}

/// As [`waits_as`], over [`router_waiting_program`]. The program compiles
/// and its plan loads; `support::clean` is not asked, since it holds a
/// clean program to core types and a router is not one.
fn router_waits_as(top: &str, states: &str, when: &str, waits: Option<&str>) {
    let source = router_waiting_program(top, states, when, waits);
    let plan = plan_of(&[("main.pr", &source)]);
    let t = plan.tables();
    let found = task_named(t, "t").waits;
    match waits {
        Some(_) => {
            let found = found.unwrap_or_else(|| panic!("`{when}` is standing\n{}", plan.dump()));
            assert_eq!(written(t, found), written(t, task_named(t, "probe").when), "`{when}`\n{source}\n{}", plan.dump());
        }
        None => assert_eq!(found, None, "`{when}` waits\n{}", plan.dump()),
    }
}

/// A router is a value handed on, so what a router call's parts read is
/// what the call reads, for the waiting condition as for every walk: a
/// fact, a clock part and a call's answer read in the router of `depth`
/// are found there as in a number's `if`. Each pair is the router form
/// and the same condition over a number, which is the oracle: the stack
/// starts empty, so `depth(nav)` and `depth(back(nav))` are 0 at the start.
#[test]
fn what_a_router_call_s_parts_read_is_found_for_the_waiting_condition() {
    // A fact part, given the answer that helps.
    let app = "use app from \"nux/app\"\n";
    router_waits_as(app, READY, "ready and depth(app.open ? back(nav) : nav) > 5", Some("ready"));
    router_waits_as(app, READY, "ready and (app.open ? 0 : 1) > 5", Some("ready"));
    // A clock part, given the answer that helps at the start: standing.
    let made = "  state ready = false\n  state made: option<moment> = none\n";
    router_waits_as("", made, "depth((match made { case some(made) => since(made), case none => 0s }) < 1d ? back(nav) : nav) > 5", None);
    router_waits_as("", made, "((match made { case some(made) => since(made), case none => 0s }) < 1d ? 0 : 1) > 5", None);
    // A call part, the answer that helps while the send is out.
    router_waits_as(
        CALLS,
        CALL_STATES,
        "depth(checked != none ? back(nav) : nav) > 5",
        Some("(pending(checked) ? true : depth(checked != none ? back(nav) : nav) > 5)"),
    );
    router_waits_as(
        CALLS,
        CALL_STATES,
        "(checked != none ? 0 : 1) > 5",
        Some("(pending(checked) ? true : (checked != none ? 0 : 1) > 5)"),
    );
}

/// The username fixture: a program with a shape and no rules.
const USERNAME: &[(&str, &str)] = &[("main.pr", include_str!("../fixtures/username/main.pr")), ("app.pr", include_str!("../fixtures/username/app.pr"))];

/// A program with no rule on any shape's field gives, byte for byte, the
/// plan it gave before a field could carry one: the dump kept beside the
/// fixture was written by the compiler on `main` before rules were read,
/// with the location type its router's row names since, the last type made,
/// and the `object_arms` rows saying each side of its `if`s sits beneath
/// its arm.
#[test]
fn a_program_with_no_rules_gives_the_plan_it_gave() {
    let dump = plan_of(USERNAME).dump();
    assert_eq!(dump, include_str!("../fixtures/username/plan.dump"), "\n{dump}");
}

/// The rules-on-a-shape fixture.
const RULES_ON_A_SHAPE: &[(&str, &str)] = &[("main.pr", include_str!("../fixtures/rules-on-a-shape/main.pr"))];

/// The plan of the rules-on-a-shape fixture holds exactly the rules its
/// source writes after each field's type, each on its field, read back
/// from the plan's dump: `goal` required; `email` required and an email;
/// `days` at least 1 and at most 7.
#[test]
fn a_shape_s_rules_are_the_plan_s_rule_rows() {
    let dump = plan_of(RULES_ON_A_SHAPE).dump();
    let strings: std::collections::BTreeMap<String, String> = dump
        .lines()
        .filter_map(|line| line.strip_prefix("string "))
        .filter_map(|rest| rest.split_once(' '))
        .map(|(id, text)| (format!("s{id}"), text.trim_matches('"').to_string()))
        .collect();
    let fields: std::collections::BTreeMap<String, String> = dump
        .lines()
        .filter_map(|line| line.strip_prefix("field "))
        .filter_map(|rest| {
            let mut words = rest.split(' ');
            let id = words.next()?;
            let name = words.find_map(|word| word.strip_prefix("name="))?;
            Some((id.to_string(), strings.get(name)?.clone()))
        })
        .collect();
    let mut rules: Vec<(String, String)> = dump
        .lines()
        .filter_map(|line| line.strip_prefix("rule "))
        .filter_map(|rest| {
            let mut words = rest.split(' ');
            let _row = words.next()?;
            let field = words.next()?.strip_prefix("field=")?;
            // A number is dumped as its value and, after `#`, its bits.
            let rule = words.next()?.split('#').next()?;
            Some((fields.get(field)?.clone(), rule.to_string()))
        })
        .collect();
    rules.sort();
    let mut expected: Vec<(String, String)> =
        [("goal", "required"), ("email", "required"), ("email", "format=email"), ("days", "least=1.0"), ("days", "most=7.0")]
            .iter()
            .map(|(field, rule)| (field.to_string(), rule.to_string()))
            .collect();
    expected.sort();
    assert_eq!(rules, expected, "\n{dump}");
}

/// The extern rows of one declaration whose call states a parameter's
/// shape: each row's parameter names and, for each, the field names of
/// its shape (empty for a value that is not a shape), in the order the
/// compiler made the rows.
fn rows_named(plan: &Plan, name: &str) -> Vec<Vec<(String, Vec<String>)>> {
    let t = plan.tables();
    let names = |shape| -> Vec<String> {
        t.fields_of(shape).unwrap_or_default().iter().map(|field| t.string(field.name).unwrap_or_default().to_owned()).collect()
    };
    t.externs
        .iter()
        .filter(|row| t.string(row.name) == Some(name))
        .map(|row| {
            t.fields_of(row.params)
                .unwrap_or_default()
                .iter()
                .map(|field| (t.string(field.name).unwrap_or_default().to_owned(), names(field.ty)))
                .collect()
        })
        .collect()
}

/// Two calls handing `props` one shape share one row; a shape with the
/// same fields but its own name has a row of its own; a call that leaves
/// `props?` out has a row without it; and a read hands `key` its `Key`.
#[test]
fn a_row_is_made_for_each_shape_a_call_states() {
    let source = "\
event client started()

shape Bought
  plan: string
shape Picked
  plan: string
shape Key
  id: string
shape Found
  title: string
send server log(name: string, props?)
source server lookup(key): Found

component App
  resource hit = lookup(key=Key(id=\"calm\"))
  on started
    open
  action open
    log(\"bought\", props=Bought(plan=\"annual\"))
    log(\"bought\", props=Bought(plan=\"monthly\"))
    log(\"picked\", props=Picked(plan=\"annual\"))
    log(\"shown\")
    exit
";
    let plan = plan_of(&[("main.pr", source)]);
    let with = |props: &[&str]| vec![("name".to_owned(), vec![]), ("props".to_owned(), props.iter().map(|f| (*f).to_owned()).collect())];
    assert_eq!(rows_named(&plan, "log"), vec![with(&["plan"]), with(&["plan"]), vec![("name".to_owned(), vec![])]]);
    let t = plan.tables();
    let logs: Vec<_> = t.externs.iter().filter(|row| t.string(row.name) == Some("log")).collect();
    assert_ne!(logs[0].params, logs[1].params, "Bought and Picked are two shapes");
    assert_eq!(rows_named(&plan, "lookup"), vec![vec![("key".to_owned(), vec!["id".to_owned()])]]);
}

/// A source that leaves both a parameter's type and its answer's type
/// out: the read states both, `key` a `Key` and the answer a `Found`. The
/// source's one row takes `key` as a field of `Key`'s fields and answers
/// nothing of its own, and the read's row answers `Found`.
#[test]
fn a_read_states_its_argument_s_shape_and_its_answer_s_type() {
    let source = "\
shape Key
  id: string
shape Found
  title: string
source lookup(key)  needs server

component App
  state id = \"calm\"
  resource hit: Found = lookup(key=Key(id=id))
";
    let plan = plan_of(&[("main.pr", source)]);
    assert_eq!(rows_named(&plan, "lookup"), vec![vec![("key".to_owned(), vec!["id".to_owned()])]]);
    let t = plan.tables();
    let lookup = t.externs.iter().find(|row| t.string(row.name) == Some("lookup")).expect("the source's row");
    assert!(lookup.source);
    assert_eq!(lookup.answer, None, "the source says no answer of its own");
    let answer = t.read_answer(primer_plan::ReadId(0)).expect("the read states its answer");
    let fields: Vec<&str> = t.fields_of(answer).unwrap_or_default().iter().map(|field| t.string(field.name).unwrap_or_default()).collect();
    assert_eq!(fields, ["title"]);
}

/// Plain `if`, `if`/`else`, `match` (`else if` and `match`), nested `if`,
/// sibling `if`s, and an outside `color=` binding in a display component
/// (no bound state machine) take `ArmRoute::Created`: each region carries a
/// seat, each arm root is an `ElementAt::Arm`, descendants are
/// `ElementAt::Under`, outside bindings link via `BindingTargetRow`, no
/// `ObjectArmRow` is emitted for created arms, no `ArmAddress` is written
/// in views, and views encode and open cleanly. The test-only
/// `compile_with_scene_arms_in_file` switch keeps every arm on
/// `ArmRoute::File` with its `ArmAddress`.
#[test]
fn plain_if_and_match_arms_in_a_display_component_take_the_created_route() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, ElementAt};

    let main = "\
use Page from \"page\"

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
      Page
";
    let page = "\
use Tile from \"tile\"

component Page
  state shown = true
  state inner = true
  state tier = 0
  state who: option<string> = some(\"Ada\")
  state warm = true

  action flip
    shown = not shown

  view
    column
      Tile(shown=shown, inner=inner, tier=tier, who=who, warm=warm) id=\"tile\"
      button press=flip id=\"flip\"
        text \"Flip\"
";
    let tile = "\
component Tile
  props
    shown: boolean
    inner: boolean
    tier: number
    who: option<string>
    warm: boolean

  view
    column color=(warm ? \"#a04020\" : \"#2040a0\") id=\"holder\"
      text \"Fixed\" id=\"fixed\"
      if shown
        column id=\"outer\"
          text \"Before\" id=\"before\"
          text \"After\" id=\"after\"
      else
        text \"Hidden\" id=\"hidden\"
      if inner
        text \"Sibling\" id=\"sibling\"
      if tier == 0
        text \"Zero\" id=\"zero\"
      else if tier == 1
        text \"One\" id=\"one\"
      else
        text \"Other\" id=\"other\"
      match who
        case none
          text \"Guest\" id=\"guest\"
        case some(name)
          text `Hi, ${name}` id=\"named\"
";
    let files = [("main.pr", main), ("page.pr", page), ("tile.pr", tile)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    // Plan-only `compile` builds the exact same plan (including element tables) as `compile_with_scene_in`.
    let plan_only = primer_compile::compile(&files, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(plan_only, plan, "plan-only compile matches compile_with_scene_in");
    let t = plan.tables();
    let tile_id = (0..t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| t.string(t.components[one.index()].name) == Some("Tile"))
        .expect("Tile component");

    let regions = t.regions_of(tile_id).expect("Tile regions");
    // Four regions in view order: outer if/else, sibling if, else-if match, option match.
    assert_eq!(regions.len(), 4, "{regions:?}");
    let start = t.components[tile_id.index()].regions.start;
    let fixed = names.object(tile_id, "fixed").expect("fixed object");
    let holder = names.object(tile_id, "holder").expect("holder object");

    // Every region in Tile has a seat and every arm is ArmRoute::Created.
    assert_eq!(regions[0].object, holder);
    assert_eq!(regions[0].seat, Some(primer_plan::Seat { after: Some(fixed), order: 1 }));
    assert_eq!(regions[1].object, holder);
    assert_eq!(regions[1].seat, Some(primer_plan::Seat { after: Some(fixed), order: 2 }));
    assert_eq!(regions[2].object, holder);
    assert_eq!(regions[2].seat, Some(primer_plan::Seat { after: Some(fixed), order: 3 }));
    assert_eq!(regions[3].object, holder);
    assert_eq!(regions[3].seat, Some(primer_plan::Seat { after: Some(fixed), order: 4 }));

    let mut created_arms = 0usize;
    for offset in 0..regions.len() {
        let region_id = RegionId(start + u32::try_from(offset).unwrap());
        let arms = t.arms_of(region_id).expect("arms");
        assert!(!arms.is_empty());
        for arm in arms {
            assert_eq!(arm.route, ArmRoute::Created, "region {offset} arm {arm:?}");
            created_arms += 1;
        }
    }
    assert_eq!(created_arms, 8, "2 + 1 + 3 + 2 created arms");

    // Elements: one ElementAt::Arm per created arm, plus ElementAt::Under for descendants
    // (`fixed` under made `holder`, plus `before` and `after` under outer column).
    let tile_elements: Vec<_> = t.elements.iter().filter(|row| row.component == tile_id).collect();
    let arm_roots = tile_elements.iter().filter(|row| matches!(row.at, ElementAt::Arm(_))).count();
    let descendants = tile_elements.iter().filter(|row| matches!(row.at, ElementAt::Under { .. })).count();
    assert_eq!(arm_roots, created_arms, "{tile_elements:?}");
    assert_eq!(descendants, 3, "fixed under holder, plus before and after under outer column: {tile_elements:?}");

    // Outside `color=` binding on `holder` targets created texts via BindingTargetRow.
    let color_key = t.strings.iter().position(|s| s == "color").map(|at| primer_plan::StrId(u32::try_from(at).unwrap())).expect("color key");
    let color_binding = t
        .bindings
        .iter()
        .enumerate()
        .find(|(_, row)| row.component == tile_id && row.object == holder && row.key == color_key)
        .map(|(at, _)| primer_plan::BindingId(u32::try_from(at).unwrap()))
        .expect("holder color binding");
    assert!(!t.binding_targets_of(color_binding).is_empty(), "outside color binding reaches created arm texts");

    // No object_arms for Tile, and wholly command-made build emits no .riv bytes or views addresses.
    assert!(t.object_arms.iter().all(|row| row.component != tile_id), "{:?}", t.object_arms);
    assert!(scene.file.is_empty(), "wholly command-made build emits no .riv bytes");
    assert!(scene.addresses.components().is_empty(), "empty-surface build emits no views addresses");

    // Plan encodes and decodes cleanly with embedded scene metadata.
    let encoded = primer_plan::encode_plan(plan.tables()).expect("plan with created arms encodes");
    let decoded = primer_plan::decode_plan(&encoded).expect("plan with created arms decodes");
    assert_eq!(decoded.assets, plan.assets());
    assert_eq!(decoded.transitions, plan.transitions());
}

/// Every remaining gate in [`Emit::arm_can_create`] keeps its arm on
/// `ArmRoute::File` with its `ArmAddress` (`scroll` holder, top-level `if`,
/// `transition=`, sibling `if` after a scene-file `if`, `FaceDecl::Running`,
/// split `Inks::sizer`, nested `if`), while components with a bound state
/// machine (`press=`, `use`, `input`, `animation=`, `fade` route, presented
/// route screen, `for` row) now take `ArmRoute::Created` (runtime #1581).
#[test]
fn arm_can_create_keeps_unready_arms_and_bound_machine_components_on_the_file_route() {
    use primer_compile::{Asset, AssetKind, compile_with_scene_in};
    use primer_plan::ArmRoute;

    let main_plain = "\
use Page from \"page\"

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
      Page
";
    let main_fade = "\
use Page from \"page\"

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
      Page presentation=\"fade\"
";
    let check_all_created = |label: &str, files: &[(&str, &str)], assets: &[Asset<'_>], component_name: &str, expected_arms: usize| {
        let (plan, _, scene) = compile_with_scene_in(files, assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{label}: {}", refused.text(files)));
        let t = plan.tables();
        let comp = (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(component_name))
            .unwrap_or_else(|| panic!("{label}: missing component {component_name}"));
        let start = t.components[comp.index()].regions.start;
        let len = t.components[comp.index()].regions.len;
        let mut count = 0usize;
        for offset in 0..len {
            let region = RegionId(start + offset);
            if !matches!(t.regions[region.index()].kind, RegionKind::If | RegionKind::Match) {
                continue;
            }
            assert!(t.regions[region.index()].seat.is_some(), "{label}: region {offset} should have a seat");
            for arm in t.arms_of(region).expect("arms") {
                assert_eq!(arm.route, ArmRoute::Created, "{label}: arm should take ArmRoute::Created");
                count += 1;
            }
        }
        assert_eq!(count, expected_arms, "{label}: arm count");
        assert!(scene.addresses.component(comp).is_none_or(|addr| addr.arms().is_empty()), "{label}: created arms have no ArmAddress");
    };

    let page_hosting_tile = "\
use Tile from \"tile\"

component Page
  view
    column
      Tile
";

    // 1. Presented route screen (`PAGE_ROWS` `ArtboardComponentList` binds a machine): now created.
    let plain_page = "\
component Page
  state shown = true
  view
    column
      text \"Fixed\"
      if shown
        text \"A\" font-size=16
";
    check_all_created("presented route screen", &[("main.pr", main_plain), ("page.pr", plain_page)], &[], "Page", 1);

    // 2. `fade` presented route screen: now created.
    check_all_created("fade route screen", &[("main.pr", main_fade), ("page.pr", plain_page)], &[], "Page", 1);

    // 3. `for`-row component (`ArtboardComponentList` binds a machine): now created.
    let page_with_for = "\
use Row from \"row\"

component Page
  state names = [\"Ash\"]
  view
    column
      for name in names key=name
        Row(name=name)
";
    let plain_row = "\
component Row
  props
    name: string
  state shown = true
  view
    column
      text name font-size=16
      if shown
        text \"Badge\" font-size=12
";
    check_all_created("for row", &[("main.pr", main_plain), ("page.pr", page_with_for), ("row.pr", plain_row)], &[], "Row", 1);

    // 4. Used component with `press=` beside and inside `if`: now created.
    let with_press = "\
component Tile
  state shown = true
  action flip
    shown = not shown
  view
    column
      text \"Fixed\"
      if shown
        button press=flip
          text \"Inside\" font-size=16
      button press=flip
        text \"Flip\"
";
    check_all_created("press", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_press)], &[], "Tile", 1);

    // 5. Used component with sibling `use`: now created.
    let with_use = "\
component Leaf
  view
    text \"Leaf\" font-size=16

component Tile
  state shown = true
  view
    column
      text \"Fixed\"
      if shown
        text \"A\" font-size=16
      Leaf
";
    check_all_created("use", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_use)], &[], "Tile", 1);

    // 6. Used component with `scroll` as holder: now created (`ScrollAsHolder` lifted).
    let with_scroll = "\
component Tile
  state shown = true
  view
    scroll height=200
      text \"Fixed\"
      if shown
        text \"A\" font-size=16
";
    check_all_created("scroll as holder", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_scroll)], &[], "Tile", 1);

    // 7. Used component with sibling `input`: now created.
    let with_input = "\
component Tile
  state shown = true
  state text_val = \"\"
  action edit(v: string)
    text_val = v
  view
    column
      input id=\"name\" value=text_val change=edit label=\"Name\"
      if shown
        text \"A\" font-size=16
";
    check_all_created("input", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_input)], &[], "Tile", 1);

    // 8. Used component with `animation=` on ancestor: now created (`BoundStateMachine` lifted).
    let with_anim = "\
keyframes pulse
  0ms opacity=0.5
  200ms opacity=1

component Tile
  state shown = true
  view
    column animation=\"pulse\"
      text \"Fixed\"
      if shown
        text \"A\" font-size=16
";
    check_all_created("animation on ancestor", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_anim)], &[], "Tile", 1);

    // 9. Display component (no bound state machine): top-level `if` is now created (`TopLevelChoice` lifted).
    let top_if = "\
component Tile
  state shown = true
  view
    if shown
      text \"Top\" font-size=16
";
    check_all_created("top-level if", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", top_if)], &[], "Tile", 1);

    // 10. Display component: `transition=` arm stays on file route, and a sibling `if`
    // immediately after it stays on file route too (not seatable after a file arm).
    // 10. Display component: `transition=` is lifted (stage 4d), so both the
    // eased arm and the following sibling take `ArmRoute::Created`.
    let with_transition = "\
component Tile
  state a = true
  state b = true
  state dim = false
  view
    column
      text \"Fixed\"
      if a
        text \"Eased\" font-size=16 opacity=(dim ? 0.5 : 1) transition=\"opacity 200ms ease-out\"
      if b
        text \"After eased arm\" font-size=16
";
    check_all_created("transition + following sibling", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_transition)], &[], "Tile", 2);

    // 11. Display component: runtime-switched font face (`FaceDecl::Running`) now takes `ArmRoute::Created`.
    let with_running_face = "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  700 = \"assets/brand-bold.ttf\"

component Tile
  state shown = true
  state heavy = false
  view
    column
      text \"Fixed\"
      if shown
        text \"Switched\" font-size=16 font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
";
    let font_assets = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 100 },
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 100 },
    ];
    let rf_files = [("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_running_face)];
    let (rf_plan, _, rf_scene) = compile_with_scene_in(&rf_files, &font_assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("running face: {}", refused.text(&rf_files)));
    let rft = rf_plan.tables();
    let rf_tile = (0..rft.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| rft.string(rft.components[one.index()].name) == Some("Tile"))
        .expect("Tile");
    let rf_regions = rft.regions_of(rf_tile).expect("Tile regions");
    assert_eq!(rf_regions.len(), 1);
    assert!(rf_regions[0].seat.is_some(), "running face arm region is seated");
    assert_eq!(
        rft.arms_of(RegionId(rft.components[rf_tile.index()].regions.start)).unwrap()[0].route,
        ArmRoute::Created,
        "running face arm takes ArmRoute::Created"
    );
    assert_eq!(rft.faces.len(), 1, "plan carries the running face table");
    assert!(rft.binding_targets.iter().any(|t| t.kind == primer_plan::property::ValueKind::Face(0)));
    assert!(rf_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand.ttf".to_owned() }));
    assert!(rf_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand-bold.ttf".to_owned() }));

    // 12. Display component: mutually exclusive arms with unsized text and no
    // unconditional unsized text now take `ArmRoute::Created` (`SplitUnsizedTextSizer` lifted).
    let split_sizer = "\
component Tile
  state shown = true
  view
    column
      if shown
        text \"Arm zero\"
      else
        text \"Arm one\"
";
    check_all_created("split sizer", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", split_sizer)], &[], "Tile", 2);

    // 13. Display component: an arm holding a nested `if` takes `ArmRoute::Created`
    // together with its inner arm (runtime E1 seats under a same-batch parent).
    // When an inner arm is blocked by a still-open gate (`scroll`), the outer arm
    // stays on the file route while a clean inner arm still takes `ArmRoute::Created`.
    let nested_if = "\
component Tile
  state outer = true
  state inner = true
  view
    column
      text \"Fixed\"
      if outer
        column id=\"outer_box\"
          text \"Before\" id=\"before\"
          if inner
            text \"Inner\" font-size=16
          text \"After\"
";
    let nested_files = [("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", nested_if)];
    let (nested_plan, _, nested_scene) = compile_with_scene_in(&nested_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&nested_files)));
    let nt = nested_plan.tables();
    let tile_id = (0..nt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| nt.string(nt.components[one.index()].name) == Some("Tile"))
        .expect("Tile");
    let tile_regions = nt.regions_of(tile_id).expect("regions");
    assert_eq!(tile_regions.len(), 2);
    let r_start = nt.components[tile_id.index()].regions.start;
    assert!(tile_regions[0].seat.is_some(), "outer region is seated");
    assert_eq!(nt.arms_of(RegionId(r_start)).unwrap()[0].route, ArmRoute::Created);
    assert!(tile_regions[1].seat.is_some(), "inner region is seated inside created outer_box");
    assert_eq!(nt.arms_of(RegionId(r_start + 1)).unwrap()[0].route, ArmRoute::Created);
    assert!(nested_scene.file.is_empty() && nested_scene.addresses.components().is_empty(), "both arms are created, empty surface emits no ArmAddress");

    let main_host_stub = "\
use Page from \"page\"
use HostChild from \"host\"
use FlyPeer from \"fly_peer\"

routes nav
  home \"/\"
  host_screen \"/host\"
  fly_peer \"/fly_peer\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page
      if e.name == \"host_screen\"
        HostChild
      if e.name == \"fly_peer\"
        FlyPeer presentation=\"custom\"
";
    let fly_peer_stub = "component FlyPeer\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=80 height=40\n";
    let host_stub = "component HostChild\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=40 height=20\n      text \"Host\" font-size=16\n";
    let nested_blocked = "\
use HostChild from \"host\"
component Tile
  state outer = true
  state a = true
  state b = true
  view
    column
      text \"Fixed\"
      if outer
        column id=\"outer_box\"
          if a
            text \"Clean\" font-size=16
          if b
            column
              HostChild
";
    let nested_blocked_files = [("main.pr", main_host_stub), ("page.pr", page_hosting_tile), ("tile.pr", nested_blocked), ("host.pr", host_stub), ("fly_peer.pr", fly_peer_stub)];
    let (nb_plan, _, nb_scene) = compile_with_scene_in(&nested_blocked_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&nested_blocked_files)));
    let nbt = nb_plan.tables();
    let nb_tile = (0..nbt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| nbt.string(nbt.components[one.index()].name) == Some("Tile"))
        .expect("Tile");
    let nb_regions = nbt.regions_of(nb_tile).expect("regions");
    assert_eq!(nb_regions.len(), 4);
    let nb_start = nbt.components[nb_tile.index()].regions.start;
    for i in 0..4u32 {
        assert!(nb_regions[i as usize].seat.is_some(), "region {i} is seated on command route (0 gates)");
        assert_eq!(nbt.arms_of(RegionId(nb_start + i)).unwrap()[0].route, ArmRoute::Created, "region {i} arm takes Created");
    }
    assert!(nb_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes");
    assert!(nb_scene.addresses.component(nb_tile).is_none(), "all arms created, zero ArmAddress/HostAddress");

    // 14. Used component with an `animator`: plain `if` beside it now takes `ArmRoute::Created`.
    let with_animator = "\
keyframes idle
  \"pip\"
    0ms opacity=1
    400ms opacity=0.8

component Tile
  state shown = true
  animator
    layer pip
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
  view
    column
      text \"Pip\" id=\"pip\"
      if shown
        text \"Beside\" font-size=16
";
    check_all_created("animator", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", with_animator)], &[], "Tile", 1);

    // 15. Display component: `InheritedColorTransition` is lifted (stage 4d),
    // so an arm inheriting `color` from an ancestor with `transition="color ..."`
    // (directly or through an intermediate transition) takes `ArmRoute::Created`.
    let ancestor_color_transition = "\
component Tile
  state warm = false
  state shown = true
  view
    column color=(warm ? \"#a04020\" : \"#2040a0\") transition=\"color 200ms linear\"
      text \"Fixed\" font-size=16
      if shown
        text \"Inherits\" font-size=16
";
    check_all_created("ancestor color transition", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", ancestor_color_transition)], &[], "Tile", 1);

    let mid_color_transition = "\
component Tile
  state warm = false
  state shown = true
  view
    column color=(warm ? \"#a04020\" : \"#2040a0\")
      column transition=\"color 200ms linear\"
        text \"Fixed\" font-size=16
        if shown
          text \"Inherits mid\" font-size=16
";
    check_all_created("intermediate ancestor color transition", &[("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", mid_color_transition)], &[], "Tile", 1);

    let own_color_under_transition = "\
component Tile
  state warm = false
  state shown = true
  view
    column color=(warm ? \"#a04020\" : \"#2040a0\") transition=\"color 200ms linear\"
      text \"Fixed\" font-size=16
      if shown
        text \"Own color\" font-size=16 color=\"#112233\"
";
    let own_files = [("main.pr", main_plain), ("page.pr", page_hosting_tile), ("tile.pr", own_color_under_transition)];
    let (own_plan, _, own_scene) = compile_with_scene_in(&own_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&own_files)));
    let ot = own_plan.tables();
    let own_tile = (0..ot.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| ot.string(ot.components[one.index()].name) == Some("Tile"))
        .expect("Tile");
    let own_region = RegionId(ot.components[own_tile.index()].regions.start);
    assert_eq!(ot.arms_of(own_region).unwrap()[0].route, ArmRoute::Created, "arm setting its own color still takes ArmRoute::Created");
    assert!(own_scene.file.is_empty() && own_scene.addresses.components().is_empty());
}

/// A paragraph holding a pressed run in an arm of an `if` now takes the
/// command route (`PressedRun` gate lifted, UNIV-8235): both its arm and the
/// plain arm after it take `ArmRoute::Created`, and each named run is placed
/// as a `TextValueRunBase` row in `element_objects` with `pressable = true`
/// on the pressed run alone.
#[test]
fn a_paragraph_of_runs_in_an_arm_stays_in_the_scene_file() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::ArmRoute;

    let main = "\
use Page from \"page\"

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
      Page
";
    let page = "\
use Tile from \"tile\"

component Page
  state shown = true
  state price = \"$4.99\"

  action flip
    shown = not shown

  view
    column
      Tile(shown=shown, price=price) id=\"tile\"
      button press=flip id=\"flip\"
        text \"Flip\"
";
    let tile = "\
component Tile
  props
    shown: boolean
    price: string
  state tapped = false

  action open_terms
    tapped = true

  view
    column id=\"holder\"
      text \"Fixed\" id=\"fixed\"
      if shown
        text id=\"para\"
          text \"Then \"
          text price id=\"price\"
          text \" Terms\" press=open_terms id=\"terms\"
      if shown
        text \"Plain\" id=\"plain\"
";
    let files = [("main.pr", main), ("page.pr", page), ("tile.pr", tile)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    let tile_id = (0..t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| t.string(t.components[one.index()].name) == Some("Tile"))
        .expect("Tile component");
    let regions = t.regions_of(tile_id).expect("Tile regions");
    assert_eq!(regions.len(), 2, "{regions:?}");
    let start = t.components[tile_id.index()].regions.start;
    let routes: Vec<ArmRoute> = (0..2).map(|offset| t.arms_of(RegionId(start + offset)).expect("arms")[0].route).collect();
    assert_eq!(routes[0], ArmRoute::Created, "the arm holding a paragraph of pressed runs is Created");
    assert_eq!(routes[1], ArmRoute::Created, "the plain arm after it is also Created");
    let price = names.object(tile_id, "price").expect("the price run's object");
    let terms = names.object(tile_id, "terms").expect("the pressed run's object");
    assert!(plan.made_object(tile_id, price).is_some(), "price run is a made object");
    let (terms_el, terms_pos) = plan.made_object(tile_id, terms).expect("terms pressed run is a made object");
    let is_run_pressable = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("TextValueRunBase::pressablePropertyKey");
    let terms_obj_idx = t.elements[terms_el.index()].objects.start + terms_pos;
    let terms_consts = t.constants_of(terms_obj_idx).expect("terms constants");
    assert!(
        terms_consts.iter().any(|c| is_run_pressable(c.property) && matches!(c.value, primer_plan::EngineValue::Bool(true))),
        "pressed run sets TextValueRun.pressable = true: {terms_consts:?}"
    );
    assert!(scene.file.is_empty(), "wholly command-made Tile with pressed run emits no .riv bytes");
    assert!(scene.addresses.components().is_empty(), "empty-surface build emits no file addresses");
}

#[test]
fn zero_scene_file_gates_every_experience_component_is_command_made() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, ElementAt};

    let main = "\
use Home from \"home\"
use Badge from \"badge\"
use Peer from \"peer\"

routes nav
  home \"/\"
  badge \"/badge\"
  peer \"/peer\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home
      if e.name == \"badge\"
        Badge
      if e.name == \"peer\"
        Peer presentation=\"custom\"
";
    let home = "\
use Badge from \"badge\"
component Home
  state show = true
  view
    column
      if show
        Badge
      text \"Done\" font-size=16
";
    let badge = "component Badge\n  view\n    box id=\"hero\" shared-element=\"hero\" width=40 height=20\n      text \"B\" font-size=14\n";
    let peer = "component Peer\n  view\n    box id=\"hero\" shared-element=\"hero\" width=80 height=40\n";
    let files = [("main.pr", main), ("home.pr", home), ("badge.pr", badge), ("peer.pr", peer)];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let t = plan.tables();
    for (idx, comp) in t.components.iter().enumerate() {
        let id = ComponentId(u32::try_from(idx).unwrap());
        let name = t.string(comp.name).unwrap_or("");
        if name == "App" {
            continue;
        }
        assert!(
            t.elements.iter().any(|el| el.component == id && matches!(el.at, ElementAt::Instance { holder: ObjectId(0), .. })),
            "{name} must be command-made (0 SceneFileGates)"
        );
        if let Some(addr) = scene.addresses.component(id) {
            assert!(addr.hosts().is_empty(), "{name} must emit zero HostAddress rows");
            assert!(addr.arms().is_empty(), "{name} must emit zero ArmAddress rows");
        }
    }
    assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv scene bytes for all command-made components");
    assert!(scene.addresses.page().is_none(), "zero-.riv scene carries no PageAddress");
    assert!(t.arms.iter().all(|arm| arm.route == ArmRoute::Created), "every arm takes ArmRoute::Created");
}

/// A made component's plan rows (roots at `ObjectId(0)` in seat order,
/// `ElementAt::Under` descendants, binding targets), its empty `.riv` scene
/// output, and a made `for` row component.
#[test]
fn made_component_emits_instance_roots_under_rows_bindings_and_minimal_artboard_records() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ElementAt, Seat};

    let main = "\
use Page from \"page\"
use Faded from \"faded\"
use ListPage from \"list\"

routes nav
  home \"/\"
  faded \"/faded\"
  list \"/list\"

event client started()

component App
  state warm = true
  state count = 3
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page(warm=warm, count=count)
      if e.name == \"faded\"
        Faded
      if e.name == \"list\"
        ListPage
";
    let page = "\
component Page
  props
    warm: boolean
    count: number

  view
    column color=(warm ? \"#a04020\" : \"#2040a0\") id=\"top_col\"
      text \"Unsized one\" id=\"t1\"
      text `Count ${count}` font-size=20 id=\"t2\"
    text \"Second root\" id=\"top_text\"
";
    let faded = "\
component Faded
  view
    column padding=8 id=\"fade_col\"
      text \"Faded body\" font-size=16 id=\"fade_text\"
";
    let list_page = "\
use Row from \"row\"

component ListPage
  state names = [\"Ash\", \"Birch\"]

  view
    column id=\"list_box\"
      for name in names key=name
        Row(name=name)
";
    let row = "\
component Row
  props
    name: string

  view
    row gap=4 id=\"row_root\"
      text name font-size=14 id=\"row_label\"
";
    let files = [
        ("main.pr", main),
        ("page.pr", page),
        ("faded.pr", faded),
        ("list.pr", list_page),
        ("row.pr", row),
    ];

    // Default compile routes Page, Faded, Row, and ListPage to made.
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    let comp_id = |name: &str| {
        (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };

    let page_id = comp_id("Page");
    let page_els: Vec<_> = t.elements.iter().enumerate().filter(|(_, row)| row.component == page_id).collect();
    assert_eq!(page_els.len(), 4, "two roots and two children: {page_els:?}");
    assert_eq!(page_els[0].1.at, ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } });
    assert_eq!(page_els[1].1.at, ElementAt::Under { element: primer_plan::ElementId(u32::try_from(page_els[0].0).unwrap()), position: 0 });
    assert_eq!(page_els[2].1.at, ElementAt::Under { element: primer_plan::ElementId(u32::try_from(page_els[0].0).unwrap()), position: 0 });
    assert_eq!(page_els[3].1.at, ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 1 } });

    // Inherited `color`, `1rem` `font-size` (on `ObjectId(0)`), and text `content` bindings all carry BindingTargetRows.
    let top_col = names.object(page_id, "top_col").expect("top_col");
    let t2 = names.object(page_id, "t2").expect("t2");
    let binding_targets = |object: ObjectId, key_name: &str| {
        let key = t.strings.iter().position(|s| s == key_name).map(|at| primer_plan::StrId(u32::try_from(at).unwrap())).expect("key");
        let id = t
            .bindings
            .iter()
            .enumerate()
            .find(|(_, row)| row.component == page_id && row.object == object && row.key == key)
            .map(|(at, _)| primer_plan::BindingId(u32::try_from(at).unwrap()))
            .unwrap_or_else(|| panic!("missing binding {key_name} on {object:?}"));
        t.binding_targets_of(id)
    };
    assert_eq!(binding_targets(top_col, "color").len(), 2, "color reaches t1 and t2");
    assert_eq!(binding_targets(ObjectId(0), "font-size").len(), 4, "1rem size reaches t1 and top_text (font-size + opsz each)");
    assert_eq!(binding_targets(t2, "text").len(), 1, "content reaches t2's run");

    // Wholly command-made build emits zero `.riv` scene bytes and empty views addresses.
    assert!(scene.file.is_empty(), "wholly command-made build emits no .riv bytes");
    assert!(scene.addresses.components().is_empty(), "empty-surface build carries no component addresses");
    assert!(scene.addresses.page().is_none(), "empty-surface build carries no page address");

    // Row (for row, not used via `Use`) is also made by command.
    let row_id = comp_id("Row");
    let row_els: Vec<_> = t.elements.iter().filter(|row| row.component == row_id).collect();
    assert_eq!(row_els.len(), 2, "Row's row and text are made: {row_els:?}");
    assert_eq!(row_els[0].at, ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } });
    assert!(matches!(row_els[1].at, ElementAt::Under { .. }));

    // ListPage holds a placed `for` (stage 7), so it is also wholly made.
    let list_id = comp_id("ListPage");
    let list_els: Vec<_> = t.elements.iter().filter(|row| row.component == list_id).collect();
    assert!(!list_els.is_empty(), "ListPage is wholly made: {list_els:?}");
    let list_regions = t.regions_of(list_id).expect("ListPage regions");
    assert!(list_regions.iter().any(|r| r.kind == primer_plan::RegionKind::For && r.seat.is_some()), "ListPage `for` is seated");

    // A `fade`-presented made component keeps its fade wrapper and resolves ObjectId(0) to it.
    let fade_main = "\
use Faded from \"faded\"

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
      Faded presentation=\"fade\"
";
    let fade_files = [("main.pr", fade_main), ("faded.pr", faded)];
    let (fade_plan, _, fade_scene) = compile_with_scene_in(&fade_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&fade_files)));
    let ft = fade_plan.tables();
    let fade_id = ComponentId(0);
    let fade_els: Vec<_> = ft.elements.iter().filter(|row| row.component == fade_id).collect();
    assert_eq!(fade_els.len(), 2, "Faded's column and text are made");
    assert_eq!(fade_els[0].at, ElementAt::Instance { holder: ObjectId(0), seat: Seat { after: None, order: 0 } });
    assert!(fade_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for presentation=\"fade\"");
    assert!(fade_scene.addresses.page().is_none(), "fade compile carries no PageAddress");
    let fade_addr = fade_scene.addresses.component(fade_id).expect("fade component carries empty-surface FadeHalves metadata");
    assert_eq!(fade_addr.artboard, 0, "fade component needs no scene-file artboard");
    assert_eq!(fade_addr.global, 0, "fade component needs no scene-file global id");
    assert!(fade_addr.objects().is_empty() && fade_addr.hosts().is_empty() && fade_addr.handlers().is_empty() && fade_addr.arms().is_empty());
    assert!(fade_addr.timing().is_some(), "fade component preserves entering/exiting durations on empty surfaces");

    // Plans round-trip cleanly with embedded scene metadata.
    for p in [&plan, &fade_plan] {
        let encoded = primer_plan::encode_plan(p.tables()).expect("plan encodes");
        let decoded = primer_plan::decode_plan(&encoded).expect("plan decodes");
        assert_eq!(decoded.assets, p.assets());
        assert_eq!(decoded.transitions, p.transitions());
    }
}

/// Every remaining condition of [`Emit::component_made`] keeps its component in
/// the scene file when not met: switch off, used by another component at a
/// host-kept site, an `if` blocked by holder text before first seat or split
/// unsized-text sizer, host-route `use`, `for`, `press=`, `input`, `scroll`,
/// running face, `animation=`, `joins`, animated `svg` part, `transition=`,
/// `move`-flown `id`, and `animator`.
#[test]
fn component_made_stays_in_file_for_each_gate() {
    use primer_compile::{Asset, AssetKind, compile_with_scene_in};

    let main_plain = "\
use Page from \"page\"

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
      Page
";
    let assert_in_file = |label: &str, files: &[(&str, &str)], assets: &[Asset<'_>], component_name: &str| {
        let (plan, _, scene) = compile_with_scene_in(files, assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{label}: {}", refused.text(files)));
        let t = plan.tables();
        let comp = (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(component_name))
            .unwrap_or_else(|| panic!("{label}: missing component {component_name}"));
        let made_roots = t.elements.iter().filter(|row| row.component == comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })).count();
        assert_eq!(made_roots, 0, "{label}: {component_name} must stay in the scene file");
        let addr = scene.addresses.component(comp).expect("addr");
        assert_eq!(addr.object(ObjectId(0)), None, "{label}: file-held component has no ObjectId(0) address");
    };

    // 1. Clean component takes the command-made route with zero `.riv` bytes.
    let clean_page = "component Page\n  view\n    column\n      text \"Hi\" font-size=16\n";
    let clean_files = [("main.pr", main_plain), ("page.pr", clean_page)];
    let (on_plan, _, on_scene) = compile_with_scene_in(&clean_files, &[], &[], "main", &HEADER).unwrap();
    assert!(!on_plan.tables().elements.is_empty() && on_scene.file.is_empty());

    // 2. Used by another component while also carrying screen-level flight keys from a `move` route:
    //    `has_flight_keys` is lifted (Stage 5 Cut 7, 0 gates), so BOTH `Page` and `Child` are command-made
    //    and `Child` is placed with zero hosts.
    let main_host_child = "\
use Page from \"page\"
use Child from \"child\"
use FlyPeer from \"fly_peer\"

routes nav
  home \"/\"
  child_screen \"/child\"
  fly_peer \"/fly_peer\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page
      if e.name == \"child_screen\"
        Child
      if e.name == \"fly_peer\"
        FlyPeer presentation=\"custom\"
";
    let host_page = "use Child from \"child\"\ncomponent Page\n  view\n    column\n      Child\n";
    let child = "component Child\n  view\n    column\n      box id=\"fly_stub\" shared-element=\"fly_stub\" width=40 height=20\n        text \"Child\" font-size=16\n";
    let fly_peer = "component FlyPeer\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=80 height=40\n";
    let move_used_files = [("main.pr", main_host_child), ("page.pr", host_page), ("child.pr", child), ("fly_peer.pr", fly_peer)];
    let (mu_plan, _, mu_scene) = compile_with_scene_in(&move_used_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&move_used_files)));
    let mut_t = mu_plan.tables();
    let mu_page = (0..mut_t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| mut_t.string(mut_t.components[one.index()].name) == Some("Page"))
        .expect("Page");
    let mu_child = (0..mut_t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| mut_t.string(mut_t.components[one.index()].name) == Some("Child"))
        .expect("Child");
    assert!(mu_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes");
    assert!(mu_scene.addresses.component(mu_page).is_none(), "Child is placed with zero hosts");
    assert!(
        mut_t.elements.iter().any(|row| row.component == mu_child && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Child with move flight keys is command-made when also used inside Page"
    );
    let _ = assert_in_file;

    // 3. View holds `if` first in a holder with its own text: `HolderTextBeforeFirstSeat`
    // is lifted, so `Page` is now made by command and the `if` seats after `TextBase`.
    let with_holder_text_if = "component Page\n  state on = true\n  view\n    column \"Heading\"\n      if on\n        text \"On\" font-size=16\n";
    let holder_text_files = [("main.pr", main_plain), ("page.pr", with_holder_text_if)];
    let (ht_plan, _, ht_scene) =
        compile_with_scene_in(&holder_text_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("holder text made: {}", refused.text(&holder_text_files)));
    let htt = ht_plan.tables();
    let ht_comp = (0..htt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| htt.string(htt.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        htt.elements.iter().any(|row| row.component == ht_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page with if after holder text takes the made component route"
    );
    assert!(ht_scene.file.is_empty() && ht_scene.addresses.components().is_empty());

    // 4. View holds `if`/`else` with unsized text and no unconditional sizer:
    // `SplitUnsizedTextSizer` is lifted, so `Page` is now made by command.
    let with_split_sizer_if = "component Page\n  state on = true\n  view\n    column\n      if on\n        text \"A\"\n      else\n        text \"B\"\n";
    let split_files = [("main.pr", main_plain), ("page.pr", with_split_sizer_if)];
    let (split_plan, _, split_scene) =
        compile_with_scene_in(&split_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("split sizer made: {}", refused.text(&split_files)));
    let st = split_plan.tables();
    let split_comp = (0..st.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| st.string(st.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        st.elements.iter().any(|row| row.component == split_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page with split unsized texts takes the made component route"
    );
    assert!(split_scene.file.is_empty() && split_scene.addresses.components().is_empty());

    // 5. View holds a `use` of a `move`-keyed component: lifted (0 gates), so `Page` is command-made.
    assert!(
        mut_t.elements.iter().any(|row| row.component == mu_page && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page holding move-keyed Child takes the made component route"
    );

    // 6. View holds `for`: `For` gate is lifted (stage 7), so `Page` is now made by command.
    let with_for = "use Row from \"row\"\ncomponent Page\n  state items = [\"a\"]\n  view\n    column\n      for item in items key=item\n        Row(name=item)\n";
    let row = "component Row\n  props\n    name: string\n  view\n    text name font-size=16\n";
    let for_files = [("main.pr", main_plain), ("page.pr", with_for), ("row.pr", row)];
    let (for_plan, _, for_scene) =
        compile_with_scene_in(&for_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("for made: {}", refused.text(&for_files)));
    let ft = for_plan.tables();
    let for_comp = (0..ft.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| ft.string(ft.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        ft.elements.iter().any(|row| row.component == for_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page with `for` takes the made component route"
    );
    assert!(
        ft.regions_of(for_comp).expect("regions").iter().any(|r| r.kind == primer_plan::RegionKind::For && r.seat.is_some()),
        "placed `for` carries a seat"
    );
    assert!(for_scene.file.is_empty() && for_scene.addresses.components().is_empty());

    // 7. Element has `press=`: `Press` gate is lifted, so `Page` is now made by command.
    let with_press = "component Page\n  state n = 0\n  action bump\n    n = n + 1\n  view\n    column\n      button press=bump\n        text \"Bump\" font-size=16\n";
    let press_files = [("main.pr", main_plain), ("page.pr", with_press)];
    let (press_plan, _, press_scene) =
        compile_with_scene_in(&press_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("press made: {}", refused.text(&press_files)));
    let pt = press_plan.tables();
    let press_comp = (0..pt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| pt.string(pt.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        pt.elements.iter().any(|row| row.component == press_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page with press= takes the made component route"
    );
    assert!(press_scene.file.is_empty() && press_scene.addresses.components().is_empty());

    // 8. Element has `input`: `Input` gate is lifted (stage 4e), so `Page` is now made by command.
    let with_input = "component Page\n  state val = \"\"\n  action edit(v: string)\n    val = v\n  view\n    column\n      input value=val change=edit label=\"Name\"\n";
    let input_files = [("main.pr", main_plain), ("page.pr", with_input)];
    let (input_plan, _, input_scene) =
        compile_with_scene_in(&input_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("input made: {}", refused.text(&input_files)));
    let it = input_plan.tables();
    let input_comp = (0..it.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| it.string(it.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        it.elements.iter().any(|row| row.component == input_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page with input takes the made component route"
    );
    assert!(input_scene.file.is_empty() && input_scene.addresses.components().is_empty());

    // 9. Element is `scroll`: `Scroll` gate is lifted, so `Page` is now made by command.
    let with_scroll = "component Page\n  view\n    column\n      scroll height=100\n        text \"Long\" font-size=16\n";
    let scroll_files = [("main.pr", main_plain), ("page.pr", with_scroll)];
    let (scroll_plan, _, scroll_scene) =
        compile_with_scene_in(&scroll_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("scroll made: {}", refused.text(&scroll_files)));
    let st = scroll_plan.tables();
    let scroll_comp = (0..st.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| st.string(st.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        st.elements.iter().any(|row| row.component == scroll_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page with scroll takes the made component route"
    );
    assert!(scroll_scene.file.is_empty() && scroll_scene.addresses.components().is_empty());

    // 10. Running face (`FaceDecl::Running`): `RunningFace` gate is lifted, so `Page` is now made by command.
    let with_running_face = "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  700 = \"assets/brand-bold.ttf\"

component Page
  state heavy = false
  view
    column
      text \"Switched\" font-size=16 font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
";
    let font_assets = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 100 },
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 100 },
    ];
    let rf_files = [("main.pr", main_plain), ("page.pr", with_running_face)];
    let (rf_plan, _, rf_scene) =
        compile_with_scene_in(&rf_files, &font_assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("running face made: {}", refused.text(&rf_files)));
    let rft = rf_plan.tables();
    let rf_comp = (0..rft.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| rft.string(rft.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        rft.elements.iter().any(|row| row.component == rf_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Page with running face takes the made component route"
    );
    assert_eq!(rft.faces.len(), 1);
    assert!(rf_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand.ttf".to_owned() }));
    assert!(rf_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand-bold.ttf".to_owned() }));

    // 11. Element plays `animation=`: `Animation` gate is lifted, so `Page` is now made by command.
    let assert_made_with_motion = |label: &str, files: &[(&str, &str)]| {
        let (plan, _, _scene) = compile_with_scene_in(files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{label}: {}", r.text(files)));
        let t = plan.tables();
        let comp = (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some("Page"))
            .expect("Page");
        assert!(
            t.elements.iter().any(|row| row.component == comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
            "{label}: Page takes the made component route"
        );
        assert!(
            t.motions.iter().any(|row| row.component == comp),
            "{label}: Page emits command-route motion row"
        );
    };
    let with_anim = "\
keyframes pulse
  0% opacity=1
  100% opacity=0.5

component Page
  view
    column
      text \"Pulse\" font-size=16 animation=\"pulse 300ms\"
";
    assert_made_with_motion("animation", &[("main.pr", main_plain), ("page.pr", with_anim)]);

    // 12. Element has `joins` (heading keyframes) / `animationend=`: lifted with `Animation`.
    let with_joins = "\
keyframes group
  \"inner\"
    0% opacity=1
    100% opacity=0.5

component Page
  view
    column animation=\"group 300ms\"
      text \"Joined\" id=\"inner\" font-size=16
";
    assert_made_with_motion("joins", &[("main.pr", main_plain), ("page.pr", with_joins)]);

    // 13. Animated `svg` part: lifted with `Animation`.
    let with_svg_anim = "\
keyframes spin
  0% rotate=0
  100% rotate=180

component Page
  view
    column
      svg viewBox=\"0 0 24 24\" width=24
        rect x=0 y=0 width=10 height=10 fill=#ff0000 animation=\"spin 500ms\"
";
    assert_made_with_motion("animated svg part", &[("main.pr", main_plain), ("page.pr", with_svg_anim)]);

    // 14. Element has `transition=`: `Transition` is lifted (stage 4d), so
    // `Page` is now made by command with its `PropertyTransition` rows.
    let with_transition = "\
component Page
  state on = false
  view
    column
      box height=(on ? 40 : 20) transition=\"height 200ms linear\"
";
    let tr_files = [("main.pr", main_plain), ("page.pr", with_transition)];
    let (tr_plan, _, _) =
        compile_with_scene_in(&tr_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("transition made: {}", refused.text(&tr_files)));
    let trt = tr_plan.tables();
    let tr_comp = (0..trt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| trt.string(trt.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(
        trt.elements.iter().any(|row| row.component == tr_comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "transition: Page should be made by command now that Transition is lifted"
    );

    // 15. Element has an `id` a `move` row flies: `FlownInMove` is lifted
    // (stage 8), so `First` and `Second` are now made by command with
    // `LayoutCssStyleBase::flightKeyPropertyKey` constants.
    let main_move = "\
use First from \"first\"
use Second from \"second\"

routes nav
  first \"/\"
  second \"/second\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"first\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First
      if e.name == \"second\"
        Second presentation=\"custom\"
";
    let first_move = "component First\n  view\n    column\n      box id=\"hero\" shared-element=\"hero\" width=40 height=40 background-color=#336699\n";
    let second_move = "component Second\n  view\n    column\n      box id=\"hero\" shared-element=\"hero\" width=80 height=80 background-color=#336699\n";
    let mv_files = [("main.pr", main_move), ("first.pr", first_move), ("second.pr", second_move)];
    let (mv_plan, _, _) =
        compile_with_scene_in(&mv_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("flown in move made: {}", refused.text(&mv_files)));
    let mvt = mv_plan.tables();
    for name in ["First", "Second"] {
        let comp = (0..mvt.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| mvt.string(mvt.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"));
        assert!(
            mvt.elements.iter().any(|row| row.component == comp && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
            "flown in move ({name}): should be made by command now that FlownInMove is lifted"
        );
    }

    // 16. Component has `animator`: `AnimatorInMadeComponent` gate is lifted, so `Page` is now made by command.
    let with_animator = "\
keyframes idle
  \"pip\"
    0ms opacity=1
    400ms opacity=0.5

component Page
  animator
    layer pip
      entry
        to idle
      state idle animation=\"idle infinite alternate\"
  view
    column
      text \"Pip\" id=\"pip\" font-size=16
";
    assert_made_with_motion("animator", &[("main.pr", main_plain), ("page.pr", with_animator)]);
}

/// Every display-only placement the checker accepts for a made component
/// compiles through `compile_with_scene_in` with zero faults
/// and round-trips through `primer-views`.
#[test]
fn made_component_accepts_every_display_placement_without_fault() {
    use primer_compile::{Asset, AssetKind, Drawing, compile_with_scene_in};
    use primer_plan::ElementAt;

    let main = "\
use Showcase from \"showcase\"

routes nav
  home \"/\"

event client started()

component App
  state warm = true
  state muted = false
  state n = 1
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Showcase(warm=warm, muted=muted, n=n)
";
    let showcase = "\
use text-motion, text-range from \"nux/text\"

font \"Brand\"
  400 = \"assets/brand.ttf\"

component Showcase
  props
    warm: boolean
    muted: boolean
    n: number

  view
    column gap=8 padding=12 color=(warm ? \"#a04020\" : \"#2040a0\") color-scheme=\"light\" id=\"root_col\"
      row gap=6 align-items=\"center\"
        text \"Unsized first\" id=\"u1\"
        spacer
        text `Value ${n}` font-size=18 font-family=\"Brand\" font-weight=400 text-transform=\"uppercase\" text-decoration=\"underline\" id=\"t_brand\"
      box role=\"group\" padding=8 border-width=2 border-radius=\"8 4 8 4\" box-shadow=\"0 2 6 #00000033\" background-image=\"linear-gradient(to bottom, #112233, #445566)\" opacity=0.9 rotate=5
        text \"Inside box\" visibility=\"hidden\"
        text \"Visible override\" visibility=\"visible\" label=(warm ? \"Warm\" : \"Cool\")
      stack width=120 height=80
        box width=120 height=80 background-color=(warm ? \"#eeeeee\" : \"#dddddd\")
        text \"Pinned\" top=4 right=4 font-size=12
      image \"assets/hero.png\" width=64 height=32 fit=\"cover\"
      symbol \"close\" width=24
      svg viewBox=\"0 0 24 24\" width=24
        rect x=2 y=2 width=20 height=20 fill=\"currentColor\"
      button label=\"Static button\" disabled=true role=\"radio\" checked=true
        text \"Static\" font-size=14
      text \"Welcome back\" font-size=16 id=\"tagged\"
      text-motion target=\"tagged\" y=4 opacity=0.7
        text-range unit=\"word\" modify-from=0 modify-to=0.5
    text \"Second root unsized\" id=\"root_two\"
";
    let files = [("main.pr", main), ("showcase.pr", showcase)];
    let assets = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 128 },
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 64, height: 32 }, bytes: 256 },
    ];
    let drawings = [Drawing {
        set: "lucide",
        name: "x",
        width: 24.0,
        height: 24.0,
        body: r#"<path fill="none" stroke="currentColor" stroke-linecap="round" stroke-linejoin="round" stroke-width="2" d="M18 6L6 18M6 6l12 12"/>"#,
    }];
    let (plan, _, scene) = compile_with_scene_in(&files, &assets, &drawings, "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    let comp = ComponentId(0);
    let roots: Vec<_> = t.elements.iter().filter(|row| row.component == comp && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })).collect();
    assert_eq!(roots.len(), 2, "both top-level elements are Instance roots under ObjectId(0)");
    let unders = t.elements.iter().filter(|row| row.component == comp && matches!(row.at, ElementAt::Under { .. })).count();
    assert!(unders >= 10, "all nested elements are Under rows: {unders}");
    assert!(scene.file.is_empty(), "wholly command-made display component emits no .riv bytes");
    assert!(scene.addresses.components().is_empty(), "empty-surface build carries no artboard addresses");
    let encoded = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
    let decoded = primer_plan::decode_plan(&encoded).expect("plan decodes");
    assert_eq!(decoded.assets, plan.assets());
    assert_eq!(decoded.transitions, plan.transitions());
}

/// Placing a wholly-made component emits `ArmRoute::Created` (`is_placed()`),
/// `Seat`, `site_constants`, and `site_targets`; writes zero hosts, fits,
/// lent rows, or nested inputs; keeps a minimal artboard for the placed child
/// (only artboard records, no view elements) so the editor canvas can open it
/// alone while keeping its assets and keeping artboard numbering sequential.
#[test]
fn placed_use_emits_placed_arm_site_rows_and_minimal_child_artboard() {
    use primer_compile::{Asset, AssetKind, compile_with_scene_in};
    use primer_plan::{ArmRoute, ElementAt};

    let main = "\
use Page from \"page\"
use Second from \"second\"

routes nav
  home \"/\"
  other \"/other\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page
      if e.name == \"other\"
        Second
";
    let card = "\
font \"CardFont\"
  400 = \"assets/card.ttf\"

component Card
  props
    title: string

  view
    column padding=8 background-color=\"#eeeeee\"
      text title font-size=16 font-family=\"CardFont\"
      image \"assets/thumb.png\" width=32 height=32
";
    let page = "\
use Card from \"card\"

component Page
  state wide = true
  state hide = false

  view
    column gap=8
      Card(title=\"One\") width=120 margin=4 id=\"first_card\"
      Card(title=\"Two\") width=(wide ? 160 : 80)
      box role=(hide ? \"image\" : \"group\") label=\"Wrap\"
        Card(title=\"Hidden\")
";
    let second = "\
component Second
  view
    column
      text \"Second\" font-size=16
";
    let files = [("main.pr", main), ("page.pr", page), ("card.pr", card), ("second.pr", second)];
    let assets = [
        Asset { path: "assets/card.ttf", kind: AssetKind::Font, bytes: 128 },
        Asset { path: "assets/thumb.png", kind: AssetKind::Picture { width: 32, height: 32 }, bytes: 256 },
    ];
    let (plan, _, scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    let find_comp = |name: &str| {
        (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    let card_comp = find_comp("Card");
    let page_comp = find_comp("Page");
    let _second_comp = find_comp("Second");

    // Card, Page, and Second are wholly command-made, emitting zero `.riv` scene bytes
    // and empty views addresses; placed uses write no host.
    assert!(
        t.elements.iter().any(|row| row.component == card_comp && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
        "Card roots are ElementAt::Instance under ObjectId(0)"
    );
    assert!(scene.file.is_empty(), "wholly command-made Experience emits zero .riv scene bytes");
    assert!(scene.addresses.components().is_empty(), "empty-surface build emits zero component addresses");
    assert!(scene.addresses.page().is_none(), "empty-surface build emits no page address");

    // Every use region in Page has ArmRoute::Created, a Seat, and placed arms carry site_constants and site_targets.
    let page_regions = t.regions_of(page_comp).expect("Page regions");
    assert_eq!(page_regions.len(), 3);
    for (idx, region) in page_regions.iter().enumerate() {
        assert!(region.seat.is_some(), "placed use region {idx} has a Seat");
        let region_id = primer_plan::RegionId(t.components[page_comp.index()].regions.start + u32::try_from(idx).unwrap());
        let arms = t.arms_of(region_id).expect("arms");
        assert!(arms.iter().all(|arm| arm.route == ArmRoute::Created && arm.is_placed()), "region {idx} arm is placed");
    }
    assert!(!t.site_constants.is_empty(), "static width/margin/id emit site_constants");
    assert!(!t.site_targets.is_empty(), "dynamic width and dynamic screen-reader hiding emit site_targets");

    // Assets referenced only by the unartboarded Card are still present in the scene file.
    assert!(scene.assets.iter().any(|asset| matches!(asset, primer_plan::SceneAsset::Font { path } if path == "assets/card.ttf")));
    assert!(scene.assets.iter().any(|asset| matches!(asset, primer_plan::SceneAsset::Picture { path, .. } if path == "assets/thumb.png")));

    // Round-trip through primer-views.
    let encoded = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
    let decoded = primer_plan::decode_plan(&encoded).expect("plan decodes");
    assert_eq!(decoded.assets, plan.assets());
    assert_eq!(decoded.transitions, plan.transitions());
}

/// Each use-site gate keeps its site on the host route (`HostAddress`,
/// `ArmRoute::File`) and keeps the target component in the scene file.
#[test]
fn placed_use_gates_keep_site_on_host_and_target_in_file() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, ElementAt};

    let main_plain = "\
use Page from \"page\"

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
      Page
";
    let child = "\
component Child
  view
    column
      text \"Child\" font-size=16
";
    let assert_host_kept = |label: &str, files: &[(&str, &str)], parent_name: &str, child_name: &str| {
        let (plan, _, scene) = compile_with_scene_in(files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{label}: {}", refused.text(files)));
        let t = plan.tables();
        let find_comp = |name: &str| {
            (0..t.components.len())
                .map(|at| ComponentId(u32::try_from(at).unwrap()))
                .find(|one| t.string(t.components[one.index()].name) == Some(name))
                .unwrap_or_else(|| panic!("{label}: missing {name}"))
        };
        let parent_comp = find_comp(parent_name);
        let child_comp = find_comp(child_name);
        let parent_addr = scene.addresses.component(parent_comp).unwrap_or_else(|| panic!("{label}: missing {parent_name} addr"));
        assert!(
            parent_addr.hosts().iter().any(|host| host.component == child_comp),
            "{label}: {parent_name} must keep a HostAddress for {child_name}"
        );
        let child_made = t.elements.iter().filter(|row| row.component == child_comp && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })).count();
        assert_eq!(child_made, 0, "{label}: {child_name} must stay in the scene file");
        assert!(scene.addresses.component(child_comp).is_some(), "{label}: {child_name} must keep its artboard");
        assert!(
            t.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == child_comp) && arm.route == ArmRoute::File),
            "{label}: arm showing {child_name} must stay ArmRoute::File"
        );
    };

    // 1. `transition=` on the use (U2 lifted): `Child` is placed with no host.
    let with_transition = "use Child from \"child\"\ncomponent Page\n  view\n    column\n      Child transition=\"width 200ms linear\"\n";
    let tr_files = [("main.pr", main_plain), ("page.pr", with_transition), ("child.pr", child)];
    let (tr_plan, _, tr_scene) = compile_with_scene_in(&tr_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("transition: {}", refused.text(&tr_files)));
    let trt = tr_plan.tables();
    let _tr_page = (0..trt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| trt.string(trt.components[one.index()].name) == Some("Page"))
        .expect("Page");
    let tr_child = (0..trt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| trt.string(trt.components[one.index()].name) == Some("Child"))
        .expect("Child");
    assert!(tr_scene.file.is_empty() && tr_scene.addresses.components().is_empty(), "Child with transition= on use is placed with no scene file");
    assert!(
        trt.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == tr_child) && arm.route == ArmRoute::Created),
        "arm showing Child with transition= takes ArmRoute::Created"
    );

    // 2. `scroll` as holder: `ScrollAsHolder` gate is lifted, so `Child` is placed.
    let in_scroll = "use Child from \"child\"\ncomponent Page\n  view\n    scroll height=100\n      Child\n";
    let in_scroll_files = [("main.pr", main_plain), ("page.pr", in_scroll), ("child.pr", child)];
    let (placed_plan, _, placed_scene) = compile_with_scene_in(&in_scroll_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("scroll_as_holder: {}", refused.text(&in_scroll_files)));
    let pt = placed_plan.tables();
    let _page_comp = (0..pt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| pt.string(pt.components[one.index()].name) == Some("Page"))
        .expect("Page");
    let child_comp = (0..pt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| pt.string(pt.components[one.index()].name) == Some("Child"))
        .expect("Child");
    assert!(placed_scene.file.is_empty() && placed_scene.addresses.components().is_empty(), "Child placed inside scroll emits zero .riv scene bytes");
    assert!(
        pt.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == child_comp) && arm.route == ArmRoute::Created),
        "arm showing Child inside scroll takes ArmRoute::Created"
    );

    // 3. Holder text before first seat: `HolderTextBeforeFirstSeat` is lifted,
    // so `Child` first in `column "Heading"` is now placed with no host.
    let holder_text = "use Child from \"child\"\ncomponent Page\n  view\n    column \"Heading\"\n      Child\n";
    let ht_files = [("main.pr", main_plain), ("page.pr", holder_text), ("child.pr", child)];
    let (ht_plan, _, ht_scene) = compile_with_scene_in(&ht_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&ht_files)));
    let htt = ht_plan.tables();
    let _ht_page = (0..htt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| htt.string(htt.components[one.index()].name) == Some("Page"))
        .expect("Page");
    let ht_child = (0..htt.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| htt.string(htt.components[one.index()].name) == Some("Child"))
        .expect("Child");
    assert!(ht_scene.file.is_empty() && ht_scene.addresses.components().is_empty(), "Child is placed with no scene file");
    assert!(
        htt.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == ht_child) && arm.route == ArmRoute::Created),
        "arm showing Child takes ArmRoute::Created"
    );

    // 4. `if` arm holding a `move`-keyed `HostChild` followed by `Child`:
    //    Stage 5 Cut 7 lifted the final `Use` subcase, so BOTH `HostChild` and `Child` are placed with zero hosts!
    let main_seat = "\
use Page from \"page\"
use HostChild from \"host\"
use FlyPeer from \"fly_peer\"

routes nav
  home \"/\"
  host_screen \"/host\"
  fly_peer \"/fly_peer\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page
      if e.name == \"host_screen\"
        HostChild
      if e.name == \"fly_peer\"
        FlyPeer presentation=\"custom\"
";
    let fly_peer_stub = "component FlyPeer\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=80 height=40\n";
    let host_stub = "component HostChild\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=40 height=20\n      text \"Host\" font-size=16\n";
    let after_file_region = "\
use Child from \"child\"
use HostChild from \"host\"
component Page
  state on = true
  view
    column
      if on
        column
          HostChild
      Child
";
    let seat_files = [("main.pr", main_seat), ("page.pr", after_file_region), ("child.pr", child), ("host.pr", host_stub), ("fly_peer.pr", fly_peer_stub)];
    let (seat_plan, _, seat_scene) = compile_with_scene_in(&seat_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&seat_files)));
    let st = seat_plan.tables();
    let seat_page = (0..st.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| st.string(st.components[one.index()].name) == Some("Page"))
        .expect("Page");
    assert!(seat_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes");
    assert!(seat_scene.addresses.component(seat_page).is_none(), "Page places both HostChild and Child with zero hosts");
    assert!(st.arms.iter().all(|arm| arm.route == ArmRoute::Created), "every arm takes ArmRoute::Created");
    let _ = assert_host_kept;

    // 5. Flown in a `custom` row (`shared-element=` matched across routes):
    // `First`'s `Child shared-element="hero"` is placed with no host and
    // carries `LayoutCssStyleBase::flightKeyPropertyKey` in `site_constants`.
    let main_move = "\
use First from \"first\"
use Second from \"second\"

routes nav
  first \"/\"
  second \"/second\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"first\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First
      if e.name == \"second\"
        Second presentation=\"custom\"
";
    let first_flown = "use Child from \"child\"\ncomponent First\n  view\n    column\n      Child id=\"hero\" shared-element=\"hero\" width=40\n";
    let second_flown = "component Second\n  view\n    column\n      box id=\"hero\" shared-element=\"hero\" width=80 height=40 background-color=#336699\n";
    let flown_files = [("main.pr", main_move), ("first.pr", first_flown), ("second.pr", second_flown), ("child.pr", child)];
    let (fl_plan, _, fl_scene) = compile_with_scene_in(&flown_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("flown_in_move: {}", r.text(&flown_files)));
    let flt = fl_plan.tables();
    let find_fl = |name: &str| {
        (0..flt.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| flt.string(flt.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("flown_in_move: missing {name}"))
    };
    let fl_first = find_fl("First");
    let fl_second = find_fl("Second");
    let fl_child = find_fl("Child");
    let flight_key_prop = primer_compile::engine_keys::key_for_symbol("LayoutCssStyleBase::flightKeyPropertyKey")
        .expect("flightKeyPropertyKey");
    let hero_hash = primer_plan::property::flight_key_hash("hero");
    assert!(fl_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for presentation=\"custom\"");
    assert!(fl_scene.addresses.component(fl_first).is_none(), "flown Child is placed with no host");
    assert!(
        flt.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == fl_child) && arm.route == ArmRoute::Created && arm.is_placed()),
        "arm showing flown Child takes ArmRoute::Created (placed)"
    );
    assert!(
        flt.site_constants.iter().any(|sc| sc.property == flight_key_prop && sc.value == primer_plan::EngineValue::Unsigned(hero_hash)),
        "placed flown Child emits hashed flightKey in site_constants: {:?}",
        flt.site_constants
    );
    assert!(
        flt.elements.iter().any(|row| row.component == fl_first && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
        "First is wholly made on the command route"
    );
    assert!(
        flt.elements.iter().any(|row| row.component == fl_second && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
        "Second is wholly made on the command route"
    );
    assert!(
        flt.constants.iter().any(|c| c.property == flight_key_prop && c.value == primer_plan::EngineValue::Unsigned(hero_hash)),
        "Second's flown box emits hashed flightKey in element constants"
    );

    // 6. Carried use (`transferable` component carried across a `custom` step by
    // matching `shared-element=`): both ends take `ArmRoute::Created`
    // with no `NestedArtboard` host and record transferable shared_elements.
    let child_transferable = "\
component Child transferable
  view
    column
      text \"Child\" font-size=16
";
    let second_carried = "use Child from \"child\"\ncomponent Second\n  view\n    column\n      Child id=\"hero\" shared-element=\"hero\" width=80\n";
    let carried_files = [("main.pr", main_move), ("first.pr", first_flown), ("second.pr", second_carried), ("child.pr", child_transferable)];
    let (carried_plan, _, carried_scene) = compile_with_scene_in(&carried_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("carried_use_placed: {}", r.text(&carried_files)));
    let ct = carried_plan.tables();
    let find_ct = |name: &str| {
        (0..ct.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| ct.string(ct.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let c_first = find_ct("First");
    let c_second = find_ct("Second");
    let c_child = find_ct("Child");
    assert!(carried_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for carried move");
    assert!(carried_scene.addresses.page().is_none(), "carried move carries no PageAddress");
    assert!(carried_scene.addresses.component(c_first).is_none(), "First places carried Child with no host");
    assert!(carried_scene.addresses.component(c_second).expect("Second step-only addr").hosts().is_empty(), "Second places carried Child with no host");
    assert!(
        ct.arms.iter().filter(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == c_child)).all(|arm| arm.route == ArmRoute::Created),
        "both carried uses of Child take ArmRoute::Created"
    );
    assert!(carried_scene.addresses.component(c_second).expect("Second addr").timing().is_some(), "Second preserves presentation timing");
    assert!(ct.shared_elements_of(c_first).iter().any(|r| r.transferable == Some(c_child)), "First records transferable shared element");
    assert!(ct.shared_elements_of(c_second).iter().any(|r| r.transferable == Some(c_child)), "Second records transferable shared element");
}

/// Every key in `USE_PLACEMENT`, `id=`, and both static and dynamic
/// screen-reader hiding compile with zero faults on the placed route
/// (`compile_with_scene_in`) and round-trip through `primer-plan`.
#[test]
fn placed_use_accepts_every_use_placement_key_id_and_hiding_without_fault() {
    use primer_compile::compile_with_scene_in;

    let main = "\
use Page from \"page\"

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
      Page
";
    let card = "\
component Card
  view
    box background-color=\"#dddddd\"
      text \"Card\" font-size=14
";
    let page = "\
use Card from \"card\"

component Page
  state dyn = 12
  state hide = false

  view
    column gap=4
      Card id=\"u_sizes\" width=100 height=40 min-width=50 max-width=200 min-height=20 max-height=80 aspect-ratio=2
      Card id=\"u_margins\" margin=4 margin-top=6 margin-right=8 margin-bottom=10 margin-left=12
      Card id=\"u_flex\" flex=1 align-self=\"center\"
      Card id=\"u_flex_parts\" flex-grow=2 flex-shrink=0 flex-basis=60
      stack width=120 height=80
        Card id=\"u_flow\"
        Card id=\"u_pins\" top=2 right=4 bottom=6 left=8
      Card id=\"u_dyn_sizes\" width=dyn height=dyn min-width=dyn max-width=dyn min-height=dyn max-height=dyn
      Card id=\"u_dyn_margins\" margin=dyn align-self=(hide ? \"flex-start\" : \"flex-end\") flex-grow=(hide ? 1 : 2) flex-shrink=(hide ? 0 : 1) flex-basis=dyn
      stack width=120 height=80
        Card id=\"u_dyn_pins\" top=dyn right=dyn bottom=dyn left=dyn
      button label=\"Static wrap\"
        Card
      box role=(hide ? \"image\" : \"group\") label=\"Dynamic wrap\"
        Card
";
    let files = [("main.pr", main), ("page.pr", page), ("card.pr", card)];
    for (label, compiled) in [
        ("placed", compile_with_scene_in(&files, &[], &[], "main", &HEADER)),
    ] {
        let (plan, _, _scene) = compiled.unwrap_or_else(|refused| panic!("{label}: {}", refused.text(&files)));
        let encoded = primer_plan::encode_plan(plan.tables()).unwrap_or_else(|err| panic!("{label} encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&encoded).unwrap_or_else(|err| panic!("{label} decode: {err:?}"));
        assert_eq!(decoded.assets, plan.assets(), "{label} round-trip");
        assert_eq!(decoded.transitions, plan.transitions(), "{label} round-trip");
    }
}

/// Lifting `nested_choice_in_created_arm` and `choice_in_made_component` (and,
/// in the arms lane, `press` and `bound_state_machine`), with `video` added,
/// brings the ledger to 21 gates and routes:
/// - nested `if`, nested `match`, two-deep nested `if`, and first/after-text/after-region
///   seats inside a created arm to `ArmRoute::Created`;
/// - made components holding top-level `if`/`match` (`ObjectId(0)`) and nested
///   `if`/`match` under made elements to `ArmRoute::Created` with zero view
///   records in their artboard;
/// - placed uses of components with a top-level `if` (placed in normal holders,
///   host-kept inside a `stack` or screen-reader-hiding parent);
/// - instance-made elements (`compile_with_scene_made_in`) holding an `if` or `match`.
#[test]
fn e1_lifted_nested_choices_made_components_and_instance_made_routes() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, ElementAt};

    let main_plain = "\
use Page from \"page\"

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
      Page
";
    let find_comp = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    let round_trip = |label: &str, plan: &primer_plan::Plan, _scene: &primer_compile::Scene| {
        let encoded = primer_plan::encode_plan(plan.tables()).unwrap_or_else(|err| panic!("{label} encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&encoded).unwrap_or_else(|err| panic!("{label} decode: {err:?}"));
        assert_eq!(decoded.assets, plan.assets(), "{label} round-trip");
        assert_eq!(decoded.transitions, plan.transitions(), "{label} round-trip");
    };

    // 1. Nested `if`, nested `match`, two-deep nested `if`, first child, after text,
    //    and right after another region inside created arms.
    let page_host = "use Tile from \"tile\"\ncomponent Page\n  view\n    column\n      Tile\n";
    let tile_nested = "\
component Tile
  state outer = true
  state mid = true
  state deep = true
  state a = true
  state b = true
  state who: option<string> = some(\"Ada\")

  view
    column id=\"holder\"
      text \"Fixed\"
      if outer
        column id=\"outer_col\"
          if a
            text \"First\" font-size=16
          if b
            text \"AfterRegion\" font-size=16
          text \"MidText\" font-size=16
          match who
            case none
              text \"Guest\" font-size=16
            case some(name) => text name font-size=16
          if mid
            column id=\"mid_col\"
              if deep
                text \"TwoDeep\" font-size=16
              text \"MidTail\" font-size=16
          text \"OuterTail\" font-size=16
";
    let nested_files = [("main.pr", main_plain), ("page.pr", page_host), ("tile.pr", tile_nested)];
    let (plan, _, scene) = compile_with_scene_in(&nested_files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&nested_files)));
    let t = plan.tables();
    let tile = find_comp(t, "Tile");
    let regions = t.regions_of(tile).expect("Tile regions");
    assert_eq!(regions.len(), 6, "outer + a + b + match + mid + deep");
    let start = t.components[tile.index()].regions.start;
    for (offset, region) in regions.iter().enumerate() {
        assert!(region.seat.is_some(), "region {offset} has a Seat");
        for arm in t.arms_of(RegionId(start + u32::try_from(offset).unwrap())).expect("arms") {
            assert_eq!(arm.route, ArmRoute::Created, "region {offset} arm is Created");
        }
    }
    assert!(t.object_arms.iter().all(|row| row.component != tile), "no object_arms for Tile");
    assert!(scene.file.is_empty() && scene.addresses.components().is_empty(), "empty-surface build emits no ArmAddress for Tile");
    round_trip("nested created arms", &plan, &scene);

    // 2. Made component holding top-level `if` alone (`ObjectId(0)`), top-level `match`,
    //    and `if` under a made element (including unsized text after a conditional arm).
    let top_if_only = "\
component Page
  state on = true
  view
    if on
      text \"TopOnly\" font-size=16
";
    let (plan_top, _, scene_top) = compile_with_scene_in(&[("main.pr", main_plain), ("page.pr", top_if_only)], &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&[("main.pr", main_plain), ("page.pr", top_if_only)])));
    let pt = plan_top.tables();
    let page_top = find_comp(pt, "Page");
    let top_regions = pt.regions_of(page_top).expect("regions");
    assert_eq!(top_regions.len(), 1);
    assert_eq!(top_regions[0].object, ObjectId(0));
    assert_eq!(top_regions[0].seat, Some(primer_plan::Seat { after: None, order: 0 }));
    assert_eq!(pt.arms_of(RegionId(pt.components[page_top.index()].regions.start)).unwrap()[0].route, ArmRoute::Created);
    assert!(scene_top.file.is_empty() && scene_top.addresses.components().is_empty(), "top-level-if-only made component emits no .riv bytes");
    round_trip("made top-level if only", &plan_top, &scene_top);

    let made_choices = "\
component Page
  state on = true
  state inner = true
  state who: option<string> = some(\"Ada\")
  view
    if on
      text \"TopIf\"
    match who
      case none
        text \"None\" font-size=16
      case some(name) => text name font-size=16
    column
      if inner
        text \"NestedIf\"
      text \"UnconditionalSizer\"
";
    let (plan_mc, _, scene_mc) = compile_with_scene_in(&[("main.pr", main_plain), ("page.pr", made_choices)], &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&[("main.pr", main_plain), ("page.pr", made_choices)])));
    let mct = plan_mc.tables();
    let page_mc = find_comp(mct, "Page");
    let mc_regions = mct.regions_of(page_mc).expect("regions");
    assert_eq!(mc_regions.len(), 3, "top if + top match + nested if");
    assert_eq!(mc_regions[0].object, ObjectId(0));
    assert_eq!(mc_regions[1].object, ObjectId(0));
    assert_ne!(mc_regions[2].object, ObjectId(0));
    let mc_start = mct.components[page_mc.index()].regions.start;
    for offset in 0..mc_regions.len() {
        assert!(mc_regions[offset].seat.is_some());
        for arm in mct.arms_of(RegionId(mc_start + u32::try_from(offset).unwrap())).unwrap() {
            assert_eq!(arm.route, ArmRoute::Created);
        }
    }
    assert!(scene_mc.file.is_empty() && scene_mc.addresses.components().is_empty(), "made component with top/nested choices emits no .riv bytes");
    round_trip("made component with top and nested choices", &plan_mc, &scene_mc);

    // 3. Placed use of a component with a top-level `if`: placed in a normal column,
    //    inside a `stack`, and under a screen-reader-hiding parent (`TopLevelChoice` lifted).
    let top_badge = "component Badge\n  props\n    on: boolean\n  view\n    if on\n      text \"Badge\" font-size=14\n";
    let page_normal = "use Badge from \"badge\"\ncomponent Page\n  view\n    column\n      Badge(on=true)\n";
    let (plan_pu, _, scene_pu) = compile_with_scene_in(
        &[("main.pr", main_plain), ("page.pr", page_normal), ("badge.pr", top_badge)],
        &[],
        &[],
        "main",
        &HEADER,
    )
    .unwrap();
    let _badge_pu = find_comp(plan_pu.tables(), "Badge");
    let _page_pu = find_comp(plan_pu.tables(), "Page");
    assert!(scene_pu.file.is_empty() && scene_pu.addresses.components().is_empty(), "Badge with top-level if is placed with no .riv bytes");
    assert!(plan_pu.tables().arms.iter().any(|arm| arm.is_placed()), "Badge use arm is placed");
    round_trip("placed top-level-if component", &plan_pu, &scene_pu);

    for (label, page_src) in [
        ("in stack", "use Badge from \"badge\"\ncomponent Page\n  view\n    stack\n      box width=80 height=40\n      Badge(on=true)\n"),
        ("in hidden parent", "use Badge from \"badge\"\ncomponent Page\n  view\n    button label=\"Wrap\"\n      Badge(on=true)\n"),
    ] {
        let files = [("main.pr", main_plain), ("page.pr", page_src), ("badge.pr", top_badge)];
        let (plan_hk, _, scene_hk) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{label}: {}", refused.text(&files)));
        let _page_hk = find_comp(plan_hk.tables(), "Page");
        assert!(
            scene_hk.file.is_empty() && scene_hk.addresses.components().is_empty(),
            "{label}: top-level-if Badge is placed with no .riv bytes"
        );
        assert!(!plan_hk.tables().site_constants.is_empty(), "{label}: top-level-if Badge emits site_constants");
        round_trip(label, &plan_hk, &scene_hk);
    }
}

/// Every placement the checker accepts for `press=` compiles through check and
/// emit with zero compiler faults, marks `LayoutCssStyle.pressable = 1` (or
/// `TextValueRun.pressable = true` for styled runs), emits no
/// `StateMachineListenerBase` for presses, and writes no `StateMachineBase` on
/// a component whose only interactive feature is `press=`.
#[test]
fn every_press_placement_checks_emits_pressable_and_omits_press_listeners() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::ArmRoute;

    const MAIN: &str = "\
use Plain from \"plain\"
use Faded from \"faded\"

routes nav
  plain \"/\"
  faded \"/faded\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"plain\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"plain\"
        Plain
      if e.name == \"faded\"
        Faded  presentation=\"fade\"
";
    const PLAIN: &str = r##"use Chip from "chip"
use ItemRow from "item"

component Plain
  state shown = true
  state mode: option<string> = some("go")
  state locked = false
  state n = 0
  derive items = ["a", "b"]

  action bump
    n = n + 1

  view
    column gap=8 press=bump
      box press=bump
        text "In box" press=bump
      button press=bump disabled=true
        text "Fixed disabled"
      button press=bump disabled=locked
        text "Bound disabled"
      if shown
        button press=bump
          text "In if" font-size=16
      else
        box press=bump
          text "In else" font-size=16
      match mode
        case some(s)
          button press=bump
            text s font-size=16
        case none
          text "None" font-size=16
      Chip(on_pick=bump)
      for item in items key=item
        ItemRow(title=item, on_pick=bump)
"##;
    const CHIP: &str = r##"component Chip
  props
    on_pick: action

  view
    button press=on_pick
      text "Chip" font-size=16
"##;
    const ITEM: &str = r##"component ItemRow
  props
    title: string
    on_pick: action
  state open = true

  view
    column
      button press=on_pick
        text title font-size=16
      if open
        button press=on_pick
          text "Detail" font-size=12
"##;
    const FADED: &str = r##"keyframes pulse
  "pip"
    0ms opacity=1
    200ms opacity=0.5

component Faded
  state shown = true
  state n = 0

  animator
    layer pip
      entry
        to idle
      state idle animation="pulse infinite alternate"

  action bump
    n = n + 1

  view
    column
      text "Pip" id="pip"
      if shown
        button press=bump
          text "Faded arm" font-size=16
"##;
    let files = [("main.pr", MAIN), ("plain.pr", PLAIN), ("chip.pr", CHIP), ("item.pr", ITEM), ("faded.pr", FADED)];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();

    // Every `if`/`else`/`match` arm in Plain, ItemRow, and Faded takes `ArmRoute::Created`.
    for arm in &t.arms {
        if matches!(arm.shows, primer_plan::Shows::Object(_)) {
            assert_eq!(arm.route, ArmRoute::Created, "press arm should take ArmRoute::Created: {arm:?}");
        }
    }

    // Stage 8b-1 emits zero `.riv` scene bytes even with `presentation="fade"`
    // and `animator`, so there are zero `StateMachineListenerBase` or
    // `StateMachineBase` records emitted for presses.
    assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes");
    assert!(scene.addresses.page().is_none());
    assert!(
        scene.addresses.components().iter().all(|c| {
            c.artboard == 0
                && c.global == 0
                && c.objects().is_empty()
                && c.properties().is_empty()
                && c.handlers().is_empty()
                && c.arms().is_empty()
                && c.hosts().is_empty()
                && c.fields().is_empty()
        }),
        "empty-surface compile carries only fade/step metadata, zero scene-file hosts or listeners: {:?}",
        scene.addresses.components()
    );

    // `Plain`, `Chip`, and `ItemRow` are wholly made, so all their pressable elements
    // land in `constants` (with `pressable = 1`); `Faded` stays in the file.
    let is_pressable_key = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("LayoutCssStyleBase::pressablePropertyKey");
    let created_pressable = t
        .constants
        .iter()
        .filter(|c| is_pressable_key(c.property) && matches!(c.value, primer_plan::EngineValue::Unsigned(1)))
        .count();
    assert!(created_pressable >= 12, "created pressable elements set pressable = 1: {created_pressable}");

    // Whole-component made route (`compile_with_scene_in`) accepts `press=` and sets `pressable = 1`.
    let made_main = "use Made from \"made\"\nroutes nav\n  home \"/\"\nevent client started()\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Made\n";
    let made_comp = "component Made\n  state n = 0\n  action bump\n    n = n + 1\n  view\n    column\n      button press=bump\n        text \"Go\" font-size=16\n";
    let made_files = [("main.pr", made_main), ("made.pr", made_comp)];
    let (made_plan, _, _) = compile_with_scene_in(&made_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&made_files)));
    let mt = made_plan.tables();
    assert!(mt.elements.iter().any(|row| matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })), "Made component takes command route");
    assert!(
        mt.constants.iter().any(|c| is_pressable_key(c.property) && matches!(c.value, primer_plan::EngineValue::Unsigned(1))),
        "made component button sets pressable = 1"
    );

    // Styled run with `press=` inside a paragraph takes the command route by default,
    // sets `TextValueRun.pressable = true` on the pressed run alone, and emits no
    // `StateMachineBase` or `StateMachineListenerBase`.
    let run_main = "use Para from \"para\"\nroutes nav\n  home \"/\"\nevent client started()\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Para\n";
    let run_para = "component Para\n  state n = 0\n  action bump\n    n = n + 1\n  view\n    column\n      text\n        text \"Tap \"\n        text \"here\" press=bump\n";
    let run_files = [("main.pr", run_main), ("para.pr", run_para)];
    let (run_plan, _, run_scene) = compile_with_scene_in(&run_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&run_files)));
    let rt = run_plan.tables();
    assert!(rt.elements.iter().any(|row| matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })), "Para component takes command route");
    assert!(run_scene.file.is_empty(), "styled run press emits zero .riv scene bytes");
    assert!(run_scene.addresses.components().is_empty(), "styled run press emits no artboard addresses");
    let is_run_pressable = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("TextValueRunBase::pressablePropertyKey");
    let pressable_runs = rt
        .constants
        .iter()
        .filter(|c| is_run_pressable(c.property) && matches!(c.value, primer_plan::EngineValue::Bool(true)))
        .count();
    assert_eq!(pressable_runs, 1, "only the pressed run sets TextValueRun.pressable = true");
}

/// Lifted `TopLevelChoice` gate:
/// 1. Top-level `if`, `if`/`else`, and `match` in file-held components (plain,
///    `fade`-presented, `for`-row, and host-used) take `ArmRoute::Created` with
///    holder `ObjectId(0)` addressed to `board.top` and seats among loaded
///    artboard children.
/// 2. Placed uses of components with top-level `if`/`match` inside a `stack`
///    and under static or dynamic screen-reader hiding ancestors stay placed
///    and emit `site_constants` / `site_targets` for their arm roots.
#[test]
fn top_level_choice_lifted_in_file_held_components_and_placed_sites() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::ArmRoute;

    let find_comp = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let round_trip = |label: &str, plan: &primer_plan::Plan, _scene: &primer_compile::Scene| {
        let encoded = primer_plan::encode_plan(plan.tables()).unwrap_or_else(|err| panic!("{label} encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&encoded).unwrap_or_else(|err| panic!("{label} decode: {err:?}"));
        assert_eq!(decoded.assets, plan.assets(), "{label} round-trip");
        assert_eq!(decoded.transitions, plan.transitions(), "{label} round-trip");
    };

    // Part 1: File-held components (plain, fade-presented, for-row, host-used) with top-level choices.
    let main_part1 = r##"use Plain from "plain"
use Faded from "faded"

routes nav
  home "/"
  fade_page "/fade"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Plain
      if e.name == "fade_page"
        Faded  presentation="fade"
"##;
    let plain = r##"use RowItem from "row"

component Plain
  state a = true
  state b = false
  state who: option<string> = some("Ada")
  state items = [1, 2]

  view
    if a
      text "FirstTopIf" font-size=16
    text "LoadedBefore" font-size=16
    if b
      text "MidTrue" font-size=16
    else
      text "MidFalse" font-size=16
    match who
      case none
        text "MatchNone" font-size=16
      case some(name) => text name font-size=16
    text "LoadedAfter" font-size=16
    column
      for x in items key=x
        RowItem(flag=(x == 1))
"##;
    let row = r##"component RowItem
  props
    flag: boolean

  view
    if flag
      text "RowOn" font-size=14
    else
      text "RowOff" font-size=14
"##;
    let faded = r##"component Faded
  state on = true

  view
    text "FadeHead" font-size=16
    if on
      text "FadeTopIf" font-size=16
"##;
    let files1 = [("main.pr", main_part1), ("plain.pr", plain), ("row.pr", row), ("faded.pr", faded)];
    let (plan1, _, scene1) = compile_with_scene_in(&files1, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files1)));
    let t1 = plan1.tables();
    assert!(scene1.file.is_empty());
    for name in ["Plain", "RowItem", "Faded"] {
        let comp = find_comp(t1, name);
        let regions = t1.regions_of(comp).expect("regions");
        let start = t1.components[comp.index()].regions.start;
        for (idx, region) in regions.iter().enumerate() {
            let rid = RegionId(start + u32::try_from(idx).unwrap());
            let arms = t1.arms_of(rid).expect("arms");
            if arms.iter().all(|a| matches!(a.shows, primer_plan::Shows::Object(_))) {
                assert_eq!(region.object, ObjectId(0), "{name} region {idx} holder is ObjectId(0)");
                assert!(region.seat.is_some(), "{name} region {idx} has a Seat");
                assert!(arms.iter().all(|a| a.route == ArmRoute::Created), "{name} region {idx} arms are Created");
            }
        }
    }
    // Check Plain's seats: command-built siblings have `after: None` and preserve source order 0, 2, 3.
    let plain_id = find_comp(t1, "Plain");
    let plain_regions = t1.regions_of(plain_id).expect("Plain regions");
    assert_eq!(plain_regions[0].seat, Some(primer_plan::Seat { after: None, order: 0 }));
    assert_eq!(plain_regions[1].seat, Some(primer_plan::Seat { after: None, order: 2 }));
    assert_eq!(plain_regions[2].seat, Some(primer_plan::Seat { after: None, order: 3 }));
    round_trip("top-level choices", &plan1, &scene1);

    // Part 2: Placed uses of components with top-level choices in stacks and hiding ancestors.
    let main_part2 = r##"use Page from "page"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page
"##;
    let badge = r##"component Badge
  props
    on: boolean

  view
    if on
      text "BadgeOn" font-size=14
    else
      button disabled=true
        text "BadgeOff" font-size=14
"##;
    let note = r##"component Note
  props
    on: boolean

  view
    if on
      text "NoteOn" font-size=14
    else
      text "NoteOff" font-size=14
"##;
    let mixed = r##"component Mixed
  props
    who: option<string>

  view
    box width=60 height=30 background-color="#111111"
    match who
      case none
        text "NoWho" font-size=14
      case some(name) => text name font-size=14
"##;
    let page2 = r##"use Badge from "badge"
use Note from "note"
use Mixed from "mixed"

component Page
  state on = true
  state hide = false
  state who: option<string> = some("Ada")

  view
    column gap=8
      stack
        Badge(on=on)
        box width=80 height=40
      stack
        box width=80 height=40
        Badge(on=on)
      stack
        Mixed(who=who)
        box width=80 height=40
      box role="image" label="ImageWrap"
        Badge(on=on)
      button label="ButtonWrap"
        Note(on=on)
      box role=(hide ? "image" : "group") label="DynWrap"
        Badge(on=on)
"##;
    let files2 = [("main.pr", main_part2), ("page.pr", page2), ("badge.pr", badge), ("note.pr", note), ("mixed.pr", mixed)];
    let (plan2, _, scene2) = compile_with_scene_in(&files2, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files2)));
    let t2 = plan2.tables();
    let badge_id = find_comp(t2, "Badge");
    let note_id = find_comp(t2, "Note");
    let mixed_id = find_comp(t2, "Mixed");
    let page2_id = find_comp(t2, "Page");
    assert!(scene2.file.is_empty() && scene2.addresses.components().is_empty(), "Badge, Note, and Mixed are placed everywhere with zero .riv bytes");
    assert_eq!(plan2.instance_roots(badge_id).len(), 2, "Badge has 2 top-level arm roots");
    assert_eq!(plan2.instance_roots(note_id).len(), 2, "Note has 2 top-level arm roots");
    assert_eq!(plan2.instance_roots(mixed_id).len(), 3, "Mixed has 1 static root + 2 match arm roots");

    let pos_key = |k: u16| primer_compile::engine_keys::property_symbol_for_key(k) == Some("LayoutCssStyleBase::positionPropertyKey");
    let state_flags_key = |k: u16| primer_compile::engine_keys::property_symbol_for_key(k) == Some("SemanticDataBase::stateFlagsPropertyKey");
    let is_hidden_key = |k: u16| primer_compile::engine_keys::property_symbol_for_key(k) == Some("SemanticDataBase::isHiddenPropertyKey");

    let page2_regions = t2.regions_of(page2_id).expect("Page regions");
    assert_eq!(page2_regions.len(), 6, "six placed uses in Page");
    let p2_start = t2.components[page2_id.index()].regions.start;
    let arm_at = |i: u32| &t2.arms_of(RegionId(p2_start + i)).unwrap()[0];
    let arm_id_at = |i: u32| primer_plan::ArmId(page2_regions[i as usize].arms.start);
    for i in 0..6u32 {
        assert!(arm_at(i).is_placed(), "use {i} is placed");
    }
    // Use 0: Badge first in stack takes the stack's flow place, so neither arm root of its leading `if`/`else` floats.
    let sc0 = t2.site_constants_of(arm_id_at(0)).expect("sc0");
    let floated0: Vec<u32> = sc0.iter().filter(|c| pos_key(c.property) && c.value == primer_plan::EngineValue::Unsigned(2)).map(|c| c.root).collect();
    assert!(floated0.is_empty(), "Badge first in stack flows instead of floating: {floated0:?}");
    // Use 1: Badge second in stack floats, so BOTH its arm roots float (POSITION_ABSOLUTE = 2).
    let sc1 = t2.site_constants_of(arm_id_at(1)).expect("sc1");
    let floated1: Vec<u32> = sc1.iter().filter(|c| pos_key(c.property) && c.value == primer_plan::EngineValue::Unsigned(2)).map(|c| c.root).collect();
    assert_eq!(floated1, [0, 1], "Badge second in stack floats both arm roots");
    // Use 2: Mixed first in stack has static root 0 (flows) and match arm roots 1, 2 (both float).
    let sc2 = t2.site_constants_of(arm_id_at(2)).expect("sc2");
    let floated2: Vec<u32> = sc2.iter().filter(|c| pos_key(c.property) && c.value == primer_plan::EngineValue::Unsigned(2)).map(|c| c.root).collect();
    assert_eq!(floated2, [1, 2], "Mixed static root 0 flows while top-level match arm roots 1 and 2 float");
    // Use 3: Badge under static role="image" hiding box writes stateFlagsPropertyKey (HIDDEN=1<<8 on root 0, DISABLED|HIDDEN on root 1).
    let sc3 = t2.site_constants_of(arm_id_at(3)).expect("sc3");
    let hidden3: Vec<(u32, primer_plan::EngineValue)> = sc3.iter().filter(|c| state_flags_key(c.property)).map(|c| (c.root, c.value.clone())).collect();
    assert_eq!(
        hidden3,
        [
            (0, primer_plan::EngineValue::Unsigned(1 << 8)),
            (1, primer_plan::EngineValue::Unsigned((1 << 6) | (1 << 8))),
        ],
        "static role=image hiding sets stateFlagsPropertyKey preserving DISABLED on else button"
    );
    // Use 4: Note (no inner roles) under static button label= hides both top-level arm roots with HIDDEN.
    let sc4 = t2.site_constants_of(arm_id_at(4)).expect("sc4");
    let hidden4: Vec<(u32, primer_plan::EngineValue)> = sc4.iter().filter(|c| state_flags_key(c.property)).map(|c| (c.root, c.value.clone())).collect();
    assert_eq!(
        hidden4,
        [
            (0, primer_plan::EngineValue::Unsigned(1 << 8)),
            (1, primer_plan::EngineValue::Unsigned(1 << 8)),
        ],
        "static button hiding sets stateFlagsPropertyKey on text-only component arm roots"
    );
    // Use 5: Badge under dynamic hiding box writes site_targets on isHiddenPropertyKey for both arm roots.
    let dyn_roots: Vec<u32> = t2.site_targets.iter().filter(|st| st.arm == arm_id_at(5) && is_hidden_key(st.property)).map(|st| st.root).collect();
    assert_eq!(dyn_roots, [0, 1], "dynamic hiding targets both top-level arm roots");
    round_trip("placed top-level-choice uses", &plan2, &scene2);

    // Part 3 (U4 lifted): A component whose top-level `if` arm is a `Use` is
    // wholly made and placed (with `inherited.stack` forwarded through `Wrap`).
    let leaf = "component Leaf\n  view\n    text \"Leaf\" font-size=14\n";
    let wrap = "use Leaf from \"leaf\"\ncomponent Wrap\n  props\n    on: boolean\n  view\n    if on\n      Leaf\n";
    let page3 = "use Wrap from \"wrap\"\ncomponent Page\n  view\n    stack\n      box width=80 height=40\n      Wrap(on=true)\n";
    let files3 = [("main.pr", main_part2), ("page.pr", page3), ("wrap.pr", wrap), ("leaf.pr", leaf)];
    let (plan3, _, scene3) = compile_with_scene_in(&files3, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files3)));
    let _wrap_id = find_comp(plan3.tables(), "Wrap");
    let _page3_id = find_comp(plan3.tables(), "Page");
    assert!(
        scene3.file.is_empty() && scene3.addresses.components().is_empty(),
        "top-level if with Use arm is placed with zero .riv bytes"
    );
    round_trip("top-level if with use arm", &plan3, &scene3);
}

/// Lifted `SemanticStateBinding` (`semantic_state_binding`, UNIV-7604 / UNIV-8201):
/// every placement the checker accepts for dynamic `disabled=`, `checked=`, and
/// `hidden` (`SemanticDataBase::isDisabledPropertyKey` 1002,
/// `isCheckedPropertyKey` 998, `isHiddenPropertyKey` 1004) compiles through
/// check and emit on the command route (`ArmRoute::Created`, placed uses, and
/// instance-made elements) with exact property keys and `ValueKind`s.
#[test]
fn lifted_semantic_state_binding_placements_route_to_created_and_placed() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::property::ValueKind;
    use primer_plan::{ArmRoute, ElementAt};

    let main = r##"use Page from "page"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page
"##;
    let find_comp = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    let round_trip = |label: &str, plan: &primer_plan::Plan, _scene: &primer_compile::Scene| {
        let encoded = primer_plan::encode_plan(plan.tables()).unwrap_or_else(|err| panic!("{label} encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&encoded).unwrap_or_else(|err| panic!("{label} decode: {err:?}"));
        assert_eq!(decoded.assets, plan.assets(), "{label} round-trip");
        assert_eq!(decoded.transitions, plan.transitions(), "{label} round-trip");
    };
    let is_checked_key = |k: u16| primer_compile::engine_keys::property_symbol_for_key(k) == Some("SemanticDataBase::isCheckedPropertyKey");
    let is_disabled_key = |k: u16| primer_compile::engine_keys::property_symbol_for_key(k) == Some("SemanticDataBase::isDisabledPropertyKey");
    let is_hidden_key = |k: u16| primer_compile::engine_keys::property_symbol_for_key(k) == Some("SemanticDataBase::isHiddenPropertyKey");
    let state_flags_key = |k: u16| primer_compile::engine_keys::property_symbol_for_key(k) == Some("SemanticDataBase::stateFlagsPropertyKey");
    let is_semantic_type = |k: u16| primer_compile::engine_keys::type_symbol_for_key(k) == Some("SemanticDataBase");

    // 1. Every dynamic semantic-state placement inside created `if` and `match` arms.
    let page_arms = r##"style Btn
  background-color="#2563eb"
  :disabled
    background-color="#9ca3af"

style Card
  border-color="#cccccc"
  :checked
    border-color="#2f7d63"

component Page
  state open = true
  state locked = true
  state on = false
  state as_btn = true
  state as_img = false
  state caption = "Photo"
  state btn_lbl = "Outer"
  state mode: option<string> = some("a")

  action noop
    open = open

  view
    column gap=8
      if open
        column gap=4
          button disabled=locked class=Btn press=noop
            text "Btn" font-size=14
          box role="button" disabled=locked press=noop
            text "BoxBtn" font-size=14
          box role=(as_btn ? "button" : "group") disabled=locked label="DynBtn" press=noop
            text "DynBtnText" font-size=14
          button role="radio" checked=on disabled=true class=Card press=noop
            text "Radio" font-size=14
          box role="image" label=caption
            text "ImgChild" font-size=14
          box role=(as_img ? "image" : "group")
            text "VeilText" font-size=14
            box role="group" label="VeilChild"
              text "Nested" font-size=14
          button label=btn_lbl press=noop
            text "BtnFallback" font-size=14
      match mode
        case some(v)
          button role="radio" checked=on press=noop
            text v font-size=14
        case none
          button disabled=locked press=noop
            text "MatchBtn" font-size=14
      box role=(as_img ? "image" : "group") label="FileWrap"
        if open
          text "CreatedUnderFileVeil" font-size=14
"##;
    let files_arms = [("main.pr", main), ("page.pr", page_arms)];
    let (plan_arms, _, scene_arms) = compile_with_scene_in(&files_arms, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files_arms)));
    let t_arms = plan_arms.tables();
    let page_id = find_comp(t_arms, "Page");
    let regions = t_arms.regions_of(page_id).expect("Page regions");
    assert_eq!(regions.len(), 3, "if + match + nested if regions");
    for region in regions {
        for arm in &t_arms.arms[region.arms.start as usize..(region.arms.start + region.arms.len) as usize] {
            assert_eq!(arm.route, ArmRoute::Created, "every arm with dynamic semantic state takes ArmRoute::Created");
        }
    }
    let page_bt: Vec<_> = t_arms
        .binding_targets
        .iter()
        .filter(|bt| t_arms.bindings[bt.binding.index()].component == page_id)
        .collect();
    let checked_bt: Vec<_> = page_bt.iter().filter(|bt| is_checked_key(bt.property)).collect();
    let disabled_bt: Vec<_> = page_bt.iter().filter(|bt| is_disabled_key(bt.property)).collect();
    let hidden_bt: Vec<_> = page_bt.iter().filter(|bt| is_hidden_key(bt.property)).collect();
    assert_eq!(checked_bt.len(), 2, "if-arm radio + match-arm radio checked targets");
    assert!(checked_bt.iter().all(|bt| bt.property == 998 && bt.kind == ValueKind::CheckState), "isChecked uses key 998 and ValueKind::CheckState");
    assert_eq!(disabled_bt.len(), 4, "button + box role=button + dynamic role box + match button disabled targets");
    assert!(disabled_bt.iter().all(|bt| bt.property == 1002 && bt.kind == ValueKind::Bool), "isDisabled uses key 1002 and ValueKind::Bool");
    assert!(hidden_bt.len() >= 5, "box image + veil + veil children + button text_hidden + created under file veil: {}", hidden_bt.len());
    assert!(hidden_bt.iter().all(|bt| bt.property == 1004 && bt.kind == ValueKind::Bool), "isHidden uses key 1004 and ValueKind::Bool");
    // Every semantic state binding target lands on a `SemanticDataBase` object,
    // and the radio with static `disabled=true` keeps its `stateFlags` constant.
    for bt in checked_bt.iter().chain(&disabled_bt).chain(&hidden_bt) {
        let el = &t_arms.elements[bt.element.index()];
        let obj = &t_arms.element_objects[(el.objects.start + bt.position) as usize];
        assert!(is_semantic_type(obj.kind), "target {:?} must land on SemanticDataBase", bt);
    }
    let radio_has_disabled_const = checked_bt.iter().any(|bt| {
        let el = &t_arms.elements[bt.element.index()];
        let obj = &t_arms.element_objects[(el.objects.start + bt.position) as usize];
        t_arms.constants[obj.constants.start as usize..(obj.constants.start + obj.constants.len) as usize]
            .iter()
            .any(|c| state_flags_key(c.property) && c.value == primer_plan::EngineValue::Unsigned(1 << 6))
    });
    assert!(radio_has_disabled_const, "radio with static disabled=true and dynamic checked= keeps stateFlags DISABLED constant");
    round_trip("created arms semantic state placements", &plan_arms, &scene_arms);

    // 2. Placed uses and wholly-made components with dynamic disabled=, checked=, hidden,
    //    plus site_targets hiding (including the P3 dynamic-role parent case) and
    //    collision guard when a self-hiding root sits under a hiding parent.
    let radio_comp = r##"component RadioItem
  props
    on: boolean
    press: action
  view
    button role="radio" checked=on press=press
      text "Option" font-size=14
"##;
    let action_comp = r##"component ActionItem
  props
    locked: boolean
    press: action
  view
    button disabled=locked press=press
      text "Go" font-size=14
"##;
    let hide_comp = r##"component HideItem
  props
    caption: string
    as_img: boolean
  view
    column gap=4
      box role="image" label=caption
        text "InnerImg" font-size=14
      box role=(as_img ? "image" : "group")
        text "InnerVeil" font-size=14
"##;
    let self_hide_root = r##"component SelfHideRoot
  props
    caption: string
  view
    box role="image" label=caption
      text "RootImg" font-size=14
"##;
    let badge_comp = r##"component Badge
  props
    on: boolean
  view
    if on
      text "BadgeOn" font-size=14
    else
      button disabled=true
        text "BadgeOff" font-size=14
"##;
    let note_comp = r##"component Note
  view
    text "NoteText" font-size=14
"##;
    let page_placed = r##"use RadioItem from "radio"
use ActionItem from "action"
use HideItem from "hide"
use SelfHideRoot from "self_hide"
use Badge from "badge"
use Note from "note"

component Page
  state on = false
  state locked = true
  state caption = "Cap"
  state as_img = false
  state hide = false
  state btn_lbl = ""

  action noop
    on = not on

  view
    column gap=8
      RadioItem(on=on, press=noop)
      ActionItem(locked=locked, press=noop)
      HideItem(caption=caption, as_img=as_img)
      box role=(hide ? "image" : "group") label="DynWrap"
        Badge(on=on)
      button label=btn_lbl press=noop
        Note()
      box role=(hide ? "image" : "group") label="CollisionWrap"
        SelfHideRoot(caption=caption)
"##;
    let files_placed = [
        ("main.pr", main),
        ("page.pr", page_placed),
        ("radio.pr", radio_comp),
        ("action.pr", action_comp),
        ("hide.pr", hide_comp),
        ("self_hide.pr", self_hide_root),
        ("badge.pr", badge_comp),
        ("note.pr", note_comp),
    ];
    let (plan_placed, _, scene_placed) =
        compile_with_scene_in(&files_placed, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files_placed)));
    let tp = plan_placed.tables();
    let page_placed_id = find_comp(tp, "Page");
    assert!(scene_placed.file.is_empty() && scene_placed.addresses.components().is_empty(), "all semantic-state components are wholly made and placed with zero .riv bytes");
    for name in ["RadioItem", "ActionItem", "HideItem", "Badge", "Note", "SelfHideRoot"] {
        let cid = find_comp(tp, name);
        assert!(
            tp.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == cid) && arm.is_placed()),
            "{name} is wholly made and placed"
        );
    }
    let page_site_hidden: Vec<_> = tp
        .site_targets
        .iter()
        .filter(|st| tp.bindings[st.binding.index()].component == page_placed_id && is_hidden_key(st.property))
        .collect();
    assert_eq!(page_site_hidden.len(), 3, "Badge (2 top-level arm roots) + Note (1 root) receive site_targets on isHiddenPropertyKey");
    assert!(page_site_hidden.iter().all(|st| st.property == 1004 && st.kind == ValueKind::Bool));
    round_trip("placed uses semantic state placements", &plan_placed, &scene_placed);
}

/// Helper to compile a single-page program with an `if` arm for exit-animation
/// emission tests and return its `(Plan, Views)`.
fn exit_plan(page: &str) -> (Plan, primer_compile::Scene) {
    let main = r##"use Page from "page"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page()
"##;
    let files = [("main.pr", main), ("page.pr", page)];
    let (plan, _, scene) = primer_compile::compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    (plan, scene)
}

fn is_exit_type(kind: u16, name: &str) -> bool {
    primer_compile::engine_keys::type_symbol_for_key(kind) == Some(name)
}

fn is_exit_prop(key: u16, name: &str) -> bool {
    primer_compile::engine_keys::property_symbol_for_key(key) == Some(name)
}

fn exit_round_trip(label: &str, plan: &Plan) {
    let bytes = encode_plan(plan.tables()).unwrap_or_else(|e| panic!("{label}: encode: {e:?}"));
    let tables = primer_plan::decode_plan(&bytes).unwrap_or_else(|e| panic!("{label}: decode: {e:?}"));
    let reloaded = Plan::load(tables, &Provides::nothing()).unwrap_or_else(|e| panic!("{label}: load: {e:?}"));
    assert_eq!(reloaded.dump(), plan.dump(), "{label}: round-trip mismatch");
}

/// UNIV-8247 Finding 1: multiple `-primer-exit-animation=` elements in one arm
/// merge all their tracks onto the arm root's exit animation, with total
/// duration covering the longest exit so every child finishes before drop.
#[test]
fn exit_animation_multiple_children_in_one_arm_merge_onto_root() {
    let page = r##"keyframes fade_out
  0% opacity=1
  100% opacity=0

keyframes slide_out
  0% translate="0 0"
  100% translate="100 0"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        column id="group"
          box id="first" width=80 height=40 background-color="#cc3333" -primer-exit-animation="fade_out 200ms linear"
          box id="second" width=80 height=40 background-color="#33aa44" -primer-exit-animation="slide_out 400ms linear"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1, "one combined exit animation on arm root");
    let exit_id = primer_plan::ExitAnimationId(0);
    let exit_row = &t.exit_animations[0];
    let objects = t.exit_objects_of(exit_id).expect("exit objects");
    let targets = t.exit_targets_of(exit_id).expect("exit targets");
    assert_eq!(targets.len(), 2, "targets cover both leaving children: {targets:?}");
    assert_ne!(targets[0].element, targets[1].element, "targets belong to two distinct children");

    let def_row = exit_row.objects.start + exit_row.definition;
    let def_consts = t.exit_constants_of(def_row).expect("LinearAnimation constants");
    let duration = def_consts
        .iter()
        .find(|c| is_exit_prop(c.property, "LinearAnimationBase::durationPropertyKey"))
        .map(|c| &c.value);
    assert_eq!(duration, Some(&primer_plan::EngineValue::Unsigned(400)), "combined duration covers max end time (400ms)");
    assert!(!objects.is_empty());
    exit_round_trip("multiple exit animations in one arm", &plan);
}

/// UNIV-8247 Finding 2: `CubicValue` segments produced by `bounded()` emit
/// `CubicValueInterpolatorBase` and are deduplicated separately from `Cubic`
/// (`CubicEaseInterpolatorBase`).
#[test]
fn exit_animation_bounded_overshoot_emits_cubic_value_interpolator() {
    let page = r##"keyframes overshoot
  0% opacity=1 translate="0 0"
  100% opacity=0 translate="100 0"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        box width=80 height=40 background-color="#cc3333" -primer-exit-animation="overshoot 300ms cubic-bezier(0, 2, 1, 2)"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1);
    let objects = t.exit_objects_of(primer_plan::ExitAnimationId(0)).expect("exit objects");
    assert!(
        objects.iter().any(|o| is_exit_type(o.kind, "CubicValueInterpolatorBase")),
        "bounded overshooting opacity must emit CubicValueInterpolatorBase, got kinds: {:?}",
        objects.iter().map(|o| primer_compile::engine_keys::type_symbol_for_key(o.kind)).collect::<Vec<_>>()
    );
    assert!(
        objects.iter().any(|o| is_exit_type(o.kind, "CubicEaseInterpolatorBase")),
        "unbounded translate keeps CubicEaseInterpolatorBase"
    );
    exit_round_trip("bounded overshoot exit cubic value interpolator", &plan);
}

/// UNIV-8247 Finding 3: a delayed exit animation on a bound property must not
/// emit a synthetic frame-0 Hold key substituting the animation's first key.
#[test]
fn exit_animation_delayed_bound_property_omits_frame_zero_hold_key() {
    let page = r##"keyframes fade_out
  0% opacity=1
  100% opacity=0

component Page
  state shown = true
  state alpha = 0.5

  action hide
    shown = false

  view
    column gap=8
      if shown
        box width=80 height=40 background-color="#cc3333" opacity=alpha -primer-exit-animation="fade_out 300ms 200ms linear"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1);
    let exit_id = primer_plan::ExitAnimationId(0);
    let exit_row = &t.exit_animations[0];
    let objects = t.exit_objects_of(exit_id).expect("exit objects");
    let mut frames = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        if is_exit_type(obj.kind, "KeyFrameDoubleBase") {
            let consts = t.exit_constants_of(exit_row.objects.start + i as u32).expect("kf constants");
            if let Some(primer_plan::EngineValue::Unsigned(f)) = consts
                .iter()
                .find(|c| is_exit_prop(c.property, "KeyFrameBase::framePropertyKey"))
                .map(|c| &c.value)
            {
                frames.push(*f);
            }
        }
    }
    assert_eq!(frames, vec![200, 500], "bound delayed track must start at delay frame 200 with no synthetic frame-0 hold key");
    exit_round_trip("delayed exit on bound property", &plan);
}

/// UNIV-8247 Finding 4: keyed `visibility` in an exit animation propagates to
/// inheriting descendants and stops at any descendant that explicitly overrides
/// `visibility`.
#[test]
fn exit_animation_keyed_visibility_propagates_to_inheriting_descendants() {
    let page = r##"keyframes vanish
  50% visibility="hidden"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        column id="leaving" background-color="#cc3333" -primer-exit-animation="vanish 300ms"
          box id="inherit_box" width=40 height=40 background-color="#33aa44"
          text "Inherit" id="inherit_text"
          box id="override_box" width=40 height=40 background-color="#3366cc" visibility="visible"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1);
    let targets = t.exit_targets_of(primer_plan::ExitAnimationId(0)).expect("exit targets");
    assert_eq!(
        targets.len(),
        3,
        "visibility track must target leaving column + 2 inheriting children, skipping explicit visibility=visible child: {targets:?}"
    );
    exit_round_trip("keyed visibility exit propagation", &plan);
}

/// UNIV-8247 Finding 5: ranged exit headings (`from=` / `to=`) without property
/// keys emit visibility range tracks instead of being discarded.
#[test]
fn exit_animation_ranged_heading_without_property_keys_emits_visibility_tracks() {
    let page = r##"keyframes window_out
  "leaving"
    0ms opacity=1
    300ms opacity=0
  "badge" from=100ms to=250ms

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        column id="leaving" -primer-exit-animation="window_out 300ms"
          box id="badge" width=40 height=40 background-color="#ee8822"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1, "ranged exit heading must not be discarded");
    let exit_id = primer_plan::ExitAnimationId(0);
    let exit_row = &t.exit_animations[0];
    let objects = t.exit_objects_of(exit_id).expect("exit objects");
    let targets = t.exit_targets_of(exit_id).expect("exit targets");
    assert_eq!(targets.len(), 2, "targets leaving column opacity + badge LayoutCssStyleBase: {targets:?}");

    let mut keys = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        if is_exit_type(obj.kind, "KeyFrameUintBase") {
            let consts = t.exit_constants_of(exit_row.objects.start + i as u32).expect("kf constants");
            let frame = consts
                .iter()
                .find(|c| is_exit_prop(c.property, "KeyFrameBase::framePropertyKey"))
                .map(|c| &c.value);
            let val = consts
                .iter()
                .find(|c| is_exit_prop(c.property, "KeyFrameUintBase::valuePropertyKey"))
                .map(|c| &c.value);
            if let (Some(primer_plan::EngineValue::Unsigned(f)), Some(primer_plan::EngineValue::Unsigned(v))) = (frame, val) {
                keys.push((*f, *v));
            }
        }
    }
    assert_eq!(
        keys,
        vec![
            (0, primer_plan::property::look::HIDDEN),
            (100, primer_plan::property::look::VISIBLE),
            (250, primer_plan::property::look::HIDDEN),
        ],
        "badge visibility range holds hidden before 100ms, visible 100..250ms, hidden at 250ms"
    );
    exit_round_trip("ranged exit heading without property keys", &plan);
}

/// Narrowed `StyledRuns` -> `PressedRun` gate (UNIV-7604):
/// - A paragraph of styled runs with no `press=` on any run takes the command
///   route in a created `if` arm, in a made component through a placed use
///   (both nested under a container and as a sole root, plus inside a nested
///   `if` and inside a `button press=`), and in an instance-made element
///   (`compile_with_scene_made_in`), giving each named run its own `ObjectId`
///   on its `TextValueRunBase` row in `element_objects` and targeting its text,
///   color, weight, and size bindings through `binding_targets`.
/// - A paragraph holding a run with `press=` stays in the scene file in both
///   an `if` arm and a component, keeping its listener state machine.
#[test]
fn unpressed_styled_runs_take_command_route_while_pressed_run_keeps_file() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, BindingId, ElementAt};

    let main_for = |page: &str| {
        format!(
            "use {page} from \"page\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      {page}\n"
        )
    };
    let find_comp = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    let round_trip = |label: &str, plan: &primer_plan::Plan, _scene: &primer_compile::Scene| {
        let encoded = primer_plan::encode_plan(plan.tables()).unwrap_or_else(|err| panic!("{label} encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&encoded).unwrap_or_else(|err| panic!("{label} decode: {err:?}"));
        assert_eq!(decoded.assets, plan.assets(), "{label} round-trip");
        assert_eq!(decoded.transitions, plan.transitions(), "{label} round-trip");
    };
    let is_text_run = |kind: u16| primer_compile::engine_keys::type_symbol_for_key(kind) == Some("TextValueRunBase");

    // 1. Created `if` arm: unpressed paragraph with bold word, colored bound
    //    price, inherited light-dark color, and dynamic `label=` takes
    //    `ArmRoute::Created`, while a sibling `if` arm holding a pressed run
    //    stays `ArmRoute::File` and keeps its listener state machine.
    let page_arms = r##"theme
  ink = "light-dark(#111111, #eeeeee)"
  accent = "light-dark(#cc0000, #00cc00)"

component Page
  state shown = true
  state pressed_shown = true
  state price = "$4.99"
  state note_label = ""
  state tapped = false

  action open_terms
    tapped = true

  view
    column color="ink" id="holder"
      if shown
        text font-size=16 id="para" label=note_label
          text "Start "
          text "bold" font-weight=700 id="bold"
          text price color="accent" id="price"
      if shown
        text font="body" id="body_para"
          text "Scaled " id="scaled"
          text "heavy" font-weight=700
      if pressed_shown
        text font-size=16 id="pressed_para"
          text "Read "
          text "Terms" press=open_terms id="terms"
"##;
    let main_page = main_for("Page");
    let arm_files = [("main.pr", main_page.as_str()), ("page.pr", page_arms)];
    let (arm_plan, arm_names, arm_scene) =
        compile_with_scene_in(&arm_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&arm_files)));
    let at = arm_plan.tables();
    let page_id = find_comp(at, "Page");
    let start = at.components[page_id.index()].regions.start;
    assert_eq!(at.arms_of(RegionId(start)).unwrap()[0].route, ArmRoute::Created, "unpressed paragraph arm is Created");
    assert_eq!(at.arms_of(RegionId(start + 1)).unwrap()[0].route, ArmRoute::Created, "body-styled paragraph arm is Created");
    assert_eq!(at.arms_of(RegionId(start + 2)).unwrap()[0].route, ArmRoute::Created, "pressed run arm is also Created");

    let price_obj = arm_names.object(page_id, "price").expect("price run ObjectId");
    let bold_obj = arm_names.object(page_id, "bold").expect("bold run ObjectId");
    let scaled_obj = arm_names.object(page_id, "scaled").expect("scaled run ObjectId");
    let terms_obj = arm_names.object(page_id, "terms").expect("terms run ObjectId");
    assert!(arm_scene.file.is_empty() && arm_scene.addresses.components().is_empty(), "created styled runs emit no .riv bytes or file addresses");

    let is_run_pressable = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("TextValueRunBase::pressablePropertyKey");
    for (label, obj, expect_pressable) in [("price", price_obj, false), ("bold", bold_obj, false), ("scaled", scaled_obj, false), ("terms", terms_obj, true)] {
        let (el, pos) = arm_plan.made_object(page_id, obj).unwrap_or_else(|| panic!("{label} is a made object"));
        assert!(pos > 0, "{label} sits inside its paragraph description, not at box position 0");
        let row = at.element_objects_of(el).unwrap().get(pos as usize).expect("run object row");
        assert!(is_text_run(row.kind), "{label} made object is TextValueRunBase");
        let obj_idx = at.elements[el.index()].objects.start + pos;
        let has_pressable = at
            .constants_of(obj_idx)
            .expect("run constants")
            .iter()
            .any(|c| is_run_pressable(c.property) && matches!(c.value, primer_plan::EngineValue::Bool(true)));
        assert_eq!(has_pressable, expect_pressable, "{label} TextValueRun.pressable");
    }
    for (obj, key) in [(price_obj, "text"), (price_obj, "color"), (scaled_obj, "font-size"), (scaled_obj, "font-weight")] {
        let b_idx = at
            .bindings
            .iter()
            .position(|b| b.component == page_id && b.object == obj && at.string(b.key) == Some(key))
            .unwrap_or_else(|| panic!("binding ({obj:?}, {key}) exists"));
        let targets = at.binding_targets_of(BindingId(u32::try_from(b_idx).unwrap()));
        assert!(!targets.is_empty(), "binding ({obj:?}, {key}) writes made targets");
    }
    round_trip("created arm styled runs", &arm_plan, &arm_scene);

    // 2. Made component through a placed use: unpressed paragraphs (child under
    //    column, sole root, inside nested `if`, inside `button press=`) are made
    //    by command with no artboard; a component with a pressed run stays in
    //    the scene file with its host and listener.
    let card_comp = r##"theme
  ink = "light-dark(#111111, #eeeeee)"
  accent = "light-dark(#cc0000, #00cc00)"

component Card
  props
    price: string
    show_extra: boolean
    on_go: action

  view
    column color="ink"
      text font-size=16 id="card_para"
        text "Pay "
        text "now" font-weight=700
        text price color="accent" id="card_price"
      if show_extra
        text font-size=14
          text "Extra "
          text price color="accent" id="extra_price"
      button press=on_go
        text font-size=14
          text "Try "
          text "Pro" font-weight=700
"##;
    let badge_comp = r##"component Badge
  props
    price: string

  view
    text font-size=14
      text "Only "
      text price color=#cc0000 id="badge_price"
"##;
    let pressed_comp = r##"component TermsCard
  props
    on_terms: action

  view
    column
      text font-size=14
        text "See "
        text "Terms" press=on_terms id="terms_link"
"##;
    let page_placed = r##"use Card from "card"
use Badge from "badge"
use TermsCard from "terms"

component Page
  state price = "$4.99"
  state show_extra = true
  state clicks = 0

  action bump
    clicks = clicks + 1

  view
    column
      Card(price=price, show_extra=show_extra, on_go=bump)
      Badge(price=price)
      TermsCard(on_terms=bump)
"##;
    let placed_files = [
        ("main.pr", main_page.as_str()),
        ("page.pr", page_placed),
        ("card.pr", card_comp),
        ("badge.pr", badge_comp),
        ("terms.pr", pressed_comp),
    ];
    let (placed_plan, placed_names, placed_scene) =
        compile_with_scene_in(&placed_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&placed_files)));
    let pt = placed_plan.tables();
    let _page_id = find_comp(pt, "Page");
    let card_id = find_comp(pt, "Card");
    let badge_id = find_comp(pt, "Badge");
    let terms_id = find_comp(pt, "TermsCard");
    assert!(placed_scene.file.is_empty() && placed_scene.addresses.components().is_empty(), "placed styled-run components emit zero .riv bytes");
    for (label, comp) in [("Card", card_id), ("Badge", badge_id), ("TermsCard", terms_id)] {
        assert!(
            pt.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == comp) && arm.is_placed()),
            "{label} is placed with no host"
        );
    }
    for (comp, name) in [(card_id, "card_price"), (card_id, "extra_price"), (badge_id, "badge_price"), (terms_id, "terms_link")] {
        let obj = placed_names.object(comp, name).unwrap_or_else(|| panic!("missing {name}"));
        let (el, pos) = placed_plan.made_object(comp, obj).unwrap_or_else(|| panic!("{name} is made"));
        assert!(is_text_run(pt.element_objects_of(el).unwrap()[pos as usize].kind));
    }
    round_trip("placed components with styled runs", &placed_plan, &placed_scene);
}

/// Lifted `PressedRun` gate (UNIV-8235): a pressed run inside a component used
/// through a `use` takes the command route with zero compiler faults, sets
/// `TextValueRun.pressable = true`, emits no `StateMachineBase` /
/// `StateMachineListenerBase`, and keeps its tap handler in `t.handlers`.
#[test]
fn pressed_run_in_instance_made_or_used_component_keeps_scene_file_without_fault() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, Shows};

    let main = "\
use Page from \"page\"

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
      Page
";
    let find_comp = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    let round_trip = |label: &str, plan: &primer_plan::Plan, _scene: &primer_compile::Scene| {
        let encoded = primer_plan::encode_plan(plan.tables()).unwrap_or_else(|err| panic!("{label} encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&encoded).unwrap_or_else(|err| panic!("{label} decode: {err:?}"));
        assert_eq!(decoded.assets, plan.assets(), "{label} round-trip");
        assert_eq!(decoded.transitions, plan.transitions(), "{label} round-trip");
    };
    let is_run_pressable = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("TextValueRunBase::pressablePropertyKey");
    let assert_made_pressed_run = |label: &str, plan: &primer_plan::Plan, comp: ComponentId, obj: ObjectId| {
        let t = plan.tables();
        let (el, pos) = plan.made_object(comp, obj).unwrap_or_else(|| panic!("{label}: pressed run is made"));
        let obj_idx = t.elements[el.index()].objects.start + pos;
        let consts = t.constants_of(obj_idx).expect("pressed run constants");
        assert!(
            consts.iter().any(|c| is_run_pressable(c.property) && matches!(c.value, primer_plan::EngineValue::Bool(true))),
            "{label}: TextValueRun.pressable = true: {consts:?}"
        );
        assert!(
            t.handlers.iter().any(|h| h.component == comp && h.object == obj && t.string(h.event) == Some("tap")),
            "{label}: tap handler present in plan.tables().handlers"
        );
    };

    // Component used through a `use`:
    // - `TermsCard` directly holding a pressed run,
    // - `OuterCard` using `TermsCard`,
    // - `CondCard` holding a pressed run inside an `if` arm.
    let terms_card = r##"component TermsCard
  props
    on_terms: action

  view
    column
      text font-size=14
        text "See "
        text "Terms" press=on_terms id="terms_link"
"##;
    let outer_card = r##"use TermsCard from "terms_card"

component OuterCard
  props
    on_terms: action

  view
    column
      text "Wrapper" font-size=14
      TermsCard(on_terms=on_terms)
"##;
    let cond_card = r##"component CondCard
  props
    shown: boolean
    on_terms: action

  view
    column
      if shown
        text font-size=14
          text "Accept "
          text "Policy" press=on_terms id="policy_link"
"##;
    let page_uses = r##"use TermsCard from "terms_card"
use OuterCard from "outer_card"
use CondCard from "cond_card"

component Page
  state shown = true
  state clicks = 0

  action bump
    clicks = clicks + 1

  view
    column
      TermsCard(on_terms=bump)
      OuterCard(on_terms=bump)
      CondCard(shown=shown, on_terms=bump)
"##;
    let use_files = [
        ("main.pr", main),
        ("page.pr", page_uses),
        ("terms_card.pr", terms_card),
        ("outer_card.pr", outer_card),
        ("cond_card.pr", cond_card),
    ];
    let (use_plan, use_names, use_scene) = compile_with_scene_in(&use_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("used pressed-run components compile on command route: {}", r.text(&use_files)));
    let ut = use_plan.tables();
    let page_u = find_comp(ut, "Page");
    let terms_u = find_comp(ut, "TermsCard");
    let outer_u = find_comp(ut, "OuterCard");
    let cond_u = find_comp(ut, "CondCard");

    // All three components are placed on the command route with no host and minimal canvas artboards.
    for arm in &ut.arms {
        if let Shows::Component { component, .. } = arm.shows
            && [terms_u, outer_u, cond_u].contains(&component)
        {
            assert_eq!(arm.route, ArmRoute::Created, "use of {component:?} takes ArmRoute::Created");
        }
    }
    assert!(use_scene.file.is_empty() && use_scene.addresses.components().is_empty(), "used pressed-run components emit zero .riv bytes");
    assert!(ut.elements.iter().any(|row| row.component == page_u), "Page is made by command");

    for (label, comp, run_name) in [("TermsCard", terms_u, "terms_link"), ("CondCard", cond_u, "policy_link")] {
        let run_obj = use_names.object(comp, run_name).unwrap_or_else(|| panic!("{label}: {run_name} ObjectId"));
        assert_made_pressed_run(label, &use_plan, comp, run_obj);
    }
    let cond_start = ut.components[cond_u.index()].regions.start;
    assert_eq!(ut.arms_of(RegionId(cond_start)).unwrap()[0].route, ArmRoute::Created, "CondCard if arm with pressed run is Created");
    round_trip("used components with pressed runs", &use_plan, &use_scene);
}

/// Extract `(frame, value, interp_type)` triples for every `KeyFrameDoubleBase`
/// under a `KeyedPropertyBase` targeting `prop_symbol` on `exit_animations[0]`.
fn exit_double_keys_for(plan: &Plan, prop_symbol: &str) -> Vec<(u32, f32, u32)> {
    let t = plan.tables();
    let exit_id = primer_plan::ExitAnimationId(0);
    let exit_row = &t.exit_animations[0];
    let objects = t.exit_objects_of(exit_id).expect("exit objects");
    let mut in_prop = false;
    let mut out = Vec::new();
    for (i, obj) in objects.iter().enumerate() {
        let consts = t.exit_constants_of(exit_row.objects.start + i as u32).expect("obj constants");
        if is_exit_type(obj.kind, "KeyedPropertyBase") {
            let pk = consts
                .iter()
                .find(|c| is_exit_prop(c.property, "KeyedPropertyBase::propertyKeyPropertyKey"))
                .and_then(|c| match c.value {
                    primer_plan::EngineValue::Unsigned(u) => u16::try_from(u).ok(),
                    _ => None,
                });
            in_prop = pk.is_some_and(|k| is_exit_prop(k, prop_symbol));
        } else if is_exit_type(obj.kind, "KeyedObjectBase") {
            in_prop = false;
        } else if in_prop && is_exit_type(obj.kind, "KeyFrameDoubleBase") {
            let frame = consts
                .iter()
                .find(|c| is_exit_prop(c.property, "KeyFrameBase::framePropertyKey"))
                .and_then(|c| match c.value {
                    primer_plan::EngineValue::Unsigned(f) => Some(f),
                    _ => None,
                });
            let val = consts
                .iter()
                .find(|c| is_exit_prop(c.property, "KeyFrameDoubleBase::valuePropertyKey"))
                .and_then(|c| match c.value {
                    primer_plan::EngineValue::Number(v) => Some(v),
                    _ => None,
                });
            let interp = consts
                .iter()
                .find(|c| is_exit_prop(c.property, "InterpolatingKeyFrameBase::interpolationTypePropertyKey"))
                .and_then(|c| match c.value {
                    primer_plan::EngineValue::Unsigned(u) => Some(u),
                    _ => None,
                });
            if let (Some(f), Some(v), Some(ty)) = (frame, val, interp) {
                out.push((f, v, ty));
            }
        }
    }
    out
}

/// UNIV-8247 round-3 Finding 2: a delayed single exit with a nonzero `work-start`
/// trims its tracks to `[work-start, work-end]` before shifting by `delay` so
/// frame 0 holds the resting value through the delay and the trimmed window
/// starts at `delay` with the exact `work-start` value.
#[test]
fn exit_animation_delayed_single_with_work_start_holds_resting_through_delay() {
    let page = r##"keyframes slide work-start=100ms work-end=200ms
  0ms translate="0 0"
  300ms translate="300 0"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        box width=80 height=40 background-color="#cc3333" -primer-exit-animation="slide 300ms 100ms linear"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1);
    let exit_row = &t.exit_animations[0];
    let def_consts = t.exit_constants_of(exit_row.objects.start + exit_row.definition).expect("LinearAnimation constants");
    let dur = def_consts
        .iter()
        .find(|c| is_exit_prop(c.property, "LinearAnimationBase::durationPropertyKey"))
        .map(|c| &c.value);
    assert_eq!(dur, Some(&primer_plan::EngineValue::Unsigned(200)), "duration is 100ms delay + 100ms work span");
    let x_keys = exit_double_keys_for(&plan, "NodeBase::xPropertyKey");
    assert_eq!(
        x_keys,
        vec![(0, 0.0, 0), (100, 100.0, 1), (200, 200.0, 0)],
        "frame 0 holds resting 0.0, frame 100 starts at work-start value 100.0, frame 200 ends at 200.0"
    );
    exit_round_trip("delayed single exit with work-start", &plan);
}

/// UNIV-8247 round-3 Finding 3: merged multi-motion exits with a work area
/// evaluate and trim `[work-start, work-end]` instead of clamping pre-work keys
/// to frame 0.
#[test]
fn exit_animation_merged_multi_motion_with_work_area_trims_window() {
    let page = r##"keyframes slide work-start=100ms work-end=200ms
  0ms translate="0 0"
  300ms translate="300 0"

keyframes fade
  0% opacity=1
  100% opacity=0

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        column id="group"
          box width=80 height=40 background-color="#cc3333" -primer-exit-animation="slide 300ms linear"
          box width=80 height=40 background-color="#33aa44" -primer-exit-animation="fade 600ms linear"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1);
    let exit_row = &t.exit_animations[0];
    let def_consts = t.exit_constants_of(exit_row.objects.start + exit_row.definition).expect("LinearAnimation constants");
    let dur = def_consts
        .iter()
        .find(|c| is_exit_prop(c.property, "LinearAnimationBase::durationPropertyKey"))
        .map(|c| &c.value);
    assert_eq!(dur, Some(&primer_plan::EngineValue::Unsigned(600)));
    let x_keys = exit_double_keys_for(&plan, "NodeBase::xPropertyKey");
    assert_eq!(
        x_keys,
        vec![(0, 100.0, 1), (100, 200.0, 0)],
        "merged work-area exit must start at 100.0 at 0ms and reach 200.0 at 100ms (holding 200.0 afterward)"
    );
    exit_round_trip("merged multi-motion exit with work area", &plan);
}

/// UNIV-8247 round-3 Finding 4: merged multi-motion exits bake `quantize=true`
/// steps as Hold keyframes instead of turning stepped playback into smooth
/// interpolation.
#[test]
fn exit_animation_merged_quantized_bakes_hold_steps() {
    let page = r##"keyframes stepped fps=10 quantize=true
  0ms translate="0 0"
  1000ms translate="100 0"

keyframes fade
  0% opacity=1
  100% opacity=0

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        column id="group"
          box width=80 height=40 background-color="#cc3333" -primer-exit-animation="stepped 1000ms linear"
          box width=80 height=40 background-color="#33aa44" -primer-exit-animation="fade 500ms linear"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let x_keys = exit_double_keys_for(&plan, "NodeBase::xPropertyKey");
    assert_eq!(x_keys.len(), 11, "10fps over 1000ms bakes 11 stepped Hold frames: {x_keys:?}");
    assert!(x_keys.iter().all(|&(_, _, ty)| ty == 0), "every baked frame must use Hold interpolation");
    assert_eq!(x_keys[0], (0, 0.0, 0));
    assert_eq!(x_keys[1], (100, 10.0, 0));
    assert_eq!(x_keys[5], (500, 50.0, 0));
    assert_eq!(x_keys[10], (1000, 100.0, 0));
    exit_round_trip("merged quantized exit", &plan);
}

/// UNIV-8247 round-3 Finding 5: a single low-FPS exit with a sub-frame delay
/// (`fps=10`, `40ms` delay) lowers to 1000-fps so the delay is preserved
/// exactly instead of rounding to 0 frames.
#[test]
fn exit_animation_low_fps_subframe_delay_preserves_exact_ms() {
    let page = r##"keyframes slow fps=10
  0ms translate="50 0"
  1000ms translate="150 0"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8
      if shown
        box width=80 height=40 background-color="#cc3333" -primer-exit-animation="slow 1000ms 40ms linear"
      button press=hide
        text "Hide"
"##;
    let (plan, _) = exit_plan(page);
    let t = plan.tables();
    assert_eq!(t.exit_animations.len(), 1);
    let exit_row = &t.exit_animations[0];
    let def_consts = t.exit_constants_of(exit_row.objects.start + exit_row.definition).expect("LinearAnimation constants");
    let fps = def_consts
        .iter()
        .find(|c| is_exit_prop(c.property, "LinearAnimationBase::fpsPropertyKey"))
        .map(|c| &c.value);
    let dur = def_consts
        .iter()
        .find(|c| is_exit_prop(c.property, "LinearAnimationBase::durationPropertyKey"))
        .map(|c| &c.value);
    assert_eq!(fps, Some(&primer_plan::EngineValue::Unsigned(1000)), "sub-frame delay lowers to 1000fps");
    assert_eq!(dur, Some(&primer_plan::EngineValue::Unsigned(1040)), "duration is 40ms delay + 1000ms");
    let x_keys = exit_double_keys_for(&plan, "NodeBase::xPropertyKey");
    assert_eq!(
        x_keys,
        vec![(0, 0.0, 0), (40, 50.0, 1), (1040, 150.0, 1)],
        "holds resting 0.0 until 40ms, then slides 50 -> 150 until 1040ms"
    );
    exit_round_trip("low-fps exit with sub-frame delay", &plan);
}

/// Lifted `HolderTextBeforeFirstSeat` gate: every accepted placement of a
/// leading created arm, placed use, or instance-made element inside a holder
/// with its own text (`column`, `row`, `stack`, `box`, `button`, static or
/// bound text, second seat after first, nested created arm, file-held and made
/// holders) compiles through check and emit with no fault, takes
/// `ArmRoute::Created`, and seats `after` the holder's `TextBase`.
#[test]
fn holder_text_before_first_seat_lifts_created_arms_and_placed_uses_across_placements() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, ElementAt, Seat};

    let main = r##"use Page from "page"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page
"##;

    let find_comp = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };

    fn find_made_object(t: &primer_plan::Tables, comp: ComponentId, target: ObjectId) -> Option<&primer_plan::ElementObjectRow> {
        t.elements
            .iter()
            .enumerate()
            .filter(|(_, el)| el.component == comp)
            .find_map(|(idx, _)| {
                t.element_objects_of(primer_plan::ElementId(u32::try_from(idx).unwrap()))?
                    .iter()
                    .find(|o| o.object == Some(target))
            })
    }

    // 1. File-held component (`compile_with_scene_in`): created `if`/`else` and
    //    `match` arms first in `column`, `row`, `stack`, `box`, `button`, bound
    //    text holder, second seat right after first, third seat after a static
    //    child, and a nested `if` first inside a created arm's text-showing root.
    let file_page = r##"component Page
  state a = true
  state b = true
  state c = true
  state kind: option<string> = some("One")
  state heading = "Live"

  action flip
    a = not a

  view
    column gap=8 padding=12
      column "Heading"
        if a
          text "First" font-size=16
        else
          text "First else" font-size=16
        if b
          text "Second" font-size=16
        text "Static" font-size=16
        if c
          text "Third" font-size=16
      row "RowLabel"
        match kind
          case some(v)
            text v font-size=16
          case none
            text "Other" font-size=16
      stack "StackBase"
        if a
          text "Over" font-size=16
      box "BoxBase"
        if a
          text "InBox" font-size=16
      button "BtnLabel" press=flip
        if a
          text "Badge" font-size=12
      column heading
        if a
          column "NestedHeading"
            if b
              text "NestedInner" font-size=14
"##;
    let file_files = [("main.pr", main), ("page.pr", file_page)];
    let (plan, _, scene) = compile_with_scene_in(&file_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&file_files)));
    let t = plan.tables();
    let page = find_comp(t, "Page");
    assert!(scene.file.is_empty(), "command route emits zero .riv bytes");

    let regions = t.regions_of(page).expect("regions");
    assert_eq!(regions.len(), 9, "expected 9 conditional regions in file_page");
    for (idx, region) in regions.iter().enumerate() {
        let region_id = RegionId(t.components[page.index()].regions.start + u32::try_from(idx).unwrap());
        for arm in t.arms_of(region_id).expect("arms") {
            assert_eq!(arm.route, ArmRoute::Created, "region {idx} arm must be ArmRoute::Created");
        }
        let seat = region.seat.unwrap_or_else(|| panic!("region {idx} must have a Seat"));
        assert!(seat.after.is_some(), "region {idx} must seat after a sibling or holder TextBase");
    }

    // In `column "Heading"`: regions 0 and 1 both seat after the same made TextBase at orders 0 and 1;
    // region 2 seats after the static child LayoutComponentBase at order 3.
    let r0_seat = regions[0].seat.expect("r0 seat");
    let r1_seat = regions[1].seat.expect("r1 seat");
    let r2_seat = regions[2].seat.expect("r2 seat");
    assert_eq!(r0_seat.order, 0);
    assert_eq!(r1_seat.order, 1);
    assert_eq!(r0_seat.after, r1_seat.after, "second seat shares holder TextBase after");
    assert_eq!(r2_seat.order, 3);
    assert_ne!(r2_seat.after, r0_seat.after, "seat after static child uses static child object");

    let r0_obj = find_made_object(t, page, r0_seat.after.unwrap()).expect("holder TextBase row");
    assert_eq!(primer_compile::engine_keys::type_symbol_for_key(r0_obj.kind), Some("TextBase"));
    let r2_obj = find_made_object(t, page, r2_seat.after.unwrap()).expect("static child row");
    assert_eq!(primer_compile::engine_keys::type_symbol_for_key(r2_obj.kind), Some("LayoutComponentBase"));

    // Regions 3..=7 (`row`, `stack`, `box`, `button`, bound `column heading`) each seat after a made TextBase.
    for idx in 3..=7 {
        let after = regions[idx].seat.unwrap().after.unwrap();
        let obj = find_made_object(t, page, after).unwrap_or_else(|| panic!("region {idx} TextBase row"));
        assert_eq!(primer_compile::engine_keys::type_symbol_for_key(obj.kind), Some("TextBase"), "region {idx} seats after TextBase");
    }

    // Region 8 (`if b` inside created arm `column "NestedHeading"`): seats after the made TextBase `ElementObjectRow`.
    let nested_after = regions[8].seat.unwrap().after.unwrap();
    let nested_obj = find_made_object(t, page, nested_after).expect("nested TextBase ElementObjectRow");
    assert_eq!(primer_compile::engine_keys::type_symbol_for_key(nested_obj.kind), Some("TextBase"));
    assert_eq!(nested_obj.parent, Some(0), "made TextBase is a direct child of its holder LayoutComponentBase");

    // 2. Placed uses (`compile_with_scene_components_made`): first in file-held
    //    and made text-showing holders (`column`, `row`, `stack`, `box`, bound
    //    text), with a second placed use and a created `if` after the first,
    //    and as an `if`/`else` arm.
    let badge = r##"component Badge
  props
    label: string
  view
    box padding=4 background-color="#ddeeff"
      text label font-size=14
"##;
    let made_page = r##"use Badge from "badge"

component Page
  state open = true
  state title = "Heading"

  view
    column gap=8 padding=12
      column "Heading"
        Badge(label="First")
        Badge(label="Second")
        if open
          text "Third" font-size=14
      row "RowText"
        if open
          Badge(label="Then")
        else
          Badge(label="Else")
      stack "StackText"
        Badge(label="Stacked")
      box "BoxText"
        Badge(label="Boxed")
      column title
        Badge(label="UnderBound")
"##;
    let made_files = [("main.pr", main), ("page.pr", made_page), ("badge.pr", badge)];
    let (m_plan, _, m_scene) = compile_with_scene_in(&made_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&made_files)));
    let mt = m_plan.tables();
    let m_page = find_comp(mt, "Page");
    let _m_badge = find_comp(mt, "Badge");
    assert!(m_scene.file.is_empty() && m_scene.addresses.components().is_empty(), "all Badge uses are placed with zero .riv bytes");

    let m_regions = mt.regions_of(m_page).expect("Page regions");
    assert_eq!(m_regions.len(), 7);
    assert_eq!(m_regions[0].seat.unwrap().order, 0);
    assert_eq!(m_regions[1].seat.unwrap().order, 1);
    assert_eq!(m_regions[2].seat.unwrap().order, 2);
    assert_eq!(m_regions[0].seat.unwrap().after, m_regions[1].seat.unwrap().after);
    assert_eq!(m_regions[0].seat.unwrap().after, m_regions[2].seat.unwrap().after);
    for (idx, region) in m_regions.iter().enumerate() {
        let after = region.seat.unwrap_or_else(|| panic!("made region {idx} seat")).after.expect("after TextBase");
        let obj = find_made_object(mt, m_page, after).unwrap_or_else(|| panic!("made region {idx} TextBase row"));
        assert_eq!(primer_compile::engine_keys::type_symbol_for_key(obj.kind), Some("TextBase"));
        assert_eq!(obj.parent, Some(0));
    }

    // 3. Placed use first in a file-held holder (`Page` kept in file by a host-route `use`).
    let main_mixed = r##"use Page from "page"
use HostChild from "host"
use FlyPeer from "fly_peer"

routes nav
  home "/"
  host_screen "/host"
  fly_peer "/fly_peer"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Page
      if e.name == "host_screen"
        HostChild
      if e.name == "fly_peer"
        FlyPeer presentation="custom"
"##;
    let fly_peer_stub = "component FlyPeer\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=80 height=40\n";
    let host_stub = "component HostChild\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=40 height=20\n      text \"Host\" font-size=14\n";
    let mixed_page = r##"use Badge from "badge"
use HostChild from "host"

component Page
  view
    column gap=8
      HostChild
      column "FileHolder"
        Badge(label="InFileHolder")
"##;
    let mixed_files = [("main.pr", main_mixed), ("page.pr", mixed_page), ("badge.pr", badge), ("host.pr", host_stub), ("fly_peer.pr", fly_peer_stub)];
    let (x_plan, _, x_scene) = compile_with_scene_in(&mixed_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&mixed_files)));
    let xt = x_plan.tables();
    let x_page = find_comp(xt, "Page");
    assert!(x_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes even with a move peer");
    assert!(x_scene.addresses.page().is_none(), "zero-.riv move compile carries no PageAddress");
    assert!(x_scene.addresses.component(x_page).is_none(), "Page has no hosts or move steps");
    let x_regions = xt.regions_of(x_page).expect("regions");
    assert_eq!(x_regions.len(), 2);
    assert!(
        x_regions.iter().all(|r| r.arms.nth(0).and_then(|a| xt.arms.get(a.index())).is_some_and(|a| a.is_placed())),
        "both HostChild and Badge are placed with zero hosts"
    );
    let x_after = x_regions[1].seat.expect("seat").after.expect("after TextBase");
    assert!(x_plan.made_object(x_page, x_after).is_some(), "after TextBase is a made object in Page");
}

/// Lifting `Scroll` and `ScrollAsHolder` routes every checker-accepted
/// placement of `scroll` (and `scroll` as holder) through check and emit with
/// zero faults and full `primer-views` round-trip:
/// - `scroll` in `if`/`else`/`match` arms (with children, own text, and nested
///   `scroll`), with command-created `ElasticScrollPhysicsBase` referenced by
///   `ScrollConstraintBase` via `EngineValue::Object`, scene-file scrolls
///   keeping `physicsId = 0` with `ElasticScrollPhysicsBase` in the scene file,
///   and `StateMachineBase` on its artboard;
/// - file-held and command-made `scroll` holding `if`, `match`, placed `use`,
///   and instance-made elements (first child, after static sibling, after
///   created region, and inside an outer file-route arm), seated in the
///   scroll's inner content box rather than its outer viewport box;
/// - `scroll` with own text seating a first-child `if` after its leading words
///   box inside its content box;
/// - an unartboarded placed component holding a `scroll` still emitting
///   `ElasticScrollPhysicsBase` in the scene file and `StateMachineBase` on
///   its parent's artboard;
/// - `scroll` with `scroll-timeline=` staying on the file route under
///   `Animation` so a sibling follower never faults.
#[test]
fn scroll_and_scroll_as_holder_placements_route_to_commands_without_fault() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::ArmRoute;

    let main_for = |comp: &str, file: &str| {
        format!(
            "use {comp} from \"{file}\"\n\nroutes nav\n  home \"/\"\n\nevent client started()\n\ncomponent App\n  on started\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      {comp}\n"
        )
    };
    let round_trip = |label: &str, plan: &primer_plan::Plan, _scene: &primer_compile::Scene| {
        let encoded = primer_plan::encode_plan(plan.tables()).unwrap_or_else(|err| panic!("{label} encode: {err:?}"));
        let decoded = primer_plan::decode_plan(&encoded).unwrap_or_else(|err| panic!("{label} decode: {err:?}"));
        assert_eq!(decoded.assets, plan.assets(), "{label} round-trip");
        assert_eq!(decoded.transitions, plan.transitions(), "{label} round-trip");
    };
    let find_comp = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };

    // 1. Every `scroll` placement inside choices, and file-held + made `scroll` as holder.
    let main_page = main_for("Page", "page");
    let page = r##"use Badge from "badge"

component Page
  state open = true
  state inner = true
  state outer_file = true
  state pick: option<string> = some("A")
  state n = 0

  action bump
    n = n + 1

  view
    column height=600 gap=8
      text "Anchor" font-size=16 id="anchor"
      if open
        scroll height=120 id="arm_scroll"
          column gap=4
            text "Before" font-size=14
            if inner
              scroll height=60 id="nested_scroll"
                text "Deep" font-size=14
            button press=bump
              text `Tap ${n}` font-size=14
      else
        scroll "Own intro" height=80 id="else_scroll"
          text "Tail" font-size=14
      match pick
        case some(label)
          scroll height=90 id="match_scroll"
            text label font-size=14
        case none
          text "Empty" font-size=14
      scroll height=120 id="file_holder"
        if open
          text "First in scroll" font-size=14 id="first_in_scroll"
        text "Middle" font-size=14 id="mid_in_scroll"
        if inner
          text "After middle" font-size=14 id="after_mid"
        match pick
          case some(v)
            text v font-size=14
          case none
            text "None" font-size=14
        Badge
      scroll "Header text" height=100 id="text_holder"
        if open
          text "Blocked first" font-size=14
        text "Static" font-size=14
        if inner
          text "Seated after static" font-size=14
      if outer_file
        box transition="opacity 200ms linear"
          scroll height=100 id="file_arm_scroll"
            if inner
              text "Inside file arm scroll" font-size=14
            Badge
"##;
    let badge = r##"component Badge
  view
    box padding=4 background-color="#ddeeff"
      text "Badge" font-size=14
"##;
    let files = [("main.pr", main_page.as_str()), ("page.pr", page), ("badge.pr", badge)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    round_trip("scroll placements (default)", &plan, &scene);
    assert!(scene.file.is_empty() && scene.addresses.components().is_empty(), "wholly command-made scroll Experience emits zero .riv bytes");
    let t = plan.tables();
    let page_id = find_comp(t, "Page");
    let badge_id = find_comp(t, "Badge");
    assert!(
        t.arms.iter().all(|arm| match arm.shows {
            primer_plan::Shows::Component { component, .. } if component == badge_id => arm.route == ArmRoute::Created,
            _ => true,
        }),
        "every Badge use inside scrolls takes ArmRoute::Created"
    );
    // Created `scroll` elements create their own `ElasticScrollPhysicsBase` and
    // wire `ScrollConstraintBase.physicsId` via `EngineValue::Object(pos)`.
    let is_scroll_constraint = |kind: u16| primer_compile::engine_keys::type_symbol_for_key(kind) == Some("ScrollConstraintBase");
    let is_scroll_physics = |kind: u16| primer_compile::engine_keys::type_symbol_for_key(kind) == Some("ElasticScrollPhysicsBase");
    let is_physics_id = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("ScrollConstraintBase::physicsIdPropertyKey");
    let is_overflow_y = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("LayoutCssStyleBase::overflowYPropertyKey");
    let mut created_scroll_constraints = 0usize;
    for el in &t.elements {
        let start = el.objects.start as usize;
        let len = el.objects.len as usize;
        let objects = &t.element_objects[start..start + len];
        for obj in objects {
            if !is_scroll_constraint(obj.kind) {
                continue;
            }
            created_scroll_constraints += 1;
            let c_start = obj.constants.start as usize;
            let c_len = obj.constants.len as usize;
            let phys_const = t.constants[c_start..c_start + c_len]
                .iter()
                .find(|c| is_physics_id(c.property))
                .expect("created ScrollConstraintBase sets physicsId");
            let primer_plan::EngineValue::Object(pos) = phys_const.value else {
                panic!("created ScrollConstraintBase physicsId must be EngineValue::Object, got {:?}", phys_const.value);
            };
            let target = &objects[pos as usize];
            assert!(
                is_scroll_physics(target.kind),
                "created ScrollConstraintBase physicsId must point to ElasticScrollPhysicsBase"
            );
            assert_eq!(target.parent, obj.parent, "created ElasticScrollPhysicsBase shares the scroll content parent");
        }
    }
    assert!(created_scroll_constraints > 0, "created scroll elements include ScrollConstraintBase");
    assert!(
        t.constants.iter().any(|c| is_overflow_y(c.property) && matches!(c.value, primer_plan::EngineValue::Unsigned(3))),
        "created scroll viewport sets overflowY = scroll (3)"
    );
    // For file_holder, its seated regions target its inner content box, not its outer viewport box.
    let file_holder_obj = names.object(page_id, "file_holder").expect("file_holder");
    let first_region = t
        .regions_of(page_id)
        .expect("Page regions")
        .iter()
        .find(|r| {
            r.seat.is_some()
                && r.arms.iter().any(|arm| {
                    matches!(t.arms[arm.index()].shows, primer_plan::Shows::Object(obj) if names.name(page_id, obj) == Some("first_in_scroll"))
                })
        })
        .expect("first_in_scroll region");
    assert_ne!(first_region.object, file_holder_obj, "region holder is content box, not outer viewport");

    // 3. Unartboarded placed component holding a `scroll` inside a plain parent:
    //    scene file still emits `ElasticScrollPhysicsBase` and parent keeps `StateMachineBase`.
    let plain_parent = r##"use Scroller from "scroller"

component Page
  view
    column height=300
      Scroller
"##;
    let scroller_comp = r##"component Scroller
  view
    scroll height=120 id="inner_scroller"
      column
        text "Line 1" font-size=14
        text "Line 2" font-size=14
"##;
    let placed_scroll_files = [("main.pr", main_page.as_str()), ("page.pr", plain_parent), ("scroller.pr", scroller_comp)];
    let (ps_plan, _, ps_scene) = compile_with_scene_in(&placed_scroll_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&placed_scroll_files)));
    round_trip("placed component holding scroll", &ps_plan, &ps_scene);
    let pst = ps_plan.tables();
    let scroller_id = find_comp(pst, "Scroller");
    let _ps_page_id = find_comp(pst, "Page");
    assert!(ps_scene.file.is_empty() && ps_scene.addresses.components().is_empty(), "placed scroll Experience emits zero .riv bytes");
    assert!(
        pst.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == scroller_id) && arm.is_placed()),
        "Scroller is placed with no host"
    );

    // 4. `scroll` with `scroll-timeline=` now takes `ArmRoute::Created` with
    //    command-route follow (`PlayFollow`/`BindSource`).
    let timeline_page = r##"keyframes fade
  0% opacity=1
  100% opacity=0.2

component Page
  state open = true
  view
    column height=300
      box animation="fade linear" animation-timeline="--feed" animation-range="0 100"
        text "Header" font-size=14
      if open
        scroll height=160 scroll-timeline="--feed y"
          box height=400
"##;
    let tl_files = [("main.pr", main_page.as_str()), ("page.pr", timeline_page)];
    let (tl_plan, _, tl_scene) = compile_with_scene_in(&tl_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&tl_files)));
    round_trip("scroll-timeline in if arm", &tl_plan, &tl_scene);
    assert_eq!(tl_plan.tables().arms[0].route, ArmRoute::Created, "scroll with scroll-timeline= takes created route");
    assert!(!tl_plan.tables().follows.is_empty(), "scroll with scroll-timeline= emits command-route follow");
}

/// Lifting `SplitUnsizedTextSizer`: every placement the checker accepts for
/// unsized text (`font-size` omitted) compiles through check and emit with no
/// compiler fault, routes arms to `ArmRoute::Created`, and attaches made
/// targets to the unconditional `ObjectId(0)` sizer binding (and file targets
/// to an unconditional file-side sizer when both routes hold unsized text).
#[test]
fn split_unsized_text_sizer_lifted_across_placements() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, BindingId, ElementAt, Shows};

    let main_plain = "\
use Page from \"page\"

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
      Page
";

    let comp_id = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };

    // 1. Two created arms of `if`/`else` with no unconditional unsized text.
    let if_else = "\
component Page
  state on = true
  view
    column
      if on
        text \"A\"
      else
        text \"B\"
";
    let files = [("main.pr", main_plain), ("page.pr", if_else)];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let t = plan.tables();
    let page = comp_id(t, "Page");
    assert_eq!(t.arms.len(), 2);
    assert!(t.arms.iter().all(|arm| arm.route == ArmRoute::Created), "both if/else arms created");
    let size_bindings: Vec<BindingId> = (0..t.bindings.len())
        .filter(|&i| t.bindings[i].component == page && t.string(t.bindings[i].key) == Some("font-size"))
        .map(|i| BindingId(u32::try_from(i).unwrap()))
        .collect();
    assert_eq!(size_bindings.len(), 1, "one made sizer binding");
    assert_eq!(t.bindings[size_bindings[0].index()].object, ObjectId(0));
    assert!(plan.binding_made(size_bindings[0]));
    assert_eq!(plan.binding_under(size_bindings[0]), None);
    assert_eq!(t.binding_targets_of(size_bindings[0]).len(), 4, "two unsized texts * (fontSize + opsz)");
    assert!(scene.file.is_empty() && scene.addresses.components().is_empty(), "no file font-size property address");

    // 2. `match` with 3 arms of unsized text and no unconditional unsized text.
    let match_cases = "\
component Page
  state tier = 0
  view
    column
      if tier == 0
        text \"Zero\"
      else if tier == 1
        text \"One\"
      else
        text \"Two\"
";
    let files = [("main.pr", main_plain), ("page.pr", match_cases)];
    let (plan, _, _) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let t = plan.tables();
    let page = comp_id(t, "Page");
    assert_eq!(t.arms.len(), 3);
    assert!(t.arms.iter().all(|arm| arm.route == ArmRoute::Created), "all 3 match arms created");
    let b0 = BindingId(t.bindings.iter().position(|b| b.component == page && t.string(b.key) == Some("font-size")).unwrap() as u32);
    assert_eq!(t.bindings[b0.index()].object, ObjectId(0));
    assert_eq!(t.binding_targets_of(b0).len(), 6, "three unsized texts * (fontSize + opsz)");

    // 3. Hybrid: unsized text in created arms AND in the file before and after.
    let hybrid = "\
component Page
  state on = true
  view
    column
      text \"Before\"
      if on
        text \"Arm A\"
      else
        text \"Arm B\"
      text \"After\"
";
    let files = [("main.pr", main_plain), ("page.pr", hybrid)];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let t = plan.tables();
    let page = comp_id(t, "Page");
    assert!(scene.file.is_empty());
    assert_eq!(t.arms.len(), 2);
    assert!(t.arms.iter().all(|arm| arm.route == ArmRoute::Created), "hybrid arms created");
    let size_bindings: Vec<BindingId> = (0..t.bindings.len())
        .filter(|&i| t.bindings[i].component == page && t.string(t.bindings[i].key) == Some("font-size"))
        .map(|i| BindingId(u32::try_from(i).unwrap()))
        .collect();
    assert_eq!(size_bindings.len(), 1, "single unconditional made sizer covers all unsized texts");
    let made_b = size_bindings[0];
    assert!(plan.binding_made(made_b));
    assert_eq!(t.bindings[made_b.index()].object, ObjectId(0));
    assert_eq!(plan.binding_under(made_b), None);
    assert_eq!(t.binding_targets_of(made_b).len(), 8, "Before + Arm A + Arm B + After * (fontSize + opsz)");

    // 4. File-route arm (e.g. host-route `use`) with unsized text BEFORE a created arm
    //    holding unsized text and an unconditional file-held unsized text.
    let main_file_arm = "\
use Page from \"page\"
use HostChild from \"host\"
use FlyPeer from \"fly_peer\"

routes nav
  home \"/\"
  host_screen \"/host\"
  fly_peer \"/fly_peer\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page
      if e.name == \"host_screen\"
        HostChild
      if e.name == \"fly_peer\"
        FlyPeer presentation=\"custom\"
";
    let fly_peer_stub = "component FlyPeer\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=80 height=40\n";
    let host_stub = "component HostChild\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=40 height=20\n      text \"Host\" font-size=16\n";
    let file_arm_before = "\
use HostChild from \"host\"
component Page
  state a = true
  state b = true
  view
    column
      if a
        column
          text \"Gated\"
          HostChild
      text \"Divider\" font-size=16
      if b
        text \"Created\"
      text \"Footer\"
";
    let files = [("main.pr", main_file_arm), ("page.pr", file_arm_before), ("host.pr", host_stub), ("fly_peer.pr", fly_peer_stub)];
    // On the product command route (`compile_with_scene_in`), all arms are Created with zero hosts.
    let (cmd_plan, _, cmd_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let ct = cmd_plan.tables();
    let cmd_page = comp_id(ct, "Page");
    assert!(cmd_scene.file.is_empty(), "command route emits zero .riv bytes");
    assert!(cmd_scene.addresses.component(cmd_page).is_none());
    assert!(ct.arms.iter().all(|a| a.route == ArmRoute::Created));

    // 5. Nested `if` inside a created arm where only the inner arm has unsized text.
    let nested_only = "\
component Page
  state outer = true
  state inner = true
  view
    column
      if outer
        column
          if inner
            text \"Deep\"
";
    let files = [("main.pr", main_plain), ("page.pr", nested_only)];
    let (plan, _, _) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let t = plan.tables();
    assert_eq!(t.arms.len(), 2);
    assert!(t.arms.iter().all(|arm| arm.route == ArmRoute::Created), "outer and inner arms created");

    // 6. Placed wholly-made component with ONLY a top-level `if`/`else` of unsized text
    //    (zero unconditional elements).
    let page_using_badge = "\
use Badge from \"badge\"
component Page
  state on = true
  view
    column
      Badge(on=on)
";
    let badge = "\
component Badge
  props
    on: boolean
  view
    if on
      text \"Yes\"
    else
      text \"No\"
";
    let files = [("main.pr", main_plain), ("page.pr", page_using_badge), ("badge.pr", badge)];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let t = plan.tables();
    let page_id = comp_id(t, "Page");
    let badge_id = comp_id(t, "Badge");
    assert!(
        t.arms.iter().any(|arm| arm.route == ArmRoute::Created && matches!(arm.shows, Shows::Component { component, .. } if component == badge_id)),
        "Badge is placed on Arm::Placed"
    );
    assert!(
        !t.elements.iter().any(|el| el.component == badge_id && matches!(el.at, ElementAt::Instance { .. })),
        "Badge has zero unconditional elements"
    );
    let badge_sizer = BindingId(t.bindings.iter().position(|b| b.component == badge_id && t.string(b.key) == Some("font-size")).expect("Badge sizer") as u32);
    assert_eq!(t.bindings[badge_sizer.index()].object, ObjectId(0));
    assert!(plan.binding_made(badge_sizer));
    assert_eq!(plan.binding_under(badge_sizer), None);
    assert_eq!(t.binding_targets_of(badge_sizer).len(), 4, "Yes + No * (fontSize + opsz)");
    assert!(scene.file.is_empty() && scene.addresses.components().is_empty(), "placed Badge emits zero .riv bytes");
    let _ = page_id;
}

/// Every placement the checker accepts for `FaceDecl::Running` compiles through
/// check and emit with no compiler fault, taking the command route (`ArmRoute::Created`
/// or placed use) where no other gate holds it back, filling `faces`/`face_slots`
/// and `binding_targets` with `ValueKind::Face`, listing every font asset in
/// `scene.assets`, and keeping `input` with a running face on the `Input` gate.
#[test]
fn running_face_lifts_on_created_arms_and_placed_uses_and_keeps_input_gated() {
    use primer_compile::{Asset, AssetKind, compile_with_scene_in};
    use primer_plan::{ArmRoute, Shows};

    let font_assets = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 100 },
        Asset { path: "assets/brand-bold.ttf", kind: AssetKind::Font, bytes: 100 },
        Asset { path: "assets/brand-italic.ttf", kind: AssetKind::Font, bytes: 100 },
    ];
    let main = "\
use Page from \"page\"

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
      Page
";
    let badge = "\
font \"Brand\"
  400 = \"assets/brand.ttf\"
  700 = \"assets/brand-bold.ttf\"
  400 italic = \"assets/brand-italic.ttf\"

component Badge
  props
    heavy: boolean
    slanted: boolean
  view
    column
      text \"In placed use\" font-size=16 font-family=\"Brand\" font-weight=(heavy ? 700 : 400) font-style=(slanted ? \"italic\" : \"normal\")
";
    let page = "\
use Badge from \"badge\"

font \"Brand\"
  400 = \"assets/brand.ttf\"
  700 = \"assets/brand-bold.ttf\"
  400 italic = \"assets/brand-italic.ttf\"

style Plain
  font-family=\"Brand\" font-weight=400

style Loud
  font-family=\"Brand\" font-weight=700

component Page
  state open = true
  state heavy = false
  state slanted = false
  state who: option<string> = none
  state typed = \"\"

  action toggle
    heavy = not heavy

  action edit(v: string)
    typed = v

  view
    column
      text \"Anchor\" font-size=16
      if open
        column \"Heading\" font-size=16 font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
          text \"If weight\" font-size=16 font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
          text \"If platform slant\" font-size=16 font-style=(slanted ? \"italic\" : \"normal\")
          text \"If class weight\" font-size=16 class=(heavy ? Loud : Plain)
          button \"Btn face\" press=toggle font-size=16 font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
      else
        text \"Else slant\" font-size=16 font-family=\"Brand\" font-style=(slanted ? \"italic\" : \"normal\")
      match who
        case none
          text \"Match plain\" font-size=16 font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
        case some(name)
          Badge(heavy=heavy, slanted=slanted)
      Badge(heavy=heavy, slanted=slanted)
      if open
        input value=typed change=edit label=\"Field\" placeholder=\"Hint\" font-family=\"Brand\" font-weight=(heavy ? 700 : 400)
";
    let files = [("main.pr", main), ("page.pr", page), ("badge.pr", badge)];
    let is_font_key = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("TextStyleBase::fontAssetIdPropertyKey");
    let comp_id = |t: &primer_plan::Tables, name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };

    // Whole-component made route (`compile_with_scene_in`): `Badge` with a
    // running face is placed (`ArmRoute::Created` + `Shows::Component`),
    // and `input` in `Page` also lifts onto `ArmRoute::Created`.
    let (made_plan, _, made_scene) =
        compile_with_scene_in(&files, &font_assets, &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::PlatformFont { italic: false }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::PlatformFont { italic: true }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand.ttf".to_owned() }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand-bold.ttf".to_owned() }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand-italic.ttf".to_owned() }));
    let mt = made_plan.tables();
    let made_page_id = comp_id(mt, "Page");
    let badge_id = comp_id(mt, "Badge");
    assert!(made_scene.file.is_empty() && made_scene.addresses.components().is_empty(), "running-face made build emits zero .riv bytes");
    assert!(
        mt.elements.iter().any(|row| row.component == badge_id && matches!(row.at, primer_plan::ElementAt::Instance { holder: ObjectId(0), .. })),
        "Badge elements are instance-made"
    );
    let made_regions = mt.regions_of(made_page_id).expect("Page regions");
    let mr_start = mt.components[made_page_id.index()].regions.start;
    for (idx, region) in made_regions.iter().enumerate() {
        let arms = mt.arms_of(RegionId(mr_start + idx as u32)).expect("arms");
        assert!(region.seat.is_some(), "region {idx} is seated");
        assert!(arms.iter().all(|a| a.route == ArmRoute::Created), "region {idx} takes ArmRoute::Created: {arms:?}");
    }
    let use_arms = mt.arms_of(RegionId(mr_start + 2)).expect("unconditional Badge use arm");
    assert!(
        matches!(use_arms[0].shows, Shows::Component { component, .. } if component == badge_id) && use_arms[0].route == ArmRoute::Created,
        "Badge use is placed: {use_arms:?}"
    );
    // 8 in Page's created arms (including `input`) + 1 in placed Badge = 9.
    assert_eq!(mt.faces.len(), 9, "nine made running-face tables (8 in Page + 1 in Badge): {:?}", mt.faces);
    let made_face_targets: Vec<_> = mt
        .binding_targets
        .iter()
        .filter(|bt| matches!(bt.kind, primer_plan::property::ValueKind::Face(_)) && is_font_key(bt.property))
        .collect();
    assert_eq!(made_face_targets.len(), 10, "ten command-route ValueKind::Face targets (9 in Page + 1 in Badge): {made_face_targets:?}");
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::PlatformFont { italic: false }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::PlatformFont { italic: true }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand.ttf".to_owned() }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand-bold.ttf".to_owned() }));
    assert!(made_scene.assets.contains(&primer_plan::SceneAsset::Font { path: "assets/brand-italic.ttf".to_owned() }));
}

/// UNIV-8183 finding 1 (P2): two uses in separate files at the exact same
/// line and column do not collide in `placed_uses`. Placing `Good()` in
/// `first.pr` must leave `Slow()` (a `scroll` root, not made) in `second.pr`
/// on the host route with zero compiler faults.
#[test]
fn placed_uses_at_same_line_and_column_in_different_files_do_not_collide() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::ArmRoute;

    let main = "\
use First from \"first\"
use Second from \"second\"
use Slow from \"slow\"
use FlyPeer from \"fly_peer\"

routes nav
  first \"/\"
  second \"/second\"
  slow_screen \"/slow\"
  fly_peer \"/fly_peer\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"first\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First
      if e.name == \"second\"
        Second
      if e.name == \"slow_screen\"
        Slow
      if e.name == \"fly_peer\"
        FlyPeer presentation=\"custom\"
";
    let good = "\
component Good
  view
    box padding=6 background-color=\"#ddeeff\"
      text \"Good\" font-size=14
";
    let fly_peer_stub = "component FlyPeer\n  view\n    box id=\"fly_stub\" shared-element=\"fly_stub\" width=80 height=40\n";
    let slow = "\
component Slow
  view
    box id=\"fly_stub\" shared-element=\"fly_stub\" width=40 height=20
      text \"Slow\" font-size=14
";
    // Both `first.pr` and `second.pr` have `column` on line 4 and the use
    // indented 6 spaces on line 5, so both `UseDecl` spans are identical.
    let first = "use Good from \"good\"\ncomponent First\n  view\n    column\n      Good()\n";
    let second = "use Slow from \"slow\"\ncomponent Second\n  view\n    column\n      Slow()\n";
    let files = [
        ("main.pr", main),
        ("first.pr", first),
        ("second.pr", second),
        ("good.pr", good),
        ("slow.pr", slow),
        ("fly_peer.pr", fly_peer_stub),
    ];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("same-span uses in different files faulted: {}", refused.text(&files)));
    let t = plan.tables();
    let find_comp = |name: &str| {
        (0..t.components.len())
            .map(|at| ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    let good_comp = find_comp("Good");
    let slow_comp = find_comp("Slow");
    let first_comp = find_comp("First");
    let second_comp = find_comp("Second");
    assert!(
        t.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == good_comp) && arm.is_placed()),
        "Good use in First is placed"
    );
    assert!(
        t.arms.iter().any(|arm| matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == slow_comp) && arm.is_placed()),
        "Slow use in Second is also placed with zero gates"
    );
    assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes");
    assert!(scene.addresses.component(first_comp).is_none(), "First places Good with no host");
    assert!(scene.addresses.component(second_comp).is_none(), "Second places Slow with no host");
    let _ = ArmRoute::File;
}

/// UNIV-8199 diagnostic oracle: a pinned placed use inside a `stack` after a
/// static `box` and before a later sibling `button` ALREADY compiles with
/// `region.object == stack` and `region.seat == Some(Seat { after: Some(box), order: 0 })`,
/// and `nux_machine::component_view` emits its `Write::Create` with
/// `parent == stack` and `after == Some(box)`.
#[test]
fn pinned_placed_use_in_stack_carries_stack_parent_and_box_after_seat() {
    use primer_compile::compile_with_scene_in;
    use nux_machine::{Environment, ObjectRef, Place, Write};
    use primer_plan::{ElementAt, Seat, Shows};

    let main = "\
use Page from \"page\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Page
";
    let card = "\
component Card
  props
    title: string

  view
    box padding=6 background-color=\"#ddeeff\"
      text title font-size=14
";
    let page = "\
use Card from \"card\"

component Page
  view
    column gap=6 padding=10
      text \"Before\" font-size=14
      stack width=160 height=60 background-color=\"#fafafa\" id=\"holder\"
        box width=160 height=60 id=\"base\"
        Card(title=\"Pin\") top=6 right=8
      text \"After\" font-size=14 id=\"after\"
";
    let files = [("main.pr", main), ("page.pr", page), ("card.pr", card)];
    let (plan, names, _) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let t = plan.tables();
    let page_comp = (0..t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| t.string(t.components[one.index()].name) == Some("Page"))
        .expect("Page");
    let card_comp = (0..t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| t.string(t.components[one.index()].name) == Some("Card"))
        .expect("Card");
    let stack_obj = names.object(page_comp, "holder").expect("holder");
    let box_obj = names.object(page_comp, "base").expect("base");

    let region_start = t.components[page_comp.index()].regions.start;
    let (pin_region_id, pin_region) = t
        .regions_of(page_comp)
        .expect("Page regions")
        .iter()
        .enumerate()
        .find_map(|(offset, region)| {
            let rid = primer_plan::RegionId(region_start + u32::try_from(offset).unwrap());
            t.arms_of(rid)
                .is_some_and(|arms| {
                    arms.iter().any(|arm| {
                        arm.is_placed()
                            && matches!(arm.shows, Shows::Component { component, .. } if component == card_comp)
                    })
                })
                .then_some((rid, region))
        })
        .expect("Card placed region in Page");
    assert_eq!(pin_region.object, stack_obj, "pinned Card region holder is stack");
    assert_eq!(
        pin_region.seat,
        Some(Seat { after: Some(box_obj), order: 1 }),
        "pinned Card seat is directly after box"
    );

    let (page_view, nested, writes) =
        nux_machine::component_view(&plan, page_comp, &[], &[], Environment::default(), Place::default())
            .expect("Page component_view");
    let page_base = page_view.made_with.expect("Page made_with");
    let (stack_el, stack_pos) = plan.made_object(page_comp, stack_obj).expect("stack made object");
    let (box_el, box_pos) = plan.made_object(page_comp, box_obj).expect("box made object");
    let stack_id = page_base + plan.instance_place(stack_el).expect("stack place") + u64::from(stack_pos);
    let box_id = page_base + plan.instance_place(box_el).expect("box place") + u64::from(box_pos);

    let card_nested = nested
        .iter()
        .find(|n| n.step.region == pin_region_id)
        .expect("Card nested instance");
    let card_base = card_nested.state.made_with.expect("Card made_with");
    let card_root_el = plan
        .instance_content(card_comp)
        .iter()
        .copied()
        .find(|el| matches!(t.elements[el.index()].at, ElementAt::Instance { holder: primer_plan::ObjectId(0), .. }))
        .expect("Card root element");
    let card_root_id = card_base + plan.instance_place(card_root_el).expect("Card root place");

    let card_create = writes
        .iter()
        .find_map(|w| match w {
            Write::Create { id, parent, after, .. } if *id == card_root_id => Some((*parent, *after)),
            _ => None,
        })
        .expect("Card root Create write");
    assert_eq!(
        card_create,
        (Some(ObjectRef::Id(stack_id)), Some(ObjectRef::Id(box_id))),
        "Card(title=\"Pin\") root Create already sits in stack right after box"
    );
}

/// Lifting `SwipeDrag`: every placement the checker accepts for `swiperight=`,
/// `swipeleft=`, and `-primer-drag-timeline=` (with sibling, child, self, and
/// across-arm followers, in `if`/`else`/`match`/nested `if` arms and in a made
/// component through a placed `use`) takes the command route, emits
/// `DragSourceBase` in `element_objects`, lowers command-route follows into
/// `follows` tables, and round-trips through both `primer-plan` and `primer-views`.
#[test]
fn swipe_drag_gate_lifted_every_placement_emits_drag_source_and_follows() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, ElementAt, FollowRef};

    const MAIN: &str = r##"use Page from "page"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page
"##;
    const PAGE: &str = r##"use SwipeTile from "tile"

keyframes fade
  0% opacity=0.2
  100% opacity=1

keyframes tilt
  0% opacity=0.4
  50% opacity=0.8
  100% opacity=1

component Page
  state shown = true
  state inner = true
  state mode: option<string> = some("Match swipe")
  state n = 0

  action accept
    n = n + 1

  action skip
    n = n - 1

  view
    column gap=8 padding=12
      box id="outside_follower" animation="fade linear" animation-timeline="--arm" animation-range="0 100"
        text "Follows arm" font-size=14
      box id="file_card" swiperight=accept -primer-drag-timeline="--file x"
        text "File card" font-size=14
      if shown
        column gap=6
          box id="arm_card" swiperight=accept swipeleft=skip -primer-drag-timeline="--arm x" animation="tilt ease-in-out" animation-timeline="--arm"
            box id="arm_child_follower" animation="fade linear" animation-timeline="--arm" animation-range="0 80"
              text "Child follower" font-size=14
          box id="follows_file" animation="fade linear" animation-timeline="--file"
            text "Follows file" font-size=14
          if inner
            box id="nested_card" swipeleft=skip
              text "Nested swipe" font-size=14
      else
        box id="else_card" swiperight=accept
          text "Else swipe" font-size=14
      match mode
        case some(label)
          box id="match_card" swipeleft=skip
            text label font-size=14
        case none
          text "Other" font-size=14
      SwipeTile(on_right=accept, on_left=skip)
"##;
    const TILE: &str = r##"keyframes tile_fade
  0% opacity=0.25
  100% opacity=1

component SwipeTile
  props
    on_right: action
    on_left: action
  state open = true

  view
    column gap=6
      box id="tile_backdrop" animation="tile_fade linear" animation-timeline="--tile" animation-range="0 100"
        text "Tile backdrop" font-size=14
      if open
        box id="tile_card" swiperight=on_right swipeleft=on_left -primer-drag-timeline="--tile x"
          box id="tile_badge" animation="tile_fade linear" animation-timeline="--tile"
            text "Tile card" font-size=14
"##;

    let files = [("main.pr", MAIN), ("page.pr", PAGE), ("tile.pr", TILE)];
    let is_drag_source = |kind: u16| primer_compile::engine_keys::type_symbol_for_key(kind) == Some("DragSourceBase");
    // Default wholly-made component route (`compile_with_scene_in`):
    // `Page` and `SwipeTile` are wholly made on the command route, all 6 cards
    // emit `DragSourceBase` in `element_objects`, and follows resolve through
    // `FollowRef::Made`.
    let (made_plan, _, made_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let mt = made_plan.tables();
    for arm in &mt.arms {
        if matches!(arm.shows, primer_plan::Shows::Object(_)) {
            assert_eq!(arm.route, ArmRoute::Created, "swipe/drag arm should take ArmRoute::Created: {arm:?}");
        }
    }
    let made_all_drag_sources = mt.element_objects.iter().filter(|obj| is_drag_source(obj.kind)).count();
    assert_eq!(made_all_drag_sources, 6, "all 6 swipe cards are command-made on default route: {made_all_drag_sources}");
    assert_eq!(mt.follows.len(), 6, "all 6 command-route follows emitted: {:?}", mt.follows);
    let tile_id = (0..mt.components.len())
        .map(|i| ComponentId(u32::try_from(i).unwrap()))
        .find(|c| mt.string(mt.components[c.index()].name) == Some("SwipeTile"))
        .expect("SwipeTile component");
    let _page_id = (0..mt.components.len())
        .map(|i| ComponentId(u32::try_from(i).unwrap()))
        .find(|c| mt.string(mt.components[c.index()].name) == Some("Page"))
        .expect("Page component");
    assert!(
        mt.elements.iter().any(|row| row.component == tile_id && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
        "SwipeTile is wholly made on the command route"
    );
    assert!(made_scene.file.is_empty() && made_scene.addresses.components().is_empty(), "wholly command-made swipe Experience emits zero .riv bytes");
    assert!(
        mt.follows_of(tile_id).len() == 2 && mt.follows_of(tile_id).iter().all(|f| matches!(f.source, FollowRef::Made { .. })),
        "SwipeTile's two follows both resolve through FollowRef::Made"
    );
    let made_plan_bytes = primer_plan::encode_plan(made_plan.tables()).expect("made plan encodes");
    let _ = primer_plan::Plan::load(primer_plan::decode_plan(&made_plan_bytes).expect("made plan decodes"), &primer_plan::Provides::nothing()).expect("decoded made plan loads");
}

/// Regression (UNIV-8296 P1 #2): a command-made paragraph with multiple styled
/// runs and `animation-timeline="--drag"` passes `paragraph_runs` into
/// `animation_tracks`, so `font-size` follow tracks target every run's
/// `TextStylePaintBase` (both when `font-size` is the sole keyed property and
/// when combined with `opacity`).
#[test]
fn made_follow_animation_on_paragraph_targets_styled_runs() {
    use primer_compile::compile_with_scene;
    use primer_compile::engine_keys::{property_symbol_for_key, type_symbol_for_key};

    const MAIN: &str = "use Page from \"page\"\n\nroutes nav\n  page \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"page\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Page(close=close)  presentation=\"cover\"\n";
    let page = "\
keyframes grow
  0% font-size=16
  100% font-size=24

keyframes grow_fade
  0% font-size=16 opacity=0.5
  100% font-size=24 opacity=1

component Page
  props
    close: action

  view
    column
      box swiperight=close -primer-drag-timeline=\"--drag x\"
        text \"Card\"
      text animation=\"grow linear\" animation-timeline=\"--drag\"
        text \"Hello \"
        text \"world\" font-weight=700
      text animation=\"grow_fade linear\" animation-timeline=\"--drag\"
        text \"Alpha \"
        text \"Beta\"
";
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (plan, _, _) = compile_with_scene(&files, "main", &HEADER)
        .unwrap_or_else(|refused| panic!("paragraph follow animation must compile cleanly: {}", refused.text(&files)));
    let bytes = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
    let reopened = primer_plan::Plan::load(
        primer_plan::decode_plan(&bytes).expect("plan decodes"),
        &primer_plan::Provides::nothing(),
    )
    .expect("plan reloads without empty-target error");
    let t = reopened.tables();
    assert_eq!(t.follows.len(), 2, "both command-made paragraphs emit follow rows: {:?}", t.follows);

    let is_keyed_prop = |kind: u16| type_symbol_for_key(kind) == Some("KeyedPropertyBase");
    let is_prop_key = |key: u16| property_symbol_for_key(key) == Some("KeyedPropertyBase::propertyKeyPropertyKey");
    let is_font_size = |val: &primer_plan::EngineValue| {
        matches!(
            val,
            primer_plan::EngineValue::Unsigned(k)
                if u16::try_from(*k).ok().and_then(property_symbol_for_key) == Some("TextStyleBase::fontSizePropertyKey")
        )
    };
    let is_opacity = |val: &primer_plan::EngineValue| {
        matches!(
            val,
            primer_plan::EngineValue::Unsigned(k)
                if u16::try_from(*k).ok().and_then(property_symbol_for_key) == Some("WorldTransformComponentBase::opacityPropertyKey")
        )
    };

    let count_keyed = |follow_idx: usize, pred: &dyn Fn(&primer_plan::EngineValue) -> bool| -> usize {
        let row = &t.follows[follow_idx];
        let mut count = 0usize;
        for part_idx in row.parts.start..row.parts.start + row.parts.len {
            let part = &t.follow_parts[part_idx as usize];
            if !is_keyed_prop(part.kind) {
                continue;
            }
            let consts = t.follow_constants_of(primer_plan::FollowPartId(part_idx)).expect("part constants");
            if consts.iter().any(|c| is_prop_key(c.property) && pred(&c.value)) {
                count += 1;
            }
        }
        count
    };

    // First paragraph (`grow`): 2 runs -> 2 font-size tracks (not 0!).
    assert_eq!(count_keyed(0, &is_font_size), 2, "grow follow keys font-size on both styled runs");
    assert!(t.follow_targets_of(primer_plan::FollowId(0)).expect("follow 0 targets").len() >= 2);

    // Second paragraph (`grow_fade`): 2 runs -> 2 font-size tracks PLUS 1 box opacity track.
    assert_eq!(count_keyed(1, &is_font_size), 2, "grow_fade follow keeps font-size on both styled runs");
    assert_eq!(count_keyed(1, &is_opacity), 1, "grow_fade follow also keys opacity on the paragraph box");
}

/// Lifting `SceneFileGate::FlownInMove` (Stage 8 / UNIV-7604):
/// - `move` screens and their flown elements (`box`, `text`, placed `use`)
///   are wholly made by command with `LayoutCssStyleBase::flightKeyPropertyKey`
///   written in `constants` / `site_constants`, while `LiveFlightBase`,
///   `LiveStepBase`, and `LiveStepUnitBase` stay emitted on the artboards/page.
/// - Non-flying elements and elements riding a flown parent carry no `flightKey`.
/// - Instance-made flown elements (`compile_with_scene_made_in`) compile cleanly
///   and carry `flightKey` in `constants`.
/// - A component that carries its own screen-level `flightKey`s keeps its host
///   when used inside another component (`SceneFileGate::Use`) so its screen
///   flight keys do not collide with the caller's artboard.
#[test]
fn lifted_flown_in_move_emits_flight_keys_on_made_elements_and_placed_uses() {
    use primer_compile::compile_with_scene_in;
    use primer_plan::{ArmRoute, ElementAt, EngineValue};

    let flight_key_prop = primer_compile::engine_keys::key_for_symbol("LayoutCssStyleBase::flightKeyPropertyKey")
        .expect("flightKeyPropertyKey");
    let layout_css_type = primer_compile::engine_keys::key_for_symbol("LayoutCssStyleBase")
        .expect("LayoutCssStyleBase");

    let made_flight_key = |plan: &primer_plan::Plan, names: &primer_plan::SceneNames, comp: ComponentId, id: &str| -> Option<u32> {
        let obj = names.object(comp, id)?;
        let (el_id, _) = plan.made_object(comp, obj)?;
        let t = plan.tables();
        let el_row = &t.elements[el_id.index()];
        let objs = t.element_objects_of(el_id)?;
        for (pos, made_obj) in objs.iter().enumerate() {
            if made_obj.kind != layout_css_type {
                continue;
            }
            let row_num = el_row.objects.start + u32::try_from(pos).unwrap();
            for c in t.constants_of(row_num)? {
                if c.property == flight_key_prop
                    && let EngineValue::Unsigned(key) = c.value
                {
                    return Some(key);
                }
            }
        }
        None
    };

    // 1. Wholly-made move screens with flown box, riding child, flown text, and placed use.
    let source = r##"event client opened()

routes nav
  plans "/plans"
  checkout "/checkout"

component App
  on opened
    begin
  action begin
    nav = push(nav, path("plans"))
  action next
    nav = push(nav, path("checkout"))
  action back_out
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(go=next) presentation="cover"
      if e.name == "checkout"
        Checkout(close=back_out) presentation="custom"

component Progress
  view
    box width=200 height=8 background-color="#00aa00"

component Plans
  props
    go: action
  view
    column width="100%" height="100%" padding=24 gap=12
      Progress id="bar" shared-element="bar"
      box id="card" shared-element="card" height=80 background-color="#ff0000"
        text "Nested" id="nested"
      text "Choose" id="title" shared-element="title"
      button id="go" press=go
        text "Go"

component Checkout
  props
    close: action
  view
    column width="100%" height="100%" padding=24 gap=12
      Progress id="bar" shared-element="bar"
      box id="card" shared-element="card" height=200 background-color="#00ff00"
        text "Nested" id="nested"
      text "Checkout" id="title" shared-element="title"
      button id="back" shared-element="back" press=close
        text "Back"
"##;
    let files = [("main.pr", source)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let t = plan.tables();
    let find_comp = |name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let plans = find_comp("Plans");
    let checkout = find_comp("Checkout");
    let progress = find_comp("Progress");

    for (label, comp) in [("Plans", plans), ("Checkout", checkout), ("Progress", progress)] {
        assert!(
            t.elements.iter().any(|row| row.component == comp && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
            "{label} is wholly made on the command route"
        );
    }
    assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for custom screens");
    assert!(scene.addresses.page().is_none());
    assert!(scene.addresses.component(plans).is_none(), "Progress is placed in Plans");
    assert!(scene.addresses.component(checkout).expect("Checkout timing-only addr").hosts().is_empty(), "Progress is placed in Checkout");
    assert!(
        t.arms.iter().filter(|a| matches!(a.shows, primer_plan::Shows::Component { component, .. } if component == progress)).all(|a| a.route == ArmRoute::Created && a.is_placed()),
        "both Progress uses are placed"
    );

    let hash = primer_plan::property::flight_key_hash;
    for (label, comp) in [("Plans", plans), ("Checkout", checkout)] {
        assert_eq!(made_flight_key(&plan, &names, comp, "card"), Some(hash("card")), "{label}.card flightKey");
        assert_eq!(made_flight_key(&plan, &names, comp, "title"), Some(hash("title")), "{label}.title flightKey");
        assert_eq!(made_flight_key(&plan, &names, comp, "nested"), None, "{label}.nested has no shared-element");
    }
    assert_eq!(made_flight_key(&plan, &names, plans, "go"), None, "non-flying button has no flightKey");
    assert_eq!(made_flight_key(&plan, &names, checkout, "back"), Some(hash("back")), "Checkout.back emits hashed flightKey");

    let bar_site_keys: Vec<u32> = t
        .site_constants
        .iter()
        .filter_map(|sc| match (&sc.value, sc.property == flight_key_prop) {
            (EngineValue::Unsigned(k), true) => Some(*k),
            _ => None,
        })
        .collect();
    assert_eq!(bar_site_keys, vec![hash("bar"), hash("bar")], "both placed Progress uses emit hashed flightKey in site_constants");

    // Checkout's addr carries presentation timing and has no file view element for `card`.
    let checkout_addr = scene.addresses.component(checkout).expect("Checkout addr");
    assert!(checkout_addr.object(names.object(checkout, "card").expect("card")).is_none(), "card is command-made");
    assert!(checkout_addr.timing().is_some(), "Checkout keeps presentation timing");

    // Plan round-trips cleanly.
    let encoded = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
    let decoded = primer_plan::decode_plan(&encoded).expect("plan decodes");
    assert_eq!(decoded.assets, plan.assets());
    assert_eq!(decoded.transitions, plan.transitions());

    // 2. A component carrying its own screen-level flight keys clears them when embedded.
    let embedded = r##"event client opened()

routes nav
  home "/home"
  detail "/detail"
  card "/card"

component App
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home presentation="cover"
      if e.name == "detail"
        Detail presentation="custom"
      if e.name == "card"
        Card presentation="custom"

component Card
  view
    box width="100%" height="100%" background-color="#0000ff"
      box id="badge" shared-element="badge" width=40 height=40 background-color="#ff00ff"

component Home
  view
    column width="100%" height="100%"
      box id="hero" shared-element="hero" height=80 background-color="#ff0000"
      Card id="placed" width=200 height=120
      box id="badge" shared-element="badge" width=40 height=40 background-color="#ffff00"

component Detail
  view
    column width="100%" height="100%"
      box id="hero" shared-element="hero" height=200 background-color="#00ff00"
"##;
    let emb_files = [("main.pr", embedded)];
    let (emb_plan, _, emb_scene) = compile_with_scene_in(&emb_files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&emb_files)));
    let et = emb_plan.tables();
    let efind = |name: &str| {
        (0..et.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| et.string(et.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    let e_home = efind("Home");
    let e_card = efind("Card");
    let e_detail = efind("Detail");
    assert!(emb_scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for move screens");
    assert!(emb_scene.addresses.page().is_none(), "zero-.riv move compile carries no PageAddress");
    assert!(
        emb_scene.addresses.component(e_home).is_none(),
        "Card with its own screen-level flightKey is now placed inside Home with zero hosts"
    );
    assert!(
        emb_scene.addresses.component(e_detail).expect("Detail timing-only addr").timing().is_some(),
        "Detail keeps its presentation timing metadata"
    );
    assert!(
        et.elements.iter().any(|row| row.component == e_card && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
        "Card is wholly command-made"
    );
    assert!(
        et.bindings.iter().any(|b| b.component == e_card && et.string(b.key) == Some("inherited flight key")),
        "Card clears its screen-level flightKey when placed via its synthetic inherited flight key binding"
    );
    assert!(
        et.elements.iter().any(|row| row.component == e_detail && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
        "Detail has no host uses and is wholly made on the command route"
    );
}

#[test]
fn command_made_paragraph_run_running_face_writes_plan_face_table() {
    use primer_compile::compile_with_scene_in;

    let main = "\
use Page from \"page\"

routes nav
  page \"/\"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path(\"page\"))

  view
    for e in stack(nav) key=e.id
      Page
";
    let page = "\
component Page
  state open = true
  state slanted = false

  view
    column
      text \"Anchor\" font-size=16
      if open
        text font-size=16
          text \"Lead \"
          text \"Accent\" font-style=(slanted ? \"italic\" : \"normal\")
";
    let files = [("main.pr", main), ("page.pr", page)];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let bytes = primer_plan::encode_plan(plan.tables()).expect("encode plan");
    let decoded = primer_plan::decode_plan(&bytes).expect("decode plan");
    let loaded = primer_plan::Plan::load(decoded, &primer_plan::Provides::nothing()).expect("command-made paragraph run face loads cleanly");
    let t = loaded.tables();
    let is_font_key = |key: u16| primer_compile::engine_keys::property_symbol_for_key(key) == Some("TextStyleBase::fontAssetIdPropertyKey");
    assert_eq!(t.faces.len(), 1, "one plan face table for the command-made paragraph run: {:?}", t.faces);
    let face_targets: Vec<_> = t
        .binding_targets
        .iter()
        .filter(|bt| matches!(bt.kind, primer_plan::property::ValueKind::Face(0)) && is_font_key(bt.property))
        .collect();
    assert_eq!(face_targets.len(), 1, "one command-route ValueKind::Face(0) target on the run: {face_targets:?}");
    assert!(scene.assets.contains(&primer_plan::SceneAsset::PlatformFont { italic: false }));
    assert!(scene.assets.contains(&primer_plan::SceneAsset::PlatformFont { italic: true }));
}

/// Regression (UNIV-8302): Stage 6 compiler contracts for slot children:
/// 1. A file-gated feature (a host-route `use` with `transition=`) inside
///    passed children refuses cleanly (`view.use_content`) with zero faults.
/// 2. Nux tests can target `id=` inside passed children (`tap` / `expect missing`).
/// 3. `MapFlow` (`emit_for_host`) collects button navigation/exit edges from
///    buttons inside passed children.
/// 4. Sheet `swipe=` controls inside passed children emit their `swipe_controls`
///    row on the sheet component.
#[test]
fn slot_children_review_contracts() {
    // 1. A `move`-keyed `use` inside passed children compiles cleanly on the command route (zero hosts, zero faults).
    let slotted_move = "\
routes nav
  home \"/\"
  host_screen \"/host\"
  fly_peer \"/fly_peer\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home
      if e.name == \"host_screen\"
        Badge
      if e.name == \"fly_peer\"
        FlyPeer presentation=\"custom\"

component FlyPeer
  view
    box id=\"fly_stub\" shared-element=\"fly_stub\" width=80 height=40

component Badge
  view
    box id=\"fly_stub\" shared-element=\"fly_stub\" width=40 height=20
      text \"B\"

component Card
  slot
  view
    column
      children

component Home
  view
    Card
      Badge
";
    let (sm_plan, _, sm_scene) = primer_compile::compile_with_scene_in(&[("main.pr", slotted_move)], &[], &[], "main", &HEADER)
        .expect("move-keyed use inside slot compiles cleanly with 0 gates");
    assert!(
        sm_plan.tables().components.iter().enumerate().all(|(i, _)| {
            sm_scene.addresses.component(ComponentId(u32::try_from(i).unwrap())).is_none_or(|a| a.hosts().is_empty())
        }),
        "zero HostAddress rows emitted for slotted move-keyed Badge"
    );

    // 2 + 3 + 4. Tests (`tap`/`expect missing`), `MapFlow` exit edge, and sheet `swipe=` control inside Card.
    let main_src = "\
routes nav
  home \"/\"
  sheet \"/sheet\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"sheet\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      if e.name == \"home\"
        Home
      if e.name == \"sheet\"
        Sheet(close=leave)  presentation=\"sheet\" swipe=\"close\"

component Card
  slot
  view
    column
      children

component Home
  view
    text \"Home\"

component Sheet
  props
    close: action
  state show = true
  action hide
    show = false
  view
    column
      Card
        if show
          button id=\"inner\" press=hide
            text \"Hide\"
        button id=\"close\" press=close
          text \"Close\"
";
    let test_src = "\
test \"slot id tap and missing\"
  event started
  tap \"inner\"
  expect missing \"inner\"
  tap \"close\"
";
    let files = [("main.pr", main_src), ("main.test.pr", test_src)];
    let checked = primer_compile::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {e:#?}"));
    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|e| panic!("emit_for_host failed: {e:#?}"));

    // Sheet swipe control row was emitted for `"close"`.
    let t = host.plan.tables();
    assert!(
        t.swipe_controls.iter().any(|row| t.string(row.id) == Some("close")),
        "expected swipe_controls row for \"close\", got {:?}",
        t.swipe_controls
    );

    // Nux test compiled with `within` steps into Card's children slot.
    assert_eq!(host.tests.len(), 1);
    let has_slot_tap = host.tests[0].steps.iter().any(|step| match &step.act {
        primer_compile::Act::Tap(el) if el.id == "inner" => !el.on.is_empty() && !el.on[0].within.is_empty(),
        _ => false,
    });
    assert!(has_slot_tap, "expected tap \"inner\" with non-empty within path: {:?}", host.tests[0].steps);

    // MapFlow includes exit edge from the button passed into Card.
    assert!(
        !host.map.flow.ends.is_empty(),
        "expected MapFlow end from button inside slot children: {:?}",
        host.map.flow
    );
}

/// Regression (UNIV-8302, Codex round 2):
/// - P1 #1: `Card id="card"` with passed children resolves `expect has "card"`
///   to `Card`'s root (not into the slot fill).
/// - P1 #2: transitive prop forwarding `Outer(open, tint)` -> `Inner(tint=tint)`
///   with `column color=tint` around `children` never mis-indexes `Outer`'s prop 0.
/// - P1 #4: `for` passed into a `stack` slot refuses cleanly with `for.in_stack`.
/// - P1 #5: 0-`children` slot receiver compiles with `expect missing` (no fault),
///   and 2-`children` receiver (`if open / children / else / children`) emits 2
///   `ElementOn` entries.
/// - P2 #6: receiver `state tint = "#ff0000"` around `children` compiles cleanly.
/// - P2 #7: receiver with two `children` placements (`row` vs `column`, different
///   colors) specializes cleanly.
/// - P2 #8: `ActionButton` wrapping `children` refuses `button.unnamed` on empty
///   or unlabeled fills, and passes when passed content supplies text.
#[test]
fn slot_children_codex_r2_contracts() {
    // P1 #4: `for` inside a `stack` slot refuses cleanly with `for.in_stack`.
    let for_in_stack = "\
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

component Row
  props
    name: string
  view
    text name

component StackSlot
  slot
  view
    stack
      children

component Home
  state names = [\"A\", \"B\"]
  view
    column
      StackSlot
        for name in names key=name
          Row(name=name)
";
    let err = compile(&[("main.pr", for_in_stack)], "main", &HEADER).expect_err("for in stack slot must refuse");
    assert!(err.faults.is_empty(), "must refuse cleanly with zero faults: {err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "for.in_stack"), "{err:#?}");

    // P2 #8: `ActionButton` wrapping `children` refuses `button.unnamed` on empty or unlabeled fills.
    for (label, fill_body) in [
        ("empty", ""),
        ("unlabeled_box", "        box\n"),
        ("unlabeled_image", "        image src=\"https://example.com/a.png\"\n"),
    ] {
        let src = format!(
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

component ActionButton
  slot
  props
    on_press: action
  view
    button press=on_press
      children

component Home
  action hit
    exit
  view
    column
      ActionButton(on_press=hit)
{fill_body}"
        );
        let err = compile(&[("main.pr", &src)], "main", &HEADER).expect_err("unnamed slotted button must refuse");
        assert!(err.faults.is_empty(), "[{label}] expected zero faults: {err:#?}");
        assert!(
            err.refusals.iter().any(|r| r.id == "button.unnamed"),
            "[{label}] expected button.unnamed, got {err:#?}"
        );
    }

    // P1 #1, #2, #5 + P2 #6, #7: all compile cleanly with zero faults.
    let main_src = "\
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

component Card
  slot
  view
    column
      children

component UnusedSlot
  slot
  view
    column
      text \"No children rendered\"

component FlipSlot
  slot
  props
    open: boolean
  view
    column
      if open
        children
      else
        children

component Inner
  slot
  props
    tint: string
  view
    column color=tint
      children

component Outer
  slot
  props
    open: boolean
    tint: string
  view
    Inner(tint=tint)
      children

component StateCard
  slot
  state tint = \"#ff0000\"
  action flip
    tint = \"#00ff00\"
  view
    column color=tint
      button id=\"flip\" press=flip
        text \"Flip\"
      children

component Dual
  slot
  view
    column
      row color=\"#ff0000\"
        children
      column color=\"#00ff00\"
        children

component Home
  state open = true
  view
    column
      Card id=\"card\"
        text \"Inside Card\" id=\"card_inner\"
      UnusedSlot
        text \"Never mounted\" id=\"ghost\"
      FlipSlot(open=open)
        text \"Flipped\" id=\"flip_inner\"
      Outer(open=true, tint=\"#ff0000\")
        text \"Transitive\" id=\"trans_inner\"
      StateCard
        text \"Stateful\" id=\"state_inner\"
      Dual
        text \"A\"
        spacer height=10
        text \"B\"
";
    let test_src = "\
test \"slot r2 checks\"
  event started
  expect has \"card\"
  expect has \"card_inner\"
  expect missing \"ghost\"
  expect has \"flip_inner\"
  expect has \"trans_inner\"
  expect has \"state_inner\"
";
    let files = [("main.pr", main_src), ("main.test.pr", test_src)];
    let checked = primer_compile::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {e:#?}"));
    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|e| panic!("emit_for_host failed: {e:#?}"));
    assert_eq!(host.tests.len(), 1);
    let flip_entries = host.tests[0].steps.iter().find_map(|s| match &s.act {
        primer_compile::Act::ExpectHas(el) if el.id == "flip_inner" => Some(el.on.len()),
        _ => None,
    });
    assert_eq!(flip_entries, Some(2), "FlipSlot should emit 2 ElementOn entries for both children branches");
    let ghost_entries = host.tests[0].steps.iter().find_map(|s| match &s.act {
        primer_compile::Act::ExpectMissing(el) if el.id == "ghost" => Some(el.on.len()),
        _ => None,
    });
    assert_eq!(ghost_entries, Some(0), "UnusedSlot has 0 children regions so ghost has 0 mounted entries");
}

/// Stage 7b (UNIV-7604): inline `for` bodies (`for.body` lifted):
/// - single elements, multi-element fragments, `if`/`match`, nested inline `for`,
///   root `-primer-exit-animation=`, and empty `for` bodies compile cleanly to
///   command-placed synthetic row components (`{Caller}$for_N`).
/// - `MapFlow` collects exit edges from buttons inside inline `for` bodies.
/// - `button.unnamed`, `for.in_stack`, and `test.not_built` (row `id=`) remain
///   enforced cleanly inside inline `for` bodies.
#[test]
fn stage7b_inline_for_body_contracts() {
    let main_src = "\
routes nav
  home \"/\"

event client started()

shape Group
  id: string
  title: string
  items: string[]

keyframes fade_out
  0%
    opacity=1
  100%
    opacity=0

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(on_leave=leave)

component Home
  props
    on_leave: action
  state groups: Group[] = [Group(id=\"g1\", title=\"Core\", items=[\"a\", \"b\"])]
  state names: string[] = [\"Yearly\", \"Monthly\"]
  view
    column color=\"#223344\" color-scheme=\"dark\"
      for name, idx in names key=name
        row -primer-exit-animation=\"fade_out 120ms ease-out\"
          text `${idx}: ${name}`
          if idx == 0
            button id=\"row_leave\" press=on_leave
              text \"Leave\"
        box height=1 background-color=\"#cccccc\"
      for g in groups key=g.id
        column
          text g.title
          for item in g.items key=item
            text `${g.title}/${item}`
      for empty_name in names key=empty_name
";
    let files = [("main.pr", main_src)];
    let checked = primer_compile::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {}", e.text(&files)));
    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|e| panic!("emit_for_host failed: {}", e.text(&files)));
    let t = host.plan.tables();
    assert!(
        t.components.iter().any(|c| t.string(c.name).is_some_and(|n| n.starts_with("Home$for_"))),
        "expected synthetic Home$for_* row component"
    );
    assert!(
        !host.map.flow.ends.is_empty(),
        "expected MapFlow exit edge from button inside inline `for` body: {:?}",
        host.map.flow
    );

    // Test targeting an `id=` inside an inline `for` body refuses with `test.not_built`.
    let bad_test = "\
test \"row id\"
  event started
  tap \"row_leave\"
";
    let err = primer_compile::check(&[("main.pr", main_src), ("main.test.pr", bad_test)], "main")
        .expect_err("test naming id inside inline for must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "test.not_built"), "{err:#?}");

    // Unnamed button inside inline `for` body refuses with `button.unnamed`.
    let unnamed_btn = "\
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
  state picked = \"\"
  action pick(id: string)
    picked = id
  view
    column
      for item in [\"a\"] key=item
        button press=pick(item)
          box
";
    let err = compile(&[("main.pr", unnamed_btn)], "main", &HEADER).expect_err("unnamed button in inline for must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "button.unnamed"), "{err:#?}");

    // Inline `for` inside a `stack` refuses with `for.in_stack`.
    let in_stack = "\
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
  view
    stack
      for item in [\"a\"] key=item
        text item
";
    let err = compile(&[("main.pr", in_stack)], "main", &HEADER).expect_err("inline for in stack must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "for.in_stack"), "{err:#?}");
}

#[test]
fn slot_children_codex_r3_contracts() {
    use primer_compile::compile_with_scene_in;

    // 1. Forwarding fill (`Outer` -> `Inner(tint="#ff0000") { text "Always red"; children }`)
    //    instantiated BOTH with no passed children AND with passed children:
    //    - `Inner` specializes for `Outer` so `"Always red"` inherits `#ff0000`
    //      even when `Outer` has no children from `Page`.
    //    - `test` targeting `id="always_red"` inside `Outer` compiles cleanly.
    let fwd_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Inner
  slot
  props
    tint: string
  view
    column color=tint
      children

component Outer
  slot
  view
    Inner(tint="#ff0000")
      text "Always red"
      children

component Page
  view
    column
      Outer
      Outer
        text "Extra" id="extra_id"
"##;
    let fwd_test = r##"test "forwarding outer sees extra_id"
  event started
  expect has "extra_id"
"##;
    let fwd_files = [("main.pr", fwd_src), ("main.test.pr", fwd_test)];
    let (plan, _, _) = compile_with_scene_in(&fwd_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("forwarding slot compile failed: {}", e.text(&fwd_files)));
    let t = plan.tables();
    assert!(
        t.components.iter().any(|c| t.string(c.name).is_some_and(|n| n.starts_with("Inner$spec_"))),
        "forwarding fill into dynamically colored Inner must specialize Inner"
    );
    let outer_slot = t
        .components
        .iter()
        .find(|c| t.string(c.name).is_some_and(|n| n == "Outer$slot_0"))
        .expect("expected Outer$slot_0 component");
    assert!(
        outer_slot.props.len >= 1,
        "Outer$slot_0 must receive synthetic $inherited_color prop from specialized Inner"
    );

    // 2. Nested slot fills inside unlabeled buttons (`ActionButton { column { Card { children } } }`):
    //    - passes when caller supplies text through `Outer` or directly through `Card`.
    //    - refuses `button.unnamed` when caller passes unlabeled `box` or passes text into `UnusedSlot`.
    let nested_btn_base = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Card
  slot
  view
    column
      children

component UnusedSlot
  slot
  view
    column
      text "Ignored"

component ActionButton
  slot
  action act
  view
    button press=act
      children

component Outer
  slot
  view
    ActionButton
      column
        Card
          children
"##;
    let nested_ok = format!(
        "{nested_btn_base}\ncomponent Page\n  view\n    column\n      Outer\n        text \"Continue\"\n      ActionButton\n        Card\n          text \"Direct\"\n"
    );
    let ok_files = [("main.pr", nested_ok.as_str())];
    compile(&ok_files, "main", &HEADER).unwrap_or_else(|e| panic!("nested slotted button name must pass: {}", e.text(&ok_files)));

    let nested_unlabeled = format!(
        "{nested_btn_base}\ncomponent Page\n  view\n    Outer\n      box\n"
    );
    let err = compile(&[("main.pr", nested_unlabeled.as_str())], "main", &HEADER)
        .expect_err("unlabeled box passed into Outer->ActionButton->Card must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "button.unnamed"), "{err:#?}");

    let unused_slot_fill = format!(
        "{nested_btn_base}\ncomponent Page\n  view\n    ActionButton\n      UnusedSlot\n        text \"Not rendered\"\n"
    );
    let err = compile(&[("main.pr", unused_slot_fill.as_str())], "main", &HEADER)
        .expect_err("text passed into UnusedSlot inside ActionButton must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "button.unnamed"), "{err:#?}");

    // 3. `transferable` dynamically colored slotted component keeps one shared
    //    `ComponentId` across both ends of a `move` so `moves::carry` preserves state!
    let xfer_src = r##"routes nav
  first "/"
  second "/second"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("first"))
  action next
    nav = push(nav, path("second"))
  view
    for e in stack(nav) key=e.id
      if e.name == "first"
        First(on_next=next)
      if e.name == "second"
        Second presentation="custom"

component SharedCard transferable
  slot
  props
    tint: string
  state count = 0
  action bump
    count = count + 1
  view
    column color=tint
      button press=bump
        text `Count:${count}`
      children

component First
  props
    on_next: action
  view
    column
      SharedCard(tint="#ff0000") id="shared" shared-element="shared"
        text "First body"
      button press=on_next
        text "Next"

component Second
  view
    column
      SharedCard(tint="#00aa22") id="shared" shared-element="shared"
        text "Second body"
"##;
    let xfer_files = [("main.pr", xfer_src)];
    let (xfer_plan, _, xfer_scene) = compile_with_scene_in(&xfer_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("transferable slotted compile failed: {}", e.text(&xfer_files)));
    let xt = xfer_plan.tables();
    let find_xt = |name: &str| {
        (0..xt.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| xt.string(xt.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    assert!(
        !xt.components.iter().any(|c| xt.string(c.name).is_some_and(|n| n.starts_with("SharedCard$spec_"))),
        "transferable SharedCard must NOT be split into per-use specializations"
    );
    let shared_ids: Vec<ComponentId> = (0..xt.components.len())
        .map(|i| ComponentId(u32::try_from(i).unwrap()))
        .filter(|c| xt.string(xt.components[c.index()].name) == Some("SharedCard"))
        .collect();
    assert_eq!(shared_ids.len(), 1, "exactly one SharedCard ComponentId for move carry identity");
    assert!(
        xfer_scene.addresses.component(find_xt("Second")).expect("Second addr").timing().is_some(),
        "Second keeps presentation timing"
    );
    assert!(
        xt.shared_elements_of(find_xt("First")).iter().any(|r| r.transferable == Some(shared_ids[0]))
            && xt.shared_elements_of(find_xt("Second")).iter().any(|r| r.transferable == Some(shared_ids[0])),
        "transferable slotted SharedCard must be recorded in shared_elements"
    );
    let first_slot = xt
        .components
        .iter()
        .find(|c| xt.string(c.name).is_some_and(|n| n.starts_with("First$slot_")))
        .expect("First$slot_* fill component");
    assert!(
        first_slot.props.len >= 1,
        "First$slot_0 must still receive SharedCard's prop tint via $inherited_color"
    );
}

/// UNIV-8310: single-use wrapper components (`Wrapper -> Leaf` and chained
/// `Outer -> Inner -> Leaf`) forward static/dynamic placement (`USE_PLACEMENT`),
/// `id=` (including `ComponentBase::namePropertyKey`, `expect has`, and `move`
/// route `flightKey` with suppression when embedded), `transition=`, `stack`
/// pins, and `for` row placements cleanly on the command route with zero
/// `HostAddress`, zero `NestedArtboardLayoutBase`, and full `primer-views`
/// round-trip.
#[test]
fn univ_8310_single_use_wrapper_forwards_placement_id_transition_and_move_flight_keys() {
    let main_src = r##"routes nav
  home "/"
  detail "/detail"
  embedded "/embedded"

event client started()

shape Row
  id: string
  wide: boolean

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home
      if e.name == "detail"
        Detail presentation="custom"
      if e.name == "embedded"
        Embedded

component Leaf
  view
    box width=80 height=30 background-color="#3b82f6"
      text "Leaf" font-size=12

component Inner
  view
    Leaf height=40 margin=8

component Outer
  view
    Inner

component TransferWrap transferable
  state count = 0
  view
    Leaf

component Home
  state wide = false
  state rows: Row[] = [Row(id="a", wide=false), Row(id="b", wide=true)]

  action flip
    wide = not wide

  view
    column gap=8 padding=8
      Outer width=120 margin-top=16 id="hero" shared-element="hero"
      Outer width=(wide ? 200 : 120) transition="width 200ms linear" id="eased"
      TransferWrap id="carry_hero" shared-element="carry_hero" width=120
      stack
        Outer top=10 left=20 width=40 height=20
        box width=100 height=50
      for r in rows key=r.id
        Outer width=(wide ? 200 : 120)

component Detail
  view
    column
      Outer id="hero" shared-element="hero" width=240
      TransferWrap id="carry_hero" shared-element="carry_hero" width=240

component Embedded
  view
    column
      Home
"##;
    let test_src = r##"test "wrapper ids resolve"
  event started
  expect has "hero"
  expect has "eased"
"##;
    let files = [("main.pr", main_src), ("main.test.pr", test_src)];
    let (plan, _, scene) = primer_compile::compile_with_scene(&files, "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile_with_scene failed:\n{}", r.text(&files)));

    // Zero hosts across every component and zero `NestedArtboardLayoutBase` in scene file.
    let t = plan.tables();
    for idx in 0..t.components.len() {
        let cid = ComponentId(u32::try_from(idx).unwrap());
        if let Some(addr) = scene.addresses.component(cid) {
            assert!(
                addr.hosts().is_empty(),
                "component {:?} should have zero hosts, found {:?}",
                t.string(t.components[idx].name),
                addr.hosts()
            );
        }
    }
    assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for single-use wrapper move screen");
    assert!(scene.addresses.page().is_none());

    // `primer-views` encode/open round-trip succeeds.
    let encoded = primer_plan::encode_plan(plan.tables()).expect("plan encodes");
    let decoded = primer_plan::decode_plan(&encoded).expect("plan decodes");
    assert_eq!(decoded.assets, plan.assets(), "plan assets round-trip");
    assert_eq!(decoded.transitions, plan.transitions(), "plan transitions round-trip");

    // `ComponentBase::namePropertyKey = "hero"` and `PropertyTransitionBase::propertyKeyPropertyKey`
    // are emitted in `site_constants`, and `flightKey` is emitted for the `move` pair.
    let is_prop = |key: u16, sym: &str| primer_compile::engine_keys::property_symbol_for_key(key) == Some(sym);
    assert!(
        t.site_constants.iter().any(|sc| {
            is_prop(sc.property, "ComponentBase::namePropertyKey")
                && matches!(sc.value, primer_plan::EngineValue::Text(s) if t.string(s) == Some("hero"))
        }),
        "forwarded id=\"hero\" writes ComponentBase::namePropertyKey on Leaf"
    );
    assert!(
        t.site_constants.iter().any(|sc| {
            is_prop(sc.property, "PropertyTransitionBase::propertyKeyPropertyKey")
                && matches!(sc.value, primer_plan::EngineValue::Unsigned(v) if v != 0)
        }),
        "forwarded transition= activates PropertyTransitionBase on Leaf"
    );
    let has_static_flight = t.site_constants.iter().any(|sc| {
        is_prop(sc.property, "LayoutCssStyleBase::flightKeyPropertyKey")
            && matches!(sc.value, primer_plan::EngineValue::Unsigned(v) if v != 0)
    });
    let has_dynamic_flight = t
        .site_targets
        .iter()
        .any(|st| is_prop(st.property, "LayoutCssStyleBase::flightKeyPropertyKey"));
    assert!(has_static_flight, "Detail route root sets static flightKey for forwarded id=\"hero\"");
    assert!(has_dynamic_flight, "Home (also embedded in Embedded) uses dynamic suppressed flightKey for forwarded id=\"hero\"");

    // Test compilation (`emit_for_host`) resolves `expect has "hero"` and `expect has "eased"`,
    // preserves `TransferWrap`'s `MoveStep::carried` pair with zero `$wrap_` clone, and preserves
    // authored `MapUse.looks` without leaking synthetic `$v` arguments.
    let checked = primer_compile::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {e:#?}"));
    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|e| panic!("emit_for_host failed: {e:#?}"));
    assert_eq!(host.tests.len(), 1);
    for id in ["hero", "eased"] {
        let count = host.tests[0].steps.iter().find_map(|s| match &s.act {
            primer_compile::Act::ExpectHas(el) if el.id == id => Some(el.on.len()),
            _ => None,
        });
        assert!(count.is_some_and(|n| n >= 1), "expect has \"{id}\" resolved in host test");
    }
    assert!(
        !(0..t.components.len()).any(|idx| t.string(t.components[idx].name).is_some_and(|n| n.contains("$wrap_"))),
        "single-use wrappers keep their authored ComponentId with zero $wrap_* clones"
    );
    let detail_cid = (0..t.components.len())
        .map(|i| ComponentId(u32::try_from(i).unwrap()))
        .find(|&c| t.string(t.components[c.index()].name) == Some("Detail"))
        .expect("Detail component");
    let detail_addr = scene.addresses.component(detail_cid).expect("Detail addr");
    assert!(detail_addr.timing().is_some(), "Detail preserves presentation timing");
    assert!(
        t.shared_elements_of(detail_cid).iter().any(|r| r.transferable.is_some()),
        "TransferWrap preserves transferable shared_element on Detail"
    );

    let home_map = host.map.components.iter().find(|c| c.name == "Home").expect("Home in editor map");
    let hero_use = home_map.uses.iter().find(|u| u.id.as_deref() == Some("hero")).expect("hero MapUse");
    assert!(hero_use.looks.iter().any(|l| l.property == "width"), "hero MapUse retains authored width look: {:?}", hero_use.looks);
    assert!(hero_use.looks.iter().any(|l| l.property == "margin-top"), "hero MapUse retains authored margin-top look: {:?}", hero_use.looks);
    let eased_use = home_map.uses.iter().find(|u| u.id.as_deref() == Some("eased")).expect("eased MapUse");
    assert!(eased_use.looks.iter().any(|l| l.property == "width"), "eased MapUse retains authored dynamic width look: {:?}", eased_use.looks);
    assert!(
        home_map.uses.iter().all(|u| u.arguments.iter().all(|a| !a.name.starts_with('$'))),
        "editor map MapUse.arguments must not leak synthetic $v args: {:?}",
        home_map.uses
    );
}

#[test]
fn stage7b_inline_for_codex_r1_contracts() {
    use primer_compile::compile_with_scene_in;

    // 1. Combined positive test covering:
    //    - Finding #2: outer single-use `for` -> slotted `Card` -> nested inline `for` reading BOTH outer & inner parameters.
    //    - Finding #3: dynamic `font-style` (`FaceDecl::Running.slant`) capturing outer state inside inline `for`.
    //    - Finding #4b: `scroll-timeline` declared INSIDE an inline `for` followed by a child inside the same `for`.
    //    - Finding #5: nested SVG group (`svg` -> `g` -> `rect` with `animationend=pick(item)`) inside inline `for`.
    //    - Finding #6a: headed `keyframes` animation played inside an inline `for` populates child heading `joins`.
    let positive_src = r##"routes nav
  home "/"

event client started()

shape Group
  id: string
  title: string
  labels: string[]

keyframes fade
  0% opacity=1
  100% opacity=0.2

keyframes pop
  0ms
    opacity=0
  200ms
    opacity=1

keyframes reveal
  "row_label"
    0ms
      opacity=0
    200ms
      opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  slot
  view
    column
      children

component Home
  state slanted = true
  state picked = ""
  state groups: Group[] = [Group(id="g1", title="Core", labels=["a", "b"])]
  action pick(val: string)
    picked = val
  view
    column
      for g in groups key=g.id
        Card
          for label in g.labels key=label
            column animation="reveal 200ms"
              text `${g.title}:${label}` id="row_label" font-style=(slanted ? "italic" : "normal")
              svg viewBox="0 0 24 24" width=24
                g
                  rect x=0 y=0 width=10 height=10 fill=#ff0000 animation="pop 200ms" animationend=pick(label)
              box height=20 animation="fade linear" animation-timeline="--row" animation-range="0 100"
              scroll scroll-timeline="--row y" height=60
                box height=200
"##;
    let pos_files = [("main.pr", positive_src)];
    let checked = primer_compile::check(&pos_files, "main")
        .unwrap_or_else(|e| panic!("positive check failed: {}", e.text(&pos_files)));
    // Verify Finding #6a: `row_label` inside the inline `for` body actually received a heading join!
    fn has_joins(nodes: &[primer_compile::checked::ViewNode]) -> bool {
        nodes.iter().any(|node| match node {
            primer_compile::checked::ViewNode::Element(el) => !el.joins.is_empty() || has_joins(&el.children),
            primer_compile::checked::ViewNode::Use(u) => has_joins(&u.children),
            primer_compile::checked::ViewNode::For(r) => {
                if r.inline { has_joins(&r.body) } else { has_joins(&r.row.children) }
            }
            primer_compile::checked::ViewNode::If { then, otherwise, .. } => {
                has_joins(core::slice::from_ref(then.as_ref()))
                    || otherwise.as_deref().is_some_and(|s| has_joins(core::slice::from_ref(s)))
            }
            primer_compile::checked::ViewNode::Match { cases, .. } => {
                cases.iter().any(|c| has_joins(core::slice::from_ref(&c.shows)))
            }
            primer_compile::checked::ViewNode::Children { .. } => false,
        })
    }
    let home_comp = checked
        .components
        .iter()
        .find(|c| c.name.text == "Home")
        .expect("Home component");
    assert!(
        has_joins(&home_comp.view),
        "headed animation inside inline `for` must populate `joins` on `row_label`"
    );

    // Emit full plan + scene with ZERO faults!
    let (plan, _, _) = compile_with_scene_in(&pos_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("positive emit failed: {}", e.text(&pos_files)));
    assert!(!plan.tables().components.is_empty());

    // 2. Finding #4a: `animation-timeline` inside inline `for` referencing outer `scroll-timeline`
    //    must refuse cleanly (`animation-timeline.unknown`), never fault emission.
    let cross_for_timeline = r##"routes nav
  home "/"

event client started()

keyframes fade
  0% opacity=1
  100% opacity=0.2

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state items: string[] = ["a", "b"]
  view
    scroll scroll-timeline="--feed y" height=200
      for item in items key=item
        box height=20 animation="fade linear" animation-timeline="--feed" animation-range="0 100"
          text item
"##;
    let err = compile(&[("main.pr", cross_for_timeline)], "main", &HEADER)
        .expect_err("animation-timeline crossing inline `for` boundary must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "animation-timeline.unknown"), "{err:#?}");

    // 3. Finding #4c: `animation-timeline` inside slotted `use` children referencing outer `scroll-timeline`
    //    must also refuse cleanly (`animation-timeline.unknown`), never fault emission.
    let cross_slot_timeline = r##"routes nav
  home "/"

event client started()

keyframes fade
  0% opacity=1
  100% opacity=0.2

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  slot
  view
    column
      children

component Home
  view
    scroll scroll-timeline="--feed y" height=200
      Card
        box height=20 animation="fade linear" animation-timeline="--feed" animation-range="0 100"
"##;
    let err = compile(&[("main.pr", cross_slot_timeline)], "main", &HEADER)
        .expect_err("animation-timeline crossing slotted `use` boundary must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "animation-timeline.unknown"), "{err:#?}");

    // 4. Finding #6b: outer headed animation targeting an `id=` inside an inline `for`
    //    must refuse with `keyframes.heading_use` (never join across row component boundary).
    let cross_for_heading = r##"routes nav
  home "/"

event client started()

keyframes reveal
  "row_label"
    0ms
      opacity=0
    200ms
      opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state items: string[] = ["a", "b"]
  view
    column animation="reveal 200ms"
      for item in items key=item
        text item id="row_label"
"##;
    let err = compile(&[("main.pr", cross_for_heading)], "main", &HEADER)
        .expect_err("outer headed animation targeting element inside inline `for` must refuse");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "keyframes.heading_use"), "{err:#?}");
}

#[test]
fn slot_children_codex_r4_contracts() {
    use primer_compile::compile_with_scene_in;

    // 1. Finding #5: `nodes_render_children` skips semantic-hiding elements like
    //    `role="image"`, so `ActionButton { HiddenCard { text "Continue" } }` refuses
    //    `button.unnamed` while `ActionButton { GroupCard { text "Continue" } }` passes.
    let role_base = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component HiddenCard
  slot
  view
    box role="image"
      children

component GroupCard
  slot
  view
    box role="group"
      children

component ActionButton
  slot
  action act
  view
    button press=act
      children
"##;
    let hidden_btn = format!(
        "{role_base}\ncomponent Page\n  view\n    ActionButton\n      HiddenCard\n        text \"Continue\"\n"
    );
    let err = compile(&[("main.pr", hidden_btn.as_str())], "main", &HEADER)
        .expect_err("ActionButton wrapping role=\"image\" HiddenCard must refuse button.unnamed");
    assert!(err.faults.is_empty(), "{err:#?}");
    assert!(err.refusals.iter().any(|r| r.id == "button.unnamed"), "{err:#?}");

    let group_btn = format!(
        "{role_base}\ncomponent Page\n  view\n    ActionButton\n      GroupCard\n        text \"Continue\"\n"
    );
    compile(&[("main.pr", group_btn.as_str())], "main", &HEADER)
        .unwrap_or_else(|e| panic!("ActionButton wrapping role=\"group\" GroupCard must pass: {}", e.text(&[("main.pr", group_btn.as_str())])));

    // 2. Findings #3 & #4: `transferable` slotted component with compound state-derived
    //    color AND two distinct `children` placements keeps ONE shared `ComponentId`
    //    (so `MoveStep::carried` preserves live state) while emitting per-placement
    //    `$slot_ctx_*` carriers + `$slot_fwd_*` forwarder and passing inherited color/scheme.
    let dual_xfer_src = r##"routes nav
  first "/"
  second "/second"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("first"))
  action next
    nav = push(nav, path("second"))
  view
    for e in stack(nav) key=e.id
      if e.name == "first"
        First(on_next=next)
      if e.name == "second"
        Second presentation="custom"

component DualTransfer transferable
  slot
  props
    tint: string
  state active = true
  action flip
    active = not active
  view
    column
      button press=flip
        text "Flip"
      column color=(active ? tint : "#00aa22")
        children
      column color="#0000ff" color-scheme="dark"
        children

component First
  props
    on_next: action
  view
    column
      DualTransfer(tint="#ff0000") id="hero" shared-element="hero"
        box width=40 height=20
      button press=on_next
        text "Next"

component Second
  state title = "RouteB"
  view
    column
      DualTransfer(tint="#ff0000") id="hero" shared-element="hero"
        text title id="b_title"
"##;
    let dual_test = r##"test "transferable carrier children resolve in tests"
  event started
  expect missing "b_title"
"##;
    let files = [("main.pr", dual_xfer_src), ("main.test.pr", dual_test)];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("dual transferable slotted compile failed: {}", e.text(&files)));
    let t = plan.tables();
    let find_comp = |name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing {name}"))
    };
    assert!(
        !t.components.iter().any(|c| t.string(c.name).is_some_and(|n| n.starts_with("DualTransfer$spec_"))),
        "transferable DualTransfer must NOT be split into per-use specializations"
    );
    let ctx_count = t
        .components
        .iter()
        .filter(|c| t.string(c.name).is_some_and(|n| n.starts_with("DualTransfer$slot_ctx_")))
        .count();
    assert_eq!(ctx_count, 2, "expected 2 per-placement carrier components for DualTransfer's two `children`");
    assert!(
        scene.addresses.component(find_comp("Second")).expect("Second addr").timing().is_some(),
        "Second preserves presentation timing"
    );
    assert!(
        t.shared_elements_of(find_comp("First")).iter().any(|r| r.transferable.is_some())
            && t.shared_elements_of(find_comp("Second")).iter().any(|r| r.transferable.is_some()),
        "DualTransfer must remain transferable in shared_elements"
    );
}

/// UNIV-8310 (Codex R3 P2 #6): `map.rs::Maker::fills` descends into passed
/// `used.children` (slot fills) and inline `for` `rows.body` on the unlowered
/// tree so prop fills inside slots and inline loops are recorded in `MapProp.fills`.
#[test]
fn univ_8310_map_fills_descends_into_slot_children_and_inline_for_bodies() {
    let src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  slot
  view
    column
      children

component Badge
  props
    label: string
  view
    box padding=4
      text label font-size=14

component Home
  state items: string[] = ["one", "two"]
  view
    column
      Card
        Badge(label="InSlot")
      for item in items key=item
        box padding=2
          Badge(label=item)
"##;
    let files = [("main.pr", src)];
    let checked = primer_compile::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {}", e.text(&files)));
    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|e| panic!("emit_for_host failed: {}", e.text(&files)));
    let badge_map = host
        .map
        .components
        .iter()
        .find(|c| c.name == "Badge")
        .expect("Badge in editor map");
    let label_prop = badge_map
        .props
        .iter()
        .find(|p| p.name == "label")
        .expect("Badge.label prop");
    assert_eq!(
        label_prop.fills.len(),
        2,
        "Badge.label must record both the slot-child fill and the inline-for fill: {:?}",
        label_prop.fills
    );
    assert!(
        label_prop.fills.iter().any(|f| !f.row),
        "slot-child Badge(label=\"InSlot\") fill must be recorded with row=false: {:?}",
        label_prop.fills
    );
    assert!(
        label_prop.fills.iter().any(|f| f.row),
        "inline-for Badge(label=item) fill must be recorded with row=true: {:?}",
        label_prop.fills
    );
}

#[test]
fn named_slots_fallbacks_and_forwarding_contracts() {
    // 1. Named slots (`slot leading`, `slot badge`), default slot, children
    //    fallbacks (including control-flow & multi-node fallbacks under runtime
    //    `if`), multi-level forwarding, and packed `$fb_K` inside a named slot fill.
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component PlanRow
  props
    title: string
    show: boolean = true
    active: boolean = true
    items: string[]
  slot
  slot leading
  slot badge
  slot trailing
  view
    column
      row
        children leading
          text "DefaultLead" id="lead_fb"
        text title id="row_title"
        children
      if show
        children badge
          if active
            text "ActiveFB" id="active_fb"
      if show
        children trailing
          text "TrailA" id="trail_a"
          text "TrailB" id="trail_b"
      if show
        children
          for item in items key=item
            text item

component InnerBox
  slot leading
  view
    row
      children leading
        text "InnerFB" id="inner_fb"

component WrapForward
  slot a
  slot b
  view
    InnerBox
      slot leading
        children a
        children b

component FillWithPackedFb
  props
    show: boolean = true
  slot badge
  view
    InnerBox
      slot leading
        if show
          children badge
            text "FillFbA" id="fill_fb_a"
            text "FillFbB" id="fill_fb_b"

component Home
  state clicks = 0
  state list: string[] = ["one"]
  action bump
    clicks = clicks + 1
  view
    column
      PlanRow(title="Annual", items=list) id="filled"
        slot leading
          text "CustomLead" id="custom_lead"
        slot badge
          button id="badge_btn" press=bump
            text "Save"
        text "DefaultBody" id="default_body"
      PlanRow(title="Basic", items=list) id="fallback_only"
      WrapForward id="wf_empty"
      WrapForward id="wf_filled"
        slot a
          text "FromA" id="from_a"
      FillWithPackedFb id="fp_empty"
"##;
    let test_src = r##"test "named slots and fallbacks"
  event started
  expect has "custom_lead" in "filled"
  expect missing "lead_fb" in "filled"
  expect has "badge_btn" in "filled"
  tap "badge_btn" in "filled"
  expect has "default_body" in "filled"
  expect has "lead_fb" in "fallback_only"
  expect has "active_fb" in "fallback_only"
  expect has "trail_a" in "fallback_only"
  expect text "trail_a" in "fallback_only" == "TrailA"
  expect has "inner_fb" in "wf_empty"
  expect has "from_a" in "wf_filled"
  expect missing "inner_fb" in "wf_filled"
  expect has "fill_fb_a" in "fp_empty"
  expect text "fill_fb_a" in "fp_empty" == "FillFbA"
"##;
    let files = [("main.pr", main_src), ("main.test.pr", test_src)];
    let checked = primer_compile::check(&files, "main")
        .unwrap_or_else(|e| panic!("named slots check failed:\n{}", e.text(&files)));
    let plan_row = checked.components.iter().find(|c| c.name.text == "PlanRow").expect("PlanRow");
    assert_eq!(plan_row.slots.len(), 4);
    assert!(plan_row.slots.iter().any(|s| s.name.as_deref() == Some("leading") && s.has_fallback));
    assert!(plan_row.slots.iter().any(|s| s.name.as_deref() == Some("badge") && s.has_fallback));

    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|e| panic!("named slots emit_for_host failed:\n{}", e.text(&files)));
    assert_eq!(host.tests.len(), 1);
    let has_count = |id: &str| {
        host.tests[0]
            .steps
            .iter()
            .find_map(|s| match &s.act {
                primer_compile::Act::ExpectHas(el) if el.id == id => Some(el.on.len()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing ExpectHas for {id}"))
    };
    let missing_count = |id: &str| {
        host.tests[0]
            .steps
            .iter()
            .find_map(|s| match &s.act {
                primer_compile::Act::ExpectMissing(el) if el.id == id => Some(el.on.len()),
                _ => None,
            })
            .unwrap_or_else(|| panic!("missing ExpectMissing for {id}"))
    };
    assert_eq!(has_count("custom_lead"), 1);
    assert_eq!(missing_count("lead_fb"), 0);
    assert_eq!(has_count("active_fb"), 1);
    assert_eq!(has_count("trail_a"), 1);
    assert_eq!(has_count("inner_fb"), 1);
    assert_eq!(has_count("from_a"), 1);
    assert_eq!(missing_count("inner_fb"), 0);
    assert_eq!(has_count("fill_fb_a"), 1);

    // 2. Bare-slot `transferable` component (including self-nesting & using a
    //    named-slot child) keeps single shared ComponentId & carry identity.
    let xfer_src = r##"routes nav
  first "/"
  second "/second"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("first"))
  action go_second
    nav = push(nav, path("second"))
  view
    for e in stack(nav) key=e.id
      if e.name == "first"
        First(on_next=go_second)
      if e.name == "second"
        Second presentation="custom"

component Pill
  slot badge
  view
    row
      children badge
        text "None"

component TransferCard transferable
  slot
  state clicks = 0
  action bump
    clicks = clicks + 1
  view
    column
      button press=bump
        text "Bump"
      Pill
        slot badge
          text "InTransfer"
      children

component NestCard
  slot badge
  view
    column
      children badge
        text "Leaf" id="nest_leaf"

component First
  props
    on_next: action
  view
    column
      TransferCard id="hero" shared-element="hero"
        TransferCard
          text "NestedInTransfer"
      NestCard
        slot badge
          NestCard
      button press=on_next
        text "Next"

component Second
  state title = "RouteB"
  view
    column
      TransferCard id="hero" shared-element="hero"
        text title id="b_title"
"##;
    let xfer_files = [("main.pr", xfer_src)];
    let (plan, _, _) = primer_compile::compile_with_scene_in(&xfer_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("transferable bare slot compile failed:\n{}", e.text(&xfer_files)));
    let t = plan.tables();
    let find_comp = |name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(u32::try_from(i).unwrap()))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    assert!(!t.components.iter().any(|c| t.string(c.name).is_some_and(|n| n.starts_with("TransferCard$spec_"))));
    let first_xfer = t.shared_elements_of(find_comp("First")).iter().find_map(|r| r.transferable);
    let second_xfer = t.shared_elements_of(find_comp("Second")).iter().find_map(|r| r.transferable);
    assert!(first_xfer.is_some() && first_xfer == second_xfer);

    // 3. Semantic diff: tracks actions in named slots & fallbacks, and reports
    //    fallback button removal when overridden (including via multi-placeholder forwarding).
    let diff_base = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Card
  props
    on_fb: action
  slot leading
  slot badge
  view
    column
      children leading
        button id="fb_btn" press=on_fb
          text "FallbackTap"
      children badge

component Wrap
  props
    on_fb: action
  slot a
  slot b
  view
    Card(on_fb=on_fb)
      slot leading
        children a
        children b

component Home
  state x = 0
  action inc
    x = x + 1
  view
    Wrap(on_fb=inc)
"##;
    let diff_overridden = diff_base.replace(
        "    Wrap(on_fb=inc)\n",
        "    Wrap(on_fb=inc)\n      slot a\n        text \"FilledA\"\n",
    );
    let c_base = primer_compile::check(&[("main.pr", diff_base)], "main").expect("diff_base");
    let c_over = primer_compile::check(&[("main.pr", &diff_overridden)], "main").expect("diff_overridden");
    let sem_diff = primer_compile::diff::diff_programs(&c_base, &c_over);
    let diff_text = sem_diff.text();
    assert!(
        !sem_diff.is_empty() && diff_text.contains("fb_btn"),
        "overriding forwarded empty placeholders must report removal of `fb_btn`:\n{diff_text}"
    );

    // 4. Codex R1 regressions:
    //    (a) `expect missing` on overridden fallback inside a forwarded named fill AND inside an inline `for`;
    //    (b) flipped `if` (`else` promoted to arm 0) inside a forwarded named fill emits arm 0;
    //    (c) reachability index finds components used exclusively inside named fills and fallbacks;
    //    (d) shared `id` between fallback and active replacement disambiguates without `test.ambiguous_id`;
    //    (e) container `expect text` reads surviving fallback text.
    let r1_main = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Badge
  view
    text "FromBadge" id="badge_label"

component FallbackBadge
  view
    text "FromFbBadge" id="fb_badge_label"

component InnerSlot
  slot body
  view
    column
      children body

component WrapForwarded
  props
    show: boolean = false
  slot badge
  slot empty_slot
  view
    InnerSlot
      slot body
        column
          children badge
            text "FwdOverriddenFb" id="fwd_fb"
          if show
            children empty_slot
          else
            text "PromotedElse" id="promoted_else"

component WrapForFb
  props
    items: string[] = ["k1"]
  slot badge
  view
    column
      for item in items key=item
        column
          children badge
            text "ForOverriddenFb" id="for_fb"

component CardWithSharedId
  slot
  slot badge
  slot caption
  view
    column
      children badge
        text "FallbackShared" id="shared_lbl"
      column id="title_box"
        children caption
          text "FallbackTitle"
      children
        FallbackBadge

component Home
  view
    column
      WrapForwarded id="wf"
        slot badge
          text "RealBadge" id="real_badge"
      WrapForFb id="wfor"
        slot badge
          text "RealForBadge" id="real_for_badge"
      CardWithSharedId id="card_over"
        slot badge
          text "CustomShared" id="shared_lbl"
      CardWithSharedId id="card_badge_comp"
        slot badge
          Badge
"##;
    let r1_test = r##"test "codex r1 named slots regressions"
  event started
  expect missing "fwd_fb" in "wf"
  expect missing "for_fb" in "wfor" key="k1"
  expect has "promoted_else" in "wf"
  expect text "promoted_else" in "wf" == "PromotedElse"
  expect has "badge_label" in "card_badge_comp"
  expect has "fb_badge_label" in "card_over"
  expect text "shared_lbl" in "card_over" == "CustomShared"
  expect text "title_box" in "card_over" == "FallbackTitle"
"##;
    let r1_files = [("main.pr", r1_main), ("main.test.pr", r1_test)];
    let r1_checked = primer_compile::check(&r1_files, "main")
        .unwrap_or_else(|e| panic!("codex r1 check failed:\n{}", e.text(&r1_files)));
    let r1_host = primer_compile::emit_for_host(&r1_checked, &r1_files, &HEADER)
        .unwrap_or_else(|e| panic!("codex r1 emit_for_host failed:\n{}", e.text(&r1_files)));
    assert_eq!(r1_host.tests.len(), 1);
    let promoted = r1_host.tests[0]
        .steps
        .iter()
        .find_map(|s| match &s.act {
            primer_compile::Act::ExpectHas(el) if el.id == "promoted_else" => Some(el),
            _ => None,
        })
        .expect("ExpectHas promoted_else");
    assert_eq!(promoted.on.len(), 1);
    assert!(
        promoted.on[0].nested_under.iter().all(|(_, side)| side.arm == 0)
            && promoted.on[0].under.iter().all(|side| side.arm == 0),
        "promoted else inside forwarded fill must use arm 0: {:?}",
        promoted.on[0]
    );

    // 5. Codex R2 regressions:
    //    (a) Dynamic container text inside packed `$fb_*` fallback retains both `Words::Read`
    //        (with `within` + `view = Some(fb)`) and literal lines;
    //    (b) Root-use chain `Wrapper id="wrap_box"` -> `Card { slot lead { ... } }` excludes
    //        overridden fallback text;
    //    (c) Keyed fallback `id="row_lbl"` overridden by standalone `id="row_lbl"` resolves
    //        both `expect text` and `expect missing ... key="one"`.
    let r2_main = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component PackedDynBox
  props
    flag: boolean = true
    title: string = "Hello"
  slot lead
  view
    column id="dyn_box"
      if flag
        children lead
          text title
          text "end"

component RootCard
  slot lead
  view
    column
      text "Static"
      children lead
        text "CardFallback"

component RootWrap
  view
    RootCard
      slot lead
        text "OverriddenLead"

component KeyedFbCard
  props
    items: string[] = ["one"]
  slot body
  view
    column
      children body
        for item in items key=item
          text item id="row_lbl"

component Home
  view
    column
      PackedDynBox id="pdb"
      RootWrap id="wrap_box"
      KeyedFbCard id="kfc"
        slot body
          text "Standalone" id="row_lbl"
"##;
    let r2_test = r##"test "codex r2 named slots regressions"
  event started
  expect text "dyn_box" in "pdb" == "Hello end"
  expect text "wrap_box" == "Static"
  expect text "row_lbl" in "kfc" == "Standalone"
  expect missing "row_lbl" in "kfc" key="one"
"##;
    let r2_files = [("main.pr", r2_main), ("main.test.pr", r2_test)];
    let r2_checked = primer_compile::check(&r2_files, "main")
        .unwrap_or_else(|e| panic!("codex r2 check failed:\n{}", e.text(&r2_files)));
    let r2_host = primer_compile::emit_for_host(&r2_checked, &r2_files, &HEADER)
        .unwrap_or_else(|e| panic!("codex r2 emit_for_host failed:\n{}", e.text(&r2_files)));
    assert_eq!(r2_host.tests.len(), 1);
    let dyn_step = r2_host.tests[0]
        .steps
        .iter()
        .find_map(|s| match &s.act {
            primer_compile::Act::ExpectText { element, .. } if element.id == "dyn_box" => Some(element),
            _ => None,
        })
        .expect("ExpectText dyn_box");
    assert_eq!(dyn_step.on.len(), 1);
    assert_eq!(dyn_step.on[0].lines.len(), 2, "expected both dynamic and static lines: {:?}", dyn_step.on[0].lines);
    assert!(
        matches!(dyn_step.on[0].lines[0].words, primer_compile::Words::Read { .. })
            && !dyn_step.on[0].lines[0].within.is_empty()
            && dyn_step.on[0].lines[0].view.is_some(),
        "dynamic fallback line must target packed $fb_* component: {:?}",
        dyn_step.on[0].lines[0]
    );
    let wrap_step = r2_host.tests[0]
        .steps
        .iter()
        .find_map(|s| match &s.act {
            primer_compile::Act::ExpectText { element, .. } if element.id == "wrap_box" => Some(element),
            _ => None,
        })
        .expect("ExpectText wrap_box");
    assert_eq!(wrap_step.on[0].lines.len(), 1, "overridden CardFallback must be excluded: {:?}", wrap_step.on[0].lines);
}

#[test]
fn has_slot_folding_emit_forwarding_matched_and_tests() {
    // 1. `has_slot()` & `has_slot(name)` across `if`, `else if`, `not`, `and`, `or`,
    //    `state`, `derive`, `action`, dynamic `text`, `Shown::Chosen` style,
    //    view `match` (`case some(v)`) across sibling specializations,
    //    forwarded slots, unplaced artboard component, and `.test.pr` assertions.
    let main_src = r##"routes nav
  home "/"

event client started()
send track(tag: string)  needs client

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action log_tag(tag: string)
    track(tag)
  view
    for e in stack(nav) key=e.id
      Home(on_tag=log_tag)

component Card
  props
    on_tag: action(string)
    note: option<string> = none
  slot
  slot badge
  slot footer
  derive has_any = has_slot() or has_slot(badge)
  state initially_badged = has_slot(badge)
  action fire_tag
    if has_slot(badge) and not has_slot(footer)
      on_tag("badge-only")
    else
      on_tag("other")
  view
    column background-color=(has_slot(badge) ? "#111111" : "#ffffff")
      if has_slot(badge)
        box id="badge-wrap"
          children badge
      else if has_slot(footer)
        box id="footer-only-wrap"
          children footer
      else
        box id="bare-wrap"
          text "Bare"
      match has_slot(badge) ? note : none
        case some(v)
          text v id="note-text"
        case none
          text "NoNote" id="no-note"
      button id="status-btn" press=fire_tag
        text (has_slot(badge) ? "WithBadge" : "NoBadge")
      if has_slot()
        children

component Forwarder
  props
    on_tag: action(string)
  slot a
  view
    column
      Card(on_tag=on_tag)
        slot badge
          children a

component UnusedArtboard
  slot badge
  view
    column
      if has_slot(badge)
        children badge
      else
        text "ArtboardDefault"

component Home
  props
    on_tag: action(string)
  view
    column
      Card(on_tag=on_tag, note="HelloNote") id="c1"
        slot badge
          text "Pro"
        text "Body"
      Card(on_tag=on_tag, note="HiddenNote") id="c2"
        slot footer
          text "Foot"
      Card(on_tag=on_tag) id="c3"
      Forwarder(on_tag=on_tag) id="f_empty"
      Forwarder(on_tag=on_tag) id="f_filled"
        slot a
          text "FwdBadge"
"##;
    let test_src = r##"test "has_slot folds views, text, and forwarded slots"
  event started
  expect has "badge-wrap" in "c1"
  expect missing "bare-wrap" in "c1"
  expect text "status-btn" in "c1" == "WithBadge"
  expect has "note-text" in "c1"
  expect has "footer-only-wrap" in "c2"
  expect missing "badge-wrap" in "c2"
  expect text "status-btn" in "c2" == "NoBadge"
  expect has "no-note" in "c2"
  expect has "bare-wrap" in "c3"
  expect text "status-btn" in "c3" == "NoBadge"
  expect missing "badge-wrap" in "f_empty"
  expect has "badge-wrap" in "f_filled"
"##;
    let files = [("main.pr", main_src), ("main.test.pr", test_src)];
    let checked = primer_compile::check(&files, "main").unwrap_or_else(|e| panic!("check failed: {}", e.text(&files)));
    let for_host = primer_compile::emit_for_host(&checked, &files, &Header { app: "app", experience: "exp", version: 1 })
        .unwrap_or_else(|e| panic!("emit_for_host failed: {}", e.text(&files)));

    // Every `ExpectText` on `status-btn` should resolve its folded static text (`Words::Written`),
    // NOT fail with a missing dynamic object.
    let mut written_texts = Vec::new();
    for step in &for_host.tests[0].steps {
        if let primer_compile::Act::ExpectText { element, words } = &step.act {
            assert_eq!(element.on.len(), 1, "expected 1 resolved element for {words}: {:?}", element.on);
            assert_eq!(element.on[0].lines.len(), 1, "expected 1 folded text line for {words}: {:?}", element.on[0].lines);
            match &element.on[0].lines[0].words {
                primer_compile::Words::Written(w) => {
                    assert_eq!(w, words);
                    written_texts.push(w.clone());
                }
                other => panic!("expected Words::Written({words:?}), got {other:?}"),
            }
        }
    }
    assert_eq!(written_texts, vec!["WithBadge", "NoBadge", "NoBadge"]);

    // 2. Codex R1 regressions: mixed `if has_slot(badge) ... else if n == 0 ...` chain
    //    prunes the dead `has_slot(badge)` arm on the unbadged Card so unscoped `expect has "mixed-badge"`
    //    resolves unambiguously to the badged Card without `test.ambiguous_id`.
    let mixed_main = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component MixedCard
  slot badge
  state n = 0
  view
    column
      if has_slot(badge)
        box id="mixed-badge"
          children badge
      else if n == 0
        box id="mixed-zero"
          text "Zero"
      else
        box id="mixed-other"
          text "Other"

component Home
  view
    column
      MixedCard
        slot badge
          text "Live"
      MixedCard
"##;
    let mixed_test = r##"test "mixed has_slot and runtime else-if chain avoids ambiguous_id"
  event started
  expect has "mixed-badge"
  expect has "mixed-zero"
"##;
    let mixed_files = [("main.pr", mixed_main), ("main.test.pr", mixed_test)];
    let mixed_checked = primer_compile::check(&mixed_files, "main")
        .unwrap_or_else(|e| panic!("mixed else-if check failed: {}", e.text(&mixed_files)));
    let mixed_host = primer_compile::emit_for_host(&mixed_checked, &mixed_files, &Header { app: "app", experience: "exp", version: 1 })
        .unwrap_or_else(|e| panic!("mixed else-if emit failed: {}", e.text(&mixed_files)));
    assert_eq!(mixed_host.tests[0].steps.len(), 3);

    // 3. Codex R2 regressions:
    //    (a) String equality `(has_slot(a) ? "yes" : "no") == "yes"` folds during emission too,
    //        dropping an empty forwarded fill so receiver falls back to `"FallbackEq"`.
    //    (b) Mixed chain `if has_slot(a) { text "A" } else if n == 0 { children a }` with `a` omitted
    //        drops the entire match because its only reachable arm (`children a`) is empty, so
    //        receiver falls back to `"FallbackMixed"`.
    //    (c) No-`else` mixed chain `if has_slot(a) { ... } else if n == 0 { text "Cond" }` preserves
    //        its runtime guard on `expect text` lines (does NOT strip the `n == 0` guard).
    let r2_main = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component ReceiverEq
  slot badge
  view
    box id="eq-box"
      text (has_slot(badge) ? "FilledEq" : "FallbackEq")

component FwdEq
  slot a
  view
    ReceiverEq
      slot badge
        if (has_slot(a) ? "yes" : "no") == "yes"
          text "ShouldDrop"

component ReceiverMixed
  slot badge
  view
    box id="mix-box"
      text (has_slot(badge) ? "FilledMixed" : "FallbackMixed")

component FwdMixed
  slot a
  state n = 0
  view
    ReceiverMixed
      slot badge
        if has_slot(a)
          text "A"
        else if n == 0
          children a

component NoElseChain
  slot a
  state n = 0
  view
    box id="noelse-box"
      if has_slot(a)
        text "HasA"
      else if n == 0
        text "WhenZero"

component Home
  view
    column
      FwdEq
      FwdMixed
      NoElseChain
"##;
    let r2_test = r##"test "R2 slot equality, empty mixed fill, and no-else guard"
  event started
  expect text "eq-box" == "FallbackEq"
  expect text "mix-box" == "FallbackMixed"
  expect text "noelse-box" == "WhenZero"
"##;
    let r2_files = [("main.pr", r2_main), ("main.test.pr", r2_test)];
    let r2_checked = primer_compile::check(&r2_files, "main")
        .unwrap_or_else(|e| panic!("R2 check failed: {}", e.text(&r2_files)));
    let r2_host = primer_compile::emit_for_host(&r2_checked, &r2_files, &Header { app: "app", experience: "exp", version: 1 })
        .unwrap_or_else(|e| panic!("R2 emit failed: {}", e.text(&r2_files)));
    let mut found_eq = false;
    let mut found_mix = false;
    let mut found_noelse_guarded = false;
    for step in &r2_host.tests[0].steps {
        if let primer_compile::Act::ExpectText { element, words } = &step.act {
            match element.id.as_str() {
                "eq-box" => {
                    assert!(matches!(&element.on[0].lines[0].words, primer_compile::Words::Written(w) if w == words));
                    found_eq = true;
                }
                "mix-box" => {
                    assert!(matches!(&element.on[0].lines[0].words, primer_compile::Words::Written(w) if w == words));
                    found_mix = true;
                }
                "noelse-box" => {
                    assert!(
                        !element.on[0].lines[0].under.is_empty(),
                        "no-else mixed chain must preserve runtime `n == 0` guard on text line: {:?}",
                        element.on[0].lines[0]
                    );
                    found_noelse_guarded = true;
                }
                _ => {}
            }
        }
    }
    assert!(found_eq && found_mix && found_noelse_guarded);

    // Codex R3 regressions:
    // (1) Unpruned runtime `if n == 0 { children a } else if n == 1 { children b }`
    //     with both slots omitted drops cleanly so receiver renders fallback.
    // (2) Dead-branch `has_slot` in `(true ? "no" : (has_slot(a) ? "no" : "yes")) == "yes"`
    //     does NOT participate in folding equality, so receiver treats the fill as active.
    let r3_main = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component ReceiverUnpruned
  slot badge
  view
    box id="unpruned-box"
      text (has_slot(badge) ? "FilledUnpruned" : "FallbackUnpruned")

component FwdUnpruned
  slot a
  slot b
  state n = 0
  view
    ReceiverUnpruned
      slot badge
        if n == 0
          children a
        else if n == 1
          children b

component ReceiverDeadEq
  slot badge
  view
    box id="deadeq-box"
      text (has_slot(badge) ? "FilledDeadEq" : "FallbackDeadEq")

component FwdDeadEq
  slot a
  view
    ReceiverDeadEq
      slot badge
        if (true ? "no" : (has_slot(a) ? "no" : "yes")) == "yes"
          text "Never"

component ReceiverNestedPruned
  slot badge
  view
    box id="nestedpruned-box"
      text (has_slot(badge) ? "FilledNestedPruned" : "FallbackNestedPruned")

component FwdNestedPruned
  slot a
  view
    ReceiverNestedPruned
      slot badge
        if true
          children a
        else if has_slot(a)
          text "Never"

component Home
  view
    column
      FwdUnpruned
      FwdDeadEq
      FwdNestedPruned
"##;
    let r3_test = r##"test "R3 unpruned empty match and dead-branch equality"
  event started
  expect text "unpruned-box" == "FallbackUnpruned"
  expect text "deadeq-box" == "FilledDeadEq"
  expect text "nestedpruned-box" == "FallbackNestedPruned"
"##;
    let r3_files = [("main.pr", r3_main), ("main.test.pr", r3_test)];
    let r3_checked = primer_compile::check(&r3_files, "main")
        .unwrap_or_else(|e| panic!("R3 check failed: {}", e.text(&r3_files)));
    let r3_host = primer_compile::emit_for_host(&r3_checked, &r3_files, &Header { app: "app", experience: "exp", version: 1 })
        .unwrap_or_else(|e| panic!("R3 emit failed: {}", e.text(&r3_files)));
    let mut found_unpruned = false;
    let mut found_deadeq = false;
    let mut found_nested = false;
    for step in &r3_host.tests[0].steps {
        if let primer_compile::Act::ExpectText { element, words } = &step.act {
            match element.id.as_str() {
                "unpruned-box" => {
                    assert!(matches!(&element.on[0].lines[0].words, primer_compile::Words::Written(w) if w == words));
                    found_unpruned = true;
                }
                "deadeq-box" => {
                    assert!(matches!(&element.on[0].lines[0].words, primer_compile::Words::Written(w) if w == words));
                    found_deadeq = true;
                }
                "nestedpruned-box" => {
                    assert!(matches!(&element.on[0].lines[0].words, primer_compile::Words::Written(w) if w == words));
                    found_nested = true;
                }
                _ => {}
            }
        }
    }
    assert!(found_unpruned && found_deadeq && found_nested);
}

#[test]
fn instance_overrides_specialize_and_lower_cleanly() {
    let kit_src = r##"component IconWrap
  view
    box id="frame"
      symbol "close" id="glyph" color=#888888

component PlanCard
  props
    title: string
  view
    column background-color=#111111 border-radius=8 padding=12
      row id="head" gap=8
        IconWrap id="icon_wrap"
        text title id="title" color=#CCCCCC font-size=14
      box id="badge" background-color=#222222
        text "Standard" id="badge_text" color=#AAAAAA
"##;
    let main_src = r##"use PlanCard from "kit"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state picked = "none"
  state accent = true
  action pick(which: string)
    picked = which
  view
    column
      text picked id="picked"
      PlanCard(title="Monthly") id="monthly" background-color=(accent ? #16A34A : #333333) border-radius=16 press=pick("monthly")
        override "badge"
          visibility="hidden"
        override "title"
          color=#FFFFFF
          font-size=18
      PlanCard(title="Annual") id="annual" border-radius=24 press=pick("annual")
        override "badge"
          background-color=#2563EB
        override "badge_text"
          text "Best value"
          color=#FFFFFF
        override "icon_wrap.glyph"
          symbol "checkmark"
          color=#FFFFFF
"##;
    let test_src = r##"test "instance overrides specialize per copy"
  event started
  expect text "picked" == "none"
  expect text "badge_text" in "annual" == "Best value"
  tap "annual"
  expect text "picked" == "annual"
  tap "monthly"
  expect text "picked" == "monthly"
"##;
    let files = [
        ("main.pr", main_src),
        ("kit.pr", kit_src),
        ("main.test.pr", test_src),
    ];
    let drawings = [
        primer_compile::Drawing {
            set: "lucide",
            name: "check",
            width: 24.0,
            height: 24.0,
            body: r#"<path fill="none" stroke="currentColor" stroke-width="2" d="M20 6L9 17l-5-5"/>"#,
        },
        primer_compile::Drawing {
            set: "lucide",
            name: "x",
            width: 24.0,
            height: 24.0,
            body: r#"<path fill="none" stroke="currentColor" stroke-width="2" d="M18 6L6 18M6 6l12 12"/>"#,
        },
    ];
    let checked = primer_compile::check_in(&files, &[], &drawings, "main")
        .unwrap_or_else(|e| panic!("instance overrides check failed:\n{}", e.text(&files)));
    let host = primer_compile::emit_for_host(&checked, &files, &Header { app: "app", experience: "exp", version: 1 })
        .unwrap_or_else(|e| panic!("instance overrides emit failed:\n{}", e.text(&files)));

    // Verify two distinct specialized `PlanCard$spec_*` components exist AND
    // nested `IconWrap$spec_*` was specialized for `annual`'s `override "icon_wrap.glyph"`.
    let t = host.plan.tables();
    let spec_cards: Vec<&str> = t
        .components
        .iter()
        .filter_map(|c| t.string(c.name))
        .filter(|name| name.starts_with("PlanCard$spec_"))
        .collect();
    assert_eq!(spec_cards.len(), 2, "expected 2 specialized PlanCard clones, got: {spec_cards:?}");
    let spec_icons: Vec<&str> = t
        .components
        .iter()
        .filter_map(|c| t.string(c.name))
        .filter(|name| name.starts_with("IconWrap$spec_"))
        .collect();
    assert_eq!(spec_icons.len(), 1, "expected 1 specialized IconWrap clone for annual, got: {spec_icons:?}");

    // Verify test resolved overridden static text `"Best value"` on `badge_text`.
    let saw_best_value = host.tests[0].steps.iter().any(|step| {
        matches!(
            &step.act,
            primer_compile::Act::ExpectText { element, words }
                if element.id == "badge_text"
                    && words == "Best value"
                    && matches!(&element.on[0].lines[0].words, primer_compile::Words::Written(w) if w == "Best value")
        )
    });
    assert!(saw_best_value, "expected test ExpectText for overridden badge_text == \"Best value\"");

    // Round 1 regressions:
    // (1) Dynamic caller `font-style`,
    // (2) Receiver-scoped border prop preserved when overriding another border side,
    // (3) Shorthand replacement (`gap=3` -> `gap=x` dynamic, `border-radius=8` -> `border-top-left-radius=24`),
    // (4) Paragraph look override propagated into runs while preserving explicit run attributes,
    // (5) Symbol box geometry recalculated on overridden `width`/`height`.
    let r1_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component TextRoot
  view
    text "Hello"

component BorderCard
  props
    w: number
  view
    box border-top-width=w border-top-style="solid" border-top-color=#111111
      text "Border"

component GapCard
  view
    column gap=3 border-radius=8
      text "A"
      text "B"

component ParaCard
  view
    text font-size=12
      text "Inherited "
      text "Fixed" font-weight=700

component IconCard
  view
    symbol "close" id="glyph"

component Home
  state slanted = true
  state dyn_gap = 12
  view
    column
      TextRoot font-style=(slanted ? "italic" : "normal")
      BorderCard(w=5) border-left-width=3 border-left-style="solid" border-left-color=#16A34A
      GapCard gap=dyn_gap border-top-left-radius=24
      ParaCard font-size=26 font-style="italic"
      IconCard
        override "glyph"
          width=48
          height=48
"##;
    let r1_files = [("main.pr", r1_src)];
    let r1_checked = primer_compile::check_in(&r1_files, &[], &drawings, "main")
        .unwrap_or_else(|e| panic!("R1 override check failed:\n{}", e.text(&r1_files)));
    let r1_plan = primer_compile::emit(&r1_checked, &Header { app: "app", experience: "exp", version: 1 })
        .unwrap_or_else(|e| panic!("R1 override emit failed:\n{}", e.text(&r1_files)));
    let r1_t = r1_plan.tables();
    assert!(
        r1_t.components.iter().filter_map(|c| r1_t.string(c.name)).any(|n| n.starts_with("TextRoot$spec_")),
        "expected specialized TextRoot"
    );
    assert!(
        r1_t.components.iter().filter_map(|c| r1_t.string(c.name)).any(|n| n.starts_with("BorderCard$spec_")),
        "expected specialized BorderCard"
    );
    assert!(
        r1_t.components.iter().filter_map(|c| r1_t.string(c.name)).any(|n| n.starts_with("GapCard$spec_")),
        "expected specialized GapCard"
    );
    assert!(
        r1_t.components.iter().filter_map(|c| r1_t.string(c.name)).any(|n| n.starts_with("ParaCard$spec_")),
        "expected specialized ParaCard"
    );
    assert!(
        r1_t.components.iter().filter_map(|c| r1_t.string(c.name)).any(|n| n.starts_with("IconCard$spec_")),
        "expected specialized IconCard"
    );

    // Round 2 regressions:
    // (1) Combined typography (`Para font-style="italic"` + `override "label" { font-weight=700 }` AND
    //     wrapper italic + caller bold) keeps italic across every run (never emits upright PlatformFont).
    let r2_combo_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Para
  view
    text font-size=16
      text "Lead "
      text "Label" id="label"

component BaseText
  view
    text "Wrapped" id="t"

component ItalicWrap
  view
    BaseText font-style="italic"

component Home
  view
    column
      Para font-style="italic"
        override "label"
          font-weight=700
      ItalicWrap font-weight=700
"##;
    let r2_combo_files = [("main.pr", r2_combo_src)];
    let (r2_combo_plan, _, _) = primer_compile::compile_with_scene_in(&r2_combo_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("R2 combined typography failed:\n{}", e.text(&r2_combo_files)));
    let ct = r2_combo_plan.tables();
    let component_font_assets = |tables: &primer_plan::Tables, prefix: &str| -> Vec<String> {
        let cid = tables
            .components
            .iter()
            .enumerate()
            .find_map(|(i, c)| tables.string(c.name).is_some_and(|n| n.starts_with(prefix)).then_some(ComponentId(i as u32)))
            .unwrap_or_else(|| panic!("missing specialized component {prefix}"));
        tables
            .elements
            .iter()
            .filter(|e| e.component == cid)
            .flat_map(|e| tables.element_objects.get(e.objects.start as usize..(e.objects.start + e.objects.len) as usize).unwrap_or(&[]))
            .flat_map(|o| tables.constants.get(o.constants.start as usize..(o.constants.start + o.constants.len) as usize).unwrap_or(&[]))
            .filter_map(|c| match c.value {
                primer_plan::EngineValue::Asset(s) => tables.string(s).map(str::to_owned),
                _ => None,
            })
            .collect()
    };
    let para_fonts = component_font_assets(ct, "Para$spec_");
    assert_eq!(para_fonts, vec!["System Italic", "System Italic"], "expected both Para$spec_ runs italic, got: {para_fonts:?}");
    let wrapped_fonts = component_font_assets(ct, "BaseText$spec_");
    assert_eq!(wrapped_fonts, vec!["System Italic"], "expected BaseText$spec_ italic after wrapper+caller combo, got: {wrapped_fonts:?}");

    // (2) Run-local `class=Strong` survives paragraph `font-style="normal" font-weight=400` override.
    let r2_class_src = r##"routes nav
  home "/"

event client started()

style Strong
  font-style="italic"
  font-weight=700

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Para
  view
    text font-size=16
      text "Plain "
      text "BoldItalic" class=Strong

component Home
  view
    Para font-style="normal" font-weight=400
"##;
    let r2_class_files = [("main.pr", r2_class_src)];
    let (r2_class_plan, _, _) = primer_compile::compile_with_scene_in(&r2_class_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("R2 class run failed:\n{}", e.text(&r2_class_files)));
    let class_fonts = component_font_assets(r2_class_plan.tables(), "Para$spec_");
    assert_eq!(class_fonts, vec!["System", "System Italic"], "expected Plain upright and Strong run italic preserved, got: {class_fonts:?}");

    // (3) Forwarded wrapper symbol sizing (24 -> 48x48 wrapper -> padding=4 caller => 40x40),
    //     symbol sizing after `border-style="none"` (48x48 w/ border 4 -> 48x48), and
    //     border-width recovery (`border-width=4 border-style="none"` -> `border-style="solid"` => 4.0).
    let r2_geom_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component BaseIcon
  view
    symbol "lucide:check" id="g"

component BigIcon
  view
    BaseIcon
      override "g"
        width=48
        height=48

component BorderedIcon
  view
    symbol "lucide:check" id="g" width=48 height=48 border-width=4 border-style="solid" border-color=#111111

component DisabledBorderBox
  view
    box id="b" border-width=4 border-style="none" border-color=#111111
      text "Box"

component Home
  view
    column
      BigIcon padding=4
      BorderedIcon
        override "g"
          border-style="none"
      DisabledBorderBox
        override "b"
          border-style="solid"
"##;
    let r2_geom_files = [("main.pr", r2_geom_src)];
    let r2_geom_checked = primer_compile::check_in(&r2_geom_files, &[], &drawings, "main")
        .unwrap_or_else(|e| panic!("R2 geom check failed:\n{}", e.text(&r2_geom_files)));
    let home_comp = r2_geom_checked.components.iter().find(|c| c.name.text == "Home").expect("Home");
    let primer_compile::checked::ViewNode::Element(col) = &home_comp.view[0] else { panic!("expected column") };
    let primer_compile::checked::ViewNode::Use(big_use) = &col.children[0] else { panic!("expected BigIcon use") };
    let primer_compile::checked::ViewNode::Use(bordered_use) = &col.children[1] else { panic!("expected BorderedIcon use") };
    assert_eq!(
        big_use.overrides[0].symbol_box.map(|b| b.0),
        Some((40.0, 40.0)),
        "expected forwarded 48x48 + padding 4 => 40x40 symbol drawing"
    );
    assert_eq!(
        bordered_use.overrides[0].symbol_box.map(|b| b.0),
        Some((48.0, 48.0)),
        "expected 48x48 symbol with border-style=\"none\" => 48x48 symbol drawing"
    );
    let r2_geom_plan = primer_compile::emit(&r2_geom_checked, &Header { app: "app", experience: "exp", version: 1 })
        .unwrap_or_else(|e| panic!("R2 geom emit failed:\n{}", e.text(&r2_geom_files)));
    let gt = r2_geom_plan.tables();
    let box_cid = gt
        .components
        .iter()
        .enumerate()
        .find_map(|(i, c)| gt.string(c.name).is_some_and(|n| n.starts_with("DisabledBorderBox$spec_")).then_some(ComponentId(i as u32)))
        .expect("DisabledBorderBox$spec_");
    let has_width_4 = gt
        .elements
        .iter()
        .filter(|e| e.component == box_cid)
        .flat_map(|e| gt.element_objects.get(e.objects.start as usize..(e.objects.start + e.objects.len) as usize).unwrap_or(&[]))
        .flat_map(|o| gt.constants.get(o.constants.start as usize..(o.constants.start + o.constants.len) as usize).unwrap_or(&[]))
        .any(|c| matches!(c.value, primer_plan::EngineValue::Number(v) if (v - 4.0).abs() < 1e-3));
    assert!(has_width_4, "expected recovered border-width 4.0 on DisabledBorderBox$spec_");

    // Round 3 regressions:
    // (1) Font override inside a nested component's slot fill (`Wrap` contains `Frame { text "Hi" id="label" }`)
    //     recomputes the slotted text's face to `"System Italic"`.
    // (2) Partial inheritance on a conditional run class (`class=(bold ? Bold : Dim)` where `Bold` is italic and
    //     `Dim` is color-only) inherits paragraph `font-style="italic"` on the `Dim` branch -> `"System Italic"`.
    let r3_src = r##"routes nav
  home "/"

event client started()

style Bold
  font-style="italic"

style Dim
  color=#666666

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Frame
  slot
  view
    box
      children

component SlotWrap
  view
    Frame
      text "Slotted" id="label"

component CondPara
  props
    bold: boolean
  view
    text font-size=16
      text "Dynamic" class=(bold ? Bold : Dim)

component Home
  state flag = false
  view
    column
      SlotWrap
        override "label"
          font-style="italic"
      CondPara(bold=flag) font-style="italic"
"##;
    let r3_files = [("main.pr", r3_src)];
    let (r3_plan, _, _) = primer_compile::compile_with_scene_in(&r3_files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|e| panic!("R3 emit failed:\n{}", e.text(&r3_files)));
    let r3t = r3_plan.tables();
    let cond_para_fonts = component_font_assets(r3t, "CondPara$spec_");
    assert_eq!(
        cond_para_fonts,
        vec!["System Italic"],
        "expected CondPara$spec_ run to be purely System Italic once Dim branch inherits italic, got: {cond_para_fonts:?}"
    );
    let slot_fill_has_italic = r3t
        .components
        .iter()
        .enumerate()
        .filter(|(_, c)| r3t.string(c.name).is_some_and(|n| n.starts_with("SlotWrap$slot_")))
        .any(|(i, _)| {
            let cid = ComponentId(i as u32);
            let fonts: Vec<String> = r3t
                .elements
                .iter()
                .filter(|e| e.component == cid)
                .flat_map(|e| r3t.element_objects.get(e.objects.start as usize..(e.objects.start + e.objects.len) as usize).unwrap_or(&[]))
                .flat_map(|o| r3t.constants.get(o.constants.start as usize..(o.constants.start + o.constants.len) as usize).unwrap_or(&[]))
                .filter_map(|c| match c.value {
                    primer_plan::EngineValue::Asset(s) => r3t.string(s).map(str::to_owned),
                    _ => None,
                })
                .collect();
            fonts == vec!["System Italic"]
        });
    assert!(
        slot_fill_has_italic,
        "expected specialized SlotWrap$slot_* component to emit System Italic for overridden slotted text"
    );
}

