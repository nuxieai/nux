//! A start on the device, on devices built by hand: no harness and no
//! server. The name of the record it makes, the copy it then holds, a start
//! that did nothing dropped, and, after a later join, a device reading its
//! own copy sees unsaved state at its starting value.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::Device;
use nux_conversation::Said;
use nux_machine::{Held, Counts, Ending, Environment, Event, EventKind, Known, KnownFact, KnownItem, Marks, Moment, Offered, Record, RecordId, Side, Trigger, View, begin, step};
use primer_plan::{Builder, EntryId, Place, Plan, Presentation, Provides, RowId, SlotId, Value};

/// A plan with one screen `main` and two numbers, `kept` (0), marked
/// `persist`, and `loose` (0), not saved. Entry 0, on the client's "go",
/// is `do show`, which presents `main`; entry 1, on the client's "idle",
/// is `do nothing`, which changes nothing.
struct Built {
    plan: Plan,
    kept: SlotId,
    loose: SlotId,
}

fn built() -> Built {
    let mut b = Builder::new("app", "start", 1);
    let number = b.number();
    let kept = b.slot("kept", number, |e| {
        e.number(0.0);
    });
    b.slot_saved(kept);
    let loose = b.slot("loose", number, |e| {
        e.number(0.0);
    });
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    let go = b.entry(show, &[]);
    b.entry_on_event(go, Place::Client, "go");
    let idle = b.entry(nothing, &[]);
    b.entry_on_event(idle, Place::Client, "idle");
    Built {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        kept,
        loose,
    }
}

const SHOW: EntryId = EntryId(0);
const NOTHING: EntryId = EntryId(1);

fn known(plan: &Plan) -> Known {
    Known::start(plan.tables()).unwrap_or_else(|| Record::new(plan, RecordId(1)).unwrap().known().clone())
}

fn device(plan: &Plan) -> Device {
    Device::new(known(plan), Counts::new(plan), Marks::new(plan))
}

/// Record `id`, started on the device from `entry` at 1.
fn started(plan: &Plan, id: RecordId, entry: EntryId) -> Record {
    let record = Record::new(plan, id).unwrap();
    let start = Event {
        now: Moment(1),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind: EventKind::Start { entry, fields: vec![] },
    };
    step(plan, record, View::default(), start).record
}

fn unsaid_start(id: RecordId) -> Said {
    Said::Start { entry: SHOW, fields: Vec::new(), unsaid: false, at: Moment(1), id }
}

#[test]
fn a_device_that_knows_of_no_record_names_its_start_as_the_host_says() {
    let b = built();
    assert_eq!(device(&b.plan).start_id(RecordId(7)), RecordId(7));
}

#[test]
fn a_start_is_named_after_the_latest_record_the_device_knows_of() {
    let b = built();
    let mut device = device(&b.plan);
    device.disk.heard_of = Some(RecordId(4));
    assert_eq!(device.start_id(RecordId(1)), RecordId(5), "the latest record the server told it of");
    device.alive.copy = Some(started(&b.plan, RecordId(6), SHOW));
    assert_eq!(device.start_id(RecordId(1)), RecordId(7), "its own copy");
    device.disk.ended = Some((RecordId(8), 0));
    assert_eq!(device.start_id(RecordId(1)), RecordId(9), "the record it last ended");
    device.disk.outbox.owe(unsaid_start(RecordId(10)), false);
    assert_eq!(device.start_id(RecordId(1)), RecordId(11), "a start it has not said");
    // An older name anywhere does not bring the name down.
    device.disk.heard_of = Some(RecordId(2));
    assert_eq!(device.start_id(RecordId(1)), RecordId(11));
}

/// A kill throws the copy away and keeps what was said and not yet taken
/// (`OnDisk`): a start, then the ending of the record it started. A start
/// after it is named after that record, not as the record itself, which
/// the server, once it hears it end, drops a start of.
#[test]
fn a_record_said_and_not_yet_taken_names_the_next_start_after_it() {
    let b = built();
    let mut device = device(&b.plan);
    device.disk.heard_of = Some(RecordId(4));
    device.disk.outbox.owe(unsaid_start(RecordId(5)), false);
    let said = device.disk.outbox.next_to_say().unwrap();
    device.disk.outbox.number(&said);
    assert!(device.disk.outbox.unsaid().is_empty());
    assert_eq!(device.start_id(RecordId(1)), RecordId(6), "a start said and not taken");
    device.disk.outbox.owe(Said::Ending(started(&b.plan, RecordId(6), SHOW)), false);
    let said = device.disk.outbox.next_to_say().unwrap();
    device.disk.outbox.number(&said);
    assert_eq!(device.start_id(RecordId(1)), RecordId(7), "an ending said and not taken");
}

#[test]
fn a_copy_no_entry_has_started_names_nothing() {
    let b = built();
    let mut device = device(&b.plan);
    device.alive.copy = Some(Record::new(&b.plan, RecordId(6)).unwrap());
    assert_eq!(device.start_id(RecordId(1)), RecordId(1));
}

#[test]
fn a_start_holds_its_record_and_a_joined_one_is_a_copy_the_server_gave() {
    let b = built();
    let environment = Environment { dark: true, ..Environment::default() };
    let record = started(&b.plan, RecordId(3), SHOW);
    let mut made = device(&b.plan);
    made.disk.told = Some((RecordId(1), 0));
    made.start(record.clone(), false, environment.clone());
    assert_eq!(made.alive.copy.as_ref(), Some(&record));
    assert_eq!(made.alive.view, View { environment: environment.clone(), ..View::default() });
    assert_eq!(made.disk.told, None, "a record it made is no copy the server gave");
    let mut joined = device(&b.plan);
    joined.start(record.clone(), true, environment);
    assert_eq!(joined.disk.told, Some((record.id(), record.generation())));
}

#[test]
fn a_start_that_did_nothing_is_dropped_and_what_the_device_held_is_held_again() {
    let b = built();
    let mut device = device(&b.plan);
    let earlier = Record::new(&b.plan, RecordId(2)).unwrap();
    device.alive.copy = Some(earlier);
    device.alive.view.environment.dark = true;
    device.disk.told = Some((RecordId(2), 0));
    let before = device.clone();
    let held = device.before_start();
    let record = started(&b.plan, RecordId(3), NOTHING);
    assert_eq!(record.ended(), Some(Ending::Unstarted));
    device.start(record, false, Environment::default());
    assert_eq!(device.drop_unstarted(held), Some(RecordId(3)));
    assert_eq!(device, before);
}

#[test]
fn a_start_that_did_something_is_not_dropped() {
    let b = built();
    let mut device = device(&b.plan);
    let before = device.before_start();
    let record = started(&b.plan, RecordId(3), SHOW);
    assert_eq!(record.ended(), None);
    device.start(record, false, Environment::default());
    let after = device.clone();
    assert_eq!(device.drop_unstarted(before), None);
    assert_eq!(device, after);
}

/// After a later join, a device reading its own copy sees unsaved state at
/// its starting value: the server's record holds `kept` and `loose` at 5,
/// her phone joins it, and the copy it holds has `kept`, which is saved, at
/// 5 and `loose` at 0.
#[test]
fn after_a_later_join_the_device_reads_unsaved_state_at_its_starting_value() {
    let b = built();
    let five = Value::number(5.0).unwrap();
    // She is on her phone with nothing else showing, so `show` may run.
    let mut k = known(&b.plan);
    for fact in [KnownFact::Here, KnownFact::Clear] {
        k.learn(KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(1), became_true: Some(Moment(1)) });
    }
    let (forwarded, counts, _) = Record::forwarded(&b.plan, &Counts::new(&b.plan), RecordId(1), &k, &Held::default(), SHOW, vec![], false, Moment(1)).unwrap();
    let mut saved = forwarded.save();
    saved.slots[b.kept.index()] = five.clone();
    saved.slots[b.loose.index()] = five.clone();
    let mut server = Record::load(&b.plan, saved).unwrap();
    assert_eq!(server.slot(b.loose), Some(&five));
    let offered = Offered { record: server.give(&b.plan).unwrap(), ended_here: false, given: Vec::new() };
    let trigger = Trigger::Event { name: "go".to_owned(), fields: vec![] };
    let begun = begin(&b.plan, &counts, &k, &Held::default(), SHOW, &trigger, Side::Client, Moment(10), RecordId(2), Some(&offered)).unwrap();
    assert!(begun.joined);
    let mut device = device(&b.plan);
    device.start(begun.record, true, Environment::default());
    let copy = device.alive.copy.as_ref().unwrap();
    assert_eq!(copy.id(), RecordId(1));
    assert_eq!(copy.slot(b.kept), Some(&five));
    assert_eq!(copy.slot(b.loose), Some(&Value::number(0.0).unwrap()));
}
