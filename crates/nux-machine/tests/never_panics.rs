//! `step` never panics and never loops: seeded random events, valid and
//! not, against the scenario 5.1 plan and against seeded random plans with
//! routes, close actions, handlers, entries, exits, requests, told sends
//! on either side, resources and facts, `now` and `since`, a derive marked as a fact,
//! tasks of each schedule with and without a key,
//! entries with and without a `within` and an `else`, and programs that do
//! and do not need the server, sends into mutations of each mode and `none`
//! assigned to them; the events include `known`, `wake`, `arrive` (given
//! saved values or none) and `reply` (a value or a failure) and
//! `refreshed`, on either side, and `now` mostly moves forward. Every step
//! returns, its effects stay inside `MAX_EFFECTS`, and the record it returns
//! loads again from its saved form. Random saved records, with random told
//! sends, owed actions, tasks and mutations, are loaded or refused.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Cause, Heard, Effect, Ending, Event, EventKind, Failure, FailureCode, FaultCode, GivenValue, Id, Instance, KnownFact, KnownItem, Moment, Out,
    Owed, OwedEntry, Presented, ReadAnswer, Record, RecordId, Reply, ResourceState, Saved, Sent, Side, Taken, TaskRecord,
    TaskState, View, Waiting, step, take_ending,
};
use primer_plan::limits::{MAX_COUNTER, MAX_EFFECTS, MAX_OPEN_COUNTER, MAX_REQUESTS, MAX_STEP_NUMBERS};
use primer_plan::{
    ActionId, Builder, ComponentId, EntryId, ExternId, FactId, FactRef, HandlerId, Mode, MutationId, Place, Plan,
    PlanName, Presentation, Provides, ReadId, ResourceId, RouteId, RowId, SlotId, TaskId, TaskSchedule, Value,
};

/// xorshift64, seeded by hand so every run sees the same cases.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    fn below(&mut self, n: u64) -> u64 {
        self.next() % n.max(1)
    }

    fn chance(&mut self, percent: u64) -> bool {
        self.below(100) < percent
    }
}

fn any_value(rng: &mut Rng, depth: u32) -> Value {
    match rng.below(if depth > 2 { 5 } else { 8 }) {
        0 => Value::number([0.0, 1.0, -2.5, f64::MAX][rng.below(4) as usize]).unwrap(),
        1 => Value::Bool(rng.chance(50)),
        2 => Value::text(["", "a", "closed"][rng.below(3) as usize]),
        3 => Value::None,
        4 => Value::Moment(rng.below(10_000) as i64),
        5 => Value::some(any_value(rng, depth + 1)),
        6 => Value::List((0..rng.below(3)).map(|_| any_value(rng, depth + 1)).collect()),
        _ => Value::Record((0..rng.below(3)).map(|_| any_value(rng, depth + 1)).collect()),
    }
}

/// Values that usually fit `count` number fields, and sometimes do not.
fn values(rng: &mut Rng, count: usize) -> Vec<Value> {
    let mut values: Vec<Value> = (0..count)
        .map(|_| {
            if rng.chance(80) {
                Value::number(rng.below(5) as f64).unwrap()
            } else {
                any_value(rng, 0)
            }
        })
        .collect();
    if rng.chance(5) {
        values.push(any_value(rng, 0));
    }
    values
}

/// Scenario 5.1's plan.
fn paywall() -> Plan {
    let mut b = Builder::new("app", "onboarding", 1);
    let paywall_component = b.component("Paywall");
    let paywall = b.route("paywall", paywall_component, Presentation::Sheet);
    let show = b.action("show_paywall", &[], &[], |e| {
        e.go(paywall, false);
    });
    let close = b.action("close", &[], &[], |e| {
        e.dismiss_with(Some("closed"));
    });
    b.handler(paywall_component, "close", &[], close, &[]);
    b.entry(show, &[]);
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

/// The told sends every random plan has: `pay(amount)` (client),
/// `log(line)` and `seen(v)` (server).
const PAY: ExternId = ExternId(0);
const LOG: ExternId = ExternId(1);
const SEEN: ExternId = ExternId(2);
/// `save` (server; answered with `{x}`), sent into the mutations `newest`,
/// `queue` and `parallel`, in that order.
const SAVE: ExternId = ExternId(3);
const MUTATIONS: u64 = 3;

/// One statement of an action: a request, a store, a send, or a check that
/// trips.
fn statement(rng: &mut Rng, e: &mut primer_plan::Emitter, routes: u32, n: SlotId, flag: SlotId, stored: &mut [bool; 2]) {
    match rng.below(17) {
        15 => {
            e.text("s").send_into(SAVE, MutationId(rng.below(MUTATIONS) as u32), 1);
        }
        16 => {
            e.clear_mutation(MutationId(rng.below(MUTATIONS) as u32));
        }
        10 | 11 => {
            // A client send homes the action on the client.
            e.slot(n).send(PAY, 1);
        }
        12 => {
            e.slot(n).send(SEEN, 1);
        }
        13 => {
            // Fields of the wrong type: refused at the commit.
            e.boolean(true).send(LOG, 1);
        }
        14 => {
            e.text("x").send(LOG, 1);
        }
        0 | 1 => {
            e.go(RouteId(rng.below(u64::from(routes)) as u32), rng.chance(30));
        }
        2 => {
            e.back();
        }
        3 => {
            let reason = if rng.chance(50) { Some("why") } else { None };
            e.dismiss_with(reason);
        }
        4 => {
            // A reason of the wrong kind trips.
            e.number(1.0).dismiss();
        }
        5 => {
            e.exit();
        }
        6 if !stored[0] => {
            stored[0] = true;
            e.slot(n).number(1.0).add().store(n);
        }
        7 if !stored[1] => {
            stored[1] = true;
            e.slot(flag).not().store(flag);
        }
        8 => {
            e.none().unwrap().store(n);
        }
        _ => {
            e.go(RouteId(0), false);
        }
    }
}

/// A random plan: a few components and routes, actions made of random
/// statements, handlers with and without values and arguments, and entries
/// with exit conditions. Every reference is in range, so it loads.
fn random_plan(rng: &mut Rng) -> Plan {
    let mut b = Builder::new("app", "random", 1);
    b.needs_server(rng.chance(50));
    let num = b.number();
    let boolean = b.boolean();
    let n = b.slot("n", num, |e| {
        e.number(0.0);
    });
    let flag = b.slot("flag", boolean, |e| {
        e.boolean(false);
    });
    // Saved as the person goes, so an `arrive` may be given it.
    b.slot_saved(flag);
    b.derive("big", boolean, |e| {
        e.slot(n).number(3.0).greater_or_equal();
    });
    let text = b.text();
    b.declare_told("pay", &[("amount", num)], Place::Client);
    b.declare_told("log", &[("line", text)], Place::Server);
    b.declare_told("seen", &[("v", num)], Place::Server);
    let answer = b.shape(&[("x", num)]);
    b.declare_answered("save", &[("q", text)], Place::Server, answer);
    b.derive("saving", boolean, |e| {
        e.mutation_pending(MutationId(0));
    });
    let maybe_answer = b.optional(answer);
    b.derive("saved", maybe_answer, |e| {
        e.mutation_value(MutationId(1));
    });
    // What is known, and time: `away = match since(seen) { case some(d) =>
    // d, case none => 0s }`, a derive marked
    // as a fact over it, and `since` of that and of the host fact `vip`.
    let moment = b.moment();
    let duration = b.duration();
    let optional = b.optional(duration);
    let seen = b.resource("seen", moment, Place::Client, true);
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let away = b.derive("away", duration, |e| {
        let missing = e.label();
        let end = e.label();
        e.resource(seen).jump_if_none(missing).since().jump(end);
        e.place(missing).duration(0);
        e.place(end);
    });
    let gone = b.derive_fact("gone", |e| {
        e.derive(away).duration(5_000).greater_or_equal();
    });
    b.derive("since_gone", optional, |e| {
        e.since_fact(FactRef::Derive(gone));
    });
    b.derive("since_vip", optional, |e| {
        e.since_fact(FactRef::Host(vip));
    });
    let components: Vec<ComponentId> = (0..1 + rng.below(3)).map(|i| b.component(&format!("c{i}"))).collect();
    let routes = 1 + rng.below(4) as u32;
    for i in 0..routes {
        let component = components[rng.below(components.len() as u64) as usize];
        let presentation = Presentation::ALL[rng.below(6) as usize];
        b.route(&format!("r{i}"), component, presentation);
    }
    let action_count = 2 + rng.below(4);
    let all_params: Vec<usize> = (0..action_count).map(|_| rng.below(2) as usize).collect();
    let mut actions: Vec<(ActionId, usize)> = Vec::new();
    for i in 0..action_count {
        let params = all_params[i as usize];
        let shape: &[(&str, _)] = if params == 1 { &[("x", num)] } else { &[] };
        let count = rng.below(5);
        let seed = rng.next() | 1;
        let action = b.action(&format!("a{i}"), shape, &[n, flag], |e| {
            let mut local = Rng(seed);
            let mut stored = [false; 2];
            for _ in 0..count {
                statement(&mut local, e, routes, n, flag, &mut stored);
            }
            if params == 1 && !stored[0] && local.chance(50) {
                e.param(0).store(n);
            }
        });
        actions.push((action, params));
    }
    // Tasks run actions that take nothing.
    let takes_nothing: Vec<ActionId> = actions.iter().filter(|(_, p)| *p == 0).map(|(a, _)| *a).collect();
    // The mutations, `then` an action that takes nothing, or none.
    let then = |rng: &mut Rng| {
        (!takes_nothing.is_empty() && rng.chance(70))
            .then(|| takes_nothing[rng.below(takes_nothing.len() as u64) as usize])
    };
    let newest_then = then(rng);
    let queue_then = then(rng);
    b.mutation("newest", answer, Mode::Newest, newest_then);
    b.mutation("queue", answer, Mode::Queue, queue_then);
    b.mutation("parallel", answer, Mode::Parallel, None);
    if !takes_nothing.is_empty() {
        // Tasks of each schedule, some keyed.
        for i in 0..rng.below(3) {
            let action = takes_nothing[rng.below(takes_nothing.len() as u64) as usize];
            let when_kind = rng.below(3);
            let moment_of = |e: &mut primer_plan::Emitter| {
                e.resource(seen);
            };
            let schedule = match rng.below(4) {
                0 => TaskSchedule::After(1 + rng.below(5_000) as i64),
                1 => TaskSchedule::AfterMoment(&moment_of),
                2 => TaskSchedule::Every(1 + rng.below(5_000) as i64),
                _ => TaskSchedule::Change,
            };
            let task = b.task(
                &format!("t{i}"),
                |e| match when_kind {
                    0 => {
                        e.boolean(true);
                    }
                    1 => {
                        e.slot(flag);
                    }
                    _ => {
                        e.fact(vip);
                    }
                },
                schedule,
                action,
            );
            match rng.below(3) {
                0 => {
                    b.task_key(task, |e| {
                        e.slot(n);
                    });
                }
                1 => {
                    b.task_key(task, |e| {
                        e.fact(vip);
                    });
                }
                _ => {}
            }
        }
    }
    // Some routes run an action taking nothing when they are closed.
    for route in 0..routes {
        if let Some((action, _)) = actions.iter().find(|(_, p)| *p == 0) {
            if rng.chance(30) {
                b.on_close(RouteId(route), *action);
            }
        }
    }
    for component in &components {
        for kind in ["press", "close", "swap"] {
            if rng.chance(50) {
                continue;
            }
            let (action, params) = actions[rng.below(actions.len() as u64) as usize];
            let carries = rng.chance(50);
            let values: &[(&str, _)] = if carries { &[("v", num)] } else { &[] };
            let from_value = |e: &mut primer_plan::Emitter| {
                e.param(0);
            };
            let constant = |e: &mut primer_plan::Emitter| {
                e.number(2.0);
            };
            let arguments: Vec<&dyn Fn(&mut primer_plan::Emitter)> = match (params, carries) {
                (0, _) => vec![],
                (_, true) => vec![&from_value],
                (_, false) => vec![&constant],
            };
            b.handler(*component, kind, values, action, &arguments);
        }
    }
    for _ in 0..1 + rng.below(2) {
        let starts: Vec<ActionId> = actions.iter().filter(|(_, p)| *p == 0).map(|(a, _)| *a).collect();
        let action = starts.first().copied().unwrap_or(actions[0].0);
        let flag_holds = |e: &mut primer_plan::Emitter| {
            e.slot(flag);
        };
        let n_large = |e: &mut primer_plan::Emitter| {
            e.slot(n).number(4.0).greater_or_equal();
        };
        // Not a boolean: trips when checked.
        let wrong = |e: &mut primer_plan::Emitter| {
            e.number(1.0);
        };
        let mut exits: Vec<&dyn Fn(&mut primer_plan::Emitter)> = Vec::new();
        if rng.chance(50) {
            exits.push(&flag_holds);
        }
        if rng.chance(50) {
            exits.push(&n_large);
        }
        if rng.chance(10) {
            exits.push(&wrong);
        }
        let entry = b.entry(action, &exits);
        if rng.chance(40) {
            b.entry_within(entry, rng.below(5_000) as i64);
        }
        if rng.chance(40) && !starts.is_empty() {
            b.entry_else(entry, starts[rng.below(starts.len() as u64) as usize]);
        }
    }
    // The host performs the answered send; told sends ask nothing of it.
    let provides = Provides::nothing().performing([("save", Place::Server)]);
    // What a task's condition or an exit reads is saved, as the compiler
    // marks it.
    let mut t = b.finish();
    primer_plan::save_what_conditions_read(&mut t);
    Plan::load(t, &provides).unwrap()
}

/// An id of `record`'s, any.
fn any_id(rng: &mut Rng, record: &Record) -> Id {
    Id {
        record: record.id(),
        generation: record.generation(),
        counter: rng.below(record.counter().min(64) + 2),
    }
}

/// A random `known` item: mostly for a row the plan has, fitting, with
/// moments that go together.
fn known_item(rng: &mut Rng, plan: &Plan, now: Moment) -> KnownItem {
    let t = plan.tables();
    let changed = if rng.chance(90) { now } else { Moment(now.0 + rng.below(3) as i64 - 1) };
    match rng.below(4) {
        0 => KnownItem::Resource {
            resource: {
                let past = u64::from(rng.chance(10));
                ResourceId(rng.below(t.resources.len() as u64 + past) as u32)
            },
            state: match rng.below(4) {
                0 => ResourceState::Loading,
                1 => ResourceState::Failed,
                2 => ResourceState::Ready(any_value(rng, 0)),
                _ => ResourceState::Ready(Value::Moment(now.0 - rng.below(10_000) as i64)),
            },
            changed,
        },
        n => {
            let fact = match n {
                1 => KnownFact::Here,
                2 => KnownFact::Clear,
                _ => {
                    let past = u64::from(rng.chance(10));
                    KnownFact::Fact(FactId(rng.below(t.facts.len() as u64 + past) as u32))
                }
            };
            let value = if rng.chance(90) { Value::Bool(rng.chance(50)) } else { any_value(rng, 0) };
            let became_true = match (&value, rng.below(10)) {
                (_, 0) => Some(Moment(changed.0 + 1)),
                (Value::Bool(true), _) => Some(changed),
                (Value::Bool(false), 1..=3) => Some(Moment(changed.0 - rng.below(1_000) as i64)),
                _ => None,
            };
            KnownItem::Fact {
                fact,
                value,
                changed,
                became_true,
            }
        }
    }
}

/// A host's newer answers for reads: mostly for a read of the plan with the
/// arguments the record last asked or answered it for, sometimes for a
/// read it does not have, other arguments, or two for one read.
fn read_answers(rng: &mut Rng, plan: &Plan, record: &Record) -> Vec<ReadAnswer> {
    let reads = plan.tables().reads.len() as u64;
    (0..rng.below(4))
        .map(|_| {
            let past = u64::from(rng.chance(10));
            let read = ReadId(rng.below(reads + past) as u32);
            let held = record.reads().get(read.index()).and_then(|x| x.out_for.clone().or_else(|| x.answers.clone()));
            let asked = match &held {
                Some(Value::Record(fields)) => Some(fields.clone()),
                _ => None,
            };
            let arguments = match asked {
                Some(fields) if rng.chance(80) => fields,
                _ => {
                    let count = rng.below(2) as usize;
                    values(rng, count)
                }
            };
            let reply = if rng.chance(70) {
                Reply::Value(values(rng, 1))
            } else {
                Reply::Failure(Failure::offline())
            };
            ReadAnswer { read, arguments, reply }
        })
        .collect()
}

/// Up to two values given beside a copy: usually a slot of the plan with
/// a boolean, sometimes a slot past the plan's or any value, each with a
/// moment near `now`, before or after it.
fn given_values(rng: &mut Rng, plan: &Plan, now: Moment) -> Vec<GivenValue> {
    let slots = plan.tables().slots.len() as u64;
    (0..rng.below(3))
        .map(|_| {
            let past = u64::from(rng.chance(10));
            GivenValue {
                slot: SlotId(rng.below(slots + past) as u32),
                value: if rng.chance(70) { Value::Bool(rng.chance(50)) } else { any_value(rng, 0) },
                changed: Moment(now.0 - 5_000 + rng.below(10_000) as i64),
            }
        })
        .collect()
}

/// Mostly the client, sometimes the server.
fn side(rng: &mut Rng) -> Side {
    if rng.chance(70) { Side::Client } else { Side::Server }
}

/// A random event for `record`: usually well addressed, sometimes not.
fn random_event(rng: &mut Rng, plan: &Plan, record: &Record) -> Event {
    let last = record.now().unwrap_or(Moment(0));
    let now = match rng.below(20) {
        0 => Moment(rng.below(100_000) as i64),
        1 => Moment(last.0 - 1),
        2 => Moment(last.0 + 10_000 + rng.below(1_000_000) as i64),
        _ => Moment(last.0 + rng.below(3_000) as i64),
    };
    if rng.chance(10) {
        let count = rng.below(4);
        let items = (0..count).map(|_| known_item(rng, plan, now)).collect();
        return Event {
            now,
            side: side(rng),
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Known { items },
        };
    }
    if rng.chance(8) {
        let at = match record.wake() {
            Some(at) if rng.chance(80) => at,
            _ => now,
        };
        return Event {
            now: at,
            side: side(rng),
            plan: plan.name(),
            generation: record.generation(),
            kind: EventKind::Wake,
        };
    }
    let t = plan.tables();
    let presented = record.presented();
    let instance = |rng: &mut Rng| match presented.len() {
        0 => Instance(rng.below(8)),
        len if rng.chance(85) => presented[rng.below(len as u64) as usize].instance,
        _ => Instance(rng.below(64)),
    };
    let kind = match rng.below(10) {
        0 | 1 => EventKind::Start {
            entry: EntryId(rng.below(t.entries.len() as u64 + 1) as u32),
            fields: values(rng, 0),
        },
        2 => EventKind::Closed { instance: instance(rng) },
        8 if rng.chance(30) => EventKind::Refreshed {
            answers: read_answers(rng, plan, record),
        },
        8 => EventKind::Opened,
        // Now and then an opened link's address, some too long to match.
        9 if rng.chance(30) => EventKind::Navigate {
            address: match rng.below(4) {
                0 => "/".to_owned(),
                1 => "/plans?code=x+y%21".to_owned(),
                2 => "/%FF/100%".to_owned(),
                _ => "/".repeat(70_000),
            },
        },
        9 => EventKind::Arrive {
            items: Vec::new(),
            given: given_values(rng, plan, now),
        },
        5 if !t.mutations.is_empty() => {
            // Mostly a send that is out, with a value or a failure.
            let out: Vec<Id> = record.mutations().iter().flat_map(|m| m.out.iter().map(|out| out.id)).collect();
            let call = match out.len() {
                0 => any_id(rng, record),
                len if rng.chance(85) => out[rng.below(len as u64) as usize],
                _ => any_id(rng, record),
            };
            let reply = if rng.chance(70) {
                Reply::Value(values(rng, 1))
            } else {
                Reply::Failure(Failure {
                    code: FailureCode::ALL[rng.below(5) as usize],
                    reason: "down".into(),
                    message: if rng.chance(95) { "Try again.".into() } else { "x".repeat(70_000) },
                })
            };
            EventKind::Reply { call, reply }
        }
        _ => {
            let handler = HandlerId(rng.below(t.handlers.len() as u64 + 1) as u32);
            let count = t.event_values(handler).map_or(0, <[_]>::len);
            EventKind::Scene {
                instance: instance(rng),
                path: vec![],
                heard: Heard::Handler(handler),
                values: values(rng, count),
            }
        }
    };
    let mut event = Event {
        now,
        side: side(rng),
        plan: plan.name(),
        generation: record.generation(),
        kind,
    };
    if rng.chance(5) {
        event.generation = event.generation.wrapping_add(1);
    }
    if rng.chance(5) {
        event.plan = PlanName(event.plan.0 ^ 0xff);
    }
    event
}

/// Section 7, whatever the record says: on the server a step never
/// presents, never calls a `client` declaration and never keeps a told send
/// of one.
fn server_holds(side: Side, before: &Record, after: &Record, effects: &[Effect]) {
    if side == Side::Server {
        assert!(
            !effects.iter().any(|e| matches!(e, Effect::Present { .. } | Effect::Call { place: Place::Client, .. })),
            "{effects:?}"
        );
        let client = |record: &Record| record.sends().iter().filter(|sent| sent.send == PAY).count();
        assert!(client(after) <= client(before), "{:?}", after.sends());
    }
}

/// A random walk of events against fresh records of `plan`.
fn walk(rng: &mut Rng, plan: &Plan, events: usize) -> (usize, usize) {
    let mut record = Record::new(plan, RecordId(rng.below(100))).unwrap();
    let mut view = View::default();
    let mut ended = 0;
    let mut stepped = 0;
    for _ in 0..events {
        let event = random_event(rng, plan, &record);
        let side = event.side;
        let before = record.clone();
        let result = step(plan, record, view, event);
        assert!(result.effects.len() <= MAX_EFFECTS as usize, "{} effects", result.effects.len());
        server_holds(side, &before, &result.record, &result.effects);
        // The view follows the record on a client and is empty on the
        // server, and settling it again keeps it as it is.
        if side == Side::Server {
            assert_eq!(result.view, View::default());
        } else {
            let instances: Vec<_> = result.view.instances.iter().map(|v| v.instance).collect();
            let presented: Vec<_> = result.record.presented().iter().map(|p| p.instance).collect();
            assert_eq!(instances, presented);
            assert_eq!(nux_machine::settle(plan, &result.record, result.view.clone()), result.view);
        }
        view = result.view;
        if result.effects.is_empty() {
            // Nothing visible happened; the record only changes if an
            // action ran.
        } else {
            stepped += 1;
        }
        if result.record != before {
            // A record a step returns always loads again from its saved form.
            let loaded = Record::load(plan, result.record.save()).unwrap();
            assert_eq!(loaded, result.record);
        }
        record = result.record;
        if let Some(reason) = record.ended() {
            assert!(record.presented().is_empty());
            assert!(result.effects.iter().any(|e| matches!(e, Effect::End { reason: r } if *r == reason)));
            ended += 1;
            record = Record::new(plan, RecordId(rng.below(100))).unwrap();
        }
    }
    (stepped, ended)
}

#[test]
fn random_events_against_the_paywall_plan_never_panic() {
    let plan = paywall();
    let mut rng = Rng(0x5eed_0001);
    let (stepped, ended) = walk(&mut rng, &plan, 4_000);
    assert!(stepped > 100, "only {stepped} steps did anything");
    assert!(ended > 20, "only {ended} records ended");
}

#[test]
fn random_events_against_random_plans_never_panic() {
    let mut stepped = 0;
    let mut ended = 0;
    let mut faults = 0;
    // `opened` events that set the mark, and those step 1 dropped.
    let (mut opened, mut dropped) = (0, 0);
    for seed in 1..=60u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let plan = random_plan(&mut rng);
        let mut record = Record::new(&plan, RecordId(seed)).unwrap();
        for _ in 0..300 {
            let event = random_event(&mut rng, &plan, &record);
            let side = event.side;
            let before = record.clone();
            let opening = matches!(event.kind, EventKind::Opened);
            let result = step(&plan, record, View::default(), event);
            assert!(result.effects.len() <= MAX_EFFECTS as usize);
            server_holds(side, &before, &result.record, &result.effects);
            assert_eq!(Record::load(&plan, result.record.save()).unwrap(), result.record);
            if opening {
                if result.effects.is_empty() {
                    assert_eq!(result.record, before);
                    dropped += 1;
                } else {
                    assert!(result.record.is_open() || result.record.ended().is_some());
                    opened += 1;
                }
            }
            if !result.effects.is_empty() {
                stepped += 1;
            }
            record = result.record;
            if let Some(reason) = record.ended() {
                ended += 1;
                if matches!(reason, Ending::Fault(_)) {
                    faults += 1;
                }
                record = Record::new(&plan, RecordId(seed)).unwrap();
            }
        }
        let (more, done) = walk(&mut rng, &plan, 50);
        stepped += more;
        ended += done;
    }
    assert!(stepped > 1_000, "only {stepped} steps did anything");
    assert!(ended > 200, "only {ended} records ended");
    assert!(faults > 10, "only {faults} records ended in a fault");
    assert!(opened > 10 && dropped > 10, "opened: {opened} set the mark, {dropped} dropped");
}

/// Whatever records a walk on the server leaves, a copy given out and the
/// server's record after it load, and whatever a copy's walk on a client
/// leaves, the server taking it as an ending returns a record that loads.
/// (The step with `opened` is in the walk above; `Record::forwarded` and
/// `begin` offered a copy are in `begin.rs`'s property.)
#[test]
fn copies_given_and_endings_taken_load() {
    let (mut marked, mut unmarked, mut refused, mut taken, mut dropped, mut full) = (0, 0, 0, 0, 0, 0);
    let loads = |plan: &Plan, record: &Record| {
        assert_eq!(Record::load(plan, record.save()).as_ref().ok(), Some(record), "{:?}", record.save());
    };
    for seed in 1..=60u64 {
        let mut rng = Rng(seed.wrapping_mul(0x5175_cc1b_7272_20a9) | 1);
        let plan = random_plan(&mut rng);
        let mut server = Record::new(&plan, RecordId(seed)).unwrap();
        for _ in 0..200 {
            let mut event = random_event(&mut rng, &plan, &server);
            event.side = Side::Server;
            server = step(&plan, server, View::default(), event).record;
            if server.ended().is_some() && rng.chance(50) {
                server = Record::new(&plan, RecordId(seed)).unwrap();
            }
            if !rng.chance(20) {
                continue;
            }
            let mut given = server.clone();
            // A copy that would not load with its unsaved slots at their
            // start is refused, and the server's record is left as it was.
            let mut copy = match given.give(&plan) {
                Ok(copy) => copy,
                Err(fault) => {
                    assert_eq!(fault.code, FaultCode::RecordMismatch);
                    assert_eq!(given, server);
                    refused += 1;
                    continue;
                }
            };
            loads(&plan, &given);
            loads(&plan, &copy);
            if given.is_given() {
                marked += 1;
            } else {
                unmarked += 1;
            }
            // Mostly the server hears it opened.
            let at = given.now().unwrap_or(Moment(0));
            let heard = if rng.chance(70) {
                let opened = Event {
                    now: at,
                    side: Side::Server,
                    plan: plan.name(),
                    generation: given.generation(),
                    kind: EventKind::Opened,
                };
                step(&plan, given, View::default(), opened).record
            } else {
                given
            };
            // The copy walks on a client.
            for _ in 0..rng.below(12) {
                let mut event = random_event(&mut rng, &plan, &copy);
                event.side = Side::Client;
                copy = step(&plan, copy, View::default(), event).record;
            }
            match take_ending(&plan, &heard, copy) {
                Taken::Record(record) => {
                    loads(&plan, &record);
                    taken += 1;
                }
                Taken::Full { record, .. } => {
                    loads(&plan, &record);
                    full += 1;
                }
                Taken::Dropped => dropped += 1,
            }
        }
    }
    assert!(marked > 10 && unmarked > 10, "given: {marked} marked, {unmarked} not, {refused} refused");
    assert!(taken > 0 && dropped > 0, "endings: {taken} taken, {dropped} dropped, {full} full");
}

/// A saved record built from the parts of a real one and from random ones.
fn random_saved(rng: &mut Rng, plan: &Plan, real: &Saved) -> Saved {
    let mut saved = real.clone();
    if rng.chance(30) {
        saved.slots = (0..rng.below(4)).map(|_| any_value(rng, 0)).collect();
    } else if rng.chance(30) && !saved.slots.is_empty() {
        let at = rng.below(saved.slots.len() as u64) as usize;
        saved.slots[at] = any_value(rng, 0);
    }
    if rng.chance(30) {
        let routes = plan.tables().routes.len() as u64 + 2;
        saved.presented = (0..rng.below(40))
            .map(|i| Presented {
                route: RouteId(rng.below(routes) as u32),
                instance: Instance(if rng.chance(90) { 1 + 2 * i } else { rng.below(50) }),
            })
            .collect();
        let top = saved.presented.last().map_or(0, |p| p.instance.0);
        saved.counter = saved.counter.max(top + 2 + rng.below(3));
    }
    if rng.chance(20) {
        // Anywhere, and near each of the counter's limits.
        saved.counter = match rng.below(4) {
            0 => rng.next(),
            1 => MAX_OPEN_COUNTER - MAX_STEP_NUMBERS + 1 - rng.below(3),
            2 => MAX_OPEN_COUNTER + 1 - rng.below(3),
            _ => MAX_COUNTER - rng.below(2),
        };
    }
    if rng.chance(20) {
        saved.entry = if rng.chance(50) { None } else { Some(EntryId(rng.below(4) as u32)) };
    }
    if rng.chance(20) {
        saved.ended = if rng.chance(50) { None } else { Some(Ending::Exited) };
    }
    if rng.chance(20) {
        saved.first_shown = if rng.chance(50) { None } else { Some(Moment(5)) };
    }
    if rng.chance(5) {
        saved.generation = rng.next() as u32;
    }
    if rng.chance(10) {
        saved.now = if rng.chance(30) { None } else { Some(Moment(rng.below(10_000) as i64 - 10)) };
    }
    if rng.chance(15) {
        let pick = |rng: &mut Rng| match rng.below(4) {
            0 => None,
            _ => Some(Moment(rng.below(200) as i64 - 50)),
        };
        let tasks = plan.tables().tasks.len() as u64 + u64::from(rng.chance(10));
        saved.tasks = (0..tasks)
            .map(|_| TaskRecord {
                state: match rng.below(4) {
                    0 => TaskState::Idle,
                    1 => TaskState::Spent,
                    2 => TaskState::Due {
                        at: Moment(rng.below(100) as i64),
                    },
                    _ => TaskState::Armed {
                        at: Moment(rng.below(100) as i64),
                        due: pick(rng),
                    },
                },
                fired: pick(rng),
                key: match rng.below(4) {
                    0 => None,
                    1 => Some(Value::Bool(rng.chance(50))),
                    2 => Some(Value::number(rng.below(3) as f64).unwrap()),
                    _ => Some(any_value(rng, 0)),
                },
            })
            .collect();
    }
    if rng.chance(10) {
        for stamp in &mut saved.stamps {
            if rng.chance(30) {
                *stamp = if rng.chance(50) { None } else { Some(Moment(rng.below(100) as i64 - 10)) };
            }
        }
    }
    if rng.chance(15) {
        let now = saved.now.unwrap_or(Moment(0));
        match known_item(rng, plan, now) {
            KnownItem::Resource { resource, state, changed } => {
                if let Some(known) = saved.known.resources.get_mut(resource.0 as usize) {
                    known.state = state;
                    known.changed = rng.chance(80).then_some(changed);
                }
            }
            KnownItem::Fact {
                fact,
                value,
                changed,
                became_true,
            } => {
                let known = match fact {
                    KnownFact::Here => Some(&mut saved.known.here),
                    KnownFact::Clear => Some(&mut saved.known.clear),
                    KnownFact::Fact(id) => saved.known.facts.get_mut(id.0 as usize),
                };
                if let Some(known) = known {
                    known.value = value;
                    known.changed = rng.chance(80).then_some(changed);
                    known.became_true = became_true;
                }
            }
        }
    }
    if rng.chance(30) {
        let id = |rng: &mut Rng, counter: u64| Id {
            record: if rng.chance(90) { saved.id } else { RecordId(rng.below(3)) },
            generation: if rng.chance(90) { 0 } else { 1 + rng.below(2) as u32 },
            counter,
        };
        let mut counter = 1 + rng.below(4);
        // Mostly `seen` or `pay`, which carry a number; sometimes `log`, the
        // answered `save`, or a row past the table.
        saved.sends = (0..rng.below(4))
            .map(|_| {
                counter += 1 + rng.below(3);
                Sent {
                    id: id(rng, counter),
                    send: if rng.chance(80) { [SEEN, PAY][rng.below(2) as usize] } else { ExternId(rng.below(5) as u32) },
                    fields: values(rng, 1),
                    // Mostly none; sometimes a task the plan has or not, a
                    // due moment at or after the arming or before it, and an
                    // index inside an action's sends or past them.
                    cause: rng.chance(20).then(|| {
                        let armed = rng.below(1_000) as i64;
                        Cause {
                            task: TaskId(rng.below(plan.tables().tasks.len() as u64 + 1) as u32),
                            armed: Moment(armed),
                            due: Moment(armed + rng.below(300) as i64 - 50),
                            index: rng.below(u64::from(MAX_REQUESTS) + 1) as u32,
                        }
                    }),
                }
            })
            .collect();
        saved.counter = saved.counter.max(counter + 1 + rng.below(3));
    }
    if rng.chance(20) {
        // Mutations: mostly the plan's count, with values, failures, sends
        // out and waiting, fitting or not.
        let rows = plan.tables().mutations.len() + usize::from(rng.chance(10));
        let mut counter = saved.counter;
        saved.mutations = (0..rows)
            .map(|_| {
                let mut record = nux_machine::MutationRecord::default();
                if rng.chance(40) {
                    record.value = Some(Value::Record(values(rng, 1)));
                }
                if rng.chance(20) {
                    record.failure = Some(Failure {
                        code: FailureCode::Refused,
                        reason: String::new(),
                        message: "No.".into(),
                    });
                }
                for _ in 0..rng.below(3) {
                    counter += 1 + rng.below(2);
                    let ext = if rng.chance(90) { SAVE } else { ExternId(rng.below(5) as u32) };
                    record.out.push(Out {
                        id: Id {
                            record: saved.id,
                            generation: 0,
                            counter,
                        },
                        ext,
                    });
                }
                for _ in 0..rng.below(2) {
                    record.waiting.push(Waiting {
                        ext: SAVE,
                        arguments: if rng.chance(85) { vec![Value::text("s")] } else { values(rng, 1) },
                    });
                }
                record
            })
            .collect();
        saved.counter = saved.counter.max(counter + 1 + rng.below(3));
    }
    if rng.chance(15) {
        // The marks, on any record: loading refuses `open` on an ended one
        // and `given` on one not started or ended.
        saved.open = rng.chance(50);
        saved.given = rng.chance(50);
    }
    if rng.chance(25) {
        // Mostly the entry's, its moment around `now`.
        let now = saved.now.unwrap_or(Moment(0));
        let from = |rng: &mut Rng| Moment(now.0 + rng.below(3_000) as i64 - 2_000);
        saved.owed = Owed {
            entry: rng.chance(40).then(|| OwedEntry {
                args: if rng.chance(85) { vec![] } else { values(rng, 1) },
                from: from(rng),
            }),
            tasks: vec![],
        };
    }
    saved
}

#[test]
fn random_saved_records_load_or_are_refused_and_then_step_safely() {
    let mut loaded = 0;
    // Records saved open or given, loaded and refused.
    let (mut marked_loaded, mut marked_refused) = (0, 0);
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x2545_f491_4f6c_dd1d) | 1);
        let plan = random_plan(&mut rng);
        let mut record = Record::new(&plan, RecordId(1)).unwrap();
        let start = Event {
            now: Moment(0),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry: EntryId(0),
                fields: vec![],
            },
        };
        record = step(&plan, record, View::default(), start).record;
        let real = record.save();
        for _ in 0..100 {
            let saved = random_saved(&mut rng, &plan, &real);
            let marked = saved.open || saved.given;
            let result = Record::load(&plan, saved);
            if marked {
                if result.is_ok() {
                    marked_loaded += 1;
                } else {
                    marked_refused += 1;
                }
            }
            if let Ok(mut record) = result {
                loaded += 1;
                // A short walk from it, on either side.
                for _ in 0..4 {
                    let event = random_event(&mut rng, &plan, &record);
                    let side = event.side;
                    let before = record.clone();
                    let result = step(&plan, record, View::default(), event);
                    assert!(result.effects.len() <= MAX_EFFECTS as usize);
                    server_holds(side, &before, &result.record, &result.effects);
                    assert!(Record::load(&plan, result.record.save()).is_ok());
                    record = result.record;
                }
            }
        }
    }
    assert!(loaded > 200, "only {loaded} random records loaded");
    assert!(marked_loaded > 10 && marked_refused > 10, "marked: {marked_loaded} loaded, {marked_refused} refused");
}
