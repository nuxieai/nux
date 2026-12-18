//! Tasks (machine spec sections 4 and 5): a task arms while its `when`
//! holds, comes due on its schedule, fires its action at most once a step,
//! starts again when its key changes, and stays due while its action waits
//! for the person's phone. Each test builds its plan by hand.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use nux_machine::{
    Held, Effect, Event, EventKind, KnownFact, KnownItem, Moment, Record, RecordId, Saved, Side, StepResult, TaskRecord,
    TaskState, View, ends, offers, step,
};
use primer_plan::limits::{MAX_EFFECTS, MAX_VALUE_SIZE};
use primer_plan::{
    ActionId, Builder, EntryId, FactId, Plan, Presentation, Provides, SlotId, TaskId, TaskSchedule, Value,
};

const VIP: FactId = FactId(0);
const KEY: FactId = FactId(1);
const AT: FactId = FactId(2);
const T: TaskId = TaskId(0);

/// What a test plan's task is.
#[derive(Clone, Copy)]
enum Sched {
    After(i64),
    Moment,
    Every(i64),
    Change,
}

/// A plan with the host facts `vip` (boolean, false), `key` (text, "a") and
/// `at` (`option<moment>`, none); the slot `count`; the actions `nothing`, `bump`
/// (adds one to `count`) and `show` (presents `main`, so it needs a client);
/// one entry, `do nothing`; one task `t`, armed while `vip` holds, on
/// `schedule`, keyed by `key` when `keyed`, running `show` when `shows` and
/// `bump` otherwise; and a task `open`, always armed and due only after a
/// long time, so a record stays open with nothing presented.
struct Built {
    plan: Plan,
    count: SlotId,
}

const LONG: i64 = 1_000_000_000;

fn built(schedule: Sched, keyed: bool, shows: bool) -> Built {
    built_with(schedule, keyed, shows, false)
}

/// [`built`], its task `t` marked her phone's when `phone`.
fn built_with(schedule: Sched, keyed: bool, shows: bool, phone: bool) -> Built {
    let mut b = Builder::new("app", "tasks", 1);
    let number = b.number();
    let boolean = b.boolean();
    let text = b.text();
    let moment = b.moment();
    let maybe = b.optional(moment);
    b.fact("vip", boolean, Value::Bool(false));
    b.fact("key", text, Value::text("a"));
    b.fact("at", maybe, Value::None);
    let count = b.slot("count", number, |e| {
        e.number(0.0);
    });
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let nothing = b.action("nothing", &[], &[], |_| {});
    let bump = b.action("bump", &[], &[count], |e| {
        e.slot(count).number(1.0).add().store(count);
    });
    let show = b.action("show", &[], &[], |e| {
        e.go(main, false);
    });
    b.entry(nothing, &[]);
    let at = |e: &mut primer_plan::Emitter| {
        e.fact(AT);
    };
    let schedule = match schedule {
        Sched::After(ms) => TaskSchedule::After(ms),
        Sched::Moment => TaskSchedule::AfterMoment(&at),
        Sched::Every(ms) => TaskSchedule::Every(ms),
        Sched::Change => TaskSchedule::Change,
    };
    let task = b.task("t", |e| {
        e.fact(VIP);
    }, schedule, if shows { show } else { bump });
    if keyed {
        b.task_key(task, |e| {
            e.fact(KEY);
        });
    }
    if phone {
        b.task_phone(task);
    }
    b.task("open", |e| {
        e.boolean(true);
    }, TaskSchedule::After(LONG), nothing);
    Built {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        count,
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

fn fact(fact: KnownFact, value: Value, now: i64) -> KnownItem {
    let truth = value == Value::Bool(true);
    KnownItem::Fact {
        fact,
        value,
        changed: Moment(now),
        became_true: truth.then_some(Moment(now)),
    }
}

/// A run of one record on one side, stepped by hand.
struct Run<'b> {
    b: &'b Built,
    record: Record,
    side: Side,
    effects: Vec<Effect>,
}

impl<'b> Run<'b> {
    /// Started on `side` at 0.
    fn start(b: &'b Built, side: Side) -> Run<'b> {
        let record = Record::new(&b.plan, RecordId(1)).unwrap();
        let mut run = Run {
            b,
            record,
            side,
            effects: Vec::new(),
        };
        run.step(0, EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        });
        run
    }

    fn step(&mut self, now: i64, kind: EventKind) -> &mut Self {
        let result = deliver(&self.b.plan, &self.record, now, self.side, kind);
        assert!(result.record.ended().is_none(), "ended at {now}: {:?}", result.record.ended());
        self.record = result.record;
        self.effects = result.effects;
        self
    }

    fn known(&mut self, now: i64, items: Vec<KnownItem>) -> &mut Self {
        self.step(now, EventKind::Known { items })
    }

    fn vip(&mut self, now: i64, on: bool) -> &mut Self {
        self.known(now, vec![fact(KnownFact::Fact(VIP), Value::Bool(on), now)])
    }

    fn key(&mut self, now: i64, key: &str) -> &mut Self {
        self.known(now, vec![fact(KnownFact::Fact(KEY), Value::text(key), now)])
    }

    fn at(&mut self, now: i64, at: Option<i64>) -> &mut Self {
        let value = at.map_or(Value::None, |at| Value::some(Value::Moment(at)));
        self.known(now, vec![fact(KnownFact::Fact(AT), value, now)])
    }

    /// A step at `now`: the wake when it is the moment the record asked
    /// for, and otherwise an empty `known`, since a wake for another moment
    /// changes nothing (step 1).
    fn wake(&mut self, now: i64) -> &mut Self {
        if self.wake_at() == Some(now) {
            self.step(now, EventKind::Wake)
        } else {
            self.known(now, Vec::new())
        }
    }

    fn count(&self) -> f64 {
        match self.record.slot(self.b.count) {
            Some(Value::Number(n)) => n.get(),
            other => panic!("count is {other:?}"),
        }
    }

    fn task(&self) -> &TaskRecord {
        self.record.task(T).unwrap()
    }

    fn state(&self) -> TaskState {
        self.task().state
    }

    fn wake_at(&self) -> Option<i64> {
        self.record.wake().map(|m| m.0)
    }
}

fn armed(at: i64) -> TaskState {
    TaskState::Armed {
        at: Moment(at),
        due: None,
    }
}

#[test]
fn a_task_arms_when_its_when_turns_true_and_idles_and_forgets_when_false() {
    let b = built(Sched::After(100), false, false);
    let mut run = Run::start(&b, Side::Client);
    assert_eq!(run.state(), TaskState::Idle);
    assert_eq!(run.wake_at(), Some(LONG), "an idle task asks for no wake");
    run.vip(10, true);
    assert_eq!(run.state(), armed(10));
    assert_eq!(run.wake_at(), Some(110));
    // Idle again, it forgets the moment it armed.
    run.vip(50, false);
    assert_eq!(run.state(), TaskState::Idle);
    run.vip(60, true);
    assert_eq!(run.state(), armed(60));
    run.wake(110);
    assert_eq!(run.count(), 0.0, "armed at 60, it is not due at 110");
    run.wake(160);
    assert_eq!(run.count(), 1.0);
}

#[test]
fn after_is_due_its_length_after_arming_inclusive_and_then_spent_until_when_goes_false() {
    let b = built(Sched::After(100), false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true).wake(109);
    assert_eq!((run.count(), run.state()), (0.0, armed(10)));
    run.wake(110);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
    assert_eq!(run.task().fired, Some(Moment(110)));
    assert_eq!(run.wake_at(), Some(LONG), "a spent task asks for no wake");
    run.wake(500).vip(600, true);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
    run.vip(700, false).vip(710, true).wake(810);
    assert_eq!((run.count(), run.state()), (2.0, TaskState::Spent));
}

#[test]
fn a_late_step_fires_after_once() {
    let b = built(Sched::After(100), false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true).wake(5_000);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
}

#[test]
fn after_a_moment_reads_none_again_each_pass_then_keeps_the_moment() {
    let b = built(Sched::Moment, false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.state(), armed(10), "the moment reads none");
    run.at(20, Some(300));
    assert_eq!(
        run.state(),
        TaskState::Armed {
            at: Moment(10),
            due: Some(Moment(300))
        }
    );
    assert_eq!(run.wake_at(), Some(300));
    // Once read, the moment is kept.
    run.at(30, Some(50));
    assert_eq!(
        run.state(),
        TaskState::Armed {
            at: Moment(10),
            due: Some(Moment(300))
        }
    );
    run.wake(299);
    assert_eq!(run.count(), 0.0);
    run.wake(300);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
    // Armed again, it reads the moment again: 50, already come.
    run.vip(400, false).vip(410, true);
    assert_eq!((run.count(), run.state()), (2.0, TaskState::Spent));
}

#[test]
fn every_fires_on_its_beats_keeps_its_phase_and_counts_missed_beats_as_one() {
    let b = built(Sched::Every(100), false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.wake_at(), Some(110));
    run.wake(110);
    assert_eq!((run.count(), run.state()), (1.0, armed(10)));
    assert_eq!(run.wake_at(), Some(210));
    // Late: the beats at 210 to 510 are one firing, and the phase stays.
    run.wake(555);
    assert_eq!((run.count(), run.state()), (2.0, armed(10)));
    assert_eq!(run.wake_at(), Some(610));
    run.wake(610);
    assert_eq!(run.count(), 3.0);
    assert_eq!(run.wake_at(), Some(710));
}

#[test]
fn change_fires_in_the_step_when_turns_true_and_is_spent_until_it_goes_false() {
    let b = built(Sched::Change, false, false);
    let mut run = Run::start(&b, Side::Client);
    assert_eq!(run.count(), 0.0);
    run.vip(10, true);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
    run.wake(5_000).vip(5_010, true);
    assert_eq!(run.count(), 1.0);
    run.vip(6_000, false).vip(6_010, true);
    assert_eq!(run.count(), 2.0);
}

#[test]
fn change_counts_the_records_first_step() {
    // `vip` true in what the start knows: the start's step is the edge.
    let b = built(Sched::Change, false, false);
    let mut known = nux_machine::Known::start(b.plan.tables()).unwrap();
    known.learn(fact(KnownFact::Fact(VIP), Value::Bool(true), 0));
    let record = Record::make(&b.plan, RecordId(1), &known, &Held::default(), Moment(0)).unwrap();
    let started = deliver(&b.plan, &record, 0, Side::Client, EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    assert_eq!(started.record.slot(b.count), Some(&Value::number(1.0).unwrap()));
    assert_eq!(started.record.task(T).unwrap().state, TaskState::Spent);
}

#[test]
fn a_key_change_restarts_each_timer_without_firing_and_fires_change_again() {
    // After: restarted from the change, a full length.
    let b = built(Sched::After(100), true, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.task().key, Some(Value::text("a")));
    run.key(50, "b");
    assert_eq!((run.count(), run.state()), (0.0, armed(50)));
    assert_eq!(run.task().key, Some(Value::text("b")));
    run.wake(110);
    assert_eq!(run.count(), 0.0);
    run.wake(150);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
    // A spent task's key changing arms it again.
    run.key(200, "c");
    assert_eq!((run.count(), run.state()), (1.0, armed(200)));
    run.wake(300);
    assert_eq!(run.count(), 2.0);

    // Every: the phase restarts from the change.
    let b = built(Sched::Every(100), true, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true).wake(110);
    assert_eq!(run.count(), 1.0);
    run.key(150, "b");
    assert_eq!((run.count(), run.state()), (1.0, armed(150)));
    assert_eq!(run.wake_at(), Some(250));
    run.wake(250);
    assert_eq!(run.count(), 2.0);

    // A moment: read again at the change.
    let b = built(Sched::Moment, true, false);
    let mut run = Run::start(&b, Side::Client);
    run.at(5, Some(300)).vip(10, true);
    assert_eq!(run.wake_at(), Some(300));
    run.at(20, Some(400)).key(30, "b");
    assert_eq!(
        (run.count(), run.state()),
        (
            0.0,
            TaskState::Armed {
                at: Moment(30),
                due: Some(Moment(400))
            }
        )
    );
    run.wake(400);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));

    // Change: fires again on the change, and the same key fires nothing.
    let b = built(Sched::Change, true, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.count(), 1.0);
    run.key(20, "a");
    assert_eq!(run.count(), 1.0, "the same value is no change");
    run.key(30, "b");
    assert_eq!((run.count(), run.state()), (2.0, TaskState::Spent));
}

#[test]
fn a_task_never_fires_twice_at_one_moment() {
    let b = built(Sched::Change, false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.count(), 1.0);
    // False and true again in later steps at the same moment: armed, not
    // fired, until a later moment.
    run.vip(10, false).vip(10, true);
    assert_eq!((run.count(), run.state()), (1.0, armed(10)));
    run.vip(11, true);
    assert_eq!((run.count(), run.state()), (2.0, TaskState::Spent));
}

#[test]
fn a_task_whose_when_goes_false_and_true_in_its_step_fires_once_and_is_armed_again() {
    // `a` (when `on`) turns `on` off; `b` (when not `on`) turns it on: in
    // one step `a` fires, goes idle and is true again.
    let mut b = Builder::new("app", "again", 1);
    let number = b.number();
    let boolean = b.boolean();
    let on = b.slot("on", boolean, |e| {
        e.boolean(true);
    });
    let count = b.slot("count", number, |e| {
        e.number(0.0);
    });
    let nothing = b.action("nothing", &[], &[], |_| {});
    let off = b.action("off", &[], &[on, count], |e| {
        e.boolean(false).store(on);
        e.slot(count).number(1.0).add().store(count);
    });
    let back = b.action("back", &[], &[on], |e| {
        e.boolean(true).store(on);
    });
    b.entry(nothing, &[]);
    b.task("a", |e| {
        e.slot(on);
    }, TaskSchedule::Change, off);
    b.task("b", |e| {
        e.slot(on).not();
    }, TaskSchedule::Change, back);
    let built = Built {
        plan: Plan::load(b.finish(), &Provides::nothing()).unwrap(),
        count,
    };
    let mut run = Run::start(&built, Side::Client);
    assert_eq!(run.count(), 1.0, "once in the step");
    assert_eq!(run.state(), armed(0), "armed again at the step's end");
    assert_eq!(run.task().fired, Some(Moment(0)));
    run.known(5, vec![]);
    assert_eq!(run.count(), 2.0);
    assert_eq!(run.state(), armed(5));
}

#[test]
fn an_action_that_needs_a_client_stays_due_until_it_can_run_or_when_goes_false() {
    let b = built(Sched::Change, false, true);
    // On a client where she is not here: due, with no wake of its own.
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.state(), TaskState::Due { at: Moment(10) });
    assert!(run.record.presented().is_empty());
    assert_eq!(run.wake_at(), Some(LONG));
    assert!(!ends(&run.record), "a due task keeps the Client Experience open");
    // She is here and clear: it runs in the first step that can.
    run.known(20, vec![fact(KnownFact::Here, Value::Bool(true), 20), fact(KnownFact::Clear, Value::Bool(true), 20)]);
    assert_eq!(run.state(), TaskState::Spent);
    assert_eq!(run.record.presented().len(), 1);
    assert_eq!(run.task().fired, Some(Moment(20)));

    // Dropped when `when` goes false.
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.state(), TaskState::Due { at: Moment(10) });
    run.vip(15, false);
    assert_eq!(run.state(), TaskState::Idle);
    run.known(20, vec![fact(KnownFact::Here, Value::Bool(true), 20), fact(KnownFact::Clear, Value::Bool(true), 20)]);
    assert!(run.record.presented().is_empty());
}

#[test]
fn a_server_holding_a_due_task_offers_the_record() {
    let b = built(Sched::Change, false, true);
    let mut run = Run::start(&b, Side::Server);
    assert!(!offers(&run.record));
    run.vip(10, true);
    assert_eq!(run.state(), TaskState::Due { at: Moment(10) });
    assert!(offers(&run.record));
    assert_eq!(run.effects.last(), Some(&Effect::HandOver));
    // An action that runs anywhere runs on the server.
    let b = built(Sched::Change, false, false);
    let mut run = Run::start(&b, Side::Server);
    run.vip(10, true);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
    assert!(!offers(&run.record));
}

/// A task marked her phone's is not looked at on the server: idle with its
/// `when` true it stays idle, runs nothing, asks for no wake and does not
/// make the server offer the record, and one armed on a client goes
/// idle there. On a client it runs as any task. A spent one is the next
/// test's.
#[test]
fn the_server_never_arms_a_task_marked_her_phones() {
    // Its action needs a client: unmarked, the server would hand over.
    let b = built_with(Sched::Change, false, true, true);
    let mut run = Run::start(&b, Side::Server);
    run.vip(10, true);
    assert_eq!(run.state(), TaskState::Idle);
    assert!(!offers(&run.record));
    assert!(!run.effects.contains(&Effect::HandOver), "{:?}", run.effects);
    // Its action runs anywhere: unmarked, the server would run it.
    for sched in [Sched::Change, Sched::After(100), Sched::Every(100)] {
        let b = built_with(sched, true, false, true);
        let mut run = Run::start(&b, Side::Server);
        run.vip(10, true).wake(110).wake(5_000);
        assert_eq!((run.count(), run.state(), run.task().key.clone()), (0.0, TaskState::Idle, None));
        assert_eq!(run.wake_at(), Some(LONG), "it asks for no wake of its own");
    }
    // On a client it runs.
    let b = built_with(Sched::Change, false, false, true);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
    let b = built_with(Sched::After(100), false, false, true);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!((run.state(), run.wake_at()), (armed(10), Some(110)));
    // Armed on a client, it goes idle in the first step on the server,
    // and its timer is gone with it.
    run.side = Side::Server;
    run.known(20, vec![]);
    assert_eq!((run.state(), run.wake_at()), (TaskState::Idle, Some(LONG)));
    run.wake(110);
    assert_eq!(run.count(), 0.0);
}

/// A `change` task marked her phone's runs once for each time its `when`
/// comes true on her phone. Spent there, the server leaves it spent with
/// its key while it is told she is here, so the record coming back with
/// its `when` still true does not run it again; told she has left, its
/// `when` is false (it holds only while she is here, the checker's
/// `task.here`), so it goes idle and runs again when she is back. A record
/// the server returns loads as itself.
#[test]
fn a_spent_task_marked_her_phones_runs_once_for_each_time_its_when_comes_true() {
    let here = |on: bool, now: i64| vec![fact(KnownFact::Here, Value::Bool(on), now)];
    for keyed in [false, true] {
        let b = built_with(Sched::Change, keyed, false, true);
        let loads = |run: &Run<'_>| assert!(Record::load(&b.plan, run.record.save()).is_ok(), "the server's record loads as itself");
        let mut run = Run::start(&b, Side::Client);
        run.known(5, here(true, 5)).vip(10, true);
        assert_eq!((run.count(), run.state()), (1.0, TaskState::Spent));
        let key = run.task().key.clone();
        // She stays: spent on the server and back on her phone.
        run.side = Side::Server;
        run.known(20, vec![]);
        assert_eq!((run.count(), run.state(), run.task().key.clone()), (1.0, TaskState::Spent, key.clone()));
        loads(&run);
        run.side = Side::Client;
        run.known(30, vec![]);
        assert_eq!((run.count(), run.state(), run.task().key.clone()), (1.0, TaskState::Spent, key.clone()), "keyed {keyed}");
        // Its `when` going false and true again on her phone runs it again.
        run.vip(40, false).vip(50, true);
        assert_eq!(run.count(), 2.0);
        // She leaves while the server holds the record, and comes back.
        run.side = Side::Server;
        run.known(60, here(false, 60));
        assert_eq!((run.count(), run.state(), run.task().key.clone()), (2.0, TaskState::Idle, None));
        loads(&run);
        run.known(70, here(true, 70));
        assert_eq!((run.count(), run.state()), (2.0, TaskState::Idle), "the server never arms it");
        loads(&run);
        run.side = Side::Client;
        run.known(80, vec![]);
        assert_eq!((run.count(), run.state(), run.task().key.clone()), (3.0, TaskState::Spent, key), "keyed {keyed}");
    }
}

#[test]
fn the_wake_is_the_earliest_armed_tasks_due_moment() {
    let b = built(Sched::After(100), false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.wake_at(), Some(110));
    let b = built(Sched::After(LONG * 2), false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true);
    assert_eq!(run.wake_at(), Some(LONG), "the task `open` comes due first");
}

/// A record with task `t` armed at 10, its key `a`, at 20.
fn saved_armed() -> (Built, Saved) {
    let b = built(Sched::After(100), true, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true).known(20, vec![]);
    let saved = run.record.save();
    (b, saved)
}

#[test]
fn a_saved_task_loads_only_as_a_step_could_leave_it() {
    let (b, saved) = saved_armed();
    assert_eq!(saved.tasks[0].state, armed(10));
    assert!(Record::load(&b.plan, saved.clone()).is_ok());
    let refused = |change: &dyn Fn(&mut Saved)| {
        let mut bad = saved.clone();
        change(&mut bad);
        assert!(Record::load(&b.plan, bad.clone()).is_err(), "{:?}", bad.tasks);
    };
    // One per row.
    refused(&|s| s.tasks.clear());
    refused(&|s| s.tasks.push(TaskRecord::default()));
    // Armed after `now`, or fired after it.
    refused(&|s| s.tasks[0].state = armed(30));
    refused(&|s| s.tasks[0].fired = Some(Moment(25)));
    // Armed, it keeps its key; idle, none.
    refused(&|s| s.tasks[0].key = None);
    refused(&|s| {
        s.tasks[0].state = TaskState::Idle;
    });
    // A key of a kind no key holds.
    refused(&|s| s.tasks[0].key = Some(Value::None));
    // A key other than what it reads: a pass would start it again.
    refused(&|s| s.tasks[0].key = Some(Value::text("b")));
    // A due moment only for a moment.
    refused(&|s| {
        s.tasks[0].state = TaskState::Armed {
            at: Moment(10),
            due: Some(Moment(15)),
        }
    });
    // Come and not fired: the step would have fired it.
    refused(&|s| s.tasks[0].state = armed(-90));
    // Spent with no firing; due with an action that runs anywhere.
    refused(&|s| s.tasks[0].state = TaskState::Spent);
    refused(&|s| s.tasks[0].state = TaskState::Due { at: Moment(10) });
    // Armed with `when` false.
    refused(&|s| s.known.facts[VIP.0 as usize].value = Value::Bool(false));
}

#[test]
fn a_spent_every_task_or_a_record_not_started_with_a_task_fired_is_refused() {
    let b = built(Sched::Every(100), false, false);
    let mut run = Run::start(&b, Side::Client);
    run.vip(10, true).wake(110);
    let saved = run.record.save();
    assert!(Record::load(&b.plan, saved.clone()).is_ok());
    let mut spent = saved.clone();
    spent.tasks[0].state = TaskState::Spent;
    assert!(Record::load(&b.plan, spent).is_err());
    let fresh = Record::new(&b.plan, RecordId(1)).unwrap().save();
    let mut fired = fresh.clone();
    fired.tasks[0].fired = Some(Moment(0));
    assert!(Record::load(&b.plan, fresh).is_ok());
    assert!(Record::load(&b.plan, fired).is_err());
    let _ = ActionId(0);
}

/// One client step in which N = 25 tasks each write a `MAX_VALUE_SIZE`
/// (65,536-unit) text to the same saved slot.
///
/// Hand-worked charges (`S = MAX_VALUE_SIZE = 65,536`, `MAX_STEPS = 4,194,304`,
/// `big` starts at a 65,536-unit text `"0"...`, `write_a` stores `"a"...`,
/// `write_final` stores `"z"...`, 0 derives, 0 exits):
/// - One transaction without the saved-slot old-value charge:
///   - `HeldStores::new` (1 declared write): 1
///   - `evaluate`: 4 instructions (`Text`, `StoreSlot`, `None`, `Return`) + `S`
///     (copy text constant) = `S + 4 = 65,540`
///   - commit type check and outcome copy (`spend_value`): `S = 65,536`
///   - base cost per write = `2 * S + 5 = 131,077`
/// - What #9820 added per committed write to a saved slot on a client:
///   - `old_size + 1 = S + 1 = 65,537`, making one write `3 * S + 6 = 196,614`.
/// - Across N = 25 writes in one `wake` step (26 tasks including `keep_open`,
///   about 2,700 units of task-pass overhead across 26 passes):
///   - With this fix (old-value comparison charged once, at the first committed
///     write): `196,614 + 24 * 131,077 = 3,342,462` plus ~2,700 overhead
///     (~3,345,200 <= 4,194,304), leaving ~849,000 units.
///   - Before #9820 (eager `take_saved` once at step start for `2 * S + 1 =
///     131,073`, then 25 writes at `131,077`): `3,407,998` plus ~2,700 overhead
///     (~3,410,700 <= 4,194,304), so this step ran before #9820.
///   - Without this fix (charging `old_size + 1` on every write): 21 writes
///     spend `21 * 196,614 = 4,128,894`, leaving ~63,000 units, so the 22nd
///     write trips `StepLimit` and faults with `ActionCheck` (25 writes would
///     need `25 * 196,614 = 4,915,350 > 4,194,304`).
///
/// Oracle: a saved slot's `save` comparison is charged once per step, at its
/// first committed write; `MAX_STEPS` arithmetic; and the pre-#9820 step budget.
#[test]
fn many_large_writes_to_one_saved_slot_in_one_step_charge_its_old_value_once() {
    const WRITES: usize = 25;
    let init_text = "0".repeat(MAX_VALUE_SIZE as usize - 1);
    let mid_text = "a".repeat(MAX_VALUE_SIZE as usize - 1);
    let final_text = "z".repeat(MAX_VALUE_SIZE as usize - 1);
    assert_eq!(Value::text(init_text.clone()).size(), Some(MAX_VALUE_SIZE));
    assert_eq!(Value::text(mid_text.clone()).size(), Some(MAX_VALUE_SIZE));
    assert_eq!(Value::text(final_text.clone()).size(), Some(MAX_VALUE_SIZE));

    let mut b = Builder::new("app", "many-saved-writes", 1);
    let text = b.text();
    let big = b.slot("big", text, |e| {
        e.text(&init_text);
    });
    b.slot_saved(big);
    let idle = b.action("idle", &[], &[], |_| {});
    let write_a = b.action("write_a", &[], &[big], |e| {
        e.text(&mid_text).store(big);
    });
    let write_final = b.action("write_final", &[], &[big], |e| {
        e.text(&final_text).store(big);
    });
    b.entry(idle, &[]);
    for i in 0..WRITES {
        let action = if i + 1 == WRITES { write_final } else { write_a };
        b.task(
            &format!("w{i}"),
            |e| {
                e.boolean(true);
            },
            TaskSchedule::After(10),
            action,
        );
    }
    b.task(
        "keep_open",
        |e| {
            e.boolean(true);
        },
        TaskSchedule::After(LONG),
        idle,
    );
    let plan = Plan::load(b.finish(), &Provides::nothing()).unwrap();

    let record = Record::new(&plan, RecordId(1)).unwrap();
    let started = deliver(
        &plan,
        &record,
        0,
        Side::Client,
        EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        },
    );
    assert!(started.record.ended().is_none(), "start ended: {:?}", started.record.ended());

    let woke = deliver(&plan, &started.record, 10, Side::Client, EventKind::Wake);
    assert!(
        woke.record.ended().is_none(),
        "step should not fault when writing one saved slot {WRITES} times: {:?}",
        woke.record.ended()
    );
    assert_eq!(
        woke.record.save().slots[big.0 as usize],
        Value::text(final_text.clone()),
        "slot holds the last task's value"
    );
    let saves: Vec<&Vec<(SlotId, Value)>> = woke
        .effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Save { slots, .. } => Some(slots),
            _ => None,
        })
        .collect();
    assert_eq!(saves.len(), 1, "exactly one save effect: {:?}", woke.effects);
    assert_eq!(
        *saves[0],
        vec![(big, Value::text(final_text))],
        "save lists the slot once with its final value"
    );
}
