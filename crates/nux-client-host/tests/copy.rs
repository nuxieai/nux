//! A copy comes and goes, on devices built by hand: no harness and no
//! server. Whether an offered copy is taken, and each refusal; whether one
//! that arrived is kept, for each of the three reasons and for none; and
//! each of the three ways a copy is let go.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_client_host::{Device, LetGo};
use nux_conversation::Said;
use nux_machine::{Counts, Environment, Event, EventKind, GivenValue, Known, KnownFact, KnownItem, Marks, Moment, Record, RecordId, Side, TaskState, View, step};
use primer_plan::{Builder, EntryId, Plan, Presentation, Provides, SlotId, TaskSchedule, Value};

/// A plan with one screen `main`. `show` presents it, so it needs her
/// phone; `nothing` does nothing. Entry 0 is `do show within 1s`, entry 1
/// `do nothing`. The task `t` (when true, after 10) runs `show`, so on the
/// server it comes due and waits for a phone. The program needs the
/// server.
fn plan() -> Plan {
    let mut b = Builder::new("app", "copy", 1);
    b.needs_server(true);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    let owing = b.entry(show, &[]);
    b.entry_within(owing, 1_000);
    b.entry(nothing, &[]);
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

const OWING: EntryId = EntryId(0);
const NOTHING: EntryId = EntryId(1);

fn known(plan: &Plan) -> Known {
    Known::start(plan.tables()).unwrap_or_else(|| Record::new(plan, RecordId(1)).unwrap().known().clone())
}

fn device(plan: &Plan) -> Device {
    Device::new(known(plan), Counts::new(plan), Marks::new(plan))
}

fn event(plan: &Plan, record: &Record, now: i64, side: Side, kind: EventKind) -> Event {
    Event {
        now: Moment(now),
        side,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    }
}

/// The server's record of `entry`, started on the server at 0: `do show`
/// is owed, since the server never runs what needs a phone, and the task
/// is armed.
fn started(plan: &Plan, entry: EntryId) -> Record {
    let record = Record::new(plan, RecordId(1)).unwrap();
    let start = event(plan, &record, 0, Side::Server, EventKind::Start { entry, fields: vec![] });
    step(plan, record, View::default(), start).record
}

/// The same, woken on the server at 10: the task came due and waits for a
/// phone.
fn due(plan: &Plan, entry: EntryId) -> Record {
    let record = started(plan, entry);
    let wake = event(plan, &record, 10, Side::Server, EventKind::Wake);
    let due = step(plan, record, View::default(), wake).record;
    assert!(matches!(due.tasks()[0].state, TaskState::Due { .. }), "{:?}", due.tasks());
    due
}

/// `here` and `clear`, both true since `now`, as a phone holds them of its
/// own.
fn here_and_clear(now: i64) -> Vec<KnownItem> {
    let fact = |fact| KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(now), became_true: Some(Moment(now)) };
    vec![fact(KnownFact::Here), fact(KnownFact::Clear)]
}

/// The device takes a copy of `offer` at `now`: it arrives carrying
/// `items`, the host steps the `arrive`, and the device decides whether it
/// keeps it.
fn take(plan: &Plan, device: &mut Device, mut offer: Record, items: Vec<KnownItem>, now: i64) -> bool {
    let copy = offer.give(plan).unwrap();
    let (arrive, before) = device.arrive(plan, copy, items, Vec::new(), Environment::default(), Moment(now));
    let held = device.alive.copy.take().unwrap();
    let stepped = step(plan, held, device.alive.view.clone(), arrive);
    device.alive.copy = Some(stepped.record);
    device.alive.view = stepped.view;
    device.keeps(before, Moment(now))
}

#[test]
fn a_device_takes_an_offer_in_time() {
    let plan = plan();
    let offer = started(&plan, OWING);
    assert!(device(&plan).takes(plan.tables(), &offer, Moment(5)));
}

#[test]
fn a_device_with_a_copy_takes_no_other() {
    let plan = plan();
    let offer = started(&plan, OWING);
    let mut device = device(&plan);
    device.alive.copy = Some(Record::new(&plan, RecordId(2)).unwrap());
    assert!(!device.takes(plan.tables(), &offer, Moment(5)));
}

#[test]
fn a_device_does_not_take_a_client_experience_it_ended_again() {
    let plan = plan();
    let offer = started(&plan, OWING);
    let mut device = device(&plan);
    device.disk.ended = Some((offer.id(), offer.generation()));
    assert!(!device.takes(plan.tables(), &offer, Moment(5)));
}

#[test]
fn a_device_does_not_take_an_offer_too_late_to_open() {
    let plan = plan();
    let offer = started(&plan, OWING);
    assert!(!offer.tasks().iter().any(|task| matches!(task.state, TaskState::Due { .. })));
    let device = device(&plan);
    assert!(device.takes(plan.tables(), &offer, Moment(999)));
    assert!(!device.takes(plan.tables(), &offer, Moment(1_000)), "the deadline has come");
}

#[test]
fn a_device_takes_an_offer_too_late_to_open_for_a_task_that_is_due() {
    let plan = plan();
    let offer = due(&plan, OWING);
    assert!(!offer.owed().is_empty());
    assert!(device(&plan).takes(plan.tables(), &offer, Moment(1_000)));
}

#[test]
fn an_arriving_copy_is_held_as_the_copy_the_server_last_gave() {
    let plan = plan();
    let mut offer = started(&plan, OWING);
    let copy = offer.give(&plan).unwrap();
    let mut device = device(&plan);
    let (arrive, _) = device.arrive(&plan, copy.clone(), here_and_clear(5), Vec::new(), Environment::default(), Moment(5));
    assert_eq!(device.alive.copy.as_ref(), Some(&copy));
    assert_eq!(device.disk.told, Some((copy.id(), copy.generation())));
    assert_eq!(device.alive.view, View::default());
    assert_eq!(arrive, event(&plan, &copy, 5, Side::Client, EventKind::Arrive { items: here_and_clear(5), given: Vec::new() }));
}

/// The values the server gave beside a copy go into its `arrive` as they
/// were given, for the step to lay on it: the device keeps none of them
/// itself.
///
/// Oracle: the build plan's 2.5, the copy's first step lays the `persist`
/// values on it.
#[test]
fn an_arriving_copy_carries_the_values_given_beside_it() {
    let plan = plan();
    let mut offer = started(&plan, OWING);
    let copy = offer.give(&plan).unwrap();
    let given = vec![GivenValue { slot: SlotId(0), value: Value::Bool(true), changed: Moment(3) }];
    let mut device = device(&plan);
    let (arrive, _) = device.arrive(&plan, copy.clone(), here_and_clear(5), given.clone(), Environment::default(), Moment(5));
    assert_eq!(device.alive.copy.as_ref(), Some(&copy));
    assert_eq!(arrive, event(&plan, &copy, 5, Side::Client, EventKind::Arrive { items: here_and_clear(5), given }));
}

#[test]
fn a_copy_whose_owed_do_ran_on_arrival_is_kept() {
    let plan = plan();
    let mut device = device(&plan);
    assert!(take(&plan, &mut device, started(&plan, OWING), here_and_clear(5), 5));
    let copy = device.alive.copy.as_ref().unwrap();
    assert!(copy.owed().is_empty() && !copy.tasks().iter().any(|task| matches!(task.state, TaskState::Due { .. })));
}

#[test]
fn a_copy_whose_task_fired_on_arrival_is_kept() {
    let plan = plan();
    let mut device = device(&plan);
    let offer = due(&plan, NOTHING);
    assert!(offer.owed().is_empty());
    assert!(take(&plan, &mut device, offer, here_and_clear(20), 20));
    let copy = device.alive.copy.as_ref().unwrap();
    assert_eq!(copy.tasks()[0].fired, Some(Moment(20)));
    assert!(!matches!(copy.tasks()[0].state, TaskState::Due { .. }));
}

#[test]
fn a_copy_with_a_task_due_is_kept() {
    let plan = plan();
    let mut device = device(&plan);
    // She is not there, so nothing runs on it: the task waits, due.
    assert!(take(&plan, &mut device, due(&plan, NOTHING), Vec::new(), 20));
    let copy = device.alive.copy.as_ref().unwrap();
    assert!(matches!(copy.tasks()[0].state, TaskState::Due { .. }), "{:?}", copy.tasks());
    assert_eq!(copy.tasks()[0].fired, None);
}

#[test]
fn a_copy_nothing_ran_on_and_nothing_waits_on_is_let_go_unsaid() {
    let plan = plan();
    let mut device = device(&plan);
    let offer = started(&plan, NOTHING);
    assert!(offer.owed().is_empty());
    assert!(!take(&plan, &mut device, offer, here_and_clear(5), 5));
    assert_eq!(device.alive.copy, None);
    assert!(device.disk.outbox.unsaid().is_empty());
    assert_eq!(device.disk.ended, None);
}

/// A device holding a copy of record 1 at `generation`, with something of
/// every kind unsaid and what it learned while closed kept.
fn holding(plan: &Plan, generation: u32) -> Device {
    let mut saved = started(plan, OWING).save();
    saved.generation = generation;
    let copy = Record::load(plan, saved).unwrap();
    let mut device = device(plan);
    device.alive.copy = Some(copy.clone());
    device.alive.closed_learned = Some((known(plan), Vec::new()));
    device.alive.view.environment.dark = true;
    let told = Said::Told(here_and_clear(1).remove(0));
    let word = Said::Word { open: Some(false), here: None, clear: None, closed: Some(Moment(1)) };
    for said in [Said::Opened { id: copy.id(), generation }, word, told, Said::Ending(copy)] {
        device.disk.outbox.owe(said, false);
    }
    device
}

fn unsaid(device: &Device) -> Vec<Said> {
    device.disk.outbox.unsaid().iter().cloned().collect()
}

#[test]
fn a_copy_its_take_kept_nothing_of_is_let_go_and_nothing_else_changes() {
    let plan = plan();
    let mut device = holding(&plan, 0);
    let before = device.clone();
    assert!(device.lets_go(LetGo::KeptNothing));
    assert_eq!(device.alive.copy, None);
    device.alive.copy = before.alive.copy.clone();
    assert_eq!(device, before);
    let mut empty = self::device(&plan);
    assert!(!empty.lets_go(LetGo::KeptNothing));
}

#[test]
fn a_copy_the_server_says_is_not_current_goes_with_what_came_of_it() {
    let plan = plan();
    let mut device = holding(&plan, 0);
    let environment = Environment { platform_controls: true, ..Environment::default() };
    assert!(device.lets_go(LetGo::NotCurrent { environment: environment.clone(), tables: plan.tables() }));
    assert_eq!(device.alive.copy, None);
    // The app's word and the next time it worked out are the device's.
    assert!(unsaid(&device).iter().all(|said| matches!(said, Said::Word { .. } | Said::Told(_))), "{:?}", unsaid(&device));
    assert_eq!(unsaid(&device).len(), 2);
    assert_eq!(device.alive.closed_learned, None);
    assert_eq!(device.alive.view, View { environment, ..View::default() });
    assert_eq!(device.disk.ended, None);
}

#[test]
fn a_device_with_no_copy_the_server_says_is_not_current_keeps_everything() {
    let plan = plan();
    let mut device = holding(&plan, 0);
    device.alive.copy = None;
    let before = device.clone();
    assert!(!device.lets_go(LetGo::NotCurrent { environment: Environment::default(), tables: plan.tables() }));
    assert_eq!(device, before);
}

#[test]
fn a_copy_whose_ending_is_heard_is_let_go_and_remembered_as_ended() {
    let plan = plan();
    let mut device = holding(&plan, 0);
    let copy = device.alive.copy.clone().unwrap();
    let said = unsaid(&device);
    assert!(device.lets_go(LetGo::EndingHeard { id: copy.id(), generation: copy.generation() }));
    assert_eq!(device.alive.copy, None);
    assert_eq!(device.disk.ended, Some((copy.id(), copy.generation())));
    assert_eq!(unsaid(&device), said, "what it has still to say is not touched");
}

#[test]
fn an_older_ending_said_again_leaves_a_newer_copy() {
    let plan = plan();
    let mut device = holding(&plan, 1);
    let copy = device.alive.copy.clone().unwrap();
    assert_eq!(copy.generation(), 1);
    assert!(!device.lets_go(LetGo::EndingHeard { id: copy.id(), generation: 0 }));
    assert_eq!(device.alive.copy.as_ref(), Some(&copy));
    assert_eq!(device.disk.ended, Some((copy.id(), 0)));
    // Nor does another record's ending of the same generation.
    assert!(!device.lets_go(LetGo::EndingHeard { id: RecordId(9), generation: 1 }));
    assert_eq!(device.alive.copy.as_ref(), Some(&copy));
}
