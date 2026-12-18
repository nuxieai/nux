//! Whether the app is open, and what the device learns and keeps while it
//! is closed, on devices built by hand: no harness and no server. A closed
//! app with a copy does not learn that she is here; what it learns then is
//! kept with its moment, its connection apart; and what the copy is given
//! at the opening.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::Device;
use nux_machine::{Counts, Event, EventKind, KnownFact, KnownItem, Marks, Moment, Record, RecordId, Side, View, step};
use primer_plan::{Builder, EntryId, Plan, Presentation, Provides, TaskSchedule, Value};

/// A plan with one screen `main`, which its one entry, `do show within
/// 1s`, presents, so it needs her phone, and a task `t` (when true, after
/// 10) that runs `show`. The program needs the server.
fn plan() -> Plan {
    let mut b = Builder::new("app", "closed", 1);
    b.needs_server(true);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    let owing = b.entry(show, &[]);
    b.entry_within(owing, 1_000);
    b.task(
        "t",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(10),
        show,
    );
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

/// A record of the plan, not started.
fn record(plan: &Plan) -> Record {
    Record::new(plan, RecordId(1)).unwrap()
}

/// A device that knows what its copy knows, holding a copy that has not
/// started, its app open or not as `open` says.
fn holding(plan: &Plan, open: bool) -> Device {
    let copy = record(plan);
    let mut device = Device::new(copy.known().clone(), Counts::new(plan), Marks::new(plan));
    device.alive.copy = Some(copy);
    device.set_open(open);
    device
}

fn fact(fact: KnownFact, value: bool, changed: i64) -> KnownItem {
    KnownItem::Fact { fact, value: Value::Bool(value), changed: Moment(changed), became_true: value.then_some(Moment(changed)) }
}

fn here(value: bool, changed: i64) -> KnownItem {
    fact(KnownFact::Here, value, changed)
}

fn clear(value: bool, changed: i64) -> KnownItem {
    fact(KnownFact::Clear, value, changed)
}

#[test]
fn whether_the_app_is_open_is_the_devices_and_closed_needs_a_copy() {
    let plan = plan();
    let mut device = Device::new(record(&plan).known().clone(), Counts::new(&plan), Marks::new(&plan));
    assert!(!device.is_open(), "a new device's app is not open");
    assert!(!device.closed(), "with no copy it is not closed");
    device.alive.copy = Some(record(&plan));
    assert!(device.closed());
    device.opens();
    assert!(device.is_open() && !device.closed());
    device.set_open(false);
    assert!(!device.is_open() && device.closed());
}

#[test]
fn a_closed_app_with_a_copy_does_not_learn_that_she_is_here() {
    let plan = plan();
    let mut device = holding(&plan, false);
    let before = device.clone();
    device.learn(here(true, 3), Moment(3));
    assert_eq!(device, before, "nothing is learned and nothing is kept");
}

#[test]
fn an_open_app_learns_that_she_is_here_and_keeps_nothing_for_a_catch_up() {
    let plan = plan();
    let mut device = holding(&plan, true);
    device.learn(here(true, 3), Moment(3));
    assert_eq!(device.known().here.value, Value::Bool(true));
    assert_eq!(device.alive.closed_learned, None);
}

#[test]
fn a_closed_app_keeps_what_it_knew_and_each_item_with_when_it_learned_it() {
    let plan = plan();
    let mut device = holding(&plan, false);
    let before = device.known().clone();
    device.learn(here(false, 2), Moment(2));
    device.learn(clear(true, 3), Moment(4));
    assert_eq!(device.known().clear.value, Value::Bool(true), "what it knows holds the latest");
    assert_eq!(device.alive.closed_learned, Some((before, vec![(Moment(2), here(false, 2)), (Moment(4), clear(true, 3))])));
}

#[test]
fn its_connection_is_learned_but_never_kept_for_a_replay() {
    let plan = plan();
    let mut device = holding(&plan, false);
    let before = device.known().clone();
    device.learns_connection(clear(true, 3));
    assert_eq!(device.known().clear.value, Value::Bool(true));
    assert_eq!(device.alive.closed_learned, Some((before, Vec::new())), "what it knew is kept, the connection is not among what it learned");
}

#[test]
fn the_opening_gives_the_news_then_its_own_values_each_in_place_of_the_same() {
    let plan = plan();
    let mut device = holding(&plan, true);
    device.learn(clear(true, 3), Moment(3));
    assert_eq!(device.news(), vec![clear(true, 3)]);
    assert_eq!(device.opening_known(vec![here(true, 9), clear(false, 9)]), vec![here(true, 9), clear(false, 9)]);
    assert_eq!(device.opening_known(vec![here(true, 9)]), vec![clear(true, 3), here(true, 9)]);
    device.alive.copy = None;
    assert_eq!(device.news(), Vec::<KnownItem>::new(), "no copy, no news");
}

#[test]
fn a_copy_runs_once_it_has_started_and_until_it_ends() {
    let plan = plan();
    let mut device = holding(&plan, true);
    assert!(!device.running(), "not started");
    let copy = device.alive.copy.take().unwrap();
    assert!(!device.running(), "no copy");
    // Started on the server, `do show` is owed, since the server never runs
    // what needs her phone, and the task is armed: the record has started
    // and not ended.
    let start = Event { now: Moment(1), side: Side::Server, plan: plan.name(), generation: copy.generation(), kind: EventKind::Start { entry: EntryId(0), fields: vec![] } };
    device.alive.copy = Some(step(&plan, copy, View::default(), start).record);
    assert!(device.running());
}

#[test]
fn a_close_leaves_the_app_closed_and_remembers_when_and_owes_nothing_yet() {
    let plan = plan();
    let mut device = holding(&plan, true);
    let mut before = device.clone();
    device.closes(Moment(7));
    assert!(!device.is_open() && device.closed());
    assert_eq!(device.disk.closed_at, Some(Moment(7)));
    // Nothing else changes: the closed word is owed after the closing step.
    before.set_open(false);
    before.disk.closed_at = Some(Moment(7));
    assert_eq!(device, before);
}
