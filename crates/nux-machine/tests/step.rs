//! The step's rules: step 1's check, `closed`, `go` with `replace` and
//! `back`, exit, a fault, a record checked against its plan, and `save`.
#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]

use nux_machine::{
    Heard, Effect, Ending, Event, EventKind, FaultCode, Instance, Moment, NoteKind, Presented, Record, RecordId, Side,
    Saved, StepResult, View, step,
};
use primer_plan::limits::{MAX_COUNTER, MAX_EFFECTS, MAX_OPEN_COUNTER, MAX_PRESENTED, MAX_STATE_SIZE, MAX_STEP_NUMBERS};
use primer_plan::{
    Builder, Emitter, EntryId, ExternId, HandlerId, Mode, MutationId, Place, Plan, PlanName, Presentation, Provides,
    RouteId, SlotId, TaskSchedule, Value,
};

fn load(b: Builder) -> Plan {
    Plan::load(b.finish(), &Provides::nothing()).unwrap()
}

/// A plan, a record and a clock, stepped by hand.
struct Run {
    plan: Plan,
    record: Record,
    /// The view the last step returned, handed to the next.
    view: View,
    now: i64,
}

/// A client's view follows the record's stack, instance for instance.
fn follows(view: &View, record: &Record) {
    let instances: Vec<Instance> = view.instances.iter().map(|v| v.instance).collect();
    let presented: Vec<Instance> = record.presented().iter().map(|p| p.instance).collect();
    assert_eq!(instances, presented);
}

impl Run {
    fn new(plan: Plan) -> Run {
        let record = Record::new(&plan, RecordId(9)).unwrap();
        Run {
            plan,
            record,
            view: View::default(),
            now: 1_000,
        }
    }

    fn event(&self, kind: EventKind) -> Event {
        Event {
            now: Moment(self.now),
            side: Side::Client,
            plan: self.plan.name(),
            generation: self.record.generation(),
            kind,
        }
    }

    fn step_event(&mut self, event: Event) -> Vec<Effect> {
        self.now += 1_000;
        let StepResult { record, view, effects } = step(&self.plan, self.record.clone(), self.view.clone(), event);
        follows(&view, &record);
        self.record = record;
        self.view = view;
        effects
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = self.event(kind);
        self.step_event(event)
    }

    fn start(&mut self) -> Vec<Effect> {
        self.deliver(EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        })
    }

    /// `scene` for `handler` on the top instance.
    fn press(&mut self, handler: HandlerId) -> Vec<Effect> {
        let instance = self.top();
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values: vec![],
        })
    }

    fn top(&self) -> Instance {
        self.record.presented().last().unwrap().instance
    }

    fn routes(&self) -> Vec<RouteId> {
        self.record.presented().iter().map(|p| p.route).collect()
    }

    /// Deliver an event that step 1 must refuse: the record and view come
    /// back exactly as they went in, with no effects.
    fn refused(&self, event: Event) {
        let before = self.record.clone();
        let result = step(&self.plan, self.record.clone(), self.view.clone(), event);
        assert_eq!(result.record, before);
        assert_eq!(result.view, self.view);
        assert!(result.effects.is_empty(), "{:?}", result.effects);
    }
}

fn kinds(effects: &[Effect]) -> Vec<&'static str> {
    effects
        .iter()
        .map(|effect| match effect {
            Effect::Note { kind, .. } => match kind {
                NoteKind::Started => "note started",
                NoteKind::Shown => "note shown",
                NoteKind::Ended => "note ended",
            },
            other => other.name(),
        })
        .collect()
}

/// Three push routes on three components. The entry presents `a` then `b`.
/// `b`'s component has `swap` (go to `c` in place of the top) and `back`.
struct Three {
    plan: Plan,
    a: RouteId,
    b: RouteId,
    c: RouteId,
    swap: HandlerId,
    back: HandlerId,
    stray: HandlerId,
}

fn three() -> Three {
    let mut b = Builder::new("app", "three", 1);
    let ca = b.component("A");
    let cb = b.component("B");
    let cc = b.component("C");
    let a = b.route("a", ca, Presentation::Push);
    let route_b = b.route("b", cb, Presentation::Push);
    let c = b.route("c", cc, Presentation::Sheet);
    let open = b.action("open", &[], &[], |e| {
        e.go(a, false).go(route_b, false);
    });
    let to_c = b.action("to_c", &[], &[], |e| {
        e.go(c, true);
    });
    let leave = b.action("leave", &[], &[], |e| {
        e.back();
    });
    let swap = b.handler(cb, "swap", &[], to_c, &[]);
    let back = b.handler(cc, "back", &[], leave, &[]);
    let stray = b.handler(ca, "back", &[], leave, &[]);
    b.entry(open, &[]);
    Three {
        plan: load(b),
        a,
        b: route_b,
        c,
        swap,
        back,
        stray,
    }
}

#[test]
fn closed_removes_the_instance_and_everything_above_it_top_first() {
    let t = three();
    let mut run = Run::new(t.plan);
    // A record that has not ended ends every step asking for its next wake.
    assert_eq!(
        kinds(&run.start()),
        ["note started", "present", "note shown", "present", "note shown", "wake_at"]
    );
    assert_eq!(run.routes(), [t.a, t.b]);
    let lower = run.record.presented()[0].instance;
    let upper = run.record.presented()[1].instance;

    let effects = run.deliver(EventKind::Closed { instance: lower });
    assert_eq!(effects[0], Effect::Pop { instance: upper });
    assert_eq!(effects[1], Effect::Pop { instance: lower });
    assert_eq!(kinds(&effects), ["pop", "pop", "note ended", "end"]);
    assert_eq!(effects[3], Effect::End { reason: Ending::Finished });
    assert!(run.record.presented().is_empty());
    assert_eq!(run.record.ended(), Some(Ending::Finished));
}

#[test]
fn go_with_replace_swaps_the_top_and_back_leaves_one() {
    let t = three();
    let mut run = Run::new(t.plan);
    run.start();
    let b_instance = run.top();

    let effects = run.press(t.swap);
    let c_instance = run.top();
    assert_eq!(
        effects,
        vec![
            Effect::Pop { instance: b_instance },
            Effect::Present {
                route: t.c,
                instance: c_instance,
                presentation: Presentation::Sheet,
            },
            effects[2].clone(),
            Effect::WakeAt { at: None },
        ]
    );
    assert_eq!(kinds(&effects[2..]), ["note shown", "wake_at"]);
    assert_eq!(run.routes(), [t.a, t.c]);
    assert!(c_instance > b_instance);

    let effects = run.press(t.back);
    assert_eq!(effects, vec![Effect::Pop { instance: c_instance }, Effect::WakeAt { at: None }]);
    assert_eq!(run.routes(), [t.a]);
    assert_eq!(run.record.ended(), None);
}

#[test]
fn late_and_repeated_events_change_nothing() {
    let t = three();
    let mut run = Run::new(t.plan);
    run.start();
    run.press(t.swap);
    let gone = run.top();
    run.press(t.back);
    let a = run.top();

    // A `scene` for an instance no longer presented.
    run.refused(run.event(EventKind::Scene {
        instance: gone,
        path: vec![],
        heard: Heard::Handler(t.back),
        values: vec![],
    }));
    // A `closed` for it.
    run.refused(run.event(EventKind::Closed { instance: gone }));
    // A second `start`.
    run.refused(run.event(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    }));
    // A handler that belongs to another component than the instance's.
    run.refused(run.event(EventKind::Scene {
        instance: a,
        path: vec![],
        heard: Heard::Handler(t.swap),
        values: vec![],
    }));
    // A handler that does not exist, and values the handler's event does not
    // carry.
    run.refused(run.event(EventKind::Scene {
        instance: a,
        path: vec![],
        heard: Heard::Handler(HandlerId(99)),
        values: vec![],
    }));
    run.refused(run.event(EventKind::Scene {
        instance: a,
        path: vec![],
        heard: Heard::Handler(t.stray),
        values: vec![Value::Bool(true)],
    }));
    // The wrong generation.
    let mut event = run.event(EventKind::Closed { instance: a });
    event.generation += 1;
    run.refused(event);
    // Another plan's name.
    let mut event = run.event(EventKind::Closed { instance: a });
    event.plan = PlanName(run.plan.name().0 ^ 1);
    run.refused(event);

    // Any event after the record ended.
    run.deliver(EventKind::Closed { instance: a });
    assert_eq!(run.record.ended(), Some(Ending::Finished));
    run.refused(run.event(EventKind::Closed { instance: a }));
    run.refused(run.event(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    }));
}

#[test]
fn a_start_for_an_entry_that_does_not_exist_or_with_the_wrong_fields_changes_nothing() {
    let t = three();
    let run = Run::new(t.plan);
    run.refused(run.event(EventKind::Start {
        entry: EntryId(5),
        fields: vec![],
    }));
    run.refused(run.event(EventKind::Start {
        entry: EntryId(0),
        fields: vec![Value::Bool(true)],
    }));
    // Nothing is presented yet, so no `scene` or `closed` can be for it.
    run.refused(run.event(EventKind::Closed { instance: Instance(0) }));
}

/// A slot `done`, an exit condition over it, and a component with `finish`
/// (sets `done` and asks for `go(other)`) and `leave` (asks for `exit`).
struct Exiting {
    plan: Plan,
    finish: HandlerId,
    leave: HandlerId,
    other: RouteId,
    done: SlotId,
}

fn exiting() -> Exiting {
    exiting_by(None)
}

/// `exiting`, whose exit also holds from `deadline` on when there is one.
fn exiting_by(deadline: Option<i64>) -> Exiting {
    let mut b = Builder::new("app", "exiting", 1);
    let boolean = b.boolean();
    let done = b.slot("done", boolean, |e| {
        e.boolean(false);
    });
    let main = b.component("Main");
    let first = b.route("first", main, Presentation::Push);
    let other = b.route("other", main, Presentation::Cover);
    let open = b.action("open", &[], &[], |e| {
        e.go(first, false);
    });
    let finish = b.action("finish", &[], &[done], |e| {
        e.boolean(true).store(done);
        e.go(other, false);
    });
    let leave = b.action("leave", &[], &[], |e| {
        e.exit();
    });
    let finish = b.handler(main, "finish", &[], finish, &[]);
    let leave = b.handler(main, "leave", &[], leave, &[]);
    b.entry(open, &[&|e| match deadline {
        None => {
            e.slot(done);
        }
        Some(deadline) => {
            e.or(
                |e| {
                    e.slot(done);
                },
                |e| {
                    e.now().moment(deadline).greater_or_equal();
                },
            );
        }
    }]);
    Exiting {
        plan: load(b),
        finish,
        leave,
        other,
        done,
    }
}

#[test]
fn an_exit_condition_that_holds_closes_everything_after_the_requests() {
    let x = exiting();
    let mut run = Run::new(x.plan);
    run.start();
    let effects = run.press(x.finish);
    // The `present` it asked for stays, then everything is closed.
    assert_eq!(kinds(&effects), ["present", "note shown", "dismiss", "note ended", "end"]);
    assert!(matches!(effects[0], Effect::Present { route, .. } if route == x.other));
    assert_eq!(effects[2], Effect::Dismiss { reason: None });
    assert_eq!(effects[4], Effect::End { reason: Ending::Exited });
    assert_eq!(run.record.slot(x.done), Some(&Value::Bool(true)));
    assert!(run.record.presented().is_empty());
    assert_eq!(run.record.ended(), Some(Ending::Exited));
}

#[test]
fn an_actions_own_exit_ends_the_record_the_same_way() {
    let x = exiting();
    let mut run = Run::new(x.plan);
    run.start();
    let effects = run.press(x.leave);
    assert_eq!(kinds(&effects), ["dismiss", "note ended", "end"]);
    assert_eq!(effects[2], Effect::End { reason: Ending::Exited });
    assert_eq!(run.record.slot(x.done), Some(&Value::Bool(false)));
}

#[test]
fn a_tripped_check_lands_nothing_dismisses_everything_and_ends_in_a_fault() {
    let mut b = Builder::new("app", "fault", 1);
    let num = b.number();
    let n = b.slot("n", num, |e| {
        e.number(0.0);
    });
    let m = b.slot("m", num, |e| {
        e.number(0.0);
    });
    let main = b.component("Main");
    let only = b.route("only", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(only, false);
    });
    let boom = b.action("boom", &[], &[n, m], |e| {
        e.number(5.0).store(n);
        e.go(only, false);
        e.none().unwrap().store(m);
    });
    let boom = b.handler(main, "boom", &[], boom, &[]);
    b.entry(open, &[]);
    let mut run = Run::new(load(b));
    run.start();

    let effects = run.press(boom);
    assert_eq!(kinds(&effects), ["dismiss", "note ended", "end"]);
    assert_eq!(effects[0], Effect::Dismiss { reason: None });
    assert_eq!(
        effects[2],
        Effect::End {
            reason: Ending::Fault(FaultCode::ActionCheck)
        }
    );
    assert_eq!(run.record.slot(n), Some(&Value::number(0.0).unwrap()));
    assert!(run.record.presented().is_empty());
    assert_eq!(run.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
}

/// A plan whose one entry's `do` is `body`, over the slot `n` (starting
/// at 0), the route `main` and the told send `seen(v: number)`.
fn starting(body: impl Fn(&mut Emitter, SlotId, RouteId, ExternId)) -> Plan {
    let mut b = Builder::new("app", "starting", 1);
    b.needs_server(true);
    let number = b.number();
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    let seen = b.declare_told("seen", &[("v", number)], Place::Server);
    let component = b.component("Main");
    let main = b.route("main", component, Presentation::Push);
    let does = b.action("does", &[], &[n], |e| body(e, n, main, seen));
    b.entry(does, &[]);
    load(b)
}

/// The note numbers among `effects`.
fn note_ids(effects: &[Effect]) -> Vec<u64> {
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Note { id, .. } => Some(id.counter),
            _ => None,
        })
        .collect()
}

/// Rule 1: a start whose step changed nothing did not happen. It ends
/// `unstarted`, its one effect that ending, with no note. A write of a
/// slot's starting value changes nothing, and nor does a screen presented
/// and dismissed in the same step.
#[test]
fn a_start_that_changes_nothing_ends_unstarted_with_no_note() {
    let cases: [(&str, Plan); 3] = [
        ("does nothing", starting(|_, _, _, _| {})),
        ("writes a slot its starting value", starting(|e, n, _, _| {
            e.number(0.0).store(n);
        })),
        ("presents and dismisses", starting(|e, _, main, _| {
            e.go(main, false);
            e.dismiss_with(None);
        })),
    ];
    for (what, plan) in cases {
        let mut run = Run::new(plan);
        let effects = run.start();
        assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }], "{what}");
        assert_eq!(run.record.ended(), Some(Ending::Unstarted), "{what}");
        assert_eq!(Record::load(&run.plan, run.record.save()).as_ref(), Ok(&run.record), "{what}");
    }
}

/// A plan whose one slot `n` (0) is saved as the person goes, and whose
/// one entry's action does `body`.
fn saving_n(body: impl Fn(&mut Emitter, SlotId)) -> Plan {
    let mut b = Builder::new("app", "saving n", 1);
    b.needs_server(true);
    let number = b.number();
    let n = b.slot("n", number, |e| {
        e.number(0.0);
    });
    b.slot_saved(n);
    let does = b.action("does", &[], &[n], |e| body(e, n));
    b.entry(does, &[]);
    load(b)
}

/// Rule 1 with a saved slot, on a client: a record that has not started
/// holds the values it was made with, its starting values, so a start
/// whose step leaves the saved slot there did not happen and saves
/// nothing, its one effect its end; one that writes it another value has
/// started and saves it. A record that has not started whose saved slot
/// holds anything but its starting value does not load.
#[test]
fn a_start_that_did_not_happen_saves_nothing_and_an_unstarted_record_holds_its_starting_values() {
    let cases: [(&str, Plan); 2] = [
        ("does nothing", saving_n(|_, _| {})),
        ("writes the saved slot its starting value", saving_n(|e, n| {
            e.number(0.0).store(n);
        })),
    ];
    for (what, plan) in cases {
        let mut run = Run::new(plan);
        let effects = run.start();
        assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }], "{what}");
    }
    let plan = saving_n(|e, n| {
        e.number(5.0).store(n);
    });
    let mut run = Run::new(plan.clone());
    let effects = run.start();
    assert_eq!(kinds(&effects).first(), Some(&"note started"), "{effects:?}");
    // The step ends the record, and saves after its `end`.
    assert_eq!(kinds(&effects), ["note started", "note ended", "end", "save"]);
    assert_eq!(effects[3], Effect::Save { generation: 0, slots: vec![(SlotId(0), Value::number(5.0).unwrap())] });
    assert_eq!(run.record.ended(), Some(Ending::Finished));

    let fresh = Record::new(&plan, RecordId(9)).unwrap().save();
    assert!(Record::load(&plan, fresh.clone()).is_ok());
    let mut moved = fresh;
    moved.slots[0] = Value::number(5.0).unwrap();
    assert!(Record::load(&plan, moved).is_err());
}

/// A start that writes a slot another value or tells a send has started:
/// its `started` note first, then its ending as before. An `exit` the
/// author wrote after a write is an ending: the start is noted and exits.
/// One that only exits changed nothing (`an_exit_in_a_start_ends_unstarted_only_when_nothing_changed`
/// in `begin.rs`).
#[test]
fn a_start_that_does_something_is_noted_and_ends_as_before() {
    // The told send takes a number of its own, so its `ended` note is 2.
    let cases: [(&str, Plan, Ending, [u64; 2]); 3] = [
        ("writes a slot", starting(|e, n, _, _| {
            e.number(1.0).store(n);
        }), Ending::Finished, [0, 1]),
        ("tells a send", starting(|e, n, _, seen| {
            e.slot(n).send(seen, 1);
        }), Ending::Finished, [0, 2]),
        ("writes a slot, then exits", starting(|e, n, _, _| {
            e.number(1.0).store(n);
            e.exit();
        }), Ending::Exited, [0, 1]),
    ];
    for (what, plan, ending, ids) in cases {
        let mut run = Run::new(plan);
        let effects = run.start();
        assert_eq!(kinds(&effects).first(), Some(&"note started"), "{what}: {effects:?}");
        assert_eq!(effects.last(), Some(&Effect::End { reason: ending.clone() }), "{what}");
        assert_eq!(note_ids(&effects), ids, "{what}");
        assert_eq!(run.record.ended(), Some(ending), "{what}");
    }
}

#[test]
fn the_first_moment_anything_is_presented_is_stored_once() {
    let t = three();
    let mut run = Run::new(t.plan);
    assert_eq!(run.record.first_shown(), None);
    run.start();
    assert_eq!(run.record.first_shown(), Some(Moment(1_000)));
    run.press(t.swap);
    assert_eq!(run.record.first_shown(), Some(Moment(1_000)));
}

#[test]
fn the_same_step_on_the_same_record_gives_the_same_ids() {
    let t = three();
    let run = Run::new(t.plan);
    let event = run.event(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    let first = step(&run.plan, run.record.clone(), View::default(), event.clone());
    let second = step(&run.plan, run.record.clone(), View::default(), event);
    assert_eq!(first, second);
}

#[test]
fn a_record_round_trips_through_its_saved_form() {
    let x = exiting();
    let mut run = Run::new(x.plan);
    run.start();
    let saved = run.record.save();
    assert_eq!(Record::load(&run.plan, saved).unwrap(), run.record);
}

fn mismatch(plan: &Plan, saved: nux_machine::Saved) {
    let fault = Record::load(plan, saved).unwrap_err();
    assert_eq!(fault.code, FaultCode::RecordMismatch);
}

#[test]
fn a_record_that_does_not_match_its_plan_is_refused() {
    let x = exiting();
    let mut run = Run::new(x.plan);
    run.start();
    let good = run.record.save();

    let mut saved = good.clone();
    saved.slots.push(Value::Bool(false));
    mismatch(&run.plan, saved);

    let mut saved = good.clone();
    saved.slots.clear();
    mismatch(&run.plan, saved);

    let mut saved = good.clone();
    saved.slots[0] = Value::number(1.0).unwrap();
    mismatch(&run.plan, saved);

    let mut saved = good.clone();
    saved.presented.push(Presented {
        route: RouteId(40),
        instance: Instance(good.counter + 1),
    });
    saved.counter += 2;
    mismatch(&run.plan, saved);

    let mut saved = good.clone();
    saved.plan = PlanName(good.plan.0 ^ 1);
    mismatch(&run.plan, saved);

    let mut saved = good.clone();
    saved.version += 1;
    mismatch(&run.plan, saved);

    // Instances that do not go up the stack, or are not below the counter.
    let mut saved = good.clone();
    let top = saved.presented[0];
    saved.presented.push(top);
    mismatch(&run.plan, saved);
    let mut saved = good.clone();
    saved.counter = 0;
    mismatch(&run.plan, saved);

    // A stack deeper than the limit, and a slot past the size rule.
    let mut saved = good.clone();
    saved.presented = (0..40).map(|i| Presented { route: top.route, instance: Instance(i) }).collect();
    saved.counter = 41;
    mismatch(&run.plan, saved);
    let mut saved = good.clone();
    let mut deep = Value::None;
    for _ in 0..100 {
        deep = Value::some(deep);
    }
    saved.slots[0] = deep;
    mismatch(&run.plan, saved);

    // Fields that contradict each other.
    let mut saved = good.clone();
    saved.entry = None;
    mismatch(&run.plan, saved);
    let mut saved = good.clone();
    saved.ended = Some(Ending::Finished);
    mismatch(&run.plan, saved);
    let mut saved = good.clone();
    saved.first_shown = saved.now.map(|now| Moment(now.0 + 1));
    mismatch(&run.plan, saved);

    // And the untouched one still loads.
    assert!(Record::load(&run.plan, good).is_ok());
}

/// Step a loaded record once, and check what it returns: effects inside
/// `MAX_EFFECTS`, and a record that loads again.
fn step_saved(plan: &Plan, saved: Saved, kind: EventKind) -> StepResult {
    let record = Record::load(plan, saved).unwrap();
    let event = Event {
        now: Moment(9_000),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    };
    let result = step(plan, record, View::default(), event);
    assert!(result.effects.len() <= MAX_EFFECTS as usize, "{} effects", result.effects.len());
    let again = Record::load(plan, result.record.save());
    assert_eq!(again.as_ref().ok(), Some(&result.record), "{again:?}");
    result
}

/// An entry whose exit already holds when it starts: the `do` does not run,
/// nothing is presented, and since nothing changed the start did not
/// happen: the record ends `unstarted`, its one effect that ending.
#[test]
fn an_exit_that_holds_at_start_ends_the_record_before_the_do_runs() {
    let mut b = Builder::new("app", "already", 1);
    let boolean = b.boolean();
    let num = b.number();
    let done = b.slot("done", boolean, |e| {
        e.boolean(true);
    });
    let ran = b.slot("ran", num, |e| {
        e.number(0.0);
    });
    let main = b.component("Main");
    let first = b.route("first", main, Presentation::Push);
    let open = b.action("open", &[], &[ran], |e| {
        e.number(1.0).store(ran);
        e.go(first, false);
    });
    b.entry(open, &[&|e| {
        e.slot(done);
    }]);
    let mut run = Run::new(load(b));
    let effects = run.start();
    assert_eq!(effects, [Effect::End { reason: Ending::Unstarted }]);
    assert!(run.record.presented().is_empty());
    assert_eq!(run.record.first_shown(), None);
    assert_eq!(run.record.slot(ran), Some(&Value::number(0.0).unwrap()));
    assert_eq!(run.record.ended(), Some(Ending::Unstarted));
    assert_eq!(run.record.entry(), Some(EntryId(0)));
    assert!(Record::load(&run.plan, run.record.save()).is_ok());
}

/// A record that shows something when its exit comes to hold with the clock
/// (saved before the deadline, and the event arrives after it, the wake for
/// it missed): a press does not run its action, and a `closed` pops nothing
/// on its own. Both close everything and end the record as exited.
#[test]
fn an_exit_that_holds_when_an_event_arrives_ends_the_record_before_its_action() {
    let x = exiting_by(Some(9_000));
    let mut run = Run::new(x.plan);
    run.start();
    let saved = run.record.save();
    assert_eq!(run.record.wake(), Some(Moment(9_000)));
    let top = saved.presented[0].instance;

    // The press's action would present `other`; it does not run.
    let result = step_saved(
        &run.plan,
        saved.clone(),
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(x.finish),
            values: vec![],
        },
    );
    assert_eq!(kinds(&result.effects), ["dismiss", "note ended", "end"]);
    assert_eq!(result.effects[2], Effect::End { reason: Ending::Exited });
    assert!(result.record.presented().is_empty());

    // An action that writes: its write does not land.
    let mut b = Builder::new("app", "writes", 1);
    let num = b.number();
    let n = b.slot("n", num, |e| {
        e.number(0.0);
    });
    let main = b.component("Main");
    let first = b.route("first", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(first, false);
    });
    let bump = b.action("bump", &[], &[n], |e| {
        e.number(5.0).store(n);
    });
    let bump = b.handler(main, "bump", &[], bump, &[]);
    b.entry(open, &[&|e| {
        e.now().moment(9_000).greater_or_equal();
    }]);
    let mut writes = Run::new(load(b));
    writes.start();
    let held = writes.record.save();
    let instance = held.presented[0].instance;
    let result = step_saved(
        &writes.plan,
        held,
        EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(bump),
            values: vec![],
        },
    );
    assert_eq!(result.record.slot(n), Some(&Value::number(0.0).unwrap()));
    assert_eq!(result.record.ended(), Some(Ending::Exited));

    // A `closed` under an exit that holds: everything is closed at once.
    let result = step_saved(&run.plan, saved, EventKind::Closed { instance: top });
    assert_eq!(kinds(&result.effects), ["dismiss", "note ended", "end"]);
    assert_eq!(result.effects[2], Effect::End { reason: Ending::Exited });
}

/// One route and a `go` handler that also counts: enough to step a record
/// at each of the record's limits.
struct Limits {
    plan: Plan,
    more: HandlerId,
    grow: HandlerId,
    big: Vec<SlotId>,
}

const PIECE: usize = 65_000;

fn limits() -> Limits {
    let mut b = Builder::new("app", "limits", 1);
    let text = b.text();
    let big: Vec<SlotId> = (0..17)
        .map(|i| {
            b.slot(&format!("t{i}"), text, |e| {
                e.text("");
            })
        })
        .collect();
    let main = b.component("Main");
    let only = b.route("only", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(only, false);
    });
    let more = b.action("more", &[], &[], |e| {
        e.go(only, false);
    });
    let last = *big.last().unwrap();
    let grow = b.action("grow", &[], &[last], |e| {
        e.text(&"y".repeat(20_000)).store(last);
    });
    let more = b.handler(main, "more", &[], more, &[]);
    let grow = b.handler(main, "grow", &[], grow, &[]);
    b.entry(open, &[]);
    Limits {
        plan: load(b),
        more,
        grow,
        big,
    }
}

fn started(l: &Limits) -> Saved {
    let mut run = Run::new(l.plan.clone());
    run.start();
    run.record.save()
}

fn press(saved: &Saved, handler: HandlerId) -> EventKind {
    EventKind::Scene {
        instance: saved.presented.last().unwrap().instance,
        path: vec![],
        heard: Heard::Handler(handler),
        values: vec![],
    }
}

#[test]
fn a_record_at_each_limit_steps_to_a_record_that_loads() {
    let l = limits();
    let base = started(&l);

    // The counter: the last value with room for a whole step steps as usual;
    // past it, the step ends in a fault inside `MAX_COUNTER`.
    let mut saved = base.clone();
    saved.counter = MAX_OPEN_COUNTER - MAX_STEP_NUMBERS;
    let result = step_saved(&l.plan, saved.clone(), press(&saved, l.more));
    assert_eq!(result.record.ended(), None);
    assert_eq!(result.record.presented().len(), 2);
    for counter in [MAX_OPEN_COUNTER - MAX_STEP_NUMBERS + 1, MAX_OPEN_COUNTER] {
        let mut saved = base.clone();
        saved.counter = counter;
        let result = step_saved(&l.plan, saved.clone(), press(&saved, l.more));
        assert_eq!(kinds(&result.effects), ["dismiss", "note ended", "end"]);
        assert_eq!(result.record.ended(), Some(Ending::Fault(FaultCode::RecordFull)));
        assert!(result.record.counter() <= MAX_COUNTER);
    }

    // The stack: at `MAX_PRESENTED`, one more `go` faults.
    let mut saved = base.clone();
    let route = saved.presented[0].route;
    saved.presented = (0..u64::from(MAX_PRESENTED))
        .map(|i| Presented {
            route,
            instance: Instance(1 + 2 * i),
        })
        .collect();
    saved.counter = 2 * u64::from(MAX_PRESENTED) + 1;
    let result = step_saved(&l.plan, saved.clone(), press(&saved, l.more));
    assert_eq!(result.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));

    // The slots: close to `MAX_STATE_SIZE`, a write past it faults and
    // lands nothing.
    let mut saved = base.clone();
    let mut total = 0u32;
    for slot in &l.big[..16] {
        let value = Value::text("x".repeat(PIECE));
        total += value.measure().unwrap().size;
        saved.slots[slot.0 as usize] = value;
    }
    assert!(total <= MAX_STATE_SIZE && total + 20_000 > MAX_STATE_SIZE);
    let result = step_saved(&l.plan, saved.clone(), press(&saved, l.grow));
    assert_eq!(result.record.ended(), Some(Ending::Fault(FaultCode::ActionCheck)));
    assert_eq!(result.record.slot(*l.big.last().unwrap()), Some(&Value::text("")));
}

/// Every combination of the lifecycle fields that no run of steps leaves a
/// record in is refused on load.
#[test]
fn a_record_whose_lifecycle_fields_do_not_go_together_is_refused() {
    let l = limits();
    let showing = started(&l);
    let mut finished = showing.clone();
    finished.presented.clear();
    finished.ended = Some(Ending::Finished);
    finished.counter = 4;
    let mut quiet = Run::new(l.plan.clone());
    let fresh = quiet.record.save();
    assert!(Record::load(&l.plan, fresh.clone()).is_ok());
    assert!(Record::load(&l.plan, showing.clone()).is_ok());
    assert!(Record::load(&l.plan, finished.clone()).is_ok());
    let _ = quiet.start();

    // Each of the sixteen ways to set entry, ended, a stack and a first
    // moment shown; only four are possible.
    let possible = [
        (false, false, false, false),
        (true, false, true, true),
        (true, true, false, false),
        (true, true, false, true),
    ];
    let mut refused = 0;
    for bits in 0..16u8 {
        let (entry, ended, shows, shown) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0, bits & 8 != 0);
        if possible.contains(&(entry, ended, shows, shown)) {
            continue;
        }
        let mut saved = showing.clone();
        saved.entry = entry.then_some(EntryId(0));
        saved.ended = ended.then_some(Ending::Finished);
        if !shows {
            saved.presented.clear();
        }
        saved.first_shown = shown.then_some(Moment(1_000));
        mismatch(&l.plan, saved);
        refused += 1;
    }
    assert_eq!(refused, 12);

    // The first moment shown, kept by a record that has not started.
    let mut saved = fresh.clone();
    saved.first_shown = Some(Moment(5));
    mismatch(&l.plan, saved);

    // Counters outside each possible row's range.
    let mut saved = fresh.clone();
    saved.counter = 1;
    mismatch(&l.plan, saved);
    for counter in [2, MAX_OPEN_COUNTER + 1] {
        let mut saved = showing.clone();
        saved.counter = counter;
        mismatch(&l.plan, saved);
    }
    for counter in [3, MAX_COUNTER + 1] {
        let mut saved = finished.clone();
        saved.counter = counter;
        mismatch(&l.plan, saved);
    }
    let mut saved = finished.clone();
    saved.first_shown = None;
    saved.counter = 1;
    mismatch(&l.plan, saved);
    let mut saved = finished;
    saved.counter = MAX_COUNTER;
    assert!(Record::load(&l.plan, saved).is_ok());

    // Instance 0 is the `started` note's number, and an instance's `shown`
    // note follows it.
    let mut saved = showing.clone();
    saved.presented[0].instance = Instance(0);
    mismatch(&l.plan, saved);
    let mut saved = showing;
    saved.counter = saved.presented[0].instance.0 + 1;
    mismatch(&l.plan, saved);
}

/// Slots `goal` (0, saved), `count` (1) and `mood` (2, saved), text but
/// for `count`. Entry 0 sets `goal` to "calm"; entry 1 sets `count`; entry 2
/// sets `goal` to the "" it starts with; entry 3 sets `mood`, then `goal`;
/// entry 4 sets `goal` and presents nothing, with no task to keep the record.
/// Every entry but 4 arms `hold`, which keeps the record with nothing
/// presented, so a client hands it over: the program needs the server.
struct Saving {
    plan: Plan,
    goal: SlotId,
    mood: SlotId,
}

fn saving() -> Saving {
    let mut b = Builder::new("app", "saving", 1);
    b.needs_server(true);
    let text = b.text();
    let number = b.number();
    let boolean = b.boolean();
    let goal = b.slot("goal", text, |e| {
        e.text("");
    });
    let count = b.slot("count", number, |e| {
        e.number(0.0);
    });
    let mood = b.slot("mood", text, |e| {
        e.text("");
    });
    let holding = b.slot("holding", boolean, |e| {
        e.boolean(false);
    });
    b.slot_saved(goal).slot_saved(mood);
    let set_goal = b.action("set_goal", &[], &[goal, holding], |e| {
        e.text("calm").store(goal);
        e.boolean(true).store(holding);
    });
    let set_count = b.action("set_count", &[], &[count, holding], |e| {
        e.number(1.0).store(count);
        e.boolean(true).store(holding);
    });
    let same_goal = b.action("same_goal", &[], &[goal, holding], |e| {
        e.text("").store(goal);
        e.boolean(true).store(holding);
    });
    let both = b.action("both", &[], &[goal, mood, holding], |e| {
        e.text("rested").store(mood);
        e.text("calm").store(goal);
        e.boolean(true).store(holding);
    });
    let only_goal = b.action("only_goal", &[], &[goal], |e| {
        e.text("calm").store(goal);
    });
    for action in [set_goal, set_count, same_goal, both, only_goal] {
        b.entry(action, &[]);
    }
    let idle = b.action("idle", &[], &[], |_| {});
    b.task(
        "hold",
        |e| {
            e.slot(holding);
        },
        TaskSchedule::After(10_000),
        idle,
    );
    Saving {
        plan: load(b),
        goal,
        mood,
    }
}

/// A record of the plan at generation 1, so its generation is not 0,
/// started from `entry` on `side`.
fn start_saving(s: &Saving, entry: u32, side: Side) -> StepResult {
    let mut saved = Record::new(&s.plan, RecordId(9)).unwrap().save();
    saved.generation = 1;
    let record = Record::load(&s.plan, saved).unwrap();
    let event = Event {
        now: Moment(1_000),
        side,
        plan: s.plan.name(),
        generation: record.generation(),
        kind: EventKind::Start {
            entry: EntryId(entry),
            fields: vec![],
        },
    };
    let result = step(&s.plan, record, View::default(), event);
    assert!(result.effects.len() <= MAX_EFFECTS as usize);
    result
}

fn saves(effects: &[Effect]) -> Vec<&Effect> {
    effects.iter().filter(|effect| matches!(effect, Effect::Save { .. })).collect()
}

#[test]
fn a_client_step_that_changes_a_saved_slot_says_so_before_its_ending() {
    let s = saving();
    let result = start_saving(&s, 0, Side::Client);
    assert_eq!(result.record.slot(s.goal), Some(&Value::Text("calm".to_owned())));
    assert_eq!(
        saves(&result.effects),
        [&Effect::Save {
            generation: 1,
            slots: vec![(s.goal, Value::Text("calm".to_owned()))],
        }]
    );
    assert_eq!(result.record.generation(), 1);
    // `wake at` stays where it was, and `hand over` (the copy's ending) is
    // still last.
    assert_eq!(kinds(&result.effects), ["note started", "wake_at", "save", "hand_over"]);
}

#[test]
fn a_step_that_changes_only_a_slot_not_saved_says_nothing() {
    let s = saving();
    let result = start_saving(&s, 1, Side::Client);
    assert!(saves(&result.effects).is_empty(), "{:?}", result.effects);
    assert_eq!(kinds(&result.effects), ["note started", "wake_at", "hand_over"]);
}

#[test]
fn a_saved_slot_written_the_value_it_had_is_not_saved() {
    let s = saving();
    let result = start_saving(&s, 2, Side::Client);
    assert!(saves(&result.effects).is_empty(), "{:?}", result.effects);
}

#[test]
fn the_server_never_saves() {
    let s = saving();
    for entry in [0, 3, 4] {
        let result = start_saving(&s, entry, Side::Server);
        assert_eq!(result.record.slot(s.goal), Some(&Value::Text("calm".to_owned())));
        assert!(saves(&result.effects).is_empty(), "{:?}", result.effects);
    }
}

#[test]
fn two_saved_slots_changed_in_one_step_make_one_save_in_slot_order() {
    let s = saving();
    let result = start_saving(&s, 3, Side::Client);
    assert_eq!(
        saves(&result.effects),
        [&Effect::Save {
            generation: 1,
            slots: vec![(s.goal, Value::Text("calm".to_owned())), (s.mood, Value::Text("rested".to_owned()))],
        }]
    );
    assert_eq!(result.effects.last(), Some(&Effect::HandOver));
}

#[test]
fn a_step_that_ends_the_record_still_saves_after_its_end() {
    let s = saving();
    let result = start_saving(&s, 4, Side::Client);
    assert_eq!(result.record.ended(), Some(Ending::Finished));
    assert_eq!(kinds(&result.effects), ["note started", "note ended", "end", "save"]);
}

/// A field's edit hands its handler the whole text as its one value. One
/// past the size rule, `MAX_VALUE_SIZE` units with the one the value is,
/// is turned away by step 1: the record, the view and the effects stay as
/// they were. One at the rule lands in the state the action writes.
#[test]
fn a_typed_text_past_the_size_rule_is_turned_away() {
    use primer_plan::limits::MAX_VALUE_SIZE;
    let mut b = Builder::new("app", "typed", 1);
    let text = b.text();
    let name = b.slot("name", text, |e| {
        e.text("");
    });
    let rename = b.action("rename", &[("text", text)], &[name], |e| {
        e.param(0).store(name);
    });
    let main = b.component("Main");
    let read = |e: &mut primer_plan::Emitter| {
        e.param(0);
    };
    let change = b.handler(main, "change", &[("0", text)], rename, &[&read]);
    let route = b.route("main", main, Presentation::Push);
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    b.entry(open, &[]);
    let mut run = Run::new(load(b));
    run.start();
    let typed = |bytes: usize| EventKind::Scene { instance: run.top(), path: vec![], heard: Heard::Handler(change), values: vec![Value::Text("x".repeat(bytes))] };
    let past = usize::try_from(MAX_VALUE_SIZE).unwrap();
    assert_eq!(Value::Text("x".repeat(past)).measure(), None);
    run.refused(run.event(typed(past)));
    let at = typed(past - 1);
    run.deliver(at);
    assert_eq!(run.record.slot(name), Some(&Value::Text("x".repeat(past - 1))));
}

/// A start that leaves something behind has started: a screen up, or a
/// call out. Its `started` note comes first and the record stays open.
#[test]
fn a_start_that_presents_or_makes_a_call_has_started() {
    let presents = starting(|e, _, main, _| {
        e.go(main, false);
    });
    let mut b = Builder::new("app", "calling", 1);
    b.needs_server(true);
    let number = b.number();
    let answer = b.shape(&[("v", number)]);
    let ask = b.declare_answered("ask", &[("v", number)], Place::Server, answer);
    b.mutation("asked", answer, Mode::Newest, None);
    let calls = b.action("calls", &[], &[], |e| {
        e.number(1.0).send_into(ask, MutationId(0), 1);
    });
    b.entry(calls, &[]);
    let calling = Plan::load(b.finish(), &Provides::nothing().performing([("ask", Place::Server)])).unwrap();
    for (what, plan, kind) in [("presents", presents, "present"), ("makes a call", calling, "call")] {
        let mut run = Run::new(plan);
        let effects = run.start();
        assert_eq!(kinds(&effects).first(), Some(&"note started"), "{what}: {effects:?}");
        assert!(kinds(&effects).contains(&kind), "{what}: {effects:?}");
        assert_eq!(run.record.ended(), None, "{what}");
    }
}
