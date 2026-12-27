//! Copies and endings (the build plan's sections 2.1 to 2.3, machine spec
//! sections 4 and 7): the open mark and `opened`, a copy given out and the
//! mark that says so, the server acting on a record it gave out, a told
//! send's cause, a forwarded start, the server taking a client's ending,
//! and what loading refuses of the marks and the cause.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    CallId, Cause, Counts, Effect, EntryCounts, Ending, Event, EventKind, FaultCode, Heard, Held, Instance, Known, KnownFact,
    KnownItem, Moment, Owed, OwedEntry, Record, RecordId, Reply, Saved, Side, StepResult, Taken, TaskState, View,
    reset_unsaved, step, take_ending,
};
use primer_plan::limits::{MAX_EFFECTS, MAX_GENERATION, MAX_REQUESTS};
use primer_plan::{
    Builder, DeriveId, EntryId, ExternId, FactId, FactRef, HandlerId, Mode, On, Place, Plan, Presentation, Provides,
    RouterOp, RowId, SlotId, TaskId, TaskSchedule, Value,
};

const VIP: FactId = FactId(0);
const T: TaskId = TaskId(0);
const GO: EntryId = EntryId(0);
const BUMP: EntryId = EntryId(1);
const LONG: i64 = 1_000_000_000;

/// The plan: slot `n` (0); the host fact `vip` (false); route `main`; the
/// told send `seen(v: number)`, made on the server. `show` presents
/// `main`; `bump` adds one to `n`; `tell` sends `seen(n)` twice; the press
/// `post` on `main` sends `seen(n)` once. Entry 0, on the client's event
/// "go", is `do show within 1s else bump`; entry 1, on the server's `api`,
/// is `do bump`. The task `t` (when `vip`, after 100ms) runs `tell`. The
/// task `hold` (when `n >= 1`, after a long time) runs `idle`, which does
/// nothing: it keeps a record open with nothing owed. The program needs the
/// server.
struct Built {
    plan: Plan,
    n: SlotId,
    post: HandlerId,
}

fn built() -> Built {
    let mut b = Builder::new("app", "endings", 1);
    b.needs_server(true);
    let number = b.number();
    let boolean = b.boolean();
    b.fact("vip", boolean, Value::Bool(false));
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let seen = b.declare_told("seen", &[("v", number)], Place::Server);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    let bump = b.action("bump", &[], &[n], |e| {
        e.slot(n).number(1.0).add().store(n);
    });
    let tell = b.action("tell", &[], &[], |e| {
        e.slot(n).send(seen, 1);
        e.slot(n).send(seen, 1);
    });
    let press = b.action("press", &[], &[], |e| {
        e.slot(n).send(seen, 1);
    });
    let post = b.handler(component, "post", &[], press, &[]);
    let go = b.entry(show, &[]);
    b.entry_on_event(go, Place::Client, "go").entry_within(go, 1_000).entry_else(go, bump);
    let api = b.entry(bump, &[]);
    b.entry_on(api, Place::Server, On::Api);
    b.task(
        "t",
        |e| {
            e.fact(VIP);
        },
        TaskSchedule::After(100),
        tell,
    );
    let idle = b.action("idle", &[], &[], |_| {});
    b.task(
        "hold",
        |e| {
            e.slot(n).number(1.0).greater_or_equal();
        },
        TaskSchedule::After(LONG),
        idle,
    );
    Built {
        plan: compiled(b),
        n,
        post,
    }
}

/// The plan as the compiler would write it: each slot a task's condition
/// or an exit condition reads is saved (`save_what_conditions_read`).
fn compiled(b: Builder) -> Plan {
    let mut t = b.finish();
    primer_plan::save_what_conditions_read(&mut t);
    Plan::load(t, &Provides::nothing()).unwrap()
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

fn fact(fact: KnownFact, value: bool, now: i64) -> KnownItem {
    KnownItem::Fact {
        fact,
        value: Value::Bool(value),
        changed: Moment(now),
        became_true: value.then_some(Moment(now)),
    }
}

fn known(items: Vec<KnownItem>) -> EventKind {
    EventKind::Known { items }
}

fn here_and_clear(now: i64) -> EventKind {
    known(vec![fact(KnownFact::Here, true, now), fact(KnownFact::Clear, true, now)])
}

fn start(entry: EntryId) -> EventKind {
    EventKind::Start { entry, fields: vec![] }
}

/// The server's record of entry 0 started there at 0: its `do` owed until
/// 1000.
fn owing(b: &Built) -> Record {
    let record = Record::new(&b.plan, RecordId(3)).unwrap();
    let started = deliver(&b.plan, &record, 0, Side::Server, start(GO));
    assert_eq!(started.record.owed().len(), 1);
    started.record
}

/// The server's record of entry 1 started at 0: `bump` ran, `hold` is
/// armed, and nothing is owed.
fn holding(b: &Built) -> Record {
    let record = Record::new(&b.plan, RecordId(3)).unwrap();
    let started = deliver(&b.plan, &record, 0, Side::Server, start(BUMP));
    assert!(started.record.owed().is_empty());
    assert!(started.record.ended().is_none());
    started.record
}

fn opened(b: &Built, record: &Record, now: i64) -> Record {
    deliver(&b.plan, record, now, Side::Server, EventKind::Opened).record
}

// The open mark and `opened`.

#[test]
fn opened_sets_the_mark_and_runs_nothing() {
    let b = built();
    let record = owing(&b);
    let open = deliver(&b.plan, &record, 10, Side::Server, EventKind::Opened);
    assert!(open.record.is_open());
    assert_eq!(open.record.owed(), record.owed());
    assert_eq!(open.record.generation(), record.generation());
    assert_eq!(open.record.slot(b.n), record.slot(b.n));
    // While open the deadline of what is owed asks for no wake.
    assert_eq!(open.record.wake(), None);
    assert!(open.effects.iter().all(|e| matches!(e, Effect::WakeAt { at: None } | Effect::HandOver)), "{:?}", open.effects);
    // Twice: the second changes nothing but `now`, and is not an error.
    let again = deliver(&b.plan, &open.record, 20, Side::Server, EventKind::Opened);
    assert!(again.record.is_open());
    assert_eq!(again.record.owed(), open.record.owed());
    assert_eq!(again.record.generation(), open.record.generation());
}

#[test]
fn opened_is_dropped_when_stale_on_a_client_or_before_a_start() {
    let b = built();
    let record = owing(&b);
    let stale = Event {
        generation: record.generation() + 1,
        ..event(&b.plan, &record, 10, Side::Server, EventKind::Opened)
    };
    let dropped = step(&b.plan, record.clone(), View::default(), stale);
    assert_eq!((dropped.record, dropped.effects), (record.clone(), vec![]));
    let client = step(&b.plan, record.clone(), View::default(), event(&b.plan, &record, 10, Side::Client, EventKind::Opened));
    assert_eq!((client.record, client.effects), (record, vec![]));
    let fresh = Record::new(&b.plan, RecordId(3)).unwrap();
    let before = step(&b.plan, fresh.clone(), View::default(), event(&b.plan, &fresh, 10, Side::Server, EventKind::Opened));
    assert_eq!((before.record, before.effects), (fresh, vec![]));
}

/// Working choice 18: the mark does not hang on what was owed.
#[test]
fn opened_with_nothing_owed_sets_the_mark() {
    let b = built();
    let record = holding(&b);
    let open = opened(&b, &record, 10);
    assert!(open.is_open());
    assert!(open.owed().is_empty());
    assert_eq!(Record::load(&b.plan, open.save()).unwrap(), open);
}

/// The build plan's 2.2 table, as steps on the server: a deadline counts
/// while the record is only owed, stops counting once it is open, and the
/// generation after each way of being over that this job builds.
#[test]
fn owed_open_and_over_on_the_server() {
    let b = built();
    let record = owing(&b);
    // Only owed: the deadline asks for a wake, and at it the `else` runs and
    // the generation rises (over by deadline).
    assert_eq!(record.wake(), Some(Moment(1_000)));
    let over = deliver(&b.plan, &record, 1_000, Side::Server, EventKind::Wake);
    assert!(over.record.owed().is_empty());
    assert_eq!(over.record.slot(b.n), Some(&Value::number(1.0).unwrap()));
    assert_eq!(over.record.generation(), record.generation() + 1);
    // Every id the step made carries the generation it began with.
    for effect in &over.effects {
        if let Effect::Note { id, .. } = effect {
            assert_eq!(id.generation, record.generation());
        }
    }
    // Open: the deadline does not count. A step long past it keeps it
    // owed, and the generation stays.
    let open = opened(&b, &record, 10);
    let later = deliver(&b.plan, &open, 5_000, Side::Server, known(vec![fact(KnownFact::Here, false, 5_000)]));
    assert_eq!(later.record.owed(), record.owed());
    assert_eq!(later.record.generation(), record.generation());
    assert_eq!(later.record.wake(), None);
    // Over by an ending taken: the generation rises by one (below).
}

// A copy, and the mark that one was given.

#[test]
fn give_marks_the_record_and_the_copy_loads() {
    let b = built();
    let mut server = owing(&b);
    let copy = server.give(&b.plan).unwrap();
    assert!(server.is_given());
    assert!(!copy.is_given() && !copy.is_open());
    assert_eq!(copy.generation(), server.generation());
    assert_eq!(copy.owed(), server.owed());
    assert_eq!(copy.slot(b.n), server.slot(b.n));
    assert_eq!(Record::load(&b.plan, copy.save()).unwrap(), copy);
    assert_eq!(Record::load(&b.plan, server.save()).unwrap(), server);
    // A record that has not started has nothing to give out: not marked.
    let mut fresh = Record::new(&b.plan, RecordId(4)).unwrap();
    let copy = fresh.give(&b.plan).unwrap();
    assert!(!fresh.is_given());
    assert_eq!(copy, fresh);
    // `opened` clears it: the copy given out is the one opened.
    let open = opened(&b, &server, 10);
    assert!(open.is_open() && !open.is_given());
}

/// Working choice 24: a copy of an open record is open, and an open record
/// is not marked given.
#[test]
fn give_on_an_open_record_gives_an_open_copy_and_no_mark() {
    let b = built();
    let mut open = opened(&b, &owing(&b), 10);
    let copy = open.give(&b.plan).unwrap();
    assert!(!open.is_given());
    assert!(copy.is_open() && !copy.is_given());
    assert_eq!(Record::load(&b.plan, copy.save()).unwrap(), copy);
    // A record only owed gives a copy that is not open.
    let mut owed = owing(&b);
    assert!(!owed.give(&b.plan).unwrap().is_open());
    assert!(owed.is_given());
}

/// A copy given from an open record whose owed deadline passed while it was
/// open loads, and a client's `arrive` keeps the `do` owed: its deadline did
/// not count. Once she is here and clear it runs.
#[test]
fn a_copy_of_an_open_record_keeps_a_late_do_on_arrive() {
    let b = built();
    let open = opened(&b, &owing(&b), 10);
    let mut late = deliver(&b.plan, &open, 5_000, Side::Server, known(vec![fact(KnownFact::Here, false, 5_000)])).record;
    let copy = late.give(&b.plan).unwrap();
    assert!(copy.is_open());
    assert_eq!(Record::load(&b.plan, copy.save()).unwrap(), copy);
    let arrived = deliver(&b.plan, &copy, 5_010, Side::Client, EventKind::Arrive { items: vec![], given: Vec::new() });
    assert_eq!(arrived.record.owed(), copy.owed());
    assert!(arrived.record.ended().is_none());
    let shown = deliver(&b.plan, &arrived.record, 5_020, Side::Client, here_and_clear(5_020));
    assert_eq!(shown.record.presented().len(), 1);
    assert!(shown.record.owed().is_empty());
}

/// A copy given from a record only owed is not open: rule 8 still drops
/// what came owed and is late on `arrive`, and its `else` does not run.
#[test]
fn a_copy_of_a_record_only_owed_still_drops_late_on_arrive() {
    let b = built();
    let mut owed = owing(&b);
    let copy = owed.give(&b.plan).unwrap();
    assert!(!copy.is_open());
    let arrived = deliver(&b.plan, &copy, 2_000, Side::Client, EventKind::Arrive { items: vec![], given: Vec::new() });
    assert!(arrived.record.owed().is_empty());
    assert_eq!(arrived.record.slot(b.n), Some(&Value::number(0.0).unwrap()));
}

/// A copy of a forwarded start is open: it loads, and its `arrive` on a
/// client that can present runs the `do`.
#[test]
fn a_copy_of_a_forwarded_start_loads_and_runs_its_do_on_arrive() {
    let b = built();
    let mut k = host_known(&b);
    k.learn(fact(KnownFact::Here, true, 40));
    k.learn(fact(KnownFact::Clear, true, 40));
    let (mut server, _, _) = Record::forwarded(&b.plan, &Counts::new(&b.plan), RecordId(5), &k, &Held::default(), GO, vec![], false, Moment(40)).unwrap();
    let copy = server.give(&b.plan).unwrap();
    assert!(copy.is_open() && !server.is_given());
    assert_eq!(Record::load(&b.plan, copy.save()).unwrap(), copy);
    let arrived = deliver(
        &b.plan,
        &copy,
        50,
        Side::Client,
        EventKind::Arrive {
            items: vec![fact(KnownFact::Here, true, 40), fact(KnownFact::Clear, true, 40)],
            given: Vec::new(),
        },
    );
    assert_eq!(arrived.record.presented().len(), 1);
    assert!(arrived.record.owed().is_empty());
}

/// Working choice 19: the server acting on a record it gave out and has
/// not heard opened voids the copy, once in a step.
#[test]
fn the_server_acting_on_a_given_record_raises_the_generation_once() {
    let b = built();
    let mut server = owing(&b);
    // `vip` at 900 arms `t`, due at 1000, when the owed `do`'s deadline
    // also comes.
    let armed = deliver(&b.plan, &server, 900, Side::Server, known(vec![fact(KnownFact::Fact(VIP), true, 900)]));
    assert_eq!(armed.record.generation(), server.generation());
    server = armed.record;
    let _copy = server.give(&b.plan).unwrap();
    // A step that runs nothing does not raise it.
    let quiet = deliver(&b.plan, &server, 950, Side::Server, known(vec![fact(KnownFact::Here, false, 950)]));
    assert_eq!(quiet.record.generation(), server.generation());
    assert!(quiet.record.is_given());
    // At 1000 the task's action and the `else` both commit: one rise.
    let woken = deliver(&b.plan, &quiet.record, 1_000, Side::Server, EventKind::Wake);
    assert_eq!(woken.record.generation(), server.generation() + 1);
    assert!(!woken.record.is_given());
    assert_eq!(woken.record.sends().len(), 2);
}

#[test]
fn the_server_acting_keeps_what_is_owed_under_the_new_generation() {
    let b = built();
    let server = owing(&b);
    let armed = deliver(&b.plan, &server, 800, Side::Server, known(vec![fact(KnownFact::Fact(VIP), true, 800)]));
    let mut given = armed.record;
    let _copy = given.give(&b.plan).unwrap();
    // `t` fires at 900, before the deadline: only the task acts.
    let woken = deliver(&b.plan, &given, 900, Side::Server, EventKind::Wake);
    assert_eq!(woken.record.generation(), given.generation() + 1);
    assert_eq!(woken.record.owed(), given.owed());

    // Never given: the same firing raises nothing.
    let never = deliver(&b.plan, &armed_at(&b, 800), 900, Side::Server, EventKind::Wake);
    assert_eq!(never.record.generation(), 0);
    // Given and opened: nothing either.
    let mut open = armed_at(&b, 800);
    let _copy = open.give(&b.plan).unwrap();
    let open = opened(&b, &open, 850);
    let fired = deliver(&b.plan, &open, 900, Side::Server, EventKind::Wake);
    assert_eq!(fired.record.sends().len(), 2);
    assert_eq!(fired.record.generation(), 0);
    assert!(fired.record.is_open());
}

/// The server's record owing entry 0, with `t` armed at `at`.
fn armed_at(b: &Built, at: i64) -> Record {
    deliver(&b.plan, &owing(b), at, Side::Server, known(vec![fact(KnownFact::Fact(VIP), true, at)])).record
}

// A send's cause (working choice 22).

#[test]
fn a_tasks_sends_carry_their_cause_the_same_on_every_copy() {
    let b = built();
    let mut server = armed_at(&b, 800);
    let copy = server.give(&b.plan).unwrap();
    // `after 100ms`, armed at 800: one arming fires once, so the arming
    // names it, however late it fires.
    let cause = |index| {
        Some(Cause {
            task: T,
            armed: Moment(800),
            due: Moment(800),
            index,
        })
    };
    let causes = |record: &Record| record.sends().iter().map(|s| s.cause).collect::<Vec<_>>();
    // The server fires `t` at its due moment.
    let on_server = deliver(&b.plan, &server, 900, Side::Server, EventKind::Wake);
    assert_eq!(causes(&on_server.record), vec![cause(0), cause(1)]);
    // Two copies fire it, one at the due moment and one later.
    let first = deliver(&b.plan, &copy, 900, Side::Client, EventKind::Wake);
    let second = deliver(&b.plan, &copy, 950, Side::Client, known(vec![fact(KnownFact::Here, false, 950)]));
    assert_eq!(causes(&first.record), causes(&on_server.record));
    assert_eq!(causes(&second.record), causes(&on_server.record));
    assert!(matches!(second.record.task(T).unwrap().state, TaskState::Spent));
}

#[test]
fn a_send_from_a_press_has_no_cause() {
    let b = built();
    let record = Record::new(&b.plan, RecordId(3)).unwrap();
    let started = deliver(&b.plan, &record, 0, Side::Client, start(GO));
    let shown = deliver(&b.plan, &started.record, 10, Side::Client, here_and_clear(10));
    assert_eq!(shown.record.presented().len(), 1);
    let pressed = deliver(
        &b.plan,
        &shown.record,
        20,
        Side::Client,
        EventKind::Scene {
            instance: shown.record.presented()[0].instance,
            path: vec![],
            heard: Heard::Handler(b.post),
            values: vec![],
        },
    );
    assert_eq!(pressed.record.sends().len(), 1);
    assert_eq!(pressed.record.sends()[0].cause, None);
}

/// Working choice 22, amended: two beats of one `every` arming name their
/// sends apart, and a copy that fires a beat late names it as the server
/// does.
#[test]
fn every_beat_has_its_own_cause() {
    let mut b = Builder::new("app", "beats", 1);
    b.needs_server(true);
    let number = b.number();
    let seen = b.declare_told("seen", &[("v", number)], Place::Server);
    let tick = b.action("tick", &[], &[], |e| {
        e.number(1.0).send(seen, 1);
    });
    let idle = b.action("idle", &[], &[], |_| {});
    let api = b.entry(idle, &[]);
    b.entry_on(api, Place::Server, On::Api);
    b.task(
        "e",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::Every(100),
        tick,
    );
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    // `e` is armed by the start at 0: its beats come due at 100 and 200.
    let mut armed = deliver(&plan, &Record::new(&plan, RecordId(3)).unwrap(), 0, Side::Server, start(EntryId(0))).record;
    let copy = armed.give(&plan).unwrap();
    let first = deliver(&plan, &armed, 100, Side::Server, EventKind::Wake).record;
    let second = deliver(&plan, &first, 200, Side::Server, EventKind::Wake).record;
    let causes: Vec<_> = second.sends().iter().map(|s| s.cause.unwrap()).collect();
    assert_eq!(causes.len(), 2);
    assert_eq!((causes[0].armed, causes[0].due), (Moment(0), Moment(100)));
    assert_eq!((causes[1].armed, causes[1].due), (Moment(0), Moment(200)));
    assert_ne!(causes[0], causes[1]);
    // A copy fires the first beat at 150: the same cause as the server's.
    let late = deliver(&plan, &copy, 150, Side::Client, known(vec![fact(KnownFact::Here, false, 150)])).record;
    assert_eq!(late.sends().iter().map(|s| s.cause.unwrap()).collect::<Vec<_>>(), vec![causes[0]]);
}

/// A plan whose task `t` (when `vip`; `every 100ms` when `every`, else
/// `after` the moment in the fact `at`, an `option<moment>`) runs `nudge`, which
/// presents `main` and sends `seen(1)`, so it needs a client. The task
/// `open`, due only after a long time, keeps the record open. Entry 0, on
/// the server's `api`, does nothing.
fn waiting_plan(every: bool) -> (Plan, FactId, FactId) {
    let mut b = Builder::new("app", "waiting", 1);
    b.needs_server(true);
    let number = b.number();
    let boolean = b.boolean();
    let moment = b.moment();
    let maybe = b.optional(moment);
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let at = b.fact("at", maybe, Value::None);
    let seen = b.declare_told("seen", &[("v", number)], Place::Server);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let nudge = b.action("nudge", &[], &[], |e| {
        e.go(main, false);
        e.number(1.0).send(seen, 1);
    });
    let idle = b.action("idle", &[], &[], |_| {});
    let api = b.entry(idle, &[]);
    b.entry_on(api, Place::Server, On::Api);
    let read_at = |e: &mut primer_plan::Emitter| {
        e.fact(at);
    };
    b.task(
        "t",
        |e| {
            e.fact(vip);
        },
        if every { TaskSchedule::Every(100) } else { TaskSchedule::AfterMoment(&read_at) },
        nudge,
    );
    b.task(
        "open",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(LONG),
        idle,
    );
    (Plan::load(b.finish(), &Provides::nothing()).unwrap(), vip, at)
}

/// The causes one firing gets on a copy that runs it at once, at 100, and
/// on a copy that waits as due at 100 and runs it at 150, for a task armed
/// at 0 that comes due at 100.
fn causes_run_at_once_and_after_waiting(plan: &Plan, vip: FactId, at: FactId) -> (Vec<Cause>, Vec<Cause>) {
    let started = deliver(plan, &Record::new(plan, RecordId(3)).unwrap(), 0, Side::Server, start(EntryId(0)));
    let moment = KnownItem::Fact {
        fact: KnownFact::Fact(at),
        value: Value::some(Value::Moment(100)),
        changed: Moment(0),
        became_true: None,
    };
    let armed = deliver(plan, &started.record, 0, Side::Server, known(vec![fact(KnownFact::Fact(vip), true, 0), moment]));
    let mut server = armed.record;
    let copy = server.give(plan).unwrap();
    let causes = |record: &Record| record.sends().iter().map(|s| s.cause.unwrap()).collect::<Vec<_>>();
    let at_once = deliver(plan, &copy, 100, Side::Client, here_and_clear(100)).record;
    let away = deliver(plan, &copy, 100, Side::Client, known(vec![fact(KnownFact::Here, false, 100)])).record;
    assert!(matches!(away.task(T).unwrap().state, TaskState::Due { .. }), "{:?}", away.task(T));
    assert!(away.sends().is_empty());
    let later = deliver(plan, &away, 150, Side::Client, here_and_clear(150)).record;
    (causes(&at_once), causes(&later))
}

/// Working choice 22, final form: a cause reads only what every copy still
/// holds in every state its firing passes through. The same firing of an
/// `after` a moment task, run at once on one copy and after waiting as due
/// on another, names its send the same way, and so does an `every` beat.
#[test]
fn a_firing_that_waited_as_due_names_its_send_as_one_run_at_once() {
    let (plan, vip, at) = waiting_plan(false);
    let (at_once, later) = causes_run_at_once_and_after_waiting(&plan, vip, at);
    assert_eq!(at_once.len(), 1);
    assert_eq!(at_once, later);
    assert_eq!((at_once[0].armed, at_once[0].due), (Moment(0), Moment(0)));

    let (plan, vip, at) = waiting_plan(true);
    let (at_once, later) = causes_run_at_once_and_after_waiting(&plan, vip, at);
    assert_eq!(at_once.len(), 1);
    assert_eq!(at_once, later);
    assert_eq!((at_once[0].armed, at_once[0].due), (Moment(0), Moment(100)));
}

/// A plan whose task `t` (when `vip`, keyed by `key`, on `schedule`) runs
/// `tell`, which sends `seen(1)`; the fact `at` (`option<moment>`) is its moment
/// for `after` a moment. The task `open`, due only after a long time, keeps
/// the record open. Entry 0, on the server's `api`, does nothing.
fn telling_plan(schedule: u64) -> (Plan, FactId, FactId, FactId) {
    let mut b = Builder::new("app", "telling", 1);
    let number = b.number();
    let boolean = b.boolean();
    let text = b.text();
    let moment = b.moment();
    let maybe = b.optional(moment);
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let key = b.fact("key", text, Value::text("a"));
    let at = b.fact("at", maybe, Value::None);
    let seen = b.declare_told("seen", &[("v", number)], Place::Server);
    let tell = b.action("tell", &[], &[], |e| {
        e.number(1.0).send(seen, 1);
    });
    let idle = b.action("idle", &[], &[], |_| {});
    let api = b.entry(idle, &[]);
    b.entry_on(api, Place::Server, On::Api);
    let read_at = |e: &mut primer_plan::Emitter| {
        e.fact(at);
    };
    let task = b.task(
        "t",
        |e| {
            e.fact(vip);
        },
        match schedule {
            0 => TaskSchedule::After(30),
            1 => TaskSchedule::AfterMoment(&read_at),
            2 => TaskSchedule::Every(20),
            _ => TaskSchedule::Change,
        },
        tell,
    );
    b.task_key(task, |e| {
        e.fact(key);
    });
    b.task(
        "open",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(LONG),
        idle,
    );
    (Plan::load(b.finish(), &Provides::nothing()).unwrap(), vip, key, at)
}

fn causes(record: &Record) -> Vec<Cause> {
    record.sends().iter().filter_map(|s| s.cause).collect()
}

/// Working choice 22: a task that fired at a moment, went false and true
/// again at that moment, and fired again later names the two firings
/// apart, though both armings were made at the same moment.
#[test]
fn two_armings_at_one_moment_name_their_firings_apart() {
    let (plan, vip, _, _) = telling_plan(3);
    let started = deliver(&plan, &Record::new(&plan, RecordId(3)).unwrap(), 0, Side::Server, start(EntryId(0)));
    let vip_is = |record: &Record, now: i64, on: bool| {
        deliver(&plan, record, now, Side::Server, known(vec![fact(KnownFact::Fact(vip), on, now)])).record
    };
    let first = vip_is(&started.record, 10, true);
    assert_eq!(causes(&first).len(), 1);
    let again = vip_is(&vip_is(&first, 10, false), 10, true);
    assert!(matches!(again.task(T).unwrap().state, TaskState::Armed { at: Moment(10), .. }));
    let second = vip_is(&again, 11, true);
    let both = causes(&second);
    assert_eq!(both.len(), 2);
    assert_eq!((both[0].armed, both[0].due), (Moment(10), Moment(10)));
    assert_eq!((both[1].armed, both[1].due), (Moment(10), Moment(11)));
    assert_ne!(both[0], both[1]);
}

/// Working choice 22 over random histories of one record: no two firings
/// of one task get the same task, arming and due moment, on any schedule,
/// with many events at one moment so that armings are made at the moment
/// of a firing.
#[test]
fn no_two_firings_of_a_task_share_a_cause() {
    let mut state: u64 = 0x5eed_ca05;
    let mut next = move |n: u64| {
        state ^= state << 13;
        state ^= state >> 7;
        state ^= state << 17;
        state % n
    };
    let (mut firings, mut same_moment) = (0, 0);
    for walk in 0..400u64 {
        let schedule = walk % 4;
        let (plan, vip, key, at) = telling_plan(schedule);
        let side = if walk % 3 == 0 { Side::Client } else { Side::Server };
        let mut record = deliver(&plan, &Record::new(&plan, RecordId(3)).unwrap(), 0, side, start(EntryId(0))).record;
        let mut now = 0;
        let mut seen: Vec<Cause> = Vec::new();
        for _ in 0..40 {
            // Mostly the same moment or a little later; sometimes the wake,
            // short of the task `open`'s due moment, which would end the
            // record.
            now += [0, 0, 1, 5, 25][next(5) as usize];
            let item = match next(4) {
                0 => fact(KnownFact::Fact(vip), next(3) != 0, now),
                1 => KnownItem::Fact {
                    fact: KnownFact::Fact(key),
                    value: Value::text(["a", "b"][next(2) as usize]),
                    changed: Moment(now),
                    became_true: None,
                },
                2 => KnownItem::Fact {
                    fact: KnownFact::Fact(at),
                    value: Value::some(Value::Moment(now + next(40) as i64 - 10)),
                    changed: Moment(now),
                    became_true: None,
                },
                _ => fact(KnownFact::Here, true, now),
            };
            let kind = match record.wake() {
                Some(wake) if next(3) == 0 && wake.0 >= now && wake.0 < LONG => {
                    now = wake.0;
                    EventKind::Wake
                }
                _ => known(vec![item]),
            };
            let result = deliver(&plan, &record, now, side, kind);
            assert!(result.record.ended().is_none(), "ended {:?} at {now}", result.record.ended());
            let ids: Vec<_> = result.record.sends().iter().map(|s| s.id).collect();
            for cause in causes(&result.record) {
                assert!(!seen.contains(&cause), "{cause:?} twice, schedule {schedule}");
                assert!(cause.due >= cause.armed);
                if cause.due > cause.armed && schedule != 2 {
                    same_moment += 1;
                }
                seen.push(cause);
                firings += 1;
            }
            // Delivered, so each send is seen once.
            record = result.record.delivered(&ids);
        }
    }
    assert!(firings > 500, "only {firings} firings");
    assert!(same_moment > 10, "only {same_moment} firings of an arming made at a firing's moment");
}

// A forwarded start.

fn host_known(b: &Built) -> Known {
    Known::start(b.plan.tables()).unwrap()
}

#[test]
fn a_forwarded_start_is_open_owes_its_do_and_is_counted() {
    let b = built();
    let counts = Counts::new(&b.plan);
    let (record, after, effects) =
        Record::forwarded(&b.plan, &counts, RecordId(5), &host_known(&b), &Held::default(), GO, vec![], false, Moment(40)).unwrap();
    assert_eq!(Record::load(&b.plan, record.save()).unwrap(), record);
    // The step that settles it ran nothing: no note, no `started` of its own.
    assert!(effects.iter().all(|e| matches!(e, Effect::WakeAt { at: None } | Effect::HandOver)), "{effects:?}");
    assert!(record.is_open() && !record.is_given());
    assert_eq!(record.entry(), Some(GO));
    assert_eq!(
        record.owed(),
        &Owed {
            entry: Some(OwedEntry {
                args: vec![],
                from: Moment(40),
            }),
            tasks: vec![],
        }
    );
    assert!(record.presented().is_empty() && record.sends().is_empty());
    // While open, its deadline asks for no wake.
    assert_eq!(record.wake(), None);
    let e = &after.entries[0];
    assert_eq!((e.starts, e.last_start, e.open), (1, Some(Moment(40)), true));
    assert_eq!(Counts::load(&b.plan, after.clone()), Ok(after));
}

#[test]
fn a_forwarded_start_refuses_what_begin_would() {
    let b = built();
    let counts = Counts::new(&b.plan);
    let k = host_known(&b);
    let refused = |counts: &Counts, entry: EntryId, fields: Vec<Value>| {
        Record::forwarded(&b.plan, counts, RecordId(5), &k, &Held::default(), entry, fields, false, Moment(40)).unwrap_err().code
    };
    // An entry the server starts, one the plan lacks, fields the action
    // does not take, counts for another plan.
    assert_eq!(refused(&counts, BUMP, vec![]), FaultCode::RecordMismatch);
    assert_eq!(refused(&counts, EntryId(9), vec![]), FaultCode::RecordMismatch);
    assert_eq!(refused(&counts, GO, vec![Value::Bool(true)]), FaultCode::RecordMismatch);
    let other = Counts {
        plan: primer_plan::PlanName(1),
        ..counts.clone()
    };
    assert_eq!(refused(&other, GO, vec![]), FaultCode::RecordMismatch);
    // Counts that say another entry's record is open, which load: one
    // Experience is open at a time on the server's counts too.
    let mut open = counts.clone();
    open.now = Some(Moment(0));
    open.entries[1] = EntryCounts {
        starts: 1,
        last_start: Some(Moment(0)),
        first_shown: None,
        open: true,
        said: true,
    };
    assert!(Counts::load(&b.plan, open.clone()).is_ok());
    assert_eq!(refused(&open, GO, vec![]), FaultCode::RecordMismatch);
    // And counts after a forwarded start of this entry, still open.
    let (_, after, _) = Record::forwarded(&b.plan, &counts, RecordId(5), &k, &Held::default(), GO, vec![], false, Moment(40)).unwrap();
    assert_eq!(refused(&after, GO, vec![]), FaultCode::RecordMismatch);
    // What is known later than `now`.
    let mut late = k.clone();
    late.learn(fact(KnownFact::Here, true, 50));
    assert_eq!(
        Record::forwarded(&b.plan, &counts, RecordId(5), &late, &Held::default(), GO, vec![], false, Moment(40)).unwrap_err().code,
        FaultCode::RecordMismatch
    );
}

/// What the host hands in is measured and refused before anything copies
/// it, as `begin` refuses it: `here` nested 100,000 deep, which no copy
/// could make on a 2 MiB stack (a phone's secondary thread) without
/// overflowing it, is refused `record.mismatch`.
#[test]
fn a_forwarded_start_refuses_what_is_known_before_it_copies_it() {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(|| {
            let b = built();
            let counts = Counts::new(&b.plan);
            let mut deep = host_known(&b);
            let mut here = Value::Bool(true);
            for _ in 0..100_000 {
                here = Value::some(here);
            }
            deep.here.value = here;
            let refused = Record::forwarded(&b.plan, &counts, RecordId(5), &deep, &Held::default(), GO, vec![], false, Moment(40)).err().map(|fault| fault.code);
            assert_eq!(refused, Some(FaultCode::RecordMismatch));
        })
        .unwrap()
        .join()
        .unwrap();
}

/// The plan a forwarded start settles on: entry 0, on the client's "go",
/// `do show within 1s`, exits when `gone`; the task `delayed` (when
/// `later`, after 100ms) and the task `instant` (when `ready`, on change)
/// each run `tell`, which sends `seen(1)` once.
struct Forwarding {
    plan: Plan,
    later: FactId,
    ready: FactId,
    gone: FactId,
}

fn forwarding() -> Forwarding {
    let mut b = Builder::new("app", "forwarding", 1);
    b.needs_server(true);
    let number = b.number();
    let boolean = b.boolean();
    let later = b.fact("later", boolean, Value::Bool(false));
    let ready = b.fact("ready", boolean, Value::Bool(false));
    let gone = b.fact("gone", boolean, Value::Bool(false));
    let seen = b.declare_told("seen", &[("v", number)], Place::Server);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    let tell = b.action("tell", &[], &[], |e| {
        e.number(1.0).send(seen, 1);
    });
    let go = b.entry(show, &[&|e: &mut primer_plan::Emitter| {
        e.fact(gone);
    }]);
    b.entry_on_event(go, Place::Client, "go").entry_within(go, 1_000);
    b.task(
        "delayed",
        |e| {
            e.fact(later);
        },
        TaskSchedule::After(100),
        tell,
    );
    b.task(
        "instant",
        |e| {
            e.fact(ready);
        },
        TaskSchedule::Change,
        tell,
    );
    Forwarding {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        later,
        ready,
        gone,
    }
}

/// The forwarded start at 40, with `fact` known true at 40.
fn forward(f: &Forwarding, fact_true: FactId) -> (Record, Counts, Vec<Effect>) {
    let mut k = Known::start(f.plan.tables()).unwrap();
    k.learn(fact(KnownFact::Fact(fact_true), true, 40));
    Record::forwarded(&f.plan, &Counts::new(&f.plan), RecordId(5), &k, &Held::default(), GO, vec![], false, Moment(40)).unwrap()
}

/// Working choice 12, amended: what a forwarded start arms is armed, and
/// the wake is asked for.
#[test]
fn a_forwarded_start_arms_what_its_start_arms() {
    let f = forwarding();
    let (record, after, effects) = forward(&f, f.later);
    assert!(matches!(record.task(TaskId(0)).unwrap().state, TaskState::Armed { at: Moment(40), .. }));
    assert_eq!(record.wake(), Some(Moment(140)));
    assert!(effects.contains(&Effect::WakeAt { at: Some(Moment(140)) }), "{effects:?}");
    assert!(record.is_open() && record.owed().entry.is_some());
    assert!(after.entries[0].open);
    assert_eq!(Record::load(&f.plan, record.save()).unwrap(), record);
}

/// A task that needs no client and is due at once fires on the server, and
/// its send carries its cause.
#[test]
fn a_forwarded_start_fires_a_task_due_at_once() {
    let f = forwarding();
    let (record, _, _) = forward(&f, f.ready);
    assert_eq!(record.sends().len(), 1);
    assert_eq!(
        record.sends()[0].cause,
        Some(Cause {
            task: TaskId(1),
            armed: Moment(40),
            due: Moment(40),
            index: 0,
        })
    );
    assert!(matches!(record.task(TaskId(1)).unwrap().state, TaskState::Spent));
    // Open: the firing raises nothing, and the `do` stays owed.
    assert_eq!(record.generation(), 0);
    assert!(record.owed().entry.is_some());
    assert_eq!(Record::load(&f.plan, record.save()).unwrap(), record);
}

/// An exit that holds at once ends the record, with its effects, and the
/// counts say no record of the entry is open.
#[test]
fn a_forwarded_start_whose_exit_holds_ends() {
    let f = forwarding();
    let (record, after, effects) = forward(&f, f.gone);
    assert_eq!(record.ended(), Some(Ending::Exited));
    assert!(!record.is_open());
    assert!(effects.contains(&Effect::End { reason: Ending::Exited }), "{effects:?}");
    let e = &after.entries[0];
    assert_eq!((e.starts, e.open), (1, false));
    assert_eq!(Record::load(&f.plan, record.save()).unwrap(), record);
}

// The ending.

/// The server's record open for a copy it gave out, and that copy.
fn given_and_opened(b: &Built) -> (Record, Record) {
    let mut server = owing(b);
    let copy = server.give(&b.plan).unwrap();
    (opened(b, &server, 10), copy)
}

/// The copy taken by a client at 20, shown, and closed at 30: it has ended,
/// with nothing presented, owed or out.
fn ended_copy(b: &Built, copy: &Record) -> Record {
    let shown = deliver(&b.plan, copy, 20, Side::Client, here_and_clear(20));
    assert_eq!(shown.record.presented().len(), 1);
    let closed = deliver(
        &b.plan,
        &shown.record,
        30,
        Side::Client,
        EventKind::Closed {
            instance: shown.record.presented()[0].instance,
        },
    );
    assert_eq!(closed.record.ended(), Some(Ending::Finished));
    closed.record
}

#[test]
fn the_first_ending_is_taken_and_every_other_dropped() {
    let b = built();
    let (server, copy) = given_and_opened(&b);
    let ending = ended_copy(&b, &copy);
    let Taken::Record(taken) = take_ending(&b.plan, &server, ending.clone()) else {
        panic!("not taken");
    };
    assert_eq!(taken.generation(), server.generation() + 1);
    assert!(!taken.is_open() && !taken.is_given());
    assert_eq!(taken.ended(), Some(Ending::Finished));
    assert_eq!(Record::load(&b.plan, taken.save()).unwrap(), taken);
    // A repeat of the first, and a second for the same generation from
    // another copy, find the server's record moved on.
    assert_eq!(take_ending(&b.plan, &taken, ending.clone()), Taken::Dropped);
    let other = ended_copy(&b, &copy);
    assert_eq!(take_ending(&b.plan, &taken, other), Taken::Dropped);
}

#[test]
fn a_stale_ending_or_one_for_a_record_only_owed_is_dropped() {
    let b = built();
    let (server, copy) = given_and_opened(&b);
    let ending = ended_copy(&b, &copy);
    // The server's record moved on by its own deadline.
    let mut moved = server.clone().save();
    moved.generation += 1;
    let moved = Record::load(&b.plan, moved).unwrap();
    assert_eq!(take_ending(&b.plan, &moved, ending.clone()), Taken::Dropped);
    // Owed but never opened.
    let mut owed = owing(&b);
    let copy = owed.give(&b.plan).unwrap();
    let ending = ended_copy(&b, &copy);
    assert_eq!(take_ending(&b.plan, &owed, ending), Taken::Dropped);
}

#[test]
fn an_ending_that_still_shows_or_owes_is_dropped() {
    let b = built();
    let (server, copy) = given_and_opened(&b);
    // Still owing (taken, nothing run yet).
    assert_eq!(take_ending(&b.plan, &server, copy.clone()), Taken::Dropped);
    // Still showing.
    let shown = deliver(&b.plan, &copy, 20, Side::Client, here_and_clear(20));
    assert_eq!(take_ending(&b.plan, &server, shown.record), Taken::Dropped);
}

#[test]
fn a_taken_ending_keeps_the_copys_tasks_as_armed() {
    let b = built();
    let mut server = owing(&b);
    let copy = server.give(&b.plan).unwrap();
    let server = opened(&b, &server, 10);
    // The copy shows, learns `vip` (arming `t` at 25), closes, and stays
    // open on the armed task.
    let shown = deliver(&b.plan, &copy, 20, Side::Client, here_and_clear(20));
    let vip = deliver(&b.plan, &shown.record, 25, Side::Client, known(vec![fact(KnownFact::Fact(VIP), true, 25)]));
    let closed = deliver(
        &b.plan,
        &vip.record,
        30,
        Side::Client,
        EventKind::Closed {
            instance: vip.record.presented()[0].instance,
        },
    );
    assert!(closed.record.ended().is_none());
    let Taken::Record(taken) = take_ending(&b.plan, &server, closed.record.clone()) else {
        panic!("not taken");
    };
    assert_eq!(taken.tasks(), closed.record.tasks());
    assert!(matches!(taken.task(T).unwrap().state, TaskState::Armed { at: Moment(25), .. }));
}

#[test]
fn an_ending_at_the_generations_bound_ends_the_record_full() {
    let b = built();
    let (server, copy) = given_and_opened(&b);
    let at_bound = |record: &Record| {
        let mut saved = record.save();
        saved.generation = MAX_GENERATION;
        Record::load(&b.plan, saved).unwrap()
    };
    let server = at_bound(&server);
    let ending = at_bound(&ended_copy(&b, &copy));
    let Taken::Full { record, effects } = take_ending(&b.plan, &server, ending) else {
        panic!("not full");
    };
    assert_eq!(record.ended(), Some(Ending::Fault(FaultCode::RecordFull)));
    assert_eq!(record.generation(), MAX_GENERATION);
    assert!(effects.contains(&Effect::End {
        reason: Ending::Fault(FaultCode::RecordFull)
    }));
    assert_eq!(Record::load(&b.plan, record.save()).unwrap(), record);
}

// Loading.

#[test]
fn loading_refuses_the_marks_and_causes_no_step_leaves() {
    let b = built();
    let refused = |saved: Saved| Record::load(&b.plan, saved).unwrap_err().code;
    // `open` on an ended record.
    let ended = ended_copy(&b, &given_and_opened(&b).1);
    let mut s = ended.save();
    s.open = true;
    assert_eq!(refused(s), FaultCode::RecordMismatch);
    // `given` on an ended record, and on one not started.
    let mut s = ended.save();
    s.given = true;
    assert_eq!(refused(s), FaultCode::RecordMismatch);
    let mut s = Record::new(&b.plan, RecordId(3)).unwrap().save();
    s.given = true;
    assert_eq!(refused(s), FaultCode::RecordMismatch);
    // A cause for a task the plan lacks, or past an action's sends.
    let fired = deliver(&b.plan, &armed_at(&b, 800), 900, Side::Server, EventKind::Wake).record;
    let mut s = fired.save();
    s.sends[0].cause = Some(Cause {
        task: TaskId(2),
        armed: Moment(800),
        due: Moment(800),
        index: 0,
    });
    assert_eq!(refused(s), FaultCode::RecordMismatch);
    let mut s = fired.save();
    s.sends[0].cause = Some(Cause {
        task: T,
        armed: Moment(800),
        due: Moment(800),
        index: MAX_REQUESTS,
    });
    assert_eq!(refused(s), FaultCode::RecordMismatch);
    // A cause come due before it was armed.
    let mut s = fired.save();
    s.sends[0].cause.as_mut().unwrap().due = Moment(799);
    assert_eq!(refused(s), FaultCode::RecordMismatch);
    let mut s = fired.save();
    s.sends[0].cause.as_mut().unwrap().due = Moment(900);
    assert!(Record::load(&b.plan, s).is_ok());
    let mut s = fired.save();
    s.sends[0].cause.as_mut().unwrap().index = MAX_REQUESTS - 1;
    assert!(Record::load(&b.plan, s).is_ok());
    // Open with what is owed past its deadline loads, and so does a record
    // owing an action that needs no client while open; neither loads shut.
    let open = opened(&b, &owing(&b), 10);
    let late = deliver(&b.plan, &open, 5_000, Side::Server, known(vec![fact(KnownFact::Here, false, 5_000)])).record;
    let mut shut = late.save();
    shut.open = false;
    assert_eq!(refused(shut), FaultCode::RecordMismatch);
    let mut bumping = holding(&b).save();
    bumping.owed.entry = Some(OwedEntry {
        args: vec![],
        from: Moment(0),
    });
    let mut open = bumping.clone();
    open.open = true;
    assert!(Record::load(&b.plan, open).is_ok());
    assert_eq!(refused(bumping), FaultCode::RecordMismatch);
}

// What an ending and a copy carry: saved slots and armed waits, every
// other slot at its starting value.

const HOLD: i64 = 10_000;

/// A plan with a router `nav` and one stack route `page` (push), which
/// shows `Page`. The slot `kept` (a number, 0) is the author's `persist`;
/// `loose` (a number, 0) and `answered` (a boolean, false) are not saved.
/// The derives marked as facts `fresh = not answered` and `done =
/// answered`, and `since_fresh = since(fresh)`. The mutation `stored` of
/// the answered send `save`, and the read `look` of the source `check`,
/// which asks while `kept >= 1`. The press `work` on `Page` stores `kept =
/// 1`, `loose = 5` and `answered = true` and sends `save` into `stored`;
/// the press `finish` empties the stack. Entry 0, on the client's "go", is
/// `do open within 1s`, which pushes `page`; entry 1, on the server's
/// `api`, is `do serve`, which stores `kept = 7` and `loose = 7`. The task
/// `hold` (when true, after `HOLD`) runs `open`, so it needs a client; the
/// task `wait` (when `kept >= 1`, after 5s) and the task `mark` (when
/// `kept >= 1`, on change) run `idle`.
struct Carrying {
    plan: Plan,
    nav: SlotId,
    kept: SlotId,
    loose: SlotId,
    answered: SlotId,
    fresh: DeriveId,
    done: DeriveId,
    since_fresh: DeriveId,
    work: HandlerId,
    finish: HandlerId,
    save: ExternId,
    check: ExternId,
}

const WAIT: TaskId = TaskId(1);
const MARK: TaskId = TaskId(2);

fn carrying() -> Carrying {
    let mut b = Builder::new("app", "carrying", 1);
    b.needs_server(true);
    let number = b.number();
    let boolean = b.boolean();
    let nav = b.router("nav");
    let kept = b.slot("kept", number, |e| {
        e.number(0.0);
    });
    b.slot_saved(kept);
    let loose = b.slot("loose", number, |e| {
        e.number(0.0);
    });
    let answered = b.slot("answered", boolean, |e| {
        e.boolean(false);
    });
    let fresh = b.derive_fact("fresh", |e| {
        e.slot(answered).not();
    });
    let done = b.derive_fact("done", |e| {
        e.slot(answered);
    });
    let duration = b.duration();
    let maybe = b.optional(duration);
    let since_fresh = b.derive("since_fresh", maybe, |e| {
        e.since_fact(FactRef::Derive(fresh));
    });
    let free = b.shape(&[("ok", boolean)]);
    let save = b.declare_answered("save", &[("v", number)], Place::Server, free);
    let check = b.declare_source("check", &[("on", boolean)], Place::Server, free);
    let look = b.read("look", check, 1, |e| {
        e.boolean(true);
    });
    b.read_when(look, |e| {
        e.slot(kept).number(1.0).greater_or_equal();
    });
    let stored = b.mutation("stored", free, Mode::Newest, None);
    let page_view = b.component("Page");
    let page = b.stack_route("page", "/", &[], page_view, Presentation::Push);
    let open = b.action("open", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Push, |e| {
            e.path(page, 0);
        });
    });
    let work_action = b.action("work", &[], &[kept, loose, answered], move |e| {
        e.number(1.0).store(kept);
        e.number(5.0).store(loose);
        e.boolean(true).store(answered);
        e.number(1.0).send_into(save, stored, 1);
    });
    let finish_action = b.action("finish", &[], &[nav], move |e| {
        e.change_router(nav, RouterOp::Empty, |_| {});
    });
    let serve = b.action("serve", &[], &[kept, loose], move |e| {
        e.number(7.0).store(kept);
        e.number(7.0).store(loose);
    });
    let idle = b.action("idle", &[], &[], |_| {});
    let work = b.handler(page_view, "work", &[], work_action, &[]);
    let finish = b.handler(page_view, "finish", &[], finish_action, &[]);
    let go = b.entry(open, &[]);
    b.entry_on_event(go, Place::Client, "go").entry_within(go, 1_000);
    let api = b.entry(serve, &[]);
    b.entry_on(api, Place::Server, On::Api);
    b.task(
        "hold",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(HOLD),
        open,
    );
    b.task(
        "wait",
        |e| {
            e.slot(kept).number(1.0).greater_or_equal();
        },
        TaskSchedule::After(5_000),
        idle,
    );
    b.task(
        "mark",
        |e| {
            e.slot(kept).number(1.0).greater_or_equal();
        },
        TaskSchedule::Change,
        idle,
    );
    let mut t = b.finish();
    primer_plan::save_what_conditions_read(&mut t);
    let provides = Provides::nothing().performing([("save", Place::Server), ("check", Place::Server)]);
    Carrying {
        plan: Plan::load(t, &provides).unwrap(),
        nav,
        kept,
        loose,
        answered,
        fresh,
        done,
        since_fresh,
        work,
        finish,
        save,
        check,
    }
}

fn press(plan: &Plan, record: &Record, now: i64, handler: HandlerId) -> StepResult {
    let instance = record.stack().last().unwrap().instance;
    deliver(
        plan,
        record,
        now,
        Side::Client,
        EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        },
    )
}

fn call_of(effects: &[Effect], ext: ExternId) -> CallId {
    effects
        .iter()
        .find_map(|effect| match effect {
            Effect::Call { id, ext: called, .. } if *called == ext => Some(*id),
            _ => None,
        })
        .unwrap_or_else(|| panic!("no call of {ext:?}: {effects:?}"))
}

fn opened_on(plan: &Plan, record: &Record, now: i64) -> Record {
    deliver(plan, record, now, Side::Server, EventKind::Opened).record
}

/// The server's record of entry 0, started there at 0 and opened at 10,
/// and its copy shown at 20, worked at 25 (both replies landed at 26) and
/// finished at 30: the copy has ended its Client Experience with `hold` and
/// `wait` armed and `mark` fired.
fn carried(c: &Carrying) -> (Record, Record) {
    let record = Record::new(&c.plan, RecordId(3)).unwrap();
    let mut server = deliver(&c.plan, &record, 0, Side::Server, start(GO)).record;
    assert_eq!(server.owed().len(), 1);
    let copy = server.give(&c.plan).unwrap();
    let server = opened_on(&c.plan, &server, 10);
    let shown = deliver(&c.plan, &copy, 20, Side::Client, here_and_clear(20)).record;
    assert_eq!(shown.stack().len(), 1);
    let worked = press(&c.plan, &shown, 25, c.work);
    let saved = call_of(&worked.effects, c.save);
    let asked = call_of(&worked.effects, c.check);
    let reply = |call, record: &Record| {
        deliver(
            &c.plan,
            record,
            26,
            Side::Client,
            EventKind::Reply {
                call,
                reply: Reply::Value(vec![Value::Bool(true)]),
            },
        )
        .record
    };
    let landed = reply(asked, &reply(saved, &worked.record));
    let ended = press(&c.plan, &landed, 30, c.finish);
    assert!(ended.effects.contains(&Effect::HandOver), "{:?}", ended.effects);
    (server, ended.record)
}

#[test]
fn an_ending_carries_saved_slots_and_puts_the_rest_at_their_start() {
    let c = carrying();
    let (server, copy) = carried(&c);
    assert_eq!(copy.slot(c.loose), Some(&Value::number(5.0).unwrap()));
    assert_eq!(copy.slot(c.answered), Some(&Value::Bool(true)));
    let Taken::Record(taken) = take_ending(&c.plan, &server, copy.clone()) else {
        panic!("not taken");
    };
    assert_eq!(taken.slot(c.kept), Some(&Value::number(1.0).unwrap()));
    assert_eq!(taken.slot(c.loose), Some(&Value::number(0.0).unwrap()));
    assert_eq!(taken.slot(c.answered), Some(&Value::Bool(false)));
    assert_eq!(Record::load(&c.plan, taken.save()).unwrap(), taken);
}

#[test]
fn an_ending_keeps_the_routers_slot_and_a_later_instance_is_new() {
    let c = carrying();
    let (server, copy) = carried(&c);
    let first = Instance(1);
    let Taken::Record(taken) = take_ending(&c.plan, &server, copy.clone()) else {
        panic!("not taken");
    };
    // The stack is empty and the next id is the copy's.
    assert_eq!(taken.slot(c.nav), copy.slot(c.nav));
    assert!(taken.stack().is_empty());
    // `wait` fires at 5025; at `HOLD` the server owes `hold`, and a copy
    // given then shows a new instance, never one the record used.
    assert_eq!(taken.wake(), Some(Moment(5_025)));
    let waited = deliver(&c.plan, &taken, 5_025, Side::Server, EventKind::Wake).record;
    let mut due = deliver(&c.plan, &waited, HOLD, Side::Server, EventKind::Wake).record;
    assert!(matches!(due.task(T).unwrap().state, TaskState::Due { .. }), "{:?}", due.task(T));
    let again = due.give(&c.plan).unwrap();
    assert_eq!(again.slot(c.nav), taken.slot(c.nav));
    let shown = deliver(&c.plan, &again, HOLD + 10, Side::Client, here_and_clear(HOLD + 10)).record;
    let instance = shown.stack().last().unwrap().instance;
    assert!(instance > first, "{instance:?} after {first:?}");
}

#[test]
fn an_ending_carries_landed_values_answers_and_tasks_as_the_copy_has_them() {
    let c = carrying();
    let (server, copy) = carried(&c);
    assert!(copy.mutations()[0].value.is_some());
    let Taken::Record(taken) = take_ending(&c.plan, &server, copy.clone()) else {
        panic!("not taken");
    };
    // Working choice: what landed in a mutation and what a read was
    // answered are carried as they are.
    assert_eq!(taken.mutations(), copy.mutations());
    assert_eq!(taken.reads(), copy.reads());
    // The armed wait and the fired mark come from the copy.
    assert_eq!(taken.tasks(), copy.tasks());
    assert!(matches!(taken.task(WAIT).unwrap().state, TaskState::Armed { at: Moment(25), .. }));
    assert_eq!(taken.task(MARK).unwrap().fired, Some(Moment(25)));
}

/// A fact derive that turns true at the ending, because its input returned
/// to its start, is stamped at the copy's last `now`; one that turns false
/// keeps its stamp. The ending is taken, and `since` reads the stamp.
#[test]
fn a_fact_derive_that_turns_true_at_the_ending_is_stamped_at_the_copys_now() {
    let c = carrying();
    let (server, copy) = carried(&c);
    assert_eq!(copy.derive(c.fresh), Some(&Value::Bool(false)));
    assert_eq!(copy.stamps()[c.done.index()], Some(Moment(25)));
    assert_eq!(copy.now(), Some(Moment(30)));
    let Taken::Record(taken) = take_ending(&c.plan, &server, copy.clone()) else {
        panic!("not taken");
    };
    assert_eq!(taken.derive(c.fresh), Some(&Value::Bool(true)));
    assert_eq!(taken.stamps()[c.fresh.index()], Some(Moment(30)));
    assert_eq!(taken.derive(c.done), Some(&Value::Bool(false)));
    assert_eq!(taken.stamps()[c.done.index()], Some(Moment(25)));
    assert_eq!(taken.derive(c.since_fresh), Some(&Value::some(Value::Duration(0))));
    let later = deliver(&c.plan, &taken, 1_000, Side::Server, known(vec![fact(KnownFact::Here, false, 1_000)])).record;
    assert_eq!(later.derive(c.since_fresh), Some(&Value::some(Value::Duration(970))));
}

#[test]
fn reset_unsaved_twice_changes_nothing_more() {
    let c = carrying();
    let (server, copy) = carried(&c);
    let once = reset_unsaved(&c.plan, copy).unwrap();
    assert_eq!(reset_unsaved(&c.plan, once.clone()).unwrap(), once);
    let Taken::Record(taken) = take_ending(&c.plan, &server, once) else {
        panic!("not taken");
    };
    assert_eq!(reset_unsaved(&c.plan, taken.clone()).unwrap(), taken);
}

/// A copy is given with its unsaved slots at their start, even when a
/// server action changed them; a saved slot is given as it stands.
#[test]
fn a_copy_is_given_with_unsaved_slots_at_their_start() {
    let c = carrying();
    let record = Record::new(&c.plan, RecordId(3)).unwrap();
    let mut served = deliver(&c.plan, &record, 0, Side::Server, start(BUMP)).record;
    assert_eq!(served.slot(c.loose), Some(&Value::number(7.0).unwrap()));
    let copy = served.give(&c.plan).unwrap();
    assert!(served.is_given());
    assert_eq!(served.slot(c.loose), Some(&Value::number(7.0).unwrap()), "the server's record keeps its value");
    assert_eq!(copy.slot(c.loose), Some(&Value::number(0.0).unwrap()));
    assert_eq!(copy.slot(c.kept), Some(&Value::number(7.0).unwrap()));
    assert_eq!(Record::load(&c.plan, copy.save()).unwrap(), copy);
}

/// A plan the compiler would not write: `built` without the saved mark,
/// so the task `hold` reads `n`, which is not saved. A copy of a record
/// whose `n` a server action changed reads `n` at its start, `hold` no
/// longer holds, and that is not a record a step leaves: the copy is
/// refused and the server's record is not marked.
#[test]
fn a_plan_the_compiler_would_not_write_has_its_copy_refused() {
    let b = built();
    let mut t = b.plan.tables().clone();
    for row in &mut t.slots {
        row.saved = false;
    }
    let plan = Plan::load(t, &Provides::nothing()).unwrap();
    let record = Record::new(&plan, RecordId(3)).unwrap();
    let mut server = deliver(&plan, &record, 0, Side::Server, start(BUMP)).record;
    assert!(matches!(server.task(TaskId(1)).unwrap().state, TaskState::Armed { .. }));
    let before = server.clone();
    assert_eq!(server.give(&plan).unwrap_err().code, FaultCode::RecordMismatch);
    assert_eq!(server, before);
}

/// A plan whose entries 0 and 1 both exit when `kept >= 1 and loose == 0`.
/// `kept` is the author's `persist`; `loose` is saved only when `marked`,
/// as the compiler marks what an exit reads (`save_what_conditions_read`).
/// Entry 0, on the client's "go", is `do show within 1s`; entry 1, on the
/// server's `api`, is `do both`, which stores `kept = 1` and `loose = 5`,
/// and so does the press `work` on `main`. The task `hold` keeps the
/// record open.
fn exiting(marked: bool) -> (Plan, SlotId, HandlerId) {
    let mut b = Builder::new("app", "exiting", 1);
    b.needs_server(true);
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
    let both = b.action("both", &[], &[kept, loose], |e| {
        e.number(1.0).store(kept);
        e.number(5.0).store(loose);
    });
    let work = b.handler(component, "work", &[], both, &[]);
    let exit = |e: &mut primer_plan::Emitter| {
        e.and(
            |e| {
                e.slot(kept).number(1.0).greater_or_equal();
            },
            |e| {
                e.slot(loose).number(0.0).equal();
            },
        );
    };
    let go = b.entry(show, &[&exit]);
    b.entry_on_event(go, Place::Client, "go").entry_within(go, 1_000);
    let api = b.entry(both, &[&exit]);
    b.entry_on(api, Place::Server, On::Api);
    let idle = b.action("idle", &[], &[], |_| {});
    b.task(
        "hold",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(LONG),
        idle,
    );
    let plan = if marked { compiled(b) } else { Plan::load(b.finish(), &Provides::nothing()).unwrap() };
    (plan, loose, work)
}

/// The ending of a copy of entry 0 that pressed `work` and closed `main`,
/// taken by the server's open record; and a copy given of a record of
/// entry 1, with the server's record after.
fn exit_story(plan: &Plan, work: HandlerId) -> (Taken, Result<Record, nux_machine::Fault>, Record, Record) {
    let mut server = deliver(plan, &Record::new(plan, RecordId(3)).unwrap(), 0, Side::Server, start(GO)).record;
    let copy = server.give(plan).unwrap();
    let server = opened_on(plan, &server, 10);
    let shown = deliver(plan, &copy, 20, Side::Client, here_and_clear(20)).record;
    let instance = shown.presented()[0].instance;
    let worked = deliver(
        plan,
        &shown,
        25,
        Side::Client,
        EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(work),
            values: vec![],
        },
    )
    .record;
    let closed = deliver(plan, &worked, 30, Side::Client, EventKind::Closed { instance });
    assert!(closed.record.ended().is_none());
    assert!(closed.effects.contains(&Effect::HandOver), "{:?}", closed.effects);
    let taken = take_ending(plan, &server, closed.record);
    let mut served = deliver(plan, &Record::new(plan, RecordId(4)).unwrap(), 0, Side::Server, start(BUMP)).record;
    assert!(served.ended().is_none());
    let before = served.clone();
    let given = served.give(plan);
    (taken, given, before, served)
}

/// Ruled 2026-11-28: the compiler saves what an `exit when` reads, so in a
/// plan it writes, putting unsaved state at its start cannot make an exit
/// hold. The ending is taken with `loose` as the copy had it, and the copy
/// of a record a server action changed is given with it as it stands.
#[test]
fn an_exit_reads_only_saved_state_so_the_ending_is_taken_and_the_copy_given() {
    let (plan, loose, work) = exiting(true);
    assert!(plan.tables().slots[loose.index()].saved);
    let (taken, given, _, served) = exit_story(&plan, work);
    let Taken::Record(taken) = taken else {
        panic!("not taken: {taken:?}");
    };
    assert_eq!(taken.slot(loose), Some(&Value::number(5.0).unwrap()));
    assert_eq!(given.unwrap().slot(loose), Some(&Value::number(5.0).unwrap()));
    assert!(served.is_given());
}

/// A plan the compiler would not write: `loose`, which the exits read, is
/// not saved. Putting it at its start makes the exit hold, which is not a
/// record a step leaves, so loading refuses it: the ending is dropped, and
/// the copy is refused with the server's record left unmarked.
#[test]
fn an_exit_over_an_unsaved_slot_in_a_plan_the_compiler_would_not_write_is_refused() {
    let (plan, loose, work) = exiting(false);
    assert!(!plan.tables().slots[loose.index()].saved);
    let (taken, given, before, served) = exit_story(&plan, work);
    assert_eq!(taken, Taken::Dropped);
    assert_eq!(given.unwrap_err().code, FaultCode::RecordMismatch);
    assert_eq!(served, before);
}
