//! The view and the `scene` effect: each presented instance gets its own
//! batch, in stack order, holding only what changed; an own slot a tap
//! stores is written, and a new instance starts from its slots' starting
//! values; an every-frame binding is never written; hostile `scene` events
//! change nothing; a view that does not fit the record is rebuilt without a
//! fault, at `MAX_PRESENTED` and `MAX_VIEW_SIZE` and one past each, and so
//! is a row whose kept item is not of its `for`'s item type, while a list
//! worked out with such an item trips (at admission, for one known then);
//! views and
//! `scene` events a million long are refused without being copied; and over
//! random views edited from real ones, a step never panics, stays inside its
//! bounds, returns a view that fits its record, and a `known` that changes
//! nothing writes nothing. Beneath an arm that is not showing, nothing is
//! worked out: a binding that would trip is never run, a region shows no
//! arm and a `for` no rows, a nested `if` resets with the arm around it,
//! and when the arm shows again all of it is written in that step, a value
//! that did not change among it.
#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::arithmetic_side_effects
)]

use std::alloc::{GlobalAlloc, Layout, System};
use std::cell::Cell;

use nux_machine::{
    Heard, ComponentView, Effect, Event, EventKind, Instance, InstanceView, Moment, Record, RecordId, Side, StepResult, View,
    Write, load_plan, settle, step,
};
use primer_plan::limits::{MAX_BINDINGS, MAX_EFFECTS, MAX_PRESENTED, MAX_STEP_WRITES, MAX_VIEW_SIZE};
use primer_plan::{Arm, ArmFill, Builder, Does, EntryId, HandlerId, ObjectId, Place, Plan, Presentation, Provides, RegionKind, Value};

/// Counts the bytes this thread allocates, so a test can say a call copied
/// nothing it was handed.
struct Counting;

thread_local! {
    static ALLOCATED: Cell<usize> = const { Cell::new(0) };
}

// SAFETY: every call goes straight to `System`; the count is a plain
// thread-local cell with a const initializer, which allocates nothing.
unsafe impl GlobalAlloc for Counting {
    unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
        let _ = ALLOCATED.try_with(|n| n.set(n.get().saturating_add(layout.size())));
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.alloc(layout) }
    }

    unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.dealloc(ptr, layout) }
    }

    unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
        let _ = ALLOCATED.try_with(|n| n.set(n.get().saturating_add(new_size)));
        // SAFETY: the caller's contract is `System`'s.
        unsafe { System.realloc(ptr, layout, new_size) }
    }
}

#[global_allocator]
static COUNTING: Counting = Counting;

/// What `f` returns and the bytes it allocated on this thread.
fn allocating<T>(f: impl FnOnce() -> T) -> (T, usize) {
    let before = ALLOCATED.with(Cell::get);
    let out = f();
    (out, ALLOCATED.with(Cell::get).saturating_sub(before))
}

const SMALL: usize = 64 * 1024;
const TAP: HandlerId = HandlerId(0);
const PRESS: HandlerId = HandlerId(1);
const MORE: HandlerId = HandlerId(2);
const BACK: HandlerId = HandlerId(3);
const POKE: HandlerId = HandlerId(4);
const BLANK: HandlerId = HandlerId(5);

/// A root slot `count`; a component `Card` with a number prop `total`
/// (filled with `count`), a text prop `label` (filled with "hi"), an own
/// slot `open` starting false, an own action `toggle`, and on its `heading`
/// the bindings `text = total`, `visible = open`, `label = label` and an
/// every-frame `glow = open`. Its handlers: `tap` toggles, `press(by)` runs
/// the root's `add(by)`, `more` pushes another Card and `back` pops one. A
/// second component `Other` has a handler `poke`; a third, `Empty`, has
/// nothing at all, and Card's `blank` pushes one. The entry presents a Card.
fn plan() -> Plan {
    let mut b = Builder::new("app", "view", 1);
    let num = b.number();
    let boolean = b.boolean();
    let text = b.text();
    let count = b.slot("count", num, |e| {
        e.number(0.0);
    });
    let card = b.component("Card");
    let total = b.value_prop(card, "total", num);
    let label = b.value_prop(card, "label", text);
    b.own_slot(card, "open", boolean, |e| {
        e.boolean(false);
    });
    let toggle = b.component_action(card, "toggle", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let heading = b.object(card, "heading");
    b.bind(card, heading, "text", |e| {
        e.prop(0);
    });
    b.bind(card, heading, "visible", |e| {
        e.own(0);
    });
    b.bind(card, heading, "label", |e| {
        e.prop(1);
    });
    b.bind_every_frame(card, heading, "glow", |e| {
        e.own(0);
    });
    let first = b.route("first", card, Presentation::Push);
    let second = b.route("second", card, Presentation::Push);
    let add = b.action("add", &[("by", num)], &[count], |e| {
        e.slot(count).param(0).add().store(count);
    });
    let more = b.action("more", &[], &[], |e| {
        e.go(second, false);
    });
    let back = b.action("back", &[], &[], |e| {
        e.back();
    });
    b.on(card, heading, "tap", &[], Does::Action(toggle), &[]);
    b.handler(card, "press", &[("by", num)], add, &[&|e| {
        e.param(0);
    }]);
    b.handler(card, "more", &[], more, &[]);
    b.handler(card, "back", &[], back, &[]);
    let other = b.component("Other");
    b.handler(other, "poke", &[], more, &[]);
    // A component with nothing: no slots, props or bindings.
    let empty = b.component("Empty");
    let blank_route = b.route("blank", empty, Presentation::Push);
    let blank = b.action("blank", &[], &[], |e| {
        e.go(blank_route, false);
    });
    b.handler(card, "blank", &[], blank, &[]);
    for route in [first, second] {
        b.fill_value(route, total, |e| {
            e.slot(count);
        });
        b.fill_value(route, label, |e| {
            e.text("hi");
        });
    }
    let open = b.action("open", &[], &[], |e| {
        e.go(first, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    load_plan(b.finish(), &Provides::nothing()).expect("the plan loads")
}

fn n(x: f64) -> Value {
    Value::number(x).unwrap()
}

struct Run {
    plan: Plan,
    record: Record,
    view: View,
    now: i64,
}

impl Run {
    fn new() -> Run {
        Run::with(plan())
    }

    fn with(plan: Plan) -> Run {
        let record = Record::new(&plan, RecordId(1)).unwrap();
        Run {
            plan,
            record,
            view: View::default(),
            now: 1_000,
        }
    }

    fn started() -> Run {
        let mut run = Run::new();
        run.deliver(EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        });
        run
    }

    fn event(&self, side: Side, kind: EventKind) -> Event {
        Event {
            now: Moment(self.now),
            side,
            plan: self.plan.name(),
            generation: self.record.generation(),
            kind,
        }
    }

    fn top(&self) -> Instance {
        self.record.presented().last().unwrap().instance
    }

    fn instances(&self) -> Vec<Instance> {
        self.record.presented().iter().map(|p| p.instance).collect()
    }

    fn deliver(&mut self, kind: EventKind) -> Vec<Effect> {
        let event = self.event(Side::Client, kind);
        self.now += 1_000;
        let StepResult { record, view, effects } = step(&self.plan, self.record.clone(), self.view.clone(), event);
        let presented: Vec<Instance> = record.presented().iter().map(|p| p.instance).collect();
        assert_eq!(view.instances.iter().map(|v| v.instance).collect::<Vec<_>>(), presented);
        self.record = record;
        self.view = view;
        effects
    }

    fn scene(&mut self, instance: Instance, handler: HandlerId, values: Vec<Value>) -> Vec<Effect> {
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: Heard::Handler(handler),
            values,
        })
    }

    fn on_top(&mut self, handler: HandlerId, values: Vec<Value>) -> Vec<Effect> {
        let top = self.top();
        self.scene(top, handler, values)
    }

    /// The step refuses `event`: the record as it came, the view as handed
    /// in (it fits), no effects.
    fn refused(&self, event: Event) {
        let event_side = event.side;
        let result = step(&self.plan, self.record.clone(), self.view.clone(), event);
        assert_eq!(result.record, self.record);
        let expect = if event_side == Side::Server {
            View::default()
        } else {
            self.view.clone()
        };
        assert_eq!(result.view, expect);
        assert!(result.effects.is_empty(), "{:?}", result.effects);
    }

    /// Each `scene` effect as its instance and its writes, as key names.
    fn batches(&self, effects: &[Effect]) -> Vec<(Instance, Vec<(String, Value)>)> {
        let t = self.plan.tables();
        effects
            .iter()
            .filter_map(|effect| match effect {
                Effect::Scene { instance, writes } => Some((
                    *instance,
                    writes
                        .iter()
                        .map(|write| {
                            let Write::Set { key, value, .. } = write else {
                                panic!("{write:?}")
                            };
                            (t.string(*key).unwrap().to_owned(), value.clone())
                        })
                        .collect(),
                )),
                _ => None,
            })
            .collect()
    }
}

fn set(key: &str, value: Value) -> (String, Value) {
    (key.to_owned(), value)
}

#[test]
fn each_instance_gets_its_own_batch_in_stack_order_holding_what_changed() {
    let mut run = Run::new();
    let effects = run.deliver(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    let first = run.top();
    assert_eq!(
        run.batches(&effects),
        vec![(
            first,
            vec![set("text", n(0.0)), set("visible", Value::Bool(false)), set("label", Value::text("hi"))]
        )]
    );
    // The scene effect comes after the present it writes to.
    let present = effects.iter().position(|e| matches!(e, Effect::Present { .. })).unwrap();
    let scene = effects.iter().position(|e| matches!(e, Effect::Scene { .. })).unwrap();
    assert!(present < scene, "{effects:?}");

    // A second Card: only it is written.
    let effects = run.on_top(MORE, vec![]);
    let second = run.top();
    assert_ne!(first, second);
    assert_eq!(
        run.batches(&effects),
        vec![(
            second,
            vec![set("text", n(0.0)), set("visible", Value::Bool(false)), set("label", Value::text("hi"))]
        )]
    );

    // The root's count changes both: one batch each, bottom first.
    let effects = run.on_top(PRESS, vec![n(2.0)]);
    assert_eq!(
        run.batches(&effects),
        vec![(first, vec![set("text", n(2.0))]), (second, vec![set("text", n(2.0))])]
    );

    // A tap on the top toggles only its own slot.
    let effects = run.on_top(TAP, vec![]);
    assert_eq!(run.batches(&effects), vec![(second, vec![set("visible", Value::Bool(true))])]);
    let ComponentView { slots, written, .. } = run.view.of(first).unwrap().state.clone().unwrap();
    assert_eq!((slots, written[1].clone()), (vec![Value::Bool(false)], Some(Value::Bool(false))));

    // A press that adds nothing changes nothing on screen.
    let effects = run.on_top(PRESS, vec![n(0.0)]);
    assert_eq!(run.batches(&effects), vec![]);
}

#[test]
fn an_own_slot_follows_taps_and_a_new_instance_starts_from_its_starting_value() {
    let mut run = Run::started();
    let mut seen = Vec::new();
    for _ in 0..3 {
        let effects = run.on_top(TAP, vec![]);
        seen.extend(run.batches(&effects));
    }
    let first = run.top();
    assert_eq!(
        seen,
        [true, false, true].map(|v| (first, vec![set("visible", Value::Bool(v))])).to_vec()
    );
    // Push a second Card, pop it, push again: each starts at false.
    for _ in 0..2 {
        let effects = run.on_top(MORE, vec![]);
        let top = run.top();
        assert_ne!(top, first);
        let batches = run.batches(&effects);
        assert_eq!(batches.len(), 1);
        assert!(batches[0].1.contains(&set("visible", Value::Bool(false))), "{batches:?}");
        assert_eq!(run.view.of(top).unwrap().state.as_ref().unwrap().slots, vec![Value::Bool(false)]);
        let effects = run.on_top(BACK, vec![]);
        assert_eq!(run.batches(&effects), vec![]);
        assert_eq!(run.instances(), vec![first]);
    }
    // The first kept its own slot through all of it.
    assert_eq!(run.view.of(first).unwrap().state.as_ref().unwrap().slots, vec![Value::Bool(true)]);
}

#[test]
fn an_every_frame_binding_is_never_written() {
    let mut run = Run::new();
    let mut all = run.deliver(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    for handler in [TAP, MORE, TAP, PRESS, BACK, TAP] {
        let values = if handler == PRESS { vec![n(1.0)] } else { vec![] };
        all.extend(run.on_top(handler, values));
    }
    let keys: Vec<String> = run.batches(&all).into_iter().flat_map(|(_, w)| w).map(|(k, _)| k).collect();
    assert!(!keys.is_empty() && !keys.contains(&"glow".to_owned()), "{keys:?}");
    for instance in &run.view.instances {
        assert_eq!(instance.state.as_ref().unwrap().written[3], None);
    }
}

#[test]
fn hostile_scene_events_change_nothing() {
    let mut run = Run::started();
    run.on_top(MORE, vec![]);
    let top = run.top();
    let kinds = [
        // An instance not presented.
        EventKind::Scene {
            instance: Instance(9_999),
            path: vec![],
            heard: Heard::Handler(TAP),
            values: vec![],
        },
        // A handler of another component.
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(POKE),
            values: vec![],
        },
        // A handler past the table.
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(HandlerId(99)),
            values: vec![],
        },
        // Values of the wrong type and the wrong count.
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(PRESS),
            values: vec![Value::Bool(true)],
        },
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(PRESS),
            values: vec![],
        },
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(PRESS),
            values: vec![n(1.0), n(1.0)],
        },
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(TAP),
            values: vec![n(1.0)],
        },
    ];
    for kind in kinds {
        run.refused(run.event(Side::Client, kind.clone()));
        // On the server, even a good one is refused, with an empty view.
        run.refused(run.event(Side::Server, kind));
    }
    run.refused(run.event(
        Side::Server,
        EventKind::Scene {
            instance: top,
            path: vec![],
            heard: Heard::Handler(TAP),
            values: vec![],
        },
    ));
    // A view handed to the server is dropped and nothing is written.
    let result = step(
        &run.plan,
        run.record.clone(),
        run.view.clone(),
        run.event(Side::Server, EventKind::Known { items: vec![] }),
    );
    assert_eq!(result.view, View::default());
    assert!(!result.effects.iter().any(|e| matches!(e, Effect::Scene { .. })), "{:?}", result.effects);
}

/// The start's view after a tap: `open` is true and written.
fn tapped() -> Run {
    let mut run = Run::started();
    run.on_top(TAP, vec![]);
    run
}

#[test]
fn a_view_that_does_not_fit_is_rebuilt_without_a_fault() {
    let good = tapped();
    let instance = good.top();
    let state = good.view.of(instance).unwrap().state.clone().unwrap();
    let with = |state: Option<ComponentView>| View {
        instances: vec![InstanceView { instance, place: nux_machine::Place::default(), state, nested: vec![], next_id: 1, asleep: false }],
        ..View::default()
    };
    let changed = |f: &dyn Fn(&mut ComponentView)| {
        let mut s = state.clone();
        f(&mut s);
        with(Some(s))
    };
    let mut extra = good.view.clone();
    extra.instances.insert(
        0,
        InstanceView {
            instance: Instance(777),
            place: nux_machine::Place::default(),
            state: Some(state.clone()),
            nested: vec![],
            next_id: 1,
            asleep: false,
        },
    );
    let mut repeated = good.view.clone();
    let mut bad = state.clone();
    bad.slots = vec![];
    repeated.instances.push(InstanceView {
        instance,
        place: nux_machine::Place::default(),
        state: Some(bad),
        nested: vec![],
        next_id: 1,
        asleep: false,
    });

    // Kept: what fits is kept, so a tap writes visible = false only.
    for (what, view) in [("extra", extra), ("repeated", repeated)] {
        assert_eq!(settle(&good.plan, &good.record, view.clone()), good.view, "{what}");
        let mut run = tapped();
        run.view = view;
        let effects = run.on_top(TAP, vec![]);
        assert_eq!(run.batches(&effects), vec![(instance, vec![set("visible", Value::Bool(false))])], "{what}");
    }

    // Started again: the own slot from its starting value, every binding
    // written.
    let rebuilt = [
        ("missing", View::default()),
        ("not worked out", with(None)),
        ("slot count", changed(&|s| s.slots.push(Value::Bool(true)))),
        ("slot type", changed(&|s| s.slots[0] = n(1.0))),
        ("prop count", changed(&|s| { s.props.pop(); })),
        ("prop type", changed(&|s| s.props[1] = n(1.0))),
        ("action prop with a value", changed(&|s| s.props[2] = Value::Bool(true))),
        ("written count", changed(&|s| { s.written.pop(); })),
        ("written every frame", changed(&|s| s.written[3] = Some(Value::Bool(true)))),
        ("too big", changed(&|s| s.props[1] = Value::text("x".repeat(MAX_VIEW_SIZE as usize + 1)))),
    ];
    for (what, view) in rebuilt {
        let settled = settle(&good.plan, &good.record, view.clone());
        assert_eq!(settled, with(None), "{what}");
        let mut run = tapped();
        run.view = view;
        let effects = run.on_top(TAP, vec![]);
        assert_eq!(run.record.ended(), None, "{what}");
        assert_eq!(
            run.batches(&effects),
            vec![(
                instance,
                vec![set("text", n(0.0)), set("visible", Value::Bool(true)), set("label", Value::text("hi"))]
            )],
            "{what}"
        );
    }
}

#[test]
fn a_view_is_read_up_to_max_presented_instances_and_not_one_past() {
    let good = tapped();
    let instance = good.top();
    let filler = |count: u64| {
        (0..count).map(|k| InstanceView {
            instance: Instance(10_000 + k),
            place: nux_machine::Place::default(),
            state: None,
            nested: vec![],
            next_id: 1,
            asleep: false,
        })
    };
    let mut at = good.view.clone();
    at.instances.extend(filler(u64::from(MAX_PRESENTED) - 1));
    assert_eq!(at.instances.len(), MAX_PRESENTED as usize);
    assert_eq!(settle(&good.plan, &good.record, at), good.view);
    let mut past = good.view.clone();
    past.instances.extend(filler(u64::from(MAX_PRESENTED)));
    assert_eq!(
        settle(&good.plan, &good.record, past).instances,
        vec![InstanceView { instance, place: nux_machine::Place::default(), state: None, nested: vec![], next_id: 1, asleep: false }]
    );
}

/// The size `settle` counts for a state: one, plus each value's measure.
fn size_of(state: &ComponentView) -> u32 {
    let values = state.slots.iter().chain(&state.props).chain(state.written.iter().flatten());
    1 + values.map(|v| v.measure().unwrap().size).sum::<u32>()
}

#[test]
fn a_view_is_kept_up_to_max_view_size_and_not_one_past() {
    let mut run = Run::started();
    for _ in 1..MAX_PRESENTED {
        run.on_top(MORE, vec![]);
    }
    assert_eq!(run.record.presented().len(), MAX_PRESENTED as usize);
    assert!(run.view.instances.iter().all(|v| v.state.is_some()));
    // Pad each label, the prop and what was written, so the whole view is
    // exactly MAX_VIEW_SIZE.
    let mut view = run.view.clone();
    let base: u32 = view.instances.iter().map(|v| size_of(v.state.as_ref().unwrap())).sum();
    let mut left = MAX_VIEW_SIZE - base;
    for instance in &mut view.instances {
        let state = instance.state.as_mut().unwrap();
        for at in 0..2 {
            let more = left.min(60_000);
            left -= more;
            let padded = Value::text("hi".to_owned() + &"x".repeat(more as usize));
            if at == 0 {
                state.props[1] = padded;
            } else {
                state.written[2] = Some(padded);
            }
        }
    }
    assert_eq!(left, 0);
    let total: u32 = view.instances.iter().map(|v| size_of(v.state.as_ref().unwrap())).sum();
    assert_eq!(total, MAX_VIEW_SIZE);
    assert_eq!(settle(&run.plan, &run.record, view.clone()), view);
    // One unit more, on the top: it alone is started again.
    let mut past = view.clone();
    let top = past.instances.last_mut().unwrap().state.as_mut().unwrap();
    let Some(Value::Text(text)) = &mut top.written[2] else { panic!() };
    text.push('x');
    let settled = settle(&run.plan, &run.record, past);
    assert_eq!(settled.instances[..MAX_PRESENTED as usize - 1], view.instances[..MAX_PRESENTED as usize - 1]);
    assert_eq!(settled.instances.last().unwrap().state, None);
}

#[test]
fn views_and_scene_events_a_million_long_are_refused_without_being_copied() {
    let run = tapped();
    let instance = run.top();
    let huge = 1_000_000;
    let state = run.view.of(instance).unwrap().state.clone().unwrap();
    let many_instances = View {
        instances: vec![
            InstanceView {
                instance,
                place: nux_machine::Place::default(),
                state: None,
                nested: vec![],
                next_id: 1,
                asleep: false,
            };
            huge
        ],
        ..View::default()
    };
    let long = |f: &dyn Fn(&mut ComponentView)| {
        let mut s = state.clone();
        f(&mut s);
        View {
            instances: vec![InstanceView { instance, place: nux_machine::Place::default(), state: Some(s), nested: vec![], next_id: 1, asleep: false }],
            ..View::default()
        }
    };
    let views = [
        ("instances", many_instances),
        ("slots", long(&|s| s.slots = vec![Value::Bool(true); huge])),
        ("props", long(&|s| s.props = vec![Value::None; huge])),
        ("written", long(&|s| s.written = vec![None; huge])),
        ("text", long(&|s| s.props[1] = Value::text("x".repeat(huge)))),
    ];
    for (what, view) in views {
        let (settled, bytes) = allocating(|| settle(&run.plan, &run.record, view));
        assert!(bytes < SMALL, "settle, {what}: {bytes}");
        assert_eq!(settled.instances, vec![InstanceView { instance, place: nux_machine::Place::default(), state: None, nested: vec![], next_id: 1, asleep: false }], "{what}");
    }
    // A scene carrying a million values, or a value a million long.
    for (what, values) in [
        ("values", vec![n(1.0); huge]),
        ("text", vec![Value::text("x".repeat(huge))]),
    ] {
        let event = run.event(
            Side::Client,
            EventKind::Scene {
                instance,
                path: vec![],
                heard: Heard::Handler(PRESS),
                values,
            },
        );
        let (record, view) = (run.record.clone(), run.view.clone());
        let (result, bytes) = allocating(|| step(&run.plan, record, view, event));
        assert!(bytes < SMALL, "scene, {what}: {bytes}");
        assert_eq!((result.record, result.effects), (run.record.clone(), vec![]), "{what}");
    }
}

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

fn any_value(rng: &mut Rng) -> Value {
    match rng.below(5) {
        0 => n(rng.below(4) as f64),
        1 => Value::Bool(rng.chance(50)),
        2 => Value::text(["", "hi", "x"][rng.below(3) as usize]),
        3 => Value::None,
        _ => Value::some(Value::Bool(true)),
    }
}

fn any_values(rng: &mut Rng, around: usize) -> Vec<Value> {
    let count = if rng.chance(80) { around } else { rng.below(4) as usize };
    (0..count).map(|_| any_value(rng)).collect()
}

/// A view edited from a real one: an instance dropped, repeated, moved or
/// made up, or a state's values changed, their counts too.
fn edit(rng: &mut Rng, mut view: View) -> View {
    let len = view.instances.len() as u64;
    let pick = |rng: &mut Rng| rng.below(len) as usize;
    match rng.below(10) {
        0 if len > 0 => {
            view.instances.remove(pick(rng));
        }
        1 if len > 0 => {
            let copy = view.instances[pick(rng)].clone();
            view.instances.push(copy);
        }
        2 => view.instances.reverse(),
        3 => view.instances.push(InstanceView {
            instance: Instance(rng.below(8)),
            place: nux_machine::Place::default(),
            state: Some(ComponentView {
                slots: any_values(rng, 1),
                props: any_values(rng, 5),
                item: None,
                written: (0..4).map(|_| rng.chance(50).then(|| any_value(rng))).collect(),
                inputs: vec![],
                showing: vec![],
                made: vec![],
                made_with: rng.chance(25).then(|| rng.below(3)),
                exit_defs: vec![],
                follow_defs: vec![],
                shared_defs: vec![],
                follow_motions: vec![],
                motion_defs: vec![],
                live_motions: vec![],
                carry_easing: None,
                carry_defs: None,
                fresh: rng.chance(50),
            }),
            nested: vec![],
            next_id: 1,
            asleep: rng.chance(25),
        }),
        4 if len > 0 => {
            let at = pick(rng);
            if let Some(state) = &mut view.instances[at].state {
                state.slots = any_values(rng, 1);
            }
        }
        5 if len > 0 => {
            let at = pick(rng);
            if let Some(state) = &mut view.instances[at].state {
                let at = rng.below(state.props.len() as u64) as usize;
                if let Some(prop) = state.props.get_mut(at) {
                    *prop = any_value(rng);
                }
            }
        }
        6 if len > 0 => {
            let at = pick(rng);
            if let Some(state) = &mut view.instances[at].state {
                let at = rng.below(4) as usize;
                if let Some(written) = state.written.get_mut(at) {
                    *written = rng.chance(50).then(|| any_value(rng));
                }
            }
        }
        7 if len > 0 => {
            let at = pick(rng);
            view.instances[at].state = None;
        }
        8 => view = View::default(),
        _ => {}
    }
    view
}

fn random_kind(rng: &mut Rng, record: &Record) -> EventKind {
    let presented = record.presented();
    let kind = rng.below(10);
    let mut instance = || {
        if presented.is_empty() || rng.chance(10) {
            Instance(rng.below(8))
        } else {
            presented[rng.below(presented.len() as u64) as usize].instance
        }
    };
    match kind {
        0 => EventKind::Known { items: vec![] },
        1 => EventKind::Closed { instance: instance() },
        2 => EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        },
        _ => {
            let instance = instance();
            let handler = HandlerId(rng.below(7) as u32);
            let around = usize::from(handler == PRESS);
            EventKind::Scene {
                instance,
                path: vec![],
                heard: Heard::Handler(handler),
                values: any_values(rng, around),
            }
        }
    }
}

/// A step's result keeps the view's promise.
fn keeps_the_promise(plan: &Plan, side: Side, result: &StepResult) {
    assert!(result.effects.len() <= MAX_EFFECTS as usize, "{}", result.effects.len());
    let presented: Vec<Instance> = result.record.presented().iter().map(|p| p.instance).collect();
    let left: Vec<Instance> = result.view.left.iter().map(|one| one.view.instance).collect();
    let mut seen = Vec::new();
    let mut total = 0;
    for effect in &result.effects {
        if let Effect::Scene { instance, writes } = effect {
            assert_eq!(side, Side::Client, "a scene on the server");
            assert!((presented.contains(instance) || left.contains(instance)) && !seen.contains(instance), "{instance:?}");
            assert!((1..=MAX_BINDINGS as usize).contains(&writes.len()));
            seen.push(*instance);
            total += writes.len();
        }
    }
    assert!(total <= MAX_STEP_WRITES as usize);
    if side == Side::Server || result.record.ended().is_some() {
        assert_eq!(result.view, View::default());
    } else {
        assert_eq!(result.view.instances.iter().map(|v| v.instance).collect::<Vec<_>>(), presented);
        assert_eq!(settle(plan, &result.record, result.view.clone()), result.view);
    }
}

#[test]
fn over_random_views_a_step_keeps_the_views_promise() {
    let plan = plan();
    let mut quiet_checks = 0;
    for seed in 1..=40u64 {
        let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1);
        let mut record = Record::new(&plan, RecordId(seed)).unwrap();
        let mut view = View::default();
        let mut now = 1_000;
        for _ in 0..60 {
            let side = if rng.chance(90) { Side::Client } else { Side::Server };
            let event = Event {
                now: Moment(now),
                side,
                plan: plan.name(),
                generation: record.generation(),
                kind: random_kind(&mut rng, &record),
            };
            now += 1_000;
            let handed = edit(&mut rng, view.clone());
            let result = step(&plan, record.clone(), handed, event);
            keeps_the_promise(&plan, side, &result);
            if result.record.ended().is_some() {
                record = Record::new(&plan, RecordId(seed)).unwrap();
                view = View::default();
                continue;
            }
            // A `known` that changes nothing, given twice: the second writes
            // nothing, whatever the first had to work out.
            if side == Side::Client && result.record.entry().is_some() {
                let quiet = |record: &Record, view: &View, now: i64| {
                    let event = Event {
                        now: Moment(now),
                        side: Side::Client,
                        plan: plan.name(),
                        generation: record.generation(),
                        kind: EventKind::Known { items: vec![] },
                    };
                    step(&plan, record.clone(), view.clone(), event)
                };
                let once = quiet(&result.record, &result.view, now);
                keeps_the_promise(&plan, Side::Client, &once);
                let twice = quiet(&once.record, &once.view, now);
                keeps_the_promise(&plan, Side::Client, &twice);
                assert!(!twice.effects.iter().any(|e| matches!(e, Effect::Scene { .. })), "{:?}", twice.effects);
                quiet_checks += 1;
            }
            if side == Side::Client {
                view = result.view.clone();
            }
            record = result.record;
        }
    }
    assert!(quiet_checks > 100, "{quiet_checks}");
}

/// The view's total counts one unit per instance before any of its values,
/// so an instance with no values is checked against the room left too: 31
/// Cards and an `Empty` on top at exactly `MAX_VIEW_SIZE` are kept; one
/// unit more and the `Empty` is not kept; and a refused event never returns
/// a view past the limit.
#[test]
fn an_instance_with_no_values_counts_against_the_view_size() {
    let mut run = Run::started();
    for _ in 2..MAX_PRESENTED {
        run.on_top(MORE, vec![]);
    }
    run.on_top(BLANK, vec![]);
    assert_eq!(run.record.presented().len(), MAX_PRESENTED as usize);
    let top = run.view.instances.last().unwrap().state.clone().unwrap();
    assert_eq!(size_of(&top), 1);
    // The Cards padded so the whole view is exactly MAX_VIEW_SIZE.
    let mut view = run.view.clone();
    let total = |view: &View| -> u32 { view.instances.iter().filter_map(|v| v.state.as_ref()).map(size_of).sum() };
    let mut left = MAX_VIEW_SIZE - total(&view);
    for instance in &mut view.instances[..MAX_PRESENTED as usize - 1] {
        let state = instance.state.as_mut().unwrap();
        for at in 0..2 {
            let more = left.min(60_000);
            left -= more;
            let padded = Value::text("hi".to_owned() + &"x".repeat(more as usize));
            if at == 0 {
                state.props[1] = padded;
            } else {
                state.written[2] = Some(padded);
            }
        }
    }
    assert_eq!((left, total(&view)), (0, MAX_VIEW_SIZE));
    assert_eq!(settle(&run.plan, &run.record, view.clone()), view);
    // One unit more on a Card below: the Empty no longer fits.
    let mut past = view.clone();
    let Some(Value::Text(text)) = &mut past.instances[0].state.as_mut().unwrap().written[2] else { panic!() };
    text.push('x');
    let settled = settle(&run.plan, &run.record, past.clone());
    assert!(total(&settled) <= MAX_VIEW_SIZE, "{}", total(&settled));
    assert_eq!(settled.instances.last().unwrap().state, None);
    // A refused event returns the view settled, never past the limit.
    let event = run.event(
        Side::Client,
        EventKind::Scene {
            instance: Instance(9_999),
            path: vec![],
            heard: Heard::Handler(TAP),
            values: vec![],
        },
    );
    let result = step(&run.plan, run.record.clone(), past, event);
    assert_eq!(result.record, run.record);
    assert!(total(&result.view) <= MAX_VIEW_SIZE, "{}", total(&result.view));
}

/// A `List`, presented by the entry, whose `rows` is a `for` over the
/// numbers 1 and 2 keyed by the item, each an empty `Row`, with `item` as
/// its item type, as the machine admits it or refuses it.
fn listed(item: fn(&mut Builder) -> primer_plan::TypeId) -> Result<Plan, primer_plan::LoadError> {
    listed_over(item, &[1.0, 2.0])
}

/// [`listed`] with its list written out as `numbers`.
fn listed_over(item: fn(&mut Builder) -> primer_plan::TypeId, numbers: &[f64]) -> Result<Plan, primer_plan::LoadError> {
    let mut b = Builder::new("app", "listed", 1);
    let item = item(&mut b);
    let list = b.component("List");
    let row = b.component("Row");
    let rows = b.object(list, "rows");
    b.for_each(
        list,
        rows,
        item,
        |e| {
            for n in numbers {
                e.number(*n);
            }
            e.list(u16::try_from(numbers.len()).unwrap());
        },
        |e| {
            e.param(0);
        },
        primer_plan::Arm::Component(row, &[]),
    );
    let screen = b.route("list", list, Presentation::Sheet);
    let open = b.action("open", &[], &[], |e| {
        e.go(screen, false);
    });
    b.entry(open, &[]);
    load_plan(b.finish(), &Provides::nothing())
}

/// `plan` started on a client from an empty view.
fn started(plan: &Plan) -> StepResult {
    let record = Record::new(plan, RecordId(1)).unwrap();
    let event = Event {
        now: Moment(1_000),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind: EventKind::Start {
            entry: EntryId(0),
            fields: vec![],
        },
    };
    step(plan, record, View::default(), event)
}

#[test]
fn a_row_whose_kept_item_is_not_of_its_item_type_is_built_again_from_the_record() {
    let plan = listed(Builder::number).expect("the plan loads");
    let StepResult { record, view, .. } = started(&plan);
    assert_eq!(record.ended(), None);
    let rows = &view.instances[0].nested;
    assert_eq!(rows.len(), 2);
    assert_eq!(rows[1].state.item.as_ref().map(|row| row.item.clone()), Some(n(2.0)));
    assert_eq!(settle(&plan, &record, view.clone()), view);
    // The second row's item made a text: the list is started again, and
    // the next step works it out from the record as it was.
    let mut wrong = view.clone();
    wrong.instances[0].nested[1].state.item.as_mut().unwrap().item = Value::text("two");
    let settled = settle(&plan, &record, wrong.clone());
    assert_eq!(settled.instances[0].state, None);
    assert!(settled.instances[0].nested.is_empty());
    let event = Event {
        now: Moment(2_000),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind: EventKind::Known { items: vec![] },
    };
    let again = step(&plan, record.clone(), wrong, event);
    assert_eq!(again.record.ended(), None);
    assert_eq!(again.view, view);
}

/// Admission works the list out as step 11 does, so a list whose items
/// are not of the `for`'s item type is refused there, at the subject.
#[test]
fn a_list_worked_out_with_an_item_not_of_its_item_type_trips() {
    // The same list of numbers under a `for` of texts.
    let Err(primer_plan::LoadError::Malformed(m)) = listed(Builder::text) else {
        panic!("a `for` of texts over numbers is admitted");
    };
    let found = (m.table, m.row, m.field, m.problem);
    assert_eq!(found, (primer_plan::Table::Regions, 0, "subject", primer_plan::Problem::StartTrips), "{m}");
}

/// Whether a `for` gives two rows the same key is a fact about the values
/// it is shown, so admission does not refuse a plan for it: two rows of
/// one key end the Experience when they are shown, and are never refused
/// when the plan is loaded (the coordinator's ruling of 2026-11-28, "a
/// repeated key ends as any repeated key does", with no refusal).
/// UNIV-7706: a phone refused a plan whose keys repeat only because a new
/// record's values are all still empty.
#[test]
fn a_repeated_key_is_not_a_refusal_when_a_plan_is_admitted() {
    listed_over(Builder::number, &[1.0, 1.0]).expect("a plan whose `for` repeats a key is admitted");
}

/// The run-time rule does not move: the same plan, its route shown, ends
/// the Experience on `action.check` (the same ruling).
#[test]
fn a_repeated_key_still_ends_the_experience_when_its_rows_are_shown() {
    let plan = listed_over(Builder::number, &[1.0, 1.0]).expect("the plan loads");
    let StepResult { record, .. } = started(&plan);
    assert_eq!(record.ended(), Some(nux_machine::Ending::Fault(nux_machine::FaultCode::ActionCheck)));
}

/// Admission lays out every row of a `for` whose keys repeat, so it
/// counts the route's whole work: the same as for the same list whose keys
/// differ (the note on `load_plan`: each route is presented once, and one
/// that needs more than its share is refused). Two numbers of one size
/// mount, sort and measure alike, so the two works are equal.
#[test]
fn admission_counts_the_whole_work_of_a_route_whose_keys_repeat() {
    let repeated = listed_over(Builder::number, &[1.0, 1.0]).expect("the plan loads");
    let distinct = listed_over(Builder::number, &[1.0, 2.0]).expect("the plan loads");
    let (repeated_work, admitted) = nux_machine::admission_work(&repeated);
    admitted.expect("admitted");
    let (distinct_work, admitted) = nux_machine::admission_work(&distinct);
    admitted.expect("admitted");
    assert_eq!(repeated_work, distinct_work);
}

const FLIP: HandlerId = HandlerId(0);
const TURN: HandlerId = HandlerId(1);
const ADD: HandlerId = HandlerId(2);

/// A root slot `count`; a component `Row` with a number prop; and a
/// component `Sheet` with a number prop `total` (filled with `count`) and
/// own slots `open` (false) and `inner` (true), which `flip` and `turn`
/// toggle. Its regions, in order: `r0`, an `if open` held by its root
/// showing `panel` or `empty`; `r1`, an `if inner` held by `panel` showing
/// `deep`; `r2`, a `for` over `[1, 2]` held by `rows`, which sits beneath
/// `panel`; and `r3`, an `if false` showing `never`. `words` sits beneath
/// `panel` and `deep` is shown by `r1`, each bound to `text = total`;
/// `fragile` sits beneath `never`, bound to `none!`, which trips whenever
/// it is worked out. `add(by)` adds to `count`.
fn arms_plan() -> Plan {
    let mut b = Builder::new("app", "arms", 1);
    let num = b.number();
    let boolean = b.boolean();
    let count = b.slot("count", num, |e| {
        e.number(0.0);
    });
    let row = b.component("Row");
    b.value_prop(row, "value", num);
    let sheet = b.component("Sheet");
    let total = b.value_prop(sheet, "total", num);
    b.own_slot(sheet, "open", boolean, |e| {
        e.boolean(false);
    });
    b.own_slot(sheet, "inner", boolean, |e| {
        e.boolean(true);
    });
    let flip = b.component_action(sheet, "flip", &[], |e| {
        e.own(0).not().store_own(0);
    });
    let turn = b.component_action(sheet, "turn", &[], |e| {
        e.own(1).not().store_own(1);
    });
    let names = ["panel", "empty", "words", "deep", "rows", "never", "fragile", "flipper", "turner"];
    let [panel, empty, words, deep, rows, never, fragile, flipper, turner] = names.map(|name| b.object(sheet, name));
    let outer = b.region(
        sheet,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.own(0);
        },
        &[Arm::Object(panel), Arm::Object(empty)],
    );
    let shown = b.arm_of(outer, 0).unwrap();
    b.region(
        sheet,
        RegionKind::If,
        panel,
        |e| {
            e.own(1);
        },
        &[Arm::Object(deep)],
    );
    b.for_each(
        sheet,
        rows,
        num,
        |e| {
            e.number(1.0).number(2.0).list(2);
        },
        |e| {
            e.param(0);
        },
        Arm::Component(row, &[ArmFill::Value(&|e| {
            e.param(0);
        })]),
    );
    let gone = b.region(
        sheet,
        RegionKind::If,
        ObjectId(0),
        |e| {
            e.boolean(false);
        },
        &[Arm::Object(never)],
    );
    let away = b.arm_of(gone, 0).unwrap();
    b.under(sheet, rows, shown);
    b.under(sheet, words, shown);
    b.under(sheet, fragile, away);
    for object in [words, deep] {
        b.bind(sheet, object, "text", |e| {
            e.prop(total);
        });
    }
    b.bind(sheet, fragile, "text", |e| {
        e.none().unwrap();
    });
    b.on(sheet, flipper, "tap", &[], Does::Action(flip), &[]);
    b.on(sheet, turner, "tap", &[], Does::Action(turn), &[]);
    let add = b.action("add", &[("by", num)], &[count], |e| {
        e.slot(count).param(0).add().store(count);
    });
    b.handler(sheet, "add", &[("by", num)], add, &[&|e| {
        e.param(0);
    }]);
    let route = b.route("sheet", sheet, Presentation::Push);
    b.fill_value(route, total, |e| {
        e.slot(count);
    });
    let open = b.action("open", &[], &[], |e| {
        e.go(route, false);
    });
    let entry = b.entry(open, &[]);
    b.entry_on_event(entry, Place::Client, "go");
    load_plan(b.finish(), &Provides::nothing()).expect("the plan loads")
}

/// The writes of every `scene` effect, as text: `show r0 a1`,
/// `mount r2 1`, `set words 2` and so on.
fn said(run: &Run, effects: &[Effect]) -> Vec<String> {
    let t = run.plan.tables();
    let names = ["root", "panel", "empty", "words", "deep", "rows", "never", "fragile"];
    let object = |o: &ObjectId| names.get(o.0 as usize).copied().unwrap_or("other").to_owned();
    let key = |v: &Value| match v {
        Value::Number(n) => format!("{}", n.get()),
        other => format!("{other:?}"),
    };
    effects
        .iter()
        .filter_map(|effect| match effect {
            Effect::Scene { writes, .. } => Some(writes),
            _ => None,
        })
        .flatten()
        .map(|write| match write {
            Write::Hide { region, arm, .. } => format!("hide r{} a{arm}", region.0),
            Write::Reset { region, arm, .. } => format!("reset r{} a{arm}", region.0),
            Write::Show { region, arm, .. } => format!("show r{} a{arm}", region.0),
            Write::Mount { region, key: k, .. } => format!("mount r{} {}", region.0, key(k)),
            Write::Remove { region, key: k, .. } => format!("remove r{} {}", region.0, key(k)),
            Write::Set { object: o, key: k, value, .. } => {
                assert_eq!(t.string(*k), Some("text"));
                format!("set {} {}", object(o), key(value))
            }
            other => panic!("{other:?}"),
        })
        .collect()
}

#[test]
fn nothing_beneath_an_arm_that_is_not_showing_is_worked_out() {
    let mut run = Run::with(arms_plan());
    let effects = run.deliver(EventKind::Start {
        entry: EntryId(0),
        fields: vec![],
    });
    // Only the outer `if`'s second arm: nothing beneath `panel` is worked
    // out, and `fragile`, which would trip, never runs.
    assert_eq!(said(&run, &effects), ["show r0 a1"]);
    let sheet = run.top();
    let written = |run: &Run| run.view.of(sheet).unwrap().state.as_ref().unwrap().written.clone();
    assert_eq!(written(&run), vec![None, None, None]);
    // A change only hidden bindings read writes nothing.
    let effects = run.on_top(ADD, vec![n(2.0)]);
    assert_eq!(said(&run, &effects), Vec::<String>::new());
    // The arm shows: everything beneath it is worked out and written in
    // this step, the nested `if` and the `for` among it.
    let effects = run.on_top(FLIP, vec![]);
    assert_eq!(
        said(&run, &effects),
        ["hide r0 a1", "reset r0 a1", "mount r2 1", "mount r2 2", "show r0 a0", "show r1 a0", "set words 2", "set deep 2"]
    );
    // The nested arm hides and shows again: its binding is written again,
    // though its value did not change.
    let effects = run.on_top(TURN, vec![]);
    assert_eq!(said(&run, &effects), ["hide r1 a0", "reset r1 a0"]);
    assert_eq!(written(&run), vec![Some(n(2.0)), None, None]);
    let effects = run.on_top(TURN, vec![]);
    assert_eq!(said(&run, &effects), ["show r1 a0", "set deep 2"]);
    // The outer arm hides: the nested `if` hides and resets with it, the
    // `for`'s rows go, and what was written beneath it is forgotten.
    let effects = run.on_top(FLIP, vec![]);
    assert_eq!(
        said(&run, &effects),
        ["hide r0 a0", "hide r1 a0", "reset r0 a0", "reset r1 a0", "remove r2 1", "remove r2 2", "show r0 a1"]
    );
    assert_eq!(written(&run), vec![None, None, None]);
    assert_eq!(run.view.of(sheet).unwrap().state.as_ref().unwrap().showing, vec![Some(1), None, Some(0), None]);
    // While hidden nothing is written; shown again, the latest values are.
    let effects = run.on_top(ADD, vec![n(3.0)]);
    assert_eq!(said(&run, &effects), Vec::<String>::new());
    let effects = run.on_top(FLIP, vec![]);
    assert_eq!(
        said(&run, &effects),
        ["hide r0 a1", "reset r0 a1", "mount r2 1", "mount r2 2", "show r0 a0", "show r1 a0", "set words 5", "set deep 5"]
    );
    assert_eq!(run.instances(), vec![sheet]);
}

#[test]
fn follow_component_view_applies_changed_props_on_already_worked_view() {
    use nux_machine::{Environment, component_view, follow_component_view};

    let mut b = Builder::new("app", "follow-worked", 1);
    let text_ty = b.text();
    let card = b.component("Card");
    let _p_label = b.value_prop(card, "label", text_ty);
    b.own_slot(card, "derived", text_ty, |e| {
        e.prop(0);
    });
    let obj_label = b.object(card, "label_txt");
    let obj_derived = b.object(card, "derived_txt");
    b.bind(card, obj_label, "text", |e| {
        e.prop(0);
    });
    b.bind(card, obj_derived, "text", |e| {
        e.own(0);
    });
    let plan = load_plan(b.finish(), &Provides::nothing()).expect("plan loads");
    let env = Environment::default();
    let place = nux_machine::Place::default();

    // Work out an initial view directly with `component_view` (`fresh == false`).
    let (view1, nested1, _) =
        component_view(&plan, card, &[(0, Value::text("Old"))], &[], env.clone(), place).expect("initial view");
    assert!(!view1.fresh, "component_view returns an already-worked view");
    assert_eq!(view1.props[0], Value::text("Old"));
    assert_eq!(view1.slots[0], Value::text("Old"));

    // 1. Follow directly with a changed prop (`reevaluate_own = false`):
    //    prop updates to `"New"`, label binding emits `Set("New")`, own slot stays `"Old"`.
    let (view2, nested2, writes2, _) = follow_component_view(
        &plan,
        card,
        view1.clone(),
        nested1.clone(),
        10,
        &[(0, Value::text("New"))],
        &[],
        false,
        env.clone(),
        place,
    )
    .expect("follow with changed prop");
    assert_eq!(view2.props[0], Value::text("New"));
    assert_eq!(view2.slots[0], Value::text("Old"));
    assert!(
        writes2.iter().any(|w| matches!(w, Write::Set { object, value, .. } if *object == obj_label && *value == Value::text("New"))),
        "expected Set(label_txt = \"New\"), got {writes2:?}"
    );
    assert!(
        !writes2.iter().any(|w| matches!(w, Write::Set { object, .. } if *object == obj_derived)),
        "live own slot should not re-emit when reevaluate_own=false"
    );
    assert!(nested2.is_empty());

    // 2. Follow directly with a changed prop AND `reevaluate_own = true`:
    //    prop updates to `"Reeval"` AND `derived` initializer sees `"Reeval"` and emits `Set("Reeval")`.
    let (view3, _, writes3, _) = follow_component_view(
        &plan,
        card,
        view1,
        nested1,
        10,
        &[(0, Value::text("Reeval"))],
        &[],
        true,
        env,
        place,
    )
    .expect("follow with changed prop and reevaluate_own");
    assert_eq!(view3.props[0], Value::text("Reeval"));
    assert_eq!(view3.slots[0], Value::text("Reeval"));
    assert!(
        writes3.iter().any(|w| matches!(w, Write::Set { object, value, .. } if *object == obj_label && *value == Value::text("Reeval"))),
        "expected Set(label_txt = \"Reeval\"), got {writes3:?}"
    );
    assert!(
        writes3.iter().any(|w| matches!(w, Write::Set { object, value, .. } if *object == obj_derived && *value == Value::text("Reeval"))),
        "expected Set(derived_txt = \"Reeval\"), got {writes3:?}"
    );
}
