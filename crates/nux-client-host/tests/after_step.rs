//! What a step of the device's copy leaves it to say, by itself, on a plan
//! built by hand: no harness and no server. The order it is queued in, the
//! told sends leaving the copy, the ending said last and once, and the
//! bound on what a device holds unsaid.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::Device;
use nux_conversation::Said;
use nux_machine::{Counts, Effect, Event, EventKind, Held, Known, KnownFact, KnownItem, Marks, Moment, Record, RecordId, Side, View, ends, step};
use primer_plan::{Builder, EntryId, Place, Plan, Provides, Value};

/// A plan with one saved boolean slot and an entry whose action sets it
/// and tells one send, presenting nothing and keeping nothing alive: a
/// copy that runs it has ended the record, so nothing keeps it and its
/// ending is said (UNIV-7273).
fn plan() -> Plan {
    let mut b = Builder::new("app", "exp", 1);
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

/// A copy of record `id` as the server gives it after a forwarded start:
/// the entry's action owed, nothing run.
fn given(plan: &Plan, id: RecordId) -> Record {
    let (mut record, _, _) = Record::forwarded(plan, &Counts::new(plan), id, &known(plan), &Held::default(), EntryId(0), Vec::new(), false, Moment(1)).unwrap();
    record.give(plan).unwrap()
}

/// A device holding a copy of record 1, stepped as it arrives with her
/// there and nothing else showing, so the entry's action runs on it; with
/// the step's effects.
fn arrived(plan: &Plan) -> (Device, Vec<Effect>) {
    let copy = given(plan, RecordId(1));
    let fact = |fact: KnownFact| KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(2), became_true: Some(Moment(2)) };
    let items = vec![fact(KnownFact::Here), fact(KnownFact::Clear)];
    let event = Event { now: Moment(2), side: Side::Client, plan: plan.name(), generation: copy.generation(), kind: EventKind::Arrive { items, given: Vec::new() } };
    let stepped = step(plan, copy, View::default(), event);
    assert!(stepped.record.owed().is_empty(), "the entry's action ran on the copy");
    assert!(stepped.record.ended().is_some(), "and nothing keeps the record");
    assert!(!ends(&stepped.record), "an ended record is not one whose Client Experience alone ended");
    let mut device = Device::new(known(plan), Counts::new(plan), Marks::new(plan));
    device.alive.copy = Some(stepped.record);
    (device, stepped.effects)
}

/// A device whose copy of record 1 no entry has started.
fn unstarted(plan: &Plan) -> Device {
    let mut device = Device::new(known(plan), Counts::new(plan), Marks::new(plan));
    device.alive.copy = Some(Record::new(plan, RecordId(1)).unwrap());
    device
}

fn start() -> Said {
    Said::Start { entry: EntryId(0), fields: Vec::new(), unsaid: false, at: Moment(1), id: RecordId(1) }
}

fn opened() -> Said {
    Said::Opened { id: RecordId(1), generation: 0 }
}

/// Where each kind of item comes in what one step queues: its saves and
/// notes share a place, in the order the step made them.
fn rank(said: &Said) -> u8 {
    match said {
        Said::Start { .. } => 0,
        Said::Saved { .. } | Said::Note { .. } => 1,
        Said::Send { .. } => 2,
        Said::Ending(_) => 3,
        Said::Word { .. } | Said::Told(_) | Said::Opened { .. } => u8::MAX,
    }
}

fn unsaid(device: &Device) -> Vec<Said> {
    device.disk.outbox.unsaid().iter().cloned().collect()
}

#[test]
fn a_step_queues_its_start_then_its_saves_and_notes_as_made_then_told_sends_and_its_ending_last() {
    let plan = plan();
    let (mut device, effects) = arrived(&plan);
    device.after_step(&effects, Some(start()), Moment(2));
    let said = unsaid(&device);
    let ranks: Vec<u8> = said.iter().map(rank).collect();
    assert!(ranks.windows(2).all(|pair| pair[0] <= pair[1]), "in order: {said:?}");
    assert_eq!(said.first(), Some(&start()));
    // The saves and notes come in the order of the step's effects.
    let made: Vec<&str> = effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Save { .. } => Some("save"),
            Effect::Note { .. } => Some("note"),
            _ => None,
        })
        .collect();
    let queued: Vec<&str> = said
        .iter()
        .filter_map(|said| match said {
            Said::Saved { .. } => Some("save"),
            Said::Note { .. } => Some("note"),
            _ => None,
        })
        .collect();
    assert!(made.contains(&"save"), "the step saved: {effects:?}");
    assert_eq!(queued, made);
    assert!(ranks.contains(&2), "a told send is queued: {said:?}");
    let copy = device.alive.copy.as_ref().unwrap();
    assert_eq!(said.last(), Some(&Said::Ending(copy.clone())), "the ending is last, the copy as the step left it");
}

/// Each save a step queues carries that step's moment, the `now` the
/// device hands `after_step`: the moment the values changed on the phone.
#[test]
fn a_save_carries_the_moment_of_the_step_that_made_it() {
    let plan = plan();
    let (mut device, effects) = arrived(&plan);
    device.after_step(&effects, None, Moment(2));
    let moments: Vec<Moment> = unsaid(&device)
        .into_iter()
        .filter_map(|said| match said {
            Said::Saved { at, .. } => Some(at),
            _ => None,
        })
        .collect();
    assert!(!moments.is_empty(), "the step saved: {effects:?}");
    assert!(moments.iter().all(|at| *at == Moment(2)), "{moments:?}");
}

#[test]
fn told_sends_leave_the_copy_and_their_ids_come_back() {
    let plan = plan();
    let (mut device, effects) = arrived(&plan);
    let sends: Vec<_> = device.alive.copy.as_ref().unwrap().sends().iter().map(|sent| sent.id).collect();
    assert_eq!(sends.len(), 1);
    let told = device.after_step(&effects, None, Moment(2));
    assert_eq!(told, sends);
    assert!(device.alive.copy.as_ref().unwrap().sends().is_empty());
    let queued: Vec<_> = unsaid(&device)
        .into_iter()
        .filter_map(|said| match said {
            Said::Send { sent, .. } => Some(sent.id),
            _ => None,
        })
        .collect();
    assert_eq!(queued, sends);
}

#[test]
fn a_later_step_takes_its_copys_unsaid_ending_back_and_says_it_again_last() {
    let plan = plan();
    let (mut device, effects) = arrived(&plan);
    device.after_step(&effects, None, Moment(2));
    let before = unsaid(&device);
    // The app's word follows the ending, as a close leaves it.
    device.disk.outbox.owe_closed(Moment(3));
    device.after_step(&[], None, Moment(4));
    let after = unsaid(&device);
    let endings = after.iter().filter(|said| matches!(said, Said::Ending(_))).count();
    assert_eq!(endings, 1, "{after:?}");
    assert!(matches!(after.last(), Some(Said::Ending(_))));
    assert_eq!(after.len(), before.len() + 1, "the word is kept, and nothing else is queued");
}

#[test]
fn an_earlier_copys_unsaid_ending_stays_where_it_is() {
    let plan = plan();
    let (mut device, effects) = arrived(&plan);
    let earlier = Said::Ending(given(&plan, RecordId(0)));
    device.disk.outbox.owe(earlier.clone(), false);
    device.after_step(&effects, None, Moment(2));
    let said = unsaid(&device);
    assert_eq!(said.first(), Some(&earlier));
    assert_eq!(said.iter().filter(|said| matches!(said, Said::Ending(_))).count(), 2);
}

#[test]
fn a_copy_whose_client_experience_the_device_ended_says_no_ending_again() {
    let plan = plan();
    let (mut device, effects) = arrived(&plan);
    let copy = device.alive.copy.as_ref().unwrap();
    device.disk.ended = Some((copy.id(), copy.generation()));
    device.after_step(&effects, None, Moment(2));
    assert!(!unsaid(&device).iter().any(|said| matches!(said, Said::Ending(_))));
}

#[test]
fn a_copy_no_entry_has_started_says_no_ending() {
    let plan = plan();
    let mut device = unstarted(&plan);
    assert_eq!(device.after_step(&[], None, Moment(2)), Vec::new());
    assert!(unsaid(&device).is_empty());
}

#[test]
fn a_device_with_no_copy_queues_nothing() {
    let plan = plan();
    let (mut device, effects) = arrived(&plan);
    device.alive.copy = None;
    device.disk.outbox.owe(opened(), false);
    assert_eq!(device.after_step(&effects, Some(start()), Moment(2)), Vec::new());
    assert_eq!(unsaid(&device), vec![opened()]);
}

#[test]
fn more_than_64_unsaid_items_stay_lossless_in_order() {
    let plan = plan();
    let mut device = unstarted(&plan);
    for said in core::iter::repeat_n(opened(), 200) {
        device.disk.outbox.owe(said, false);
    }
    assert_eq!(device.after_step(&[], Some(start()), Moment(2)), Vec::new());
    assert_eq!(device.unsaid_count(), 201);
    assert_eq!(device.disk.outbox.unsaid().back(), Some(&start()));
}

#[test]
fn standalone_after_step_retires_sends_without_touching_outbox() {
    let plan = plan();
    let (mut device, _effects) = arrived(&plan);
    let sends: Vec<_> = device.alive.copy.as_ref().unwrap().sends().iter().map(|sent| sent.id).collect();
    assert_eq!(sends.len(), 1);
    let told = device.after_step_standalone();
    assert_eq!(told, sends);
    assert!(device.alive.copy.as_ref().unwrap().sends().is_empty());
    assert!(device.disk.outbox.unsaid().is_empty());
}

#[test]
fn held_exposures_still_count_toward_unsaid_count() {
    use nux_machine::{ASSIGNED, EXPERIMENTS, EXPOSED, Event, EventKind, Side, View, step};
    use primer_plan::{Builder, EntryId, Place, Plan, Presentation, Provides};

    let mut b = Builder::new("app", "after-step-held", 1);
    let text = b.text();
    let number = b.number();
    let maybe_text = b.optional(text);
    let maybe_number = b.optional(number);
    let variant = b.enumeration(&["calm", "sleep"]);
    let answer = b.optional(variant);
    let assigned = b.declare_source(
        ASSIGNED,
        &[("name", text), ("split", maybe_text), ("holdout", maybe_number)],
        Place::Server,
        answer,
    );
    b.answered_by_library(assigned, EXPERIMENTS);
    let _headline = b.read("headline", assigned, 3, |e| {
        e.text("headline").none().none();
    });
    let exposed = b.declare_told(EXPOSED, &[("name", text)], Place::Server);
    b.answered_by_library(exposed, EXPERIMENTS);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.text("headline").send(exposed, 1);
        e.go(route, false);
    });
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([(ASSIGNED, Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();

    let fresh = Record::new(&plan, RecordId(1)).unwrap();
    let known = fresh.known().clone();
    let began = step(
        &plan,
        fresh,
        View::default(),
        Event {
            now: Moment(1),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start { entry: EntryId(0), fields: Vec::new() },
        },
    );
    assert!(began.record.sends().is_empty(), "exposure is held, not yet in sends");

    let mut device = Device::new(known, Counts::new(&plan), Marks::new(&plan));
    device.alive.copy = Some(began.record);
    for said in core::iter::repeat_n(opened(), 64) {
        device.disk.outbox.owe(said, false);
    }
    assert_eq!(device.after_step(&[], None, Moment(2)), Vec::new());
    assert_eq!(device.unsaid_count(), 65);
}
