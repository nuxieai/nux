//! What a record knows, and time, at the edges: `known` events step 1
//! refuses, the known size at its limit and one past it, every task firing
//! once in one step, and saved records whose new fields do not go
//! together.
//! Every accepted step's record loads again.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Held, Ending, Event, EventKind, FactKnown, KnownFact, KnownItem, Moment, Record, RecordId, ResourceState, Saved, Side, StepResult,
    TaskRecord, TaskState, View, step,
};
use primer_plan::limits::{MAX_EFFECTS, MAX_KNOWN_SIZE, MAX_TASKS, MAX_VALUE_SIZE};
use primer_plan::{Builder, DeriveId, EntryId, FactId, Place, Plan, Presentation, Provides, ResourceId, TaskId, TaskSchedule, Value};

fn event(plan: &Plan, record: &Record, now: i64, kind: EventKind) -> Event {
    Event { now: Moment(now), side: Side::Client, plan: plan.name(), generation: record.generation(), kind }
}

/// Step, and check the effects stay inside `MAX_EFFECTS` and the record
/// loads again.
fn deliver(plan: &Plan, record: &Record, now: i64, kind: EventKind) -> StepResult {
    let result = step(plan, record.clone(), View::default(), event(plan, record, now, kind));
    assert!(result.effects.len() <= MAX_EFFECTS as usize, "{} effects", result.effects.len());
    assert_eq!(Record::load(plan, result.record.save()).as_ref().ok(), Some(&result.record));
    result
}

/// Step 1 refused the event: the record as it came, and no effects.
fn refused(plan: &Plan, record: &Record, now: i64, kind: EventKind) {
    let result = step(plan, record.clone(), View::default(), event(plan, record, now, kind));
    assert_eq!(&result.record, record);
    assert!(result.effects.is_empty(), "{:?}", result.effects);
}

fn start(plan: &Plan, entry: u32, now: i64) -> Record {
    let record = Record::new(plan, RecordId(4)).unwrap();
    deliver(plan, &record, now, EventKind::Start { entry: EntryId(entry), fields: vec![] }).record
}

struct Ids {
    seen: ResourceId,
    name: ResourceId,
    vip: FactId,
    score: FactId,
    stop: FactId,
    away: DeriveId,
    gone: DeriveId,
}

/// Resources `seen` (a moment) and `name` (text); facts `vip` (a boolean,
/// false) and `score` (a number, 0); `away = match since(seen) { case
/// some(d) => d, case none => 0s }` and the
/// derive marked as a fact `gone = away >= 5s`; the task `w` when true
/// after 60s `idle`, and the task `g` when `gone` on change `ping`. Entry 0
/// shows `main`, entry 1 exits at once, entry 2 does nothing, so only its
/// armed task keeps it open.
fn plan() -> (Plan, Ids) {
    let mut b = Builder::new("app", "known", 1);
    let boolean = b.boolean();
    let number = b.number();
    let text = b.text();
    let moment = b.moment();
    let duration = b.duration();
    let seen = b.resource("seen", moment, Place::Client, true);
    let name = b.resource("name", text, Place::Client, true);
    let vip = b.fact("vip", boolean, Value::Bool(false));
    let score = b.fact("score", number, Value::number(0.0).unwrap());
    let stop = b.fact("stop", boolean, Value::Bool(false));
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
    let note = b.declare_told("ping", &[], Place::Server);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let ping = b.action("ping", &[], &[], |e| {
        e.send(note, 0);
    });
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let quit = b.action("quit", &[], &[], |e| {
        e.exit();
    });
    let idle = b.action("idle", &[], &[], |_| {});
    b.task(
        "w",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(60_000),
        idle,
    );
    b.task(
        "g",
        |e| {
            e.derive(gone);
        },
        TaskSchedule::Change,
        ping,
    );
    b.entry(open, &[&|e| {
        e.fact(stop);
    }]);
    b.entry(quit, &[]);
    b.entry(idle, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    (plan, Ids { seen, name, vip, score, stop, away, gone })
}

fn fact(fact: KnownFact, value: Value, changed: i64, became_true: Option<i64>) -> KnownItem {
    KnownItem::Fact { fact, value, changed: Moment(changed), became_true: became_true.map(Moment) }
}

fn known(items: Vec<KnownItem>) -> EventKind {
    EventKind::Known { items }
}

#[test]
fn known_before_start_is_refused() {
    let (plan, ids) = plan();
    let record = Record::new(&plan, RecordId(4)).unwrap();
    refused(&plan, &record, 1_000, known(vec![fact(KnownFact::Fact(ids.vip), Value::Bool(true), 1_000, Some(1_000))]));
}

#[test]
fn known_items_that_do_not_hold_are_refused() {
    let (plan, ids) = plan();
    let record = start(&plan, 0, 1_000);
    let now = 2_000;
    let number = |n: f64| Value::number(n).unwrap();
    let bad: Vec<Vec<KnownItem>> = vec![
        // A row the plan does not have.
        vec![KnownItem::Resource { resource: ResourceId(9), state: ResourceState::Loading, changed: Moment(now) }],
        vec![fact(KnownFact::Fact(FactId(9)), Value::Bool(true), now, Some(now))],
        // A value that does not fit.
        vec![KnownItem::Resource {
            resource: ids.seen,
            state: ResourceState::Ready(Value::Text("x".into())),
            changed: Moment(now),
        }],
        vec![fact(KnownFact::Fact(ids.score), Value::Bool(true), now, None)],
        vec![fact(KnownFact::Here, number(1.0), now, None)],
        vec![fact(KnownFact::Clear, Value::Text("yes".into()), now, None)],
        // A change later than `now`.
        vec![KnownItem::Resource { resource: ids.name, state: ResourceState::Failed, changed: Moment(now + 1) }],
        vec![fact(KnownFact::Here, Value::Bool(false), now + 1, None)],
        // Moments that do not go together.
        vec![fact(KnownFact::Fact(ids.score), number(3.0), now, Some(now))],
        vec![fact(KnownFact::Fact(ids.vip), Value::Bool(true), now, None)],
        vec![fact(KnownFact::Fact(ids.vip), Value::Bool(true), now, Some(now - 1))],
        vec![fact(KnownFact::Fact(ids.vip), Value::Bool(false), now - 5, Some(now - 4))],
        // Two items for one row.
        vec![
            fact(KnownFact::Fact(ids.vip), Value::Bool(false), now, None),
            fact(KnownFact::Fact(ids.vip), Value::Bool(false), now, None),
        ],
        vec![
            KnownItem::Resource { resource: ids.name, state: ResourceState::Loading, changed: Moment(now) },
            KnownItem::Resource { resource: ids.name, state: ResourceState::Failed, changed: Moment(now) },
        ],
    ];
    for items in bad {
        refused(&plan, &record, now, known(items));
    }
    // One good item among bad ones is refused too: nothing is learned.
    refused(
        &plan,
        &record,
        now,
        known(vec![
            fact(KnownFact::Fact(ids.vip), Value::Bool(true), now, Some(now)),
            fact(KnownFact::Here, number(1.0), now, None),
        ]),
    );
    // An earlier `now` than the last step's.
    refused(&plan, &record, 999, known(vec![fact(KnownFact::Fact(ids.vip), Value::Bool(true), 999, Some(999))]));
    // A wake for a moment the record did not ask for.
    assert_eq!(record.wake(), Some(Moment(61_000)));
    refused(&plan, &record, 60_000, EventKind::Wake);
    // The same items, held together, are learned.
    let learned = deliver(
        &plan,
        &record,
        now,
        known(vec![
            fact(KnownFact::Fact(ids.vip), Value::Bool(true), now, Some(now)),
            fact(KnownFact::Fact(ids.score), number(3.0), now - 10, None),
            fact(KnownFact::Here, Value::Bool(false), now - 20, Some(now - 30)),
        ]),
    )
    .record;
    assert_eq!(learned.known().facts[ids.vip.0 as usize].value, Value::Bool(true));
    assert_eq!(learned.known().facts[ids.score.0 as usize].changed, Some(Moment(now - 10)));
    assert_eq!(learned.known().here.became_true, Some(Moment(now - 30)));
}

/// `count` text resources and nothing else.
fn texts(count: u32) -> Plan {
    let mut b = Builder::new("app", "texts", 1);
    let text = b.text();
    for i in 0..count {
        b.resource(&format!("t{i}"), text, Place::Client, true);
    }
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(open, &[]);
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

/// A text whose value counts `size` units.
fn text_of_size(size: u32) -> Value {
    let value = Value::Text("x".repeat(size as usize - 1));
    assert_eq!(value.measure().unwrap().size, size);
    value
}

#[test]
fn known_fills_to_its_limit_and_no_further() {
    // `here` and `clear` count one each, a loading resource one, a ready
    // one its value's size plus one. Fifteen full texts and a sixteenth
    // that fills what is left, with the seventeenth still loading, land
    // exactly on the limit.
    let plan = texts(17);
    let record = start(&plan, 0, 1_000);
    let full = MAX_VALUE_SIZE + 1;
    let used = 2 + 15 * full + 1;
    let last = MAX_KNOWN_SIZE - used - 1;
    let mut items: Vec<KnownItem> = (0..15)
        .map(|i| KnownItem::Resource {
            resource: ResourceId(i),
            state: ResourceState::Ready(text_of_size(MAX_VALUE_SIZE)),
            changed: Moment(1_000),
        })
        .collect();
    items.push(KnownItem::Resource {
        resource: ResourceId(15),
        state: ResourceState::Ready(text_of_size(last)),
        changed: Moment(1_000),
    });
    let mut past = items.clone();
    let at_limit = deliver(&plan, &record, 1_000, known(items)).record;
    assert!(matches!(at_limit.known().resources[15].state, ResourceState::Ready(_)));
    assert_eq!(at_limit.ended(), None);
    // One unit more, in the same event or a later one, is refused.
    past.push(KnownItem::Resource {
        resource: ResourceId(16),
        state: ResourceState::Ready(text_of_size(1)),
        changed: Moment(1_000),
    });
    refused(&plan, &record, 1_000, known(past));
    refused(
        &plan,
        &at_limit,
        2_000,
        known(vec![KnownItem::Resource {
            resource: ResourceId(16),
            state: ResourceState::Ready(text_of_size(1)),
            changed: Moment(2_000),
        }]),
    );
    // Shrinking one makes room again.
    let shrunk = deliver(
        &plan,
        &at_limit,
        2_000,
        known(vec![
            KnownItem::Resource { resource: ResourceId(0), state: ResourceState::Failed, changed: Moment(2_000) },
            KnownItem::Resource {
                resource: ResourceId(16),
                state: ResourceState::Ready(text_of_size(1)),
                changed: Moment(2_000),
            },
        ]),
    )
    .record;
    assert_eq!(shrunk.known().resources[0].state, ResourceState::Failed);
}

/// With every task due at once, the step fires each once: the most task
/// firings a step runs (`MAX_STEP_ACTIONS` counts one per task), and a
/// later step fires none again, each spent while its `when` holds.
#[test]
fn every_task_fires_once_in_one_step() {
    let mut b = Builder::new("app", "many", 1);
    let note = b.declare_told("ping", &[], Place::Server);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let ping = b.action("ping", &[], &[], |e| {
        e.send(note, 0);
    });
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    for i in 0..MAX_TASKS {
        b.task(&format!("t{i}"), |e| {
            e.boolean(true);
        }, TaskSchedule::Change, ping);
    }
    b.entry(open, &[]);
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();
    let record = start(&plan, 0, 1_000);
    assert_eq!(record.ended(), None);
    assert_eq!(record.sends().len(), MAX_TASKS as usize);
    for i in 0..MAX_TASKS {
        let task = record.task(TaskId(i)).unwrap();
        assert_eq!((task.state, task.fired), (TaskState::Spent, Some(Moment(1_000))));
    }
    assert_eq!(record.wake(), None);
    let later = deliver(&plan, &record, 5_000, known(vec![])).record;
    assert_eq!(later.sends().len(), MAX_TASKS as usize);
}

/// The record's saved form, changed by `change`, does not load.
fn refuses(plan: &Plan, record: &Record, change: impl FnOnce(&mut Saved)) {
    let mut saved = record.save();
    change(&mut saved);
    assert!(Record::load(plan, saved).is_err());
}

#[test]
fn saved_records_whose_clock_known_and_tasks_do_not_go_together_are_refused() {
    let (plan, ids) = plan();
    let w = 0usize;
    let shown = start(&plan, 0, 1_000);
    assert_eq!(shown.tasks()[w].state, TaskState::Armed { at: Moment(1_000), due: None });
    // The task table.
    refuses(&plan, &shown, |s| {
        s.tasks.pop();
    });
    refuses(&plan, &shown, |s| s.tasks.push(TaskRecord::default()));
    let armed = |at: i64, due: Option<i64>| TaskState::Armed {
        at: Moment(at),
        due: due.map(Moment),
    };
    refuses(&plan, &shown, |s| s.tasks[w].state = armed(1_001, None));
    // A due moment only for `after` a moment.
    refuses(&plan, &shown, |s| s.tasks[w].state = armed(1_000, Some(2_000)));
    refuses(&plan, &shown, |s| s.tasks[w].state = TaskState::Spent);
    refuses(&plan, &shown, |s| s.tasks[w].fired = Some(Moment(1_001)));
    // Fired later than the moment it was armed.
    refuses(&plan, &shown, |s| {
        s.tasks[w].state = armed(500, None);
        s.tasks[w].fired = Some(Moment(600));
    });
    // What it knows.
    refuses(&plan, &shown, |s| {
        s.known.facts[ids.score.0 as usize].value = Value::Bool(true);
        s.known.facts[ids.score.0 as usize].changed = Some(Moment(900));
    });
    refuses(&plan, &shown, |s| {
        s.known.resources[ids.name.0 as usize].state = ResourceState::Ready(Value::number(1.0).unwrap());
        s.known.resources[ids.name.0 as usize].changed = Some(Moment(900));
    });
    refuses(&plan, &shown, |s| {
        s.known.resources[ids.name.0 as usize].changed = Some(Moment(1_001));
    });
    // A fact no `known` has given holds its starting value.
    refuses(&plan, &shown, |s| s.known.facts[ids.vip.0 as usize].value = Value::Bool(true));
    refuses(&plan, &shown, |s| s.known.here.became_true = Some(Moment(900)));
    // A ready resource no `known` has given.
    refuses(&plan, &shown, |s| {
        s.known.resources[ids.seen.0 as usize].state = ResourceState::Ready(Value::Moment(5));
    });
    // Stamps: only on derives marked as facts, never after `now`.
    refuses(&plan, &shown, |s| s.stamps[ids.away.0 as usize] = Some(Moment(900)));
    refuses(&plan, &shown, |s| s.stamps[ids.gone.0 as usize] = Some(Moment(1_001)));
    refuses(&plan, &shown, |s| {
        s.stamps.pop();
    });
    // The clock. The wake is not saved: loading works out the one the step
    // asked for, from the rest of the record.
    refuses(&plan, &shown, |s| s.now = None);
    assert_eq!(Record::load(&plan, shown.save()).unwrap().wake(), Some(Moment(61_000)));
    // A task whose `after` has run out and that did not fire at `now`: the
    // step that left it would have fired it.
    refuses(&plan, &shown, |s| s.now = Some(Moment(61_000)));
    refuses(&plan, &shown, |s| {
        s.now = Some(Moment(70_000));
        s.tasks[w].fired = Some(Moment(1_000));
    });
    // An idle task whose `when` holds would have been armed.
    refuses(&plan, &shown, |s| s.tasks[w].state = TaskState::Idle);
    // An exit condition that holds would have ended it.
    refuses(&plan, &shown, |s| {
        s.known.facts[ids.stop.0 as usize] =
            FactKnown { value: Value::Bool(true), changed: Some(Moment(900)), became_true: Some(Moment(900)) };
    });
    // A spent task whose `when` holds is one a step leaves: it loads, asks
    // for no wake, and a step that brings nothing changes nothing.
    let mut spent = shown.save();
    spent.tasks[w] = TaskRecord { state: TaskState::Spent, fired: Some(Moment(1_000)), key: None };
    let spent = Record::load(&plan, spent).unwrap();
    assert_eq!(spent.wake(), None);
    let again = deliver(&plan, &spent, 1_000, known(vec![]));
    assert_eq!(again.record, spent);

    // A true derive marked as a fact has a stamp, and `g` fires on it.
    let gone = deliver(
        &plan,
        &shown,
        12_000,
        known(vec![KnownItem::Resource {
            resource: ids.seen,
            state: ResourceState::Ready(Value::Moment(2_000)),
            changed: Moment(3_000),
        }]),
    )
    .record;
    assert_eq!(gone.derive(ids.gone), Some(&Value::Bool(true)));
    assert_eq!(gone.stamps()[ids.gone.0 as usize], Some(Moment(12_000)));
    assert_eq!(gone.sends().len(), 1);
    refuses(&plan, &gone, |s| s.stamps[ids.gone.0 as usize] = None);

    // An ended record asks for no wake and has no armed task. A start
    // whose action only exits changed nothing, so it ended `unstarted`.
    let ended = start(&plan, 1, 1_000);
    assert_eq!(ended.ended(), Some(Ending::Unstarted));
    assert_eq!(ended.wake(), None);
    refuses(&plan, &ended, |s| s.tasks[w].state = armed(1_000, None));
    // Never started: a clock only when made for a `start` (`Record::make`),
    // which loads as itself, and what it knows at or before that clock.
    let fresh = Record::new(&plan, RecordId(4)).unwrap();
    assert_eq!(fresh.now(), None);
    let made = Record::make(&plan, RecordId(4), fresh.known(), &Held::default(), Moment(0)).unwrap();
    assert_eq!(made.now(), Some(Moment(0)));
    assert_eq!(Record::load(&plan, made.save()), Ok(made.clone()));
    refuses(&plan, &made, |s| s.known.here = FactKnown {
        value: Value::Bool(true),
        changed: Some(Moment(1)),
        became_true: Some(Moment(1)),
    });
}

#[test]
fn a_task_alone_keeps_a_record_open() {
    let (plan, _) = plan();
    // Entry 2 shows nothing and sends nothing: its armed task keeps it open,
    // with only the started note taken from the counter.
    let open = start(&plan, 2, 1_000);
    assert_eq!(open.ended(), None);
    assert_eq!(open.counter(), 1);
    assert!(open.presented().is_empty() && !open.mutations().iter().any(|record| record.pending()));
    // Without the armed task, the same record could not be open.
    refuses(&plan, &open, |s| s.tasks[0].state = TaskState::Idle);
    // When it fires an action that does nothing, nothing keeps it open: it
    // ends.
    let out = deliver(&plan, &open, 61_000, EventKind::Wake).record;
    assert_eq!(out.ended(), Some(Ending::Finished));
    assert_eq!(out.tasks()[0].fired, Some(Moment(61_000)));
    assert_eq!(out.wake(), None);
}

/// `count` text resources sharing one name, and nothing else known.
fn resources_only(count: usize) -> primer_plan::Tables {
    let mut b = Builder::new("app", "resources", 1);
    let text = b.text();
    b.resource("r", text, Place::Client, true);
    let main = b.component("Main");
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(open, &[]);
    let mut tables = b.finish();
    let row = tables.resources[0].clone();
    tables.resources.resize(count, row);
    tables
}

#[test]
fn a_new_record_of_only_resources_fits_the_known_size() {
    // `here` and `clear` count one each, and each loading resource one: the
    // loader holds a plan with no facts to the limit too, so a plan that
    // loads always makes a record that loads.
    let count = MAX_KNOWN_SIZE as usize - 2;
    let plan = Plan::load(resources_only(count), &Provides::nothing()).unwrap();
    let record = Record::new(&plan, RecordId(4)).unwrap();
    assert_eq!(Record::load(&plan, record.save()).as_ref().ok(), Some(&record));
    let started = start(&plan, 0, 1_000);
    assert_eq!(started.known().resources.len(), count);
    assert!(Plan::load(resources_only(count + 1), &Provides::nothing()).is_err());
}
