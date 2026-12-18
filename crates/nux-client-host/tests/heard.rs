//! What each of the server's answers does to the device, on devices built
//! by hand: no harness and no server. The record she has, heard with every
//! answer; the answer before it runs anything, which lets a copy that is
//! not current go, and keeps the held answers its next start begins with;
//! what a device that asked says first; and the telling of an open app,
//! which changes nothing but the record heard of.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::Device;
use nux_conversation::{Answer, ItemTaken, Said};
use nux_machine::{
    Counts, Effect, Environment, Held, HeldAnswer, Known, KnownFact, KnownItem, Marks, Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{Builder, EntryId, Place, Plan, Presentation, Provides, ReadId, Value};

/// A plan whose one entry does nothing.
fn plan() -> Plan {
    let mut b = Builder::new("app", "heard", 1);
    let ping = b.action("ping", &[], &[], |_| {});
    b.entry(ping, &[]);
    nux_machine::load_plan(b.finish(), &Provides::nothing()).unwrap()
}

fn known(plan: &Plan) -> Known {
    Known::start(plan.tables()).unwrap_or_else(|| Record::new(plan, RecordId(1)).unwrap().known().clone())
}

fn device(plan: &Plan) -> Device {
    Device::new(known(plan), Counts::new(plan), Marks::new(plan))
}

fn word(open: bool, closed: Option<Moment>) -> Said {
    Said::Word { open: Some(open), here: None, clear: None, closed }
}

fn start() -> Said {
    Said::Start { entry: EntryId(0), fields: Vec::new(), unsaid: false, at: Moment(1), id: RecordId(1) }
}

fn opened() -> Said {
    Said::Opened { id: RecordId(1), generation: 0 }
}

fn answer(current: bool) -> Answer {
    Answer { current, heard: None, elsewhere: false, has: None, held: Held::default() }
}

fn unsaid(device: &Device) -> Vec<Said> {
    device.disk.outbox.unsaid().iter().cloned().collect()
}

#[test]
fn a_device_keeps_the_latest_record_it_has_heard_of() {
    let plan = plan();
    let mut device = device(&plan);
    device.hears_of(None);
    assert_eq!(device.disk.heard_of, None);
    device.hears_of(Some(RecordId(3)));
    assert_eq!(device.disk.heard_of, Some(RecordId(3)));
    device.hears_of(Some(RecordId(2)));
    device.hears_of(None);
    assert_eq!(device.disk.heard_of, Some(RecordId(3)), "an older record or none does not bring it down");
}

#[test]
fn a_device_does_not_ask_first_while_a_start_it_made_is_unsaid() {
    let plan = plan();
    let mut device = device(&plan);
    assert!(device.asks_first());
    device.disk.outbox.owe(opened(), false);
    assert!(device.asks_first());
    device.disk.outbox.owe(start(), false);
    assert!(!device.asks_first());
}

/// A start said and not yet taken (its post failed, or a kill came before
/// the answer) still holds the ask back: the server may not have it, and
/// an answer that the copy is not current would throw away a copy the
/// server never heard of. Once the server takes it, the device asks.
#[test]
fn a_device_does_not_ask_first_while_a_start_it_said_is_not_taken() {
    let plan = plan();
    let mut device = device(&plan);
    device.disk.outbox.owe(start(), false);
    let said = device.disk.outbox.next_to_say().unwrap();
    let number = device.disk.outbox.number(&said);
    assert!(device.disk.outbox.unsaid().is_empty());
    assert!(!device.asks_first());
    device.disk.outbox.answered(ItemTaken { taken: number });
    assert!(device.asks_first());
}

#[test]
fn a_current_copy_stays_through_the_answer() {
    let plan = plan();
    let mut device = device(&plan);
    device.alive.copy = Some(Record::new(&plan, RecordId(1)).unwrap());
    device.disk.outbox.owe(opened(), false);
    let before = device.clone();
    assert!(!device.answer(plan.tables(), answer(true), Environment::default()));
    assert_eq!(device, before);
}

#[test]
fn a_copy_the_answer_says_is_not_current_closes() {
    let plan = plan();
    let mut device = device(&plan);
    device.alive.copy = Some(Record::new(&plan, RecordId(1)).unwrap());
    for said in [opened(), word(false, Some(Moment(4)))] {
        device.disk.outbox.owe(said, false);
    }
    let environment = Environment { dark: true, ..Environment::default() };
    assert!(device.answer(plan.tables(), answer(false), environment.clone()));
    assert_eq!(device.alive.copy, None);
    assert_eq!(unsaid(&device), vec![word(false, Some(Moment(4)))]);
    assert_eq!(device.alive.view, View { environment: environment.clone(), ..View::default() });
    // With no copy there is nothing to close.
    assert!(!device.answer(plan.tables(), answer(false), environment));
}

#[test]
fn a_device_that_asked_says_first_that_its_app_is_open() {
    let plan = plan();
    let mut device = device(&plan);
    device.disk.closed_at = Some(Moment(4));
    device.disk.outbox.owe(opened(), false);
    device.asked(true);
    assert_eq!(unsaid(&device), vec![word(true, None), opened()]);
}

#[test]
fn a_closed_app_that_asked_says_first_that_it_is_closed_and_when() {
    let plan = plan();
    let mut device = device(&plan);
    device.disk.closed_at = Some(Moment(4));
    device.disk.outbox.owe(opened(), false);
    device.asked(false);
    assert_eq!(unsaid(&device), vec![word(false, Some(Moment(4))), opened()]);
}

/// What the server tells an open app at once is the offer, which
/// `Device::takes` decides, beside the record she has: nothing else of the
/// device changes.
#[test]
fn the_telling_of_an_open_app_changes_only_the_record_heard_of() {
    let plan = plan();
    let mut device = device(&plan);
    device.disk.outbox.owe(opened(), false);
    let mut before = device.clone();
    device.hears_of(Some(RecordId(2)));
    before.disk.heard_of = Some(RecordId(2));
    assert_eq!(device, before);
}

// The held answers an answer carries: what the device keeps of them, and
// the start that begins with them.

/// A plan whose start reads `pro`, a read of the server's source
/// `access(name) -> boolean` that the server makes ahead of time. Entry 0,
/// on the client's "go", does `look`: `seen = pro`, then goes to Main.
/// `seen` (`boolean?`, none) is the plan's one slot.
fn reads_pro() -> (Plan, ReadId) {
    let mut b = Builder::new("app", "held", 1);
    let boolean = b.boolean();
    let text = b.text();
    let maybe = b.optional(boolean);
    let seen = b.slot("seen", maybe, |e| {
        e.none();
    });
    let access = b.declare_source("access", &[("name", text)], Place::Server, boolean);
    let pro = b.read("pro", access, 1, |e| {
        e.text("pro");
    });
    b.prepare(pro);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let look = b.action("look", &[], &[seen], |e| {
        e.read_value(pro).store(seen).go(route, false);
    });
    let go = b.entry(look, &[]);
    b.entry_on_event(go, Place::Client, "go");
    let provides = Provides::nothing().performing([("access", Place::Server)]);
    (nux_machine::load_plan(b.finish(), &provides).unwrap(), pro)
}

/// An answer to a device that asked, with no copy current, holding `held`.
fn holding(held: Held) -> Answer {
    Answer { current: false, heard: None, elsewhere: false, has: None, held }
}

/// `pro` held as `value`.
fn pro_is(pro: ReadId, value: bool) -> Held {
    Held { answers: vec![HeldAnswer { read: pro, value: Value::Bool(value) }] }
}

/// What a start knows: the plan's start, with her here and nothing in the
/// way.
fn here(plan: &Plan) -> Known {
    let mut known = known(plan);
    for fact in [KnownFact::Here, KnownFact::Clear] {
        known.learn(KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(0), became_true: Some(Moment(0)) });
    }
    known
}

/// The device starts entry 0 as a host makes a start: `begin` handed what
/// the device holds ([`Device::held`]), then the start stepped. What
/// `seen` holds after it, and how many reads it asked.
fn started(plan: &Plan, device: &Device) -> (Value, usize) {
    let go = Trigger::Event { name: "go".to_owned(), fields: vec![] };
    let begun = begin(plan, &device.disk.counts, &here(plan), device.held(), EntryId(0), &go, Side::Client, Moment(5), RecordId(3), None).unwrap();
    let result = step(plan, begun.record, View::default(), begun.event);
    let asks = result.effects.iter().filter(|effect| matches!(effect, Effect::Call { awaited: true, .. })).count();
    (result.record.state().slots()[0].clone(), asks)
}

/// Oracle: the value the answer held, read by the start's own action, and
/// no ask for it.
#[test]
fn a_device_that_heard_held_answers_starts_with_them() {
    let (plan, pro) = reads_pro();
    let mut device = device(&plan);
    device.answer(plan.tables(), holding(pro_is(pro, true)), Environment::default());
    assert_eq!(device.held(), &pro_is(pro, true));
    assert_eq!(started(&plan, &device), (Value::some(Value::Bool(true)), 0));
}

/// A later answer replaces what the device held, whole.
#[test]
fn a_later_answer_replaces_them() {
    let (plan, pro) = reads_pro();
    let mut device = device(&plan);
    device.answer(plan.tables(), holding(pro_is(pro, true)), Environment::default());
    device.answer(plan.tables(), holding(pro_is(pro, false)), Environment::default());
    assert_eq!(device.held(), &pro_is(pro, false));
    assert_eq!(started(&plan, &device), (Value::some(Value::Bool(false)), 0));
}

/// An answer that holds none leaves the device holding none: the start
/// reads nothing for `pro` and asks it.
#[test]
fn an_answer_with_none_clears_them() {
    let (plan, pro) = reads_pro();
    let mut device = device(&plan);
    device.answer(plan.tables(), holding(pro_is(pro, true)), Environment::default());
    device.answer(plan.tables(), holding(Held::default()), Environment::default());
    assert_eq!(device.held(), &Held::default());
    assert_eq!(started(&plan, &device), (Value::None, 1));
}

/// A device that never asked holds nothing, and its start asks, as before.
#[test]
fn a_device_that_never_asked_starts_holding_nothing() {
    let (plan, _) = reads_pro();
    let device = device(&plan);
    assert_eq!(device.held(), &Held::default());
    assert_eq!(started(&plan, &device), (Value::None, 1));
}
