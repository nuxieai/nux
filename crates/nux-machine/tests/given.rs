//! Values a copy is given (section 4, step 2; section 6, a join): an
//! `arrive` may carry saved slots' values as the server has them, each with
//! the moment it changed. They are laid on the copy before anything owed or
//! due is judged, and a task they switch on is armed from that moment, so a
//! timer counts from the tap on the device that saved it. Only a task whose
//! `when` holds right after they are laid is armed so; one whose `when`
//! first holds later in the step, for any reason, arms from the step's
//! `now`. Each test builds its plan by hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Cause, Counts, Effect, Event, EventKind, GivenValue, Held, HeldAnswer, Known, KnownFact, KnownItem, Moment,
    Offered, Record, RecordId, Side, StepResult, TaskState, Trigger, View, begin, step,
};
use primer_plan::limits::{MAX_EFFECTS, MAX_EVENT_SIZE, MAX_VALUE_SIZE};
use primer_plan::{FactId, Mode};
use primer_plan::{Builder, EntryId, Place, Plan, Provides, ReadId, SlotId, TaskId, TaskSchedule, Value};

const HOUR: i64 = 3_600_000;
const LONG: i64 = 1_000_000_000;
const EIGHT: i64 = 8 * HOUR;
const NINE: i64 = 9 * HOUR;
const HALF: i64 = HOUR / 2;

/// Entry 0 runs `idle`; entry 1 runs `arm`, which sets `remind`.
const IDLE: EntryId = EntryId(0);
const ARM: EntryId = EntryId(1);
/// `when remind`, after an hour, runs `send`, which tells `ping`.
const REMIND: TaskId = TaskId(0);
/// `when soon`, a derive that is `remind`, after two hours, runs `idle`.
const SOON: TaskId = TaskId(1);
/// `when here`, after an hour, runs `idle`.
const HERE: TaskId = TaskId(2);

/// The plan: the boolean slot `remind` (false), saved as she goes; the
/// number slot `note` (0), not saved; the derive `soon`, which is
/// `remind`; the told send `ping(v)`, made on the server. The tasks
/// [`REMIND`], [`SOON`], [`HERE`], `open`, always armed and due only after
/// a long time, so a record stays open, and `reset`, `when remind`, which
/// after three hours runs `unarm`, setting `remind` false. The program
/// needs the server.
struct Built {
    plan: Plan,
    remind: SlotId,
    note: SlotId,
}

fn built() -> Built {
    let mut b = Builder::new("app", "given", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let number = b.number();
    let remind = b.slot("remind", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(remind);
    let note = b.slot("note", number, |e| {
        e.number(0.0);
    });
    let soon = b.derive("soon", boolean, |e| {
        e.slot(remind);
    });
    let ping = b.declare_told("ping", &[("v", number)], Place::Server);
    let send = b.action("send", &[], &[], |e| {
        e.number(1.0).send(ping, 1);
    });
    let idle = b.action("idle", &[], &[], |_| {});
    let arm = b.action("arm", &[], &[remind], |e| {
        e.boolean(true).store(remind);
    });
    let unarm = b.action("unarm", &[], &[remind], |e| {
        e.boolean(false).store(remind);
    });
    b.entry(idle, &[]);
    b.entry(arm, &[]);
    b.task("remind", |e| {
        e.slot(remind);
    }, TaskSchedule::After(HOUR), send);
    b.task("soon", |e| {
        e.derive(soon);
    }, TaskSchedule::After(2 * HOUR), idle);
    b.task("here", |e| {
        e.here_fact();
    }, TaskSchedule::After(HOUR), idle);
    b.task("open", |e| {
        e.boolean(true);
    }, TaskSchedule::After(LONG), idle);
    b.task("reset", |e| {
        e.slot(remind);
    }, TaskSchedule::After(3 * HOUR), unarm);
    Built {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        remind,
        note,
    }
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

/// Step, and check the effects stay inside `MAX_EFFECTS` and the record
/// loads again as itself.
fn deliver(plan: &Plan, record: &Record, now: i64, side: Side, kind: EventKind) -> StepResult {
    let result = step(plan, record.clone(), View::default(), event(plan, record, now, side, kind));
    assert!(result.effects.len() <= MAX_EFFECTS as usize, "{} effects", result.effects.len());
    assert_eq!(Record::load(plan, result.record.save()).as_ref().ok(), Some(&result.record), "{:?}", result.record.save());
    result
}

/// The server's record of `entry`, started at 08:00, and the copy it gives
/// out then: the record as it stood at the opening.
fn opened(b: &Built, entry: EntryId) -> Record {
    let record = Record::new(&b.plan, RecordId(3)).unwrap();
    let mut server = deliver(&b.plan, &record, EIGHT, Side::Server, EventKind::Start { entry, fields: vec![] }).record;
    server.give(&b.plan).unwrap()
}

fn given(slot: SlotId, value: Value, changed: i64) -> GivenValue {
    GivenValue {
        slot,
        value,
        changed: Moment(changed),
    }
}

fn here(now: i64) -> KnownItem {
    KnownItem::Fact {
        fact: KnownFact::Here,
        value: Value::Bool(true),
        changed: Moment(now),
        became_true: Some(Moment(now)),
    }
}

/// `clear` true since `now`: nothing covers the screen, so an action that
/// needs her phone can run with nothing presented.
fn clear(now: i64) -> KnownItem {
    KnownItem::Fact {
        fact: KnownFact::Clear,
        value: Value::Bool(true),
        changed: Moment(now),
        became_true: Some(Moment(now)),
    }
}

/// The copy's first step on a client: an `arrive` at `now` with `items`
/// and the values given.
fn arrive(b: &Built, copy: &Record, now: i64, items: Vec<KnownItem>, values: Vec<GivenValue>) -> StepResult {
    deliver(&b.plan, copy, now, Side::Client, EventKind::Arrive { items, given: values })
}

fn armed(record: &Record, task: TaskId) -> Option<Moment> {
    match record.task(task).unwrap().state {
        TaskState::Armed { at, .. } => Some(at),
        _ => None,
    }
}

/// Test 1. Her phone saved `remind = true` at 09:00; the iPad's copy, as it
/// stood at the opening, has it false, and arrives at 09:30. Oracle: the
/// coordinator's ruling following Levi's H (DECISIONS-settled 1267), a
/// timer counts from the tap: `remind` arms from 09:00 and asks to wake at
/// 10:00, an hour after the tap, by hand. A task reading it through a derive
/// arms from 09:00 too; one that reads no given value (`here`, which this
/// arrive also brings) arms at the arrive, as every task arms at its step's
/// `now` (the module rule in `tasks.rs`). Nothing given is saved back: the
/// last change the server hears stands (1204), so a copy that sent back
/// what it was given could undo a later change from her phone.
#[test]
fn a_task_a_given_value_switches_on_counts_from_the_tap() {
    let b = built();
    let copy = opened(&b, IDLE);
    assert_eq!(copy.slot(b.remind), Some(&Value::Bool(false)));
    assert_eq!(armed(&copy, REMIND), None);
    let at = NINE + HALF;
    let arrived = arrive(&b, &copy, at, vec![here(at)], vec![given(b.remind, Value::Bool(true), NINE)]);
    assert_eq!(arrived.record.slot(b.remind), Some(&Value::Bool(true)));
    assert_eq!(armed(&arrived.record, REMIND), Some(Moment(NINE)));
    assert_eq!(armed(&arrived.record, SOON), Some(Moment(NINE)));
    assert_eq!(armed(&arrived.record, HERE), Some(Moment(at)));
    assert_eq!(arrived.record.wake(), Some(Moment(NINE + HOUR)));
    assert!(arrived.effects.contains(&Effect::WakeAt { at: Some(Moment(NINE + HOUR)) }));
    assert!(!arrived.effects.iter().any(|effect| matches!(effect, Effect::Save { .. })));
}

/// Test 2. The same copy arriving at 11:00, past the hour since the tap:
/// `ping` is told in that step, named from the tap. Oracle: H, "a tap heard
/// after the wait has passed sends at once".
#[test]
fn a_given_value_whose_wait_has_passed_sends_at_once() {
    let b = built();
    let copy = opened(&b, IDLE);
    let arrived = arrive(&b, &copy, 11 * HOUR, vec![], vec![given(b.remind, Value::Bool(true), NINE)]);
    let causes: Vec<_> = arrived.record.sends().iter().map(|sent| sent.cause).collect();
    assert_eq!(
        causes,
        vec![Some(Cause {
            task: REMIND,
            armed: Moment(NINE),
            due: Moment(NINE),
            index: 0,
        })]
    );
    assert_eq!(arrived.record.task(REMIND).unwrap().state, TaskState::Spent);
}

/// Test 3. Two copies given the same value, arriving at 09:30 and 09:45,
/// each tell `ping` at 10:00 under the same cause. Oracle: spec section 4
/// step 5, a told send's cause is made from the moment its firing was
/// armed, so the server makes it once.
#[test]
fn two_copies_given_one_tap_name_its_send_alike() {
    let b = built();
    let copy = opened(&b, IDLE);
    let told = |now: i64| {
        let arrived = arrive(&b, &copy, now, vec![], vec![given(b.remind, Value::Bool(true), NINE)]);
        assert_eq!(arrived.record.wake(), Some(Moment(NINE + HOUR)));
        let woke = deliver(&b.plan, &arrived.record, NINE + HOUR, Side::Client, EventKind::Wake);
        woke.record.sends().iter().map(|sent| sent.cause).collect::<Vec<_>>()
    };
    let first = told(NINE + HALF);
    let second = told(NINE + HALF + HOUR / 4);
    assert_eq!(first, second);
    assert_eq!(
        first,
        vec![Some(Cause {
            task: REMIND,
            armed: Moment(NINE),
            due: Moment(NINE),
            index: 0,
        })]
    );
}

/// Test 4. A value given equal to the one the copy holds: the step is the
/// step of a plain `arrive`. Oracle: a save of the value it already holds
/// changes nothing (DECISIONS-settled 1204; `nux-server-host`'s
/// `SavedValues::write` keeps the old moment for an equal value).
#[test]
fn a_given_value_equal_to_the_copys_changes_nothing() {
    let b = built();
    let copy = opened(&b, IDLE);
    let at = NINE + HALF;
    let plain = arrive(&b, &copy, at, vec![], vec![]);
    let equal = arrive(&b, &copy, at, vec![], vec![given(b.remind, Value::Bool(false), NINE)]);
    assert_eq!(equal.record, plain.record);
    assert_eq!(equal.effects, plain.effects);
}

/// Test 5. The server's record was opened with `remind` true (entry 1 sets
/// it at 08:00, arming `remind` then). Her phone turned it off at 08:10;
/// the copy given that is idle and tells nothing at 09:00. Oracle: the
/// module rule in `tasks.rs`, `when` false makes a task idle and it forgets
/// what it was waiting for.
#[test]
fn a_given_value_that_turns_when_false_leaves_the_task_idle() {
    let b = built();
    let copy = opened(&b, ARM);
    assert_eq!(armed(&copy, REMIND), Some(Moment(EIGHT)));
    let arrived = arrive(&b, &copy, EIGHT + HALF, vec![], vec![given(b.remind, Value::Bool(false), EIGHT + HOUR / 6)]);
    assert_eq!(arrived.record.task(REMIND).unwrap().state, TaskState::Idle);
    assert!(arrived.record.sends().is_empty());
    // Only `open` is armed: nothing asks to wake at 09:00.
    assert_eq!(arrived.record.wake(), Some(Moment(EIGHT + LONG)));
}

/// Test 6. A given value for a slot the plan does not save, one not of its
/// slot's type, and a second for a slot already given are each held: the
/// `arrive` is taken, that slot keeps what the copy holds, and the values
/// beside it that fit are laid as if it had not been given. Oracle: Levi's
/// limits rule (2026-11-29), a value past a kept limit is held, never
/// refused, and the coordinator's round 2 ruling on this PR that nothing
/// given makes the event refused and a malformed value is held too.
#[test]
fn a_given_value_that_does_not_fit_is_held_and_the_arrive_taken() {
    let b = built();
    let copy = opened(&b, IDLE);
    let at = NINE + HALF;
    let on = given(b.remind, Value::Bool(true), NINE);
    for (values, laid) in [
        (vec![given(b.note, Value::number(1.0).unwrap(), NINE)], vec![]),
        (vec![given(b.remind, Value::number(1.0).unwrap(), NINE)], vec![]),
        (vec![on.clone(), given(b.remind, Value::Bool(false), NINE)], vec![on.clone()]),
        (vec![given(b.note, Value::number(1.0).unwrap(), NINE), on.clone()], vec![on.clone()]),
    ] {
        let held = arrive(&b, &copy, at, vec![], values);
        let plain = arrive(&b, &copy, at, vec![], laid);
        assert_eq!(held.record.now(), Some(Moment(at)), "the arrive is taken");
        assert_eq!(held.record, plain.record);
        assert_eq!(held.effects, plain.effects);
    }
}

/// Test 7. A moment later than the step's `now` (the phone that saved it
/// has a clock ahead): the task arms from the arrive, an hour after it.
/// Oracle: the coordinator's ruling on question 2 (the device counts from
/// its own moment).
#[test]
fn a_moment_later_than_now_arms_from_now() {
    let b = built();
    let copy = opened(&b, IDLE);
    let at = NINE + HALF;
    let arrived = arrive(&b, &copy, at, vec![], vec![given(b.remind, Value::Bool(true), 10 * HOUR)]);
    assert_eq!(armed(&arrived.record, REMIND), Some(Moment(at)));
    assert_eq!(arrived.record.wake(), Some(Moment(at + HOUR)));
}

/// Test 8. A join through `begin` offered the copy with the value given:
/// its `arrive` carries it, and the step arms `remind` from 09:00 as test 1
/// does. Oracle: spec section 6, a join's first event is an `arrive` on the
/// copy.
#[test]
fn a_join_carries_the_values_given_into_its_arrive() {
    let b = built();
    let copy = opened(&b, IDLE);
    let values = vec![given(b.remind, Value::Bool(true), NINE)];
    let offered = Offered {
        record: copy,
        ended_here: false,
        given: values.clone(),
    };
    let known = Known::start(b.plan.tables()).unwrap();
    let trigger = Trigger::Api { fields: vec![] };
    let at = NINE + HALF;
    let joined = begin(&b.plan, &Counts::new(&b.plan), &known, &Held::default(), IDLE, &trigger, Side::Client, Moment(at), RecordId(9), Some(&offered)).unwrap();
    assert!(joined.joined);
    assert!(matches!(&joined.event.kind, EventKind::Arrive { given, .. } if *given == values));
    let arrived = step(&b.plan, joined.record, View::default(), joined.event);
    assert_eq!(armed(&arrived.record, REMIND), Some(Moment(NINE)));
    assert_eq!(arrived.record.wake(), Some(Moment(NINE + HOUR)));
}

/// Test 9. An action in the `arrive` step itself changes a given slot: the
/// copy arrives at 12:30 given `remind = true` from 09:00, so `reset`,
/// armed from 09:00, is three hours past due and its `unarm` sets `remind`
/// false in that step. That change is the copy's own and is saved as any
/// change is, while the given value itself is not saved back. Oracle: spec
/// section 4 step 13, a step saves each saved slot whose value it changed,
/// and the coordinator's word that such a change is saved as usual.
#[test]
fn an_action_changing_a_given_slot_in_the_arrive_step_is_saved() {
    let b = built();
    let copy = opened(&b, IDLE);
    let arrived = arrive(&b, &copy, 12 * HOUR + HALF, vec![], vec![given(b.remind, Value::Bool(true), NINE)]);
    assert_eq!(arrived.record.slot(b.remind), Some(&Value::Bool(false)));
    let saves: Vec<_> = arrived
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Save { slots, .. } => Some(slots.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(saves, vec![vec![(b.remind, Value::Bool(false))]]);
}

/// Test 10. Values offered beside a copy never decline a join: those its
/// `arrive` cannot lay (a slot the plan does not save, a value not of its
/// slot's type, a second for one slot, or more in all than an event may
/// carry) are held, and the join's `arrive` lays the rest, as a join given
/// only those would. Oracle: Levi's limits rule (2026-11-29), a value past
/// a kept limit is held, never refused, and the coordinator's round 2
/// ruling on this PR that nothing given can make the join declined.
#[test]
fn a_join_given_values_its_arrive_cannot_lay_still_joins() {
    let b = built();
    let copy = opened(&b, IDLE);
    let known = Known::start(b.plan.tables()).unwrap();
    let trigger = Trigger::Api { fields: vec![] };
    let at = NINE + HALF;
    let on = given(b.remind, Value::Bool(true), NINE);
    // Each text measures one unit for the value and one per byte, inside
    // `MAX_VALUE_SIZE`; enough of them pass `MAX_EVENT_SIZE` together.
    let long = Value::text("x".repeat(MAX_VALUE_SIZE as usize - 1_000));
    let count = (MAX_EVENT_SIZE / (MAX_VALUE_SIZE - 1_000)) as usize + 1;
    let join = |values: Vec<GivenValue>| {
        let offered = Offered {
            record: copy.clone(),
            ended_here: false,
            given: values.clone(),
        };
        let joined = begin(&b.plan, &Counts::new(&b.plan), &known, &Held::default(), IDLE, &trigger, Side::Client, Moment(at), RecordId(9), Some(&offered)).unwrap();
        assert!(joined.joined);
        assert!(matches!(&joined.event.kind, EventKind::Arrive { given, .. } if *given == values));
        step(&b.plan, joined.record, View::default(), joined.event)
    };
    for (values, laid) in [
        (vec![given(b.note, Value::number(1.0).unwrap(), NINE)], vec![]),
        (vec![given(b.remind, Value::number(1.0).unwrap(), NINE)], vec![]),
        (vec![on.clone(), given(b.remind, Value::Bool(false), NINE)], vec![on.clone()]),
        (vec![given(b.remind, long, NINE); count], vec![]),
    ] {
        let held = join(values);
        let plain = join(laid);
        assert_eq!(held.record.now(), Some(Moment(at)), "the arrive is taken");
        assert_eq!(held.record, plain.record);
        assert_eq!(held.effects, plain.effects);
    }
}

/// The plan for test 11: the number slot `level` (0), saved as she goes;
/// the task `timer`, always on, keyed on `level`, which an hour after it
/// arms runs `idle`; the task `bump`, `when here`, which at once runs
/// `bump`, storing `level + 1`; and `open`, always armed and due only after
/// a long time, so the record stays open. The program needs the server.
struct Stamped {
    plan: Plan,
    level: SlotId,
    timer: TaskId,
}

fn stamped() -> Stamped {
    let mut b = Builder::new("app", "stamped", 1);
    b.needs_server(true);
    let number = b.number();
    let level = b.slot("level", number, |e| {
        e.number(0.0);
    });
    b.slot_saved(level);
    let idle = b.action("idle", &[], &[], |_| {});
    let bump = b.action("bump", &[], &[level], |e| {
        e.slot(level).number(1.0).add().store(level);
    });
    b.entry(idle, &[]);
    let timer = b.task("timer", |e| {
        e.boolean(true);
    }, TaskSchedule::After(HOUR), idle);
    b.task_key(timer, |e| {
        e.slot(level);
    });
    b.task("bump", |e| {
        e.here_fact();
    }, TaskSchedule::Change, bump);
    b.task("open", |e| {
        e.boolean(true);
    }, TaskSchedule::After(LONG), idle);
    Stamped {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        level,
        timer,
    }
}

/// Test 11. Her phone saved `level = 1` at 09:00; the iPad's copy, which
/// has `level` 0 and `timer` armed since the opening, arrives at 09:30. The
/// given value changes `timer`'s key, so the first pass arms it from 09:00;
/// then `bump`, switched on by the `here` the arrive brings, stores
/// `level = 2` in the same step, at 09:30, and the next pass sees the key
/// change again. `timer` arms from 09:30 and asks to wake at 10:30, an hour
/// after that change, by hand. The change is the copy's own and is saved.
/// Oracle: the coordinator's ruling on this finding, a timer counts from
/// the change that last set it, so only an arming the given values alone
/// switched on is backdated.
#[test]
fn a_task_a_step_changes_again_after_the_given_values_counts_from_that_change() {
    let s = stamped();
    let record = Record::new(&s.plan, RecordId(3)).unwrap();
    let mut server = deliver(&s.plan, &record, EIGHT, Side::Server, EventKind::Start { entry: IDLE, fields: vec![] }).record;
    let copy = server.give(&s.plan).unwrap();
    let at = NINE + HALF;
    let arrived = deliver(
        &s.plan,
        &copy,
        at,
        Side::Client,
        EventKind::Arrive {
            items: vec![here(at)],
            given: vec![given(s.level, Value::number(1.0).unwrap(), NINE)],
        },
    );
    assert_eq!(arrived.record.slot(s.level), Some(&Value::number(2.0).unwrap()));
    assert_eq!(armed(&arrived.record, s.timer), Some(Moment(at)));
    assert_eq!(arrived.record.wake(), Some(Moment(at + HOUR)));
    let saves: Vec<_> = arrived
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Save { slots, .. } => Some(slots.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(saves, vec![vec![(s.level, Value::number(2.0).unwrap())]]);
}

/// The plan for test 12: the boolean slot `remind` (false), saved as she
/// goes; the client source `check(name) -> text`, read by `taken` with
/// "a"; the task `waiting`, `when remind and pending(taken)`, which an hour
/// after it arms runs `idle`; the task `again`, `when here`, which at once
/// runs `again`, refreshing `taken`; and `open`, always armed and due only
/// after a long time, so the record stays open. The client starts it.
struct Refreshed {
    plan: Plan,
    remind: SlotId,
    taken: ReadId,
    waiting: TaskId,
}

fn refreshed() -> Refreshed {
    let mut b = Builder::new("app", "refreshed", 1);
    let boolean = b.boolean();
    let text = b.text();
    let remind = b.slot("remind", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(remind);
    let check = b.declare_source("check", &[("name", text)], Place::Client, text);
    let taken = b.read("taken", check, 1, |e| {
        e.text("a");
    });
    let idle = b.action("idle", &[], &[], |_| {});
    let again = b.action("again", &[], &[], |e| {
        e.refresh(taken);
    });
    b.entry(idle, &[]);
    let waiting = b.task("waiting", |e| {
        e.and(
            |e| {
                e.slot(remind);
            },
            |e| {
                e.read_pending(taken);
            },
        );
    }, TaskSchedule::After(HOUR), idle);
    b.task("again", |e| {
        e.here_fact();
    }, TaskSchedule::Change, again);
    b.task("open", |e| {
        e.boolean(true);
    }, TaskSchedule::After(LONG), idle);
    let provides = Provides::nothing().performing([("check", Place::Client)]);
    Refreshed {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        remind,
        taken,
        waiting,
    }
}

/// Test 12. The copy was started on the client at 08:00 holding an answer
/// for `taken`, so `taken` is current and `waiting` idle. At 09:30 it
/// arrives given `remind = true` from 09:00, with `here`: the first pass
/// leaves `waiting` idle (`taken` is not pending), then `again`, switched
/// on by `here`, refreshes `taken` in the same step, and the next pass
/// finds `waiting`'s `when` true. That arming comes from the read asked
/// again at 09:30, not from the given value alone, so `waiting` arms from
/// 09:30 and asks to wake at 10:30, by hand. Oracle: the coordinator's
/// ruling that only arming caused by the given values is backdated, and a
/// task that becomes ready because a read was asked again in this step
/// arms from now.
#[test]
fn a_task_a_refresh_in_the_arrive_step_switches_on_counts_from_now() {
    let r = refreshed();
    let known = Known::start(r.plan.tables()).unwrap();
    let held = Held {
        answers: vec![HeldAnswer {
            read: r.taken,
            value: Value::text("yes"),
        }],
    };
    let trigger = Trigger::Api { fields: vec![] };
    let begun = begin(&r.plan, &Counts::new(&r.plan), &known, &held, IDLE, &trigger, Side::Client, Moment(EIGHT), RecordId(3), None).unwrap();
    let started = step(&r.plan, begun.record, View::default(), begun.event).record;
    assert_eq!(armed(&started, r.waiting), None);
    let at = NINE + HALF;
    let arrived = deliver(
        &r.plan,
        &started,
        at,
        Side::Client,
        EventKind::Arrive {
            items: vec![here(at)],
            given: vec![given(r.remind, Value::Bool(true), NINE)],
        },
    );
    assert_eq!(arrived.record.slot(r.remind), Some(&Value::Bool(true)));
    assert_eq!(armed(&arrived.record, r.waiting), Some(Moment(at)));
    assert_eq!(arrived.record.wake(), Some(Moment(at + HOUR)));
}

/// How the `when` of test 13's task `waiting` first comes to hold in the
/// `arrive` step, after the given values are laid.
#[derive(Clone, Copy, Debug)]
enum Late {
    /// An action stores the slot `flag` true; `when remind and flag`.
    Slot,
    /// An action sends into the mutation `job`; `when remind and
    /// pending(job)`.
    Sent,
    /// The start sent into `job`, and an action clears it; `when remind and
    /// not pending(job)`.
    Cleared,
    /// An action sends into `job`; `when remind and busy`, the derive
    /// `busy` being `pending(job)`.
    Derive,
    /// An action stores the slot `flag` true; `when remind and lifted`, the
    /// derive `lifted` being `flag`.
    DeriveSlot,
    /// `when remind and not flag` holds at the laying; one action stores
    /// `flag` true, turning it off, and another stores it false again.
    OffThenOn,
}

/// The plan for test 13, started on the client: the boolean slot `remind`
/// (false), saved as she goes; the boolean slot `flag` (false); the client
/// declaration `save(name) -> ok`, sent into the mutation `job`; the derive
/// `busy`, `pending(job)`; the derive `lifted`, `flag`; the task `waiting`,
/// its `when` as `late` says, which an hour after it arms runs `idle`; the
/// task `go`, `when here and remind`, which at once runs what `late` needs;
/// for `OffThenOn` the task `back`, `when flag`, which at once stores
/// `flag` false; and `open`, always armed and due only after a long time,
/// so the record stays open. The entry's `do` sends into `job` for
/// `Cleared` and does nothing otherwise.
struct Later {
    plan: Plan,
    remind: SlotId,
    waiting: TaskId,
}

fn later(late: Late) -> Later {
    let mut b = Builder::new("app", "later", 1);
    let boolean = b.boolean();
    let text = b.text();
    let ok = b.shape(&[("ok", boolean)]);
    let remind = b.slot("remind", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(remind);
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(false);
    });
    let save = b.declare_answered("save", &[("name", text)], Place::Client, ok);
    let job = b.mutation("job", ok, Mode::Newest, None);
    let busy = b.derive("busy", boolean, |e| {
        e.mutation_pending(job);
    });
    let lifted = b.derive("lifted", boolean, |e| {
        e.slot(flag);
    });
    let idle = b.action("idle", &[], &[], |_| {});
    let send = b.action("send", &[], &[], |e| {
        e.text("x").send_into(save, job, 1);
    });
    let clear = b.action("clear", &[], &[], |e| {
        e.clear_mutation(job);
    });
    let raise = b.action("raise", &[], &[flag], |e| {
        e.boolean(true).store(flag);
    });
    let lower = b.action("lower", &[], &[flag], |e| {
        e.boolean(false).store(flag);
    });
    b.entry(if matches!(late, Late::Cleared) { send } else { idle }, &[]);
    let waiting = b.task("waiting", |e| {
        e.and(
            |e| {
                e.slot(remind);
            },
            |e| match late {
                Late::Slot => {
                    e.slot(flag);
                }
                Late::Sent => {
                    e.mutation_pending(job);
                }
                Late::Cleared => {
                    e.mutation_pending(job).not();
                }
                Late::Derive => {
                    e.derive(busy);
                }
                Late::DeriveSlot => {
                    e.derive(lifted);
                }
                Late::OffThenOn => {
                    e.slot(flag).not();
                }
            },
        );
    }, TaskSchedule::After(HOUR), idle);
    let go = match late {
        Late::Slot | Late::DeriveSlot | Late::OffThenOn => raise,
        Late::Sent | Late::Derive => send,
        Late::Cleared => clear,
    };
    b.task("go", |e| {
        e.and(
            |e| {
                e.here_fact();
            },
            |e| {
                e.slot(remind);
            },
        );
    }, TaskSchedule::Change, go);
    if matches!(late, Late::OffThenOn) {
        b.task("back", |e| {
            e.slot(flag);
        }, TaskSchedule::Change, lower);
    }
    b.task("open", |e| {
        e.boolean(true);
    }, TaskSchedule::After(LONG), idle);
    let provides = Provides::nothing().performing([("save", Place::Client)]);
    Later {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        remind,
        waiting,
    }
}

/// The record `plan` starts on the client at 08:00 holding `held`, after
/// its start's step; with `on`, she is here and the screen clear since
/// 08:00, so a start that needs her phone can run.
fn started_on_client(plan: &Plan, held: &Held, on: bool) -> Record {
    let mut known = Known::start(plan.tables()).unwrap();
    if on {
        known.learn(here(EIGHT));
        known.learn(clear(EIGHT));
    }
    let trigger = Trigger::Api { fields: vec![] };
    let begun = begin(plan, &Counts::new(plan), &known, held, IDLE, &trigger, Side::Client, Moment(EIGHT), RecordId(3), None).unwrap();
    step(plan, begun.record, View::default(), begun.event).record
}

/// Test 13. For each way the `when` of `waiting` can first come to hold
/// later in the `arrive` step (a slot an action changes, a mutation sent
/// into, a mutation cleared, a derive over a mutation, a derive over a slot
/// an action changes, and off at the laying turned on again), the copy arrives at 09:30 given `remind = true`
/// from 09:00, with `here` and `clear` true (as since the start), so `go`,
/// which the given `remind` switches on, can run its action, which may
/// need her phone. `go` is armed and due at the laying, and fires in the
/// first pass after it. `waiting` reads the
/// given `remind`, but its `when` does not hold right after the values are
/// laid (or, for `OffThenOn`, holds and is then turned off and on again),
/// so it arms from 09:30 and asks to wake at 10:30, by hand. Oracle: the
/// coordinator's general rule, a task arms from a given value's moment
/// only if its `when` already holds on the record as it stands right after
/// the given values are laid and stays on; one whose `when` first holds
/// later in the step, for any reason, arms from now. Test 11 is the same
/// for a key an action changes, test 12 for a read refreshed, and tests 1
/// and 7 the plain case, on at the laying and untouched, armed from
/// min(given, now).
#[test]
fn a_task_whose_when_first_holds_later_in_the_arrive_step_counts_from_now() {
    for late in [Late::Slot, Late::Sent, Late::Cleared, Late::Derive, Late::DeriveSlot, Late::OffThenOn] {
        let l = later(late);
        let started = started_on_client(&l.plan, &Held::default(), true);
        assert_eq!(armed(&started, l.waiting), None, "{late:?}");
        let at = NINE + HALF;
        let arrived = deliver(
            &l.plan,
            &started,
            at,
            Side::Client,
            EventKind::Arrive {
                items: vec![here(at), clear(at)],
                given: vec![given(l.remind, Value::Bool(true), NINE)],
            },
        );
        assert_eq!(arrived.record.slot(l.remind), Some(&Value::Bool(true)), "{late:?}");
        assert_eq!(armed(&arrived.record, l.waiting), Some(Moment(at)), "{late:?}");
        assert_eq!(arrived.record.wake(), Some(Moment(at + HOUR)), "{late:?}");
    }
}

/// The plan for test 14, started on the client: eight text slots, each
/// saved as she goes, and nine text facts, each starting empty; the entry
/// does nothing, and `open`, always armed, keeps the record open.
struct Wide {
    plan: Plan,
    slots: Vec<SlotId>,
    facts: Vec<FactId>,
}

fn wide() -> Wide {
    let mut b = Builder::new("app", "sized", 1);
    let text = b.text();
    let slots: Vec<SlotId> = (0..8)
        .map(|i| {
            let slot = b.slot(&format!("s{i}"), text, |e| {
                e.text("");
            });
            b.slot_saved(slot);
            slot
        })
        .collect();
    let facts: Vec<FactId> = (0..9).map(|i| b.fact(&format!("f{i}"), text, Value::text(""))).collect();
    let idle = b.action("idle", &[], &[], |_| {});
    b.entry(idle, &[]);
    b.task("open", |e| {
        e.boolean(true);
    }, TaskSchedule::After(LONG), idle);
    Wide {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        slots,
        facts,
    }
}

/// Test 14. One `arrive` carries eight given texts and the device's own
/// items: eight items of 65,000 bytes, each measuring 65,001, and a ninth
/// item sized so the event's values together measure exactly
/// `MAX_EVENT_SIZE`, which the step takes whole. With one byte more, the
/// items still fit alone and are learned, and the given values are laid in
/// order while they fit with them: the first seven, with the eighth held,
/// its slot as the copy has it. The `arrive` is never refused for what it
/// was given. Oracle: `MAX_EVENT_SIZE`'s doc, "the total size of the values
/// one event carries", counted once over the items and the given values
/// together; a text measures one unit plus one per byte (`MAX_VALUE_SIZE`'s
/// doc), so the sizes are worked out by hand; and Levi's limits rule
/// (2026-11-29), applied at the receiver by the coordinator's round 2
/// ruling on UNIV-7749: a given value past a kept limit is held, never
/// refused.
///
/// This is review round 2's first finding by its input: values the server
/// would give, each fitting and together inside one event (the server's
/// rule in round 1 kept all eight), which a device's own items carry past
/// one event.
#[test]
fn an_arrive_counts_its_given_values_and_items_against_one_event_size() {
    let z = wide();
    let started = started_on_client(&z.plan, &Held::default(), false);
    let at = NINE + HALF;
    let long = "x".repeat(65_000);
    assert!(65_001 <= MAX_VALUE_SIZE);
    let values: Vec<GivenValue> = z.slots.iter().map(|slot| given(*slot, Value::text(long.clone()), NINE)).collect();
    assert!(values.iter().all(|value| nux_machine::could_be_given(&z.plan, value.slot, &value.value)), "the server keeps all eight to give");
    let fact = |id: FactId, text: String| KnownItem::Fact {
        fact: KnownFact::Fact(id),
        value: Value::text(text),
        changed: Moment(at),
        became_true: None,
    };
    // Sixteen values of 65,001; the ninth item's text fills the rest.
    let rest = MAX_EVENT_SIZE - 16 * 65_001;
    for (bytes, all) in [(rest - 1, true), (rest, false)] {
        let mut items: Vec<KnownItem> = z.facts[..8].iter().map(|id| fact(*id, long.clone())).collect();
        let ninth = "y".repeat(bytes as usize);
        items.push(fact(z.facts[8], ninth.clone()));
        let arrived = deliver(
            &z.plan,
            &started,
            at,
            Side::Client,
            EventKind::Arrive {
                items,
                given: values.clone(),
            },
        );
        assert_eq!(arrived.record.now(), Some(Moment(at)), "the arrive is taken");
        assert_eq!(arrived.record.known().facts.get(z.facts[8].0 as usize).map(|held| held.value.clone()), Some(Value::text(ninth)), "its items are learned");
        for (index, slot) in z.slots.iter().enumerate() {
            let laid = all || index < 7;
            let expected = if laid { Value::text(long.clone()) } else { Value::text("") };
            assert_eq!(arrived.record.slot(*slot), Some(&expected), "slot {index}, laid {laid}");
        }
    }
}

/// Test 15. A join given sixty `persist` values of the largest size
/// (`MAX_VALUE_SIZE` = 65,536 units: 65,535 bytes plus 1), preceded by
/// `remind = true` (which switches on a timed task) and followed by a small
/// valid slot `tail = true` (which would fit `MAX_EVENT_SIZE` and
/// `MAX_STATE_SIZE` if reached).
///
/// Hand-worked sizes and charges (`MAX_EVENT_SIZE` = `MAX_STATE_SIZE` =
/// 1,048,576, `MAX_STEPS` = 4,194,304, `GIVEN_RESERVE` = 1,048,576):
/// - The copy has 62 saved slots (`remind`, `s0..s59`, `tail`), starting at
///   `slot_size` = 62 (1 each).
/// - The join's `arrive` carries `here` and `clear` (1 unit each, `carried` = 2).
/// - `remind = true` (size 1, replacing 1): `carried` = 3, `slot_size` = 62 -> laid
///   (charge 1 + 1 + 1 + 1 = 4).
/// - `s0..s14` (15 texts of 65,536, each replacing 1):
///   `carried` = 3 + 15 * 65,536 = 983,043 <= 1,048,576,
///   `slot_size` = 62 + 15 * 65,535 = 983,087 <= 1,048,576 -> all 15 laid
///   (charge 15 * (1 + 65,536 + 65,536 + 1) = 1,966,110).
/// - `s15` (65,536): `event` = 1,048,579 > 1,048,576 and `slots` = 1,048,622 >
///   1,048,576 -> held, as are `s16..s59`. Each walked held text charges
///   1 + 65,536 = 65,537.
/// - With ~3,145,600 units available to given values (leaving 1,048,576 plus
///   `given_moments`'s work for the rest of the step), 1,179,500 units remain
///   after `remind` and `s0..s14`: 17 held texts (`s15..s31`) spend 1,114,129,
///   `s32` exhausts the remaining budget and stops, and `s33..s59` plus `tail`
///   are held unwalked.
/// - The join succeeds, the record does not fault, `remind` arms its task from
///   09:00, and the resulting record and effects equal those of a join given
///   only the 16 laid values (`remind` and `s0..s14`).
///
/// Oracle: Levi's limits rule (2026-11-29) and his 2026-12-05 ruling (a saved
/// value past a kept limit is held back and the join succeeds), plus hand-worked
/// sizes and charges from `primer-plan/src/limits.rs`.
#[test]
fn sixty_max_size_given_values_join_and_match_an_arrive_given_only_what_was_laid() {
    let mut b = Builder::new("app", "given-sixty-join", 1);
    let boolean = b.boolean();
    let text = b.text();
    let remind = b.slot("remind", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(remind);
    let slots: Vec<SlotId> = (0..60)
        .map(|i| {
            let slot = b.slot(&format!("s{i}"), text, |e| {
                e.text("");
            });
            b.slot_saved(slot);
            slot
        })
        .collect();
    let tail = b.slot("tail", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(tail);
    let idle = b.action("idle", &[], &[], |_| {});
    b.entry(idle, &[]);
    let remind_task = b.task(
        "remind",
        |e| {
            e.slot(remind);
        },
        TaskSchedule::After(HOUR),
        idle,
    );
    b.task(
        "open",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(LONG),
        idle,
    );
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let copy = started_on_client(&plan, &Held::default(), true);
    let mut known = Known::start(plan.tables()).unwrap();
    let at = NINE + HALF;
    known.learn(here(at));
    known.learn(clear(at));
    let trigger = Trigger::Api { fields: vec![] };
    let max_text = Value::text("x".repeat(MAX_VALUE_SIZE as usize - 1));
    assert_eq!(max_text.size(), Some(MAX_VALUE_SIZE));

    let mut laid_only = vec![given(remind, Value::Bool(true), NINE)];
    laid_only.extend(slots[..15].iter().map(|slot| given(*slot, max_text.clone(), NINE)));

    let mut all = laid_only.clone();
    all.extend(slots[15..].iter().map(|slot| given(*slot, max_text.clone(), NINE)));
    all.push(given(tail, Value::Bool(true), NINE));

    let join_with = |values: Vec<GivenValue>| {
        let offered = Offered {
            record: copy.clone(),
            ended_here: false,
            given: values,
        };
        let joined = begin(&plan, &Counts::new(&plan), &known, &Held::default(), IDLE, &trigger, Side::Client, Moment(at), RecordId(9), Some(&offered)).unwrap();
        assert!(joined.joined);
        let result = step(&plan, joined.record, View::default(), joined.event);
        assert!(result.effects.len() <= MAX_EFFECTS as usize);
        assert_eq!(Record::load(&plan, result.record.save()).as_ref().ok(), Some(&result.record));
        result
    };

    let arrived = join_with(all);
    let plain = join_with(laid_only);
    assert_eq!(arrived.record.now(), Some(Moment(at)), "the join's arrive is taken");
    assert_eq!(arrived.record.ended(), None, "the record does not fault");
    assert_eq!(arrived.record.slot(remind), Some(&Value::Bool(true)));
    for (index, slot) in slots.iter().enumerate() {
        let expected = if index < 15 { max_text.clone() } else { Value::text("") };
        assert_eq!(arrived.record.slot(*slot), Some(&expected), "slot s{index}");
    }
    assert_eq!(arrived.record.slot(tail), Some(&Value::Bool(false)), "small value past budget is held");
    assert_eq!(armed(&arrived.record, remind_task), Some(Moment(NINE)), "task arms from the given value's moment");
    assert_eq!(arrived.record.wake(), Some(Moment(NINE + HOUR)));
    assert_eq!(arrived.record, plain.record, "same record as an arrive given only what was laid");
    assert_eq!(arrived.effects, plain.effects, "same effects as an arrive given only what was laid");
}
