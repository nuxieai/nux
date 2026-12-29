//! Sends: a told send written with the other writes, kept on the record
//! with a stable id and delivered by `Record::delivered`, outliving the
//! end; a route's close action; the record's limits on sends; saved sends
//! checked on load. Then sends into mutations and their replies, and asked
//! reads of sources and theirs.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Effect, Ending, Event, EventKind, FaultCode, Heard, Id, Moment, ReadStatus, Record, RecordId, Saved, Sent, Side,
    StepResult, View, step,
};
use primer_plan::limits::{MAX_EFFECTS, MAX_SENDS, MAX_SENDS_SIZE};
use primer_plan::{Builder, EntryId, ExternId, HandlerId, Place, Plan, Presentation, Provides, ReadId, SlotId, TaskSchedule, Value};

fn num(n: f64) -> Value {
    Value::number(n).unwrap()
}

/// One component with a handler per rule. `shown(v)` is a told send;
/// `lookup(code) -> Found` is answered, so a told send may not name it.
/// `twice` is a derive over `n`. The entry's exit holds once `done` is set.
struct Sends {
    plan: Plan,
    shown: ExternId,
    lookup: ExternId,
    handlers: Vec<(&'static str, HandlerId)>,
}

fn sends() -> Sends {
    let mut b = Builder::new("app", "sends", 1);
    let num_ty = b.number();
    let boolean = b.boolean();
    let text = b.text();
    let found = b.shape(&[("d", num_ty)]);
    let n = b.slot("n", num_ty, |e| {
        e.number(0.0);
    });
    let done = b.slot("done", boolean, |e| {
        e.boolean(false);
    });
    let shown = b.declare_told("shown", &[("v", num_ty)], Place::Server);
    let lookup = b.declare_answered("lookup", &[("code", text)], Place::Server, found);
    b.derive("twice", num_ty, |e| {
        e.slot(n).slot(n).add();
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let quit = b.action("quit", &[], &[done], |e| {
        e.boolean(true).store(done);
    });
    let post = b.action("post", &[], &[], |e| {
        e.slot(n).send(shown, 1);
    });
    let risky = b.action("risky", &[], &[n], |e| {
        e.number(1.0).send(shown, 1);
        e.none().unwrap().store(n);
    });
    let wrong = b.action("wrong", &[], &[], |e| {
        e.text("ten").send(shown, 1);
    });
    let mut handlers = Vec::new();
    for (kind, action) in [("quit", quit), ("post", post), ("risky", risky), ("wrong", wrong)] {
        handlers.push((kind, b.handler(main, kind, &[], action, &[])));
    }
    b.entry(open, &[&|e| {
        e.slot(done);
    }]);
    // The host performs the answered send; the told one asks nothing of it.
    let provides = Provides::nothing().performing([("lookup", Place::Server)]);
    Sends {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        shown,
        lookup,
        handlers,
    }
}

/// A record of `sends`, stepped by hand.
struct Run<'c> {
    c: &'c Sends,
    record: Record,
}

impl<'c> Run<'c> {
    fn new(c: &'c Sends) -> Run<'c> {
        let mut run = Run {
            c,
            record: Record::new(&c.plan, RecordId(9)).unwrap(),
        };
        run.deliver(EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        });
        run
    }

    fn loaded(c: &'c Sends, saved: Saved) -> Run<'c> {
        Run {
            c,
            record: Record::load(&c.plan, saved).unwrap(),
        }
    }

    fn event(&self, kind: EventKind) -> Event {
        Event {
            now: Moment(1_000),
            side: Side::Client,
            plan: self.c.plan.name(),
            generation: self.record.generation(),
            kind,
        }
    }

    /// Step, check the effects stay inside `MAX_EFFECTS` and the record
    /// loads again, and keep it.
    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = self.event(kind);
        let StepResult { record, effects, .. } = step(&self.c.plan, self.record.clone(), View::default(), event);
        assert!(effects.len() <= MAX_EFFECTS as usize);
        assert_eq!(Record::load(&self.c.plan, record.save()).as_ref().ok(), Some(&record));
        self.record = record;
        effects
    }

    fn press(&mut self, kind: &str) -> Vec<Effect> {
        let handler = self.c.handlers.iter().find(|(k, _)| *k == kind).unwrap().1;
        let instance = self.record.presented().last().unwrap().instance;
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        })
    }
}

#[test]
fn a_send_joins_the_record_with_a_stable_id_and_leaves_once_delivered() {
    let c = sends();
    let mut run = Run::new(&c);
    let effects = run.press("post");
    // A told send is not an effect: it is kept on the record.
    assert_eq!(effects, [Effect::WakeAt { at: None }]);
    let first = run.record.sends()[0].clone();
    assert_eq!(first.send, c.shown);
    assert_eq!(first.fields, vec![num(0.0)]);
    assert_eq!(first.id.counter, 3);
    // The same step on the same record makes the same send.
    let mut again = Run::new(&c);
    again.press("post");
    assert_eq!(again.record.sends(), run.record.sends());
    run.press("post");
    let second = run.record.sends()[1].id;

    // Ids of no send change nothing; the named one leaves.
    let record = run.record.clone().delivered(&[Id { counter: 77, ..second }]);
    assert_eq!(record, run.record);
    let record = record.delivered(&[first.id]);
    assert_eq!(record.sends().len(), 1);
    assert_eq!(record.sends()[0].id, second);
    assert_eq!(Record::load(&c.plan, record.save()).unwrap(), record);
    let record = record.delivered(&[second, second]);
    assert!(record.sends().is_empty());
    assert_eq!(Record::load(&c.plan, record.save()).unwrap(), record);
}

#[test]
fn an_action_that_sends_then_trips_leaves_no_send() {
    let c = sends();
    let mut run = Run::new(&c);
    run.press("risky");
    assert!(run.record.sends().is_empty());
    assert_eq!(run.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
}

#[test]
fn a_send_whose_fields_do_not_fit_lands_nothing_and_faults() {
    let c = sends();
    let mut run = Run::new(&c);
    let effects = run.press("wrong");
    assert!(!effects.iter().any(|e| matches!(e, Effect::Call { .. })));
    assert!(run.record.sends().is_empty());
    assert_eq!(run.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
}

/// Sends stay on a record that ends, until they are delivered.
#[test]
fn sends_outlive_the_end() {
    let c = sends();
    let mut run = Run::new(&c);
    run.press("post");
    run.press("quit");
    assert_eq!(run.record.ended(), Some(Ending::Exited));
    assert_eq!(run.record.sends().len(), 1);
    let record = run.record.clone().delivered(&[run.record.sends()[0].id]);
    assert!(record.sends().is_empty());
    assert_eq!(Record::load(&c.plan, record.save()).unwrap(), record);
}

fn start_event(plan: &Plan) -> Event {
    Event {
        now: Moment(0),
        side: Side::Client,
        plan: plan.name(),
        generation: 0,
        kind: EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        },
    }
}
/// A route's close action runs once the closed component and everything
/// above it have left. Only the closed route's action runs.
#[test]
fn a_routes_close_action_runs_after_a_closed() {
    let mut b = Builder::new("app", "closing", 1);
    let num_ty = b.number();
    let closes = b.slot("closes", num_ty, |e| {
        e.number(0.0);
    });
    let main = b.component("Main");
    let lower = b.route("lower", main, Presentation::Push);
    let upper = b.route("upper", main, Presentation::Sheet);
    let open = b.action("open", &[], &[], |e| {
        e.go(lower, false).go(upper, false);
    });
    let counted = b.action("counted", &[], &[closes], |e| {
        e.slot(closes).number(1.0).add().store(closes);
    });
    let tripped = b.action("tripped", &[], &[closes], |e| {
        e.none().unwrap().store(closes);
    });
    b.on_close(lower, counted).on_close(upper, tripped);
    b.entry(open, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let start = |plan: &Plan| step(plan, Record::new(plan, RecordId(1)).unwrap(), View::default(), start_event(plan)).record;
    let closed = |plan: &Plan, record: Record, instance| {
        let event = Event {
            kind: EventKind::Closed { instance },
            ..start_event(plan)
        };
        let result = step(plan, record, View::default(), event);
        assert_eq!(Record::load(plan, result.record.save()).unwrap(), result.record);
        result
    };
    // Closing `lower` takes `upper` with it, then runs `lower`'s action only.
    let record = start(&plan);
    let lower_instance = record.presented()[0].instance;
    let result = closed(&plan, record, lower_instance);
    let names: Vec<&str> = result.effects.iter().map(Effect::name).collect();
    assert_eq!(names, ["pop", "pop", "note", "end"]);
    assert_eq!(result.record.slot(closes), Some(&num(1.0)));
    assert_eq!(result.record.ended(), Some(Ending::Finished));
    // A close action that trips ends the record in a fault, as any action.
    let record = start(&plan);
    let upper_instance = record.presented()[1].instance;
    let result = closed(&plan, record, upper_instance);
    assert_eq!(result.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
}

fn id(counter: u64) -> Id {
    Id {
        record: RecordId(9),
        generation: 0,
        counter,
    }
}

/// A record showing `main`, as saved, with `sends` sends of `shown`
/// carrying `field`, numbered after the `shown` note.
fn holding(c: &Sends, sends: u64, field: Value) -> Saved {
    let mut saved = Run::new(c).record.save();
    saved.sends = (0..sends)
        .map(|i| Sent {
            id: id(3 + i),
            send: c.shown,
            fields: vec![field.clone()],
            cause: None,
        })
        .collect();
    saved.counter = 3 + sends;
    saved
}

fn press_on(c: &Sends, saved: Saved, kind: &str) -> Record {
    let mut run = Run::loaded(c, saved);
    run.press(kind);
    run.record
}

#[test]
fn a_record_at_its_send_count_limit_steps_to_a_record_that_loads() {
    let c = sends();
    let record = press_on(&c, holding(&c, u64::from(MAX_SENDS) - 1, num(0.0)), "post");
    assert_eq!(record.sends().len(), MAX_SENDS as usize);
    let record = press_on(&c, holding(&c, u64::from(MAX_SENDS), num(0.0)), "post");
    assert_eq!(record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    assert_eq!(record.sends().len(), MAX_SENDS as usize);
    let saved = holding(&c, u64::from(MAX_SENDS) + 1, num(0.0));
    assert_eq!(Record::load(&c.plan, saved).unwrap_err().code, FaultCode::RecordMismatch);
}

/// The sends' fields together fill `MAX_SENDS_SIZE` exactly; one more send
/// trips, and one more saved is refused.
#[test]
fn a_record_at_its_send_size_limit_steps_to_a_record_that_loads() {
    let mut b = Builder::new("app", "big sends", 1);
    let text = b.text();
    let note = b.declare_told("note", &[("t", text)], Place::Server);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let post = b.action("post", &[], &[], |e| {
        e.text("z").send(note, 1);
    });
    let post = b.handler(main, "post", &[], post, &[]);
    b.entry(open, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let mut saved = step(&plan, Record::new(&plan, RecordId(9)).unwrap(), View::default(), start_event(&plan))
        .record
        .save();
    // A send counts one for itself plus its fields' sizes.
    let piece = Value::text("y".repeat(65_534));
    let per = 1 + piece.size().unwrap();
    assert_eq!(MAX_SENDS_SIZE % per, 0);
    let count = u64::from(MAX_SENDS_SIZE / per);
    saved.sends = (0..count)
        .map(|i| Sent {
            id: id(3 + i),
            send: note,
            fields: vec![piece.clone()],
            cause: None,
        })
        .collect();
    saved.counter = 3 + count;
    let record = Record::load(&plan, saved.clone()).unwrap();
    let event = Event {
        now: Moment(1),
        kind: EventKind::Scene {
            instance: record.presented()[0].instance,
            path: vec![],
            heard: Heard::Handler(post),
            values: vec![],
        },
        ..start_event(&plan)
    };
    let result = step(&plan, record, View::default(), event);
    assert_eq!(result.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    assert_eq!(result.record.sends().len(), count as usize);
    assert_eq!(Record::load(&plan, result.record.save()).unwrap(), result.record);
    // One more saved past the size is refused.
    saved.sends.push(Sent {
        id: id(3 + count),
        send: note,
        fields: vec![Value::text("z")],
        cause: None,
    });
    saved.counter += 1;
    assert_eq!(Record::load(&plan, saved).unwrap_err().code, FaultCode::RecordMismatch);
}

fn refused(c: &Sends, saved: Saved) {
    assert_eq!(Record::load(&c.plan, saved).unwrap_err().code, FaultCode::RecordMismatch);
}

#[test]
fn saved_sends_are_checked_against_the_plan() {
    let c = sends();
    let good = holding(&c, 2, num(1.0));
    assert!(Record::load(&c.plan, good.clone()).is_ok());

    // A send of an extern that does not exist, of one that is answered (its
    // reply lands in a mutation, so it is never kept as a told send), or
    // with fields of the wrong type.
    let mut saved = good.clone();
    saved.sends[0].send = ExternId(4);
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends[0].send = c.lookup;
    saved.sends[0].fields = vec![Value::text("SPRING")];
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends[0].fields = vec![Value::text("1")];
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends[0].fields = vec![];
    refused(&c, saved);

    // Numbers: taken twice, taken by an instance or its note, out of order,
    // zero, not below the counter, of another record or a later generation.
    let mut saved = good.clone();
    saved.sends[0].id = saved.sends[1].id;
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends[0].id.counter = 2;
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends.swap(0, 1);
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends[0].id.counter = 0;
    refused(&c, saved);
    let mut saved = good.clone();
    saved.counter -= 1;
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends[0].id.record = RecordId(8);
    refused(&c, saved);
    let mut saved = good.clone();
    saved.sends[1].id.generation = 1;
    refused(&c, saved.clone());
    saved.generation = 1;
    assert!(Record::load(&c.plan, saved).is_ok());
}

#[test]
fn saved_lifecycles_with_sends() {
    let c = sends();
    let showing = holding(&c, 1, num(1.0));
    assert!(Record::load(&c.plan, showing.clone()).is_ok());
    // Open with nothing presented, nothing out and nothing armed or owed: a
    // told send waits for no answer, so it does not hold a record open.
    let mut quiet = showing.clone();
    quiet.presented.clear();
    refused(&c, quiet.clone());
    // Ended, its sends kept until they are delivered.
    let mut ended = quiet;
    ended.ended = Some(Ending::Exited);
    ended.counter += 1;
    let record = Record::load(&c.plan, ended).unwrap();
    assert_eq!(record.sends().len(), 1);
    // An ended record keeps no derives.
    assert!(record.state().derives().is_empty());
    // Not started, with a send.
    let mut fresh = Record::new(&c.plan, RecordId(9)).unwrap().save();
    assert!(Record::load(&c.plan, fresh.clone()).is_ok());
    fresh.sends = showing.sends;
    refused(&c, fresh);
}

// Sends into mutations and their replies.

use nux_machine::{Failure, FailureCode, MutationRecord, Out, Reply, Waiting};
use primer_plan::limits::{MAX_OUT, MAX_VALUE_DEPTH};
use primer_plan::Mode;

/// One component with a handler per rule. `save(name) -> User` runs on the
/// server; `saved` takes the newest send and its `then`, `landed`, counts
/// in `count`; `queued` is a `queue` whose `then` counts in `queued_count`;
/// `many` is `parallel`. `busy` is `pending(saved)`, `broke` is
/// `failed(saved)`, `why` is `failure(saved)`.
struct Muts {
    plan: Plan,
    save: ExternId,
    count: SlotId,
    queued_count: SlotId,
    handlers: Vec<(&'static str, HandlerId)>,
}

const SAVED: usize = 0;
const QUEUED: usize = 1;
const MANY: usize = 2;

fn muts() -> Muts {
    let mut b = Builder::new("app", "mutations", 1);
    let num_ty = b.number();
    let boolean = b.boolean();
    let text = b.text();
    let user = b.shape(&[("name", text)]);
    let failure = b.failure_type();
    let maybe_failure = b.optional(failure);
    let count = b.slot("count", num_ty, |e| {
        e.number(0.0);
    });
    let queued_count = b.slot("queued_count", num_ty, |e| {
        e.number(0.0);
    });
    let save = b.declare_answered("save", &[("name", text)], Place::Server, user);
    let landed = b.action("landed", &[], &[count], |e| {
        e.slot(count).number(1.0).add().store(count);
    });
    let landed_q = b.action("landed_q", &[], &[queued_count], |e| {
        e.slot(queued_count).number(1.0).add().store(queued_count);
    });
    let saved = b.mutation("saved", user, Mode::Newest, Some(landed));
    let queued = b.mutation("queued", user, Mode::Queue, Some(landed_q));
    let many = b.mutation("many", user, Mode::Parallel, None);
    b.derive("busy", boolean, |e| {
        e.mutation_pending(saved);
    });
    b.derive("broke", boolean, |e| {
        e.mutation_failed(saved);
    });
    b.derive("why", maybe_failure, |e| {
        e.mutation_failure(saved, failure);
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let mut actions = Vec::new();
    for (kind, mutation) in [("save", saved), ("queue", queued), ("many", many)] {
        actions.push((kind, b.action(kind, &[], &[], |e| {
            e.text(kind).send_into(save, mutation, 1);
        })));
    }
    actions.push(("forget", b.action("forget", &[], &[], |e| {
        e.clear_mutation(saved);
    })));
    actions.push(("forget_q", b.action("forget_q", &[], &[], |e| {
        e.clear_mutation(queued);
    })));
    let mut handlers = Vec::new();
    for (kind, action) in actions {
        handlers.push((kind, b.handler(main, kind, &[], action, &[])));
    }
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([("save", Place::Server)]);
    Muts {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        save,
        count,
        queued_count,
        handlers,
    }
}

/// A record of `muts`, stepped by hand.
struct MutRun<'c> {
    c: &'c Muts,
    record: Record,
}

impl<'c> MutRun<'c> {
    fn new(c: &'c Muts) -> MutRun<'c> {
        let mut run = MutRun {
            c,
            record: Record::new(&c.plan, RecordId(9)).unwrap(),
        };
        run.deliver(EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        });
        run
    }

    fn event(&self, kind: EventKind) -> Event {
        Event {
            now: Moment(1_000),
            side: Side::Client,
            plan: self.c.plan.name(),
            generation: self.record.generation(),
            kind,
        }
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = self.event(kind);
        let StepResult { record, effects, .. } = step(&self.c.plan, self.record.clone(), View::default(), event);
        assert!(effects.len() <= MAX_EFFECTS as usize);
        assert_eq!(Record::load(&self.c.plan, record.save()).as_ref().ok(), Some(&record));
        self.record = record;
        effects
    }

    fn press(&mut self, kind: &str) -> Vec<Effect> {
        let handler = self.c.handlers.iter().find(|(k, _)| *k == kind).unwrap().1;
        let instance = self.record.presented().last().unwrap().instance;
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        })
    }

    fn reply(&mut self, call: Id, reply: Reply) -> Vec<Effect> {
        self.deliver(EventKind::Reply { call, reply })
    }

    /// A reply that step 1 must refuse.
    fn refused(&self, call: Id, reply: Reply) {
        let event = self.event(EventKind::Reply { call, reply });
        let result = step(&self.c.plan, self.record.clone(), View::default(), event);
        assert_eq!(result.record, self.record);
        assert!(result.effects.is_empty(), "{:?}", result.effects);
    }

    fn mutation(&self, at: usize) -> &MutationRecord {
        &self.record.mutations()[at]
    }

    fn derive(&self, at: usize) -> Value {
        self.record.state().derives()[at].clone()
    }
}

fn user(name: &str) -> Reply {
    Reply::Value(vec![Value::text(name)])
}

fn user_value(name: &str) -> Value {
    Value::Record(vec![Value::text(name)])
}

fn failed(code: FailureCode) -> Reply {
    Reply::Failure(Failure {
        code,
        reason: "down".into(),
        message: "The server is down.".into(),
    })
}

/// The ids of the calls among `effects`, with each call's arguments.
fn calls_in(effects: &[Effect]) -> Vec<(Id, Vec<Value>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Call {
                id,
                arguments,
                awaited: true,
                place: Place::Server,
                ..
            } => Some((*id, arguments.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_send_goes_out_and_its_answer_lands_and_runs_then_once() {
    let c = muts();
    let mut run = MutRun::new(&c);
    assert_eq!(run.derive(0), Value::Bool(false));
    let effects = run.press("save");
    let made = calls_in(&effects);
    assert_eq!(made.len(), 1);
    let (id, arguments) = made[0].clone();
    assert_eq!(arguments, vec![Value::text("save")]);
    assert_eq!(run.mutation(SAVED).out, vec![Out { id, ext: c.save }]);
    assert_eq!(run.derive(0), Value::Bool(true));
    run.reply(id, user("Ada"));
    assert_eq!(run.mutation(SAVED).value, Some(user_value("Ada")));
    assert!(!run.mutation(SAVED).pending());
    assert_eq!(run.record.slot(c.count), Some(&num(1.0)));
    assert_eq!(run.derive(0), Value::Bool(false));
    // The same reply again names nothing out.
    run.refused(id, user("Ada"));
}

#[test]
fn a_second_send_lets_the_first_go_and_both_calls_are_made() {
    let c = muts();
    let mut run = MutRun::new(&c);
    let first = calls_in(&run.press("save"))[0].0;
    let second = calls_in(&run.press("save"))[0].0;
    assert_ne!(first, second);
    assert_eq!(run.mutation(SAVED).out, vec![Out { id: second, ext: c.save }]);
    // The first answer is dropped when it comes.
    run.refused(first, user("Old"));
    run.reply(second, user("New"));
    assert_eq!(run.mutation(SAVED).value, Some(user_value("New")));
    assert_eq!(run.record.slot(c.count), Some(&num(1.0)));
}

#[test]
fn a_queue_makes_each_send_after_the_answer_before_it_and_its_then() {
    let c = muts();
    let mut run = MutRun::new(&c);
    let first = calls_in(&run.press("queue"));
    assert_eq!(first.len(), 1);
    assert!(calls_in(&run.press("queue")).is_empty());
    assert_eq!(run.mutation(QUEUED).waiting, vec![Waiting { ext: c.save, arguments: vec![Value::text("queue")] }]);
    let next = calls_in(&run.reply(first[0].0, user("One")));
    assert_eq!(run.record.slot(c.queued_count), Some(&num(1.0)));
    assert_eq!(next.len(), 1);
    assert!(run.mutation(QUEUED).waiting.is_empty());
    run.reply(next[0].0, user("Two"));
    assert_eq!(run.record.slot(c.queued_count), Some(&num(2.0)));
    assert_eq!(run.mutation(QUEUED).value, Some(user_value("Two")));
    assert!(!run.mutation(QUEUED).pending());
    // A failure moves the queue on too.
    let first = calls_in(&run.press("queue"))[0].0;
    run.press("queue");
    let next = calls_in(&run.reply(first, failed(FailureCode::Timeout)));
    assert_eq!(next.len(), 1);
    assert_eq!(run.record.slot(c.queued_count), Some(&num(2.0)));
}

#[test]
fn parallel_sends_all_go_out_and_the_last_to_arrive_is_held() {
    let c = muts();
    let mut run = MutRun::new(&c);
    let first = calls_in(&run.press("many"))[0].0;
    let second = calls_in(&run.press("many"))[0].0;
    assert_eq!(run.mutation(MANY).out.len(), 2);
    run.reply(second, user("Second"));
    assert!(run.mutation(MANY).pending());
    run.reply(first, user("First"));
    assert_eq!(run.mutation(MANY).value, Some(user_value("First")));
    assert!(!run.mutation(MANY).pending());
}

#[test]
fn a_failure_runs_nothing_and_the_next_send_clears_it() {
    let c = muts();
    let mut run = MutRun::new(&c);
    let id = calls_in(&run.press("save"))[0].0;
    run.reply(id, failed(FailureCode::Offline));
    assert_eq!(run.record.slot(c.count), Some(&num(0.0)));
    assert_eq!(run.mutation(SAVED).value, None);
    assert_eq!(run.derive(1), Value::Bool(true));
    let why = run.derive(2);
    let Value::Some(record) = &why else { panic!("{why:?}") };
    let Value::Record(fields) = &**record else { panic!() };
    assert_eq!(fields[0], Value::text("offline"));
    assert_eq!(fields[2], Value::text("The server is down."));
    // A retry clears the failure; its answer lands.
    let id = calls_in(&run.press("save"))[0].0;
    assert_eq!(run.derive(1), Value::Bool(false));
    assert_eq!(run.derive(2), Value::None);
    run.reply(id, user("Ada"));
    assert_eq!(run.record.slot(c.count), Some(&num(1.0)));
}

#[test]
fn assigning_none_forgets_an_answer_on_its_way() {
    let c = muts();
    let mut run = MutRun::new(&c);
    let first = calls_in(&run.press("save"))[0].0;
    run.reply(first, user("Ada"));
    let id = calls_in(&run.press("save"))[0].0;
    run.press("forget");
    assert_eq!(run.mutation(SAVED), &MutationRecord::default());
    assert_eq!(run.derive(0), Value::Bool(false));
    run.refused(id, user("Late"));
    // A queue keeps what waits and makes the next.
    let first = calls_in(&run.press("queue"))[0].0;
    run.press("queue");
    let next = calls_in(&run.press("forget_q"));
    assert_eq!(next.len(), 1);
    assert_ne!(next[0].0, first);
    run.refused(first, user("Late"));
    assert_eq!(run.mutation(QUEUED).out, vec![Out { id: next[0].0, ext: c.save }]);
}

#[test]
fn a_reply_that_does_not_fit_changes_nothing() {
    let c = muts();
    let mut run = MutRun::new(&c);
    let id = calls_in(&run.press("save"))[0].0;
    run.refused(id, Reply::Value(vec![]));
    run.refused(id, Reply::Value(vec![num(1.0)]));
    run.refused(Id { counter: 99, ..id }, user("Ada"));
    let big = Failure {
        code: FailureCode::Error,
        reason: "x".repeat(1 << 20),
        message: String::new(),
    };
    run.refused(id, Reply::Failure(big));
}

#[test]
fn sends_past_max_out_trip_the_action() {
    let c = muts();
    let mut run = MutRun::new(&c);
    for _ in 0..MAX_OUT {
        run.press("many");
    }
    assert_eq!(run.mutation(MANY).out.len(), MAX_OUT as usize);
    run.press("many");
    assert_eq!(run.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    // Ending lets every send go.
    assert!(!run.mutation(MANY).pending());
}

#[test]
fn saved_mutations_are_checked_on_load() {
    let c = muts();
    let mut run = MutRun::new(&c);
    let id = calls_in(&run.press("save"))[0].0;
    let saved = run.record.save();
    assert!(Record::load(&c.plan, saved.clone()).is_ok());
    let refused = |saved: Saved| assert!(Record::load(&c.plan, saved).is_err());
    // One per mutation row.
    let mut short = saved.clone();
    short.mutations.pop();
    refused(short);
    // A value that does not fit the type.
    let mut wrong = saved.clone();
    wrong.mutations[SAVED].value = Some(num(1.0));
    refused(wrong);
    // Two out on a mutation that takes the newest.
    let mut two = saved.clone();
    two.mutations[SAVED].out.push(Out { id: Id { counter: id.counter + 1, ..id }, ext: c.save });
    two.counter += 1;
    refused(two);
    // Waiting on a mutation that is not a queue, or with nothing out.
    let mut waits = saved.clone();
    waits.mutations[SAVED].waiting.push(Waiting { ext: c.save, arguments: vec![Value::text("a")] });
    refused(waits);
    let mut alone = saved.clone();
    alone.mutations[QUEUED].waiting.push(Waiting { ext: c.save, arguments: vec![Value::text("a")] });
    refused(alone);
    // An id past the counter.
    let mut late = saved.clone();
    late.mutations[SAVED].out[0].id.counter = saved.counter;
    refused(late);
    // A record that has not started holds nothing.
    let mut fresh = Record::new(&c.plan, RecordId(9)).unwrap().save();
    assert!(Record::load(&c.plan, fresh.clone()).is_ok());
    fresh.mutations[MANY].value = Some(user_value("Ada"));
    refused(fresh);
    // The derives of a loaded record read its mutations.
    let record = Record::load(&c.plan, saved).unwrap();
    assert_eq!(record.state().derives()[0], Value::Bool(true));
}

/// A value `depth` deep: lists around a number.
fn nested(depth: u32) -> Value {
    (1..depth).fold(num(1.0), |inner, _| Value::List(vec![inner]))
}

/// A value of the same type one level shallower: the innermost list is
/// empty.
fn nested_empty(depth: u32) -> Value {
    (1..depth).fold(Value::List(vec![]), |inner, _| Value::List(vec![inner]))
}

/// A reply is judged as the record the mutation holds, read inside a
/// `some`: its fields two levels down. A field at the deepest a value may
/// be, or one level shallower, would make a value past it where a program
/// reads it, so step 1 refuses it; two levels shallower lands, is read and
/// the record loads.
#[test]
fn a_reply_is_judged_as_the_record_it_lands_as() {
    let mut b = Builder::new("app", "deep", 1);
    let text = b.text();
    let mut ty = b.number();
    for _ in 1..MAX_VALUE_DEPTH {
        ty = b.list(ty);
    }
    let answer = b.shape(&[("deep", ty)]);
    let save = b.declare_answered("save", &[("name", text)], Place::Server, answer);
    let held = b.mutation("held", answer, Mode::Newest, None);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let send = b.action("send", &[], &[], |e| {
        e.text("a").send_into(save, held, 1);
    });
    let handler = b.handler(main, "send", &[], send, &[]);
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([("save", Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();

    let event = |record: &Record, kind: EventKind| Event {
        now: Moment(1_000),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    };
    let record = Record::new(&plan, RecordId(9)).unwrap();
    let start = event(&record, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let record = step(&plan, record, View::default(), start).record;
    let instance = record.presented().last().unwrap().instance;
    let press = event(&record, EventKind::Scene { instance, path: vec![], heard: Heard::Handler(handler), values: vec![] });
    let StepResult { record, effects, .. } = step(&plan, record, View::default(), press);
    let call = calls_in(&effects)[0].0;

    assert_eq!(nested(MAX_VALUE_DEPTH).measure().map(|m| m.depth), Some(MAX_VALUE_DEPTH));
    let too_deep = event(&record, EventKind::Reply { call, reply: Reply::Value(vec![nested(MAX_VALUE_DEPTH)]) });
    let result = step(&plan, record.clone(), View::default(), too_deep);
    assert_eq!(result.record, record);
    assert!(result.effects.is_empty(), "{:?}", result.effects);

    let one_shallower = event(&record, EventKind::Reply { call, reply: Reply::Value(vec![nested_empty(MAX_VALUE_DEPTH - 1)]) });
    let result = step(&plan, record.clone(), View::default(), one_shallower);
    assert_eq!(result.record, record);
    assert!(result.effects.is_empty(), "{:?}", result.effects);

    let shallower = nested_empty(MAX_VALUE_DEPTH - 2);
    assert_eq!(shallower.measure().map(|m| m.depth), Some(MAX_VALUE_DEPTH - 2));
    let fits = event(&record, EventKind::Reply { call, reply: Reply::Value(vec![shallower.clone()]) });
    let landed = step(&plan, record, View::default(), fits).record;
    assert_eq!(landed.mutations()[0].value, Some(Value::Record(vec![shallower])));
    assert_eq!(Record::load(&plan, landed.save()).as_ref().ok(), Some(&landed));
}

// Asked reads of sources and their replies.

use nux_machine::ReadRecord;
use primer_plan::Emitter;

/// `check(name) -> Free` is a server source; the read `taken` asks it with
/// `name` while `name` is not empty. `save(name) -> Free` is answered into
/// `saved`, which refreshes `taken`. The derives, in order: `busy` is
/// `pending(taken)`, `broke` is `failed(taken)`, `fresh` is
/// `current(taken)`, `shown` is `taken` and `why` is `failure(taken)`.
/// `named_b`, a fact, is `name == "b" and current(taken)`. The entry
/// exits once `done and current(taken)`, once `seen and fresh` (the
/// derive), or once `ready and not pending(taken)`; `finish` sets `done`
/// and refreshes `taken` in one action, `ready_finish` sets `ready` and
/// refreshes `taken`; `rename_finish` sets `name` to "b" and `done`, `empty_finish`
/// sets `name` to "" and `done`, `rename_seen` sets `name` to "b" and
/// `seen`. `renamed`, answered by `save`, runs `rename_then`, which sets
/// `name` to "b" and `done`; `send_rename` sends into it.
struct Asks {
    plan: Plan,
    check: ExternId,
    save: ExternId,
    handlers: Vec<(&'static str, HandlerId)>,
}

const BUSY: usize = 0;
const BROKE: usize = 1;
const FRESH: usize = 2;
const SHOWN: usize = 3;
const WHY: usize = 4;
const NAMED_B: usize = 5;

fn asks() -> Asks {
    let mut b = Builder::new("app", "asks", 1);
    let boolean = b.boolean();
    let text = b.text();
    let free = b.shape(&[("ok", boolean)]);
    let maybe_free = b.optional(free);
    let failure = b.failure_type();
    let maybe_failure = b.optional(failure);
    let name = b.slot("name", text, |e| {
        e.text("");
    });
    let done = b.slot("done", boolean, |e| {
        e.boolean(false);
    });
    let seen = b.slot("seen", boolean, |e| {
        e.boolean(false);
    });
    let ready = b.slot("ready", boolean, |e| {
        e.boolean(false);
    });
    let check = b.declare_source("check", &[("name", text)], Place::Server, free);
    let save = b.declare_answered("save", &[("name", text)], Place::Server, free);
    let taken = b.read("taken", check, 1, |e| {
        e.slot(name);
    });
    b.read_when(taken, |e| {
        e.slot(name).text("").not_equal();
    });
    let saved = b.mutation("saved", free, Mode::Newest, None);
    b.refreshes(saved, &[taken]);
    let rename_then = b.action("rename_then", &[], &[name, done], |e| {
        e.text("b").store(name).boolean(true).store(done);
    });
    let renamed = b.mutation("renamed", free, Mode::Newest, Some(rename_then));
    b.derive("busy", boolean, |e| {
        e.read_pending(taken);
    });
    b.derive("broke", boolean, |e| {
        e.read_failed(taken);
    });
    let fresh = b.derive("fresh", boolean, |e| {
        e.read_current(taken);
    });
    b.derive("shown", maybe_free, |e| {
        e.read_value(taken);
    });
    b.derive("why", maybe_failure, |e| {
        e.read_failure(taken, failure);
    });
    b.derive_fact("named_b", |e| {
        e.and(
            |e| {
                e.slot(name).text("b").equal();
            },
            |e| {
                e.read_current(taken);
            },
        );
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let mut actions = Vec::new();
    for (kind, typed) in [("type_a", "a"), ("type_b", "b"), ("empty", "")] {
        actions.push((kind, b.action(kind, &[], &[name], |e| {
            e.text(typed).store(name);
        })));
    }
    actions.push(("again", b.action("again", &[], &[], |e| {
        e.refresh(taken);
    })));
    actions.push(("save", b.action("save", &[], &[], |e| {
        e.slot(name).send_into(save, saved, 1);
    })));
    actions.push(("noop", b.action("noop", &[], &[], |_| {})));
    actions.push(("finish", b.action("finish", &[], &[done], |e| {
        e.boolean(true).store(done).refresh(taken);
    })));
    actions.push(("ready_finish", b.action("ready_finish", &[], &[ready], |e| {
        e.boolean(true).store(ready).refresh(taken);
    })));
    actions.push(("rename_finish", b.action("rename_finish", &[], &[name, done], |e| {
        e.text("b").store(name).boolean(true).store(done);
    })));
    actions.push(("empty_finish", b.action("empty_finish", &[], &[name, done], |e| {
        e.text("").store(name).boolean(true).store(done);
    })));
    actions.push(("rename_seen", b.action("rename_seen", &[], &[name, seen], |e| {
        e.text("b").store(name).boolean(true).store(seen);
    })));
    actions.push(("send_rename", b.action("send_rename", &[], &[], |e| {
        e.slot(name).send_into(save, renamed, 1);
    })));
    let mut handlers = Vec::new();
    for (kind, action) in actions {
        handlers.push((kind, b.handler(main, kind, &[], action, &[])));
    }
    b.entry(
        open,
        &[
            &|e: &mut Emitter| {
                e.and(
                    |e| {
                        e.slot(done);
                    },
                    |e| {
                        e.read_current(taken);
                    },
                );
            },
            &|e: &mut Emitter| {
                e.and(
                    |e| {
                        e.slot(seen);
                    },
                    |e| {
                        e.derive(fresh);
                    },
                );
            },
            &|e: &mut Emitter| {
                e.and(
                    |e| {
                        e.slot(ready);
                    },
                    |e| {
                        e.read_pending(taken).not();
                    },
                );
            },
        ],
    );
    let provides = Provides::nothing().performing([("check", Place::Server), ("save", Place::Server)]);
    Asks {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        check,
        save,
        handlers,
    }
}

/// A record of `asks`, stepped by hand.
struct AskRun<'c> {
    c: &'c Asks,
    record: Record,
}

impl<'c> AskRun<'c> {
    fn new(c: &'c Asks) -> AskRun<'c> {
        let mut run = AskRun {
            c,
            record: Record::new(&c.plan, RecordId(9)).unwrap(),
        };
        run.deliver(EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        });
        run
    }

    fn event(&self, kind: EventKind) -> Event {
        Event {
            now: Moment(1_000),
            side: Side::Client,
            plan: self.c.plan.name(),
            generation: self.record.generation(),
            kind,
        }
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = self.event(kind);
        let StepResult { record, effects, .. } = step(&self.c.plan, self.record.clone(), View::default(), event);
        assert!(effects.len() <= MAX_EFFECTS as usize);
        assert_eq!(Record::load(&self.c.plan, record.save()).as_ref().ok(), Some(&record));
        self.record = record;
        effects
    }

    fn press(&mut self, kind: &str) -> Vec<Effect> {
        let handler = self.c.handlers.iter().find(|(k, _)| *k == kind).unwrap().1;
        let instance = self.record.presented().last().unwrap().instance;
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        })
    }

    fn reply(&mut self, call: Id, reply: Reply) -> Vec<Effect> {
        self.deliver(EventKind::Reply { call, reply })
    }

    /// A reply that step 1 must refuse.
    fn refused(&self, call: Id, reply: Reply) {
        let event = self.event(EventKind::Reply { call, reply });
        let result = step(&self.c.plan, self.record.clone(), View::default(), event);
        assert_eq!(result.record, self.record);
        assert!(result.effects.is_empty(), "{:?}", result.effects);
    }

    fn read(&self) -> &ReadRecord {
        &self.record.reads()[0]
    }

    fn derive(&self, at: usize) -> Value {
        self.record.state().derives()[at].clone()
    }
}

fn free(ok: bool) -> Reply {
    Reply::Value(vec![Value::Bool(ok)])
}

fn shown(ok: bool) -> Value {
    Value::some(Value::Record(vec![Value::Bool(ok)]))
}

/// The calls among `effects` of `ext`, with their arguments.
fn calls_of(effects: &[Effect], ext: ExternId) -> Vec<(Id, Vec<Value>)> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Call {
                id,
                ext: called,
                arguments,
                awaited: true,
                place: Place::Server,
            } if *called == ext => Some((*id, arguments.clone())),
            _ => None,
        })
        .collect()
}

#[test]
fn a_read_asks_while_its_when_holds_and_its_answer_makes_it_current() {
    let c = asks();
    let mut run = AskRun::new(&c);
    // `name` is empty, so nothing is asked.
    assert_eq!(run.read(), &ReadRecord::default());
    assert_eq!(run.derive(SHOWN), Value::None);
    let asked = calls_of(&run.press("type_a"), c.check);
    assert_eq!(asked.len(), 1);
    let (id, arguments) = asked[0].clone();
    assert_eq!(arguments, vec![Value::text("a")]);
    assert_eq!(run.derive(BUSY), Value::Bool(true));
    assert_eq!(run.derive(FRESH), Value::Bool(false));
    run.reply(id, free(true));
    assert_eq!(run.derive(SHOWN), shown(true));
    assert_eq!(run.derive(FRESH), Value::Bool(true));
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    // Nothing changed, so nothing is asked again.
    assert!(calls_of(&run.press("noop"), c.check).is_empty());
    run.refused(id, free(true));
}

#[test]
fn a_changed_argument_asks_again_and_the_older_answer_arrives_late_and_is_dropped() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    let second = calls_of(&run.press("type_b"), c.check);
    assert_eq!(second.len(), 1);
    assert_eq!(second[0].1, vec![Value::text("b")]);
    assert_eq!(run.read().out, Some(second[0].0));
    run.refused(first, free(true));
    run.reply(second[0].0, free(false));
    assert_eq!(run.derive(SHOWN), shown(false));
    assert_eq!(run.derive(FRESH), Value::Bool(true));
}

#[test]
fn a_failed_ask_keeps_the_earlier_answer_until_a_refresh_asks_again() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(first, free(true));
    let second = calls_of(&run.press("type_b"), c.check)[0].0;
    run.reply(second, failed(FailureCode::Offline));
    assert_eq!(run.derive(SHOWN), shown(true));
    assert_eq!(run.derive(BROKE), Value::Bool(true));
    assert_eq!(run.derive(FRESH), Value::Bool(false));
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    assert!(matches!(run.derive(WHY), Value::Some(_)));
    // A failure is not asked again by itself.
    assert!(calls_of(&run.press("noop"), c.check).is_empty());
    let again = calls_of(&run.press("again"), c.check);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].1, vec![Value::text("b")]);
    assert_eq!(run.derive(BROKE), Value::Bool(false));
    assert_eq!(run.derive(WHY), Value::None);
    run.reply(again[0].0, free(false));
    assert_eq!(run.derive(SHOWN), shown(false));
    assert_eq!(run.derive(FRESH), Value::Bool(true));
}

/// A refresh with the arguments unchanged asks again; while it is out the
/// read is pending and still current, its answer still the one shown.
#[test]
fn refresh_asks_again_for_the_same_arguments() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(first, free(true));
    let again = calls_of(&run.press("again"), c.check);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].1, vec![Value::text("a")]);
    assert_eq!(run.derive(FRESH), Value::Bool(true));
    assert_eq!(run.derive(BUSY), Value::Bool(true));
    assert_eq!(run.derive(SHOWN), shown(true));
    run.reply(again[0].0, free(false));
    assert_eq!(run.derive(SHOWN), shown(false));
    assert_eq!(run.derive(FRESH), Value::Bool(true));
}

/// A refresh with the arguments unchanged that fails keeps the answer and
/// makes the read failed and not current, so nothing shows the answer
/// beside the problem; it is not pending, and is not asked again by itself.
#[test]
fn a_failed_refresh_keeps_the_answer_and_is_not_current() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(first, free(true));
    let again = calls_of(&run.press("again"), c.check)[0].0;
    run.reply(again, failed(FailureCode::Offline));
    assert_eq!(run.derive(SHOWN), shown(true));
    assert_eq!(run.derive(BROKE), Value::Bool(true));
    assert_eq!(run.derive(FRESH), Value::Bool(false));
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    assert!(matches!(run.derive(WHY), Value::Some(_)));
    assert!(calls_of(&run.press("noop"), c.check).is_empty());
}

/// A `when` that turns false drops the ask out and keeps the answer. When
/// it holds again for the arguments answered, the read is current with
/// nothing asked; a refresh made while it was false is owed, and asks.
#[test]
fn a_when_that_turns_false_drops_the_ask_and_keeps_the_answer() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(first, free(true));
    let second = calls_of(&run.press("type_b"), c.check)[0].0;
    assert!(calls_of(&run.press("empty"), c.check).is_empty());
    assert_eq!(run.read().out, None);
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    assert_eq!(run.derive(FRESH), Value::Bool(false));
    assert_eq!(run.derive(SHOWN), shown(true));
    run.refused(second, free(false));
    // Back to the arguments answered: current, nothing asked.
    assert!(calls_of(&run.press("type_a"), c.check).is_empty());
    assert_eq!(run.derive(FRESH), Value::Bool(true));
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    // A refresh while idle asks nothing, and is owed.
    assert!(calls_of(&run.press("empty"), c.check).is_empty());
    assert!(calls_of(&run.press("again"), c.check).is_empty());
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    let back = calls_of(&run.press("type_a"), c.check);
    assert_eq!(back.len(), 1);
    assert_eq!(back[0].1, vec![Value::text("a")]);
    assert_eq!(run.derive(FRESH), Value::Bool(true));
    assert_eq!(run.derive(BUSY), Value::Bool(true));
}

#[test]
fn a_mutations_answer_refreshes_its_reads() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(first, free(true));
    let sent = calls_of(&run.press("save"), c.save);
    assert_eq!(sent.len(), 1);
    // A failure refreshes nothing.
    assert!(calls_of(&run.reply(sent[0].0, failed(FailureCode::Timeout)), c.check).is_empty());
    let sent = calls_of(&run.press("save"), c.save)[0].0;
    let asked = calls_of(&run.reply(sent, free(true)), c.check);
    assert_eq!(asked.len(), 1);
    assert_eq!(asked[0].1, vec![Value::text("a")]);
    assert_eq!(run.derive(FRESH), Value::Bool(true));
    assert_eq!(run.derive(BUSY), Value::Bool(true));
}

/// An action that refreshes a read, and makes an exit condition hold but
/// for that read not being pending, does not exit: its exit check reads
/// the read as the refresh leaves it, pending. The answer to the new ask
/// then exits.
#[test]
fn an_exit_on_pending_reads_the_refresh_made_in_the_same_action() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let id = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(id, free(true));
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    let effects = run.press("ready_finish");
    assert_eq!(run.record.ended(), None, "{effects:?}");
    let again = calls_of(&effects, c.check);
    assert_eq!(again.len(), 1);
    assert_eq!(run.derive(BUSY), Value::Bool(true));
    run.reply(again[0].0, free(true));
    assert_eq!(run.record.ended(), Some(Ending::Exited));
}

/// A refresh with the arguments unchanged leaves the read current, so an
/// exit on `done and current(taken)` holds in the action that refreshes.
#[test]
fn an_exit_on_current_holds_through_a_refresh_with_the_same_arguments() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let id = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(id, free(true));
    let effects = run.press("finish");
    assert_eq!(run.record.ended(), Some(Ending::Exited), "{effects:?}");
    assert!(calls_of(&effects, c.check).is_empty(), "{effects:?}");
}

/// An answered read, for "a"; then `press` in one action changes `name`
/// and makes an exit condition hold but for the read being current.
fn answered_then<'c>(c: &'c Asks, press: &str) -> (AskRun<'c>, Vec<Effect>) {
    let mut run = AskRun::new(c);
    let id = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(id, free(true));
    assert_eq!(run.derive(FRESH), Value::Bool(true));
    let effects = run.press(press);
    (run, effects)
}

/// An action that changes a read's arguments and sets `done` does not exit
/// on `done and current(taken)`: the answer for "a" is not current for
/// "b". The ask for "b" goes out in the same step, and its answer exits.
#[test]
fn an_exit_on_current_reads_the_arguments_the_action_changed() {
    let c = asks();
    let (mut run, effects) = answered_then(&c, "rename_finish");
    assert_eq!(run.record.ended(), None, "{effects:?}");
    let asked = calls_of(&effects, c.check);
    assert_eq!(asked.len(), 1, "{effects:?}");
    assert_eq!(asked[0].1, [Value::Text("b".into())]);
    assert_eq!(run.derive(FRESH), Value::Bool(false));
    assert_eq!(run.derive(BUSY), Value::Bool(true));
    run.reply(asked[0].0, free(true));
    assert_eq!(run.record.ended(), Some(Ending::Exited));
}

/// An action that turns a read's `when` false and sets `done` does not
/// exit on `done and current(taken)`: the read goes idle, its answer kept.
#[test]
fn an_exit_on_current_reads_the_when_the_action_turned_false() {
    let c = asks();
    let (run, effects) = answered_then(&c, "empty_finish");
    assert_eq!(run.record.ended(), None, "{effects:?}");
    assert!(calls_of(&effects, c.check).is_empty(), "{effects:?}");
    assert_eq!(run.record.state().read_status(ReadId(0)), Some(ReadStatus::default()));
    assert_eq!(run.derive(FRESH), Value::Bool(false));
    assert_eq!(run.derive(SHOWN), shown(true));
}

/// A derive that reads `current` is worked out over the read as the action
/// leaves it before the exit reads the derive: `seen and fresh` does not
/// exit on the answer for "a" after the name became "b".
#[test]
fn a_derive_of_current_reads_the_arguments_the_action_changed() {
    let c = asks();
    let (mut run, effects) = answered_then(&c, "rename_seen");
    assert_eq!(run.record.ended(), None, "{effects:?}");
    let asked = calls_of(&effects, c.check);
    assert_eq!(asked.len(), 1, "{effects:?}");
    run.reply(asked[0].0, free(true));
    assert_eq!(run.record.ended(), Some(Ending::Exited));
}

/// The fact `name == "b" and current(taken)` is never true while the
/// answer is for "a": the action that sets `name` to "b" leaves it false and
/// unstamped, and the answer for "b" makes it true, stamped then.
#[test]
fn a_fact_over_current_is_not_stamped_for_an_answer_to_other_arguments() {
    let c = asks();
    let (mut run, effects) = answered_then(&c, "type_b");
    assert_eq!(run.derive(NAMED_B), Value::Bool(false));
    assert_eq!(run.record.state().stamps()[NAMED_B], None, "{effects:?}");
    let asked = calls_of(&effects, c.check);
    assert_eq!(asked.len(), 1, "{effects:?}");
    run.reply(asked[0].0, free(true));
    assert_eq!(run.derive(NAMED_B), Value::Bool(true));
    assert_eq!(run.record.state().stamps()[NAMED_B], Some(Moment(1_000)));
}

/// A mutation's `then` that changes a read's arguments and sets `done`
/// does not exit on the answer for the old arguments.
#[test]
fn a_mutations_then_that_changes_an_argument_does_not_exit_on_the_old_answer() {
    let c = asks();
    let (mut run, effects) = answered_then(&c, "send_rename");
    let sent = calls_of(&effects, c.save);
    assert_eq!(sent.len(), 1, "{effects:?}");
    let effects = run.reply(sent[0].0, free(true));
    assert_eq!(run.record.ended(), None, "{effects:?}");
    let asked = calls_of(&effects, c.check);
    assert_eq!(asked.len(), 1, "{effects:?}");
    assert_eq!(asked[0].1, [Value::Text("b".into())]);
    run.reply(asked[0].0, free(true));
    assert_eq!(run.record.ended(), Some(Ending::Exited));
}

/// `check(name) -> Free`, asked by the read `later` from the moment 2000
/// on (`when 2000 <= now`), with `name` "a" until the moment 3000 and "b"
/// from then (`3000 <= now ? "b" : "a"`): its `when` and its
/// arguments both turn by time alone. The entry shows `main` and nothing
/// else in the plan reads the clock.
fn timed() -> (Plan, ExternId) {
    let mut b = Builder::new("app", "timed", 1);
    let boolean = b.boolean();
    let text = b.text();
    let free = b.shape(&[("ok", boolean)]);
    let check = b.declare_source("check", &[("name", text)], Place::Server, free);
    let later = b.read("later", check, 1, |e| {
        e.if_else(
            |e| {
                e.moment(3_000).now().less_or_equal();
            },
            |e| {
                e.text("b");
            },
            |e| {
                e.text("a");
            },
        );
    });
    b.read_when(later, |e| {
        e.moment(2_000).now().less_or_equal();
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([("check", Place::Server)]);
    (Plan::load(b.finish(), &provides).unwrap(), check)
}

/// One step of `record` at `now`, on a client; the record it leaves loads
/// as itself, its wake worked out again.
fn timed_step(plan: &Plan, record: &Record, now: i64, kind: EventKind) -> (Record, Vec<Effect>) {
    let event = Event {
        now: Moment(now),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    };
    let StepResult { record: after, effects, .. } = step(plan, record.clone(), View::default(), event);
    assert_eq!(Record::load(plan, after.save()).as_ref().ok(), Some(&after));
    (after, effects)
}

/// A read whose `when` or arguments turn by time alone wakes the record at
/// that moment, and the look on that wake asks: first when its `when`
/// turns true, then again when its arguments turn. A loaded record asks
/// for the same wake.
#[test]
fn a_reads_when_and_arguments_wake_the_record_when_time_turns_them() {
    let (plan, check) = timed();
    let asked = |effects: &[Effect]| -> Vec<Vec<Value>> {
        calls_of(effects, check).into_iter().map(|(_, arguments)| arguments).collect()
    };
    let record = Record::new(&plan, RecordId(9)).unwrap();
    let start = EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    };
    let (record, effects) = timed_step(&plan, &record, 1_000, start);
    assert!(asked(&effects).is_empty(), "{effects:?}");
    assert_eq!(record.wake(), Some(Moment(2_000)));
    let (record, effects) = timed_step(&plan, &record, 2_000, EventKind::Wake);
    assert_eq!(asked(&effects), [vec![Value::Text("a".into())]], "{effects:?}");
    assert_eq!(record.wake(), Some(Moment(3_000)));
    let (record, effects) = timed_step(&plan, &record, 3_000, EventKind::Wake);
    assert_eq!(asked(&effects), [vec![Value::Text("b".into())]], "{effects:?}");
    assert_eq!(record.wake(), None);
}

#[test]
fn saved_reads_are_checked_against_the_plan() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    let out = run.record.save();
    run.reply(first, free(true));
    let answered = run.record.save();
    let refused = |saved: Saved| {
        assert_eq!(Record::load(&c.plan, saved).unwrap_err().code, FaultCode::RecordMismatch);
    };
    let a = Value::Record(vec![Value::text("a")]);
    let offline = Failure {
        code: FailureCode::Offline,
        reason: String::new(),
        message: String::new(),
    };
    assert!(Record::load(&c.plan, out.clone()).is_ok());
    assert!(Record::load(&c.plan, answered.clone()).is_ok());
    // One per read row.
    let mut saved = out.clone();
    saved.reads.clear();
    refused(saved);
    // An ask out has its arguments, and arguments asked have an ask out.
    let mut saved = out.clone();
    saved.reads[0].out_for = None;
    refused(saved);
    let mut saved = answered.clone();
    saved.reads[0].out_for = Some(a.clone());
    refused(saved);
    // An answer has the arguments it answers, and only an answer has them.
    let mut saved = answered.clone();
    saved.reads[0].answers = None;
    refused(saved);
    let mut saved = out.clone();
    saved.reads[0].answers = Some(a.clone());
    refused(saved);
    // A failure has the arguments it failed for, and only a failure has them.
    let mut saved = out.clone();
    saved.reads[0].failure = Some(offline.clone());
    refused(saved);
    let mut saved = out.clone();
    saved.reads[0].failed_for = Some(a.clone());
    refused(saved);
    // Arguments that fit the source's parameters.
    let wrong = Value::Record(vec![Value::Bool(true)]);
    let mut saved = out.clone();
    saved.reads[0].out_for = Some(wrong.clone());
    refused(saved);
    let mut saved = answered.clone();
    saved.reads[0].answers = Some(wrong);
    refused(saved);
    // An answer that fits the source's answer type.
    let mut saved = answered.clone();
    saved.reads[0].value = Some(Value::Record(vec![Value::text("yes")]));
    refused(saved);
    // An ask's id is a number the record handed out once.
    let mut saved = out.clone();
    saved.reads[0].out = Some(id(saved.counter));
    refused(saved);
    let mut saved = out.clone();
    saved.reads[0].out = Some(id(1));
    refused(saved);
    // A failure for the arguments asked again, and a refresh owed, load.
    let mut saved = out;
    saved.reads[0].failure = Some(offline);
    saved.reads[0].failed_for = Some(a);
    assert!(Record::load(&c.plan, saved).is_ok());
    let mut saved = answered;
    saved.reads[0].refresh = true;
    assert!(Record::load(&c.plan, saved).is_ok());
}

// Answers and failures at the size rule, as a program reads them.

/// One record with two sources and two sends, each answering `Big`
/// (`t: text`) or `Deep` (`d`, lists `MAX_VALUE_DEPTH - 1` deep around a
/// number). Each source is asked by a read with no `when`; `send` sends
/// into one mutation per answer type. The derives read each answer and
/// each failure, so a step that admits one reads it at once.
struct Limits {
    plan: Plan,
    big_source: ExternId,
    deep_source: ExternId,
    big_send: ExternId,
    deep_send: ExternId,
    send: HandlerId,
}

fn limits() -> Limits {
    let mut b = Builder::new("app", "limits", 1);
    let text = b.text();
    let mut deep = b.number();
    for _ in 1..MAX_VALUE_DEPTH {
        deep = b.list(deep);
    }
    let big = b.shape(&[("t", text)]);
    let deep = b.shape(&[("d", deep)]);
    let failure = b.failure_type();
    let maybe_failure = b.optional(failure);
    let big_source = b.declare_source("big_source", &[("name", text)], Place::Server, big);
    let deep_source = b.declare_source("deep_source", &[("name", text)], Place::Server, deep);
    let big_send = b.declare_answered("big_send", &[("name", text)], Place::Server, big);
    let deep_send = b.declare_answered("deep_send", &[("name", text)], Place::Server, deep);
    let big_read = b.read("big_read", big_source, 1, |e| {
        e.text("a");
    });
    let deep_read = b.read("deep_read", deep_source, 1, |e| {
        e.text("a");
    });
    let big_held = b.mutation("big_held", big, Mode::Newest, None);
    let deep_held = b.mutation("deep_held", deep, Mode::Newest, None);
    for (name, read, ty) in [("big_read_value", big_read, big), ("deep_read_value", deep_read, deep)] {
        let maybe = b.optional(ty);
        b.derive(name, maybe, |e| {
            e.read_value(read);
        });
    }
    for (name, held, ty) in [("big_held_value", big_held, big), ("deep_held_value", deep_held, deep)] {
        let maybe = b.optional(ty);
        b.derive(name, maybe, |e| {
            e.mutation_value(held);
        });
    }
    b.derive("big_read_failure", maybe_failure, |e| {
        e.read_failure(big_read, failure);
    });
    b.derive("big_held_failure", maybe_failure, |e| {
        e.mutation_failure(big_held, failure);
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let send_both = b.action("send", &[], &[], |e| {
        e.text("a").send_into(big_send, big_held, 1);
        e.text("a").send_into(deep_send, deep_held, 1);
    });
    let send = b.handler(main, "send", &[], send_both, &[]);
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([
        ("big_source", Place::Server),
        ("deep_source", Place::Server),
        ("big_send", Place::Server),
        ("deep_send", Place::Server),
    ]);
    Limits {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        big_source,
        deep_source,
        big_send,
        deep_send,
        send,
    }
}

/// A record of `limits`, started and with both sends made, and the call
/// each source and each send is waiting on.
fn limits_asked(c: &Limits) -> (Record, [Id; 4]) {
    let event = |record: &Record, kind: EventKind| Event {
        now: Moment(1_000),
        side: Side::Client,
        plan: c.plan.name(),
        generation: record.generation(),
        kind,
    };
    let record = Record::new(&c.plan, RecordId(9)).unwrap();
    let start = event(&record, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let StepResult { record, effects: started, .. } = step(&c.plan, record, View::default(), start);
    let instance = record.presented().last().unwrap().instance;
    let press = event(&record, EventKind::Scene { instance, path: vec![], heard: Heard::Handler(c.send), values: vec![] });
    let StepResult { record, effects: sent, .. } = step(&c.plan, record, View::default(), press);
    let call = |effects: &[Effect], ext: ExternId| calls_of(effects, ext)[0].0;
    let calls = [
        call(&started, c.big_source),
        call(&started, c.deep_source),
        call(&sent, c.big_send),
        call(&sent, c.deep_send),
    ];
    (record, calls)
}

/// `reply` to `call` in `record`: `Some` with the record and its derives
/// when step 1 admitted it, `None` when it refused it (the record as it
/// was, no effects).
fn limits_reply(c: &Limits, record: &Record, call: Id, reply: Reply) -> Option<Record> {
    let event = Event {
        now: Moment(1_000),
        side: Side::Client,
        plan: c.plan.name(),
        generation: record.generation(),
        kind: EventKind::Reply { call, reply },
    };
    let result = step(&c.plan, record.clone(), View::default(), event);
    if result.effects.is_empty() && &result.record == record {
        return None;
    }
    assert_eq!(Record::load(&c.plan, result.record.save()).as_ref().ok(), Some(&result.record));
    Some(result.record)
}

/// A reply the machine admits can always be read. An answer is held as one
/// record of its fields and read inside a `some`, one unit and one level
/// more: so the largest answer step 1 admits, for a read and for a
/// mutation, by size and by depth, is read at once by a derive without a
/// trip, and the next one up is refused at step 1, as any answer past the
/// size rule is. The same holds for a failure, held as one record of its
/// code and two texts.
#[test]
fn the_largest_answer_admitted_is_read_and_the_next_is_refused() {
    use primer_plan::limits::MAX_VALUE_SIZE;
    let c = limits();
    let (record, [big_source, deep_source, big_send, deep_send]) = limits_asked(&c);
    // `Big` read inside a `some`: one unit for the `some`, one for the
    // record, one for the text, and one for each byte.
    let most = MAX_VALUE_SIZE as usize - 3;
    let big = |bytes: usize| Reply::Value(vec![Value::text("t".repeat(bytes))]);
    // `Deep` read inside a `some`: one level for the `some`, one for the
    // record, and the field's own.
    let deepest = MAX_VALUE_DEPTH - 2;
    let deep = |depth: u32| Reply::Value(vec![nested_empty(depth)]);
    // Every case is judged before the test fails, so a run names each one
    // that is wrong.
    let mut wrong = Vec::new();
    for (what, call, at, past, derive) in [
        ("a read's answer by size", big_source, big(most), big(most + 1), 0),
        ("a read's answer by depth", deep_source, deep(deepest), deep(deepest + 1), 1),
        ("a mutation's answer by size", big_send, big(most), big(most + 1), 2),
        ("a mutation's answer by depth", deep_send, deep(deepest), deep(deepest + 1), 3),
    ] {
        let Reply::Value(fields) = at.clone() else { unreachable!() };
        match limits_reply(&c, &record, call, at) {
            Some(landed) if landed.ended().is_none() && landed.state().derives()[derive] == Value::some(Value::Record(fields)) => {}
            Some(landed) => wrong.push(format!("{what}: the largest admitted ended {:?}", landed.ended())),
            None => wrong.push(format!("{what}: the largest was refused")),
        }
        if let Some(landed) = limits_reply(&c, &record, call, past) {
            wrong.push(format!("{what}: one past the largest was admitted and ended {:?}", landed.ended()));
        }
    }
    // A failure, `reason` and `message` together, read inside a `some`:
    // one unit for the `some`, one for the record, one for each text, and
    // the code, a text of its word: one unit and its seven bytes for
    // `timeout`.
    let most = MAX_VALUE_SIZE as usize - 5 - "timeout".len();
    let failure = |bytes: usize| {
        Failure {
            code: FailureCode::Timeout,
            reason: "r".repeat(bytes / 2),
            message: "m".repeat(bytes - bytes / 2),
        }
    };
    for (what, call, derive) in [("a read's failure", big_source, 4), ("a mutation's failure", big_send, 5)] {
        match limits_reply(&c, &record, call, Reply::Failure(failure(most))) {
            Some(landed) if landed.ended().is_none() && matches!(landed.state().derives()[derive], Value::Some(_)) => {}
            Some(landed) => wrong.push(format!("{what}: the largest admitted ended {:?}", landed.ended())),
            None => wrong.push(format!("{what}: the largest was refused")),
        }
        if let Some(landed) = limits_reply(&c, &record, call, Reply::Failure(failure(most + 1))) {
            wrong.push(format!("{what}: one past the largest was admitted and ended {:?}", landed.ended()));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// A call's record's answer and failure, at the size rule a reply is under.

/// `echo`, a server program. `big(t: text): Big` and `deep(d): Deep` each
/// answer with a record of their argument, the same `Big` and `Deep` as
/// `limits`; `relay(name: text): Big` sends `big_send` into `held`, whose
/// `then` answers with what lands, so a failed call ends it.
struct Echo {
    plan: Plan,
    big_send: ExternId,
}

fn echo() -> Echo {
    let mut b = Builder::new("app", "echo", 1);
    b.server_program();
    let text = b.text();
    let mut deep = b.number();
    for _ in 1..MAX_VALUE_DEPTH {
        deep = b.list(deep);
    }
    let big = b.shape(&[("t", text)]);
    let deep_shape = b.shape(&[("d", deep)]);
    let big_send = b.declare_answered("big_send", &[("name", text)], Place::Server, big);
    let landed = b.action("landed", &[], &[], |e| {
        e.mutation_value(primer_plan::MutationId(0)).unwrap().answer();
    });
    let held = b.mutation("held", big, Mode::Newest, Some(landed));
    let echo_big = b.action("echo_big", &[("t", text)], &[], |e| {
        e.param(0).record(1).answer();
    });
    let echo_deep = b.action("echo_deep", &[("d", deep)], &[], |e| {
        e.param(0).record(1).answer();
    });
    let relay = b.action("relay", &[("name", text)], &[], |e| {
        e.param(0).send_into(big_send, held, 1);
    });
    b.answering("big", Some(big), echo_big);
    b.answering("deep", Some(deep_shape), echo_deep);
    b.answering("relay", Some(big), relay);
    let provides = Provides::nothing().performing([("big_send", Place::Server)]).on_server();
    Echo {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        big_send,
    }
}

/// A call's record's answer is what its caller receives as a reply's
/// value, and its failure what the caller receives as a failed reply, so
/// both are admitted as a reply is. The largest answer a reply admits, by
/// size and by depth, ends the record `answered`, loads again, and lands
/// in a person's record waiting on a mutation of its type; one unit or one
/// level past it trips where the record ends, as any request that does not
/// fit, and is never saved as `answered`. The largest failure a reply
/// admits ends a call's record `failed`, loads again and lands in a
/// person's record; one past it is refused at step 1. A saved ending one
/// past the largest does not load.
#[test]
fn a_call_s_answer_and_failure_are_admitted_as_a_reply_s_are() {
    use primer_plan::limits::MAX_VALUE_SIZE;
    let e = echo();
    let c = limits();
    let (person, [_, _, big_send, deep_send]) = limits_asked(&c);
    let event = |record: &Record, kind: EventKind| Event {
        now: Moment(1_000),
        side: Side::Server,
        plan: e.plan.name(),
        generation: record.generation(),
        kind,
    };
    let call = |entry: u32, field: Value| -> StepResult {
        let record = Record::new(&e.plan, RecordId(40)).unwrap();
        let start = event(&record, EventKind::Start { entry: EntryId(entry), fields: vec![field] });
        step(&e.plan, record, View::default(), start)
    };
    let loads_again = |record: &Record| Record::load(&e.plan, record.save()).as_ref().ok() == Some(record);
    let mut wrong = Vec::new();

    let most = MAX_VALUE_SIZE as usize - 3;
    let deepest = MAX_VALUE_DEPTH - 2;
    for (what, entry, at, past, waiting) in [
        ("an answer by size", 0, Value::text("t".repeat(most)), Value::text("t".repeat(most + 1)), big_send),
        ("an answer by depth", 1, nested_empty(deepest), nested_empty(deepest + 1), deep_send),
    ] {
        let ended = call(entry, at).record;
        match ended.ended() {
            Some(Ending::Answered(fields)) => {
                if !loads_again(&ended) {
                    wrong.push(format!("{what}: the largest answered does not load again"));
                }
                match limits_reply(&c, &person, waiting, Reply::Value(fields)) {
                    Some(landed) if landed.ended().is_none() => {}
                    Some(landed) => wrong.push(format!("{what}: the largest as a reply ended {:?}", landed.ended())),
                    None => wrong.push(format!("{what}: the largest as a reply was refused")),
                }
            }
            other => wrong.push(format!("{what}: the largest ended {other:?}")),
        }
        let refused = call(entry, past.clone()).record;
        if refused.ended() != Some(Ending::Fault(FaultCode::ActionCheck)) {
            wrong.push(format!("{what}: one past the largest ended {:?}", refused.ended().as_ref().map(Ending::as_str)));
        }
        let mut saved = ended.save();
        saved.ended = Some(Ending::Answered(vec![past]));
        if Record::load(&e.plan, saved).is_ok() {
            wrong.push(format!("{what}: a saved answer one past the largest loads"));
        }
    }

    // The code, `timeout`, is a text of its word.
    let most = MAX_VALUE_SIZE as usize - 5 - "timeout".len();
    let failure = |bytes: usize| Failure {
        code: FailureCode::Timeout,
        reason: "r".repeat(bytes / 2),
        message: "m".repeat(bytes - bytes / 2),
    };
    let relaying = call(2, Value::text("a"));
    let relayed = calls_of(&relaying.effects, e.big_send)[0].0;
    let reply = |reply: Reply| {
        let record = &relaying.record;
        step(&e.plan, record.clone(), View::default(), event(record, EventKind::Reply { call: relayed, reply }))
    };
    let failed = reply(Reply::Failure(failure(most))).record;
    match failed.ended() {
        Some(Ending::Failed(f)) => {
            if !loads_again(&failed) {
                wrong.push("a failure: the largest failed does not load again".to_owned());
            }
            if limits_reply(&c, &person, big_send, Reply::Failure(f)).is_none() {
                wrong.push("a failure: the largest as a reply was refused".to_owned());
            }
        }
        other => wrong.push(format!("a failure: the largest ended {other:?}")),
    }
    let past = reply(Reply::Failure(failure(most + 1)));
    if past.record != relaying.record || !past.effects.is_empty() {
        wrong.push(format!("a failure: one past the largest was admitted and ended {:?}", past.record.ended()));
    }
    let mut saved = failed.save();
    saved.ended = Some(Ending::Failed(failure(most + 1)));
    if Record::load(&e.plan, saved).is_ok() {
        wrong.push("a failure: a saved failure one past the largest loads".to_owned());
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// `stated`: the read `headline` asks `variant_of`, a source that declares
/// no answer type, and states its own, the enum `Headline` (`calm`,
/// `sleep`). The derives read its value, whether it failed and its failure.
fn stated() -> Asks {
    let mut b = Builder::new("app", "stated", 1);
    let text = b.text();
    let boolean = b.boolean();
    let headline = b.enumeration(&["calm", "sleep"]);
    let maybe_headline = b.optional(headline);
    let failure = b.failure_type();
    let maybe_failure = b.optional(failure);
    let variant_of = b.declare_untyped_source("variant_of", &[("name", text)], Place::Server);
    let read = b.read("headline", variant_of, 1, |e| {
        e.text("headline");
    });
    b.read_answer(read, headline);
    b.derive("shown", maybe_headline, |e| {
        e.read_value(read);
    });
    b.derive("broke", boolean, |e| {
        e.read_failed(read);
    });
    b.derive("why", maybe_failure, |e| {
        e.read_failure(read, failure);
    });
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let again = b.action("again", &[], &[], |e| {
        e.refresh(read);
    });
    let handlers = vec![("again", b.handler(main, "again", &[], again, &[]))];
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([("variant_of", Place::Server)]);
    Asks {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        check: variant_of,
        save: variant_of,
        handlers,
    }
}

#[test]
fn a_read_that_states_its_type_takes_an_answer_of_it_and_fails_with_the_code_shape_on_one_that_is_not() {
    const STATED_SHOWN: usize = 0;
    const STATED_BROKE: usize = 1;
    const STATED_WHY: usize = 2;
    let c = stated();
    let mut run = AskRun::new(&c);
    // The read has no `when`, so the start asked.
    let first = run.read().out.unwrap();
    // A text that is none of `Headline`'s words: taken, and the read fails
    // with the code `shape`, holding no value.
    run.reply(first, Reply::Value(vec![Value::text("dusk")]));
    assert_eq!(run.read().out, None);
    assert_eq!(run.read().failure.as_ref().map(|failure| failure.code), Some(FailureCode::Shape));
    assert_eq!(run.derive(STATED_SHOWN), Value::None);
    assert_eq!(run.derive(STATED_BROKE), Value::Bool(true));
    assert!(matches!(run.derive(STATED_WHY), Value::Some(_)));
    // Two values where it takes one: the same.
    let again = calls_of(&run.press("again"), c.check)[0].0;
    run.reply(again, Reply::Value(vec![Value::text("calm"), Value::Bool(true)]));
    assert_eq!(run.read().failure.as_ref().map(|failure| failure.code), Some(FailureCode::Shape));
    // An answer of the type lands as the one value, and clears the failure.
    let last = calls_of(&run.press("again"), c.check)[0].0;
    run.reply(last, Reply::Value(vec![Value::text("sleep")]));
    assert_eq!(run.derive(STATED_SHOWN), Value::some(Value::text("sleep")));
    assert_eq!(run.derive(STATED_BROKE), Value::Bool(false));
    assert_eq!(run.read().failure, None);
}

#[test]
fn a_misfit_after_an_answer_leaves_a_stated_read_no_value_and_a_hosts_failure_keeps_it() {
    const STATED_SHOWN: usize = 0;
    const STATED_BROKE: usize = 1;
    let c = stated();
    let sleep = Value::text("sleep");
    let mut run = AskRun::new(&c);
    let first = run.read().out.unwrap();
    run.reply(first, Reply::Value(vec![sleep.clone()]));
    assert_eq!(run.derive(STATED_SHOWN), Value::some(sleep.clone()));
    // A refresh, and an answer that does not fit: it is the newest answer,
    // so the read holds no value, and fails with the code `shape`.
    let misfit = calls_of(&run.press("again"), c.check)[0].0;
    run.reply(misfit, Reply::Value(vec![Value::text("dusk")]));
    assert_eq!(run.read().value, None);
    assert_eq!(run.read().answers, None);
    assert_eq!(run.read().failure.as_ref().map(|failure| failure.code), Some(FailureCode::Shape));
    assert!(run.read().failed_for.is_some());
    assert_eq!(run.derive(STATED_SHOWN), Value::None);
    assert_eq!(run.derive(STATED_BROKE), Value::Bool(true));
    // An answer of the type lands and clears the failure.
    let good = calls_of(&run.press("again"), c.check)[0].0;
    run.reply(good, Reply::Value(vec![sleep.clone()]));
    assert_eq!(run.derive(STATED_SHOWN), Value::some(sleep.clone()));
    assert_eq!(run.read().failure, None);
    // A failure of the host's own keeps the answer.
    let offline = calls_of(&run.press("again"), c.check)[0].0;
    run.reply(
        offline,
        Reply::Failure(Failure {
            code: FailureCode::Offline,
            reason: "offline".to_owned(),
            message: "No connection.".to_owned(),
        }),
    );
    assert_eq!(run.read().value, Some(sleep.clone()));
    assert!(run.read().answers.is_some());
    assert_eq!(run.read().failure.as_ref().map(|failure| failure.code), Some(FailureCode::Offline));
    assert_eq!(run.derive(STATED_SHOWN), Value::some(sleep));
    assert_eq!(run.derive(STATED_BROKE), Value::Bool(true));
    // A failure with the code `shape` says the answer did not fit, as a
    // misfit does: the read holds no value.
    let shape = calls_of(&run.press("again"), c.check)[0].0;
    run.reply(shape, Reply::Failure(Failure::shape()));
    assert_eq!(run.read().value, None);
    assert_eq!(run.read().answers, None);
    assert_eq!(run.derive(STATED_SHOWN), Value::None);
}

#[test]
fn a_source_that_declares_its_type_refuses_an_answer_that_is_not_of_it() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let id = calls_of(&run.press("type_a"), c.check)[0].0;
    run.refused(id, Reply::Value(vec![Value::text("yes")]));
    assert_eq!(run.read().out, Some(id));
}

// A host's newer answers, landed together in one step.

use nux_machine::ReadAnswer;

impl AskRun<'_> {
    fn refreshed(&mut self, answers: Vec<ReadAnswer>) -> Vec<Effect> {
        self.deliver(EventKind::Refreshed { answers })
    }

    /// A `refreshed` from `side` that step 1 must refuse.
    fn refreshed_refused(&self, side: Side, answers: Vec<ReadAnswer>) {
        let event = Event {
            side,
            ..self.event(EventKind::Refreshed { answers })
        };
        let result = step(&self.c.plan, self.record.clone(), View::default(), event);
        assert_eq!(result.record, self.record);
        assert!(result.effects.is_empty(), "{:?}", result.effects);
    }
}

/// An answer for the read `read`, for the one argument `name`.
fn answering(read: u32, name: &str, reply: Reply) -> ReadAnswer {
    ReadAnswer {
        read: ReadId(read),
        arguments: vec![Value::text(name)],
        reply,
    }
}

/// What a step leaves that `refreshed` and the two-step path are held to
/// alike: the reads, the slots, the derives, the tasks and the ending.
fn left(run: &AskRun<'_>) -> (Vec<ReadRecord>, Vec<Value>, Vec<Value>, Vec<nux_machine::TaskRecord>, Option<Ending>) {
    let record = &run.record;
    (
        record.reads().to_vec(),
        record.state().slots().to_vec(),
        record.state().derives().to_vec(),
        record.tasks().to_vec(),
        record.ended(),
    )
}

#[test]
fn refreshed_leaves_the_record_a_refresh_and_its_reply_leave() {
    let c = asks();
    for reply in [free(false), failed(FailureCode::Offline)] {
        let mut two = AskRun::new(&c);
        let first = calls_of(&two.press("type_a"), c.check)[0].0;
        two.reply(first, free(true));
        let mut one = AskRun {
            c: &c,
            record: two.record.clone(),
        };
        // The two-step path: `again` refreshes `taken`, and the reply
        // answers its ask.
        let again = calls_of(&two.press("again"), c.check)[0].0;
        two.reply(again, reply.clone());
        // One step, which asks nothing.
        let effects = one.refreshed(vec![answering(0, "a", reply)]);
        assert!(calls_of(&effects, c.check).is_empty(), "{effects:?}");
        assert_eq!(left(&one), left(&two));
    }
}

#[test]
fn refreshed_drops_the_ask_out_and_its_late_reply_is_refused() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let asked = calls_of(&run.press("type_a"), c.check)[0].0;
    assert_eq!(run.read().out, Some(asked));
    run.refreshed(vec![answering(0, "a", free(true))]);
    assert_eq!(run.read().out, None);
    assert_eq!(run.read().out_for, None);
    assert_eq!(run.read().answers, Some(Value::Record(vec![Value::text("a")])));
    assert_eq!(run.derive(SHOWN), shown(true));
    assert_eq!(run.derive(FRESH), Value::Bool(true));
    assert_eq!(run.derive(BUSY), Value::Bool(false));
    // The ask it dropped is answered late, and step 1 refuses the reply.
    run.refused(asked, free(false));
}

#[test]
fn refreshed_settles_a_refresh_owed() {
    let c = asks();
    let mut run = AskRun::new(&c);
    let first = calls_of(&run.press("type_a"), c.check)[0].0;
    run.reply(first, free(true));
    let again = calls_of(&run.press("again"), c.check)[0].0;
    assert!(run.read().refresh);
    run.refreshed(vec![answering(0, "a", free(false))]);
    assert!(!run.read().refresh);
    assert_eq!(run.derive(SHOWN), shown(false));
    run.refused(again, free(true));
}

#[test]
fn step_1_refuses_a_refreshed_that_names_no_read_twice_fits_or_lands() {
    let c = asks();
    let fresh = AskRun {
        c: &c,
        record: Record::new(&c.plan, RecordId(9)).unwrap(),
    };
    // Not started.
    fresh.refreshed_refused(Side::Client, vec![answering(0, "a", free(true))]);
    let mut run = AskRun::new(&c);
    run.press("type_a");
    // A read named twice.
    run.refreshed_refused(Side::Client, vec![answering(0, "a", free(true)), answering(0, "a", free(true))]);
    // A read the plan does not have.
    run.refreshed_refused(Side::Client, vec![answering(1, "a", free(true))]);
    // A reply the read would not take as the reply to its ask.
    run.refreshed_refused(Side::Client, vec![answering(0, "a", Reply::Value(vec![Value::text("yes")]))]);
    // Nothing that would land: arguments the read does not have now.
    run.refreshed_refused(Side::Client, vec![answering(0, "b", free(true))]);
    run.refreshed_refused(Side::Client, vec![]);
    // Ended.
    run.refreshed(vec![answering(0, "a", free(true))]);
    run.press("finish");
    assert!(run.record.ended().is_some(), "{:?}", run.record.ended());
    run.refreshed_refused(Side::Client, vec![answering(0, "a", free(false))]);
}

/// `flag(name) -> boolean` is a server source and `here(name) -> boolean`
/// a client one. The reads: `a` is `flag("a")`, `b` is `flag("b")` and
/// `c` is `here("c")`. The task `t`, `when a and not b` (a read that
/// answered true), on its change runs `bump`, which counts into `fired`.
/// The entry opens `main`, whose `again` refreshes `a` and `b` and
/// `again_a` refreshes `a`.
fn pair() -> Asks {
    let mut b = Builder::new("app", "pair", 1);
    let text = b.text();
    let boolean = b.boolean();
    let number = b.number();
    let flag = b.declare_source("flag", &[("name", text)], Place::Server, boolean);
    let here = b.declare_source("here", &[("name", text)], Place::Client, boolean);
    let a = b.read("a", flag, 1, |e| {
        e.text("a");
    });
    let read_b = b.read("b", flag, 1, |e| {
        e.text("b");
    });
    b.read("c", here, 1, |e| {
        e.text("c");
    });
    let fired = b.slot("fired", number, |e| {
        e.number(0.0);
    });
    let bump = b.action("bump", &[], &[fired], |e| {
        e.slot(fired).number(1.0).add().store(fired);
    });
    b.task(
        "t",
        |e| {
            e.and(
                |e| {
                    e.read_value(a).boolean(true).some().equal();
                },
                |e| {
                    e.read_value(read_b).boolean(true).some().equal().not();
                },
            );
        },
        TaskSchedule::Change,
        bump,
    );
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let again = b.action("again", &[], &[], |e| {
        e.refresh(a).refresh(read_b);
    });
    let again_a = b.action("again_a", &[], &[], |e| {
        e.refresh(a);
    });
    let handlers = vec![
        ("again", b.handler(main, "again", &[], again, &[])),
        ("again_a", b.handler(main, "again_a", &[], again_a, &[])),
    ];
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([("flag", Place::Server), ("here", Place::Client)]);
    Asks {
        plan: Plan::load(b.finish(), &provides).unwrap(),
        check: flag,
        save: here,
        handlers,
    }
}

const FIRED: usize = 0;

/// Whether `t`'s `when`, `a and not b`, holds, written out by hand.
const T_WHEN: [((bool, bool), bool); 4] = [((false, false), false), ((true, false), true), ((false, true), false), ((true, true), false)];

fn t_when(a: bool, b: bool) -> bool {
    T_WHEN.iter().find(|(held, _)| *held == (a, b)).unwrap().1
}

/// A started record of `pair` whose `a` and `b` answered false, and how
/// many times `t` fired.
fn both_false(c: &Asks) -> AskRun<'_> {
    let mut run = AskRun::new(c);
    // The start asked `a` and `b`.
    let out: Vec<Id> = run.record.reads()[..2].iter().map(|held| held.out.unwrap()).collect();
    run.reply(out[0], free_flag(false));
    run.reply(out[1], free_flag(false));
    assert_eq!(fired(&run), 0.0);
    run
}

fn free_flag(on: bool) -> Reply {
    Reply::Value(vec![Value::Bool(on)])
}

fn fired(run: &AskRun<'_>) -> f64 {
    match &run.record.state().slots()[FIRED] {
        Value::Number(n) => n.get(),
        other => panic!("{other:?}"),
    }
}

#[test]
fn two_reads_that_change_together_land_together_and_a_task_never_sees_half() {
    let c = pair();
    assert!(!t_when(false, false) && !t_when(true, true) && t_when(true, false));
    // One step: from (false, false) to (true, true), `t` never holds.
    let mut one = both_false(&c);
    one.refreshed(vec![answering(0, "a", free_flag(true)), answering(1, "b", free_flag(true))]);
    assert_eq!(fired(&one), 0.0);
    // The same change as two replies passes (true, false), and `t` fires.
    let mut two = both_false(&c);
    let asked = calls_of(&two.press("again"), c.check);
    assert_eq!(asked.len(), 2);
    two.reply(asked[0].0, free_flag(true));
    assert_eq!(fired(&two), f64::from(u8::from(t_when(true, false))));
    two.reply(asked[1].0, free_flag(true));
    assert_eq!(fired(&two), 1.0);
    assert_eq!(one.record.reads()[0].value, two.record.reads()[0].value);
    assert_eq!(one.record.reads()[1].value, two.record.reads()[1].value);
}

#[test]
fn refreshed_runs_tasks_as_a_refresh_and_its_reply_do() {
    let c = pair();
    let mut two = both_false(&c);
    let mut one = AskRun {
        c: &c,
        record: two.record.clone(),
    };
    let asked = calls_of(&two.press("again_a"), c.check);
    assert_eq!(asked.len(), 1);
    two.reply(asked[0].0, free_flag(true));
    one.refreshed(vec![answering(0, "a", free_flag(true))]);
    assert_eq!(fired(&one), 1.0);
    assert_eq!(left(&one), left(&two));
}

#[test]
fn an_answer_for_arguments_its_read_no_longer_has_is_skipped() {
    let c = pair();
    let mut run = both_false(&c);
    let b_before = run.record.reads()[1].clone();
    run.refreshed(vec![answering(0, "a", free_flag(true)), answering(1, "z", free_flag(true))]);
    assert_eq!(run.record.reads()[0].value, Some(Value::Bool(true)));
    assert_eq!(run.record.reads()[1], b_before);
    // `a` alone changed: (true, false), so `t` fired.
    assert_eq!(fired(&run), 1.0);
}

#[test]
fn on_the_server_step_1_refuses_a_refreshed_for_a_client_sources_read() {
    let c = pair();
    let run = both_false(&c);
    let here = vec![answering(2, "c", free_flag(true))];
    run.refreshed_refused(Side::Server, here.clone());
    // On the client the same answers land.
    let mut client = AskRun {
        c: &c,
        record: run.record.clone(),
    };
    client.refreshed(here);
    assert_eq!(client.record.reads()[2].value, Some(Value::Bool(true)));
}

#[test]
fn client_told_send_emits_unawaited_client_call_while_server_told_send_does_not() {
    let mut b = Builder::new("app", "client_told_send", 1);
    let text = b.text();
    let num_ty = b.number();
    let open_link = b.declare_told("open_link", &[("url", text)], Place::Client);
    let log_server = b.declare_told("log_server", &[("v", num_ty)], Place::Server);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let tap_link = b.action("tap_link", &[], &[], |e| {
        e.text("https://example.com").send(open_link, 1);
    });
    let tap_server = b.action("tap_server", &[], &[], |e| {
        e.number(7.0).send(log_server, 1);
    });
    let link_handler = b.handler(main, "link", &[], tap_link, &[]);
    let server_handler = b.handler(main, "server", &[], tap_server, &[]);
    b.entry(open, &[]);
    let provides = Provides::nothing().performing([("open_link", Place::Client)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();

    let started = step(
        &plan,
        Record::new(&plan, RecordId(11)).unwrap(),
        View::default(),
        Event {
            now: Moment(1_000),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start {
                entry: EntryId(0),
                fields: vec![],
            },
        },
    );
    let instance = started.record.presented()[0].instance;

    // Client-placed told send emits a fire-and-forget `Effect::Call` and still records `Sent`.
    let after_link = step(
        &plan,
        started.record.clone(),
        started.view.clone(),
        Event {
            now: Moment(2_000),
            side: Side::Client,
            plan: plan.name(),
            generation: started.record.generation(),
            kind: EventKind::Scene {
                instance,
                path: vec![],
                heard: Heard::Handler(link_handler),
                values: vec![],
            },
        },
    );
    assert_eq!(after_link.record.sends().len(), 1);
    let sent = &after_link.record.sends()[0];
    assert_eq!(sent.send, open_link);
    assert_eq!(sent.fields, vec![Value::text("https://example.com")]);
    let calls: Vec<&Effect> = after_link
        .effects
        .iter()
        .filter(|e| matches!(e, Effect::Call { .. }))
        .collect();
    assert_eq!(
        calls,
        vec![&Effect::Call {
            id: sent.id,
            ext: open_link,
            place: Place::Client,
            arguments: vec![Value::text("https://example.com")],
            awaited: false,
        }]
    );
    assert!(after_link.record.mutations().iter().all(|m| m.out.is_empty()));
    assert!(after_link.record.reads().iter().all(|r| r.out.is_none()));

    // Server-placed told send records `Sent` and emits no `Effect::Call`.
    let after_server = step(
        &plan,
        after_link.record.clone(),
        after_link.view.clone(),
        Event {
            now: Moment(3_000),
            side: Side::Client,
            plan: plan.name(),
            generation: after_link.record.generation(),
            kind: EventKind::Scene {
                instance,
                path: vec![],
                heard: Heard::Handler(server_handler),
                values: vec![],
            },
        },
    );
    assert_eq!(after_server.record.sends().len(), 2);
    assert_eq!(after_server.record.sends()[1].send, log_server);
    assert!(!after_server.effects.iter().any(|e| matches!(e, Effect::Call { .. })));
}

#[test]
fn mutation_then_and_else_pass_unwrapped_payloads_and_drain_queue() {
    let mut b = Builder::new("app", "handlers", 1);
    let text = b.text();
    let num_ty = b.number();
    let answer_ty = b.shape(&[("label", text)]);
    let failure_ty = b.failure_type();
    let save = b.declare_answered("save", &[("tag", text)], Place::Client, answer_ty);

    let last_ok = b.slot("last_ok", text, |e| {
        e.text("");
    });
    let last_err_code = b.slot("last_err_code", text, |e| {
        e.text("");
    });
    let last_err_msg = b.slot("last_err_msg", text, |e| {
        e.text("");
    });
    let fail_count = b.slot("fail_count", num_ty, |e| {
        e.number(0.0);
    });

    // 1-arg `then(res: Answer)` writes `res.label` directly without matching the mutation.
    let on_ok = b.action("on_ok", &[("res", answer_ty)], &[last_ok], |e| {
        e.param(0).field(0).store(last_ok);
    });
    // 1-arg `else(err: Failure)` writes `err.code`, `err.message`, and increments `fail_count`.
    let on_err = b.action("on_err", &[("err", failure_ty)], &[last_err_code, last_err_msg, fail_count], |e| {
        e.param(0).field(0).store(last_err_code)
            .param(0).field(2).store(last_err_msg)
            .slot(fail_count).number(1.0).add().store(fail_count);
    });

    let saved = b.mutation_with_handlers("saved", answer_ty, Mode::Queue, Some(on_ok), true, Some(on_err), true);
    let main = b.component("Main");
    let home = b.route("home", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(home, false);
    });
    let send_one = b.action("send_one", &[("tag", text)], &[], |e| {
        e.param(0).send_into(save, saved, 1);
    });
    let send_a = b.handler(main, "a", &[], send_one, &[&|e| { e.text("first"); }]);
    let send_b = b.handler(main, "b", &[], send_one, &[&|e| { e.text("second"); }]);
    b.entry(open, &[]);

    let provides = Provides::nothing().performing([("save", Place::Client)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();
    let started = step(&plan, Record::new(&plan, RecordId(42)).unwrap(), View::default(), start_event(&plan));
    let instance = started.record.presented()[0].instance;

    // Queue two sends: first goes out immediately, second queues.
    let gen1 = started.record.generation();
    let s1 = step(
        &plan,
        started.record,
        started.view,
        Event {
            now: Moment(10),
            side: Side::Client,
            plan: plan.name(),
            generation: gen1,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(send_a), values: vec![] },
        },
    );
    let first_call_id = s1.effects.iter().find_map(|e| match e {
        Effect::Call { id, .. } => Some(*id),
        _ => None,
    }).unwrap();
    let gen2 = s1.record.generation();
    let s2 = step(
        &plan,
        s1.record,
        s1.view,
        Event {
            now: Moment(20),
            side: Side::Client,
            plan: plan.name(),
            generation: gen2,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(send_b), values: vec![] },
        },
    );
    assert_eq!(s2.record.mutations()[0].waiting.len(), 1);

    // Fail the first call -> `on_err(err)` runs with Failure record AND queued second send dispatches!
    let gen3 = s2.record.generation();
    let s3 = step(
        &plan,
        s2.record,
        s2.view,
        Event {
            now: Moment(30),
            side: Side::Client,
            plan: plan.name(),
            generation: gen3,
            kind: EventKind::Reply {
                call: first_call_id,
                reply: Reply::Failure(Failure {
                    code: FailureCode::Offline,
                    reason: "net".into(),
                    message: "no signal".into(),
                }),
            },
        },
    );
    assert_eq!(s3.record.slot(last_err_code), Some(&Value::text("offline")));
    assert_eq!(s3.record.slot(last_err_msg), Some(&Value::text("no signal")));
    assert_eq!(s3.record.slot(fail_count), Some(&Value::number(1.0).unwrap()));
    assert_eq!(s3.record.mutations()[0].waiting.len(), 0);
    let second_call_id = s3.effects.iter().find_map(|e| match e {
        Effect::Call { id, .. } => Some(*id),
        _ => None,
    }).expect("queued call must dispatch after else_action settles");

    // Answer the second call -> `on_ok(res)` runs with unwrapped Answer record!
    let gen4 = s3.record.generation();
    let s4 = step(
        &plan,
        s3.record,
        s3.view,
        Event {
            now: Moment(40),
            side: Side::Client,
            plan: plan.name(),
            generation: gen4,
            kind: EventKind::Reply {
                call: second_call_id,
                reply: Reply::Value(vec![Value::text("done!")]),
            },
        },
    );
    assert_eq!(s4.record.slot(last_ok), Some(&Value::text("done!")));
    assert_eq!(Record::load(&plan, s4.record.save()).unwrap(), s4.record);
}

#[test]
fn mode_drop_ignores_repeat_sends_preserves_first_answer_handles_two_sends_and_clears() {
    let mut b = Builder::new("app", "drop_mode", 1);
    let text = b.text();
    let num = b.number();
    let ans = b.shape(&[("label", text)]);
    let failure_ty = b.failure_type();
    let ok_count = b.slot("ok_count", num, |e| { e.number(0.0); });
    let last_label = b.slot("last_label", text, |e| { e.text(""); });
    let fail_count = b.slot("fail_count", num, |e| { e.number(0.0); });

    let buy = b.declare_answered("buy", &[("sku", text)], Place::Client, ans);
    let on_ok = b.action("on_ok", &[("res", ans)], &[ok_count, last_label], |e| {
        e.slot(ok_count).number(1.0).add().store(ok_count);
        e.param(0).field(0).store(last_label);
    });
    let on_fail = b.action("on_fail", &[("err", failure_ty)], &[fail_count], |e| {
        e.slot(fail_count).number(1.0).add().store(fail_count);
    });
    let order = b.mutation_with_handlers("order", ans, Mode::Drop, Some(on_ok), true, Some(on_fail), true);

    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| { e.go(route, false); });
    let send_a = b.action("send_a", &[], &[], |e| { e.text("sku-a").send_into(buy, order, 1); });
    let send_b = b.action("send_b", &[], &[], |e| { e.text("sku-b").send_into(buy, order, 1); });
    let send_twice = b.action("send_twice", &[], &[], |e| {
        e.text("first").send_into(buy, order, 1);
        e.text("second").send_into(buy, order, 1);
    });
    let reset = b.action("reset", &[], &[], |e| { e.clear_mutation(order); });
    let h_a = b.handler(main, "send_a", &[], send_a, &[]);
    let h_b = b.handler(main, "send_b", &[], send_b, &[]);
    let h_twice = b.handler(main, "send_twice", &[], send_twice, &[]);
    let h_reset = b.handler(main, "reset", &[], reset, &[]);
    b.entry(open, &[]);

    let provides = Provides::nothing().performing([("buy", Place::Client)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();
    let started = step(&plan, Record::new(&plan, RecordId(1)).unwrap(), View::default(), start_event(&plan));
    let instance = started.record.presented()[0].instance;

    // 1. Two sends in the same action under Mode::Drop only issue the first call.
    let gen0 = started.record.generation();
    let s1 = step(
        &plan,
        started.record,
        started.view,
        Event {
            now: Moment(10),
            side: Side::Client,
            plan: plan.name(),
            generation: gen0,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(h_twice), values: vec![] },
        },
    );
    let calls1: Vec<_> = s1.effects.iter().filter_map(|e| match e {
        Effect::Call { id, arguments, .. } => Some((*id, arguments.clone())),
        _ => None,
    }).collect();
    assert_eq!(calls1.len(), 1, "Mode::Drop must emit only the first call when two sends run in one action");
    assert_eq!(calls1[0].1, vec![Value::text("first")]);
    assert_eq!(s1.record.mutations()[0].out.len(), 1);
    assert!(s1.record.mutations()[0].waiting.is_empty());

    // 2. A repeat send while pending is ignored cleanly: no Call effect, first CallId preserved.
    let first_id = calls1[0].0;
    let gen1 = s1.record.generation();
    let s2 = step(
        &plan,
        s1.record,
        s1.view,
        Event {
            now: Moment(20),
            side: Side::Client,
            plan: plan.name(),
            generation: gen1,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(h_b), values: vec![] },
        },
    );
    assert!(!s2.effects.iter().any(|e| matches!(e, Effect::Call { .. })), "repeat send while pending must not emit a Call");
    assert_eq!(s2.record.mutations()[0].out.len(), 1);
    assert_eq!(s2.record.mutations()[0].out[0].id, first_id);

    // 3. The original in-flight call's answer still lands and runs `then`.
    let gen2 = s2.record.generation();
    let s3 = step(
        &plan,
        s2.record,
        s2.view,
        Event {
            now: Moment(30),
            side: Side::Client,
            plan: plan.name(),
            generation: gen2,
            kind: EventKind::Reply { call: first_id, reply: Reply::Value(vec![Value::text("first-ok")]) },
        },
    );
    assert_eq!(s3.record.slot(ok_count), Some(&Value::number(1.0).unwrap()));
    assert_eq!(s3.record.slot(last_label), Some(&Value::text("first-ok")));
    assert!(!s3.record.mutations()[0].pending());

    // 4. Failure followed by retry clears failure on accepted retry and runs `then`.
    let gen3 = s3.record.generation();
    let s4 = step(
        &plan,
        s3.record,
        s3.view,
        Event {
            now: Moment(40),
            side: Side::Client,
            plan: plan.name(),
            generation: gen3,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(h_a), values: vec![] },
        },
    );
    let fail_id = s4.effects.iter().find_map(|e| match e { Effect::Call { id, .. } => Some(*id), _ => None }).unwrap();
    let gen4 = s4.record.generation();
    let s5 = step(
        &plan,
        s4.record,
        s4.view,
        Event {
            now: Moment(50),
            side: Side::Client,
            plan: plan.name(),
            generation: gen4,
            kind: EventKind::Reply {
                call: fail_id,
                reply: Reply::Failure(Failure { code: FailureCode::Offline, reason: "net".into(), message: "off".into() }),
            },
        },
    );
    assert!(s5.record.mutations()[0].failure.is_some());
    assert_eq!(s5.record.slot(fail_count), Some(&Value::number(1.0).unwrap()));

    let gen5 = s5.record.generation();
    let s6 = step(
        &plan,
        s5.record,
        s5.view,
        Event {
            now: Moment(60),
            side: Side::Client,
            plan: plan.name(),
            generation: gen5,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(h_b), values: vec![] },
        },
    );
    assert!(s6.record.mutations()[0].failure.is_none(), "accepted retry must clear prior failure");
    let retry_id = s6.effects.iter().find_map(|e| match e { Effect::Call { id, .. } => Some(*id), _ => None }).unwrap();

    // 5. Explicit `clear` while pending allows a fresh call afterward.
    let gen6 = s6.record.generation();
    let s7 = step(
        &plan,
        s6.record,
        s6.view,
        Event {
            now: Moment(70),
            side: Side::Client,
            plan: plan.name(),
            generation: gen6,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(h_reset), values: vec![] },
        },
    );
    assert!(!s7.record.mutations()[0].pending());
    let gen7 = s7.record.generation();
    let s8 = step(
        &plan,
        s7.record,
        s7.view,
        Event {
            now: Moment(80),
            side: Side::Client,
            plan: plan.name(),
            generation: gen7,
            kind: EventKind::Scene { instance, path: vec![], heard: Heard::Handler(h_a), values: vec![] },
        },
    );
    let after_reset_id = s8.effects.iter().find_map(|e| match e { Effect::Call { id, .. } => Some(*id), _ => None }).expect("send after clear must dispatch");
    assert_ne!(after_reset_id, retry_id);
    assert_eq!(Record::load(&plan, s8.record.save()).unwrap(), s8.record);
}

#[test]
fn resource_retry_schedule_boundaries_exhaustion_cancellation_terminal_and_move_version() {
    use nux_machine::move_record;
    use primer_plan::{ReadRetry, RowId};

    let build_retry_plan = |version: u32, retry: Option<ReadRetry>, arg_suffix: &str| {
        let mut b = Builder::new("app", "retry_machine", version);
        let text = b.text();
        let boolean = b.boolean();
        let free_ty = b.shape(&[("free", boolean)]);
        let maybe_free = b.optional(free_ty);
        let failure_ty = b.failure_type();
        let maybe_failure = b.optional(failure_ty);
        let name = b.slot("name", text, |e| {
            e.text("");
        });
        let online = b.slot("online", boolean, |e| {
            e.boolean(true);
        });
        let check = b.declare_source("check", &[("name", text)], Place::Server, free_ty);
        let taken = b.read("taken", check, 1, |e| {
            if arg_suffix.is_empty() {
                e.slot(name);
            } else {
                e.text(arg_suffix);
            }
        });
        b.read_when(taken, |e| {
            e.and(
                |e| {
                    e.slot(online);
                },
                |e| {
                    e.slot(name).text("").not_equal();
                },
            );
        });
        if let Some(policy) = retry {
            b.read_retry(taken, policy);
        }
        let d_busy = b.derive("busy", boolean, |e| {
            e.read_pending(taken);
        });
        let d_broke = b.derive("broke", boolean, |e| {
            e.read_failed(taken);
        });
        let d_fresh = b.derive("fresh", boolean, |e| {
            e.read_current(taken);
        });
        let d_shown = b.derive("shown", maybe_free, |e| {
            e.read_value(taken);
        });
        let d_why = b.derive("why", maybe_failure, |e| {
            e.read_failure(taken, failure_ty);
        });
        let main = b.component("Main");
        let route = b.route("main", main, Presentation::Push);
        let open = b.action("open", &[], &[], |e| {
            e.go(route, false);
        });
        let a_type_a = b.action("type_a", &[], &[name], |e| {
            e.text("a").store(name);
        });
        let a_type_b = b.action("type_b", &[], &[name], |e| {
            e.text("b").store(name);
        });
        let a_offline = b.action("offline", &[], &[online], |e| {
            e.boolean(false).store(online);
        });
        let a_online = b.action("online", &[], &[online], |e| {
            e.boolean(true).store(online);
        });
        let a_refresh = b.action("refresh", &[], &[], |e| {
            e.refresh(taken);
        });
        let a_dismiss = b.action("dismiss", &[], &[], |e| {
            e.dismiss_with(None);
        });
        let a_exit = b.action("leave", &[], &[], |e| {
            e.exit();
        });
        let h_a = b.handler(main, "a", &[], a_type_a, &[]);
        let h_b = b.handler(main, "b", &[], a_type_b, &[]);
        let h_off = b.handler(main, "off", &[], a_offline, &[]);
        let h_on = b.handler(main, "on", &[], a_online, &[]);
        let h_ref = b.handler(main, "ref", &[], a_refresh, &[]);
        let h_dismiss = b.handler(main, "dismiss", &[], a_dismiss, &[]);
        let h_exit = b.handler(main, "exit", &[], a_exit, &[]);
        b.entry(open, &[]);
        let provides = Provides::nothing().performing([("check", Place::Server)]);
        let plan = Plan::load(b.finish(), &provides).unwrap();
        (plan, check, (d_busy, d_broke, d_fresh, d_shown, d_why), (h_a, h_b, h_off, h_on, h_ref, h_dismiss, h_exit))
    };

    let policy = ReadRetry {
        max_attempts: 3,
        base_ms: 500,
        max_ms: 1_500,
    };
    let (plan, check, (d_busy, d_broke, d_fresh, d_shown, d_why), (h_a, h_b, h_off, h_on, h_ref, h_dismiss, h_exit)) =
        build_retry_plan(1, Some(policy), "");

    let run_step = |plan: &Plan, record: Record, now: i64, kind: EventKind| -> StepResult {
        let res = step(
            plan,
            record.clone(),
            View::default(),
            Event {
                now: Moment(now),
                side: Side::Client,
                plan: plan.name(),
                generation: record.generation(),
                kind,
            },
        );
        assert_eq!(Record::load(plan, res.record.save()).as_ref().ok(), Some(&res.record));
        res
    };
    let press_at = |plan: &Plan, record: Record, now: i64, handler: HandlerId| -> StepResult {
        let instance = record.presented().last().unwrap().instance;
        run_step(
            plan,
            record,
            now,
            EventKind::Scene {
                instance,
                path: vec![],
                heard: Heard::Handler(handler),
                values: vec![],
            },
        )
    };

    // 1. Exact virtual-clock backoff boundaries (+500ms, +1000ms, +1500ms capped) and exhaustion.
    let rec = Record::new(&plan, RecordId(101)).unwrap();
    let s0 = run_step(&plan, rec, 1_000, EventKind::Start { entry: EntryId(0), fields: vec![] });
    let s1 = press_at(&plan, s0.record, 1_000, h_a);
    let call0 = calls_of(&s1.effects, check)[0].0;

    // Initial failure (Offline) -> schedules retry 1 at 1_000 + 500 = 1_500.
    let s2 = run_step(&plan, s1.record, 1_000, EventKind::Reply { call: call0, reply: failed(FailureCode::Offline) });
    assert_eq!(s2.record.reads()[0].retry_attempts, 1);
    assert_eq!(s2.record.reads()[0].retry_at, Some(Moment(1_500)));
    assert_eq!(s2.record.reads()[0].out, None);
    assert_eq!(s2.record.wake(), Some(Moment(1_500)));
    assert_eq!(s2.record.state().derives()[d_busy.index()], Value::Bool(true));
    assert_eq!(s2.record.state().derives()[d_broke.index()], Value::Bool(false));
    assert_eq!(s2.record.state().derives()[d_why.index()], Value::None);

    // 1ms before deadline (1_499): must NOT dispatch yet.
    let s2b = run_step(&plan, s2.record, 1_499, EventKind::Wake);
    assert!(calls_of(&s2b.effects, check).is_empty());
    assert_eq!(s2b.record.reads()[0].retry_at, Some(Moment(1_500)));

    // Exact deadline (1_500): dispatches retry 1 preserving retry_attempts = 1.
    let s3 = run_step(&plan, s2b.record, 1_500, EventKind::Wake);
    let call1 = calls_of(&s3.effects, check)[0].0;
    assert_ne!(call1, call0);
    assert_eq!(s3.record.reads()[0].retry_attempts, 1);
    assert_eq!(s3.record.reads()[0].retry_at, None);
    assert_eq!(s3.record.reads()[0].out, Some(call1));

    // Retry 1 fails (Timeout) -> retry 2 at 1_500 + 1_000 = 2_500.
    let s4 = run_step(&plan, s3.record, 1_500, EventKind::Reply { call: call1, reply: failed(FailureCode::Timeout) });
    assert_eq!(s4.record.reads()[0].retry_attempts, 2);
    assert_eq!(s4.record.reads()[0].retry_at, Some(Moment(2_500)));
    assert_eq!(s4.record.wake(), Some(Moment(2_500)));
    let s5 = run_step(&plan, s4.record, 2_500, EventKind::Wake);
    let call2 = calls_of(&s5.effects, check)[0].0;

    // Retry 2 fails (Error) -> retry 3 capped at max_ms = 1_500 -> 2_500 + 1_500 = 4_000.
    let s6 = run_step(&plan, s5.record, 2_500, EventKind::Reply { call: call2, reply: failed(FailureCode::Error) });
    assert_eq!(s6.record.reads()[0].retry_attempts, 3);
    assert_eq!(s6.record.reads()[0].retry_at, Some(Moment(4_000)));
    let s7 = run_step(&plan, s6.record, 4_000, EventKind::Wake);
    let call3 = calls_of(&s7.effects, check)[0].0;

    // Retry 3 fails -> retries exhausted (max_attempts = 3), exposes failure!
    let s8 = run_step(&plan, s7.record, 4_000, EventKind::Reply { call: call3, reply: failed(FailureCode::Offline) });
    assert_eq!(s8.record.reads()[0].retry_attempts, 0);
    assert_eq!(s8.record.reads()[0].retry_at, None);
    assert_eq!(s8.record.reads()[0].retry_for, None);
    assert_eq!(s8.record.state().derives()[d_busy.index()], Value::Bool(false));
    assert_eq!(s8.record.state().derives()[d_broke.index()], Value::Bool(true));
    assert!(matches!(s8.record.state().derives()[d_why.index()], Value::Some(_)));
    assert_eq!(s8.record.wake(), None);

    // 2. Terminal failures (`Refused` and `Shape`) fail immediately with 0 retries.
    for code in [FailureCode::Refused, FailureCode::Shape] {
        let r = Record::new(&plan, RecordId(102)).unwrap();
        let r = run_step(&plan, r, 1_000, EventKind::Start { entry: EntryId(0), fields: vec![] }).record;
        let r_a = press_at(&plan, r, 1_000, h_a);
        let cid = calls_of(&r_a.effects, check)[0].0;
        let r_f = run_step(&plan, r_a.record, 1_000, EventKind::Reply { call: cid, reply: failed(code) });
        assert_eq!(r_f.record.reads()[0].retry_attempts, 0, "terminal {code:?} must not retry");
        assert_eq!(r_f.record.reads()[0].retry_at, None);
        assert_eq!(r_f.record.state().derives()[d_broke.index()], Value::Bool(true));
        assert_eq!(r_f.record.state().derives()[d_busy.index()], Value::Bool(false));
    }

    // 3. Cancellation on arg change, `when` false, explicit `refresh`, and retained last-good value.
    let r = Record::new(&plan, RecordId(103)).unwrap();
    let r = run_step(&plan, r, 1_000, EventKind::Start { entry: EntryId(0), fields: vec![] }).record;
    let r_a = press_at(&plan, r, 1_000, h_a);
    let cid = calls_of(&r_a.effects, check)[0].0;
    // Answer OK first so we have a retained last-good value `free=true`.
    let r_ok = run_step(&plan, r_a.record, 1_000, EventKind::Reply { call: cid, reply: free(true) });
    assert_eq!(r_ok.record.state().derives()[d_shown.index()], shown(true));
    assert_eq!(r_ok.record.state().derives()[d_fresh.index()], Value::Bool(true));

    // Explicit `refresh` -> fails offline -> enters backoff while RETAINING last-good value and staying pending!
    let r_ref = press_at(&plan, r_ok.record, 2_000, h_ref);
    let ref_call = calls_of(&r_ref.effects, check)[0].0;
    let r_wait = run_step(&plan, r_ref.record, 2_000, EventKind::Reply { call: ref_call, reply: failed(FailureCode::Offline) });
    assert_eq!(r_wait.record.reads()[0].retry_attempts, 1);
    assert_eq!(r_wait.record.reads()[0].retry_at, Some(Moment(2_500)));
    assert_eq!(r_wait.record.state().derives()[d_shown.index()], shown(true));
    assert_eq!(r_wait.record.state().derives()[d_busy.index()], Value::Bool(true));
    assert_eq!(r_wait.record.state().derives()[d_broke.index()], Value::Bool(false));
    assert_eq!(r_wait.record.state().derives()[d_why.index()], Value::None);

    // Explicit `refresh` during backoff cancels backoff and immediately dispatches fresh attempt (retry_attempts = 0)!
    let r_ref2 = press_at(&plan, r_wait.record, 2_100, h_ref);
    let ref2_call = calls_of(&r_ref2.effects, check)[0].0;
    assert_eq!(r_ref2.record.reads()[0].retry_attempts, 0);
    assert_eq!(r_ref2.record.reads()[0].retry_at, None);
    let r_wait2 = run_step(&plan, r_ref2.record, 2_100, EventKind::Reply { call: ref2_call, reply: failed(FailureCode::Offline) });
    assert_eq!(r_wait2.record.reads()[0].retry_at, Some(Moment(2_600)));

    // Arg change `a -> b` during backoff cancels retry and dispatches immediately for `b`!
    let r_b = press_at(&plan, r_wait2.record, 2_200, h_b);
    let b_call = calls_of(&r_b.effects, check)[0].0;
    assert_eq!(calls_of(&r_b.effects, check)[0].1, vec![Value::text("b")]);
    assert_eq!(r_b.record.reads()[0].retry_attempts, 0);
    assert_eq!(r_b.record.reads()[0].retry_at, None);
    let r_b_wait = run_step(&plan, r_b.record, 2_200, EventKind::Reply { call: b_call, reply: failed(FailureCode::Offline) });
    assert_eq!(r_b_wait.record.reads()[0].retry_at, Some(Moment(2_700)));

    // `when` turns false (`online = false`) during backoff -> cancels retry completely.
    let r_off = press_at(&plan, r_b_wait.record, 2_300, h_off);
    assert_eq!(r_off.record.reads()[0].retry_attempts, 0);
    assert_eq!(r_off.record.reads()[0].retry_at, None);
    assert_eq!(r_off.record.reads()[0].retry_for, None);
    assert_eq!(r_off.record.wake(), None);
    // Turning `when` back true starts fresh with retry_attempts = 0.
    let r_on = press_at(&plan, r_off.record, 2_400, h_on);
    let on_call = calls_of(&r_on.effects, check)[0].0;
    assert_eq!(r_on.record.reads()[0].retry_attempts, 0);
    let r_on_wait = run_step(&plan, r_on.record, 2_400, EventKind::Reply { call: on_call, reply: failed(FailureCode::Offline) });

    // 4. Liveness: dismissing the screen while `retry_at.is_some()` keeps record alive (Step 10),
    //    while `exit` (teardown) clears retry state cleanly.
    let r_dismissed = press_at(&plan, r_on_wait.record.clone(), 2_500, h_dismiss);
    assert!(r_dismissed.record.presented().is_empty());
    assert!(r_dismissed.record.ended().is_none(), "active retry_at must keep record alive");
    assert_eq!(r_dismissed.record.wake(), Some(Moment(2_900)));

    let r_ended = press_at(&plan, r_on_wait.record.clone(), 2_500, h_exit);
    assert!(r_ended.record.ended().is_some());
    assert!(!r_ended.record.reads()[0].has_retry_state());

    // 5. `Record::load` rejects invalid/forged retry state fail-closed.
    let mut forged = r_on_wait.record.save();
    forged.reads[0].retry_at = Some(Moment(2_400)); // <= now (2_400) -> unsettled!
    assert!(Record::load(&plan, forged).is_err());
    let mut overlap = r_on_wait.record.save();
    overlap.reads[0].out = Some(Id { record: RecordId(103), generation: 0, counter: 1 });
    overlap.reads[0].out_for = Some(Value::Record(vec![Value::text("b")]));
    assert!(Record::load(&plan, overlap).is_err(), "out && retry_at must be rejected");
    let mut over_max = r_on_wait.record.save();
    over_max.reads[0].retry_attempts = 4; // > max_attempts (3)
    assert!(Record::load(&plan, over_max).is_err());

    // 6. `move_version` adaptation:
    //    - Preserves retry state when policy still allows `retry_attempts` and args match.
    let (plan_v2_keep, ..) = build_retry_plan(2, Some(ReadRetry { max_attempts: 3, base_ms: 500, max_ms: 5_000 }), "");
    let moved_keep = move_record(&plan, &plan_v2_keep, &r_on_wait.record, Moment(2_450)).expect("move preserving retry");
    assert_eq!(moved_keep.record.reads()[0].retry_attempts, 1);
    assert_eq!(moved_keep.record.reads()[0].retry_at, Some(Moment(2_900)));
    assert_eq!(moved_keep.record.wake(), Some(Moment(2_900)));

    //    - Resets retry state when new plan removes `retry=`.
    let (plan_v2_none, ..) = build_retry_plan(2, None, "");
    let moved_none = move_record(&plan, &plan_v2_none, &r_on_wait.record, Moment(2_450)).expect("move dropping retry policy");
    assert!(!moved_none.record.reads()[0].has_retry_state());

    //    - Drops stale retry state when `max_attempts` shrinks below carried `retry_attempts`.
    let mut rec_at_2 = r_on_wait.record.save();
    rec_at_2.reads[0].retry_attempts = 2;
    let rec_at_2 = Record::load(&plan, rec_at_2).unwrap();
    let (plan_v2_shrink, ..) = build_retry_plan(2, Some(ReadRetry { max_attempts: 1, base_ms: 500, max_ms: 5_000 }), "");
    let moved_shrink = move_record(&plan, &plan_v2_shrink, &rec_at_2, Moment(2_450)).expect("move shrinking max_attempts");
    assert!(!moved_shrink.record.reads()[0].has_retry_state());

    //    - Resets retry state when evaluated arguments change under the new plan.
    let (plan_v2_args, ..) = build_retry_plan(2, Some(policy), "_v2");
    let moved_args = move_record(&plan, &plan_v2_args, &r_on_wait.record, Moment(2_450)).expect("move with changed read args");
    assert!(!moved_args.record.reads()[0].has_retry_state());
}

#[test]
fn non_retry_reads_preserve_step_budget_with_seven_large_reads() {
    let mut b = Builder::new("app", "large_non_retry_reads", 1);
    let text = b.text();
    let payload = "x".repeat(60_000);
    let big = b.slot("big", text, |e| {
        e.text(&payload);
    });
    let fetch = b.declare_source("fetch", &[("payload", text)], Place::Server, text);
    for idx in 0..7 {
        b.read(&format!("r{idx}"), fetch, 1, |e| {
            e.slot(big);
        });
    }
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let start = b.action("start", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(start, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    let provides = Provides::nothing().performing([("fetch", Place::Server)]);
    let plan = Plan::load(b.finish(), &provides).unwrap();

    let rec = Record::new(&plan, RecordId(201)).unwrap();
    let started = step(
        &plan,
        rec,
        View::default(),
        Event {
            now: Moment(1_000),
            side: Side::Client,
            plan: plan.name(),
            generation: 0,
            kind: EventKind::Start { entry, fields: Vec::new() },
        },
    );
    assert!(
        started.record.ended().is_none(),
        "7 non-retry reads of a 60,000-byte slot must not fault: {:?}",
        started.record.ended()
    );
    let calls = calls_of(&started.effects, fetch);
    assert_eq!(calls.len(), 7);

    // Answering one of the large reads must also stay within the original budget.
    let answered = step(
        &plan,
        started.record.clone(),
        View::default(),
        Event {
            now: Moment(1_001),
            side: Side::Client,
            plan: plan.name(),
            generation: started.record.generation(),
            kind: EventKind::Reply {
                call: calls[0].0,
                reply: Reply::Value(vec![Value::text("ok")]),
            },
        },
    );
    assert!(
        answered.record.ended().is_none(),
        "answering a large non-retry read must not fault: {:?}",
        answered.record.ended()
    );
}
