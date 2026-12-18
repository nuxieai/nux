//! The order of a launch, a reconnect and a close, on a device built by
//! hand: no harness and no server. Each list names each of its steps once,
//! in order, and walking a close leaves the closing step's saves ahead of
//! the app's word that it is closed.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::{CLOSE, Close, Device, LAUNCH, Launch, RECONNECT, Reconnect};
use nux_conversation::Said;
use nux_machine::{Counts, Effect, Event, EventKind, Held, Known, KnownFact, KnownItem, Marks, Moment, Record, RecordId, Side, View, step};
use primer_plan::{Builder, EntryId, Place, Plan, Provides, Value};

/// Where each step of a launch stands in [`LAUNCH`]. The match names every
/// step, so a step added without a place here does not compile.
fn launch_at(step: Launch) -> usize {
    match step {
        Launch::AsksIfCurrent => 0,
        Launch::CatchesUp => 1,
        Launch::Opens => 2,
        Launch::SaysItIsOpen => 3,
        Launch::GivesWhatItKnows => 4,
        Launch::SaysWhatIsUnsaid => 5,
        Launch::GivesWhatWasSaidWhileClosed => 6,
        Launch::HearsFromTheServer => 7,
        Launch::AsksAboutCallsOut => 8,
    }
}

#[test]
fn a_launch_names_each_step_once_in_order() {
    let at: Vec<usize> = LAUNCH.iter().map(|step| launch_at(*step)).collect();
    assert_eq!(at, (0..9).collect::<Vec<_>>());
}

/// Where each step of a reconnect stands in [`RECONNECT`].
fn reconnect_at(step: Reconnect) -> usize {
    match step {
        Reconnect::AsksIfCurrent => 0,
        Reconnect::CatchesUp => 1,
        Reconnect::GivesWhatItLearned => 2,
        Reconnect::HearsFromTheServer => 3,
        Reconnect::AsksAboutCallsOut => 4,
    }
}

#[test]
fn a_reconnect_names_each_step_once_in_order() {
    let at: Vec<usize> = RECONNECT.iter().map(|step| reconnect_at(*step)).collect();
    assert_eq!(at, (0..5).collect::<Vec<_>>());
}

/// Where each step of a close stands in [`CLOSE`]. The match names every
/// step, so a step added without a place here does not compile.
fn close_at(step: Close) -> usize {
    match step {
        Close::Closes => 0,
        Close::LearnsItsClose => 1,
        Close::OwesTheClosedWord => 2,
        Close::SaysItAtOnce => 3,
    }
}

#[test]
fn a_close_names_each_step_once_in_order() {
    let at: Vec<usize> = CLOSE.iter().map(|step| close_at(*step)).collect();
    assert_eq!(at, (0..4).collect::<Vec<_>>());
}

/// A plan with one saved boolean slot and an entry whose action sets it
/// and tells one send.
fn plan() -> Plan {
    let mut b = Builder::new("app", "close", 1);
    let boolean = b.boolean();
    let a = b.slot("a", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(a);
    let ping = b.declare_told("ping", &[], Place::Server);
    let go = b.action("go", &[], &[a], |e| {
        e.boolean(true).store(a);
        e.send(ping, 0);
    });
    b.entry(go, &[]);
    nux_machine::load_plan(b.finish(), &Provides::nothing()).unwrap()
}

fn known(plan: &Plan) -> Known {
    Known::start(plan.tables()).unwrap_or_else(|| Record::new(plan, RecordId(1)).unwrap().known().clone())
}

/// A device with its app open holding a copy of record 1 the server gave
/// with the entry's action owed, and the step its copy takes as the app
/// closes, which runs that action, so it saves: the copy stepped, and the
/// step's effects.
fn closing(plan: &Plan) -> (Device, Record, Vec<Effect>) {
    let (mut copy, _, _) = Record::forwarded(plan, &Counts::new(plan), RecordId(1), &known(plan), &Held::default(), EntryId(0), Vec::new(), false, Moment(1)).unwrap();
    copy = copy.give(plan).unwrap();
    let mut device = Device::new(known(plan), Counts::new(plan), Marks::new(plan));
    device.alive.copy = Some(copy.clone());
    device.set_open(true);
    let fact = |fact: KnownFact| KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(2), became_true: Some(Moment(2)) };
    let event = Event { now: Moment(2), side: Side::Client, plan: plan.name(), generation: copy.generation(), kind: EventKind::Arrive { items: vec![fact(KnownFact::Here), fact(KnownFact::Clear)], given: Vec::new() } };
    let stepped = step(plan, copy, View::default(), event);
    assert!(stepped.effects.iter().any(|effect| matches!(effect, Effect::Save { .. })), "the step saves");
    (device, stepped.record, stepped.effects)
}

#[test]
fn walking_a_close_leaves_the_closing_steps_saves_ahead_of_the_closed_word() {
    let plan = plan();
    let (mut device, stepped, effects) = closing(&plan);
    let at = Moment(2);
    for step in CLOSE {
        match step {
            Close::Closes => device.closes(at),
            Close::LearnsItsClose => {
                device.learn(KnownItem::Fact { fact: KnownFact::Here, value: Value::Bool(false), changed: at, became_true: None }, at);
                device.alive.copy = Some(stepped.clone());
                device.after_step(&effects, None, at);
            }
            Close::OwesTheClosedWord => device.disk.outbox.owe_closed(at),
            // No connection: everything waits.
            Close::SaysItAtOnce => {}
        }
    }
    let unsaid: Vec<&Said> = device.disk.outbox.unsaid().iter().collect();
    let word = Said::Word { open: Some(false), here: Some(false), clear: None, closed: Some(at) };
    assert_eq!(unsaid.last(), Some(&&word), "the closed word is last: {unsaid:?}");
    let saved = unsaid.iter().position(|said| matches!(said, Said::Saved { .. }));
    assert!(saved.is_some_and(|saved| saved < unsaid.len() - 1), "the closing step's save comes before it: {unsaid:?}");
    assert!(!device.is_open() && device.disk.closed_at == Some(at));
}
