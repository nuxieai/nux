//! Run or owe, the owed list and a record that changes hands (machine spec
//! sections 4 and 7): what the server owes a client, what `arrive` runs,
//! loading an owed list, the generation bound, and nothing left
//! behind when an owed action or its `else` trips.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Held, Counts, DeadlineIs, Effect, Ending, Event, EventKind, FactKnown, FaultCode, Id, Known, KnownFact, KnownItem, Offered, Moment, Out, Owed,
    OwedEntry, OwedTask, Record, RecordId, Reply, ResourceState, Saved, Side, Situation, Source, StepResult, TaskRecord, TaskState,
    Trigger, Verdict, View, begin, ends, offers, step, verdict,
};
use primer_plan::limits::{MAX_EFFECTS, MAX_GENERATION};
use primer_plan::{Builder, EntryId, ExternId, Mode, Place, Plan, Presentation, Provides, RowId, SlotId, TaskId, TaskSchedule, Value};

/// The plan: slot `n` (0); route `main`. `show` presents `main`; `show_trips`
/// presents and then trips; `fallback` sets `n` to 2; `fallback_trips` sets
/// `n` to 3 and then trips; `fallback_shows` presents. Entry 0 is `do show
/// within 1s else fallback`, entry 1 `do show_trips within 1s else
/// fallback_trips`, entry 2 `do show within 1s else fallback_shows`. The
/// task `w` (when true, after 10s) runs `show`, and keeps a record that owes
/// nothing open. The program needs the server.
struct Built {
    plan: Plan,
    n: SlotId,
}

fn built() -> Built {
    let mut b = Builder::new("app", "owing", 1);
    b.needs_server(true);
    let number = b.number();
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    let show_trips = b.action("show_trips", &[], &[n], |e| {
        e.go(main, false);
        e.none().unwrap().store(n);
    });
    let fallback = b.action("fallback", &[], &[n], |e| {
        e.number(2.0).store(n);
    });
    let fallback_trips = b.action("fallback_trips", &[], &[n], |e| {
        e.number(3.0).store(n);
        e.none().unwrap().store(n);
    });
    let fallback_shows = b.action("fallback_shows", &[], &[], |e| {
        e.go(main, false);
    });
    for (action, else_) in [(show, fallback), (show_trips, fallback_trips), (show, fallback_shows)] {
        let entry = b.entry(action, &[]);
        b.entry_within(entry, 1_000).entry_else(entry, else_);
    }
    b.task(
        "w",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(10_000),
        show,
    );
    Built {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        n,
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
    assert_eq!(Record::load(plan, result.record.save()).as_ref().ok(), Some(&result.record));
    result
}

/// A record started on the server from `entry`, at 0: its `do` owed.
fn started_on_server(b: &Built, entry: u32) -> StepResult {
    let record = Record::new(&b.plan, RecordId(3)).unwrap();
    deliver(
        &b.plan,
        &record,
        0,
        Side::Server,
        EventKind::Start {
            entry: EntryId(entry),
            fields: vec![],
        },
    )
}

/// `here` and `clear`, both true since `now`, as a host tells them.
fn here_and_clear_items(now: i64) -> Vec<KnownItem> {
    let fact = |fact| KnownItem::Fact {
        fact,
        value: Value::Bool(true),
        changed: Moment(now),
        became_true: Some(Moment(now)),
    };
    vec![fact(KnownFact::Here), fact(KnownFact::Clear)]
}

fn here_and_clear(now: i64) -> EventKind {
    EventKind::Known {
        items: here_and_clear_items(now),
    }
}

/// The record learns `here` and `clear` on the server at 10, then a client
/// takes a copy of it, at the server's generation.
fn taken(b: &Built, entry: u32) -> Record {
    let started = started_on_server(b, entry);
    let mut known = deliver(&b.plan, &started.record, 10, Side::Server, here_and_clear(10));
    assert_eq!(known.record.owed().len(), 1, "the server never runs what needs a client");
    assert!(offers(&known.record));
    known.record.give(&b.plan).unwrap()
}

#[test]
fn a_start_on_the_server_owes_its_do_and_offers_the_record() {
    let b = built();
    let started = started_on_server(&b, 0);
    assert_eq!(
        started.record.owed(),
        &Owed {
            entry: Some(OwedEntry {
                args: vec![],
                from: Moment(0),
            }),
            tasks: vec![],
        }
    );
    assert_eq!(started.effects.last(), Some(&Effect::HandOver));
    // The wake takes the earliest owed deadline.
    assert_eq!(started.record.wake(), Some(Moment(1_000)));
    assert!(started.record.presented().is_empty());
    assert_eq!(started.record.ended(), None);
}

/// Found by the promise tests: a record that has not started, holding a
/// firing, loaded; a `start` on the server then owed its `do` from a moment
/// after that firing, and the record it returned did not load again.
/// Loading refuses a record not started with a task fired; the same record
/// with none fired loads, and its start loads again.
#[test]
fn a_record_not_started_with_a_task_fired_loads_only_if_its_start_loads_again() {
    let b = built();
    let (mut loaded, mut refused) = (0, 0);
    for (state, fired) in [
        (TaskState::Idle, None),
        (TaskState::Idle, Some(Moment(0))),
        (TaskState::Spent, Some(Moment(0))),
    ] {
        let mut saved = Record::new(&b.plan, RecordId(3)).unwrap().save();
        saved.now = Some(Moment(5));
        saved.tasks[0] = TaskRecord { state, fired, key: None };
        let record = match (Record::load(&b.plan, saved), fired) {
            (Ok(record), None) => record,
            (Err(_), Some(_)) => {
                refused += 1;
                continue;
            }
            (result, _) => panic!("{state:?} fired {fired:?}: {result:?}"),
        };
        loaded += 1;
        let started = step(
            &b.plan,
            record.clone(),
            View::default(),
            event(
                &b.plan,
                &record,
                5,
                Side::Server,
                EventKind::Start {
                    entry: EntryId(0),
                    fields: vec![],
                },
            ),
        );
        assert_eq!(
            Record::load(&b.plan, started.record.save()).as_ref().ok(),
            Some(&started.record),
            "{state:?}: a start on a record that loaded does not load again"
        );
    }
    assert_eq!((loaded, refused), (1, 2));
}

#[test]
fn arrive_on_a_client_runs_what_is_owed() {
    let b = built();
    let record = taken(&b, 0);
    // A copy keeps the generation it was given at (`Record::give`): nothing
    // raises it at a move.
    assert_eq!(record.generation(), 0);
    let arrived = deliver(&b.plan, &record, 20, Side::Client, EventKind::Arrive { items: here_and_clear_items(20), given: Vec::new() });
    assert!(arrived.record.owed().is_empty());
    assert_eq!(arrived.record.presented().len(), 1);
    assert!(matches!(arrived.effects[0], Effect::Present { .. }));
    assert_ne!(arrived.effects.last(), Some(&Effect::HandOver));
    // An `arrive` for another generation is not for this record.
    let stale = step(
        &b.plan,
        arrived.record.clone(),
        View::default(),
        Event {
            generation: 1,
            ..event(&b.plan, &arrived.record, 30, Side::Client, EventKind::Arrive { items: vec![], given: Vec::new() })
        },
    );
    assert!(stale.effects.is_empty());
    assert_eq!(stale.record, arrived.record);
}

/// Late on arrival (working choice 10's second half): what came owed with
/// the record and is past its deadline is dropped in the `arrive` step, and
/// its `else`, the server's, does not run.
#[test]
fn arrive_past_the_deadline_drops_what_came_owed() {
    let b = built();
    let record = taken(&b, 0);
    let arrived = deliver(&b.plan, &record, 1_000, Side::Client, EventKind::Arrive { items: here_and_clear_items(1_000), given: Vec::new() });
    assert!(arrived.record.owed().is_empty());
    assert!(arrived.record.presented().is_empty());
    assert_eq!(arrived.record.slot(b.n), Some(&Value::number(0.0).unwrap()));
    // Nothing presented in a program that needs the server: back it goes.
    assert_eq!(arrived.effects.last(), Some(&Effect::HandOver));
}

/// A client started on its own, not here: entry `entry`'s `do` is owed
/// from 0.
fn owed_on_a_client(b: &Built, entry: u32) -> StepResult {
    let record = Record::new(&b.plan, RecordId(3)).unwrap();
    let start = EventKind::Start {
        entry: EntryId(entry),
        fields: vec![],
    };
    let started = deliver(&b.plan, &record, 0, Side::Client, start);
    assert_eq!(started.record.owed().len(), 1);
    started
}

/// What a client came to owe itself keeps today's rule: past its deadline,
/// in a step that is not `arrive`, its `else` runs.
#[test]
fn a_clients_own_owed_action_past_its_deadline_runs_the_else() {
    let b = built();
    let started = owed_on_a_client(&b, 0);
    let known = deliver(&b.plan, &started.record, 1_000, Side::Client, here_and_clear(1_000));
    assert!(known.record.owed().is_empty());
    assert!(known.record.presented().is_empty());
    assert_eq!(known.record.slot(b.n), Some(&Value::number(2.0).unwrap()));
}

/// An `else` that needs a client runs or is dropped: it runs on a client
/// where she is here with `clear`, and on the server, at the deadline, it is
/// dropped and the owed action leaves the list.
#[test]
fn an_else_that_needs_a_client_runs_or_is_dropped() {
    let b = built();
    let started = owed_on_a_client(&b, 2);
    let known = deliver(&b.plan, &started.record, 1_000, Side::Client, here_and_clear(1_000));
    assert_eq!(known.record.presented().len(), 1);
    assert!(known.record.owed().is_empty());

    let started = started_on_server(&b, 2);
    let woken = deliver(&b.plan, &started.record, 1_000, Side::Server, EventKind::Wake);
    assert!(woken.record.owed().is_empty());
    assert!(woken.record.presented().is_empty());
    assert_eq!(woken.record.slot(b.n), Some(&Value::number(0.0).unwrap()));
}

/// An `arrive` carries what her device knows, and the step learns it before
/// it judges what is owed. The server's record never learned `here`, so a
/// copy of it, judged on what it holds, would owe its `do` again; the
/// device says she is here with `clear`, and the `do` runs in that one step.
#[test]
fn an_arrive_learns_its_items_before_it_judges_what_is_owed() {
    let b = built();
    let mut record = started_on_server(&b, 0).record;
    assert_eq!(record.known().here.value, Value::Bool(false));
    let copy = record.give(&b.plan).unwrap();
    let arrived = deliver(&b.plan, &copy, 20, Side::Client, EventKind::Arrive { items: here_and_clear_items(20), given: Vec::new() });
    assert_eq!(arrived.record.known().here.value, Value::Bool(true), "the step learned what the device knows");
    assert!(arrived.record.owed().is_empty(), "{:?}", arrived.record.owed());
    assert_eq!(arrived.record.presented().len(), 1);
    assert!(matches!(arrived.effects[0], Effect::Present { .. }));
}

/// Late on arrival, in the step that learns: an `arrive` past the owed
/// `do`'s deadline learns what the device knows, and the `do` it would now
/// run is dropped with no `else`, so the copy has nothing to show and goes
/// back (`hand over`). The same items told in a `known` step before the
/// `arrive` would run the server's `else` on the device instead (`n` is 2).
#[test]
fn an_arrive_drops_a_late_owed_do_in_the_step_that_learns() {
    let b = built();
    let mut record = started_on_server(&b, 0).record;
    let copy = record.give(&b.plan).unwrap();
    let arrived = deliver(&b.plan, &copy, 1_000, Side::Client, EventKind::Arrive { items: here_and_clear_items(1_000), given: Vec::new() });
    assert_eq!(arrived.record.known().here.value, Value::Bool(true), "the step learned what the device knows");
    assert!(arrived.record.owed().is_empty());
    assert!(arrived.record.presented().is_empty());
    assert_eq!(arrived.record.slot(b.n), Some(&Value::number(0.0).unwrap()), "no `else`");
    assert_eq!(arrived.effects.last(), Some(&Effect::HandOver));

    let known_first = deliver(&b.plan, &copy, 1_000, Side::Client, here_and_clear(1_000));
    assert_eq!(known_first.record.slot(b.n), Some(&Value::number(2.0).unwrap()));
}

/// Step 1 checks an `arrive`'s items as it checks a `known`'s: one item that
/// does not hold (here, a moment later than the step's) refuses the event
/// whole, the record unchanged and nothing done, just as the same items in a
/// `known` are refused.
#[test]
fn an_arrive_with_an_item_that_does_not_hold_is_refused_whole() {
    let b = built();
    let record = taken(&b, 0);
    let fact = |fact, changed| KnownItem::Fact {
        fact,
        value: Value::Bool(false),
        changed: Moment(changed),
        became_true: None,
    };
    let items = vec![fact(KnownFact::Clear, 20), fact(KnownFact::Here, 30)];
    for kind in [EventKind::Arrive { items: items.clone(), given: Vec::new() }, EventKind::Known { items }] {
        let name = kind.name();
        let refused = step(&b.plan, record.clone(), View::default(), event(&b.plan, &record, 20, Side::Client, kind));
        assert_eq!(refused.record, record, "{name}: the record is unchanged");
        assert!(refused.effects.is_empty(), "{name}: {:?}", refused.effects);
    }
}

#[test]
fn a_tripped_owed_action_leaves_nothing_behind() {
    let b = built();
    let record = taken(&b, 1);
    let arrived = deliver(&b.plan, &record, 20, Side::Client, EventKind::Arrive { items: here_and_clear_items(20), given: Vec::new() });
    assert!(matches!(arrived.record.ended(), Some(Ending::Fault(_))), "{:?}", arrived.record.ended());
    assert!(arrived.record.owed().is_empty());
    assert!(arrived.record.presented().is_empty());
    assert_eq!(arrived.record.slot(b.n), Some(&Value::number(0.0).unwrap()));
    assert!(arrived.effects.iter().all(|e| !matches!(e, Effect::Present { .. } | Effect::HandOver)));
}

#[test]
fn a_tripped_else_leaves_nothing_behind() {
    let b = built();
    let started = owed_on_a_client(&b, 1);
    let known = deliver(&b.plan, &started.record, 1_000, Side::Client, here_and_clear(1_000));
    assert!(matches!(known.record.ended(), Some(Ending::Fault(_))), "{:?}", known.record.ended());
    assert!(known.record.owed().is_empty());
    assert_eq!(known.record.slot(b.n), Some(&Value::number(0.0).unwrap()));
}

/// The record a start on the server leaves, as saved, owing entry 0's `do`.
fn owing(b: &Built) -> Saved {
    started_on_server(b, 0).record.save()
}

#[test]
fn an_owed_list_loads_only_as_a_step_could_leave_it() {
    let b = built();
    let saved = owing(&b);
    assert!(Record::load(&b.plan, saved.clone()).is_ok());
    let refused = |saved: &Saved, change: &dyn Fn(&mut Saved)| {
        let mut s = saved.clone();
        change(&mut s);
        Record::load(&b.plan, s).is_err()
    };
    // The entry's `start` moment, which its deadline (plus the `within`,
    // 1s) is counted from.
    let set = |s: &mut Saved, from: i64| s.owed.entry.as_mut().unwrap().from = Moment(from);
    // A deadline that has come: step 9 would have settled it.
    assert!(refused(&saved, &|s| set(s, -1_000)));
    // A start after `now` (0), or before it.
    assert!(refused(&saved, &|s| set(s, 1)));
    assert!(!refused(&saved, &|s| set(s, -1)));
    assert!(refused(&saved, &|s| set(s, i64::MAX)));
    assert!(refused(&saved, &|s| set(s, i64::MIN)));
    // Arguments the entry's action does not take.
    assert!(refused(&saved, &|s| s.owed.entry.as_mut().unwrap().args = vec![Value::Bool(true)]));
    // The lifecycle: an ended record owes nothing, and one that has not
    // started has nothing owed.
    assert!(refused(&saved, &|s| {
        s.ended = Some(Ending::Exited);
        for task in &mut s.tasks {
            task.state = TaskState::Idle;
        }
    }));
    assert!(refused(&saved, &|s| s.entry = None));
}

/// A record at `MAX_GENERATION` loads and is offered, and a copy of it
/// keeps that generation and takes its `arrive`: a copy does not raise the
/// generation (only an ending the server takes, or the server's own step,
/// does, and at the bound those end it in `record.full`, `tests/endings.rs`).
/// One past it is refused.
#[test]
fn at_the_generation_limit_a_copy_keeps_the_generation() {
    let b = built();
    let mut saved = owing(&b);
    saved.generation = MAX_GENERATION;
    let mut record = Record::load(&b.plan, saved.clone()).unwrap();
    assert!(offers(&record));
    let copy = record.give(&b.plan).unwrap();
    assert_eq!(copy.generation(), MAX_GENERATION);
    assert_eq!(Record::load(&b.plan, copy.save()).as_ref().ok(), Some(&copy));
    let arrived = deliver(&b.plan, &copy, 20, Side::Client, EventKind::Arrive { items: here_and_clear_items(20), given: Vec::new() });
    assert_eq!(arrived.record.generation(), MAX_GENERATION);

    saved.generation = MAX_GENERATION + 1;
    assert!(Record::load(&b.plan, saved).is_err());
}

/// A `start` on a client for an entry with a `within` goes through run or
/// owe: `begin` found `here` and `clear` only for an entry with none
/// (section 6). Not here, its `do` is owed and nothing is presented.
#[test]
fn a_start_with_a_within_on_a_client_is_owed_until_she_is_here() {
    let b = built();
    let record = Record::new(&b.plan, RecordId(3)).unwrap();
    let start = EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    };
    let started = deliver(&b.plan, &record, 0, Side::Client, start);
    assert!(started.record.presented().is_empty());
    assert_eq!(
        started.record.owed(),
        &Owed {
            entry: Some(OwedEntry {
                args: vec![],
                from: Moment(0),
            }),
            tasks: vec![],
        }
    );
    assert!(started.effects.iter().all(|e| !matches!(e, Effect::Present { .. } | Effect::HandOver)));
    // Once she is here with `clear`, it runs.
    let known = deliver(&b.plan, &started.record, 10, Side::Client, here_and_clear(10));
    assert!(known.record.owed().is_empty());
    assert_eq!(known.record.presented().len(), 1);
}

/// The plan: `lookup(key) -> Found` (server), whose reply lands in the
/// `newest` mutation `looked`, its `then` `buzz`; the told send
/// `haptic(style)` (client). `buzz` sends `haptic` and presents nothing;
/// `ask` sends `lookup` into `looked`, so it must be made on a client;
/// `show` presents. Entry 0 is `do ask`, entry 1 `do show within 1s`. The
/// program needs the server.
fn calling() -> Plan {
    let mut b = Builder::new("app", "calling", 1);
    b.needs_server(true);
    let text = b.text();
    let found = b.shape(&[("key", text)]);
    let lookup = b.declare_answered("lookup", &[("key", text)], Place::Server, found);
    let haptic = b.declare_told("haptic", &[("style", text)], Place::Client);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let buzz = b.action("buzz", &[], &[], |e| {
        e.text("light").send(haptic, 1);
    });
    let looked = b.mutation("looked", found, Mode::Newest, Some(buzz));
    let ask = b.action("ask", &[], &[], |e| {
        e.text("k").send_into(lookup, looked, 1);
    });
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    b.entry(ask, &[]);
    let entry = b.entry(show, &[]);
    b.entry_within(entry, 1_000);
    let provides = Provides::nothing().performing([("lookup", Place::Server)]);
    Plan::load(b.finish(), &provides).unwrap()
}

const LOOKUP: ExternId = ExternId(0);
const HAPTIC: ExternId = ExternId(1);

/// A record of `calling` started on a client from entry 0, with `ask`'s
/// send to `lookup` out, and the reply that lands it.
fn asked(plan: &Plan) -> (StepResult, EventKind) {
    let record = Record::new(plan, RecordId(3)).unwrap();
    let start = EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    };
    let started = deliver(plan, &record, 0, Side::Client, start);
    let call = started.effects.iter().find_map(|effect| match effect {
        Effect::Call { id, ext: LOOKUP, .. } => Some(*id),
        _ => None,
    });
    let Some(id) = call else {
        panic!("ask sends lookup: {:?}", started.effects);
    };
    let found = EventKind::Reply {
        call: id,
        reply: Reply::Value(vec![Value::text("k")]),
    };
    (started, found)
}

/// Section 7 whatever the record says: `ask` needs a client (the `then` of
/// the mutation it sends into, `buzz`, sends the `client` `haptic`), so its
/// send is made and replied to on a client. The same reply on the server
/// would run `buzz` there and send `haptic` where the person is not: its
/// transaction trips instead, the record ends in `action.check`, and
/// nothing is presented, called or kept.
#[test]
fn a_reply_on_the_server_never_sends_a_client_declaration() {
    let plan = calling();
    let (started, found) = asked(&plan);
    let answered = deliver(&plan, &started.record, 10, Side::Server, found.clone());
    assert!(
        !answered.effects.iter().any(|e| matches!(e, Effect::Call { .. } | Effect::Present { .. })),
        "{:?}",
        answered.effects
    );
    assert!(answered.record.sends().is_empty());
    assert_eq!(answered.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    // On the client the same reply runs `buzz`, which sends `haptic`.
    let answered = deliver(&plan, &started.record, 10, Side::Client, found);
    assert!(answered.record.sends().iter().any(|sent| sent.send == HAPTIC), "{:?}", answered.record.sends());
}

/// A reply's `then` runs where the record is unless nothing is presented
/// and it presents. `buzz` needs a client (it sends a `client` declaration)
/// but presents nothing, so with nothing presented and `here` unknown it
/// still runs.
#[test]
fn a_replys_then_that_needs_a_client_but_does_not_present_runs() {
    let plan = calling();
    let (started, found) = asked(&plan);
    assert!(started.record.presented().is_empty());
    let answered = deliver(&plan, &started.record, 10, Side::Client, found);
    // `buzz` ran rather than being owed: nothing is left, so the record
    // finishes, and its told send waits on it for delivery.
    assert!(answered.record.owed().is_empty());
    assert_eq!(answered.record.ended(), Some(Ending::Finished));
    assert!(
        answered.record.sends().iter().any(|sent| sent.send == HAPTIC),
        "buzz runs and sends haptic: {:?}",
        answered.record.sends()
    );
}

/// A send that is out keeps a client's copy from ending (its answer comes
/// back where it was made), and does not stop the server offering a record
/// that owes something: the server keeps its record, and step 13 on the
/// server reads only what is owed or due (section 7, `offers`).
#[test]
fn a_send_out_keeps_a_copy_open_and_the_server_still_offers() {
    let plan = calling();
    let record = Record::new(&plan, RecordId(3)).unwrap();
    let start = EventKind::Start {
        entry: EntryId(1),
        fields: vec![],
    };
    let started = deliver(&plan, &record, 0, Side::Server, start);
    assert_eq!(started.record.owed().len(), 1);
    assert!(offers(&started.record));
    let mut saved = started.record.save();
    // `ask`'s send to `lookup`, out in `looked`.
    saved.mutations[0].out.push(Out {
        id: Id {
            record: RecordId(3),
            generation: 0,
            counter: saved.counter,
        },
        ext: LOOKUP,
    });
    saved.counter += 1;
    let calling = Record::load(&plan, saved).unwrap();
    assert!(offers(&calling));
    assert!(!ends(&calling));
}

/// A plan whose task `t` (always, after 10ms) presents: on the server it
/// comes due and waits for a client. Its one entry does nothing.
fn tasking() -> Plan {
    let mut b = Builder::new("app", "due", 1);
    b.needs_server(true);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let nothing = b.action("nothing", &[], &[], |_| {});
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    b.entry(nothing, &[]);
    b.task(
        "t",
        |e| {
            e.boolean(true);
        },
        primer_plan::TaskSchedule::After(10),
        show,
    );
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

/// `ends` and `offers`, the two lookups step 13 will use, over each part
/// they read: ended, something presented, something owed, a task due for a
/// client, a send out.
#[test]
fn ends_and_offers_read_what_the_build_plan_says() {
    let b = built();
    let owing = Record::load(&b.plan, owing(&b)).unwrap();
    let mut saved = owing.save();
    saved.owed = Owed::default();
    let waiting = Record::load(&b.plan, saved).unwrap();
    let shown = deliver(&b.plan, &taken(&b, 0), 20, Side::Client, EventKind::Arrive { items: here_and_clear_items(20), given: Vec::new() }).record;
    let ended = deliver(&b.plan, &started_on_server(&b, 1).record, 1_000, Side::Server, EventKind::Wake).record;
    assert!(ended.ended().is_some());
    let plan = calling();
    let (asking, _) = asked(&plan);
    let due_plan = tasking();
    let started = deliver(&due_plan, &Record::new(&due_plan, RecordId(3)).unwrap(), 0, Side::Server, EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    let due = deliver(&due_plan, &started.record, 10, Side::Server, EventKind::Wake).record;
    assert!(matches!(due.tasks()[0].state, TaskState::Due { .. }));
    let table: [(&str, &Record, bool, bool); 6] = [
        ("owing", &owing, false, true),
        ("nothing owed, a task armed", &waiting, true, false),
        ("shown", &shown, false, false),
        ("ended", &ended, false, false),
        ("a send out", &asking.record, false, false),
        ("a task due", &due, false, true),
    ];
    for (name, record, ending, offering) in table {
        assert_eq!((ends(record), offers(record)), (ending, offering), "{name}");
    }
}

/// Run or owe over every situation, against what the spec's text says
/// (sections 4 and 6), each rule in its own words. Combinations loading
/// refuses are left out: an action that presents needs a client, and on a
/// record that is not open an owed action needs one and has a deadline.
/// Every row is asked four times: in an `arrive` step or not, and with a
/// Client Experience open or not.
#[test]
fn run_or_owe_is_the_spec_s_table() {
    let sources = [
        Source::Start { within: false },
        Source::Start { within: true },
        Source::Task,
        Source::Owed,
        Source::Else,
        Source::Scene,
        Source::Closed,
        Source::Reply,
    ];
    let mut cases = 0;
    // The rows where `arriving` or `open` changes the answer.
    let (mut late, mut kept) = (0, 0);
    for source in sources {
        for deadline in [DeadlineIs::None, DeadlineIs::Later, DeadlineIs::Come] {
            for bits in 0u16..256 {
                let bit = |n: u8| bits & (1 << n) != 0;
                let x = Situation {
                    source,
                    deadline,
                    needs_client: bit(0),
                    presents: bit(1),
                    side: if bit(2) { Side::Client } else { Side::Server },
                    presented: bit(3),
                    here: bit(4),
                    clear: bit(5),
                    arriving: bit(6),
                    open: bit(7),
                };
                if x.presents && !x.needs_client {
                    continue;
                }
                if source == Source::Owed && !x.open && (!x.needs_client || deadline == DeadlineIs::None) {
                    continue;
                }
                cases += 1;
                assert_eq!(verdict(x), expected(x), "{x:?}");
                // The same row today: not arriving, and, where loading
                // would take it, not open.
                let today = Situation { arriving: false, ..x };
                if !x.open && verdict(x) != verdict(today) {
                    late += 1;
                }
                let closed = Situation { open: false, ..x };
                let loads = !(source == Source::Owed && (!x.needs_client || deadline == DeadlineIs::None));
                if x.open && loads && verdict(x) != verdict(closed) {
                    kept += 1;
                }
            }
        }
    }
    // Seven sources over three deadlines and 48 situations each; the owed
    // list over two deadlines and the 32 where its action needs a client,
    // and, while open, over three deadlines and all 48. Each twice, for
    // `arriving`.
    assert_eq!(cases, 2 * (7 * 3 * 48 + 2 * 32) + 2 * (7 * 3 * 48 + 3 * 48));
    // Late on arrival: owed, deadline come, on a client, 16 situations.
    assert_eq!(late, 16);
    // Open: with no deadline, what is not run is owed, not dropped. An
    // entry's `do` with no `within` on the server (16 situations), with a
    // `within` on either side (16 on the server, 10 on a client); each
    // twice, for `arriving`.
    assert_eq!(kept, 2 * (16 + 26));

    // The findings this table was made for, by hand.
    let client = |source, deadline| Situation {
        source,
        deadline,
        needs_client: true,
        presents: true,
        side: Side::Client,
        presented: false,
        here: false,
        clear: false,
        arriving: false,
        open: false,
    };
    // A start whose entry has a `within`, not here: owed.
    assert_eq!(verdict(client(Source::Start { within: true }, DeadlineIs::Later)), Verdict::Owe);
    // With no `within`, `begin` found her here: it runs.
    assert_eq!(verdict(client(Source::Start { within: false }, DeadlineIs::None)), Verdict::Run);
    // A reply's `then` that needs a client but does not present runs, on
    // the server too.
    let buzz = Situation {
        presents: false,
        side: Side::Server,
        ..client(Source::Reply, DeadlineIs::None)
    };
    assert_eq!(verdict(buzz), Verdict::Run);
    // One that presents, with nothing presented and her not here: dropped.
    assert_eq!(verdict(client(Source::Reply, DeadlineIs::None)), Verdict::Drop);
}

/// Run or owe, written from the spec's sentences one at a time.
fn expected(x: Situation) -> Verdict {
    // "Presses and closes skip the test."
    if matches!(x.source, Source::Scene | Source::Closed) {
        return Verdict::Run;
    }
    // A reply's `then` skips it too, "unless nothing is presented and its
    // action presents".
    if x.source == Source::Reply && !(x.presents && !x.presented) {
        return Verdict::Run;
    }
    // "An action that does not need a client runs." (A reply's `then` that
    // gets here presents, so it needs one.) What is owed is owed because it
    // took the test, so it takes it again: only an open record owes an
    // action that needs no client, a start a client made and ran.
    if !x.needs_client && x.source != Source::Owed {
        return Verdict::Run;
    }
    // "At or past its deadline it does not run and its `else` does", except
    // that what came owed with a copy is dropped in the `arrive` step, and
    // its `else`, the server's, does not run.
    if x.deadline == DeadlineIs::Come {
        if x.source == Source::Owed && x.side == Side::Client && x.arriving {
            return Verdict::Drop;
        }
        return Verdict::RunElse;
    }
    // "A client host with `here` true, and something presented or `clear`
    // true, runs it."
    if x.side == Side::Client && x.here && (x.presented || x.clear) {
        return Verdict::Run;
    }
    // `begin` "establishes `here` and `clear`" on the client for an entry
    // whose `do` needs a client and has no `within` (section 6).
    if x.side == Side::Client && x.source == (Source::Start { within: false }) {
        return Verdict::Run;
    }
    // "Otherwise it is owed until its deadline, or dropped when it has
    // none", "except while a Client Experience is open": then an entry's
    // `do` and what is owed stay owed.
    if x.deadline == DeadlineIs::Later {
        return Verdict::Owe;
    }
    if x.open && matches!(x.source, Source::Start { .. } | Source::Owed) {
        return Verdict::Owe;
    }
    Verdict::Drop
}

/// What another device knew does not survive a record changing hands
/// (the build plan's 2.8 and 2.11): an `arrive` gives every holder-owned
/// row back to its start before it learns what the arriving device hands
/// in. The server knew `here`, `clear`, `last_seen` (a fact marked
/// holder-owned), `owns` (a client resource marked holder-owned) and `next
/// 18:00` (a next time, not marked); the device hands in only its `here`.
/// The record takes that `here` whole, `clear` and `last_seen` back at
/// their start, `owns` loading and never changed, and keeps the server's
/// `next 18:00`.
#[test]
fn an_arrive_leaves_nothing_another_device_knew() {
    let mut b = Builder::new("app", "holders", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let moment = b.moment();
    let maybe_moment = b.optional(moment);
    let last_seen = b.fact("last_seen", maybe_moment, Value::None);
    b.fact_holder(last_seen);
    let owns = b.resource("owns", boolean, Place::Client, true);
    b.resource_holder(owns);
    let next = b.resource("next 18:00", moment, Place::Client, true);
    let nothing = b.action("nothing", &[], &[], |_| {});
    b.entry(nothing, &[]);
    let server = b.entry(nothing, &[]);
    b.entry_on(server, Place::Server, primer_plan::On::Api);
    b.task(
        "wait",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(3_600_000),
        nothing,
    );
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let record = Record::new(&plan, RecordId(3)).unwrap();
    let started = deliver(&plan, &record, 0, Side::Server, EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    let mut items = here_and_clear_items(10);
    items.extend([
        KnownItem::Fact {
            fact: KnownFact::Fact(last_seen),
            value: Value::some(Value::Moment(5)),
            changed: Moment(10),
            became_true: None,
        },
        KnownItem::Resource {
            resource: owns,
            state: ResourceState::Ready(Value::Bool(true)),
            changed: Moment(10),
        },
        KnownItem::Resource {
            resource: next,
            state: ResourceState::Ready(Value::Moment(64_800_000)),
            changed: Moment(10),
        },
    ]);
    let mut known = deliver(&plan, &started.record, 10, Side::Server, EventKind::Known { items });
    let copy = known.record.give(&plan).unwrap();
    let here = KnownItem::Fact {
        fact: KnownFact::Here,
        value: Value::Bool(true),
        changed: Moment(20),
        became_true: Some(Moment(20)),
    };
    let arrived = deliver(&plan, &copy, 30, Side::Client, EventKind::Arrive { items: vec![here], given: Vec::new() });
    let k = arrived.record.known();
    let fact = |value, changed: Option<i64>| FactKnown {
        value,
        changed: changed.map(Moment),
        became_true: changed.map(Moment),
    };
    assert_eq!(k.here, fact(Value::Bool(true), Some(20)), "the arriving device's own here");
    assert_eq!(k.clear, fact(Value::Bool(false), None), "clear at its start");
    assert_eq!(k.facts[last_seen.index()], fact(Value::None, None), "last_seen at its start");
    assert_eq!(k.resources[owns.index()].state, ResourceState::Loading);
    assert_eq!(k.resources[owns.index()].changed, None);
    assert_eq!(k.resources[next.index()].state, ResourceState::Ready(Value::Moment(64_800_000)), "a next time is kept");
    assert_eq!(k.resources[next.index()].changed, Some(Moment(10)));
}

/// The plan for what only her device knows: a `client` resource `device`
/// (a boolean) the plan marks holder-owned, and two derives marked as
/// facts, `gone` (`device == none`) and `still` (`gone`, so it reads
/// `device` through `gone`). Entry 0 starts on the client, entry 1 on the
/// server, both `on api`; the task `wait`, an hour after, keeps the record
/// going. The program needs the server.
struct Device {
    plan: Plan,
    device: primer_plan::ResourceId,
    gone: primer_plan::DeriveId,
    still: primer_plan::DeriveId,
    server: EntryId,
}

fn device_plan() -> Device {
    let mut b = Builder::new("app", "device", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let device = b.resource("device", boolean, Place::Client, true);
    b.resource_holder(device);
    let gone = b.derive_fact("gone", |e| {
        e.resource(device).none().equal();
    });
    let still = b.derive_fact("still", |e| {
        e.derive(gone);
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    b.entry(nothing, &[]);
    let server = b.entry(nothing, &[]);
    b.entry_on(server, Place::Server, primer_plan::On::Api);
    b.task(
        "wait",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(3_600_000),
        nothing,
    );
    Device {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        device,
        gone,
        still,
        server,
    }
}

/// `device` as a host hands it in, failed (so `gone` reads true), changed
/// at `changed`.
fn device_failed(d: &Device, changed: i64) -> KnownItem {
    KnownItem::Resource {
        resource: d.device,
        state: ResourceState::Failed,
        changed: Moment(changed),
    }
}

/// Her device starts the record at 0, `device` loading, so `gone` and
/// `still` became true then; at 10 it says `device` failed. Then the server
/// takes the record and steps its `arrive` at 20, handing in nothing.
fn on_the_server(d: &Device) -> Record {
    let record = Record::new(&d.plan, RecordId(4)).unwrap();
    let started = deliver(&d.plan, &record, 0, Side::Client, EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    assert_eq!(started.record.stamps(), [Some(Moment(0)), Some(Moment(0))]);
    let told = deliver(&d.plan, &started.record, 10, Side::Client, EventKind::Known {
        items: vec![device_failed(d, 10)],
    });
    assert_eq!(told.record.stamps(), [Some(Moment(0)), Some(Moment(0))]);
    deliver(&d.plan, &told.record, 20, Side::Server, EventKind::Arrive { items: vec![], given: Vec::new() }).record
}

/// On the server what only her device knows is open, never its start read
/// as empty (the build plan's 2.11): the server's `arrive` leaves `device`
/// open, with no value and no moment. `gone`, which reads it, and `still`,
/// which reads `gone`, are open: each keeps the value worked out (`device`
/// reads as `none`, so both are true), and neither is stamped, whatever
/// its value, so neither says when it became true on the server.
#[test]
fn a_servers_arrive_leaves_what_only_a_device_knows_open() {
    let d = device_plan();
    let record = on_the_server(&d);
    let held = &record.known().resources[d.device.index()];
    assert_eq!(held.state, ResourceState::Open);
    assert_eq!(held.changed, None);
    assert_eq!(record.derive(d.gone), Some(&Value::Bool(true)));
    assert_eq!(record.derive(d.still), Some(&Value::Bool(true)));
    assert_eq!(record.stamps(), [None, None], "an open derive is never stamped");
}

/// Back on her device, a derive that was open and is true again is
/// stamped at the latest moment of what it read, not at the step's `now`:
/// her device hands in `device` failed since 30, and the record arrives at
/// 50, so `gone` and `still` (through `gone`) became true at 30. A client's
/// `arrive` leaves nothing open.
#[test]
fn an_open_derive_true_again_on_a_device_is_stamped_at_what_it_read() {
    let d = device_plan();
    let mut record = on_the_server(&d);
    let copy = record.give(&d.plan).unwrap();
    let arrived = deliver(&d.plan, &copy, 50, Side::Client, EventKind::Arrive {
        items: vec![device_failed(&d, 30)],
        given: Vec::new(),
    })
    .record;
    assert_eq!(arrived.known().resources[d.device.index()].state, ResourceState::Failed);
    assert_eq!(arrived.derive(d.gone), Some(&Value::Bool(true)));
    assert_eq!(arrived.stamps(), [Some(Moment(30)), Some(Moment(30))]);

    // Handed in nothing of `device`, the copy holds it loading, as a new
    // record does, never open; `gone` reads nothing that changed, so it
    // became true at the step's `now`.
    let bare = deliver(&d.plan, &copy, 50, Side::Client, EventKind::Arrive { items: vec![], given: Vec::new() }).record;
    assert_eq!(bare.known().resources[d.device.index()].state, ResourceState::Loading);
    assert_eq!(bare.stamps(), [Some(Moment(50)), Some(Moment(50))]);
}

/// A saved record holds an open derive only as a step leaves it: with no
/// stamp. The server's record loads as itself; the same with a stamp on
/// `gone`, or with `device` open but changed, does not load.
#[test]
fn a_record_with_an_open_derive_and_a_stamp_does_not_load() {
    let d = device_plan();
    let record = on_the_server(&d);
    assert_eq!(Record::load(&d.plan, record.save()).as_ref().ok(), Some(&record));

    let mut stamped = record.save();
    stamped.stamps[d.gone.index()] = Some(Moment(20));
    assert!(Record::load(&d.plan, stamped).is_err(), "an open derive with a stamp");

    let mut changed = record.save();
    changed.known.resources[d.device.index()].changed = Some(Moment(20));
    assert!(Record::load(&d.plan, changed).is_err(), "an open resource that changed");
}

/// A host never hands in `open`: step 1 refuses an item whose state is
/// open, in a `known` and an `arrive` alike, the record unchanged.
#[test]
fn an_item_that_is_open_is_refused() {
    let d = device_plan();
    let record = Record::new(&d.plan, RecordId(4)).unwrap();
    let started = deliver(&d.plan, &record, 0, Side::Client, EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    })
    .record;
    let open = KnownItem::Resource {
        resource: d.device,
        state: ResourceState::Open,
        changed: Moment(10),
    };
    for kind in [EventKind::Known { items: vec![open.clone()] }, EventKind::Arrive { items: vec![open.clone()], given: Vec::new() }] {
        let name = kind.name();
        let refused = step(&d.plan, started.clone(), View::default(), event(&d.plan, &started, 10, Side::Client, kind));
        assert_eq!(refused.record, started, "{name}: the record is unchanged");
        assert!(refused.effects.is_empty(), "{name}: {:?}", refused.effects);
    }
}

/// What the server's host knows: `here` true since 1, and (as no host on
/// the server can) `device` failed since 2, so a start shows it never
/// takes what only her device knows from the server's host.
fn servers_known(d: &Device) -> Known {
    let mut known = Known::start(d.plan.tables()).unwrap();
    known.here = FactKnown {
        value: Value::Bool(true),
        changed: Some(Moment(1)),
        became_true: Some(Moment(1)),
    };
    known.resources[d.device.index()] = nux_machine::ResourceKnown {
        state: ResourceState::Failed,
        changed: Some(Moment(2)),
    };
    known
}

/// What a record the server starts holds of what only her device knows:
/// `device` open, with no moment, and `here` as the server's host handed it
/// in. After the record's first step `gone` and `still` are open, so
/// neither is stamped.
fn holds_open_from_the_start(d: &Device, record: &Record, known: &Known, what: &str) {
    let held = &record.known().resources[d.device.index()];
    assert_eq!(held.state, ResourceState::Open, "{what}");
    assert_eq!(held.changed, None, "{what}");
    assert_eq!(record.known().here, known.here, "{what}: the server's own here");
    assert_eq!(record.stamps(), [None, None], "{what}: an open derive is never stamped");
}

/// A record the server starts through `begin` holds what only her device
/// knows open from its start, as the server's side of an `arrive` does,
/// whatever the server's host hands in; its first step, the `start`, leaves
/// `gone` and `still` open. A join on the server carries nothing of it in
/// its `arrive`.
#[test]
fn a_record_the_server_begins_holds_what_only_a_device_knows_open() {
    let d = device_plan();
    let known = servers_known(&d);
    let api = Trigger::Api { fields: vec![] };
    let begun = begin(&d.plan, &Counts::new(&d.plan), &known, &Held::default(), d.server, &api, Side::Server, Moment(5), RecordId(6), None).unwrap();
    let held = &begun.record.known().resources[d.device.index()];
    assert_eq!((&held.state, held.changed), (&ResourceState::Open, None), "the record begin hands back");
    let started = step(&d.plan, begun.record.clone(), View::default(), begun.event.clone());
    assert_eq!(Record::load(&d.plan, started.record.save()).as_ref().ok(), Some(&started.record));
    holds_open_from_the_start(&d, &started.record, &known, "begin");
    assert_eq!(started.record.derive(d.gone), Some(&Value::Bool(true)));

    let mut record = started.record;
    let offered = Offered {
        record: record.give(&d.plan).unwrap(),
        ended_here: false,
        given: Vec::new(),
    };
    let joined = begin(&d.plan, &begun.counts, &known, &Held::default(), d.server, &api, Side::Server, Moment(7), RecordId(8), Some(&offered)).unwrap();
    assert!(joined.joined);
    let EventKind::Arrive { items, .. } = &joined.event.kind else {
        panic!("a join steps an arrive: {:?}", joined.event.kind);
    };
    let names_device = items.iter().any(|item| matches!(item, KnownItem::Resource { resource, .. } if *resource == d.device));
    assert!(!names_device, "{items:?}");
}

/// A forwarded start, the server's record of a start her device made,
/// holds what only her device knows open from its start too, and its first
/// step, the `opened` that settles it, leaves `gone` and `still` open.
#[test]
fn a_forwarded_start_holds_what_only_a_device_knows_open() {
    let d = device_plan();
    let known = servers_known(&d);
    let (record, _, _) = Record::forwarded(&d.plan, &Counts::new(&d.plan), RecordId(7), &known, &Held::default(), EntryId(0), vec![], false, Moment(5)).unwrap();
    assert_eq!(Record::load(&d.plan, record.save()).as_ref().ok(), Some(&record));
    holds_open_from_the_start(&d, &record, &known, "forwarded");
    assert_eq!(record.derive(d.still), Some(&Value::Bool(true)));
}

/// A fresh record (`Record::new`) the server steps its `start` on holds
/// what only her device knows open from that step, as a record `begin`
/// makes there does: `device` open, with no moment, and `gone` and `still`,
/// which read it, open and unstamped. Every record the server holds does.
#[test]
fn a_fresh_record_the_server_starts_holds_what_only_a_device_knows_open() {
    let d = device_plan();
    let record = Record::new(&d.plan, RecordId(4)).unwrap();
    let started = deliver(&d.plan, &record, 5, Side::Server, EventKind::Start {
        entry: d.server,
        fields: vec![],
    })
    .record;
    assert_eq!(started.entry(), Some(d.server));
    let held = &started.known().resources[d.device.index()];
    assert_eq!((&held.state, held.changed), (&ResourceState::Open, None));
    assert_eq!(started.derive(d.gone), Some(&Value::Bool(true)));
    assert_eq!(started.derive(d.still), Some(&Value::Bool(true)));
    assert_eq!(started.stamps(), [None, None], "an open derive is never stamped");
    assert_eq!(Record::load(&d.plan, started.save()).as_ref().ok(), Some(&started));
}

/// The plan for a derive that reads another only through `since`: the
/// holder-owned `client` resource `device` (a boolean), `gone`
/// (`device == none`) and `fresh` (`since(gone) == none`), both marked as
/// facts. Entry 0 starts on the client `on api`; the task `wait`, an hour
/// after, keeps the record going.
fn since_plan() -> (Plan, primer_plan::ResourceId, primer_plan::DeriveId, primer_plan::DeriveId) {
    let mut b = Builder::new("app", "since", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let device = b.resource("device", boolean, Place::Client, true);
    b.resource_holder(device);
    let gone = b.derive_fact("gone", |e| {
        e.resource(device).none().equal();
    });
    let fresh = b.derive_fact("fresh", |e| {
        e.since_fact(primer_plan::FactRef::Derive(gone)).none().equal();
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    b.entry(nothing, &[]);
    b.task(
        "wait",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(3_600_000),
        nothing,
    );
    (Plan::load(b.finish(), &Provides::nothing()).unwrap(), device, gone, fresh)
}

/// A read of a derive through `since` reads what that derive read, its
/// openness too. On the server `device` is open, so `gone` is open and has
/// no stamp, and `fresh`, which reads `gone` only through `since(gone)`,
/// is open as well: true (`since(gone)` is none) and never stamped at the
/// server's moment. Back on her device, `device` ready since 30, `gone` is
/// false and `fresh` still true; it was open, so it is stamped at the
/// latest moment of what it read through `gone`, 30, as working choice 1
/// stamps a derive that reads an open row itself.
#[test]
fn a_derive_read_through_since_carries_its_openness() {
    let (plan, device, gone, fresh) = since_plan();
    let record = Record::new(&plan, RecordId(4)).unwrap();
    let started = deliver(&plan, &record, 0, Side::Client, EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    let mut server = deliver(&plan, &started.record, 20, Side::Server, EventKind::Arrive { items: vec![], given: Vec::new() }).record;
    assert_eq!(server.known().resources[device.index()].state, ResourceState::Open);
    assert_eq!((server.derive(gone), server.derive(fresh)), (Some(&Value::Bool(true)), Some(&Value::Bool(true))));
    assert_eq!(server.stamps(), [None, None], "an open derive read through since is open");

    let copy = server.give(&plan).unwrap();
    let arrived = deliver(&plan, &copy, 50, Side::Client, EventKind::Arrive {
        items: vec![KnownItem::Resource {
            resource: device,
            state: ResourceState::Ready(Value::Bool(true)),
            changed: Moment(30),
        }],
        given: Vec::new(),
    })
    .record;
    assert_eq!((arrived.derive(gone), arrived.derive(fresh)), (Some(&Value::Bool(false)), Some(&Value::Bool(true))));
    assert_eq!(arrived.stamps(), [None, Some(Moment(30))]);
}

/// A read of what a read is (`pending`, `failed`, `current`, `failure`)
/// reads what its `when` and arguments read, their openness too: the read
/// `look` of the source `check` asks while `device == none`, and `asking`,
/// marked as a fact, is `pending(look)`. Her device starts the record at 0
/// with `device` loading, so `asking` became true then. On the server
/// `device` is open, so `look`'s `when` read it open and `asking`, still
/// true, is open and has no stamp. Back on her device, `device` failed
/// since 30, `asking` is still true, and it was open, so it is stamped at
/// 30, the latest moment of what its read's `when` read.
#[test]
fn a_read_of_what_a_read_is_carries_what_its_arguments_read() {
    let mut b = Builder::new("app", "asking", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let free = b.shape(&[("ok", boolean)]);
    let device = b.resource("device", boolean, Place::Client, true);
    b.resource_holder(device);
    let check = b.declare_source("check", &[("on", boolean)], Place::Server, free);
    let look = b.read("look", check, 1, |e| {
        e.boolean(true);
    });
    b.read_when(look, |e| {
        e.resource(device).none().equal();
    });
    let asking = b.derive_fact("asking", |e| {
        e.read_pending(look);
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    b.entry(nothing, &[]);
    b.task(
        "wait",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(3_600_000),
        nothing,
    );
    let provides = Provides::nothing().performing([("check", Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();

    let record = Record::new(&plan, RecordId(4)).unwrap();
    let started = deliver(&plan, &record, 0, Side::Client, EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    assert_eq!(started.record.derive(asking), Some(&Value::Bool(true)));
    assert_eq!(started.record.stamps(), [Some(Moment(0))]);
    let mut server = deliver(&plan, &started.record, 20, Side::Server, EventKind::Arrive { items: vec![], given: Vec::new() }).record;
    assert_eq!(server.known().resources[device.index()].state, ResourceState::Open);
    assert_eq!(server.derive(asking), Some(&Value::Bool(true)));
    assert_eq!(server.stamps(), [None], "a read's when that read an open row makes what reads the read open");

    let copy = server.give(&plan).unwrap();
    let arrived = deliver(&plan, &copy, 50, Side::Client, EventKind::Arrive {
        items: vec![KnownItem::Resource {
            resource: device,
            state: ResourceState::Failed,
            changed: Moment(30),
        }],
        given: Vec::new(),
    })
    .record;
    assert_eq!(arrived.derive(asking), Some(&Value::Bool(true)));
    assert_eq!(arrived.stamps(), [Some(Moment(30))]);
}

#[test]
fn timed_task_with_within_owes_while_away_delivers_on_arrive_and_expires_into_else() {
    let mut b = Builder::new("app", "owed-task", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let armed = b.slot("armed", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(armed);
    let gave_up = b.slot("gave_up", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(gave_up);
    let comp = b.component("Offer");
    let offer = b.route("offer", comp, Presentation::Push);
    let arm = b.action("arm", &[], &[armed], |e| {
        e.boolean(true).store(armed);
    });
    let show = b.action("show_offer", &[], &[armed], |e| {
        e.boolean(false).store(armed);
        e.go(offer, false);
    });
    let fallback = b.action("give_up", &[], &[armed, gave_up], |e| {
        e.boolean(false).store(armed);
        e.boolean(true).store(gave_up);
        e.exit();
    });
    b.entry(arm, &[]);
    let task = b.task(
        "evening_offer",
        |e| {
            e.slot(armed);
        },
        TaskSchedule::After(1_000),
        show,
    );
    b.task_within(task, 5_000).task_else(task, fallback);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();

    // 1. Start on server at t=0: arms `evening_offer`, due at t=1_000.
    let rec0 = Record::new(&plan, RecordId(11)).unwrap();
    let started = deliver(
        &plan,
        &rec0,
        0,
        Side::Server,
        EventKind::Start { entry: EntryId(0), fields: vec![] },
    );
    assert!(started.record.owed().is_empty());
    assert_eq!(started.record.wake(), Some(Moment(1_000)));

    // 2. Wake on server at t=1_000 while away: task becomes owed until t=6_000.
    let due = deliver(&plan, &started.record, 1_000, Side::Server, EventKind::Wake);
    assert_eq!(
        due.record.owed(),
        &Owed {
            entry: None,
            tasks: vec![OwedTask {
                task: TaskId(0),
                from: Moment(1_000),
                armed: Moment(0),
                due: Moment(0),
            }],
        }
    );
    assert_eq!(due.record.wake(), Some(Moment(6_000)));
    assert!(offers(&due.record));
    assert!(due.record.presented().is_empty());

    // 3a. Client arrives BEFORE deadline (t=3_000): delivers `show_offer` and clears owed.
    let mut server_before_arrive = deliver(&plan, &due.record, 2_500, Side::Server, here_and_clear(2_500)).record;
    let handoff = server_before_arrive.give(&plan).unwrap();
    let arrived = deliver(
        &plan,
        &handoff,
        3_000,
        Side::Client,
        EventKind::Arrive { items: here_and_clear_items(3_000), given: Vec::new() },
    );
    assert!(arrived.record.owed().is_empty());
    assert_eq!(arrived.record.presented().len(), 1);
    assert_eq!(arrived.record.ended(), None);

    // 3b. Server wakes AT deadline (t=6_000) while still away: runs `give_up` (`else`) and exits.
    let expired = deliver(&plan, &due.record, 6_000, Side::Server, EventKind::Wake);
    assert!(expired.record.owed().is_empty());
    assert_eq!(expired.record.slot(gave_up), Some(&Value::Bool(true)));
    assert_eq!(expired.record.ended(), Some(Ending::Exited));

    // 4. Late arrival on client past deadline (t=7_000) drops owed task without running server else;
    //    late backdated arrive (when task becomes armed past due+within) runs else instead of expired show_offer.
    let late_client = deliver(
        &plan,
        &handoff,
        7_000,
        Side::Client,
        EventKind::Arrive { items: here_and_clear_items(7_000), given: Vec::new() },
    );
    assert!(late_client.record.owed().is_empty());
    assert!(late_client.record.presented().is_empty());
    assert_eq!(late_client.record.slot(gave_up), Some(&Value::Bool(false)));

    let backdated_late = deliver(
        &plan,
        &started.record,
        7_000,
        Side::Client,
        EventKind::Arrive {
            items: here_and_clear_items(7_000),
            given: vec![],
        },
    );
    assert!(backdated_late.record.owed().is_empty());
    assert!(backdated_late.record.presented().is_empty());
    assert_eq!(backdated_late.record.slot(gave_up), Some(&Value::Bool(true)));
    assert_eq!(backdated_late.record.ended(), Some(Ending::Exited));

    // 5. Duplicate OwedTask, unfired OwedTask, or TaskState::Due on a within task is rejected on load.
    let mut bad_saved = due.record.save();
    bad_saved.owed.tasks.push(OwedTask {
        task: TaskId(0),
        from: Moment(1_000),
        armed: Moment(0),
        due: Moment(0),
    });
    assert!(Record::load(&plan, bad_saved).is_err(), "duplicate OwedTask must be rejected on load");

    let mut unfired_saved = started.record.save();
    unfired_saved.owed.tasks.push(OwedTask {
        task: TaskId(0),
        from: Moment(0),
        armed: Moment(0),
        due: Moment(0),
    });
    assert!(Record::load(&plan, unfired_saved).is_err(), "OwedTask without corresponding task firing must be rejected on load");

    let mut bad_due_saved = due.record.save();
    bad_due_saved.owed.tasks.clear();
    bad_due_saved.tasks[0].state = nux_machine::TaskState::Due { at: Moment(0) };
    assert!(Record::load(&plan, bad_due_saved).is_err(), "TaskState::Due on a within task must be rejected on load");

    // 6. Version move preserves matching OwedTask by task name and remaps its TaskId.
    let mut b2 = Builder::new("app", "owed-task", 2);
    b2.needs_server(true);
    let boolean2 = b2.boolean();
    let armed2 = b2.slot("armed", boolean2, |e| {
        e.boolean(false);
    });
    b2.slot_saved(armed2);
    let comp2 = b2.component("Offer");
    let offer2 = b2.route("offer", comp2, Presentation::Push);
    let arm2 = b2.action("arm", &[], &[armed2], |e| {
        e.boolean(true).store(armed2);
    });
    let show2 = b2.action("show_offer", &[], &[armed2], |e| {
        e.boolean(false).store(armed2);
        e.go(offer2, false);
    });
    let noop2 = b2.action("noop", &[], &[], |_| {});
    b2.entry(arm2, &[]);
    b2.task("other_task", |e| { e.boolean(false); }, TaskSchedule::After(500), noop2);
    let moved_task = b2.task("evening_offer", |e| { e.slot(armed2); }, TaskSchedule::After(1_000), show2);
    b2.task_within(moved_task, 5_000);
    let plan2 = Plan::load(b2.finish(), &Provides::nothing()).unwrap();
    let moved_rec = nux_machine::move_record(&plan, &plan2, &due.record, Moment(2_000))
        .expect("version move must succeed")
        .record;
    assert_eq!(
        moved_rec.owed().tasks,
        vec![OwedTask {
            task: TaskId(1),
            from: Moment(1_000),
            armed: Moment(0),
            due: Moment(0),
        }]
    );

    // 7. Version move drops OwedTask into set_aside when the new version removes `within`.
    let mut b3 = Builder::new("app", "owed-task", 3);
    b3.needs_server(true);
    let boolean3 = b3.boolean();
    let armed3 = b3.slot("armed", boolean3, |e| {
        e.boolean(false);
    });
    b3.slot_saved(armed3);
    let comp3 = b3.component("Offer");
    let offer3 = b3.route("offer", comp3, Presentation::Push);
    let arm3 = b3.action("arm", &[], &[armed3], |e| {
        e.boolean(true).store(armed3);
    });
    let show3 = b3.action("show_offer", &[], &[armed3], |e| {
        e.boolean(false).store(armed3);
        e.go(offer3, false);
    });
    b3.entry(arm3, &[]);
    b3.task("evening_offer", |e| { e.slot(armed3); }, TaskSchedule::After(1_000), show3);
    let plan3 = Plan::load(b3.finish(), &Provides::nothing()).unwrap();
    let dropped_move = nux_machine::move_record(&plan, &plan3, &due.record, Moment(2_000))
        .expect("version move dropping within must succeed");
    assert!(dropped_move.record.owed().tasks.is_empty());
    assert!(
        dropped_move.set_aside.iter().any(|entry| entry.kind == nux_machine::SetAsideKind::OwedDropped && entry.name == "evening_offer"),
        "dropped owed task must be recorded in set_aside: {:?}",
        dropped_move.set_aside
    );
}

#[test]
fn every_task_with_within_settles_without_double_firing_and_runs_else_before_new_beat() {
    let mut b = Builder::new("app", "owed-every", 1);
    b.needs_server(true);
    let num = b.number();
    let shown = b.slot("shown", num, |e| {
        e.number(0.0);
    });
    b.slot_saved(shown);
    let missed = b.slot("missed", num, |e| {
        e.number(0.0);
    });
    b.slot_saved(missed);
    let comp = b.component("Ping");
    let ping = b.route("ping", comp, Presentation::Push);
    let start_act = b.action("start", &[], &[], |_| {});
    let show = b.action("show_ping", &[], &[shown], |e| {
        e.slot(shown).number(1.0).add().store(shown);
        e.go(ping, true);
    });
    let on_miss = b.action("on_miss", &[], &[missed], |e| {
        e.slot(missed).number(1.0).add().store(missed);
    });
    b.entry(start_act, &[]);
    // Period 10s, delivery window 30s (deadline at 40s coincides with beat at 40s).
    let task = b.task("heartbeat", |e| { e.boolean(true); }, TaskSchedule::Every(10_000), show);
    b.task_within(task, 30_000).task_else(task, on_miss);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();

    let rec0 = Record::new(&plan, RecordId(12)).unwrap();
    let started = deliver(&plan, &rec0, 0, Side::Server, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let t10 = deliver(&plan, &started.record, 10_000, Side::Server, EventKind::Wake);
    assert_eq!(
        t10.record.owed().tasks,
        vec![OwedTask {
            task: TaskId(0),
            from: Moment(10_000),
            armed: Moment(0),
            due: Moment(10_000),
        }]
    );

    // Client arrives at t=20_000 (which is also the next beat!): must deliver ONCE, not twice.
    let handoff = t10.record.clone().give(&plan).unwrap();
    let arrived = deliver(
        &plan,
        &handoff,
        20_000,
        Side::Client,
        EventKind::Arrive { items: here_and_clear_items(20_000), given: Vec::new() },
    );
    assert!(arrived.record.owed().is_empty());
    assert_eq!(arrived.record.slot(shown), Some(&Value::number(1.0).unwrap()));

    // Server wakes at t=40_000 while still away (deadline of the t=10_000 owed task coincides with beat 40_000):
    // must run `on_miss` for the expired 10s delivery AND then owe the 40s beat.
    let mut rec_at_10 = t10.record.clone();
    // Simulate server waking directly at 40_000 by stepping through intermediate wakes:
    // Actually wake at 20_000 updates `from` to 20_000 (deadline 50_000). Instead, test a shorter
    // window where deadline == next beat (period 10s, within 10s).
    let _ = &mut rec_at_10;

    let mut b_eq = Builder::new("app", "owed-every-eq", 1);
    b_eq.needs_server(true);
    let num_eq = b_eq.number();
    let shown_eq = b_eq.slot("shown", num_eq, |e| { e.number(0.0); });
    b_eq.slot_saved(shown_eq);
    let missed_eq = b_eq.slot("missed", num_eq, |e| { e.number(0.0); });
    b_eq.slot_saved(missed_eq);
    let comp_eq = b_eq.component("Ping");
    let ping_eq = b_eq.route("ping", comp_eq, Presentation::Push);
    let start_eq = b_eq.action("start", &[], &[], |_| {});
    let show_eq = b_eq.action("show_ping", &[], &[shown_eq], |e| {
        e.slot(shown_eq).number(1.0).add().store(shown_eq);
        e.go(ping_eq, true);
    });
    let miss_eq = b_eq.action("on_miss", &[], &[missed_eq], |e| {
        e.slot(missed_eq).number(1.0).add().store(missed_eq);
    });
    b_eq.entry(start_eq, &[]);
    let t_eq = b_eq.task("heartbeat", |e| { e.boolean(true); }, TaskSchedule::Every(10_000), show_eq);
    b_eq.task_within(t_eq, 10_000).task_else(t_eq, miss_eq);
    let plan_eq = Plan::load(b_eq.finish(), &Provides::nothing()).unwrap();

    let s0 = deliver(&plan_eq, &Record::new(&plan_eq, RecordId(13)).unwrap(), 0, Side::Server, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let s10 = deliver(&plan_eq, &s0.record, 10_000, Side::Server, EventKind::Wake);
    assert_eq!(
        s10.record.owed().tasks,
        vec![OwedTask {
            task: TaskId(0),
            from: Moment(10_000),
            armed: Moment(0),
            due: Moment(10_000),
        }]
    );
    assert_eq!(s10.record.wake(), Some(Moment(20_000)));
    let s20 = deliver(&plan_eq, &s10.record, 20_000, Side::Server, EventKind::Wake);
    assert_eq!(s20.record.slot(missed_eq), Some(&Value::number(1.0).unwrap()), "expired owed task must run else before beat 20_000 overwrites it");
    assert_eq!(
        s20.record.owed().tasks,
        vec![OwedTask {
            task: TaskId(0),
            from: Moment(20_000),
            armed: Moment(0),
            due: Moment(20_000),
        }]
    );
}

#[test]
fn rearmed_after_task_with_key_remains_reloadable_and_preserves_send_cause() {
    let mut b = Builder::new("app", "rearmed-owed", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let num = b.number();
    let count = b.slot("count", num, |e| {
        e.number(0.0);
    });
    b.slot_saved(count);
    let track = b.declare_told("track", &[], primer_plan::Place::Server);
    let comp = b.component("Offer");
    let offer = b.route("offer", comp, Presentation::Push);
    let noop = b.action("noop", &[], &[], |_| {});
    let show = b.action("show_offer", &[], &[count], |e| {
        e.slot(count).number(1.0).add().store(count);
        e.send(track, 0);
        e.go(offer, true);
    });
    b.entry(noop, &[]);
    let task = b.task("offer_task", |e| { e.boolean(true); }, TaskSchedule::After(10), show);
    b.task_key(task, |e| {
        e.app_open();
    });
    b.task_within(task, 100);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();

    // Start on server at t=0 with app_open=false: arms key=false, due at 10.
    let s0 = deliver(&plan, &Record::new(&plan, RecordId(21)).unwrap(), 0, Side::Server, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let s10 = deliver(&plan, &s0.record, 10, Side::Server, EventKind::Wake);
    assert_eq!(
        s10.record.owed().tasks,
        vec![OwedTask {
            task: TaskId(0),
            from: Moment(10),
            armed: Moment(0),
            due: Moment(0),
        }]
    );
    // Key changes at t=11 while still on server -> rearms as Armed { at: 11 }, due at 21.
    let s11 = deliver(
        &plan,
        &s10.record,
        11,
        Side::Server,
        EventKind::Known {
            items: vec![KnownItem::Fact {
                fact: KnownFact::Here,
                value: Value::Bool(true),
                changed: Moment(11),
                became_true: Some(Moment(11)),
            }],
        },
    );
    let handoff = s11.record.clone().give(&plan).unwrap();
    // Client arrives at t=21: settles owed task from t=10 (preserving Cause) AND settles rearmed t=11 firing cleanly.
    let arrived = deliver(
        &plan,
        &handoff,
        21,
        Side::Client,
        EventKind::Arrive {
            items: here_and_clear_items(21),
            given: Vec::new(),
        },
    );
    // Must reload without RecordMismatch!
    let reloaded = Record::load(&plan, arrived.record.save()).expect("returned record must remain reloadable");
    assert!(reloaded.owed().is_empty());
    assert_eq!(reloaded.slot(count), Some(&Value::number(2.0).unwrap()));
    assert_eq!(reloaded.sends().len(), 2);
    assert_eq!(
        reloaded.sends()[0].cause,
        Some(nux_machine::Cause {
            task: TaskId(0),
            armed: Moment(0),
            due: Moment(0),
            index: 0,
        })
    );
    assert_eq!(
        reloaded.sends()[1].cause,
        Some(nux_machine::Cause {
            task: TaskId(0),
            armed: Moment(11),
            due: Moment(11),
            index: 0,
        })
    );
}

#[test]
fn owed_entry_settles_before_owed_task_when_both_expire_together() {
    let mut b = Builder::new("app", "entry-before-task", 1);
    b.needs_server(true);
    let boolean = b.boolean();
    let entry_else_ran = b.slot("entry_else_ran", boolean, |e| { e.boolean(false); });
    b.slot_saved(entry_else_ran);
    let task_else_ran = b.slot("task_else_ran", boolean, |e| { e.boolean(false); });
    b.slot_saved(task_else_ran);
    let comp = b.component("C");
    let r = b.route("r", comp, Presentation::Push);
    let show = b.action("show", &[], &[], |e| { e.go(r, false); });
    let entry_else = b.action("entry_else", &[], &[entry_else_ran], |e| {
        e.boolean(true).store(entry_else_ran);
        e.exit();
    });
    let task_else = b.action("task_else", &[], &[task_else_ran], |e| {
        e.boolean(true).store(task_else_ran);
        e.exit();
    });
    let entry = b.entry(show, &[]);
    b.entry_within(entry, 10_000).entry_else(entry, entry_else);
    let task = b.task("t", |e| { e.boolean(true); }, TaskSchedule::After(5_000), show);
    b.task_within(task, 5_000).task_else(task, task_else);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();

    let s0 = deliver(&plan, &Record::new(&plan, RecordId(22)).unwrap(), 0, Side::Server, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let s5 = deliver(&plan, &s0.record, 5_000, Side::Server, EventKind::Wake);
    assert!(s5.record.owed().entry.is_some());
    assert_eq!(s5.record.owed().tasks.len(), 1);
    // Both entry (0 + 10_000) and task (5_000 + 5_000) expire at t=10_000:
    // entry must settle first and exit, skipping task_else.
    let s10 = deliver(&plan, &s5.record, 10_000, Side::Server, EventKind::Wake);
    assert_eq!(s10.record.slot(entry_else_ran), Some(&Value::Bool(true)));
    assert_eq!(s10.record.slot(task_else_ran), Some(&Value::Bool(false)));
    assert_eq!(s10.record.ended(), Some(Ending::Exited));
}

#[test]
fn move_record_drops_owed_task_when_destination_belongs_to_different_rest_entry() {
    // v1: ordinary event entry + timed task `evening_offer`.
    let mut b1 = Builder::new("app", "own-move", 1);
    b1.needs_server(true);
    let comp1 = b1.component("Offer");
    let offer1 = b1.route("offer", comp1, Presentation::Push);
    let noop1 = b1.action("noop", &[], &[], |_| {});
    let show1 = b1.action("show", &[], &[], |e| { e.go(offer1, false); });
    b1.entry(noop1, &[]);
    let t1 = b1.task("evening_offer", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show1);
    b1.task_within(t1, 5_000);
    let plan1 = Plan::load(b1.finish(), &Provides::nothing()).unwrap();

    let s0 = deliver(&plan1, &Record::new(&plan1, RecordId(23)).unwrap(), 0, Side::Server, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let s1 = deliver(&plan1, &s0.record, 1_000, Side::Server, EventKind::Wake);
    assert_eq!(s1.record.owed().tasks.len(), 1);

    // v2: same event entry at 0, PLUS `evening_offer` is now exclusive to its own `On::Rest(Some(task))` entry at 1.
    let mut b2 = Builder::new("app", "own-move", 2);
    b2.needs_server(true);
    let comp2 = b2.component("Offer");
    let offer2 = b2.route("offer", comp2, Presentation::Push);
    let noop2 = b2.action("noop", &[], &[], |_| {});
    let show2 = b2.action("show", &[], &[], |e| { e.go(offer2, false); });
    b2.entry(noop2, &[]);
    let t2 = b2.task("evening_offer", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show2);
    b2.task_within(t2, 5_000);
    let rest_entry = b2.entry(noop2, &[]);
    b2.entry_on(rest_entry, primer_plan::Place::Server, primer_plan::On::Rest(Some(t2)))
        .entry_frequency(rest_entry, primer_plan::Frequency::Once);
    b2.task_starts(t2, rest_entry);
    let plan2 = Plan::load(b2.finish(), &Provides::nothing()).unwrap();

    let moved = nux_machine::move_record(&plan1, &plan2, &s1.record, Moment(2_000))
        .expect("version move must succeed");
    assert!(moved.record.owed().tasks.is_empty(), "owed task exclusive to another entry must be dropped");
    assert!(
        moved.set_aside.iter().any(|e| e.kind == nux_machine::SetAsideKind::OwedDropped && e.name == "evening_offer"),
        "dropped owed task must appear in set_aside: {:?}",
        moved.set_aside
    );
}

#[test]
fn rest_start_defers_started_note_until_owed_task_actually_runs() {
    let mut b = Builder::new("app", "rest-unsaid", 1);
    b.needs_server(true);
    let comp = b.component("Offer");
    let offer = b.route("offer", comp, Presentation::Push);
    let noop = b.action("noop", &[], &[], |_| {});
    let show = b.action("show", &[], &[], |e| { e.go(offer, false); });
    let task = b.task("rest_offer", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
    b.task_within(task, 5_000);
    let rest_entry = b.entry(noop, &[]);
    b.entry_on(rest_entry, primer_plan::Place::Server, primer_plan::On::Rest(Some(task)))
        .entry_frequency(rest_entry, primer_plan::Frequency::Once);
    b.task_starts(task, rest_entry);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();

    let s0 = deliver(&plan, &Record::new(&plan, RecordId(24)).unwrap(), 0, Side::Server, EventKind::Start { entry: rest_entry, fields: vec![] });
    assert!(s0.record.is_unsaid());
    assert!(!s0.effects.iter().any(|e| matches!(e, Effect::Note { kind: nux_machine::NoteKind::Started, .. })));

    // Task comes due while away -> owed, still no action executed -> Started remains unsaid.
    let s1 = deliver(&plan, &s0.record, 1_000, Side::Server, EventKind::Wake);
    assert!(s1.record.is_unsaid());
    assert!(!s1.effects.iter().any(|e| matches!(e, Effect::Note { kind: nux_machine::NoteKind::Started, .. })));
    Record::load(&plan, s1.record.save()).expect("unsaid owed rest record must reload");

    // Path A: expires with no else -> finishes without ever emitting Started.
    let expired = deliver(&plan, &s1.record, 6_000, Side::Server, EventKind::Wake);
    assert_eq!(expired.record.ended(), Some(Ending::Finished));
    assert!(expired.record.is_unsaid());
    assert!(!expired.effects.iter().any(|e| matches!(e, Effect::Note { kind: nux_machine::NoteKind::Started, .. })));
    Record::load(&plan, expired.record.save()).expect("unsaid finished rest record must reload");

    // Path B: client arrives before deadline -> delivers action and emits Started once.
    let handoff = s1.record.clone().give(&plan).unwrap();
    let arrived = deliver(
        &plan,
        &handoff,
        3_000,
        Side::Client,
        EventKind::Arrive {
            items: here_and_clear_items(3_000),
            given: Vec::new(),
        },
    );
    assert!(!arrived.record.is_unsaid());
    assert!(arrived.effects.iter().any(|e| matches!(e, Effect::Note { kind: nux_machine::NoteKind::Started, .. })));
    assert_eq!(arrived.record.presented().len(), 1);
}

#[test]
fn unsaid_rest_entry_allows_non_task_send_and_preserves_unsaid_when_move_drops_within() {
    // v1: `on rest` entry runs a server action that emits a non-task send and arms an `every` task with `within`.
    let make_plan = |version: u32, with_within: bool| {
        let mut b = Builder::new("app", "rest-send-move", version);
        b.needs_server(true);
        let track = b.declare_told("track", &[], primer_plan::Place::Server);
        let comp = b.component("Offer");
        let offer = b.route("offer", comp, Presentation::Push);
        let entry_act = b.action("entry_act", &[], &[], |e| {
            e.send(track, 0);
        });
        let show = b.action("show", &[], &[], |e| {
            e.go(offer, false);
        });
        let task = b.task("heartbeat", |e| { e.boolean(true); }, TaskSchedule::Every(10_000), show);
        if with_within {
            b.task_within(task, 5_000);
        }
        let rest_entry = b.entry(entry_act, &[]);
        b.entry_on(rest_entry, primer_plan::Place::Server, primer_plan::On::Rest(None));
        b.task_starts(task, rest_entry);
        (Plan::load(b.finish(), &Provides::nothing()).unwrap(), rest_entry)
    };

    let (v1, rest_entry) = make_plan(1, true);
    let s0 = deliver(&v1, &Record::new(&v1, RecordId(25)).unwrap(), 0, Side::Server, EventKind::Start { entry: rest_entry, fields: vec![] });
    assert!(s0.record.is_unsaid());
    assert_eq!(s0.record.sends().len(), 1);
    assert_eq!(s0.record.sends()[0].cause, None);
    // Must reload cleanly even though the entry's own `do` made a non-task send.
    Record::load(&v1, s0.record.save()).expect("unsaid rest record with non-task entry send must reload");

    // Task comes due at 10_000 while away -> owed, still unsaid.
    let s10 = deliver(&v1, &s0.record, 10_000, Side::Server, EventKind::Wake);
    assert!(s10.record.is_unsaid());
    assert_eq!(s10.record.owed().tasks.len(), 1);

    // Tampering `item.due` above `task.fired` after clock advances must be rejected on load.
    let s11 = deliver(&v1, &s10.record, 11_000, Side::Server, EventKind::Known { items: vec![] });
    let mut bad_due = s11.record.save();
    bad_due.owed.tasks[0].due = Moment(11_000);
    assert!(
        Record::load(&v1, bad_due).is_err(),
        "owed task cause `due` past task `fired` must be rejected on load"
    );

    // Move to v2 which removes `within`: must preserve `unsaid = true` AND keep
    // the original `Every(10_000)` beat schedule (next beat at 20_000, not shifted to 22_000).
    let (v2, _) = make_plan(2, false);
    let moved = nux_machine::move_record(&v1, &v2, &s10.record, Moment(12_000)).expect("move removing within must succeed");
    assert!(moved.record.is_unsaid(), "unsaid must survive move that drops unexecuted owed task");
    assert!(moved.record.owed().tasks.is_empty());
    assert_eq!(moved.record.wake(), Some(Moment(20_000)), "removing within must not shift repeating schedule");
    let next_beat = deliver(&v2, &moved.record, 20_000, Side::Server, EventKind::Wake);
    let handoff = next_beat.record.clone().give(&v2).unwrap();
    let arrived = deliver(
        &v2,
        &handoff,
        20_500,
        Side::Client,
        EventKind::Arrive { items: here_and_clear_items(20_500), given: Vec::new() },
    );
    assert!(!arrived.record.is_unsaid());
    assert!(arrived.effects.iter().any(|e| matches!(e, Effect::Note { kind: nux_machine::NoteKind::Started, .. })));

    // Also verify an expired `After` task on an unsaid rest record stays `Spent` (not resurrected)
    // when a second task keeps the record alive and a move removes `within`.
    let make_after_plan = |version: u32, with_within: bool| {
        let mut b = Builder::new("app", "rest-spent-move", version);
        b.needs_server(true);
        let comp = b.component("Offer");
        let offer = b.route("offer", comp, Presentation::Push);
        let noop = b.action("noop", &[], &[], |_| {});
        let show = b.action("show", &[], &[], |e| { e.go(offer, false); });
        let once_task = b.task("once_offer", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
        if with_within {
            b.task_within(once_task, 2_000);
        }
        let keeper = b.task("keeper", |e| { e.boolean(true); }, TaskSchedule::After(50_000), noop);
        let rest_entry = b.entry(noop, &[]);
        b.entry_on(rest_entry, primer_plan::Place::Server, primer_plan::On::Rest(None));
        b.task_starts(once_task, rest_entry);
        b.task_starts(keeper, rest_entry);
        (Plan::load(b.finish(), &Provides::nothing()).unwrap(), rest_entry)
    };
    let (a1, a_rest) = make_after_plan(1, true);
    let a_s0 = deliver(&a1, &Record::new(&a1, RecordId(27)).unwrap(), 0, Side::Server, EventKind::Start { entry: a_rest, fields: vec![] });
    let a_s1 = deliver(&a1, &a_s0.record, 1_000, Side::Server, EventKind::Wake);
    let a_s3 = deliver(&a1, &a_s1.record, 3_000, Side::Server, EventKind::Wake);
    assert!(a_s3.record.is_unsaid());
    assert!(a_s3.record.owed().tasks.is_empty());
    assert_eq!(a_s3.record.tasks()[0].state, nux_machine::TaskState::Spent);
    let (a2, _) = make_after_plan(2, false);
    let a_moved = nux_machine::move_record(&a1, &a2, &a_s3.record, Moment(4_000)).expect("move must succeed");
    assert!(a_moved.record.is_unsaid());
    assert_eq!(a_moved.record.tasks()[0].state, nux_machine::TaskState::Spent, "expired After task must stay Spent after removing within");
}

#[test]
fn task_else_fallback_preserves_task_send_cause_on_expiration_and_late_wake() {
    let mut b = Builder::new("app", "else-cause", 1);
    b.needs_server(true);
    let track = b.declare_told("track", &[], primer_plan::Place::Server);
    let comp = b.component("Offer");
    let offer = b.route("offer", comp, Presentation::Push);
    let noop = b.action("noop", &[], &[], |_| {});
    let show = b.action("show", &[], &[], |e| { e.go(offer, false); });
    let fallback = b.action("give_up", &[], &[], |e| {
        e.send(track, 0);
        e.exit();
    });
    b.entry(noop, &[]);
    let task = b.task("evening_offer", |e| { e.boolean(true); }, TaskSchedule::After(1_000), show);
    b.task_within(task, 5_000).task_else(task, fallback);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();

    let s0 = deliver(&plan, &Record::new(&plan, RecordId(26)).unwrap(), 0, Side::Server, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let expected_cause = Some(nux_machine::Cause {
        task: TaskId(0),
        armed: Moment(0),
        due: Moment(0),
        index: 0,
    });

    // Path 1: owed at t=1_000, expires in settle_owed at t=6_000.
    let s1 = deliver(&plan, &s0.record, 1_000, Side::Server, EventKind::Wake);
    let expired = deliver(&plan, &s1.record, 6_000, Side::Server, EventKind::Wake);
    assert_eq!(expired.record.sends().len(), 1);
    assert_eq!(expired.record.sends()[0].cause, expected_cause);

    // Path 2: late arrive past deadline at t=7_000 runs owe_task -> RunElse immediately.
    let late = deliver(
        &plan,
        &s0.record,
        7_000,
        Side::Client,
        EventKind::Arrive { items: here_and_clear_items(7_000), given: Vec::new() },
    );
    assert_eq!(late.record.sends().len(), 1);
    assert_eq!(late.record.sends()[0].cause, expected_cause);
}
