//! Away from when, and what a catch-up delivers next, on devices built by
//! hand: no harness and no server. The three ways a device counts her away,
//! what a catch-up takes as it begins, and the order of `since` and the
//! copy's wake, each alone, together on either side or at one moment, past
//! the target, and neither.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::{CatchUp, Device};
use nux_conversation::Answer;
use nux_machine::{Counts, Event, EventKind, Held, KnownFact, KnownItem, Marks, Moment, Record, RecordId, Side, View, step};
use primer_plan::{Builder, EntryId, Plan, Presentation, Provides, TaskSchedule, Value};

/// A plan with one screen `main`, which its one entry, `do show within
/// 1s`, presents, and a task `t` (when true, after 10) that runs `show`.
/// The program needs the server.
fn plan() -> Plan {
    let mut b = Builder::new("app", "catch_up", 1);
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

/// A device with no copy that knows what a new record knows.
fn device(plan: &Plan) -> Device {
    let known = Record::new(plan, RecordId(1)).unwrap().known().clone();
    Device::new(known, Counts::new(plan), Marks::new(plan))
}

/// A device whose app is closed, holding the record started on the server
/// at 0: its task is armed, so the copy asks to be woken at 10.
fn waking(plan: &Plan) -> Device {
    let record = Record::new(plan, RecordId(1)).unwrap();
    let start = Event { now: Moment(0), side: Side::Server, plan: plan.name(), generation: record.generation(), kind: EventKind::Start { entry: EntryId(0), fields: vec![] } };
    let copy = step(plan, record, View::default(), start).record;
    assert_eq!(copy.wake(), Some(Moment(10)), "{copy:?}");
    let mut device = device(plan);
    device.alive.copy = Some(copy);
    device
}

fn answer(heard: Option<i64>, elsewhere: bool) -> Answer {
    Answer { current: true, heard: heard.map(Moment), elsewhere, has: None, held: Held::default() }
}

#[test]
fn with_no_connection_she_is_away_from_the_apps_own_close() {
    let plan = plan();
    let mut device = device(&plan);
    assert_eq!(device.away_from(None, Moment(50)), None, "never closed");
    device.disk.closed_at = Some(Moment(5));
    assert_eq!(device.away_from(None, Moment(50)), Some(Moment(5)));
}

#[test]
fn with_an_app_of_hers_open_elsewhere_she_is_away_from_now() {
    let plan = plan();
    let mut device = device(&plan);
    device.disk.closed_at = Some(Moment(5));
    assert_eq!(device.away_from(Some(answer(Some(30), true)), Moment(50)), Some(Moment(50)));
}

#[test]
fn otherwise_she_is_away_from_the_later_of_the_close_and_when_the_server_last_heard_from_her() {
    let plan = plan();
    let mut device = device(&plan);
    device.disk.closed_at = Some(Moment(5));
    assert_eq!(device.away_from(Some(answer(Some(30), false)), Moment(50)), Some(Moment(30)));
    assert_eq!(device.away_from(Some(answer(Some(2), false)), Moment(50)), Some(Moment(5)));
    assert_eq!(device.away_from(Some(answer(None, false)), Moment(50)), Some(Moment(5)));
}

#[test]
fn a_catch_up_takes_what_was_learned_while_closed() {
    let plan = plan();
    let mut device = waking(&plan);
    let item = KnownItem::Fact { fact: KnownFact::Clear, value: Value::Bool(true), changed: Moment(3), became_true: Some(Moment(3)) };
    device.learn(item.clone(), Moment(3));
    let before = device.known().clone();
    let kept = device.begin_catch_up();
    assert!(kept.as_ref().is_some_and(|(_, learned)| learned == &vec![(Moment(3), item)]), "{kept:?}");
    assert_eq!(device.alive.closed_learned, None, "taken, not copied");
    assert_eq!(device.known(), &before, "what it knows is left as it is");
    assert_eq!(device.begin_catch_up(), None, "taken once");
}

#[test]
fn since_alone_is_delivered_at_its_moment() {
    let plan = plan();
    assert_eq!(device(&plan).catch_up_next(Moment(100), Some(Moment(4))), Some(CatchUp::Learned(Moment(4))));
}

#[test]
fn a_wake_alone_is_delivered_at_its_moment() {
    let plan = plan();
    assert_eq!(waking(&plan).catch_up_next(Moment(100), None), Some(CatchUp::Wake(Moment(10))));
}

#[test]
fn since_earlier_than_the_wake_goes_first() {
    let plan = plan();
    assert_eq!(waking(&plan).catch_up_next(Moment(100), Some(Moment(4))), Some(CatchUp::Learned(Moment(4))));
}

#[test]
fn since_at_the_wakes_moment_goes_first_so_the_wake_reads_it() {
    let plan = plan();
    assert_eq!(waking(&plan).catch_up_next(Moment(100), Some(Moment(10))), Some(CatchUp::Learned(Moment(10))));
}

#[test]
fn a_wake_earlier_than_since_goes_first() {
    let plan = plan();
    assert_eq!(waking(&plan).catch_up_next(Moment(100), Some(Moment(12))), Some(CatchUp::Wake(Moment(10))));
}

#[test]
fn nothing_past_the_target_is_delivered() {
    let plan = plan();
    let device = waking(&plan);
    assert_eq!(device.catch_up_next(Moment(9), Some(Moment(12))), None, "both past it");
    assert_eq!(device.catch_up_next(Moment(9), Some(Moment(9))), Some(CatchUp::Learned(Moment(9))), "since at the target");
    assert_eq!(device.catch_up_next(Moment(10), Some(Moment(12))), Some(CatchUp::Wake(Moment(10))), "the wake at the target, since past it");
}

#[test]
fn with_neither_nothing_is_delivered() {
    let plan = plan();
    assert_eq!(device(&plan).catch_up_next(Moment(100), None), None);
}

#[test]
fn each_is_delivered_at_its_moment() {
    assert_eq!(CatchUp::Learned(Moment(4)).at(), Moment(4));
    assert_eq!(CatchUp::Wake(Moment(10)).at(), Moment(10));
}
