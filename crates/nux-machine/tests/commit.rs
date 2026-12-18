//! Nothing can fail after an action's commit: an action either lands with
//! every request applied, or it lands nothing and requests nothing. Each
//! test puts the failing check at the last request of an action that has
//! already stored slots and made earlier requests (a told send and a send
//! into a mutation among them), at the step budget and at each of the
//! record's limits, and through each path that runs an action: a handler, a
//! reply's `then`, a close action and the entry's `do`.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Effect, Ending, Event, EventKind, FaultCode, Heard, Id, Moment, NoteKind, Out, Record, RecordId, Reply, Saved, Sent,
    Side, StepResult, View, step,
};
use primer_plan::limits::{
    MAX_EFFECTS, MAX_OPEN_COUNTER, MAX_OUT, MAX_PRESENTED, MAX_REQUESTS, MAX_SENDS, MAX_SENDS_SIZE, MAX_STEP_NUMBERS,
};
use primer_plan::{
    Builder, Emitter, EntryId, ExternId, HandlerId, Mode, MutationId, Place, Plan, Presentation, Provides, RouteId,
    SlotId, Value,
};

fn num(n: f64) -> Value {
    Value::number(n).unwrap()
}

#[derive(Clone, Copy)]
struct Ids {
    n: SlotId,
    gate: SlotId,
    pay: ExternId,
    paid: MutationId,
    note: ExternId,
    main: RouteId,
    other: RouteId,
}

/// Where the action under test runs from.
#[derive(Clone, Copy, PartialEq)]
enum Site {
    /// The handler `act` on `main`.
    Handler,
    /// The entry's `do`, which is the action itself.
    Entry,
}

struct Built {
    plan: Plan,
    ids: Ids,
    /// `act`, which runs the action under test.
    act: HandlerId,
    /// `ask`, which sends `pay` into `asked`, whose `then` is the action
    /// under test.
    ask: HandlerId,
}

/// Slots `n` (a number, 0) and `gate` (an optional number, some 1); `pay`
/// runs client and answers a `Paid`, which lands in the `parallel` mutation
/// `paid` (no `then`) or the `newest` `asked`; the told send `note(t)`; the
/// routes
/// `main` and `other`, both of `Main`. The entry presents `main` (or, from
/// `Site::Entry`, runs the action under test) and exits once `gate` is 0,
/// unwrapping it, so a `gate` of none trips the exit check. `other`'s close
/// action is the action under test, and `show_other` presents it.
fn plan_with(from: Site, body: impl FnOnce(&mut Emitter, Ids)) -> Built {
    let mut b = Builder::new("app", "commit", 1);
    let number = b.number();
    let text = b.text();
    let maybe = b.optional(number);
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let gate = b.slot("gate", maybe, |e| {
        e.number(1.0).some();
    });
    let paid_ty = b.shape(&[("amount", number)]);
    let pay = b.declare_answered("pay", &[("amount", number)], Place::Client, paid_ty);
    let note = b.declare_told("note", &[("t", text)], Place::Server);
    let paid = b.mutation("paid", paid_ty, Mode::Parallel, None);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let other = b.route("other", component, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(main, false);
    });
    let ids = Ids {
        n,
        gate,
        pay,
        paid,
        note,
        main,
        other,
    };
    let under_test = b.action("under_test", &[], &[n, gate], |e| body(e, ids));
    let asked = b.mutation("asked", paid_ty, Mode::Newest, Some(under_test));
    let ask_action = b.action("ask", &[], &[], |e| {
        e.number(5.0).send_into(pay, asked, 1);
    });
    // Some `go` presents `other`, so a record may show it.
    b.action("show_other", &[], &[], |e| {
        e.go(other, false);
    });
    let act = b.handler(component, "act", &[], under_test, &[]);
    let ask = b.handler(component, "ask", &[], ask_action, &[]);
    b.on_close(other, under_test);
    let entry_action = if from == Site::Entry { under_test } else { open };
    b.entry(entry_action, &[&|e| {
        e.slot(gate).unwrap().number(0.0).equal();
    }]);
    let provides = Provides::nothing().performing([("pay", Place::Client)]);
    Built {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        ids,
        act,
        ask,
    }
}

fn event(plan: &Plan, record: &Record, kind: EventKind) -> Event {
    Event {
        now: Moment(1_000),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    }
}

/// Step, and check the effects stay inside `MAX_EFFECTS` and the record
/// loads again.
fn deliver(plan: &Plan, record: &Record, kind: EventKind) -> StepResult {
    let result = step(plan, record.clone(), View::default(), event(plan, record, kind));
    assert!(result.effects.len() <= MAX_EFFECTS as usize, "{} effects", result.effects.len());
    assert_eq!(Record::load(plan, result.record.save()).as_ref().ok(), Some(&result.record));
    result
}

fn start(built: &Built) -> StepResult {
    let record = Record::new(&built.plan, RecordId(9)).unwrap();
    deliver(
        &built.plan,
        &record,
        EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        },
    )
}

fn press(built: &Built, record: &Record, handler: HandlerId) -> StepResult {
    let instance = record.presented().last().unwrap().instance;
    deliver(
        &built.plan,
        record,
        EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        },
    )
}

/// The action under test, run from `record` by the handler `act`, landed
/// nothing and requested nothing: the record ended in a fault with only the
/// ending's effects (so no call made), its slots and sends as they were,
/// nothing left out, and only the ending's note taken from the counter.
fn nothing_landed(built: &Built, before: &Record, after: &StepResult, fault: FaultCode) {
    let Ids { n, gate, .. } = built.ids;
    assert_eq!(after.record.ended(), Some(Ending::Fault(fault)));
    assert_eq!(after.record.slot(n), before.slot(n));
    assert_eq!(after.record.slot(gate), before.slot(gate));
    assert_eq!(after.record.sends(), before.sends());
    assert!(after.record.mutations().iter().all(|record| record.out.is_empty()));
    assert_eq!(after.record.counter(), before.counter() + 1);
    let mut expected = Vec::new();
    if !before.presented().is_empty() {
        expected.push(Effect::Dismiss { reason: None });
    }
    expected.push(Effect::Note {
        kind: NoteKind::Ended,
        id: Id {
            record: before.id(),
            generation: before.generation(),
            counter: before.counter(),
        },
    });
    expected.push(Effect::End {
        reason: Ending::Fault(fault),
    });
    assert_eq!(after.effects, expected);
}

/// The opening of every action under test: a store, a told send and a send
/// into `paid`, made before the request that fails.
fn opening(e: &mut Emitter, ids: Ids) {
    e.number(1.0).store(ids.n);
    e.text("early").send(ids.note, 1);
    e.number(2.0).send_into(ids.pay, ids.paid, 1);
}

const PAYLOAD: usize = 65_000;

/// The reproduction: after the opening, `copies` discarded copies of a
/// 65,000-byte text, then a send carrying one. Near the step budget the
/// send's charge is what trips.
fn burning(from: Site, copies: usize) -> Built {
    plan_with(from, move |e, ids| {
        if from == Site::Entry {
            e.go(ids.main, false);
        }
        opening(e, ids);
        let big = "x".repeat(PAYLOAD);
        let scratch = e.local();
        for _ in 0..copies {
            e.text(&big).set_local(scratch);
        }
        e.text(&big).send(ids.note, 1);
    })
}

fn landed_whole(built: &Built, before: &Record, after: &StepResult) {
    let Ids { n, .. } = built.ids;
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.slot(n), Some(&num(1.0)));
    assert_eq!(after.record.sends().len(), before.sends().len() + 2);
    assert_eq!(
        after.effects.iter().filter(|e| matches!(e, Effect::Call { .. })).count(),
        1,
        "{:?}",
        after.effects
    );
}

#[test]
fn at_the_step_budget_an_action_lands_whole_or_not_at_all() {
    let mut whole = 0;
    let mut nothing = 0;
    for copies in 55..=66 {
        let built = burning(Site::Handler, copies);
        let before = start(&built).record;
        let after = press(&built, &before, built.act);
        if after.record.ended().is_none() {
            landed_whole(&built, &before, &after);
            whole += 1;
        } else {
            nothing_landed(&built, &before, &after, FaultCode::ActionCheck);
            nothing += 1;
        }
    }
    assert!(whole > 0 && nothing > 0, "{whole} landed, {nothing} tripped");
    // The case the review found: 62 copies.
    let built = burning(Site::Handler, 62);
    let before = start(&built).record;
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::ActionCheck);
}

#[test]
fn a_replys_then_at_the_step_budget_lands_nothing() {
    let built = burning(Site::Handler, 62);
    let shown = start(&built).record;
    let asked = press(&built, &shown, built.ask);
    let call = asked
        .effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Call { id, .. } => Some(*id),
            _ => None,
        })
        .unwrap();
    let asked = asked.record;
    let after = deliver(
        &built.plan,
        &asked,
        EventKind::Reply {
            call,
            reply: Reply::Value(vec![num(1.0)]),
        },
    );
    // The reply landed and left what is out before its `then` ran; the
    // `then` landed nothing.
    nothing_landed(&built, &asked, &after, FaultCode::ActionCheck);
    assert!(after.record.mutations().iter().any(|record| record.value.is_some()));
}

#[test]
fn a_close_action_at_the_step_budget_lands_nothing() {
    // Present `other` above `main` by hand, then close it.
    let built = burning(Site::Handler, 62);
    let mut saved = start(&built).record.save();
    saved.presented.push(nux_machine::Presented {
        route: built.ids.other,
        instance: nux_machine::Instance(3),
    });
    saved.counter = 5;
    let shown = Record::load(&built.plan, saved).unwrap();
    let after = deliver(
        &built.plan,
        &shown,
        EventKind::Closed {
            instance: nux_machine::Instance(3),
        },
    );
    // The pop is the `closed` event's; the action after it landed nothing.
    assert_eq!(after.effects[0], Effect::Pop {
        instance: nux_machine::Instance(3)
    });
    let mut before = shown.save();
    before.presented.pop();
    let before = Record::load(&built.plan, before).unwrap();
    let rest = StepResult {
        record: after.record.clone(),
        view: View::default(),
        effects: after.effects[1..].to_vec(),
    };
    nothing_landed(&built, &before, &rest, FaultCode::ActionCheck);
}

#[test]
fn an_entrys_do_at_the_step_budget_lands_nothing() {
    let built = burning(Site::Entry, 62);
    let after = start(&built);
    assert_eq!(after.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    assert_eq!(after.record.slot(built.ids.n), Some(&num(0.0)));
    assert!(after.record.sends().is_empty());
    assert!(after.record.presented().is_empty());
    let names: Vec<&str> = after.effects.iter().map(Effect::name).collect();
    assert_eq!(names, ["note", "note", "end"]);
}

/// An exit condition that trips over the action's new values is decided
/// with the transaction, so the action lands nothing. One the action asked
/// past with `exit` is not evaluated.
#[test]
fn an_exit_condition_that_trips_after_an_action_lands_nothing() {
    let built = plan_with(Site::Handler, |e, ids| {
        opening(e, ids);
        e.go(ids.other, false);
        e.none().store(ids.gate);
    });
    let before = start(&built).record;
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::ActionCheck);

    let built = plan_with(Site::Handler, |e, ids| {
        opening(e, ids);
        e.none().store(ids.gate);
        e.exit();
    });
    let before = start(&built).record;
    let after = press(&built, &before, built.act);
    assert_eq!(after.record.ended(), Some(Ending::Exited));
    assert_eq!(after.record.slot(built.ids.n), Some(&num(1.0)));
    assert_eq!(after.record.sends().len(), 1);
    assert!(after.effects.iter().any(|e| matches!(e, Effect::Call { .. })));
}

fn id(counter: u64) -> Id {
    Id {
        record: RecordId(9),
        generation: 0,
        counter,
    }
}

/// The record showing `main` after its start, holding `out` sends into
/// `paid` that are out and these told sends, numbered after the `shown`
/// note.
fn holding(built: &Built, out: u64, sends: Vec<Value>) -> Record {
    let mut saved: Saved = start(built).record.save();
    saved.mutations[built.ids.paid.0 as usize].out = (0..out)
        .map(|i| Out {
            id: id(3 + i),
            ext: built.ids.pay,
        })
        .collect();
    let count = sends.len() as u64;
    saved.sends = sends
        .into_iter()
        .enumerate()
        .map(|(i, text)| Sent {
            id: id(3 + out + i as u64),
            send: built.ids.note,
            fields: vec![text],
            cause: None,
        })
        .collect();
    saved.counter = 3 + out + count;
    Record::load(&built.plan, saved).unwrap()
}

#[test]
fn past_the_out_limit_at_the_last_request_lands_nothing() {
    let built = plan_with(Site::Handler, |e, ids| {
        opening(e, ids);
        e.number(3.0).send_into(ids.pay, ids.paid, 1);
    });
    let before = holding(&built, u64::from(MAX_OUT) - 2, vec![]);
    let after = press(&built, &before, built.act);
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.mutations()[built.ids.paid.0 as usize].out.len(), MAX_OUT as usize);
    let before = holding(&built, u64::from(MAX_OUT) - 1, vec![]);
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::ActionCheck);
}

#[test]
fn past_the_send_limit_at_the_last_request_lands_nothing() {
    let built = plan_with(Site::Handler, |e, ids| {
        opening(e, ids);
        e.text("late").send(ids.note, 1);
    });
    let sends = |count: u32| (0..count).map(|_| Value::text("held")).collect::<Vec<_>>();
    let before = holding(&built, 0, sends(MAX_SENDS - 2));
    let after = press(&built, &before, built.act);
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.sends().len(), MAX_SENDS as usize);
    let before = holding(&built, 0, sends(MAX_SENDS - 1));
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::ActionCheck);
}

#[test]
fn past_the_sends_size_at_the_last_request_lands_nothing() {
    // A send of one text of `len` bytes counts `len + 2`.
    let built = plan_with(Site::Handler, |e, ids| {
        opening(e, ids);
        e.text("abc").send(ids.note, 1);
    });
    let early = 2 + "early".len() as u32;
    let late = 2 + "abc".len() as u32;
    // Held sends filling the size but for `room`.
    let filled = |room: u32| {
        let mut left = MAX_SENDS_SIZE - room;
        let mut sends = Vec::new();
        while left > 0 {
            let len = (left - 2).min(65_534);
            sends.push(Value::text("y".repeat(len as usize)));
            left -= len + 2;
        }
        sends
    };
    let before = holding(&built, 0, filled(early + late));
    let after = press(&built, &before, built.act);
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.sends().len(), before.sends().len() + 2);
    let before = holding(&built, 0, filled(early + late - 1));
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::ActionCheck);
}

#[test]
fn past_the_presented_depth_at_the_last_request_lands_nothing() {
    // `main` is presented; the action presents `other` until the stack is
    // full, then once more.
    let deep = |extra: u32| {
        plan_with(Site::Handler, move |e, ids| {
            opening(e, ids);
            for _ in 0..MAX_PRESENTED - 1 + extra {
                e.go(ids.other, false);
            }
        })
    };
    let built = deep(0);
    let before = start(&built).record;
    let after = press(&built, &before, built.act);
    assert_eq!(after.record.ended(), None);
    assert_eq!(after.record.presented().len(), MAX_PRESENTED as usize);
    let built = deep(1);
    let before = start(&built).record;
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::ActionCheck);
}

/// The most effects and numbers one action takes: `MAX_REQUESTS` requests,
/// each a `go` with `replace` (a pop, a present and a note, and two
/// numbers), after a store.
fn replacing(extra: u32) -> Built {
    plan_with(Site::Handler, move |e, ids| {
        e.number(1.0).store(ids.n);
        for _ in 0..MAX_REQUESTS + extra {
            e.go(ids.main, true);
        }
    })
}

#[test]
fn the_most_requests_stay_inside_the_effects_limit_and_one_more_lands_nothing() {
    let built = replacing(0);
    let before = start(&built).record;
    let after = press(&built, &before, built.act);
    assert_eq!(after.record.ended(), None);
    // Each `go` with `replace` pops, presents and notes; then `wake at`.
    assert_eq!(after.effects.len(), 3 * MAX_REQUESTS as usize + 1);
    let built = replacing(1);
    let before = start(&built).record;
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::ActionCheck);
}

#[test]
fn at_the_counters_room_the_most_numbers_fit_and_one_less_room_runs_nothing() {
    let built = replacing(0);
    let at = |counter: u64| {
        let mut saved = start(&built).record.save();
        saved.counter = counter;
        Record::load(&built.plan, saved).unwrap()
    };
    let before = at(MAX_OPEN_COUNTER - MAX_STEP_NUMBERS);
    let after = press(&built, &before, built.act);
    assert_eq!(after.record.ended(), None);
    assert!(after.record.counter() <= MAX_OPEN_COUNTER);
    let before = at(MAX_OPEN_COUNTER - MAX_STEP_NUMBERS + 1);
    nothing_landed(&built, &before, &press(&built, &before, built.act), FaultCode::RecordFull);
}
