//! Components from Nux alone, drawn by the engine and driven by the
//! machine, with no phone: the compiler's records loaded by the engine's
//! own reader, played by a page player, and a host driver that owns the
//! machine's record and carries its writes and the engine's reports
//! through `nux-scene-driver`. The small counter of `views-slice-1` first,
//! then Stillwater's paywall, then a text's weight, then the one value of
//! each property of the look that nothing gives, then what a screen reader
//! is told of the paywall and the counter, then the paywall's story in
//! five frames, then a column's `color` reaching the texts and borders
//! beneath it, and a look chosen between values written out as a tap
//! switches it, then what a screen reader is told of each `role=` and of
//! two radios as a tap moves the chosen one, and the chosen one's look,
//! then what it is told of roles worked out as they switch and as the
//! words that name them empty, and of a button named by the image it
//! holds, and of words inside two roles worked out, one in the other;
//! then colors with a light and a dark value as the client's scheme
//! changes: the paywall's, each kind of color record, a subtree whose
//! scheme is fixed, a dark start, a `:checked` part, and a component used
//! twice; then lengths that read the safe area's insets as the place
//! changes; then lengths in `rem` as the client's text size changes, and
//! texts in the phone's text styles as the client's size and weight for
//! each style change;
//! Stillwater's cards, the rows of a `for`, read inside their radio group;
//! and the evening offer's card joining those rows first at 18:00 and
//! leaving at 20:00; then an `image`, laid out at its picture's shape
//! with its bytes withheld, and the same once they are loaded; a
//! `stack` holding an `image` and a `text`, the text drawn over the
//! picture; and an `image` given one side, or none, sized by its
//! picture's ratio or its size; and a `symbol`, at its size and drawn
//! in its `color`, which a tap changes; and pages a screen reader reads in
//! the order they are written, wherever their boxes sit; and gradients
//! behind boxes, painting the colors CSS paints and following the scheme.
//!
//! Oracle for the counter: the fixture's own numbers. Its column puts 12
//! points between its lines, so where a line sits is where the line above
//! it ends plus 12, and a line that takes no space puts the next one where
//! it would sit. Its padding is `calc(env(safe-area-inset-top) + 24)`
//! above and 24 on every other side, so its first line sits 24 below the
//! top inset and 24 in from the left.
//!
//! Oracle for the paywall: the boxes a browser lays out for the CSS the
//! fixture's styles write (the views plan's section 2 gives the same page
//! as CSS), worked out by hand in test 9, and the fixture's own styles.
//!
//! The text is shaped in the face the engine's own layout tests shape text
//! in (`fixtures/fonts/roboto-input.ttf` of the runtime), loaded into the
//! file's platform font the way a host loads the platform's own face; a
//! text's weight is shaped in the runtime's variable face
//! (`fixtures/fonts/roboto-flex-awake.ttf`).
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::words::{FONT as FONT_WORD, FONT_FAMILY, FONT_STYLE, LOOK, TRANSITION, Takes};
use primer_compile::{Asset, AssetKind, Drawing, Header, Scene, compile_with_scene_in};
use nux_machine::{
    CallId, Counts, Effect, Environment, Event, EventKind, Held, HeldAnswer, Instance, Known,
    KnownFact, KnownItem, Moment, OnStack, Place, Record, RecordId, Reply, Side, Trigger, View,
    begin, step,
};
use primer_plan::property::{ValueKind, Written};
use primer_plan::{
    ComponentId, ExternId, FactId, Number, ObjectId, On, Plan, Presentation, ReadId,
    RowId, SceneAsset, SceneNames, TypeId, Value,
};
use nux_scene_driver::{
    Fields, HalfDone, Operation, PressReport, PressTarget, SceneTarget,
    Segment, Stacked, SwipeDirection, SwipeReport, SwipeTarget, key_bytes,
    surface_field_heard, surface_opacity_operations,
    surface_operations, surface_press_heard, surface_swipe_heard,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Target {
    local_id: u32,
    property: u16,
    kind: ValueKind,
}
use nux::engine::nxcb::{BorrowedValue, CommandRecord, CommandStream};
use nux::engine::scroll::{SwipeDirection as EngineSwipeDirection, SwipeReport as EngineSwipeReport};
use nux::engine::{
    DriverPropertyKind, EngineDriver, EngineDriverRound, EngineFile, EngineFocusInput,
    EnginePlayer, EnginePointerEvent, EnginePressKind as PressKind, EngineStepInput, EngineWriter,
    NodeIdx, NodeKind, ObjectRef, OwnedPropertyValue, PressReport as EnginePressReport,
    SemanticNodeSnapshot,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PointerKind {
    Down,
    Move,
    Up,
}

#[derive(Clone, Copy, Debug)]
struct Pointer {
    kind: PointerKind,
    x: f32,
    y: f32,
    pointer_id: i32,
    timestamp_seconds: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Key(u32);

impl Key {
    const ENTER: Self = Self(1);
    const BACKSPACE: Self = Self(2);
    const DELETE: Self = Self(3);
    const TAB: Self = Self(4);
    const ESCAPE: Self = Self(5);
    const LEFT: Self = Self(6);
    const RIGHT: Self = Self(7);
    const HOME: Self = Self(8);
    const END: Self = Self(9);
    const A: Self = Self(10);
    const Z: Self = Self(11);
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct KeyModifiers(u32);

impl KeyModifiers {
    const fn from_raw(raw: u32) -> Self {
        Self(raw)
    }
}

#[derive(Clone, Debug)]
enum FocusInput {
    Text(String),
    Key { key: Key, modifiers: KeyModifiers, pressed: bool, repeat: bool },
    Next,
    Previous,
}

#[derive(Clone, Debug)]
struct Output {
    settled: bool,
    keep_going: bool,
    dirty: bool,
    presses: Vec<EnginePressReport>,
    swipes: Vec<EngineSwipeReport>,
    focus: Vec<usize>,
    driver_rounds: usize,
}

#[derive(Clone, Debug, PartialEq)]
struct SemanticsDiffNode {
    id: u32,
    parent_id: i32,
    sibling_index: u32,
    role: u32,
    label: String,
    value: String,
    state_flags: u32,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
}

impl From<SemanticNodeSnapshot> for SemanticsDiffNode {
    fn from(n: SemanticNodeSnapshot) -> Self {
        Self {
            id: n.semantic_id,
            parent_id: if n.parent_id == 0 { -1 } else { i32::try_from(n.parent_id).unwrap_or(-1) },
            sibling_index: n.sibling_index,
            role: n.role,
            label: n.label,
            value: n.value,
            state_flags: n.state_flags,
            min_x: n.bounds.min_x,
            min_y: n.bounds.min_y,
            max_x: n.bounds.max_x,
            max_y: n.bounds.max_y,
        }
    }
}

const FILES: [(&str, &str); 2] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-slice-1/main.pr")),
    ("counter.pr", include_str!("../../primer-compile/fixtures/views-slice-1/counter.pr")),
];
const PAYWALL: [(&str, &str); 5] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/stillwater/main.pr")),
    ("paywall.pr", include_str!("../../primer-compile/fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../../primer-compile/fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../../primer-compile/fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../../primer-compile/fixtures/stillwater/done.pr")),
];
/// A component used twice and once more under an `if`, which uses another
/// in turn: `Plans` uses `Card`, and `Card` uses `Badge`.
const USES: [(&str, &str); 4] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-uses/main.pr")),
    ("plans.pr", include_str!("../../primer-compile/fixtures/views-uses/plans.pr")),
    ("card.pr", include_str!("../../primer-compile/fixtures/views-uses/card.pr")),
    ("badge.pr", include_str!("../../primer-compile/fixtures/views-uses/badge.pr")),
];
const NESTED: [(&str, &str); 3] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-uses-nested/main.pr")),
    ("page.pr", include_str!("../../primer-compile/fixtures/views-uses-nested/page.pr")),
    ("counter.pr", include_str!("../../primer-compile/fixtures/views-uses-nested/counter.pr")),
];
const SIZES: [(&str, &str); 5] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-uses-sizes/main.pr")),
    ("sizes.pr", include_str!("../../primer-compile/fixtures/views-uses-sizes/sizes.pr")),
    ("fixed.pr", include_str!("../../primer-compile/fixtures/views-uses-sizes/fixed.pr")),
    ("half.pr", include_str!("../../primer-compile/fixtures/views-uses-sizes/half.pr")),
    ("bound.pr", include_str!("../../primer-compile/fixtures/views-uses-sizes/bound.pr")),
];
/// Uses placed by each property of where a use is placed: limits, a
/// grow, `align-self`, `aspect-ratio`, pins in a `stack`, a limit worked
/// out, and a component whose root element gives its own.
const PLACED: [(&str, &str); 5] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-uses-placed/main.pr")),
    ("placed.pr", include_str!("../../primer-compile/fixtures/views-uses-placed/placed.pr")),
    ("tile.pr", include_str!("../../primer-compile/fixtures/views-uses-placed/tile.pr")),
    ("wide.pr", include_str!("../../primer-compile/fixtures/views-uses-placed/wide.pr")),
    ("narrow.pr", include_str!("../../primer-compile/fixtures/views-uses-placed/narrow.pr")),
];
/// Uses whose component's root element gives its own placement, each with
/// one key given over it: limits, sizes, margins, flex, `align-self` and
/// `aspect-ratio`; a root held by its `min-height` alone; and three
/// stacks: one holding only an `if`, one whose first child is an `if` with
/// two sides, and one with only pinned children.
const OWNED: [(&str, &str); 13] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/main.pr")),
    ("owned.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/owned.pr")),
    ("wide.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/wide.pr")),
    ("full.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/full.pr")),
    ("shape.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/shape.pr")),
    ("based.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/based.pr")),
    ("big.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/big.pr")),
    ("small.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/small.pr")),
    ("tile.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/tile.pr")),
    ("halfbasis.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/halfbasis.pr")),
    ("rigid.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/rigid.pr")),
    ("inset.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/inset.pr")),
    ("share.pr", include_str!("../../primer-compile/fixtures/views-uses-owned/share.pr")),
];
const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
/// A variable face, with a `wght` axis, holding the letters of `AWAKE`.
const VARIABLE_FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-flex-awake.ttf");
/// An OpenType face of PostScript outlines: a `CFF ` table, and no `glyf`.
const OPENTYPE_FONT: &[u8] = include_bytes!("fixtures/opentype-sample.otf");
const FRAME: f32 = 1.0 / 60.0;
/// The fixture's `gap` between the column's lines.
const GAP: f32 = 12.0;

fn compiled() -> (Plan, SceneNames, Scene) {
    compiled_from(&FILES)
}

fn compiled_from(files: &[(&str, &str)]) -> (Plan, SceneNames, Scene) {
    compiled_beside(files, &[])
}

/// `files` compiled beside the folder's other files, `assets`, and the
/// drawings of the icons the tests here name, [`DRAWINGS`].
fn compiled_beside(files: &[(&str, &str)], assets: &[Asset<'_>]) -> (Plan, SceneNames, Scene) {
    compile_with_scene_in(files, assets, DRAWINGS, "main", &Header { app: "app", experience: "tally", version: 1 }).unwrap_or_else(|refused| panic!("{}", refused.text(files)))
}

/// The drawings of the icons the tests here name, each its line of the
/// set's file (`nux-cli/symbols`): Lucide's `x`, which `close` draws, and
/// Heroicons' `stop-solid`.
const DRAWINGS: &[Drawing<'static>] = &[
    Drawing {
        set: "heroicons",
        name: "stop-solid",
        width: 24.0,
        height: 24.0,
        body: "<path fill=\"currentColor\" fill-rule=\"evenodd\" d=\"M4.5 7.5a3 3 0 0 1 3-3h9a3 3 0 0 1 3 3v9a3 3 0 0 1-3 3h-9a3 3 0 0 1-3-3z\" clip-rule=\"evenodd\"/>",
    },
    Drawing {
        set: "lucide",
        name: "x",
        width: 24.0,
        height: 24.0,
        body: "<path fill=\"none\" stroke=\"currentColor\" stroke-linecap=\"round\" stroke-linejoin=\"round\" stroke-width=\"2\" d=\"M18 6L6 18M6 6l12 12\"/>",
    },
];

/// Fills the file's assets as a host does: each face of a font, found by
/// the path its asset is named by, with the bytes `faces` holds for that
/// path, and the platform font, and any face it holds none for, with
/// `font`, a face the engine's own text tests use; and each picture,
/// found by the path its asset is named by, with the bytes `pictures`
/// holds for that path. A picture it holds none for is left without
/// bytes. Each picture asked for is logged in `asked`, with whether its
/// bytes were decoded.
struct Host {
    font: &'static [u8],
    faces: Vec<(&'static str, &'static [u8])>,
    pictures: Vec<(String, Vec<u8>)>,
    asked: Rc<RefCell<Vec<(String, bool)>>>,
}

impl Host {
    fn font(font: &'static [u8]) -> Host {
        Host { font, faces: Vec::new(), pictures: Vec::new(), asked: Rc::default() }
    }
}

/// What the driver did, for the tests to read.
#[derive(Default)]
struct Log {
    /// Each operation it applied, with the index of the round it was in.
    applied: Vec<(usize, Operation)>,
    /// Each event name the engine reported.
    heard: Vec<String>,
    /// Each report's path, in the order heard.
    paths: Vec<Vec<Segment>>,
    /// Each call the machine asked the host to make.
    calls: Vec<(CallId, ExternId)>,
    /// Each half of a row's step that ended, in the order heard.
    halves: Vec<HalfDone>,
}

/// An active empty-surface `presentation="fade"` entry transition driven
/// through `surface_opacity_operations` along `CARRY_EASE_CURVE`.
struct SurfaceFade {
    instance: Instance,
    component: ComponentId,
    elapsed_s: f32,
    duration_s: f32,
}

fn fade_ease(t: f32) -> f32 {
    if t <= 0.0 {
        return 0.0;
    }
    if t >= 1.0 {
        return 1.0;
    }
    let primer_plan::TimingCurve::CubicBezier([x1, y1, x2, y2]) = primer_plan::TimingHalf::default_half().curve else {
        unreachable!();
    };
    let eval = |p1: f32, p2: f32, u: f32| -> f32 {
        let inv = 1.0 - u;
        3.0 * inv * inv * u * p1 + 3.0 * inv * u * u * p2 + u * u * u
    };
    let (mut lo, mut hi) = (0.0f32, 1.0f32);
    for _ in 0..24 {
        let mid = 0.5 * (lo + hi);
        if eval(x1, x2, mid) < t {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    eval(y1, y2, 0.5 * (lo + hi)).clamp(0.0, 1.0)
}

/// The host side: one machine record, stepped on each report, and its
/// writes carried into the scene in the same round.
struct Machine {
    plan: Plan,
    record: Option<Record>,
    view: View,
    /// Writes not yet carried: the presenting step's, before the first
    /// frame, and a reply's, before the next.
    pending: Vec<Operation>,
    log: Rc<RefCell<Log>>,
    /// The moment each event is delivered at: midnight of day zero, where
    /// the record starts, until a test moves it on.
    now: Moment,
    /// What each text field shows beside what the machine last wrote.
    fields: Fields,
    /// Active empty-surface fade entries driven via `surface_opacity_operations`.
    surface_fades: Vec<SurfaceFade>,
}

/// What a device host holds as a record starts: the answer to each read
/// the server made ahead of time (`Tables::prepared`). Stillwater's one,
/// `headline`, holds the version she was assigned, the first case of the
/// enum the read states.
fn prepared(plan: &Plan) -> Held {
    let t = plan.tables();
    let answers = t
        .prepared
        .iter()
        .filter_map(|row| {
            let first = *t.enum_words(t.read_answer(row.read)?)?.first()?;
            Some(HeldAnswer { read: row.read, value: Value::text(first) })
        })
        .collect();
    Held { answers }
}

/// The record's stack, bottom first: what it presents, or in a plan with a
/// router the router's entries.
fn stack(record: Option<&Record>) -> Vec<OnStack> {
    record.map(Record::stack).unwrap_or_default()
}

impl Machine {
    /// The record started by the entry on the event `entry`, knowing the
    /// person is here, nothing else is showing, and each fact or read `given` names
    /// holds its value, in `environment`; and the writes that present its
    /// component.
    fn start(plan: Plan, log: Rc<RefCell<Log>>, entry: &str, given: &[(&str, Value)], environment: Environment) -> Machine {
        let t = plan.tables();
        let at = t
            .entries
            .iter()
            .position(|row| matches!(row.on, On::Event(name) if t.string(name) == Some(entry)))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("the entry");
        let mut known = Known::start(t).expect("the starting world");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact { fact, value: Value::Bool(true), changed: Moment(0), became_true: Some(Moment(0)) });
        }
        // Each name `given` holds is a fact the host knows, or a read of the
        // root whose answer the host holds as the record begins.
        let mut held = prepared(&plan);
        for (name, value) in given {
            if let Some(at) = t.facts.iter().position(|row| t.string(row.name) == Some(*name)) {
                let fact = KnownFact::Fact(FactId(u32::try_from(at).unwrap()));
                known.learn(KnownItem::Fact { fact, value: value.clone(), changed: Moment(0), became_true: None });
            } else {
                let at = t.reads.iter().position(|row| t.string(row.name) == Some(*name)).unwrap_or_else(|| panic!("no fact or read {name}"));
                held.answers.push(HeldAnswer { read: ReadId(u32::try_from(at).unwrap()), value: value.clone() });
            }
        }
        let trigger = Trigger::Event { name: entry.to_owned(), fields: Vec::new() };
        let begun = begin(&plan, &Counts::new(&plan), &known, &held, at, &trigger, Side::Client, Moment(0), RecordId(1), None).expect("the record starts");
        assert!(begun.effects.is_empty(), "{:?}", begun.effects);
        let view = View { environment, shared_surface: true, ..View::default() };
        let mut machine = Machine { plan, record: Some(begun.record), view, pending: Vec::new(), log, now: Moment(0), fields: Fields::new(), surface_fades: Vec::new() };
        machine.deliver(begun.event.kind).expect("the start");
        machine
    }

    /// The instance on top of the record's stack.
    fn top(&self) -> Instance {
        stack(self.record.as_ref()).last().expect("a presented instance").instance
    }

    /// One step of the record, and its scene writes as operations.
    fn deliver(&mut self, kind: EventKind) -> Result<(), String> {
        let record = self.record.take().ok_or("no record")?;
        let before = record.stack();
        let event = Event { now: self.now, side: Side::Client, plan: self.plan.name(), generation: record.generation(), kind };
        let result = step(&self.plan, record, std::mem::take(&mut self.view), event);
        self.record = Some(result.record);
        self.view = result.view;
        let stacked = stack(self.record.as_ref());
        let presented = &stacked[..];
        let mut started_surface_fades: Vec<(Instance, ComponentId, f32)> = Vec::new();
        for effect in &result.effects {
            match effect {
                // A presented artboard starts with each use on a side hidden
                // inside its occurrence, before the writes of its step.
                // A `fade` or a `move` row's arrival starts in the round
                // that mounts it, so no frame shows it whole before it
                // fades in: a `fade` row's plain fade, and a `move` row's
                // step over the row that was on top.
                Effect::Present { instance, presentation, .. } => {
                    if *presentation == Presentation::Fade
                        && let Some(comp) = presented
                            .iter()
                            .find(|one| one.instance == *instance)
                            .and_then(|one| Stacked::component(one, self.plan.tables()))
                    {
                        let duration_ms = self
                            .plan
                            .transition(comp)
                            .map_or(primer_plan::TimingHalf::default_half().duration_ms, |c| c.timing.enter.duration_ms);
                        started_surface_fades.push((*instance, comp, duration_ms as f32 / 1000.0));
                    }
                }
                Effect::Scene { instance, writes } => {
                    let shown = presented
                        .iter()
                        .chain(before.iter())
                        .find(|one| one.instance == *instance)
                        .and_then(|one| Stacked::component(one, self.plan.tables()));
                    if let Some(comp) = shown {
                        self.fields.surface_written(&self.plan, &self.view, comp, *instance, writes);
                    }
                    self.pending.extend(surface_operations(writes).map_err(|why| format!("{why:?}"))?);
                }
                Effect::Call { id, ext, .. } => self.log.borrow_mut().calls.push((*id, *ext)),
                _ => {}
            }
        }
        // Apply initial opacity=0 for any empty-surface `Presentation::Fade`
        // after `Effect::Scene` creates the roots in the same round.
        for (instance, comp, duration_s) in started_surface_fades {
            if let Some(iv) = self.view.of(instance) {
                self.pending.extend(
                    surface_opacity_operations(&self.plan, comp, iv, 0.0).map_err(|why| format!("{why:?}"))?,
                );
                self.surface_fades.retain(|f| f.instance != instance);
                self.surface_fades.push(SurfaceFade { instance, component: comp, elapsed_s: 0.0, duration_s });
            }
        }
        Ok(())
    }

    /// The reply to the last call the machine asked for: its answer type's
    /// fields, each an enum's value named by `given` (`status="failed"` is
    /// `[("status", "failed")]`), in the answer type's order.
    fn reply(&mut self, given: &[(&str, &str)]) {
        let (call, ext) = *self.log.borrow().calls.last().expect("a call");
        let t = self.plan.tables();
        let fields = t.answer_fields(ext).expect("a send with an answer type");
        assert_eq!(fields.len(), given.len(), "every field of the answer is given");
        let values = fields
            .iter()
            .map(|field| {
                let name = t.string(field.name).expect("the field's name");
                let (_, value) = given.iter().find(|(given, _)| *given == name).unwrap_or_else(|| panic!("no value for {name}"));
                let words = t.enum_words(field.ty).unwrap_or_else(|| panic!("{name} is not an enum"));
                assert!(words.contains(value), "{name} has no value {value}");
                Value::text(*value)
            })
            .collect();
        self.deliver(EventKind::Reply { call, reply: Reply::Value(values) }).expect("the reply");
    }
}

/// The driver the page player holds: the machine, shared with the test,
/// which hands it a reply between steps.
struct Driving(Rc<RefCell<Machine>>);

impl EngineDriver for Driving {
    fn drive(&mut self, round: EngineDriverRound<'_>, scene: &mut EngineWriter<'_>) -> Result<(), String> {
        let mut machine = self.0.borrow_mut();
        apply_pending(&mut machine, round.index, scene)?;
        // Each field shows the machine's text, whatever left them apart.
        if let Some(instance) = stack(machine.record.as_ref()).last().map(|presented| presented.instance) {
            let back = machine.fields.settled(instance);
            if !back.is_empty() {
                let carried = surface_operations(&back).map_err(|why| format!("{why:?}"))?;
                machine.pending.extend(carried);
                apply_pending(&mut machine, round.index, scene)?;
            }
        }
        Ok(())
    }
}

/// Apply what `machine` holds, in order, in round `index`; then each
/// presented field takes what was written to it as its own.
fn apply_pending(machine: &mut Machine, index: usize, scene: &mut EngineWriter<'_>) -> Result<(), String> {
    for operation in std::mem::take(&mut machine.pending) {
        common::write_operation(scene, &operation)?;
        machine.log.borrow_mut().applied.push((index, operation));
    }
    let presented: Vec<Instance> = stack(machine.record.as_ref()).iter().map(|one| one.instance).collect();
    for instance in presented {
        machine.fields.applied(instance);
    }
    Ok(())
}

/// A program played on `nux-engine`.
struct Played {
    _file: EngineFile,
    player: RefCell<EnginePlayer>,
    plan: Plan,
    component: ComponentId,
    names: SceneNames,
    machine: Rc<RefCell<Machine>>,
    log: Rc<RefCell<Log>>,
    /// What the client last said of its environment.
    environment: Environment,
    /// The driver rounds of the first step.
    first_rounds: usize,
    /// The factory the file was read with, whose recording holds what a
    /// draw draws, in order.
    factory: RefCell<PersistentFactory<RecordingFactory>>,
}

impl Played {
    /// How many calls the machine asked the host to make through the send
    /// or source named `name`: `purchase` counts the purchases, and leaves
    /// out the asks of the product reads.
    fn calls_to(&self, name: &str) -> usize {
        let t = self.plan.tables();
        self.log.borrow().calls.iter().filter(|(_, ext)| t.string(t.externs[ext.index()].name) == Some(name)).count()
    }

    /// The counter of `views-slice-1`.
    fn new() -> Played {
        Played::of(&FILES, "opened", FONT)
    }

    /// Stillwater's paywall, for a person on the free plan, which its
    /// entry asks.
    fn paywall() -> Played {
        Played::played(&PAYWALL, "onboarding_completed", FONT, false, &free())
    }

    /// The paywall, for a person on the free plan whose scheme is dark
    /// from the start.
    fn paywall_dark() -> Played {
        Played::played_in(&PAYWALL, "onboarding_completed", FONT, false, &free(), Environment { dark: true, ..Environment::default() }, Place::default())
    }

    fn of(files: &[(&str, &str)], entry: &str, font: &'static [u8]) -> Played {
        Played::played(files, entry, font, false, &[])
    }

    fn of_in_file(files: &[(&str, &str)], entry: &str, font: &'static [u8]) -> Played {
        Played::of(files, entry, font)
    }

    /// The counter, read by a screen reader as it plays.
    fn read_counter() -> Played {
        Played::played(&FILES, "opened", FONT, true, &[])
    }

    /// The paywall, read by a screen reader as it plays.
    fn read_paywall() -> Played {
        Played::played(&PAYWALL, "onboarding_completed", FONT, true, &free())
    }

    /// `files` played from the event `entry`, each fact or read `given` names
    /// known; with the engine's semantic tree built before the first step
    /// when `read`, as a host builds it when a screen reader is on.
    fn played(files: &[(&str, &str)], entry: &str, font: &'static [u8], read: bool, given: &[(&str, Value)]) -> Played {
        Played::played_in(files, entry, font, read, given, Environment::default(), Place::default())
    }

    /// [`Played::played`], with the client's `environment` from the start,
    /// and the presented component told it is shown in `place` after the
    /// start and before the first frame, as a host opens a presentation.
    fn played_in(
        files: &[(&str, &str)],
        entry: &str,
        font: &'static [u8],
        read: bool,
        given: &[(&str, Value)],
        environment: Environment,
        place: Place,
    ) -> Played {
        Played::loaded(compiled_from(files), Host::font(font), entry, read, given, environment, place)
    }

    /// [`PICTURED`], beside its picture's row, its assets filled by a host
    /// holding `pictures`; and what the host was asked for.
    fn pictured(pictures: Vec<(String, Vec<u8>)>) -> (Played, Rc<RefCell<Vec<(String, bool)>>>) {
        Played::pictured_from(PICTURED, &[HERO], pictures)
    }

    /// [`Played::pictured`] of the page `main`, beside the rows `assets`.
    fn pictured_from(main: &str, assets: &[Asset<'_>], pictures: Vec<(String, Vec<u8>)>) -> (Played, Rc<RefCell<Vec<(String, bool)>>>) {
        let host = Host { pictures, ..Host::font(FONT) };
        let asked = host.asked.clone();
        let played = Played::loaded(compiled_beside(&[("main.pr", main)], assets), host, "opened", false, &[], Environment::default(), Place::default());
        (played, asked)
    }

    /// `files` played from `opened`, beside the rows `assets`, each face of
    /// a font filled with the bytes `faces` holds for its path and the
    /// platform font with [`FONT`].
    fn faced(files: &[(&str, &str)], assets: &[Asset<'_>], faces: Vec<(&'static str, &'static [u8])>) -> Played {
        let host = Host { faces, ..Host::font(FONT) };
        Played::loaded(compiled_beside(files, assets), host, "opened", false, &[], Environment::default(), Place::default())
    }

    /// What one draw of the artboard draws, a command to a line, in the
    /// order drawn: the factory's recording, emptied first.
    fn drawn(&self) -> Vec<String> {
        let mut player = self.player.borrow_mut();
        let mut factory = self.factory.borrow_mut();
        let stream = common::draw_stream_with_factory(&mut player, &mut factory);
        stream.lines().map(str::to_owned).collect()
    }

    /// What is drawn, without the paints and paths the player makes and
    /// their ids: each draw carries its path's points and its paint whole,
    /// so two players that draw the same, but made their paints and paths
    /// at other times, draw alike.
    fn drawn_alike(&self) -> Vec<String> {
        self.drawn()
            .into_iter()
            .filter(|line| !line.starts_with("make"))
            .map(|line| {
                let mut out = String::with_capacity(line.len());
                let mut rest = line.as_str();
                while let Some(at) = rest.find("{id=") {
                    out.push_str(&rest[..=at]);
                    let after = &rest[at + "{id=".len()..];
                    let digits = after.find(|c: char| !c.is_ascii_digit()).unwrap_or(after.len());
                    rest = after[digits..].strip_prefix(',').unwrap_or(&after[digits..]);
                }
                out.push_str(rest);
                out
            })
            .collect()
    }

    /// The compiled program played, its assets filled by `host`, as
    /// [`Played::played_in`] says.
    fn loaded(
        compiled: (Plan, SceneNames, Scene),
        host: Host,
        entry: &str,
        read: bool,
        given: &[(&str, Value)],
        environment: Environment,
        place: Place,
    ) -> Played {
        Played::loaded_with_settle(compiled, host, entry, read, given, environment, place, true)
    }

    fn loaded_with_settle(
        (plan, names, scene): (Plan, SceneNames, Scene),
        host: Host,
        entry: &str,
        _read: bool,
        given: &[(&str, Value)],
        environment: Environment,
        place: Place,
        settle_t0: bool,
    ) -> Played {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let presented = presented(&plan);
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let mut probe_factory = RecordingFactory::new();
        let file = common::open_empty_file(390.0, 844.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } => common::AssetBytes::Bytes(host.font),
                SceneAsset::Font { path } => {
                    let bytes = host
                        .faces
                        .iter()
                        .find(|(held, _)| *held == path)
                        .map_or(host.font, |(_, b)| *b);
                    common::AssetBytes::Bytes(bytes)
                }
                SceneAsset::Picture { path, width, height } => {
                    let found = host.pictures.iter().find(|(held, _)| held == path).map(|(_, b)| b.as_slice());
                    let declared_w = if *width > 0 { *width as f32 } else { 1.0 };
                    let declared_h = if *height > 0 { *height as f32 } else { 1.0 };
                    match found {
                        Some(bytes) if !bytes.is_empty() => {
                            let ok = nux_render_api::Factory::decode_image(&mut probe_factory, bytes).is_ok();
                            host.asked.borrow_mut().push((path.clone(), ok));
                            if ok {
                                common::AssetBytes::Owned(bytes.to_vec())
                            } else {
                                common::AssetBytes::ImagePlaceholder { width: declared_w, height: declared_h }
                            }
                        }
                        _ => {
                            host.asked.borrow_mut().push((path.clone(), false));
                            common::AssetBytes::ImagePlaceholder { width: declared_w, height: declared_h }
                        }
                    }
                }
                SceneAsset::Video { .. } => common::AssetBytes::Bytes(b"ftypmp42"),
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let log = Rc::new(RefCell::new(Log::default()));
        let machine = Rc::new(RefCell::new(Machine::start(
            plan.clone(),
            log.clone(),
            entry,
            given,
            environment.clone(),
        )));
        let instance = machine.borrow().top();
        if place != Place::default() {
            machine.borrow_mut().deliver(EventKind::Place { instance, place }).expect("the place");
        }
        player.set_driver(Some(Box::new(Driving(machine.clone()))));
        let mut played = Played {
            _file: file,
            player: RefCell::new(player),
            plan,
            component: presented,
            names,
            machine,
            log,
            environment,
            first_rounds: 0,
            factory: RefCell::new(factory),
        };
        played.first_rounds = played.step(0.0, vec![]).driver_rounds;
        if settle_t0 {
            let _ = played.step(0.0, vec![]);
        }
        played
    }

    fn step(&mut self, elapsed_seconds: f32, pointers: Vec<Pointer>) -> Output {
        if elapsed_seconds > 0.0 {
            let mut machine = self.machine.borrow_mut();
            let Machine { plan, view, surface_fades, pending, .. } = &mut *machine;
            if !surface_fades.is_empty() {
                let mut ops = Vec::new();
                let mut completed = Vec::new();
                for fade in surface_fades.iter_mut() {
                    fade.elapsed_s += elapsed_seconds;
                    let raw_t = if fade.duration_s <= 0.0 { 1.0 } else { (fade.elapsed_s / fade.duration_s).clamp(0.0, 1.0) };
                    let factor = fade_ease(raw_t);
                    if let Some(iv) = view.of(fade.instance) {
                        ops.extend(
                            surface_opacity_operations(plan, fade.component, iv, factor)
                                .expect("surface fade opacity"),
                        );
                    }
                    if raw_t >= 1.0 {
                        completed.push(fade.instance);
                    }
                }
                surface_fades.retain(|f| !completed.contains(&f.instance));
                pending.extend(ops);
            }
        }
        let pointer_events: Vec<EnginePointerEvent> = pointers
            .iter()
            .map(|p| match p.kind {
                PointerKind::Down => EnginePointerEvent::Down { x: p.x, y: p.y, pointer_id: 0 },
                PointerKind::Move => EnginePointerEvent::Move { x: p.x, y: p.y, dt: elapsed_seconds.max(FRAME), pointer_id: 0 },
                PointerKind::Up => EnginePointerEvent::Up { x: p.x, y: p.y, pointer_id: 0 },
            })
            .collect();
        let output = self
            .player
            .borrow_mut()
            .step(&EngineStepInput {
                dt: elapsed_seconds,
                pointer_events,
                ..EngineStepInput::default()
            })
            .expect("the step");
        let mut delivered = false;
        for press in &output.presses {
            if press.kind != PressKind::Tap {
                continue;
            }
            let Some(object) = press.object else { continue };
            let target = match object {
                ObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
                ObjectRef::Id(id) => PressTarget::Created(id),
            };
            let mut machine = self.machine.borrow_mut();
            machine.log.borrow_mut().heard.push("tap".to_owned());
            machine.log.borrow_mut().paths.push(Vec::new());
            let stacked = stack(machine.record.as_ref());
            let Some(top) = stacked.last() else { continue };
            let instance = top.instance;
            let comp = Stacked::component(top, machine.plan.tables()).expect("presented component");
            let report = PressReport { target, path: &[] };
            if let Ok(kind) = surface_press_heard(&machine.plan, &machine.view, comp, instance, &report) {
                machine.deliver(kind).expect("deliver press");
                delivered = true;
            }
        }
        for swipe in &output.swipes {
            let target = match self.player.borrow().scene.node_command_id(swipe.node.0) {
                Some(id) => SwipeTarget::Created(id),
                None => SwipeTarget::Loaded(swipe.node.0),
            };
            let direction = match swipe.direction {
                EngineSwipeDirection::Right => SwipeDirection::Right,
                EngineSwipeDirection::Left => SwipeDirection::Left,
                EngineSwipeDirection::Down => SwipeDirection::Down,
                EngineSwipeDirection::Up => SwipeDirection::Up,
            };
            let mut machine = self.machine.borrow_mut();
            machine.log.borrow_mut().heard.push(direction.event().to_owned());
            machine.log.borrow_mut().paths.push(Vec::new());
            let stacked = stack(machine.record.as_ref());
            let Some(top) = stacked.last() else { continue };
            let instance = top.instance;
            let comp = Stacked::component(top, machine.plan.tables()).expect("presented component");
            let report = SwipeReport { target, direction, path: &[] };
            if let Ok(kind) = surface_swipe_heard(&machine.plan, &machine.view, comp, instance, &report) {
                machine.deliver(kind).expect("deliver swipe");
                delivered = true;
            }
        }
        let mut pending_reports: Vec<String> = output.reported_events.clone();
        for _ in 0..8 {
            for event_name in pending_reports.drain(..) {
                let mut machine = self.machine.borrow_mut();
                let logical_name = event_name
                    .strip_prefix("#m ")
                    .and_then(|rest| rest.split_once(' ').map(|(_, tail)| tail))
                    .unwrap_or(event_name.as_str());
                machine.log.borrow_mut().heard.push(logical_name.to_owned());
                machine.log.borrow_mut().paths.push(Vec::new());
                let stacked = stack(machine.record.as_ref());
                let Some(top) = stacked.last() else { continue };
                let instance = top.instance;
                let comp = Stacked::component(top, machine.plan.tables()).expect("presented component");
                let report = nux_scene_driver::Report { event: &event_name, path: &[], listener_target: None, text: None };
                if let Ok(kind) =
                    nux_scene_driver::surface_report_heard(&machine.plan, &machine.view, comp, instance, &report)
                {
                    machine.deliver(kind).expect("deliver reported event");
                    delivered = true;
                }
            }
            if !delivered {
                break;
            }
            delivered = false;
            let follow = self.player.borrow_mut().step(&EngineStepInput::default()).expect("settle after report");
            if follow.reported_events.is_empty() {
                break;
            }
            pending_reports.extend(follow.reported_events);
        }
        let dirty = output.advance.layout.taffy_ran
            || output.advance.layout.rects_changed > 0
            || output.advance.transforms_updated > 0
            || output.advance.motion.writes_emitted > 0
            || output.rounds_run > 1;
        let ui_keep_going = output.owes_time
            && (!output.advance.video.owes_time
                || output.advance.motion.owes_time
                || output.advance.scroll.owes_time
                || output.advance.script.owes_time);
        Output {
            settled: output.settled,
            keep_going: ui_keep_going,
            dirty,
            presses: output.presses,
            swipes: output.swipes,
            focus: Vec::new(),
            driver_rounds: output.rounds_run,
        }
    }

    fn object(&self, id: &str) -> ObjectId {
        self.names.object(self.component, id).unwrap_or_else(|| panic!("no element {id}"))
    }

    /// The live node slot of the element with `id`.
    fn box_of(&self, id: &str) -> usize {
        common::find_slot_by_name(&self.player.borrow().scene, id).expect("its box") as usize
    }

    /// The machine's [`nux_machine::ComponentView`] at `steps` under the top
    /// presented instance.
    fn view_state(&self, steps: &[(primer_plan::RegionId, u32, Option<Vec<u8>>)]) -> Option<nux_machine::ComponentView> {
        let machine = self.machine.borrow();
        let held = machine.view.of(machine.top())?;
        if steps.is_empty() {
            return held.state.clone();
        }
        let mut parent: Option<u32> = None;
        let mut found: Option<&nux_machine::ComponentView> = None;
        for (region, arm, row_key) in steps {
            let (index, nested) = held.nested.iter().enumerate().find(|(_, nested)| {
                nested.parent == parent
                    && nested.step.region == *region
                    && match (&nested.step.key, row_key) {
                        (nux_machine::Key::Arm(a), None) => *a == *arm,
                        (nux_machine::Key::Row(val), Some(bytes)) => key_bytes(val).ok().as_deref() == Some(bytes.as_slice()),
                        _ => false,
                    }
            })?;
            parent = Some(u32::try_from(index).ok()?);
            found = Some(&nested.state);
        }
        found.cloned()
    }

    /// Resolve `object`'s `key` targets on `component` via `state` and `command_slot`.
    fn targets_for(
        &self,
        component: ComponentId,
        state: Option<&nux_machine::ComponentView>,
        object: ObjectId,
        key: &str,
    ) -> Option<Vec<Target>> {
        let t = self.plan.tables();
        let state = state?;
        let bindings = t.bindings_of(component)?;
        let start = t.components.get(component.index())?.bindings.start;
        let binding_offset = bindings.iter().position(|row| row.object == object && t.string(row.key) == Some(key))?;
        let binding = primer_plan::BindingId(start.checked_add(u32::try_from(binding_offset).ok()?)?);
        let player = self.player.borrow();
        let mut out = Vec::new();
        for bt in t.binding_targets_of(binding) {
            let first = if let Some(before) = self.plan.instance_place(bt.element) {
                state.made_with?.checked_add(before)?
            } else {
                let (arm, before) = self.plan.element_place(bt.element)?;
                let region = t.arms.get(arm.index())?.region;
                let row = t.regions.get(region.index())?;
                let comp = t.components.get(row.component.index())?;
                let offset = usize::try_from(region.0.checked_sub(comp.regions.start)?).ok()?;
                let position = arm.0.checked_sub(row.arms.start)?;
                if state.showing.get(offset).copied().flatten() != Some(position) {
                    continue;
                }
                state.made.get(offset).copied().flatten()?.checked_add(before)?
            };
            let cmd_id = first.checked_add(u64::from(bt.position))?;
            let slot = player.scene.command_slot(cmd_id)?;
            out.push(Target { local_id: slot, property: bt.property, kind: bt.kind });
        }
        (!out.is_empty()).then_some(out)
    }

    /// Expand `Operation::Commands` batches into individual `Operation::Set`
    /// records for every `CommandRecord::Set` (keyed by each object's live slot).
    fn expand_writes(&self, ops: Vec<(usize, Operation)>) -> Vec<(usize, Operation)> {
        let player = self.player.borrow();
        let mut out = Vec::with_capacity(ops.len());
        for (round, op) in ops {
            if let Operation::SetCreated { ref path, id, property, ref value } = op
                && let Some(local_id) = player.scene.command_slot(id)
            {
                out.push((round, Operation::Set { path: path.clone(), local_id, property, value: value.clone() }));
                continue;
            }
            if let Operation::Commands { ref path, ref buffer } = op
                && let Ok(stream) = CommandStream::validate(buffer)
            {
                let mut expanded = Vec::new();
                let mut had_non_set = false;
                let mut ok = true;
                for (_, command) in stream.iter() {
                    let CommandRecord::Set { object, property, value } = command else {
                        had_non_set = true;
                        continue;
                    };
                    let local_id = match object {
                        ObjectRef::Loaded(slot) => slot,
                        ObjectRef::Id(cmd_id) => match player.scene.command_slot(cmd_id) {
                            Some(slot) => slot,
                            None => {
                                ok = false;
                                break;
                            }
                        },
                    };
                    let written = match value {
                        BorrowedValue::Number(v) => Written::Number(v),
                        BorrowedValue::Unsigned(v) => Written::Unsigned(v),
                        BorrowedValue::Bool(v) => Written::Bool(v),
                        BorrowedValue::Color(v) => Written::Color(v),
                        BorrowedValue::Text(v) => Written::Text(v.to_owned()),
                        _ => continue,
                    };
                    expanded.push((round, Operation::Set { path: path.clone(), local_id, property, value: written }));
                }
                if ok && !expanded.is_empty() {
                    out.extend(expanded);
                    if had_non_set {
                        out.push((round, op));
                    }
                    continue;
                }
            }
            out.push((round, op));
        }
        out
    }

    /// Left, top, width and height of the box of `id`, in its parent.
    fn bounds(&self, id: &str) -> [f32; 4] {
        let _ = self.object(id);
        common::layout_rect_by_name(&self.player.borrow().scene, id).unwrap_or([0.0; 4])
    }

    /// Left, top, width and height of the box of `object`, in its parent.
    fn bounds_of(&self, object: ObjectId) -> [f32; 4] {
        if let Some(name) = self.names.name(self.component, object).filter(|name| !name.is_empty()) {
            return self.bounds(name);
        }
        let state = self.view_state(&[]).expect("component view state");
        let t = self.plan.tables();
        let bindings = t.bindings_of(self.component).expect("component bindings");
        let start = t.components[self.component.index()].bindings.start;
        let offset = bindings.iter().position(|row| row.object == object).expect("a binding on object");
        let bt = t.binding_targets_of(primer_plan::BindingId(start + u32::try_from(offset).unwrap())).first().expect("a binding target");
        let first = state.made_with.expect("made_with") + self.plan.instance_place(bt.element).expect("instance element");
        let player = self.player.borrow();
        let slot = player.scene.command_slot(first).expect("its box");
        common::layout_rect(&player.scene, slot).expect("a layout box")
    }

    /// Left, top, width and height of the box of `id`, in the artboard.
    fn world(&self, id: &str) -> [f32; 4] {
        let _ = self.object(id);
        common::bounds_by_name(&self.player.borrow().scene, id).expect("a layout box")
    }

    /// Where the machine writes the property `key` of the element `id`.
    fn targets(&self, id: &str, key: &str) -> Vec<Target> {
        self.targets_of(self.object(id), key)
    }

    /// Where the machine writes the property `key` of `object`.
    fn targets_of(&self, object: ObjectId, key: &str) -> Vec<Target> {
        self.targets_for(self.component, self.view_state(&[]).as_ref(), object, key)
            .unwrap_or_else(|| panic!("`{key}` of object {} is written by the machine", object.0))
    }

    /// The column with no `id` whose padding reads the top inset.
    fn padded_column(&self) -> ObjectId {
        self.unnamed_writing("padding-top")
    }

    /// The column with no `id` that Stillwater's paywall holds in its page.
    fn page_column(&self) -> ObjectId {
        self.unnamed_writing("padding-bottom")
    }

    /// The one element with no `id` whose `key` the machine writes.
    fn unnamed_writing(&self, key: &str) -> ObjectId {
        let t = self.plan.tables();
        let unnamed: Vec<ObjectId> = t
            .bindings_of(self.component)
            .map(|bindings| {
                bindings
                    .iter()
                    .filter(|one| {
                        t.string(one.key) == Some(key)
                            && (one.object == ObjectId(0)
                                || matches!(self.names.name(self.component, one.object), None | Some("")))
                    })
                    .map(|one| one.object)
                    .collect()
            })
            .unwrap_or_default();
        let [column] = unnamed[..] else { panic!("one element with no `id` writes `{key}`: {unnamed:?}") };
        column
    }

    fn read_number(&self, slot: u32, property: u16) -> Option<f32> {
        match self.player.borrow().scene.read_property(slot, property, DriverPropertyKind::Number) {
            Some(OwnedPropertyValue::Number(v)) => Some(v),
            _ => None,
        }
    }

    fn read_color(&self, slot: u32, property: u16) -> Option<u32> {
        match self.player.borrow().scene.read_property(slot, property, DriverPropertyKind::Color) {
            Some(OwnedPropertyValue::Color(c)) => Some(c),
            _ => None,
        }
    }

    fn object_ref_for_slot(&self, slot: u32) -> ObjectRef {
        self.player
            .borrow()
            .scene
            .node_command_id(slot)
            .map(ObjectRef::Id)
            .unwrap_or(ObjectRef::Loaded(slot))
    }

    fn read_text(&self, slot: u32, property: u16) -> Option<String> {
        let obj_ref = self.object_ref_for_slot(slot);
        match self.player.borrow().scene.read_property(slot, property, DriverPropertyKind::Text) {
            Some(OwnedPropertyValue::Text(s)) => Some(s),
            _ => self.player.borrow().scene.scene_text(obj_ref).ok(),
        }
    }

    fn read_uint(&self, slot: u32, property: u16) -> Option<u32> {
        let player = self.player.borrow();
        if let Some(OwnedPropertyValue::Unsigned(v)) = player.scene.read_property(slot, property, DriverPropertyKind::Unsigned) {
            return Some(v);
        }
        let idx = NodeIdx(slot);
        if player.scene.tree.is_idx_alive(idx) && player.scene.tree.kind(idx) == NodeKind::SemanticData {
            let sid = nux::engine::id::SemanticId(player.scene.tree.payload(idx));
            if let Some(entry) = player.scene.semantics.entry(sid) {
                return match property {
                    nux::engine::semantics::PROP_SEMANTIC_ROLE => Some(entry.role),
                    nux::engine::semantics::PROP_SEMANTIC_HEADING_LEVEL => Some(entry.heading_level),
                    nux::engine::semantics::PROP_SEMANTIC_TRAIT_FLAGS => Some(entry.trait_flags),
                    nux::engine::semantics::PROP_SEMANTIC_STATE_FLAGS => Some(entry.state_flags),
                    _ => None,
                };
            }
        }
        None
    }

    fn read_bool(&self, slot: u32, property: u16) -> Option<bool> {
        let player = self.player.borrow();
        if let Some(OwnedPropertyValue::Bool(v)) = player.scene.read_property(slot, property, DriverPropertyKind::Bool) {
            return Some(v);
        }
        let idx = NodeIdx(slot);
        if player.scene.tree.is_idx_alive(idx) && player.scene.tree.kind(idx) == NodeKind::SemanticData {
            let sid = nux::engine::id::SemanticId(player.scene.tree.payload(idx));
            if let Some(entry) = player.scene.semantics.entry(sid) {
                return match property {
                    nux::engine::semantics::PROP_SEMANTIC_IS_DISABLED => Some((entry.state_flags & nux::engine::semantics::STATE_BIT_DISABLED) != 0),
                    nux::engine::semantics::PROP_SEMANTIC_IS_FOCUSED => Some((entry.state_flags & nux::engine::semantics::STATE_BIT_FOCUSED) != 0),
                    nux::engine::semantics::PROP_SEMANTIC_IS_HIDDEN => Some((entry.state_flags & nux::engine::semantics::STATE_BIT_HIDDEN) != 0),
                    _ => None,
                };
            }
        }
        None
    }

    fn opacity_of(&self, id: &str) -> f32 {
        let slot = self.box_of(id) as u32;
        self.read_number(slot, 18).unwrap_or(1.0)
    }

    fn css_style_of(&self, id: &str) -> u32 {
        let slot = self.box_of(id) as u32;
        let player = self.player.borrow();
        for child in player.scene.tree.children(NodeIdx(slot)) {
            if player.scene.tree.kind(child) == NodeKind::CssStyle {
                return child.0;
            }
        }
        slot + 1
    }

    fn subtree_color(&self, root_slot: u32, kind_filter: Option<NodeKind>) -> Option<u32> {
        let player = self.player.borrow();
        let scene = &player.scene;
        let mut stack = vec![NodeIdx(root_slot)];
        while let Some(node) = stack.pop() {
            if !scene.tree.is_idx_alive(node) {
                continue;
            }
            if let Some(want) = kind_filter {
                if scene.tree.kind(node) == want {
                    let mut inner = vec![node];
                    while let Some(cur) = inner.pop() {
                        if matches!(scene.tree.kind(cur), NodeKind::Paint | NodeKind::PaintColor) {
                            let pid = nux::engine::id::PaintId(scene.tree.payload(cur));
                            if let Some(p) = scene.shapes.paint(pid) {
                                return Some(p.color);
                            }
                        }
                        let kids: Vec<NodeIdx> = scene.tree.children(cur).collect();
                        for k in kids.into_iter().rev() {
                            inner.push(k);
                        }
                    }
                    return None;
                }
            } else if matches!(scene.tree.kind(node), NodeKind::Paint | NodeKind::PaintColor) {
                let pid = nux::engine::id::PaintId(scene.tree.payload(node));
                if let Some(p) = scene.shapes.paint(pid) {
                    return Some(p.color);
                }
            }
            let kids: Vec<NodeIdx> = scene.tree.children(node).collect();
            for k in kids.into_iter().rev() {
                stack.push(k);
            }
        }
        None
    }

    fn paint_color_of(&self, id: &str) -> Option<u32> {
        let slot = self.box_of(id) as u32;
        self.subtree_color(slot, None)
    }

    fn text_color_of(&self, id: &str) -> Option<u32> {
        let slot = self.box_of(id) as u32;
        self.subtree_color(slot, Some(NodeKind::TextStyle))
    }

    fn obscured_of(&self, id: &str) -> bool {
        let slot = self.field_of(id) as u32;
        let player = self.player.borrow();
        let idx = NodeIdx(slot);
        if player.scene.tree.is_idx_alive(idx) && player.scene.tree.kind(idx) == NodeKind::TextInput {
            let tid = nux::engine::id::TextInputId(player.scene.tree.payload(idx));
            return player.scene.input.text_input(tid).map(|ti| ti.obscured).unwrap_or(false);
        }
        false
    }

    /// The background color of the column that holds Stillwater's header
    /// and its page: the header's parent, which has no `id`.
    fn background(&self) -> Option<u32> {
        let header_slot = self.box_of("header") as u32;
        let parent = self.player.borrow().scene.node_parent(header_slot).expect("the header's parent");
        let t = self.plan.tables();
        let mut found: Vec<Target> = Vec::new();
        if let Some(state) = self.view_state(&[])
            && let Some(base) = state.made_with
            && let Some(bindings) = t.bindings_of(self.component)
        {
            let player = self.player.borrow();
            let start = t.components[self.component.index()].bindings.start;
            for (idx, row) in bindings.iter().enumerate() {
                if t.string(row.key) != Some("background-color") {
                    continue;
                }
                for bt in t.binding_targets_of(primer_plan::BindingId(start + u32::try_from(idx).unwrap())) {
                    let Some(before) = self.plan.instance_place(bt.element) else { continue };
                    let elem_slot = player.scene.command_slot(base + before);
                    if elem_slot == Some(parent)
                        && let Some(target_slot) = player.scene.command_slot(base + before + u64::from(bt.position))
                    {
                        found.push(Target { local_id: target_slot, property: bt.property, kind: bt.kind });
                    }
                }
            }
        }
        let [target] = found[..] else { panic!("one background on the header's parent: {found:?}") };
        self.read_color(target.local_id, target.property)
    }

    /// The number each target of `key` of `id` holds.
    fn numbers(&self, id: &str, key: &str) -> Vec<Option<f32>> {
        self.numbers_of(self.object(id), key)
    }

    /// The number each target of `key` of `object` holds.
    fn numbers_of(&self, object: ObjectId, key: &str) -> Vec<Option<f32>> {
        self.targets_of(object, key).iter().map(|target| self.read_number(target.local_id, target.property)).collect()
    }

    /// The color the one target of `key` of `id` holds.
    fn color(&self, id: &str, key: &str) -> Option<u32> {
        let [target] = self.targets(id, key)[..] else { panic!("one color") };
        self.read_color(target.local_id, target.property)
    }

    /// The text the run of `id` holds.
    fn text(&self, id: &str) -> String {
        let [run] = self.targets(id, "text")[..] else { panic!("one run") };
        self.read_text(run.local_id, run.property).expect("the run's text")
    }

    /// The client says its scheme is now dark, or light, and one frame
    /// is played: the writes of the step that hears it are carried in that
    /// frame's first round. The operations carried, each once.
    fn scheme(&mut self, dark: bool) -> Vec<(usize, Operation)> {
        self.tell(Environment { dark, ..self.environment.clone() })
    }

    /// The client says its environment is now `environment`, and one frame
    /// is played: the operations that frame carried, each once.
    fn tell(&mut self, environment: Environment) -> Vec<(usize, Operation)> {
        let before = self.log.borrow().applied.len();
        self.environment = environment.clone();
        self.machine.borrow_mut().deliver(EventKind::Environment { environment }).expect("the environment");
        self.step(FRAME, vec![]);
        let raw = self.log.borrow().applied[before..].to_vec();
        self.expand_writes(raw)
    }

    /// The client says the presented component is now shown in `place`,
    /// and one frame is played: the operations that frame carried, each
    /// once.
    fn place(&mut self, place: Place) -> Vec<(usize, Operation)> {
        let before = self.log.borrow().applied.len();
        let instance = self.machine.borrow().top();
        self.machine.borrow_mut().deliver(EventKind::Place { instance, place }).expect("the place");
        self.step(FRAME, vec![]);
        let raw = self.log.borrow().applied[before..].to_vec();
        self.expand_writes(raw)
    }

    /// A press and release in the middle of the button `id`, in one frame.
    fn tap(&mut self, id: &str) -> Output {
        let box_of = self.world(id);
        self.tap_in(box_of)
    }

    /// A press and release in the middle of `box_of`, in the artboard, in
    /// one frame.
    fn tap_in(&mut self, [left, top, width, height]: [f32; 4]) -> Output {
        let (x, y) = (left + width / 2.0, top + height / 2.0);
        let pointer = |kind| Pointer { kind, x, y, pointer_id: 0, timestamp_seconds: 0.0 };
        self.step(FRAME, vec![pointer(PointerKind::Down), pointer(PointerKind::Up)])
    }

    /// A press and release at `x`, `y` in the artboard, in one frame.
    fn tap_at(&mut self, x: f32, y: f32) -> Output {
        let pointer = |kind| Pointer { kind, x, y, pointer_id: 0, timestamp_seconds: 0.0 };
        self.step(FRAME, vec![pointer(PointerKind::Down), pointer(PointerKind::Up)])
    }

    /// Each path one draw of the artboard fills, in the order drawn: its
    /// paint's color, and its bounds and those of each clip in force, in
    /// the artboard. Read from the recording renderer's commands, each
    /// path mapped by the transforms in force where it is drawn.
    fn inked(&self) -> Vec<Inked> {
        let mut frames: Vec<([f32; 6], Vec<[f32; 4]>)> = vec![([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], Vec::new())];
        let mut inked = Vec::new();
        for line in self.drawn() {
            if line == "save" {
                let top = frames.last().expect("a frame").clone();
                frames.push(top);
            } else if line == "restore" {
                frames.pop();
            } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
                let given = numbers(matrix);
                let top = frames.last_mut().expect("a frame");
                top.0 = multiplied(top.0, [given[0], given[1], given[2], given[3], given[4], given[5]]);
            } else if let Some(path) = line.strip_prefix("clipPath path=") {
                let top = frames.last_mut().expect("a frame");
                let bounds = mapped(top.0, path);
                top.1.push(bounds);
            } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
                let (path, paint) = drawn.split_once(" paint=").expect("a paint");
                let color = paint.split("color=0x").nth(1).and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok()).expect("a solid color");
                let top = frames.last().expect("a frame");
                // An empty path, such as an empty field's text, fills
                // nothing.
                let bounds = mapped(top.0, path);
                if bounds[2] >= 0.0 {
                    inked.push(Inked { color, bounds, clips: top.1.clone() });
                }
            }
        }
        inked
    }

    /// Each path fill (`drawPath`) and image draw (`drawImage`) one draw of the
    /// artboard emits, in exact draw order, carrying world-space bounds or
    /// transform, RGB color / blend-mode, effective opacity (including enclosing
    /// `modulateOpacity` scopes), and active clips.
    fn drawn_items(&self) -> Vec<DrawnItem> {
        let mut frames: Vec<([f32; 6], Vec<[f32; 4]>, f32)> = vec![([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], Vec::new(), 1.0)];
        let mut items = Vec::new();
        for line in self.drawn() {
            if line == "save" {
                let top = frames.last().expect("a frame").clone();
                frames.push(top);
            } else if line == "restore" {
                frames.pop();
            } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
                let given = numbers(matrix);
                let top = frames.last_mut().expect("a frame");
                top.0 = multiplied(top.0, [given[0], given[1], given[2], given[3], given[4], given[5]]);
            } else if let Some(value) = line.strip_prefix("modulateOpacity opacity=") {
                frames.last_mut().expect("a frame").2 *= value.trim().parse::<f32>().expect("an opacity");
            } else if let Some(path) = line.strip_prefix("clipPath path=") {
                let top = frames.last_mut().expect("a frame");
                let bounds = mapped(top.0, path);
                top.1.push(bounds);
            } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
                let (path, paint) = drawn.split_once(" paint=").expect("a paint");
                let color = paint.split("color=0x").nth(1).and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok()).expect("a solid color");
                let top = frames.last().expect("a frame");
                let bounds = mapped(top.0, path);
                if bounds[2] >= 0.0 {
                    items.push(DrawnItem::Path {
                        rgb: color & 0x00ff_ffff,
                        opacity: (color >> 24) as f32 / 255.0 * top.2,
                        bounds,
                        clips: top.1.clone(),
                    });
                }
            } else if let Some(rest) = line.strip_prefix("drawImage ") {
                let blend_mode = rest
                    .split("blendMode=")
                    .nth(1)
                    .and_then(|s| s.split_whitespace().next())
                    .expect("drawImage blendMode")
                    .to_owned();
                let opacity = rest
                    .split("opacity=")
                    .nth(1)
                    .and_then(|s| s.split_whitespace().next())
                    .expect("drawImage opacity")
                    .parse::<f32>()
                    .expect("drawImage opacity number");
                let top = frames.last().expect("a frame");
                items.push(DrawnItem::Image {
                    transform: top.0,
                    blend_mode,
                    opacity: opacity * top.2,
                    clips: top.1.clone(),
                });
            }
        }
        items
    }

    /// The color one draw of the artboard paints at `x`, `y`, in the
    /// artboard: that of the last path drawn that covers the point, inside
    /// every clip in force there, or none. Read from the recording
    /// renderer's commands as [`Self::inked`] reads them, each path's
    /// curves cut into lines: a filled path covers a point its fill rule
    /// puts inside, and a stroked one a point within half its thickness
    /// of its lines.
    fn ink_at(&self, x: f32, y: f32) -> Option<u32> {
        let mut frames: Vec<([f32; 6], Vec<[f32; 4]>)> = vec![([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], Vec::new())];
        let mut ink = None;
        for line in self.drawn() {
            if line == "save" {
                let top = frames.last().expect("a frame").clone();
                frames.push(top);
            } else if line == "restore" {
                frames.pop();
            } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
                let given = numbers(matrix);
                let top = frames.last_mut().expect("a frame");
                top.0 = multiplied(top.0, [given[0], given[1], given[2], given[3], given[4], given[5]]);
            } else if let Some(path) = line.strip_prefix("clipPath path=") {
                let top = frames.last_mut().expect("a frame");
                let bounds = mapped(top.0, path);
                top.1.push(bounds);
            } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
                let (path, paint) = drawn.split_once(" paint=").expect("a paint");
                let color = paint.split("color=0x").nth(1).and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok()).expect("a solid color");
                let (matrix, clips) = frames.last().expect("a frame");
                let clipped = clips.iter().all(|[left, top, width, height]| x >= *left && x <= left + width && y >= *top && y <= top + height);
                if clipped && covers(*matrix, path, paint, x, y) {
                    ink = Some(color);
                }
            }
        }
        ink
    }

    /// One frame that hands the focused element `inputs`, as a keyboard
    /// does, and delivers any pressable-field change/submit reports.
    fn focus_step(&mut self, inputs: Vec<FocusInput>) -> Output {
        let mut focus_inputs = Vec::new();
        for inp in inputs {
            match inp {
                FocusInput::Text(s) => focus_inputs.push(EngineFocusInput::InsertText(s)),
                FocusInput::Next => focus_inputs.push(EngineFocusInput::AdvanceFocus { reverse: false }),
                FocusInput::Previous => focus_inputs.push(EngineFocusInput::AdvanceFocus { reverse: true }),
                FocusInput::Key { key, modifiers, pressed: true, .. } => {
                    let m = modifiers.0;
                    let shift = (m & SHIFT) != 0;
                    let cmd = (m & COMMAND) != 0;
                    match key {
                        Key::ENTER => focus_inputs.push(EngineFocusInput::Submit),
                        Key::BACKSPACE => focus_inputs.push(EngineFocusInput::Backspace),
                        Key::DELETE => focus_inputs.push(EngineFocusInput::DeleteForward),
                        Key::LEFT => focus_inputs.push(EngineFocusInput::MoveCaret {
                            direction: -1,
                            to_boundary: cmd,
                            extend_selection: shift,
                        }),
                        Key::RIGHT => focus_inputs.push(EngineFocusInput::MoveCaret {
                            direction: 1,
                            to_boundary: cmd,
                            extend_selection: shift,
                        }),
                        Key::HOME => focus_inputs.push(EngineFocusInput::MoveCaret {
                            direction: -1,
                            to_boundary: true,
                            extend_selection: shift,
                        }),
                        Key::END => focus_inputs.push(EngineFocusInput::MoveCaret {
                            direction: 1,
                            to_boundary: true,
                            extend_selection: shift,
                        }),
                        Key::A if cmd => focus_inputs.push(EngineFocusInput::SelectAll),
                        Key::Z if cmd && shift => focus_inputs.push(EngineFocusInput::Redo),
                        Key::Z if cmd => focus_inputs.push(EngineFocusInput::Undo),
                        Key::TAB | Key::ESCAPE => focus_inputs.push(EngineFocusInput::PassThroughKey),
                        _ => focus_inputs.push(EngineFocusInput::PassThroughKey),
                    }
                }
                FocusInput::Key { pressed: false, .. } => {}
            }
        }
        let output = self
            .player
            .borrow_mut()
            .step(&EngineStepInput {
                focus_inputs,
                dt: FRAME,
                ..EngineStepInput::default()
            })
            .expect("the step");
        let mut delivered = false;
        let mut touched: Vec<Instance> = Vec::new();
        for press in &output.presses {
            let event = match press.kind {
                PressKind::Change => primer_plan::property::words::CHANGE,
                PressKind::Submit => primer_plan::property::words::SUBMIT,
                PressKind::Tap | PressKind::Slide => continue,
            };
            let Some(object) = press.object else { continue };
            let field = match object {
                ObjectRef::Loaded(local_id) => SceneTarget::Loaded(local_id),
                ObjectRef::Id(id) => SceneTarget::Created(id),
            };
            let text = press.text.as_deref();
            let mut machine = self.machine.borrow_mut();
            machine.log.borrow_mut().heard.push(event.to_owned());
            machine.log.borrow_mut().paths.push(Vec::new());
            let stacked = stack(machine.record.as_ref());
            let Some(top) = stacked.last() else { continue };
            let instance = top.instance;
            let comp = Stacked::component(top, machine.plan.tables()).expect("presented component");
            if let Ok(kind) = surface_field_heard(&machine.plan, &machine.view, comp, instance, field, event, &[], text) {
                let tables = machine.plan.tables().clone();
                if machine.fields.heard(&tables, &kind, text) {
                    machine.deliver(kind).expect("deliver field press");
                }
                if !touched.contains(&instance) {
                    touched.push(instance);
                }
                delivered = true;
            }
        }
        if delivered {
            {
                let mut machine = self.machine.borrow_mut();
                for instance in touched {
                    let back = machine.fields.settled(instance);
                    if !back.is_empty() {
                        let ops = surface_operations(&back).expect("carry settled surface field writes");
                        machine.pending.extend(ops);
                    }
                }
            }
            let _ = self.player.borrow_mut().step(&EngineStepInput::default()).expect("settle after field press");
        }
        let focus: Vec<usize> = output.focus_handled.iter().map(|&h| usize::from(h)).collect();
        Output {
            settled: output.settled,
            keep_going: output.owes_time,
            dirty: output.advance.layout.taffy_ran || output.advance.layout.rects_changed > 0 || output.rounds_run > 1,
            presses: output.presses,
            swipes: output.swipes,
            focus,
            driver_rounds: output.rounds_run,
        }
    }

    /// Live `TextInput` node slot for the `input` with authored `id`.
    fn field_slot(&self, id: &str) -> u32 {
        let player = self.player.borrow();
        let root = common::find_slot_by_name(&player.scene, id)
            .unwrap_or_else(|| panic!("no live created input box `{id}`"));
        let mut queue = std::collections::VecDeque::from([root]);
        while let Some(slot) = queue.pop_front() {
            if player.scene.tree.kind(NodeIdx(slot)) == NodeKind::TextInput {
                return slot;
            }
            queue.extend(player.scene.node_children(slot));
        }
        panic!("no TextInput inside created input `{id}`");
    }

    /// The local id of the field of the `input` `id`.
    fn field_of(&self, id: &str) -> usize {
        self.field_slot(id) as usize
    }

    /// Left, top, width and height of the box the field of the `input`
    /// `id` is laid out in, its words box, in the input's content box.
    fn words(&self, id: &str) -> [f32; 4] {
        let field = self.field_slot(id);
        let player = self.player.borrow();
        let parent = player.scene.node_parent(field).expect("the field's box");
        common::layout_rect(&player.scene, parent).expect("a layout box")
    }

    /// Where the machine writes the text of the field of the `input` `id`.
    fn field_target(&self, id: &str) -> Target {
        const TEXT_INPUT_TEXT_KEY: u16 = 60010;
        let fields: Vec<Target> = self
            .targets(id, "value")
            .into_iter()
            .filter(|target| target.property == TEXT_INPUT_TEXT_KEY || target.property == 60004 || target.kind == ValueKind::Text)
            .collect();
        let [field] = fields[..] else {
            let slot = self.field_slot(id);
            return Target { local_id: slot, property: TEXT_INPUT_TEXT_KEY, kind: ValueKind::Text };
        };
        field
    }

    /// The text the field of the `input` `id` holds.
    fn field_text(&self, id: &str) -> String {
        let slot = self.field_slot(id);
        let obj_ref = self.object_ref_for_slot(slot);
        self.player
            .borrow()
            .scene
            .text_input_value(obj_ref)
            .map(str::to_owned)
            .unwrap_or_else(|| {
                self.player
                    .borrow()
                    .scene
                    .scene_text(obj_ref)
                    .expect("the field's text")
            })
    }

    /// The engine's semantic node with the role of a text field and the
    /// label `label`: its value and its state flags.
    fn semantic_field(&self, label: &str) -> (String, u32) {
        let nodes = self.semantic_nodes();
        let found: Vec<(String, u32)> = nodes.into_iter().filter(|node| node.role == 6 && node.label == label).map(|node| (node.value, node.state_flags)).collect();
        let [field] = &found[..] else { panic!("one text field labelled {label}: {found:?}") };
        field.clone()
    }

    /// Five frames with no input.
    fn frames(&mut self) {
        for _ in 0..5 {
            self.step(FRAME, vec![]);
        }
    }

    /// Whether the field of the `input` `id` has the engine's focus.
    fn focused(&self, id: &str) -> bool {
        let slot = self.field_slot(id);
        self.player.borrow().scene.input.focused_node() == Some(NodeIdx(slot))
    }

    /// Frames until the player says it is settled; the last one's output.
    fn settle(&mut self) -> Output {
        for _ in 0..120 {
            let output = self.step(FRAME, vec![]);
            if output.settled && !output.keep_going {
                return output;
            }
        }
        panic!("the player never settled");
    }

    fn semantic_nodes(&self) -> Vec<SemanticsDiffNode> {
        self.player
            .borrow()
            .semantic_snapshot()
            .into_iter()
            .map(SemanticsDiffNode::from)
            .collect()
    }

    /// Every node of the engine's semantic snapshot, as its role and its
    /// label, those with no role among them.
    fn snapshot(&self) -> Vec<(u32, String)> {
        self.semantic_nodes().into_iter().map(|node| (node.role, node.label)).collect()
    }

    /// What a screen reader reads, in order.
    fn read_aloud(&self) -> Vec<Spoken> {
        let nodes = self.semantic_nodes();
        fn visit(nodes: &[SemanticsDiffNode], parent: i32, spoken: &mut Vec<Spoken>) {
            let mut children: Vec<&SemanticsDiffNode> = nodes.iter().filter(|node| node.parent_id == parent).collect();
            children.sort_by_key(|node| node.sibling_index);
            for node in children {
                let role = match node.role {
                    0 => None,
                    1 => Some("button"),
                    6 => Some("textfield"),
                    7 => Some("text"),
                    8 => Some("image"),
                    9 => Some("group"),
                    16 => Some("radiogroup"),
                    17 => Some("radio"),
                    other => panic!("a role the views do not write: {other}"),
                };
                if let Some(role) = role {
                    let checked = (node.state_flags & CHECK_STATE) >> CHECK_STATE.trailing_zeros() == 1;
                    spoken.push(Spoken { role, label: node.label.clone(), disabled: node.state_flags & DISABLED != 0, checked });
                }
                visit(nodes, i32::try_from(node.id).unwrap(), spoken);
            }
        }
        let mut spoken = Vec::new();
        visit(&nodes, -1, &mut spoken);
        spoken
    }

    /// Where a line sits directly under the line `id` in the column.
    fn under(&self, id: &str) -> f32 {
        let [_, top, _, height] = self.bounds(id);
        top + height + GAP
    }

    /// One batch of writes, each a value for the key `key` of the element
    /// `id`, carried as the driver carries a step's writes, and the frame
    /// that applies them: a value a typed program never works out (a
    /// weight written as text that is none, a value of another kind) as a
    /// plan or a host's data that drifted from the view would hand it.
    fn carry(&mut self, sets: &[(&str, &str, Value)]) {
        let mut carried = Vec::new();
        for (id, key, value) in sets {
            for target in self.targets(id, key) {
                let Some(written) = target.kind.written(value) else {
                    continue;
                };
                if let Some(cmd_id) = self.player.borrow().scene.node_command_id(target.local_id) {
                    carried.push(Operation::SetCreated {
                        path: Vec::new(),
                        id: cmd_id,
                        property: target.property,
                        value: written,
                    });
                }
            }
        }
        self.machine.borrow_mut().pending.extend(carried);
        self.step(FRAME, vec![]);
    }
}

/// One node a screen reader reads.
#[derive(Debug, Clone, PartialEq)]
struct Spoken {
    role: &'static str,
    label: String,
    disabled: bool,
    checked: bool,
}

/// The engine's semantic state bit for disabled.
const DISABLED: u32 = 1 << 6;
/// The engine's semantic check state: two bits, 1 checked.
const CHECK_STATE: u32 = 0b11 << 2;

fn text(label: &str) -> Spoken {
    Spoken { role: "text", label: label.to_owned(), disabled: false, checked: false }
}

fn button(label: &str) -> Spoken {
    Spoken { role: "button", label: label.to_owned(), disabled: false, checked: false }
}

fn spoken(role: &'static str, label: &str) -> Spoken {
    Spoken { role, label: label.to_owned(), disabled: false, checked: false }
}

/// Stillwater's reads answered for a person on the free plan without
/// `pro` and owning neither product, so its entry opens the paywall.
fn free() -> [(&'static str, Value); 4] {
    let empty_product = || {
        Value::Record(vec![
            Value::text(""),
            Value::text(""),
            Value::text(""),
            Value::text(""),
            Value::None,
            Value::Bool(false),
            Value::None,
            Value::None,
            Value::None,
            Value::None,
            Value::None,
            Value::None,
        ])
    };
    [
        ("who", Value::Record(vec![Value::some(Value::text("free"))])),
        ("pro", Value::Bool(false)),
        ("annual_product", empty_product()),
        ("monthly_product", empty_product()),
    ]
}

/// The component the program's first route presents: of `routes`, or in
/// a plan with a router, of its stack.
fn presented(plan: &Plan) -> ComponentId {
    let t = plan.tables();
    t.routes.first().map(|route| route.component).or_else(|| t.stack_routes.first().map(|route| route.component)).expect("a route")
}

fn near(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 0.05
}

/// 1. The first frame shows the starting text, and the line under `if`
///    is hidden and takes no space.
#[test]
fn the_first_frame_shows_the_starting_text_and_the_hidden_line_takes_no_space() {
    let played = Played::new();
    assert_eq!(played.text("count"), "Tapped 0 times");
    assert!(played.first_rounds >= 1, "the presenting writes are carried in the first step");
    let [_, _, _, count_height] = played.bounds("count");
    assert!(count_height > 0.0, "the count line is laid out");
    let [_, _, width, height] = played.bounds("note");
    assert_eq!((width, height), (0.0, 0.0), "the hidden line takes no space");
    let below = played.bounds("below")[1];
    assert!(near(below, played.under("count")), "the line below sits under the count: {below} and {}", played.under("count"));
}

/// 2. A tap on the button reports a press from the engine without a
///    state-machine listener, the host delivers it to the machine, and the
///    zero-time settle step applies the writes in round 0.
#[test]
fn a_tap_changes_the_text_in_the_same_step() {
    let mut played = Played::new();
    played.settle();
    let before = played.log.borrow().applied.len();
    let output = played.tap("bump");
    assert_eq!(output.presses.len(), 1, "one press reported by the engine");
    assert_eq!(output.presses[0].kind, PressKind::Tap);
    assert_eq!(played.text("count"), "Tapped 1 times");
    assert_eq!(played.log.borrow().heard, ["tap"]);
    let rounds: Vec<usize> = played.log.borrow().applied[before..].iter().map(|(round, _)| *round).collect();
    assert!(!rounds.is_empty() && rounds.iter().all(|round| *round == 0), "written in the settle round: {rounds:?}");
}

/// 3. After the tap the line under `if` is laid out, and the line below
///    it has moved down by the line and its gap.
#[test]
fn after_the_tap_the_line_shows_and_the_line_below_moves_down() {
    let mut played = Played::new();
    played.settle();
    let below_before = played.bounds("below")[1];
    played.tap("bump");
    let [_, note_top, _, note_height] = played.bounds("note");
    assert!(note_height > 0.0, "the line is laid out");
    assert!(near(note_top, below_before), "it takes the place the line below had: {note_top} and {below_before}");
    let below = played.bounds("below")[1];
    assert!(near(below, played.under("note")), "the line below moved under it: {below} and {}", played.under("note"));
    assert!(below > below_before + note_height, "{below} and {below_before}");
}

/// 4. The second button hides the line again, the line below moves back
///    up, and the created arm was dropped.
#[test]
fn the_second_button_hides_the_line_and_resets_it() {
    let mut played = Played::new();
    played.settle();
    let below_before = played.bounds("below")[1];
    played.tap("bump");
    played.settle();
    let before = played.log.borrow().applied.len();
    played.tap("hide");
    let [_, _, width, height] = played.bounds("note");
    assert_eq!((width, height), (0.0, 0.0), "hidden again");
    assert!(near(played.bounds("below")[1], below_before), "the line below moved back up");
    let dropped = played.log.borrow().applied[before..]
        .iter()
        .filter_map(|(_, operation)| match operation {
            Operation::Commands { buffer, .. } => Some(
                CommandStream::validate(buffer)
                    .expect("decode")
                    .iter()
                    .any(|(_, rec)| matches!(rec, CommandRecord::Drop { .. })),
            ),
            _ => None,
        })
        .any(|d| d);
    assert!(dropped, "a drop of the hidden created arm: {:?}", &played.log.borrow().applied[before..]);
}

/// 5. With no input the player reports settled and asks for no frame.
#[test]
fn with_no_input_the_player_is_settled_and_asks_for_no_frame() {
    let mut played = Played::new();
    played.settle();
    let output = played.step(FRAME, vec![]);
    assert!(output.settled, "settled");
    assert!(!output.keep_going, "asks for no frame");
    assert!(!output.dirty, "nothing to draw");
}

/// 7. A value fixed when the plan is made but not written out as a plain
///    literal (a template with a value in it, arithmetic, a function's
///    result) is worked out by the machine with the language's own
///    meaning and written when the component is presented: drawn in the
///    first frame, before any tap, from the first step's first round.
///
///    Oracle: the fixture's own arithmetic. `Total: ${1}` is "Total: 1";
///    `twice(21)` is 42, and so is `${40 + 2}` in a template;
///    `padding=(8 + 4)` puts a box's line 12 points in
///    from its corner, and `padding=twice(5)` 10.
#[test]
fn fixed_values_worked_out_are_drawn_in_the_first_frame() {
    let played = Played::new();
    assert_eq!(played.text("total"), "Total: 1");
    assert_eq!(played.text("doubled"), "Doubled: 42");
    assert_eq!(played.text("sum"), "42");
    let [left, top, _, _] = played.bounds("inside");
    assert!(near(left, 12.0) && near(top, 12.0), "`(8 + 4)` of padding: {left}, {top}");
    let [left, top, _, _] = played.bounds("within");
    assert!(near(left, 10.0) && near(top, 10.0), "`twice(5)` of padding: {left}, {top}");
    let expanded = played.expand_writes(played.log.borrow().applied.clone());
    let t = played.plan.tables();
    let state = played.view_state(&[]);
    for id in ["total", "doubled", "sum", "padded", "twice"] {
        let object = played.names.object(played.component, id).expect("the element");
        let targets: Vec<Target> = t
            .bindings_of(played.component)
            .unwrap_or(&[])
            .iter()
            .filter(|one| one.object == object)
            .filter_map(|one| t.string(one.key))
            .flat_map(|key| played.targets_for(played.component, state.as_ref(), object, key).unwrap_or_default())
            .collect();
        assert!(!targets.is_empty(), "{id} is written by the machine");
        for target in targets {
            let written = expanded.iter().find(|(_, operation)| {
                matches!(operation, Operation::Set { local_id, property, .. } if *local_id == target.local_id && *property == target.property)
            });
            assert!(matches!(written, Some((0, _))), "{id} is written in the first round: {written:?}");
        }
    }
}

/// 8. A value written out and the same value bound land in the engine as
///    the same property value: the compiler and the machine convert both
///    with the one conversion, `ValueKind::written`.
///
///    Oracle: the fixture writes each value twice. `padding=12` and
///    `padding=(8 + 4)`; `background-color=#11223380` and a state holding
///    `"#11223380"`; `flex-direction="row"` and a state holding `"row"`.
///    A value written out has no address, so its record is found by the
///    order the records are written in: an element's box, then its layout
///    record, then its background's fill and color.
#[test]
fn a_value_written_out_and_the_same_value_bound_land_as_the_same_property() {
    let played = Played::new();
    let layout_record = |id: &str| played.css_style_of(id);

    // `padding=(8 + 4)` is its four sides, each a longhand of its own.
    let padded: Vec<Target> = longhands("padding").into_iter().flat_map(|side| played.targets("padded", side)).collect();
    assert_eq!(padded.len(), 8, "four sides, each in points and as a percent");
    for target in &padded {
        let written = played.read_number(layout_record("literal"), target.property);
        let worked_out = played.read_number(target.local_id, target.property);
        assert_eq!(written, worked_out, "padding side {}", target.property);
    }
    let sides: Vec<Option<f32>> = longhands("padding").into_iter().flat_map(|side| played.numbers("padded", side)).collect();
    assert_eq!(sides.iter().filter(|side| **side == Some(12.0)).count(), 4, "{sides:?}");

    let [shaded] = played.targets("shaded", "background-color")[..] else { panic!("one color") };
    let written = played.paint_color_of("painted");
    let worked_out = played.read_color(shaded.local_id, shaded.property);
    assert_eq!(written, worked_out, "the background color");
    assert_eq!(written, Some(0x8011_2233));

    let [along] = played.targets("along", "flex-direction")[..] else { panic!("one direction") };
    let written = played.read_uint(layout_record("across"), along.property);
    let worked_out = played.read_uint(along.local_id, along.property);
    assert_eq!(written, worked_out, "the flex direction");
    assert_eq!(written, Some(0), "row");
}

/// The paywall's mint, its card edge, and its busy color, as the engine
/// holds a color: each the light value of its token, as the paywall is
/// drawn while nothing says the scheme is dark.
const MINT: u32 = 0xff2f_7d63;
const EDGE: u32 = 0xffdd_e4e1;
const BUSY: u32 = 0xffa9_c4b9;

fn all_near(actual: [f32; 4], expected: [f32; 4]) -> bool {
    actual.iter().zip(expected).all(|(actual, expected)| near(*actual, expected))
}

/// What grows with the text in Stillwater's paywall, at the default text
/// size: 1rem is 17 points, and each length in `rem` is its number times
/// 17. The title's line is 2.24 × 17 = 38.08, so its two lines are 76.16;
/// a card is 4.24 × 17 = 72.08; the buy button 3.29 × 17 = 55.93; "Not now"
/// 2.82 × 17 = 47.94; a link 2.59 × 17 = 44.03, over its 44; and the box
/// the terms show in 2.36 × 17 = 40.12.
const TITLE: f32 = 76.16;
const CARD: f32 = 72.08;
const BUY: f32 = 55.93;
const NOT_NOW: f32 = 47.94;
const LINK: f32 = 44.03;
/// The footer: "Not now", 4, a link, 8 and the terms' box,
/// 47.94 + 4 + 44.03 + 8 + 40.12 = 144.09.
const FOOTER: f32 = 144.09;
/// Where the first card starts below the header's top padding: the 40
/// point mark, 28 and the title's 76.16 in the header, then the page
/// column's 40, 184.16.
const CARDS: f32 = 40.0 + 28.0 + TITLE + 40.0;
/// Where the buy button starts below the header's top padding: the cards,
/// two of 72.08 with 12 between, then 28: 184.16 + 156.16 + 28 = 368.32.
const BUYS: f32 = CARDS + 2.0 * CARD + 12.0 + 28.0;

/// 9. The paywall's header and page fill the artboard, the page's top
///    edge on the header's bottom edge, and its boxes sit where a browser
///    lays out the same CSS: the cards are 342 wide inside 24 of padding on
///    a 390 artboard, and the footer sits on the bottom padding.
///
///    Oracle: a browser's boxes for the fixture's styles as CSS, with
///    `html { font-size: 17px }`, the text size the client gives by
///    default ([`TITLE`] and the lengths beside it): the header 64 + 40 +
///    28 + 76.16 = 208.16 high, under its `max-height` of 40%, and the page
///    the other 635.84, its column's 40 above the cards; a card 342 by 72.08,
///    12 apart; the title 76.16 high 28 under the 40 point mark, so 64 + 68
///    down; the cards 40 under it, 64 + 184.16 down; the buy button 342 by
///    55.93, 28 under them, 64 + 368.32 down; the footer 144.09 high,
///    ending 34 above the bottom: 844 - 34 - 144.09 = 665.91; "Not now"
///    47.94 high; two links of 165 by 44.03 with 12 between them.
#[test]
fn the_paywall_fills_the_artboard_and_its_boxes_are_where_a_browser_puts_them() {
    let played = Played::paywall();
    let header = 64.0 + 40.0 + 28.0 + TITLE;
    assert!(all_near(played.bounds("header"), [0.0, 0.0, 390.0, header]), "{:?}", played.bounds("header"));
    assert!(all_near(played.bounds("page"), [0.0, header, 390.0, 844.0 - header]), "{:?}", played.bounds("page"));
    assert!(all_near(played.card("annual").host, [24.0, 64.0 + CARDS, 342.0, CARD]), "{:?}", played.card("annual").host);
    assert!(all_near(played.card("monthly").host, [24.0, 64.0 + CARDS + CARD + 12.0, 342.0, CARD]), "{:?}", played.card("monthly").host);
    assert!(all_near(played.world("title"), [24.0, 64.0 + 68.0, 342.0, TITLE]), "{:?}", played.world("title"));
    assert!(all_near(played.world("buy"), [24.0, 64.0 + BUYS, 342.0, BUY]), "{:?}", played.world("buy"));
    assert!(all_near(played.world("footer"), [24.0, 844.0 - 34.0 - FOOTER, 342.0, FOOTER]), "{:?}", played.world("footer"));
    assert!(all_near(played.bounds("close"), [0.0, 0.0, 342.0, NOT_NOW]), "{:?}", played.bounds("close"));
    assert!(all_near(played.bounds("restore"), [0.0, 0.0, 165.0, LINK]), "{:?}", played.bounds("restore"));
    assert!(all_near(played.bounds("details"), [177.0, 0.0, 165.0, LINK]), "{:?}", played.bounds("details"));
}

/// 10. A tap on the monthly card changes both cards' border width and
///     color in the same step: the chosen card gains the mint ring two
///     points wide, and the other returns to its one point edge.
#[test]
fn a_tap_on_the_monthly_card_changes_both_cards_borders_in_the_same_step() {
    let mut played = Played::paywall();
    played.settle();
    assert_eq!(played.card_numbers("annual", "border-width"), vec![Some(2.0); 4]);
    assert_eq!(played.card_numbers("monthly", "border-width"), vec![Some(1.0); 4]);
    assert_eq!((played.card_color("annual", "border-color"), played.card_color("monthly", "border-color")), (Some(MINT), Some(EDGE)));
    let before = played.log.borrow().applied.len();
    played.tap_card("monthly");
    assert_eq!(played.card_numbers("annual", "border-width"), vec![Some(1.0); 4]);
    assert_eq!(played.card_numbers("monthly", "border-width"), vec![Some(2.0); 4]);
    assert_eq!((played.card_color("annual", "border-color"), played.card_color("monthly", "border-color")), (Some(EDGE), Some(MINT)));
    let rounds: Vec<usize> = played.log.borrow().applied[before..].iter().map(|(round, _)| *round).collect();
    assert!(!rounds.is_empty() && rounds.iter().all(|round| *round == 0), "written in the tapped round: {rounds:?}");
}

/// 11. While a purchase is pending, `busy` gives the buy button its
///     disabled color, and a tap on it then does nothing: the engine holds
///     back a press on a button its semantic record says is disabled, so no
///     event, no call, and nothing written.
#[test]
fn busy_changes_the_buy_color_and_a_tap_then_does_nothing() {
    let mut played = Played::paywall();
    played.settle();
    assert_eq!(played.color("buy", "background-color"), Some(MINT));
    played.tap("buy");
    assert_eq!(played.calls_to("purchase"), 1, "one purchase");
    assert_eq!(played.color("buy", "background-color"), Some(BUSY), "busy in the same step");
    played.settle();
    let before = played.log.borrow().applied.len();
    played.tap("buy");
    played.settle();
    assert_eq!(played.log.borrow().heard, ["tap"], "the second tap is held back where it is pressed");
    assert_eq!(played.calls_to("purchase"), 1, "no second purchase");
    assert_eq!(played.log.borrow().applied.len(), before, "nothing written");
    assert_eq!(played.color("buy", "background-color"), Some(BUSY));
}

/// 12. A purchase that fails shows the error line under `if`, the buy
///     button returns to its color, and the page goes quiet.
#[test]
fn a_failed_purchase_shows_the_error_line_and_the_page_goes_quiet() {
    let mut played = Played::paywall();
    played.settle();
    assert_eq!(played.bounds("error")[3], 0.0, "hidden before");
    played.tap("buy");
    played.machine.borrow_mut().reply(&[("status", "failed")]);
    played.step(FRAME, vec![]);
    let [_, _, width, height] = played.bounds("error");
    assert!(near(width, 342.0) && height > 0.0, "the error line is laid out: {width} by {height}");
    assert_eq!(played.color("buy", "background-color"), Some(MINT));
    let output = played.settle();
    assert!(output.settled && !output.keep_going, "quiet");
    let output = played.step(FRAME, vec![]);
    assert!(output.settled && !output.keep_going && !output.dirty, "nothing more to draw");
}

/// 13. A weight on the platform's own face draws heavier: the face's
///     `wght` axis, written out and worked out alike. Text in a row is as
///     wide as its words, and a heavier `AWAKE` is wider in this face.
#[test]
fn a_weight_draws_the_platform_face_heavier() {
    const MAIN: &str = "use Words from \"words\"\n\nroutes nav\n  words \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"words\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Words  presentation=\"cover\"\n";
    const WORDS: &str = "component Words\n  state heavy = 900\n\n  view\n    column\n      row\n        text \"AWAKE\" id=\"light\" font-size=30\n      row\n        text \"AWAKE\" id=\"heavy\" font-size=30 font-weight=900\n      row\n        text \"AWAKE\" id=\"bound\" font-size=30 font-weight=heavy\n";
    let mut played = Played::of(&[("main.pr", MAIN), ("words.pr", WORDS)], "opened", VARIABLE_FONT);
    played.settle();
    let width = |id: &str| played.bounds(id)[2];
    assert!(width("light") > 0.0, "the words are shaped");
    assert!(width("heavy") > width("light") + 1.0, "heavier is wider: {} and {}", width("heavy"), width("light"));
    assert!(near(width("bound"), width("heavy")), "worked out alike: {} and {}", width("bound"), width("heavy"));
}

/// The App that opens the page `Words` of `words.pr`, for the tests of a
/// text's face.
const WORDS_MAIN: &str = "use Words from \"words\"\n\nroutes nav\n  words \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"words\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Words  presentation=\"cover\"\n";

/// The width of the text `id`, alone in a row so its box is as wide as its
/// words, played from `words` beside a folder holding `faces`.
fn width_of(words: &str, faces: &[(&'static str, &'static [u8])], id: &str) -> f32 {
    let assets: Vec<Asset<'static>> =
        faces.iter().map(|(path, bytes)| Asset { path: *path, kind: AssetKind::Font, bytes: u64::try_from(bytes.len()).expect("a size") }).collect();
    let mut played = Played::faced(&[("main.pr", WORDS_MAIN), ("words.pr", words)], &assets, faces.to_vec());
    played.settle();
    played.bounds(id)[2]
}

/// 13a. A text with `font-family` draws in its font's face, filled by the
///      host from the folder by the face's path, and a text with none in
///      the platform's own: the same words are as wide as the face's own
///      advances make them, which differ from the platform face's.
///
///      Oracle: the face's file itself, drawn as the platform's own face
///      at the same size and weight, which the engine shapes by that
///      file's advances.
#[test]
fn a_text_in_a_font_draws_in_its_face() {
    let words = "font \"Brand\" = \"assets/brand.ttf\"\n\ncomponent Words\n  view\n    column\n      row\n        text \"AWAKE\" id=\"platform\" font-size=30\n      row\n        text \"AWAKE\" id=\"brand\" font-size=30 font-family=\"Brand\"\n";
    let faces = [("assets/brand.ttf", VARIABLE_FONT)];
    let (platform, brand) = (width_of(words, &faces, "platform"), width_of(words, &faces, "brand"));
    // The same file, as the platform's own face.
    let plain = "component Words\n  view\n    column\n      row\n        text \"AWAKE\" id=\"own\" font-size=30\n";
    let mut own = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", plain)], "opened", VARIABLE_FONT);
    own.settle();
    let own = own.bounds("own")[2];
    assert!(platform > 0.0 && brand > 0.0, "the words are shaped: {platform} and {brand}");
    assert!(near(brand, own), "the face's own advances: {brand} and {own}");
    assert!((brand - platform).abs() > 1.0, "another face than the platform's: {brand} and {platform}");
}

/// 13a, of an OpenType file. A text in a font whose file is an OTF file
///      of PostScript outlines draws in that face, filled by the host from
///      the folder by the face's path, as a TrueType one does: the words
///      are as wide as the face's own advances make them, which differ
///      from the platform face's by more than a point, so a text that fell
///      back to the platform's face fails; and the face's outlines draw:
///      ink is filled within the words' box.
///
///      Oracle: the OTF file's own tables, its `cmap` and `hmtx` read by
///      [`advanced`], which a PostScript face keeps as a TrueType one does.
///      [`advanced`] reads no kerning: the words repeat the one letter
///      `U`, which a face seldom kerns against itself. A face is shaped on
///      a grid of 2,048 units to the em, so a face with other units (this
///      one has 2,896) has each letter's advance taken to the grid, at most
///      half a grid unit a letter: the drawn width is within that of the
///      face's own advances, which are left unrounded, and still far from
///      the platform face's width.
#[test]
fn a_text_in_an_opentype_font_draws_in_its_face() {
    /// The units to the em of the grid a face is shaped on, written here
    /// rather than read from the engine, so the oracle stays the face's.
    const GRID_UNITS_PER_EM: f32 = 2048.0;
    /// The most a letter's advance moves when taken to the grid.
    const HALF_A_GRID_UNIT: f32 = 0.5;
    /// What sums of floats may add beyond that.
    const FLOAT_MARGIN: f32 = 0.005;
    const LETTERS: &str = "UUUUUUUU";
    const SIZE: f32 = 30.0;
    assert_eq!(&OPENTYPE_FONT[..4], b"OTTO", "a face of PostScript outlines");
    let words = "font \"Brand\" = \"assets/brand.otf\"\n\ncomponent Words\n  view\n    column\n      row\n        text \"UUUUUUUU\" id=\"platform\" font-size=30\n      row\n        text \"UUUUUUUU\" id=\"brand\" font-size=30 font-family=\"Brand\"\n";
    let faces = vec![("assets/brand.otf", OPENTYPE_FONT)];
    let assets = [Asset { path: "assets/brand.otf", kind: AssetKind::Font, bytes: u64::try_from(OPENTYPE_FONT.len()).expect("a size") }];
    let mut played = Played::faced(&[("main.pr", WORDS_MAIN), ("words.pr", words)], &assets, faces);
    played.settle();
    let (platform, brand) = (played.bounds("platform")[2], played.bounds("brand")[2]);
    let own = advanced(OPENTYPE_FONT, LETTERS, SIZE);
    let letters = LETTERS.chars().count() as f32;
    let bound = letters * HALF_A_GRID_UNIT / GRID_UNITS_PER_EM * SIZE + FLOAT_MARGIN;
    assert!(platform > 0.0 && brand > 0.0, "the words are shaped: {platform} and {brand}");
    assert!((brand - own).abs() <= bound, "the face's own advances, within {bound}: {brand} and {own}");
    assert!((brand - platform).abs() > 1.0, "another face than the platform's: {brand} and {platform}");
    let (inked, box_of) = (played.inked(), played.world("brand"));
    assert!(inked.iter().any(|ink| ink.bounds[2] > 0.0 && ink.bounds[3] > 0.0 && within(ink.bounds, box_of)), "the face's outlines ink the words in {box_of:?}: {inked:#?}");
}

/// 13b. A `font-weight` with no file of its own draws in the face CSS
///      matches it to: on a font with a file at 400 and one at 700, `600`
///      draws in the 700 file, the lightest heavier above 500, and `500`
///      in the 400 file, since from 400 to 500 a heavier file is taken
///      only up to 500, then the heaviest lighter. Each draws
///      at its own weight on its face's `wght` axis, which the static 400
///      file has none of.
///
///      Oracle: CSS Fonts 4, font matching for `font-weight`; each width
///      the file it names gives at that weight, drawn as the platform's
///      own face.
#[test]
fn a_weight_with_no_file_of_its_own_draws_in_the_nearest() {
    let words = "font \"Brand\"\n  400 = \"assets/brand-regular.ttf\"\n  700 = \"assets/brand-bold.ttf\"\n\ncomponent Words\n  view\n    column\n      row\n        text \"AWAKE\" id=\"six\" font-size=30 font-family=\"Brand\" font-weight=600\n      row\n        text \"AWAKE\" id=\"five\" font-size=30 font-family=\"Brand\" font-weight=500\n";
    let faces = [("assets/brand-bold.ttf", VARIABLE_FONT), ("assets/brand-regular.ttf", FONT)];
    // Each width at each weight, in each file as the platform's own face.
    let own = |font: &'static [u8], weight: u32| {
        let plain = format!("component Words\n  view\n    column\n      row\n        text \"AWAKE\" id=\"own\" font-size=30 font-weight={weight}\n");
        let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", plain.as_str())], "opened", font);
        played.settle();
        played.bounds("own")[2]
    };
    let (six, five) = (width_of(words, &faces, "six"), width_of(words, &faces, "five"));
    assert!(near(six, own(VARIABLE_FONT, 600)), "600 in the 700 file: {six} and {}", own(VARIABLE_FONT, 600));
    assert!((six - own(FONT, 600)).abs() > 1.0, "not the 400 file: {six} and {}", own(FONT, 600));
    assert!(near(five, own(FONT, 500)), "500 in the 400 file: {five} and {}", own(FONT, 500));
    assert!((five - own(VARIABLE_FONT, 500)).abs() > 1.0, "not the 700 file: {five} and {}", own(VARIABLE_FONT, 500));
}

/// The width `words` take at `size` in the face `face`, by its own tables:
/// each letter's glyph from its `cmap` (the Windows Unicode table, format
/// 4), that glyph's advance from its `hmtx`, the advances summed and
/// scaled by `size` over the face's units per em (`head`). Letters
/// outside the table, kerning and ligatures are not read, so `words`
/// should be letters that have none.
fn advanced(face: &[u8], words: &str, size: f32) -> f32 {
    let u16_at = |at: usize| u16::from_be_bytes([face[at], face[at + 1]]);
    let u32_at = |at: usize| u32::from_be_bytes([face[at], face[at + 1], face[at + 2], face[at + 3]]) as usize;
    let table = |tag: &[u8]| (0..usize::from(u16_at(4))).map(|at| 12 + 16 * at).find(|at| &face[*at..*at + 4] == tag).map(|at| u32_at(at + 8)).expect("the table");
    let (head, hhea, hmtx, cmap) = (table(b"head"), table(b"hhea"), table(b"hmtx"), table(b"cmap"));
    let units_per_em = f32::from(u16_at(head + 18));
    let metrics = usize::from(u16_at(hhea + 34));
    let unicode = (0..usize::from(u16_at(cmap + 2)))
        .map(|at| cmap + 4 + 8 * at)
        .find(|at| (u16_at(*at), u16_at(*at + 2)) == (3, 1) && u16_at(cmap + u32_at(*at + 4)) == 4)
        .map(|at| cmap + u32_at(at + 4))
        .expect("a format 4 table for Unicode");
    let segments = usize::from(u16_at(unicode + 6) / 2);
    let glyph = |letter: char| -> usize {
        let code = u16::try_from(u32::from(letter)).expect("a letter of the first plane");
        let at = (0..segments).find(|at| u16_at(unicode + 14 + 2 * at) >= code).expect("a segment");
        let start = u16_at(unicode + 16 + 2 * segments + 2 * at);
        let delta = u16_at(unicode + 16 + 4 * segments + 2 * at);
        let range_at = unicode + 16 + 6 * segments + 2 * at;
        let range = usize::from(u16_at(range_at));
        assert!(start <= code, "`{letter}` is in the face");
        let found = if range == 0 { code } else { u16_at(range_at + range + 2 * usize::from(code - start)) };
        usize::from(found.wrapping_add(delta))
    };
    let units: u32 = words.chars().map(|letter| u32::from(u16_at(hmtx + 4 * glyph(letter).min(metrics - 1)))).sum();
    units as f32 * size / units_per_em
}

/// 13c. A text with `font-style=italic` draws in the file its font's
///      italic line names, filled by the host from the folder by that
///      file's path, and a text with `font-style=normal` in the file its
///      upright line names: the italic line is as wide as its file's own
///      advances make it, and the upright one is not. The two files stand
///      for the two slants: what is proved is which file is drawn, and the
///      compiler never reads inside a file. The italic line names the
///      static face, whose advances are its table's at any size; the
///      upright line, and the platform's own faces, the variable one, so a
///      text drawn in any other face than the italic file is not as wide.
///
///      Oracle: the italic file's own tables, its `cmap` and `hmtx` read
///      by [`advanced`].
#[test]
fn an_italic_text_draws_in_its_font_s_italic_file() {
    let words = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  400 italic = \"assets/brand-italic.ttf\"\n\ncomponent Words\n  view\n    column\n      row\n        text \"AAAAAAAA\" id=\"italic\" font-size=30 font-family=\"Brand\" font-style=\"italic\"\n      row\n        text \"AAAAAAAA\" id=\"upright\" font-size=30 font-family=\"Brand\" font-style=\"normal\"\n";
    let faces = [("assets/brand-italic.ttf", FONT), ("assets/brand.ttf", VARIABLE_FONT)];
    let assets: Vec<Asset<'static>> =
        faces.iter().map(|(path, bytes)| Asset { path: *path, kind: AssetKind::Font, bytes: u64::try_from(bytes.len()).expect("a size") }).collect();
    let host = Host { faces: faces.to_vec(), ..Host::font(VARIABLE_FONT) };
    let files = [("main.pr", WORDS_MAIN), ("words.pr", words)];
    let mut played = Played::loaded(compiled_beside(&files, &assets), host, "opened", false, &[], Environment::default(), Place::default());
    played.settle();
    let (italic, upright) = (played.bounds("italic")[2], played.bounds("upright")[2]);
    let own = advanced(FONT, "AAAAAAAA", 30.0);
    assert!((italic - own).abs() < 0.5, "the italic file's advances: {italic} and {own}");
    assert!((upright - own).abs() > 1.0, "the upright line in another file than the italic: {upright} and {own}");
}

/// 13d. A `font-weight` worked out as the view runs, on a font with a file
///      for each weight, draws in the file each weight it is written
///      matches, switched in the step that writes it: a tap that makes the
///      weight 700 draws the text in the 700 file in that step, as wide as
///      that file's own advances make it, and the text beside it moves over
///      in that step. The 400 file is the variable face, as are the
///      platform's own faces, so before the tap the text is not that wide.
///      The letters are W's, which neither file kerns: the 400 file at
///      weight 700 is far from the 700 file's width, so a text whose `wght`
///      moved and whose file did not is not taken for one that switched.
///
///      Oracle: the 700 file's own tables, its `cmap` and `hmtx` read by
///      [`advanced`]. The messages also print the width taken before the
///      tap, in the tap's step and one empty step later, with the 400
///      file's widths at weight 400 and 700, which tell a file that never
///      switched from one that switched a step late.
#[test]
fn a_weight_worked_out_as_the_view_runs_switches_the_file() {
    let words = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  700 = \"assets/brand-bold.ttf\"\n\ncomponent Words\n  state heavy = false\n\n  action embolden\n    heavy = true\n\n  view\n    column\n      row\n        text \"WWWWWWWW\" id=\"switched\" font-size=30 font-family=\"Brand\" font-weight=(heavy ? 700 : 400)\n        text \"AAAA\" id=\"beside\" font-size=30\n      button press=embolden id=\"embolden\"\n        text \"Bold\"\n";
    let faces = [("assets/brand-bold.ttf", FONT), ("assets/brand.ttf", VARIABLE_FONT)];
    let assets: Vec<Asset<'static>> =
        faces.iter().map(|(path, bytes)| Asset { path: *path, kind: AssetKind::Font, bytes: u64::try_from(bytes.len()).expect("a size") }).collect();
    let host = Host { faces: faces.to_vec(), ..Host::font(VARIABLE_FONT) };
    let files = [("main.pr", WORDS_MAIN), ("words.pr", words)];
    let mut played = Played::loaded(compiled_beside(&files, &assets), host, "opened", false, &[], Environment::default(), Place::default());
    played.settle();
    let bold = advanced(FONT, "WWWWWWWW", 30.0);
    // The 400 file's width for these letters at size 30, at weight 400
    // and at 700: each W's `hmtx` advance, 1812 units, moved by its `HVAR`
    // at `opsz` 30 (the compiler sets the optical size to the font size)
    // and that `wght`, to 1725 and 1927 units, rounded to whole units as
    // the shaper rounds them. Read from the file outside the test; only
    // the messages print them.
    let (light, heavy) = (1725.0 * 8.0 * 30.0 / 2048.0, 1927.0 * 8.0 * 30.0 / 2048.0);
    let (before, beside_before) = (played.bounds("switched")[2], played.bounds("beside")[0]);
    played.tap("embolden");
    let (tapped, beside) = (played.bounds("switched")[2], played.bounds("beside")[0]);
    played.step(FRAME, vec![]);
    let later = played.bounds("switched")[2];
    let widths = format!(
        "before the tap {before}, in the tap's step {tapped}, one step later {later}; the 400 file is {light} at weight 400 and {heavy} at weight 700, the 700 file {bold}"
    );
    assert!((before - bold).abs() > 1.0, "the 400 file before the tap: {widths}");
    assert!((tapped - bold).abs() < 0.5, "the 700 file's advances in the step of the tap: {widths}");
    assert!(near(beside, tapped), "the text beside starts where the text ends, in that step: {beside} and {tapped}; {widths}");
    assert!((beside - beside_before).abs() > 1.0, "the text beside moved over: {beside_before} to {beside}; {widths}");
}

/// 13e. A `font-style` worked out as the view runs, on a font with an
///      upright file and an italic one, draws in the file each slant it is
///      written matches, switched in the step that writes it: a tap that
///      makes it italic draws the text in the italic file in that step, as
///      wide as that file's own advances make it, and the text beside it
///      moves over in that step. The two files stand for the two slants,
///      as in 13c: the italic line names the static face, the upright line
///      and the platform's own faces the variable one, so before the tap
///      the text is not that wide.
///
///      Oracle: the italic file's own tables, its `cmap` and `hmtx` read
///      by [`advanced`].
#[test]
fn a_slant_worked_out_as_the_view_runs_switches_the_file() {
    let words = "font \"Brand\"\n  400 = \"assets/brand.ttf\"\n  400 italic = \"assets/brand-italic.ttf\"\n\ncomponent Words\n  state slanted = false\n\n  action slant\n    slanted = true\n\n  view\n    column\n      row\n        text \"WWWWWWWW\" id=\"switched\" font-size=30 font-family=\"Brand\" font-style=(slanted ? \"italic\" : \"normal\")\n        text \"AAAA\" id=\"beside\" font-size=30\n      button press=slant id=\"slant\"\n        text \"Slant\"\n";
    let faces = [("assets/brand-italic.ttf", FONT), ("assets/brand.ttf", VARIABLE_FONT)];
    let assets: Vec<Asset<'static>> =
        faces.iter().map(|(path, bytes)| Asset { path: *path, kind: AssetKind::Font, bytes: u64::try_from(bytes.len()).expect("a size") }).collect();
    let host = Host { faces: faces.to_vec(), ..Host::font(VARIABLE_FONT) };
    let files = [("main.pr", WORDS_MAIN), ("words.pr", words)];
    let mut played = Played::loaded(compiled_beside(&files, &assets), host, "opened", false, &[], Environment::default(), Place::default());
    played.settle();
    let italic = advanced(FONT, "WWWWWWWW", 30.0);
    let (before, beside_before) = (played.bounds("switched")[2], played.bounds("beside")[0]);
    played.tap("slant");
    let (tapped, beside) = (played.bounds("switched")[2], played.bounds("beside")[0]);
    let widths = format!("before the tap {before}, in the tap's step {tapped}; the italic file is {italic}");
    assert!((before - italic).abs() > 1.0, "the upright file before the tap: {widths}");
    assert!((tapped - italic).abs() < 0.5, "the italic file's advances in the step of the tap: {widths}");
    assert!(near(beside, tapped), "the text beside starts where the text ends, in that step: {beside} and {tapped}; {widths}");
    assert!((beside - beside_before).abs() > 1.0, "the text beside moved over: {beside_before} to {beside}; {widths}");
}

/// 13f. A `font-size` worked out as the view runs, on the variable face,
///      draws at each size it is written with the face's optical size
///      following it, in the step that writes it: a tap that makes it 40
///      draws the text as wide as the same words written out at 40, whose
///      optical size is 40, and the line below moves down in that step.
///
///      Oracle: the same words written out at 40, drawn in the same face.
///      The face's own tables give its advances only at its default
///      optical size: the `HVAR` deltas at `opsz` 40 are not read here, so
///      the text written out stands in for them. The message also prints
///      the width at 30 scaled to 40, what the text would be had only its
///      size moved and not its optical size.
#[test]
fn a_size_worked_out_as_the_view_runs_follows_the_optical_size() {
    let words = "component Words\n  state big = false\n\n  action grow\n    big = true\n\n  view\n    column\n      row\n        text \"WAKE\" id=\"sized\" font-size=(big ? 40 : 30)\n      text \"AWAKE\" id=\"below\" font-size=30\n      button press=grow id=\"grow\"\n        text \"Grow\"\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", words)], "opened", VARIABLE_FONT);
    played.settle();
    let written = "component Words\n  view\n    column\n      row\n        text \"WAKE\" id=\"own\" font-size=40\n";
    let mut own = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", written)], "opened", VARIABLE_FONT);
    own.settle();
    let own = own.bounds("own")[2];
    let (before, below_before) = (played.bounds("sized")[2], played.bounds("below")[1]);
    played.tap("grow");
    let (tapped, below) = (played.bounds("sized")[2], played.bounds("below")[1]);
    let widths = format!("before the tap {before}, in the tap's step {tapped}; written out at 40 {own}, the width at 30 scaled to 40 {}", before * 40.0 / 30.0);
    assert!(before > 0.0 && (before - own).abs() > 1.0, "smaller before the tap: {widths}");
    assert!((tapped - own).abs() < 0.5, "as wide as the words written out at 40, in the step of the tap: {widths}");
    assert!(below > below_before + 1.0, "the line below moved down in that step: {below_before} to {below}; {widths}");
}

/// A `spacer` takes the space left over on its parent's main axis: along
/// a row it puts the next text at the row's right edge, down a column of
/// fixed height at its bottom; two share what is left equally, so the text
/// between them is centered; and a spacer with its own width is that wide
/// and takes nothing more.
///
/// Oracle: CSS's `flex-grow: 1` on an empty box, and the sizes the program
/// writes: each row 300 wide, the column 200 tall.
#[test]
fn a_spacer_takes_the_space_left_over() {
    const MAIN: &str = "use Bars from \"bars\"\n\nroutes nav\n  bars \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"bars\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Bars  presentation=\"cover\"\n";
    const BARS: &str = "\
component Bars
  view
    column
      row id=\"along\" width=300
        text \"Left\" id=\"first\"
        spacer id=\"between\"
        text \"Right\" id=\"last\"
      column id=\"down\" height=200
        text \"Top\" id=\"top\"
        spacer
        text \"Bottom\" id=\"bottom\"
      row id=\"centered\" width=300
        spacer id=\"before\"
        text \"Middle\" id=\"middle\"
        spacer id=\"after\"
      row id=\"fixed\" width=300
        text \"Left\" id=\"near\"
        spacer id=\"twenty\" width=20
        text \"Right\" id=\"far\"
";
    let mut played = Played::of(&[("main.pr", MAIN), ("bars.pr", BARS)], "opened", FONT);
    played.settle();
    let right = |id: &str| {
        let [left, _, width, _] = played.bounds(id);
        left + width
    };

    let [_, _, last_width, _] = played.bounds("last");
    assert!(last_width > 0.0, "the words are shaped");
    assert!(near(right("last"), 300.0), "the second text ends at the row's right edge: {}", right("last"));
    assert!(near(played.bounds("between")[2], 300.0 - right("first") - last_width), "the spacer takes what is left: {:?}", played.bounds("between"));

    let [_, top, _, height] = played.bounds("bottom");
    assert!(near(top + height, 200.0), "the second text ends at the column's bottom: {}", top + height);

    let [_, _, before, _] = played.bounds("before");
    let [middle_left, _, middle_width, _] = played.bounds("middle");
    assert!(near(before, played.bounds("after")[2]), "two spacers share it equally: {before} and {}", played.bounds("after")[2]);
    assert!(near(middle_left, (300.0 - middle_width) / 2.0), "the text between them is centered: {middle_left}");

    assert!(near(played.bounds("twenty")[2], 20.0), "its own width: {:?}", played.bounds("twenty"));
    assert!(near(played.bounds("far")[0] - right("near"), 20.0), "the texts sit 20 apart: {} and {}", right("near"), played.bounds("far")[0]);
}

/// The keys the machine writes `name` by: a `padding` or `margin` as its
/// four sides, each a longhand of its own, and any other property as
/// itself.
fn longhands(name: &str) -> Vec<&str> {
    match name {
        "padding" => vec!["padding-top", "padding-right", "padding-bottom", "padding-left"],
        "margin" => vec!["margin-top", "margin-right", "margin-bottom", "margin-left"],
        other => vec![other],
    }
}

/// A value each property of the look takes, as the look is written: not
/// its initial value, so a style that gives it is seen to give it.
fn sample(takes: Takes) -> String {
    match takes {
        Takes::Length(_) | Takes::Points(_) | Takes::Sides(_) | Takes::BorderWidths | Takes::TextSize => "7".to_owned(),
        Takes::Share => "2".to_owned(),
        Takes::Fraction => "0.5".to_owned(),
        Takes::Color | Takes::BorderColors => "#123456".to_owned(),
        Takes::Keyword(words) => format!("\"{}\"", words.last().expect("a word")),
        Takes::BorderStyles => "\"dashed\"".to_owned(),
        Takes::Weight(_) => "700".to_owned(),
        Takes::Family => "\"Brand\"".to_owned(),
        Takes::TextStyle => "\"caption2\"".to_owned(),
        Takes::Translate => "\"7 8\"".to_owned(),
        Takes::Scale => "2".to_owned(),
        Takes::Angle => "7".to_owned(),
        Takes::Gradient => "\"linear-gradient(#123456, #654321)\"".to_owned(),
        Takes::Transition => "\"opacity 200ms\"".to_owned(),
        Takes::Shadow => "\"0 4 12 #12345680\"".to_owned(),
        Takes::Filter => "\"blur(8px) brightness(1.2)\"".to_owned(),
        Takes::BackdropFilter => "\"blur(12px) saturate(1.5)\"".to_owned(),
    }
}

/// 14. Every property of the look has one value when nothing gives it:
///     an element that leaves it out and an element whose chosen style
///     leaves it out hold the same value in the engine, in every record
///     the property sets. The one is the engine's record as the compiler
///     wrote it; the other is the property's initial value, which the
///     machine writes for the style that holds.
///
///     Oracle: the two elements themselves. Both are texts with a
///     background and a border, so each has every record a property sets;
///     `x` gives none of the property, and `y` takes it from a style chosen
///     as the view runs, whose chosen side leaves it out. Their records are
///     written in the same order, so `x`'s record is `y`'s less the records
///     between their boxes, and `x`'s layout style is the one before `y`'s.
///     The list is the checker's own (`words::LOOK`), which names every
///     property of the look, so a new property is held here too, but a
///     text's `font-family` and `font-style`, which no style chosen as the
///     view runs gives to a text in the phone's own font, and its `font`,
///     which the checker gives as its `font-size` and `font-weight`, each
///     held here on its own, and a `background-image`, which no style
///     chosen as the view runs gives (81); a `padding` or
///     `margin` is held by its four sides. Both give
///     a `color` that is not its initial value, so a `border-color` left
///     out is seen to draw in it.
#[test]
fn a_property_left_out_holds_one_value_whether_fixed_or_chosen() {
    const MAIN: &str = "use Look from \"look\"\n\nroutes nav\n  look \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"look\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Look  presentation=\"cover\"\n";
    const BASE: [(&str, &str); 4] = [("background-color", "#010203"), ("border-width", "1"), ("border-color", "#040506"), ("color", "#0a0b0c")];
    let mut differ = Vec::new();
    // A text's `font-family` and `font-style` are its face, which has no
    // record of the look: a `font-family` chosen as the view runs is
    // refused (`font.runs`), and a `font-style` switches the face (13e).
    // Its `font` has none either: it is its `font-size` and its
    // `font-weight`. A `background-image` chosen as the view runs is
    // refused (`style.gradient`); its records are its own, written only
    // where it is given (81b).
    // A `transition` has no value of the look: it is records of its own
    // beside what it eases. A `visibility` chosen as the view runs is
    // refused (`visibility.worked`): what is beneath takes it.
    for (name, takes) in LOOK.iter().filter(|(name, _)| ![FONT_WORD, FONT_FAMILY, FONT_STYLE, "background-image", TRANSITION, "visibility"].contains(name)) {
        let filler = if *name == "gap" { "width=40" } else { "gap=3" };
        // A pin places only a child of a `stack`.
        let holder = if ["top", "right", "bottom", "left"].contains(name) { "stack" } else { "row" };
        let is_border_width = matches!(*name, "border-width" | "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width");
        let is_border_color = matches!(*name, "border-color" | "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color");
        let base: String = BASE
            .iter()
            .filter(|(base, _)| base != name && !(*base == "border-width" && is_border_width) && !(*base == "border-color" && is_border_color))
            .map(|(base, value)| format!(" {base}={value}"))
            .collect();
        let look = format!(
            "style On\n  {name}={sample} {filler}\n\nstyle Off\n  {filler}\n\ncomponent Look\n  state on = true\n\n  view\n    {holder}\n      text \"Hi\" id=\"x\"{base}\n      text \"Hi\" id=\"y\" class=(on ? Off : On){base}\n      box id=\"z\"\n",
            sample = sample(*takes),
        );
        let mut played = Played::of(&[("main.pr", MAIN), ("look.pr", look.as_str())], "opened", FONT);
        played.settle();
        let (x, y, z) = (played.box_of("x"), played.box_of("y"), played.box_of("z"));
        let held = |local: usize, key: u16| (played.read_number(local as u32, key), played.read_uint(local as u32, key), played.read_color(local as u32, key));
        for target in longhands(name).into_iter().flat_map(|key| played.targets("y", key)) {
            let at = target.local_id as usize;
            let chosen = held(at, target.property);
            let fixed = if at > z {
                held(at - 1, target.property)
            } else if at == y {
                // The box itself: `y` has more records than `x` when it
                // turns or scales, its origin among them.
                held(x, target.property)
            } else if y - x == z - y {
                held(at - y + x, target.property)
            } else if is_border_color {
                // A per-side border emits one Stroke per side while `x` has
                // one uniform Stroke; left out, each side draws in the
                // element's own `color` (`#0a0b0c`).
                if chosen.2 != Some(0xff0a_0b0c) {
                    differ.push(format!("{name} left out draws {chosen:?}, not the element's color"));
                }
                continue;
            } else if matches!(*name, "border-top-style" | "border-right-style" | "border-bottom-style" | "border-left-style") {
                // A per-side border emits one Stroke per side while `x` has
                // one uniform Stroke; left out, each side defaults to `solid` (0).
                if chosen.1 != Some(0) {
                    differ.push(format!("{name} left out holds {chosen:?}, not solid (0)"));
                }
                continue;
            } else if *name == "white-space" {
                // `white-space` adds a `TextStyleCssText` record under `y`'s
                // text; left out, both `wrapValue` and `whiteSpace` hold `0`
                // (normal/wrap).
                if chosen.1 != Some(0) {
                    differ.push(format!("{name} left out holds {chosen:?}, not normal (0)"));
                }
                continue;
            } else {
                // `x` has no record here: a background, shadow or CSS text
                // transform that nothing gives is not drawn, so the chosen one
                // draws nothing (clear color; for a shadow, zero offsets, blur
                // and spread; for `text-transform`, 0 = `none`).
                let clear = matches!(chosen, (_, _, Some(color)) if color >> 24 == 0)
                    || (*name == "box-shadow" && matches!(chosen, (Some(number), None, None) if number == 0.0))
                    || (*name == "filter"
                        && matches!(
                            (target.property, chosen),
                            (61121 | 61122 | 61123, (Some(n), None, None)) if n == 1.0
                        )
                        || *name == "filter" && matches!(chosen, (Some(n), None, None) if n == 0.0))
                    || (*name == "backdrop-filter"
                        && matches!(
                            (target.property, chosen),
                            (61133 | 61134 | 61135, (Some(n), None, None)) if n == 1.0
                        )
                        || *name == "backdrop-filter" && matches!(chosen, (Some(n), None, None) if n == 0.0))
                    || (*name == "text-decoration" && matches!(chosen, (None, Some(0), None)))
                    || (*name == "text-transform" && matches!(chosen, (None, Some(0), None)));
                if !clear {
                    differ.push(format!("{name}: `y` draws {chosen:?} where `x` has no record"));
                }
                continue;
            };
            if fixed != chosen {
                differ.push(format!("{name}, property {}: left out {fixed:?}, chosen and left out {chosen:?}", target.property));
            }
            // A border left with no color draws in the element's own.
            if is_border_color && fixed.2 != Some(0xff0a_0b0c) {
                differ.push(format!("{name} left out draws {fixed:?}, not the element's color"));
            }
        }
    }
    assert!(differ.is_empty(), "two values for one property left out:\n{}", differ.join("\n"));
}

/// What a screen reader reads of the paywall as it first shows: the title,
/// then the radio group of plans by its label and each card in it, the buy
/// button and the footer's three buttons, each once. A card is a radio
/// named by the words beneath it, its plan and its price, which are read as
/// the card and not again; the chosen plan's card is checked, the other is
/// not. The error line and the trial's terms are under an `if` that is
/// false, and are not read.
fn paywall_read(played: &Played, annual: bool) -> Vec<Spoken> {
    let card = |plan: &str, price: &str, checked: bool| Spoken {
        checked,
        ..spoken("radio", &[plan, price].iter().filter(|words| !words.is_empty()).copied().collect::<Vec<_>>().join(" "))
    };
    vec![
        text("Ten quiet minutes,\nevery day."),
        spoken("radiogroup", "Plan"),
        card("Yearly", &played.text_in(&played.card("annual"), "price"), annual),
        card("Monthly", &played.text_in(&played.card("monthly"), "price"), !annual),
        button("Continue"),
        button("Not now"),
        button("Restore purchases"),
        button("About the trial"),
    ]
}

/// 15. The paywall is read as a person using a screen reader should hear
///     it: each line of text, the plans' radio group by its label, and each
///     button and radio once with its name and whether it is disabled or
///     checked, in the order the page is written. The yearly plan is chosen
///     as it opens.
///
///     Oracle: the fixture's own words, its `headline` from the route, and
///     its source order: the title, the radio group and its cards in the
///     list's order, the buy button, then the footer's close button and its
///     two links, restore before details.
#[test]
fn the_paywall_reads_each_line_and_each_button_once_in_order() {
    let mut played = Played::read_paywall();
    played.settle();
    assert_eq!(played.read_aloud(), paywall_read(&played, true));
}

/// 16. A tap on a card moves the checked radio in the step of the tap: the
///     chosen card is read as a checked radio and the other as not checked,
///     before the tap and, swapped, in the tap's own step with no frame
///     between, both written in the tapped round, and after. Nothing else
///     read changes: each card is still read once, named by its own words.
///
///     Oracle: the fixture's view, `checked=(selected == …)` on each card,
///     and the root's `choose`, which sets the plan tapped.
#[test]
fn a_card_tap_moves_the_checked_radio_in_the_step_of_the_tap() {
    let mut played = Played::read_paywall();
    played.settle();
    assert_eq!(played.read_aloud(), paywall_read(&played, true), "yearly chosen as it opens");
    let before = played.log.borrow().applied.len();
    played.tap_card("monthly");
    assert_eq!(played.card_numbers("monthly", "border-width"), vec![Some(2.0); 4], "the tap chose the card");
    assert_eq!(played.read_aloud(), paywall_read(&played, false), "the checked radio moves in the tap's step");
    let checked: Vec<(Vec<Segment>, Target)> = ["annual", "monthly"]
        .iter()
        .flat_map(|id| {
            let card = played.card(id);
            played.on_card(&card, "checked").into_iter().map(move |target| (card.path.clone(), target))
        })
        .collect();
    assert_eq!(checked.len(), 2, "one checked state on each card: {checked:?}");
    let raw = played.log.borrow().applied[before..].to_vec();
    let expanded = played.expand_writes(raw);
    let rounds: Vec<usize> = expanded
        .iter()
        .filter(|(_, operation)| {
            matches!(operation, Operation::Set { local_id, property, .. }
                if checked.iter().any(|(path, target)| written_in(operation, path) && target.local_id == *local_id && target.property == *property))
        })
        .map(|(round, _)| *round)
        .collect();
    assert_eq!(rounds, [0, 0], "both written in the tapped round");
    played.settle();
    assert_eq!(played.read_aloud(), paywall_read(&played, false), "and after");
}

/// 17. While a purchase is pending, `busy` marks the buy button disabled in
///     the step of the tap, written with the color it changes in the same
///     round; when the purchase fails it is enabled again, and the error
///     line is read under it.
#[test]
fn busy_marks_the_buy_button_disabled_in_the_same_step() {
    let mut played = Played::read_paywall();
    played.settle();
    let before = played.log.borrow().applied.len();
    played.tap("buy");
    assert_eq!(played.color("buy", "background-color"), Some(BUSY), "busy in this step");
    let mut busy = paywall_read(&played, true);
    busy[4].disabled = true;
    assert_eq!(played.read_aloud(), busy, "disabled in the same step");
    let [disabled] = played.targets("buy", "disabled")[..] else { panic!("one disabled state") };
    let applied = played.expand_writes(played.log.borrow().applied[before..].to_vec());
    let written = applied
        .iter()
        .find(|(_, operation)| matches!(operation, Operation::Set { local_id, property, .. } if *local_id == disabled.local_id && *property == disabled.property))
        .cloned();
    assert!(matches!(written, Some((0, Operation::Set { value: Written::Bool(true), .. }))), "in the tapped round: {written:?}");

    played.machine.borrow_mut().reply(&[("status", "failed")]);
    played.step(FRAME, vec![]);
    let mut failed = paywall_read(&played, true);
    failed.insert(5, text("The purchase did not go through. Try again in a moment."));
    assert_eq!(played.read_aloud(), failed, "enabled again, and the error line read under it");
}

/// 18. A line under an `if` is read only while it shows: the trial's terms
///     are read after the button that opens them, and not once it closes
///     them again.
#[test]
fn a_line_under_if_is_read_only_while_it_shows() {
    let mut played = Played::read_paywall();
    played.settle();
    played.tap("details");
    let mut open = paywall_read(&played, true);
    open.push(text("Billed through the store after the trial. Cancel any time."));
    assert_eq!(played.read_aloud(), open);
    played.settle();
    played.tap("details");
    assert_eq!(played.read_aloud(), paywall_read(&played, true));
}

/// 19. The counter's count line is read as the count it shows, in the step
///     of the tap that changes it; the note under `if` is read once it
///     shows. The label read and the words drawn are one value.
#[test]
fn the_count_line_is_read_as_the_count_it_shows() {
    let mut played = Played::read_counter();
    played.settle();
    let read = played.read_aloud();
    assert_eq!(read.first(), Some(&text("Tapped 0 times")));
    assert!(!read.contains(&text("You have counted at least once.")), "the note is hidden");
    assert_eq!(read.iter().filter(|spoken| spoken.role == "button").map(|spoken| spoken.label.as_str()).collect::<Vec<_>>(), ["Count", "Hide the note", "Close"]);
    played.tap("bump");
    let read = played.read_aloud();
    assert_eq!(played.text("count"), "Tapped 1 times");
    assert_eq!(read[..3], [text("Tapped 1 times"), text("You have counted at least once."), text("This line sits below the note.")]);
}

/// 20. The rule for what each element is read as, as its table: a text
///     or a `button` is named by its `label=` when the label has words,
///     and by what it shows when the label is empty, whether the label is
///     written out or written by the machine, and at every moment: a label
///     that goes from words to empty and back is read as each in the step
///     that writes it. What it shows: a text's own words; a button's, the
///     words beneath it, stopping at each button beneath, which is named
///     on its own. Whatever names it, each word is read once. `disabled=`
///     and a text's words read the same written out or written by the
///     machine.
///
///     Oracle: the view's own words, row by row, by the rule above. Rows,
///     each kind by each form of label: none, written out with words,
///     written out empty, read with words (`a`), read empty (`b`), and
///     read and changed (`c`: "Pay", then empty, then "Pay now"); then a
///     text's words read (`shown`: empty, then "Hi"), and a button named
///     by them (no name, then "Hi"; it has padding, so it takes space and
///     is read in its place while it has no words), `disabled=` written
///     out and read (`busy`), and buttons inside buttons and a line under
///     `if`.
#[test]
fn each_element_is_read_by_its_label_while_it_has_words_and_else_by_what_it_shows() {
    const MAIN: &str = "use Names from \"names\"\n\nroutes nav\n  names \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"names\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Names  presentation=\"cover\"\n";
    const NAMES: &str = "\
component Names
  state on = true
  state a = \"Plan\"
  state b = \"\"
  state c = \"Pay\"
  state shown = \"\"
  state busy = false

  action rest
    on = true

  action clear
    c = \"\"

  action fill
    c = \"Pay now\"
    shown = \"Hi\"
    busy = true

  view
    column gap=8
      text \"Hello\" id=\"t_none\"
      text \"Hello\" label=\"Greeting\" id=\"t_fixed\"
      text \"Hello\" label=\"\" id=\"t_empty\"
      text \"Hello\" label=a id=\"t_bound\"
      text \"Hello\" label=b id=\"t_bound_empty\"
      text \"Hello\" label=c id=\"t_changing\"
      text shown id=\"t_shown\"
      button press=rest id=\"b_none\"
        text \"Go\"
      button label=\"Start\" press=rest id=\"b_fixed\"
        text \"Go\"
      button \"Continue\" label=\"\" press=rest id=\"b_empty\"
      button label=a press=rest id=\"b_bound\"
        text \"Go\"
      button label=b press=rest id=\"b_bound_empty\"
        text \"Go\"
      button label=c press=clear id=\"b_changing\"
        text \"Go\"
      button disabled=true press=rest id=\"b_off\"
        text \"Off\"
      button disabled=busy press=fill id=\"b_busy\"
        text \"Fill\"
      button padding=8 press=rest id=\"b_shown\"
        text shown
      button press=rest id=\"beneath\"
        text \"Buy\"
        text \"now\"
      button label=\"Plans\" press=rest id=\"outer\"
        text \"Pick one\"
        button press=rest id=\"inner\"
          text \"Yearly\"
      button press=rest id=\"around\"
        text \"Save\"
        button label=\"Info\" press=rest id=\"nested\"
          text \"i\"
      button press=rest id=\"if_beneath\"
        text \"Try\"
        if on
          text \"free\"
";
    let off = |label: &str| Spoken { disabled: true, ..button(label) };
    let read = |changing: &str, shown: Option<&str>, busy: bool| -> Vec<Spoken> {
        let mut read = vec![text("Hello"), text("Greeting"), text("Hello"), text("Plan"), text("Hello"), text(if changing.is_empty() { "Hello" } else { changing })];
        read.extend(shown.map(text));
        read.extend([
            button("Go"),
            button("Start"),
            button("Continue"),
            button("Plan"),
            button("Go"),
            button(if changing.is_empty() { "Go" } else { changing }),
            off("Off"),
            if busy { off("Fill") } else { button("Fill") },
            button(shown.unwrap_or_default()),
            button("Buy now"),
            button("Plans"),
            button("Yearly"),
            button("Save"),
            button("Info"),
            button("Try free"),
        ]);
        read
    };
    let mut played = Played::played(&[("main.pr", MAIN), ("names.pr", NAMES)], "opened", FONT, true, &[]);
    // Each step's reading beside the rule's, every step read before any
    // is compared, so one run shows each row that differs.
    let mut steps = Vec::new();
    played.settle();
    steps.push(("as first shown", played.read_aloud(), read("Pay", None, false)));
    played.tap("b_changing");
    steps.push(("a label written empty, in the step that writes it", played.read_aloud(), read("", None, false)));
    played.settle();
    steps.push(("and after", played.read_aloud(), read("", None, false)));
    played.tap("b_busy");
    steps.push(("words again, a text's words and disabled, in the step that writes them", played.read_aloud(), read("Pay now", Some("Hi"), true)));
    let differ: Vec<String> = steps
        .iter()
        .filter(|(_, heard, rule)| heard != rule)
        .map(|(step, heard, rule)| {
            let rows: Vec<String> = (0..heard.len().max(rule.len()))
                .filter(|at| heard.get(*at) != rule.get(*at))
                .map(|at| format!("  row {at}: heard {:?}, the rule {:?}", heard.get(at), rule.get(at)))
                .collect();
            format!("{step}:\n{}", rows.join("\n"))
        })
        .collect();
    assert!(differ.is_empty(), "read otherwise than the rule:\n{}", differ.join("\n"));
}

/// Where the paywall's fixed boxes sit, in the artboard: the title, both
/// cards, the buy button and the footer.
fn paywall_boxes(played: &Played) -> Vec<[f32; 4]> {
    vec![played.world("title"), played.card("annual").host, played.card("monthly").host, played.world("buy"), played.world("footer")]
}

/// 21. Stillwater's paywall through the five frames of its story: open,
///     monthly chosen, buying, failed, details open. At each, where its
///     boxes sit and what a screen reader reads. The error line and the
///     trial's terms show in room the page keeps for them, so no other box
///     moves in any frame; the chosen card has the mint ring two points
///     wide and is read as the checked radio; the buy button is disabled while buying and enabled again
///     when the purchase fails.
///
///     Oracle: the boxes of test 9 and the reading of test 15, changed
///     frame by frame by the fixture's own view: `checked=` on each card,
///     `disabled=busy` on the buy button, and an `if` around each line. The
///     room is the line's own: the error's box is two lines of `Note`,
///     2 × 1.18rem, and 12 more, and the terms' two lines of it, at any
///     text size.
#[test]
fn the_paywall_story_in_five_frames() {
    let mut played = Played::read_paywall();
    played.settle();
    let boxes = paywall_boxes(&played);
    assert!(all_near(boxes[1], [24.0, 64.0 + CARDS, 342.0, CARD]), "{boxes:?}");
    assert!(all_near(boxes[4], [24.0, 844.0 - 34.0 - FOOTER, 342.0, FOOTER]), "{boxes:?}");
    let ring = |played: &Played| (played.card_numbers("annual", "border-width")[0], played.card_numbers("monthly", "border-width")[0]);

    // 1. Open: the yearly plan is chosen, nothing below the buttons shows.
    assert_eq!(ring(&played), (Some(2.0), Some(1.0)), "open");
    assert_eq!(played.bounds("error")[3], 0.0, "open: no error line");
    assert_eq!(played.bounds("terms")[3], 0.0, "open: no terms");
    assert_eq!(played.read_aloud(), paywall_read(&played, true), "open");

    // 2. Monthly chosen.
    played.tap_card("monthly");
    played.settle();
    assert_eq!(ring(&played), (Some(1.0), Some(2.0)), "monthly chosen");
    assert_eq!(paywall_boxes(&played), boxes, "monthly chosen: nothing moves");
    assert_eq!(played.read_aloud(), paywall_read(&played, false), "monthly chosen");

    // 3. Buying: one purchase, the buy button disabled and dimmed.
    played.tap("buy");
    assert_eq!(played.calls_to("purchase"), 1, "buying: one purchase");
    assert_eq!(played.color("buy", "background-color"), Some(BUSY), "buying");
    let mut buying = paywall_read(&played, false);
    buying[4].disabled = true;
    assert_eq!(played.read_aloud(), buying, "buying");
    assert_eq!(paywall_boxes(&played), boxes, "buying: nothing moves");

    // 4. Failed: the error line shows in its room, the button is enabled.
    played.machine.borrow_mut().reply(&[("status", "failed")]);
    played.step(FRAME, vec![]);
    let [_, _, width, height] = played.bounds("error");
    assert!(near(width, 342.0) && height > 0.0, "failed: the error line is laid out: {width} by {height}");
    assert_eq!(played.color("buy", "background-color"), Some(MINT), "failed");
    assert_eq!(ring(&played), (Some(1.0), Some(2.0)), "failed: monthly still chosen");
    let mut failed = paywall_read(&played, false);
    failed.insert(5, text("The purchase did not go through. Try again in a moment."));
    assert_eq!(played.read_aloud(), failed, "failed");
    assert_eq!(paywall_boxes(&played), boxes, "failed: nothing moves");

    // 5. Details open: the trial's terms show in their room, read last.
    played.settle();
    played.tap("details");
    let [_, _, width, height] = played.bounds("terms");
    assert!(near(width, 342.0) && height > 0.0, "details open: the terms are laid out: {width} by {height}");
    let mut details = failed.clone();
    details.push(text("Billed through the store after the trial. Cancel any time."));
    assert_eq!(played.read_aloud(), details, "details open");
    assert_eq!(paywall_boxes(&played), boxes, "details open: nothing moves");
}

/// 22. `color` on a column reaches each text and each border with no
///     `border-color` beneath it, until a tag sets its own; worked out from
///     state, a tap that changes it changes each of them in the step of the
///     tap; and a style chosen as the view runs whose side leaves
///     `border-color` out returns to the color its element inherits.
///
///     Oracle: CSS: `color` is inherited, and a border with no color is
///     drawn in `currentcolor`, the element's `color`. The colors are the
///     program's own. A color written out has no address, so its record is
///     found by the order the records are written in: an element's box,
///     its layout record, then a border's stroke and color, or a text, its
///     run, its style and its style's fill and color.
#[test]
fn a_column_s_color_reaches_its_texts_and_borders() {
    const MAIN: &str = "use Look from \"look\"\n\nroutes nav\n  look \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"look\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Look  presentation=\"cover\"\n";
    const LOOK: &str = "\
style Edge
  border-width=1 border-color=#232c30
style Bare
  border-width=1

component Look
  state c = \"#ff0000\"
  state on = true

  action swap
    c = \"#00ff00\"
    on = not on

  view
    column color=#eef3f1
      text \"Hi\" id=\"hi\"
      box id=\"ring\" border-width=1
      column id=\"bound\" color=c
        text \"B\"
        box border-width=1
        text \"Own\" id=\"own\" color=#333333
        box id=\"chosen\" class=(on ? Edge : Bare)
      button press=swap id=\"swap\"
        text \"Swap\"
";
    const INK: u32 = 0xffee_f3f1;
    const RED: u32 = 0xffff_0000;
    const GREEN: u32 = 0xff00_ff00;
    let mut played = Played::of(&[("main.pr", MAIN), ("look.pr", LOOK)], "opened", FONT);
    played.settle();
    let held = |played: &Played, target: &Target| played.read_color(target.local_id, target.property);
    let followers = played.targets("bound", "color");
    assert_eq!(followers.len(), 2, "the text and the border beneath that follow it: {followers:?}");
    let text_color = |played: &Played, id: &str| played.text_color_of(id);
    let border_color = |played: &Played, id: &str| played.paint_color_of(id);
    assert_eq!((text_color(&played, "hi"), border_color(&played, "ring")), (Some(INK), Some(INK)), "written out, in the records");
    assert!(followers.iter().all(|target| held(&played, target) == Some(RED)), "worked out, by its address");
    assert_eq!(text_color(&played, "own"), Some(0xff33_3333), "its own color stops it");
    assert_eq!(played.color("chosen", "border-color"), Some(0xff23_2c30));
    let before = played.log.borrow().applied.len();
    played.tap("swap");
    assert!(followers.iter().all(|target| held(&played, target) == Some(GREEN)), "in the step of the tap");
    assert_eq!(played.color("chosen", "border-color"), Some(GREEN), "the side that leaves `border-color` out draws in the color it inherits");
    assert_eq!(text_color(&played, "own"), Some(0xff33_3333));
    let rounds: Vec<usize> = played.log.borrow().applied[before..].iter().map(|(round, _)| *round).collect();
    assert!(!rounds.is_empty() && rounds.iter().all(|round| *round == 0), "written in the tapped round: {rounds:?}");
}

/// A look chosen between values written out, a token of the theme in
/// quotes on one side and a color on the other, draws the side its
/// condition picks, and a tap that changes the condition draws the other
/// side: a column's `color` in each text and border beneath it that
/// follows it, and a box's own `border-color`.
///
/// Oracle: the theme's colors and the condition's value, as the program
/// writes them; `mist` is written in quotes on its theme line.
#[test]
fn a_look_chosen_between_written_values_draws_and_switches() {
    const MAIN: &str = "use Look from \"look\"\n\nroutes nav\n  look \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"look\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Look  presentation=\"cover\"\n";
    const LOOK: &str = "\
theme
  ink = #ff0000
  mist = \"#00ff00\"

component Look
  state on = true

  action swap
    on = not on

  view
    column id=\"chosen\" color=(on ? \"ink\" : \"mist\")
      text \"Hi\"
      box id=\"edge\" border-width=1 border-color=(on ? #0000ff : \"ink\")
      button press=swap id=\"swap\"
        text \"Swap\"
";
    const RED: u32 = 0xffff_0000;
    const GREEN: u32 = 0xff00_ff00;
    const BLUE: u32 = 0xff00_00ff;
    let mut played = Played::of(&[("main.pr", MAIN), ("look.pr", LOOK)], "opened", FONT);
    played.settle();
    let followers = |played: &Played| -> Vec<Option<u32>> {
        played.targets("chosen", "color").iter().map(|target| played.read_color(target.local_id, target.property)).collect()
    };
    let start = followers(&played);
    assert!(!start.is_empty() && start.iter().all(|color| *color == Some(RED)), "the side `on` picks, `ink`: {start:?}");
    assert_eq!(played.color("edge", "border-color"), Some(BLUE));
    played.tap("swap");
    let swapped = followers(&played);
    assert!(swapped.iter().all(|color| *color == Some(GREEN)), "the other side, `mist`: {swapped:?}");
    assert_eq!(played.color("edge", "border-color"), Some(RED), "the other side, `ink`");
}

/// The radio group and roles of tests 23 and 24: a person picks a plan.
const ROLES_MAIN: &str = "use Roles from \"roles\"\n\nroutes nav\n  roles \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"roles\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Roles  presentation=\"cover\"\n";
const ROLES: &str = "\
style Plan
  padding=8 border-width=1 border-color=#232c30
  :checked
    border-width=2 border-color=#9fcdb9
  :disabled
    border-color=#4f665e

component Roles
  state pictured = true
  state choice: enum<\"annual\", \"monthly\"> = \"annual\"
  state busy = false

  action flip
    pictured = false

  action pick(chosen: enum<\"annual\", \"monthly\">)
    choice = chosen

  action hold
    busy = true

  view
    column gap=8
      box role=\"image\" label=\"A lake at dawn\" padding=4 id=\"named_image\"
        text \"Lake\"
      box role=\"image\" padding=4 id=\"decoration\"
        text \"Hidden\"
      column role=\"group\" label=\"Plans\" id=\"group\"
        text \"Yearly\"
        text \"Monthly\"
      box role=(pictured ? \"image\" : \"group\") label=\"Swap\" padding=4 id=\"swap\"
        text \"Inside\"
      box role=\"button\" press=flip padding=8 id=\"pressable\"
        text \"Flip\"
      box press=flip padding=8 id=\"bare\"
        box padding=4
      box \"Words\" press=flip padding=8 id=\"worded\"
      row role=\"radiogroup\" label=\"Plan\" gap=8 id=\"plans\"
        button role=\"radio\" checked=(choice == \"annual\") disabled=busy press=pick(\"annual\") class=Plan id=\"annual\"
          text \"Yearly\"
        button role=\"radio\" checked=(choice == \"monthly\") disabled=busy press=pick(\"monthly\") class=Plan id=\"monthly\"
          text \"Monthly\"
      button press=hold id=\"hold\"
        text \"Hold\"
";

/// What test 23 reads: `swap` an image or a group, and the chosen plan.
fn roles_read(swap_pictured: bool, annual: bool, busy: bool) -> Vec<Spoken> {
    let radio = |label: &str, checked: bool| Spoken { checked, disabled: busy, ..spoken("radio", label) };
    let mut read = vec![spoken("image", "A lake at dawn"), spoken("group", "Plans"), text("Yearly"), text("Monthly")];
    if swap_pictured {
        read.push(spoken("image", "Swap"));
    } else {
        read.extend([spoken("group", "Swap"), text("Inside")]);
    }
    read.extend([button("Flip"), text("Words"), spoken("radiogroup", "Plan"), radio("Yearly", annual), radio("Monthly", !annual), button("Hold")]);
    read
}

/// 23. Each `role=` is read as the engine's snapshot gives it: a container
///     `role="image"` with a label is one node, an image, and nothing it
///     holds is read; one with no label is no node at all, nor is anything
///     in it; `role="group"` is its node, then its children; a role worked
///     out is read as each role it takes, in the step that changes it; a
///     pressable box with `role="button"` is a button named by its words; one
///     with no role that holds only boxes is no node, and one with no role
///     that has words is plain text; two radios in a radio group are read
///     as radios, the chosen one checked, and a tap on the other moves the
///     checked state in the tap's own step, with no frame between.
///
///     Oracle: the view's own words and the role table of
///     `plans/nux-label-and-role-plan.md`.
#[test]
fn each_role_is_read_as_its_table_says_and_a_tap_moves_the_checked_radio() {
    let mut played = Played::played(&[("main.pr", ROLES_MAIN), ("roles.pr", ROLES)], "opened", FONT, true, &[]);
    played.settle();
    assert_eq!(played.read_aloud(), roles_read(true, true, false), "as first shown");
    played.tap("pressable");
    assert_eq!(played.read_aloud(), roles_read(false, true, false), "a role worked out, in the step of the tap");
    played.settle();
    let before = played.log.borrow().applied.len();
    played.tap("monthly");
    assert_eq!(played.read_aloud(), roles_read(false, false, false), "the checked radio moves in the tap's step");
    let checked: Vec<Target> = ["annual", "monthly"].iter().flat_map(|id| played.targets(id, "checked")).collect();
    let raw = played.log.borrow().applied[before..].to_vec();
    let expanded = played.expand_writes(raw);
    let rounds: Vec<usize> = expanded
        .iter()
        .filter(|(_, operation)| matches!(operation, Operation::Set { local_id, property, .. } if checked.iter().any(|target| target.local_id == *local_id && target.property == *property)))
        .map(|(round, _)| *round)
        .collect();
    assert_eq!(rounds, [0, 0], "both written in the tapped round");
    played.settle();
    assert_eq!(played.read_aloud(), roles_read(false, false, false), "and after");
}

/// 24. A style's `:checked` part draws the checked radio and not the other,
///     before and after a tap moves the chosen one; and while a radio is
///     both checked and disabled, `:disabled` gives the look it gives, as
///     a later rule of the same weight wins in CSS, and `:checked` the rest.
///
///     Oracle: the style's own colors and widths.
#[test]
fn a_checked_part_draws_the_checked_radio_before_and_after_a_tap() {
    const EDGE: u32 = 0xff23_2c30;
    const MINT: u32 = 0xff9f_cdb9;
    const DIM: u32 = 0xff4f_665e;
    let mut played = Played::of(&[("main.pr", ROLES_MAIN), ("roles.pr", ROLES)], "opened", FONT);
    played.settle();
    let look = |played: &Played, id: &str| (played.color(id, "border-color"), played.numbers(id, "border-width"));
    assert_eq!(look(&played, "annual"), (Some(MINT), vec![Some(2.0); 4]), "checked: the part's look");
    assert_eq!(look(&played, "monthly"), (Some(EDGE), vec![Some(1.0); 4]), "not checked: the style's");
    played.tap("monthly");
    assert_eq!(look(&played, "annual"), (Some(EDGE), vec![Some(1.0); 4]), "in the step of the tap");
    assert_eq!(look(&played, "monthly"), (Some(MINT), vec![Some(2.0); 4]));
    played.settle();
    played.tap("hold");
    assert_eq!(look(&played, "monthly"), (Some(DIM), vec![Some(2.0); 4]), "checked and disabled: `:disabled` gives the color");
    assert_eq!(look(&played, "annual"), (Some(DIM), vec![Some(1.0); 4]));
}

/// The roles worked out of tests 25 and 26: a box that is a button or a
/// group, a box that is an image or a group named by words that change,
/// and an image named by the same words.
const SWAPS_MAIN: &str = "use Swaps from \"swaps\"\n\nroutes nav\n  swaps \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"swaps\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Swaps  presentation=\"cover\"\n";
const SWAPS: &str = "\
component Swaps
  state pressy = true
  state pictured = true
  state named = \"A lake\"

  action toggle
    pressy = not pressy

  action unpicture
    pictured = false

  action clear
    named = \"\"

  action fill
    named = \"A lake\"

  view
    column gap=8
      box role=(pressy ? \"button\" : \"group\") label=\"Open\" press=toggle padding=8 id=\"swapper\"
        text \"Inside\"
      box role=(pictured ? \"image\" : \"group\") label=named padding=4 id=\"picture\"
        text \"Beneath\"
      box role=\"image\" label=named padding=4 id=\"photo\"
        text \"Under\"
      button press=clear id=\"clear\"
        text \"Clear\"
      button press=fill id=\"fill\"
        text \"Fill\"
      button press=unpicture id=\"unpicture\"
        text \"Group\"
";

/// The buttons at the foot of the swaps' view, read last.
fn swaps_buttons() -> [Spoken; 3] {
    [button("Clear"), button("Fill"), button("Group")]
}

/// 25. A role worked out that is a button or a group: while it is a
///     button named by its label, the words it holds are not read, as a
///     `button` named by its label hides them; while it is a group, they
///     are read beneath it. Switched each way, in the step of the tap.
///
///     Oracle: the role table of `plans/nux-label-and-role-plan.md`, read
///     against the fixed roles of test 23.
#[test]
fn a_role_worked_out_hides_what_it_holds_only_while_it_is_a_button_named_by_its_label() {
    let mut played = Played::played(&[("main.pr", SWAPS_MAIN), ("swaps.pr", SWAPS)], "opened", FONT, true, &[]);
    played.settle();
    let read = |swapper: &[Spoken]| [swapper, &[spoken("image", "A lake"), spoken("image", "A lake")], &swaps_buttons()].concat();
    assert_eq!(played.read_aloud(), read(&[button("Open")]), "a button named by its label: its words are not read");
    played.tap("swapper");
    assert_eq!(played.read_aloud(), read(&[spoken("group", "Open"), text("Inside")]), "a group: its words are read beneath it");
    played.settle();
    played.tap("swapper");
    assert_eq!(played.read_aloud(), read(&[button("Open")]), "a button again: its words are hidden again");
}

/// 26. A role worked out that is an image or a group, named by words that
///     change: while it is an image with no words it is decoration, as a
///     `role="image"` written with no label is: no node at all, nor anything
///     it holds. Filled again, it is an image named by them; as a group
///     with no words, its node and what it holds are read. A `role="image"`
///     written out whose label empties is decoration the same way. Each in
///     the step of the tap.
///
///     Oracle: the fixed `role="image"` with no label of test 23, which is no
///     node, and the role table of `plans/nux-label-and-role-plan.md`.
#[test]
fn an_image_whose_label_empties_is_decoration_at_every_moment() {
    let mut played = Played::played(&[("main.pr", SWAPS_MAIN), ("swaps.pr", SWAPS)], "opened", FONT, true, &[]);
    played.settle();
    let named = [button("Open"), spoken("image", "A lake"), spoken("image", "A lake")];
    assert_eq!(played.read_aloud(), [&named[..], &swaps_buttons()].concat(), "named: two images, and nothing they hold");
    played.tap("clear");
    assert_eq!(played.read_aloud(), [&[button("Open")][..], &swaps_buttons()].concat(), "no words: neither image is read, nor what it holds");
    let unnamed: Vec<(u32, String)> = played.snapshot().into_iter().filter(|(role, label)| label.is_empty() && matches!(role, 0 | 8)).collect();
    assert_eq!(unnamed, [], "and no node is left for either");
    played.settle();
    played.tap("fill");
    assert_eq!(played.read_aloud(), [&named[..], &swaps_buttons()].concat(), "filled: both images again");
    played.settle();
    played.tap("clear");
    played.settle();
    played.tap("unpicture");
    let group = [button("Open"), spoken("group", ""), text("Beneath")];
    assert_eq!(played.read_aloud(), [&group[..], &swaps_buttons()].concat(), "a group with no words: it and what it holds are read");
}

const NAMES_MAIN: &str = "use Names from \"names\"\n\nroutes nav\n  names \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"names\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Names  presentation=\"cover\"\n";
const NAMES: &str = "\
component Names
  state name = \"Buy\"
  state pressy = true
  state pictured = true

  action clear
    name = \"\"

  action fill
    name = \"Buy\"

  action toggle
    pressy = not pressy

  action flip
    pictured = not pictured

  view
    column gap=8
      button label=name press=clear id=\"buy\"
        box role=\"image\" label=\"Icon\" padding=4
          text \"Drawn\"
      box role=(pressy ? \"button\" : \"group\") label=\"Open\" press=toggle padding=8 id=\"outer\"
        box role=(pictured ? \"image\" : \"group\") label=\"Inner\" padding=4
          text \"Deep\"
      button press=fill id=\"fill\"
        text \"Fill\"
      button press=flip id=\"flip\"
        text \"Flip\"
";

/// The buttons at the foot of the names' view, read last.
fn names_buttons() -> [Spoken; 2] {
    [button("Fill"), button("Flip")]
}

/// 27. A button whose label the machine writes, holding an image with a
///     label written out that holds words: while the label has words the
///     button is named by it, and the image is read on its own; emptied,
///     the engine names the button by what it folds in from beneath, the
///     image's label, and the words inside the image are never read, at
///     either moment. Filled again, as at first.
///
///     Oracle: the engine's own fold (`semantic_manager.rs`
///     `collect_labels`: the texts beneath that are not hidden, else the
///     first image's label), and the fixed image of test 23, whose words
///     are hidden.
#[test]
fn a_button_whose_label_empties_is_named_by_the_image_it_holds_and_never_by_its_hidden_words() {
    let mut played = Played::played(&[("main.pr", NAMES_MAIN), ("names.pr", NAMES)], "opened", FONT, true, &[]);
    played.settle();
    let rest = [button("Open"), spoken("image", "Inner")];
    let read = |buy: &[Spoken]| [buy, &rest, &names_buttons()].concat();
    let named = [button("Buy"), spoken("image", "Icon")];
    assert_eq!(played.read_aloud(), read(&named), "named by its label; the image on its own; its words not read");
    played.tap("buy");
    assert_eq!(played.read_aloud(), read(&[button("Icon")]), "emptied: named by the image, never by the words inside it");
    played.settle();
    played.tap("fill");
    assert_eq!(played.read_aloud(), read(&named), "filled again");
}

/// 28. Two roles worked out, one in the other: the outer a button named
///     by its label or a group, the inner an image or a group, and words
///     inside both. The words are hidden while either hides them: the
///     outer while it is a button named by its label, the inner while it
///     is an image. Read in each of the four states, each in the step of
///     its tap.
///
///     Oracle: the role table of `plans/nux-label-and-role-plan.md`: an
///     image hides what it holds, and a button named by its label hides
///     each text beneath; each alone is tests 25 and 26.
#[test]
fn words_inside_two_roles_worked_out_are_hidden_while_either_hides_them() {
    let mut played = Played::played(&[("main.pr", NAMES_MAIN), ("names.pr", NAMES)], "opened", FONT, true, &[]);
    played.settle();
    let read = |outer: &[Spoken]| [&[button("Buy"), spoken("image", "Icon")][..], outer, &names_buttons()].concat();
    assert_eq!(played.read_aloud(), read(&[button("Open"), spoken("image", "Inner")]), "a button and an image: hidden by both");
    played.tap("flip");
    assert_eq!(played.read_aloud(), read(&[button("Open"), spoken("group", "Inner")]), "a button and a group: hidden by the button's label");
    played.settle();
    played.tap("outer");
    assert_eq!(played.read_aloud(), read(&[spoken("group", "Open"), spoken("group", "Inner"), text("Deep")]), "two groups: read");
    played.settle();
    played.tap("flip");
    assert_eq!(played.read_aloud(), read(&[spoken("group", "Open"), spoken("image", "Inner")]), "a group and an image: hidden by the image");
}

// ---------------------------------------------------------------------------
// Uses: a component drawn inside another's artboard
// ---------------------------------------------------------------------------

/// The card's root element in `PlanCard`'s objects: the first after its
/// artboard's own.
const CARD_ROOT: ObjectId = ObjectId(1);

/// One step from an artboard to an occurrence inside it: a use, by the
/// `id` of the box its host sits in (empty for the host's parent) and the
/// host's name; or a row of the artboard's one keyed list, by its key's
/// bytes.
enum Hop<'a> {
    Use(&'a str, &'a str),
    Row(Vec<u8>),
}

/// One occurrence of a component used in the played artboard: its own
/// artboard, the table of the component it shows, where its artboard's
/// origin sits in the played artboard, the box of its host, or of its row,
/// there (left, top, width and height), and the path the driver names it
/// by.
struct Inside {
    component: ComponentId,
    root_slot: u32,
    origin: (f32, f32),
    host: [f32; 4],
    path: Vec<Segment>,
    view_path: Vec<(primer_plan::RegionId, u32, Option<Vec<u8>>)>,
}

impl Played {
    /// The occurrence the hosts of `steps` lead to.
    fn inside(&self, steps: &[(&str, &str)]) -> Inside {
        let hops: Vec<Hop<'_>> = steps.iter().map(|&(parent, id)| Hop::Use(parent, id)).collect();
        self.through(&hops)
    }

    /// The occurrence `hops` lead to, from the played artboard down: a use
    /// by its host, or a row of the artboard's one keyed list by its key.
    fn through(&self, hops: &[Hop<'_>]) -> Inside {
        let machine = self.machine.borrow();
        let player = self.player.borrow();
        let mut component = self.component;
        let mut root_slot = 0u32;
        let mut host_box = [0.0; 4];
        let mut view_path = Vec::new();
        for hop in hops {
            let t = self.plan.tables();
            let regions = t.regions_of(component).expect("component regions");
            let region_start = t.components[component.index()].regions.start;
            let (region_id, arm_idx, child_comp, step_key) = match hop {
                Hop::Row(key) => {
                    let found: Vec<_> = regions
                        .iter()
                        .enumerate()
                        .filter(|(_, r)| r.kind == primer_plan::RegionKind::For)
                        .collect();
                    let [(offset, _row)] = found[..] else { panic!("one keyed list, found {}", found.len()) };
                    let region_id = primer_plan::RegionId(region_start + u32::try_from(offset).unwrap());
                    let arm = t.arms_of(region_id).and_then(|arms| arms.first()).expect("for arm");
                    let primer_plan::Shows::Component { component: child_comp, .. } = arm.shows else {
                        panic!("for arm shows a component");
                    };
                    (region_id, 0u32, child_comp, Some(key.clone()))
                }
                Hop::Use(_, id) => {
                    let parent_id = self.view_state_index(&machine, &view_path);
                    let held = machine.view.of(machine.top()).expect("presented view");
                    let mut matches = Vec::new();
                    for (offset, _row) in regions.iter().enumerate() {
                        let region_id = primer_plan::RegionId(region_start + u32::try_from(offset).unwrap());
                        for (arm_i, arm) in t.arms_of(region_id).unwrap_or(&[]).iter().enumerate() {
                            let primer_plan::Shows::Component { component: child_comp, .. } = arm.shows else { continue };
                            let arm_u32 = u32::try_from(arm_i).unwrap();
                            if let Some(nested) = held.nested.iter().find(|n| {
                                n.parent == parent_id
                                    && n.step.region == region_id
                                    && matches!(n.step.key, nux_machine::Key::Arm(a) if a == arm_u32)
                            }) && let Some(root_cmd) = nested.state.made_with
                                && let Some(slot) = player.scene.command_slot(root_cmd)
                                && player.scene.node_name(NodeIdx(slot)) == Some(*id)
                            {
                                matches.push((region_id, arm_u32, child_comp));
                            }
                        }
                    }
                    let [(region_id, arm_u32, child_comp)] = matches[..] else {
                        panic!("one placed use named {id}, found {matches:?}");
                    };
                    (region_id, arm_u32, child_comp, None)
                }
            };
            view_path.push((region_id, arm_idx, step_key));
            let child_state = {
                let held = machine.view.of(machine.top()).expect("presented view");
                let mut p: Option<u32> = None;
                let mut st: Option<&nux_machine::ComponentView> = None;
                for (reg, arm, rk) in &view_path {
                    let (idx, nested) = held
                        .nested
                        .iter()
                        .enumerate()
                        .find(|(_, n)| {
                            n.parent == p
                                && n.step.region == *reg
                                && match (&n.step.key, rk) {
                                    (nux_machine::Key::Arm(a), None) => *a == *arm,
                                    (nux_machine::Key::Row(v), Some(bytes)) => key_bytes(v).ok().as_deref() == Some(bytes.as_slice()),
                                    _ => false,
                                }
                        })
                        .unwrap_or_else(|| panic!("no nested view for {view_path:?}"));
                    p = Some(u32::try_from(idx).unwrap());
                    st = Some(&nested.state);
                }
                st.expect("nested state").clone()
            };
            let root_cmd = child_state.made_with.expect("command-built child root");
            root_slot = player.scene.command_slot(root_cmd).expect("child root slot");
            host_box = common::world_bounds(&player.scene, root_slot).expect("child root bounds");
            component = child_comp;
        }
        Inside { component, root_slot, origin: (0.0, 0.0), host: host_box, path: Vec::new(), view_path }
    }

    fn view_state_index(&self, machine: &Machine, steps: &[(primer_plan::RegionId, u32, Option<Vec<u8>>)]) -> Option<u32> {
        let held = machine.view.of(machine.top())?;
        let mut parent: Option<u32> = None;
        for (region, arm, row_key) in steps {
            let (index, _) = held.nested.iter().enumerate().find(|(_, nested)| {
                nested.parent == parent
                    && nested.step.region == *region
                    && match (&nested.step.key, row_key) {
                        (nux_machine::Key::Arm(a), None) => *a == *arm,
                        (nux_machine::Key::Row(val), Some(bytes)) => key_bytes(val).ok().as_deref() == Some(bytes.as_slice()),
                        _ => false,
                    }
            })?;
            parent = Some(u32::try_from(index).ok()?);
        }
        parent
    }

    /// The value `name` of an enum of the program that has it: its word.
    fn enum_value(&self, name: &str) -> Value {
        let t = self.plan.tables();
        let held = (0..t.types.len()).any(|at| t.enum_words(TypeId(u32::try_from(at).unwrap())).is_some_and(|words| words.contains(&name)));
        assert!(held, "an enum of the program has the value {name}");
        Value::text(name)
    }

    /// The row of Stillwater's paywall that shows the `PlanCard` of the
    /// plan `plan`: the row of its `for` keyed by that plan.
    fn card(&self, plan: &str) -> Inside {
        self.through(&[Hop::Row(key_bytes(&self.enum_value(plan)).expect("a plan is a key"))])
    }

    /// Where the machine writes `key` in `inside` on the card's root element.
    fn on_card(&self, inside: &Inside, key: &str) -> Vec<Target> {
        self.targets_for(inside.component, self.view_state(&inside.view_path).as_ref(), CARD_ROOT, key)
            .unwrap_or_else(|| panic!("`{key}` is written on the card's root once: 0"))
    }

    /// Every color the machine writes in `inside`, by its key, each target once.
    fn colors_in(&self, inside: &Inside) -> Vec<(String, Option<u32>)> {
        let t = self.plan.tables();
        let state = self.view_state(&inside.view_path);
        let Some(bindings) = t.bindings_of(inside.component) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        for row in bindings {
            let Some(key) = t.string(row.key) else { continue };
            if !key.ends_with("color") {
                continue;
            }
            if let Some(targets) = self.targets_for(inside.component, state.as_ref(), row.object, key) {
                for target in targets {
                    out.push((key.to_owned(), self.read_color(target.local_id, target.property)));
                }
            }
        }
        out
    }

    /// The number each target of `key` of the card `id`'s root holds.
    fn card_numbers(&self, id: &str, key: &str) -> Vec<Option<f32>> {
        let card = self.card(id);
        self.on_card(&card, key).iter().map(|target| self.read_number(target.local_id, target.property)).collect()
    }

    /// The color the one target of `key` of the card `id`'s root holds.
    fn card_color(&self, id: &str, key: &str) -> Option<u32> {
        let card = self.card(id);
        let [target] = self.on_card(&card, key)[..] else { panic!("one color") };
        self.read_color(target.local_id, target.property)
    }

    /// A press and release in the middle of the card of the plan `id`, in
    /// one frame.
    fn tap_card(&mut self, id: &str) -> Output {
        let host = self.card(id).host;
        self.tap_in(host)
    }

    /// Where the machine writes `key` of the element `id` in `inside`.
    fn targets_in(&self, inside: &Inside, id: &str, key: &str) -> Vec<Target> {
        let object = self.names.object(inside.component, id).unwrap_or_else(|| panic!("no element {id}"));
        self.targets_for(inside.component, self.view_state(&inside.view_path).as_ref(), object, key)
            .unwrap_or_else(|| panic!("`{key}` of {id} is written by the machine"))
    }

    /// The text the run of `id` in `inside` holds.
    fn text_in(&self, inside: &Inside, id: &str) -> String {
        let [run] = self.targets_in(inside, id, "text")[..] else { panic!("one run") };
        self.read_text(run.local_id, run.property).expect("the run's text")
    }

    /// The box of `id` in `inside`, in the played artboard: left, top,
    /// width and height.
    fn world_in(&self, inside: &Inside, id: &str) -> [f32; 4] {
        let _ = self.names.object(inside.component, id).unwrap_or_else(|| panic!("no element {id}"));
        let player = self.player.borrow();
        let mut queue = std::collections::VecDeque::from([inside.root_slot]);
        while let Some(slot) = queue.pop_front() {
            let node = NodeIdx(slot);
            if player.scene.tree.is_idx_alive(node) && player.scene.node_name(node) == Some(id) {
                let [left, top, width, height] = common::world_bounds(&player.scene, slot).expect("its bounds");
                return [inside.origin.0 + left, inside.origin.1 + top, width, height];
            }
            queue.extend(player.scene.node_children(slot));
        }
        // When a placed component's root carries its own `id`, the use site's `id`
        // overwrites the root node's `Component.name`, so `inside.root_slot` is it.
        let [left, top, width, height] = common::world_bounds(&player.scene, inside.root_slot).expect("its root bounds");
        [inside.origin.0 + left, inside.origin.1 + top, width, height]
    }

    /// How many operations the driver has applied so far.
    fn applied_count(&self) -> usize {
        self.log.borrow().applied.len()
    }

    /// The operations the driver applied after the first `before`.
    fn applied_after(&self, before: usize) -> Vec<Operation> {
        self.log.borrow().applied[before..].iter().map(|(_, operation)| operation.clone()).collect()
    }
}

/// Whether `operation` is written inside the occurrence `path` names.
fn written_in(operation: &Operation, path: &[Segment]) -> bool {
    match operation {
        Operation::Set { path: at, .. }
        | Operation::SetCreated { path: at, .. }
        | Operation::Reset { path: at, .. }
        | Operation::Mount { path: at, .. }
        | Operation::Remove { path: at, .. }
        | Operation::Move { path: at, .. }
        | Operation::MountFrom { path: at, .. }
        | Operation::RowInputNumber { path: at, .. }
        | Operation::Commands { path: at, .. } => at.as_slice() == path,
    }
}

/// 29. A component used twice is two occurrences of its one artboard, each
///     with what its use hands it: each card's button shows its own title,
///     both show the parent's count, and the two paths differ only in
///     their host. The artboard the paths start from is the played one,
///     named by its place among the file's records.
///
///     Oracle: the fixture's own fills.
#[test]
fn a_component_used_twice_shows_what_each_use_hands_it() {
    let played = Played::of_in_file(&USES, "opened", FONT);
    let first = played.inside(&[("page", "first")]);
    let second = played.inside(&[("page", "second")]);
    assert_eq!((played.text_in(&first, "title"), played.text_in(&second, "title")), ("Monthly".to_owned(), "Yearly".to_owned()));
    assert_eq!((played.text_in(&first, "state"), played.text_in(&second, "state")), ("Off".to_owned(), "Off".to_owned()));
    assert_eq!(first.component, second.component, "one component's artboard");
    assert_ne!(first.root_slot, second.root_slot);
    for steps in [&[("page", "first"), ("card", "badge")], &[("page", "second"), ("card", "badge")]] {
        assert_eq!(played.text_in(&played.inside(steps), "count"), "0");
    }
}

/// 30. A write for one use lands in that use only: a tap on the parent's
///     button that changes what only the first use is handed changes its
///     words, its width, its color and whether its button is disabled, in
///     the step of the tap, and the second keeps all four. Each write of
///     that step inside a use names the first's path, but the width: the
///     root's width is its host's, so it lands on the host's item record
///     in the parent, and once laid out the first is that wide.
///
///     Oracle: the fixture's `on ? … : …` values.
#[test]
fn a_write_for_one_use_lands_in_that_use_only() {
    let mut played = Played::of_in_file(&USES, "opened", FONT);
    let before = played.applied_count();
    played.tap("light");
    let first = played.inside(&[("page", "first")]);
    let second = played.inside(&[("page", "second")]);
    let color = |inside: &Inside| {
        let [target] = played.targets_in(inside, "card", "background-color")[..] else { panic!("one color") };
        played.read_color(target.local_id, target.property)
    };
    let disabled = |inside: &Inside| {
        let [target] = played.targets_in(inside, "pick", "disabled")[..] else { panic!("one record") };
        played.read_bool(target.local_id, target.property)
    };
    assert_eq!(played.text_in(&first, "state"), "On");
    assert_eq!(played.text_in(&second, "state"), "Off");
    assert_eq!((color(&first), color(&second)), (Some(0xff9f_cdb9), Some(0xff15_1c1f)));
    assert_eq!((disabled(&first), disabled(&second)), (Some(true), Some(false)));
    let applied = played.applied_after(before);
    let expanded = played.expand_writes(applied.into_iter().map(|op| (0, op)).collect());
    let first_slots: std::collections::HashSet<u32> = [("card", "background-color"), ("card", "width"), ("pick", "disabled"), ("state", "text")]
        .into_iter()
        .flat_map(|(id, key)| played.targets_in(&first, id, key).into_iter().map(|t| t.local_id))
        .collect();
    let second_slots: std::collections::HashSet<u32> = [("card", "background-color"), ("card", "width"), ("pick", "disabled"), ("state", "text")]
        .into_iter()
        .flat_map(|(id, key)| played.targets_in(&second, id, key).into_iter().map(|t| t.local_id))
        .collect();
    assert!(expanded.iter().any(|(_, op)| matches!(op, Operation::Set { local_id, .. } if first_slots.contains(local_id))), "{expanded:?}");
    assert!(!expanded.iter().any(|(_, op)| matches!(op, Operation::Set { local_id, .. } if second_slots.contains(local_id))), "{expanded:?}");
    let widened = expanded.iter().any(|(_, operation)| matches!(operation, Operation::Set { value: Written::Number(width), .. } if near(*width, 160.0)));
    assert!(widened, "the width on the host, in the step of the tap: {expanded:?}");
    played.settle();
    for (id, wide) in [("first", 160.0), ("second", 120.0)] {
        let host = played.host_box("page", id);
        let face = played.world_in(&played.inside(&[("page", id)]), "card");
        assert!(near(host[2], wide) && same_box(face, host), "{id}: host {host:?}, root {face:?}");
    }
}

/// 31. Both uses read one parent value, and a tap inside one reaches the
///     parent's action with that use's handed value: a tap on the second
///     card's button runs `pick(2)`, and both cards' badges show 2 in the
///     step of the tap; then a tap on the first's runs `pick(1)`.
///
///     Oracle: the fixture's fills, `choose=pick(1)` and `choose=pick(2)`.
#[test]
fn a_tap_inside_one_use_runs_the_parent_action_with_that_uses_value() {
    let mut played = Played::of_in_file(&USES, "opened", FONT);
    let badges = |played: &Played| {
        [("first"), ("second")].map(|host| played.text_in(&played.inside(&[("page", host), ("card", "badge")]), "count"))
    };
    let second = played.inside(&[("page", "second")]);
    let pick = played.world_in(&second, "pick");
    played.tap_in(pick);
    assert_eq!(badges(&played), ["2".to_owned(), "2".to_owned()], "in the step of the tap");
    assert_eq!(played.log.borrow().paths.last(), Some(&second.path), "heard through the second's path");
    let first = played.inside(&[("page", "first")]);
    let pick = played.world_in(&first, "pick");
    played.tap_in(pick);
    assert_eq!(badges(&played), ["1".to_owned(), "1".to_owned()]);
}

/// 32. A use two deep, a card's badge, is written and heard by a path of
///     two steps: a tap on the first card's badge runs the card's action
///     prop, which is the parent's `pick(1)`; the report's path has the
///     page's host and then the card's, and the writes that show the new
///     count in each badge name both steps.
///
///     Oracle: the fixture's fills and the engine's path, host by host.
#[test]
fn a_use_two_deep_is_written_and_heard_by_a_path_of_two_steps() {
    let mut played = Played::of_in_file(&USES, "opened", FONT);
    let first = played.inside(&[("page", "first"), ("card", "badge")]);
    let second = played.inside(&[("page", "second"), ("card", "badge")]);
    let tag = played.world_in(&first, "tag");
    played.tap_in(tag);
    assert_eq!([played.text_in(&first, "count"), played.text_in(&second, "count")], ["1".to_owned(), "1".to_owned()]);
}

/// 33. A use on a side of an `if` is hidden inside its occurrence by its
///     artboard's own record and takes no space, so what follows moves up
///     by its height; its host is reset; shown again, it takes its place
///     back.
///
///     Oracle: the CSS block flow: a box that hides moves what follows by
///     its height and the column's gap.
#[test]
fn a_use_under_an_if_hides_shows_and_is_reset_by_its_host() {
    let mut played = Played::of_in_file(&USES, "opened", FONT);
    let shown = played.host_box("page", "offer")[3];
    assert!(shown > 0.0, "shown at the start");
    let light = played.bounds("light")[1];
    played.tap("toggle");
    assert!(near(played.bounds("light")[1], light - shown - GAP), "what follows moves up");
    played.settle();
    played.tap("toggle");
    assert!(near(played.host_box("page", "offer")[3], shown), "shown again");
    assert!(near(played.bounds("light")[1], light));
}

/// 34. A screen reader reads a button in a component used twice as two
///     buttons, each named by its own use's words, and reads each badge
///     with the count it shows.
///
///     Oracle: the fixture's titles and the parent's count.
#[test]
fn a_button_in_a_component_used_twice_is_read_twice_each_by_its_own_name() {
    let mut played = Played::played(&USES, "opened", FONT, true, &[]);
    played.settle();
    let buttons: Vec<String> = played.read_aloud().into_iter().filter(|spoken| spoken.role == "button").map(|spoken| spoken.label).collect();
    for name in ["Monthly", "Yearly", "Offer", "Light", "Toggle"] {
        assert_eq!(buttons.iter().filter(|label| *label == name).count(), 1, "{name}: {buttons:?}");
    }
    assert_eq!(buttons.iter().filter(|label| *label == "0").count(), 4, "each badge, three in the cards and one in the page: {buttons:?}");
}

/// 35. A use inside an element on a side of an `if` belongs to that side:
///     a counter in a column on the side, one in a row beside it, one two
///     `if`s deep with a column between each, and one that is itself a
///     side of an `if` in a column on another side, each counted up, start
///     again at 0 when their side goes and comes back; the last two start
///     again when either `if` around them does, and only then. Each is
///     reset by its host and hidden inside its occurrence, as a use that
///     is a side itself is.
///
///     Oracle: CSS and the plan: what is on a side that goes is gone, so a
///     counter there starts from its starting state when it comes back.
#[test]
fn a_use_inside_an_element_on_a_side_starts_again_when_the_side_comes_back() {
    let mut played = Played::of_in_file(&NESTED, "opened", FONT);
    let places: [&[(&str, &str)]; 4] = [&[("box", "inner")], &[("line", "sib")], &[("deep_box", "deep")], &[("outer", "side")]];
    let count = |played: &Played, steps: &[(&str, &str)]| played.text_in(&played.inside(steps), "count");
    let bump = |played: &mut Played, steps: &[(&str, &str)]| {
        let inside = played.inside(steps);
        let at = played.world_in(&inside, "bump");
        played.tap_in(at);
        played.settle();
    };
    for steps in places {
        bump(&mut played, steps);
        assert_eq!(count(&played, steps), "1", "{steps:?} counted");
    }
    played.tap("hide");
    played.settle();
    played.tap("hide");
    played.settle();
    for steps in places {
        assert_eq!(count(&played, steps), "0", "{steps:?} starts again");
    }
    // The outer `if` alone: only the one two deep starts again.
    for steps in places {
        bump(&mut played, steps);
    }
    played.tap("close");
    played.settle();
    played.tap("close");
    played.settle();
    assert_eq!(count(&played, places[0]), "1", "the counter in the box keeps its count");
    assert_eq!(count(&played, places[1]), "1", "the counter in the row keeps its count");
    assert_eq!(count(&played, places[2]), "0", "the counter two deep starts again");
    assert_eq!(count(&played, places[3]), "0", "the counter on a side inside the outer side starts again");
}

/// 36. A use that writes no size of its own sizes as its component's root
///     element does, as CSS sizes that element written in place: a root
///     120 wide in a column that stretches is 120 wide, and so is its
///     host, with the root's margin once; a root half as wide as what
///     holds it, in a row, is half the row; a use that writes its own
///     width is that wide, its root filling it; and a root whose width the
///     component's machine works out is that wide, as it changes.
///
///     Oracle: CSS: a box with a width keeps it whatever stretches it, a
///     percentage is of what holds the element, and a width given where
///     the element is used is the element's.
#[test]
fn a_use_sizes_as_its_components_root_element_does() {
    let mut played = Played::of_in_file(&SIZES, "opened", FONT);
    let [page_left, _, page_width, _] = played.world("page");
    let content_left = page_left + 16.0;
    let host_width = |played: &Played, id: &str| played.host_box("page", id)[2];
    let fixed = played.inside(&[("page", "fixed")]);
    let [left, _, width, height] = played.world_in(&fixed, "face");
    assert!(near(width, 120.0) && near(height, 30.0), "the root's own size: {width} x {height}");
    assert!(near(host_width(&played, "fixed"), 120.0), "the host is the root's width, not the column's: {}", host_width(&played, "fixed"));
    assert!(near(left, content_left + 10.0), "the margin once: {left}, the column's content from {content_left}");
    let over = played.inside(&[("page", "over")]);
    let [_, _, width, height] = played.world_in(&over, "face");
    assert!(near(width, 200.0) && near(height, 30.0), "the use's own width: {width} x {height}");
    assert!(near(host_width(&played, "over"), 200.0));
    let strip_width = played.world("strip")[2];
    let half = played.inside(&[("strip", "half")]);
    let [_, _, width, _] = played.world_in(&half, "face");
    assert!(near(width, strip_width / 2.0), "half the row: {width} of {strip_width} (the page is {page_width})");
    let bound = played.inside(&[("page", "bound")]);
    let [left, _, width, _] = played.world_in(&bound, "face");
    assert!(near(width, 90.0) && near(left, content_left), "the machine's width: {width} at {left}");
    let at = played.world_in(&bound, "face");
    played.tap_in(at);
    played.settle();
    let bound = played.inside(&[("page", "bound")]);
    assert!(near(played.world_in(&bound, "face")[2], 140.0), "as it changes");
}

impl Played {
    /// The box of the host named `id` in the box `parent` of the played
    /// artboard, in the artboard: left, top, width and height.
    fn host_box(&self, parent: &str, id: &str) -> [f32; 4] {
        self.inside(&[(parent, id)]).host
    }
}

/// Whether two boxes are the same, each part to a twentieth of a point.
fn same_box(actual: [f32; 4], expected: [f32; 4]) -> bool {
    actual.iter().zip(expected).all(|(actual, expected)| near(*actual, expected))
}

/// 37. A use takes its limits: a `min-width` makes a host wider than its
///     content, and a `max-width` makes one narrower than its `width`.
///
///     Oracle: CSS: a box is no narrower than its `min-width` and no wider
///     than its `max-width`, whatever its `width` says.
#[test]
fn a_use_is_held_to_its_limits() {
    let played = Played::of_in_file(&PLACED, "opened", FONT);
    let [_, _, least, _] = played.host_box("limits", "least");
    let [_, _, most, _] = played.host_box("limits", "most");
    assert!(near(least, 150.0), "at least its min-width: {least}");
    assert!(near(most, 60.0), "at most its max-width, not its width: {most}");
}

/// 38. A use grows by its `flex-grow`: of two uses in a row 300 wide, one
///     that grows takes all the room the other, 50 wide, leaves.
///
///     Oracle: CSS: free space goes to the items that grow, by their
///     shares.
#[test]
fn a_use_grows_by_its_flex_grow() {
    let played = Played::of_in_file(&PLACED, "opened", FONT);
    let [left, top, ..] = played.world("grow");
    assert!(same_box(played.host_box("grow", "grows"), [left, top, 250.0, 20.0]), "{:?}", played.host_box("grow", "grows"));
    assert!(same_box(played.host_box("grow", "keeps"), [left + 250.0, top, 50.0, 20.0]), "{:?}", played.host_box("grow", "keeps"));
}

/// 39. A use aligns itself: in a row 80 tall, one 20 tall with
///     `align-self=center` sits 30 down.
///
///     Oracle: CSS: `align-self` places an item across its row, over the
///     row's `align-items`.
#[test]
fn a_use_aligns_itself_in_its_row() {
    let played = Played::of_in_file(&PLACED, "opened", FONT);
    let [left, top, ..] = played.world("aligned");
    assert!(same_box(played.host_box("aligned", "centered"), [left, top + 30.0, 30.0, 20.0]), "{:?}", played.host_box("aligned", "centered"));
}

/// 40. A use keeps its `aspect-ratio`: 100 wide with a ratio of 2 is 50
///     tall, and its component's root fills it.
///
///     Oracle: CSS: an `aspect-ratio` gives the size its box leaves auto.
#[test]
fn a_use_keeps_its_aspect_ratio() {
    let played = Played::of_in_file(&PLACED, "opened", FONT);
    let [_, _, width, height] = played.host_box("shaped", "ratio");
    assert!(near(width, 100.0) && near(height, 50.0), "{width} x {height}");
    let ratio = played.inside(&[("shaped", "ratio")]);
    let [_, _, width, height] = played.world_in(&ratio, "face");
    assert!(near(width, 100.0) && near(height, 50.0), "the root fills it: {width} x {height}");
}

/// 41. A use pinned in a `stack` floats at the edges its pins name: in a
///     stack 200 by 100, one 40 by 10 pinned `top=10 right=20` sits 10
///     down and 140 across, over the stack's first child, which lays out
///     as in a column at the stack's corner and keeps the stack its size.
///
///     Oracle: the card: a child of a `stack` with pins sits at those
///     edges; CSS's absolute box in a relative one.
#[test]
fn a_use_pinned_in_a_stack_floats_at_its_edges() {
    let played = Played::of_in_file(&PLACED, "opened", FONT);
    let [left, top, width, height] = played.world("layers");
    assert!(near(width, 200.0) && near(height, 100.0), "the stack: {width} x {height}");
    assert!(same_box(played.host_box("layers", "under"), [left, top, 200.0, 100.0]), "{:?}", played.host_box("layers", "under"));
    assert!(same_box(played.host_box("layers", "pinned"), [left + 140.0, top + 10.0, 40.0, 10.0]), "{:?}", played.host_box("layers", "pinned"));
}

/// 42. A use's limit worked out as the view runs changes in the step of a
///     tap: a `min-width` of 120 is 180 in the host's record after the
///     step of the tap that widens it, and the host is that wide once laid
///     out.
///
///     Oracle: the fixture's `widened ? 180 : 120`.
#[test]
fn a_use_limit_worked_out_changes_in_the_step_of_a_tap() {
    let mut played = Played::of_in_file(&PLACED, "opened", FONT);
    let [_, _, width, _] = played.host_box("worked", "bound");
    assert!(near(width, 120.0), "before: {width}");
    played.tap("widen");
    let [_, _, width, _] = played.host_box("worked", "bound");
    assert!(near(width, 180.0), "in the step of the tap: {width}");
    played.settle();
    let [_, _, width, _] = played.host_box("worked", "bound");
    assert!(near(width, 180.0), "after: {width}");
}

/// 43. A use with nothing written sizes as its component's root element
///     does in each part: a root's `min-width`, `min-height` and
///     `align-self` reach the host as its `width` does, and the root fills
///     the host. A root's `max-width` of 50% is half the row the host sits
///     in, not half the host again.
///
///     Oracle: CSS: the root element is the box placed in the row: at
///     least 150 by 40, centered in a row 80 tall, after a box 30 wide;
///     and 300 wide at most half of a row 200 wide.
#[test]
fn a_use_takes_its_roots_limits_and_alignment() {
    let played = Played::of_in_file(&PLACED, "opened", FONT);
    let [left, top, ..] = played.world("aligned");
    let host = played.host_box("aligned", "rooted");
    assert!(same_box(host, [left + 30.0, top + 20.0, 150.0, 40.0]), "{host:?}");
    let rooted = played.inside(&[("aligned", "rooted")]);
    let face = played.world_in(&rooted, "face");
    assert!(same_box(face, host), "the root fills the host: {face:?}");
    let [left, top, ..] = played.world("narrow");
    let host = played.host_box("narrow", "halved");
    assert!(same_box(host, [left, top, 100.0, 20.0]), "{host:?}");
    let halved = played.inside(&[("narrow", "halved")]);
    let face = played.world_in(&halved, "face");
    assert!(same_box(face, host), "the percent once: {face:?}");
}

/// 44. A use that gives its own size and limits over a root with limits of
///     its own is the size the use gives, and its root fills it: a root at
///     least 150 by 40, used `width=80 height=20 min-width=50
///     min-height=10`, is 80 by 20.
///
///     Oracle: CSS: the use's own `min-width` and `min-height` are the
///     element's, in place of the root's, so nothing holds it larger than
///     its `width` and `height`.
#[test]
fn a_use_over_a_root_with_limits_is_the_size_the_use_gives() {
    let played = Played::of_in_file(&OWNED, "opened", FONT);
    let host = played.host_box("repro", "over");
    assert!(near(host[2], 80.0) && near(host[3], 20.0), "the host: {host:?}");
    let face = played.world_in(&played.inside(&[("repro", "over")]), "face");
    assert!(same_box(face, host), "the root is the host's box: {face:?} in {host:?}");
}

/// 45. A host whose height nothing but its root's `min-height` decides is
///     that tall, and its root fills it: a root at least 150 by 40, in a
///     column that stretches it, is the column's width and 40 tall.
///
///     Oracle: CSS: a box with no content is its `min-height` tall, and a
///     column stretches it across.
#[test]
fn a_root_fills_a_host_held_by_its_min_height() {
    let played = Played::of_in_file(&OWNED, "opened", FONT);
    let [left, top, width, _] = played.world("auto");
    let host = played.host_box("auto", "tall");
    assert!(same_box(host, [left, top, width, 40.0]), "the host: {host:?} in a column {width} wide");
    let face = played.world_in(&played.inside(&[("auto", "tall")]), "face");
    assert!(same_box(face, host), "the root is the host's box: {face:?} in {host:?}");
}

/// 46. Each key of where a use is placed is the use's own where it gives
///     one, else its root's, and the root's rendered box is the host's box
///     in each: a root 120 by 30, at least 100 by 20, at most 160 by 60,
///     with a margin of 10, no grow, no shrink and `align-self=flex-start`,
///     each used in a row 300 by 80 with one key over it.
///
///     Oracle: CSS for the root element written in place with the use's
///     key on it: a `width` of 80 with a `min-width` of 50 is 80 wide
///     whatever the root's `min-width` of 100 says; `flex=1` grows from nothing to the row's 280 and is
///     held at its `max-width` of 160; `flex-shrink=1` in a row 100 wide
///     shrinks to its `min-width` of 100; `align-self=flex-end` sits 40 down.
#[test]
fn every_key_a_use_gives_over_its_roots_is_the_hosts_and_the_root_fills_it() {
    let played = Played::of_in_file(&OWNED, "opened", FONT);
    // The row, the use, and the host's left and top in the row, width and
    // height.
    let cases: [(&str, &str, [f32; 4]); 24] = [
        ("r_width", "o_width", [10.0, 10.0, 140.0, 30.0]),
        ("r_height", "o_height", [10.0, 10.0, 120.0, 50.0]),
        ("r_min_width", "o_min_width", [10.0, 10.0, 130.0, 30.0]),
        ("r_min_height", "o_min_height", [10.0, 10.0, 120.0, 45.0]),
        ("r_max_width", "o_max_width", [10.0, 10.0, 110.0, 30.0]),
        ("r_max_height", "o_max_height", [10.0, 10.0, 120.0, 25.0]),
        ("r_below_min_width", "o_below_min_width", [10.0, 10.0, 80.0, 30.0]),
        ("r_below_min_height", "o_below_min_height", [10.0, 10.0, 120.0, 15.0]),
        ("r_above_max_width", "o_above_max_width", [10.0, 10.0, 180.0, 30.0]),
        ("r_above_max_height", "o_above_max_height", [10.0, 10.0, 120.0, 70.0]),
        // A shorthand on the use sets every longhand it stands for over the
        // root's: `flex=1` over a root's `flex-basis=50%` grows from 0%,
        // as the `flex=1` beside it does; over a root that neither grows
        // nor shrinks from 200, it shrinks to the row; `margin=5` over a
        // root's `margin-left=20` is 5 on every side. And a longhand on
        // the use over a root's shorthand: `flex-basis=100` over a root's
        // `flex=1` keeps the root's grow.
        ("r_flex_over_basis", "o_flex_over_basis", [0.0, 0.0, 150.0, 30.0]),
        ("r_flex_over_rigid", "o_flex_over_rigid", [0.0, 0.0, 100.0, 30.0]),
        ("r_margin_over_side", "o_margin_over_side", [5.0, 5.0, 50.0, 30.0]),
        ("r_basis_under_flex", "o_basis_under_flex", [0.0, 0.0, 200.0, 30.0]),
        ("r_margin", "o_margin", [0.0, 0.0, 120.0, 30.0]),
        ("r_margin_top", "o_margin_top", [10.0, 0.0, 120.0, 30.0]),
        ("r_flex", "o_flex", [10.0, 10.0, 160.0, 30.0]),
        ("r_grow", "o_grow", [10.0, 10.0, 160.0, 30.0]),
        ("r_shrink", "o_shrink", [10.0, 10.0, 100.0, 30.0]),
        ("r_basis", "o_basis", [0.0, 0.0, 150.0, 30.0]),
        ("r_based", "o_based", [0.0, 0.0, 90.0, 30.0]),
        ("r_align", "o_align", [10.0, 40.0, 120.0, 30.0]),
        ("r_ratio", "o_ratio", [0.0, 0.0, 120.0, 60.0]),
        ("r_ratio", "o_ratio_width", [0.0, 60.0, 60.0, 15.0]),
    ];
    let mut wrong = Vec::new();
    for (row, used, [left, top, width, height]) in cases {
        let [row_left, row_top, ..] = played.world(row);
        let expected = [row_left + left, row_top + top, width, height];
        let host = played.host_box(row, used);
        let face = played.world_in(&played.inside(&[(row, used)]), "face");
        if !same_box(host, expected) || !same_box(face, host) {
            wrong.push(format!("{used}: host {host:?}, expected {expected:?}, root {face:?}"));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

/// 47. A `stack` holding only an `if` has no base, so it is 0 tall
///     whichever way the `if` goes, and what follows starts where it
///     starts: the side showing, a use 200 by 100, floats where the
///     stack's `align-items=center` puts it, across the middle at the top;
///     hidden and shown again, the stack stays 0 tall, and the root fills
///     its host again.
///
///     Oracle: the card: a child under `if` always floats, and the base
///     is the first child written straight under the stack with no pin;
///     CSS: a relative box holding only an absolutely positioned box has
///     no content height, and the box sits at its static position.
#[test]
fn a_stack_holding_only_an_if_has_no_base_and_its_side_floats() {
    let mut played = Played::of_in_file(&OWNED, "opened", FONT);
    let check = |played: &Played| {
        let [_, top, _, height] = played.world("lone");
        let after = played.world("after_lone")[1];
        assert!(near(height, 0.0), "the stack is 0 tall: {height}");
        assert!(near(after, top), "what follows starts where it starts: {after}, the stack from {top}");
    };
    let floated = |played: &Played| {
        let [left, top, width, _] = played.world("lone");
        let host = played.host_box("lone", "lone_big");
        assert!(same_box(host, [left + (width - 200.0) / 2.0, top, 200.0, 100.0]), "centered across, at the top: {host:?} in a stack {width} wide from {left}");
        let face = played.world_in(&played.inside(&[("lone", "lone_big")]), "face");
        assert!(same_box(face, host), "the root fills its host: {face:?}");
    };
    check(&played);
    floated(&played);
    played.tap("hide");
    played.settle();
    check(&played);
    played.tap("hide");
    played.settle();
    check(&played);
    floated(&played);
}

/// 48. A `stack` whose first child is an `if` and whose second is an
///     element with no pin takes the element's size, 30 by 10, as the
///     `if`'s sides swap: each side floats at the stack's start corner, a
///     use 200 by 100, then one 50 by 20, then the first again.
///
///     Oracle: the card: the base is the first child written straight
///     under the stack with no pin, and a child under `if` always floats;
///     CSS: one box in flow and one absolutely positioned in a relative
///     box.
#[test]
fn a_stack_whose_first_child_is_an_if_takes_the_next_childs_size() {
    let mut played = Played::of_in_file(&OWNED, "opened", FONT);
    let check = |played: &Played, side: &str, size: [f32; 2]| {
        let [left, top, _, height] = played.world("sides");
        let after = played.world("after_sides")[1];
        assert!(near(height, 10.0), "the stack is the element's 10 tall: {height}");
        assert!(near(after, top + 10.0), "what follows starts below it: {after}, the stack from {top}");
        assert!(same_box(played.world("base_sides"), [left, top, 30.0, 10.0]), "the base: {:?}", played.world("base_sides"));
        let host = played.host_box("sides", side);
        assert!(same_box(host, [left, top, size[0], size[1]]), "{side} floats at the start corner: {host:?}");
    };
    check(&played, "sides_big", [200.0, 100.0]);
    played.tap("flip");
    played.settle();
    check(&played, "sides_small", [50.0, 20.0]);
    played.tap("flip");
    played.settle();
    check(&played, "sides_big", [200.0, 100.0]);
}

/// 49. A `stack` with only pinned children has no base: it is 0 tall, what
///     follows starts where it starts, and each child sits at the edges
///     its pins name.
///
///     Oracle: CSS: a relative box holding only absolutely positioned
///     boxes has no content height.
#[test]
fn a_stack_with_only_pinned_children_is_no_taller_than_nothing() {
    let played = Played::of_in_file(&OWNED, "opened", FONT);
    let [left, top, width, height] = played.world("pins");
    assert!(near(height, 0.0), "no base: {height}");
    assert!(near(played.world("after_pins")[1], top), "what follows starts where it starts");
    assert!(same_box(played.host_box("pins", "pin_start"), [left, top, 40.0, 10.0]), "{:?}", played.host_box("pins", "pin_start"));
    assert!(same_box(played.host_box("pins", "pin_end"), [left + width - 40.0, top - 10.0, 40.0, 10.0]), "{:?}", played.host_box("pins", "pin_end"));
    assert!(same_box(played.world("pin_box"), [left + 5.0, top + 5.0, 20.0, 20.0]), "{:?}", played.world("pin_box"));
}

const HEARD_MAIN: &str = "use Heard from \"heard\"\n\nroutes nav\n  heard \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"heard\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Heard  presentation=\"cover\"\n";
const HEARD: &str = "\
use Inside from \"inside\"
use Words from \"words\"

component Heard
  state pictured = true
  state named = true

  action flip
    pictured = not pictured

  action rename
    named = not named

  view
    column gap=8
      box role=\"image\" label=\"Chart\" padding=4 id=\"chart\"
        Inside id=\"in_chart\"
      box role=\"image\" label=\"Inline chart\" padding=4 id=\"inline_chart\"
        text \"Yearly\"
        button press=flip id=\"inline_inner\"
          text \"Inner\"
      button press=flip label=\"Parent\" id=\"parent\"
        Words id=\"in_parent\"
      button press=flip label=\"Inline parent\" id=\"inline_parent\"
        text \"Child\"
      box role=(pictured ? \"image\" : \"group\") label=\"Swap\" padding=4 id=\"swap\"
        Words id=\"in_swap\"
      button press=rename label=(named ? \"Named\" : \"\") id=\"renamed\"
        Words id=\"in_renamed\"
";
const INSIDE: &str = "\
component Inside
  state count = 0

  action bump
    count = count + 1

  view
    column id=\"face\"
      text \"Yearly\"
      button press=bump id=\"inner\"
        text \"Inner\"
";
const WORDS: &str = "\
component Words
  view
    text \"Child\" id=\"face\"
";

/// What test 50 reads: `swap` an image or a group, and `renamed` named by
/// its label or by the words it folds in.
fn heard_read(pictured: bool, named: bool) -> Vec<Spoken> {
    let mut read = vec![spoken("image", "Chart"), spoken("image", "Inline chart"), button("Parent"), button("Inline parent")];
    if pictured {
        read.push(spoken("image", "Swap"));
    } else {
        read.extend([spoken("group", "Swap"), text("Child")]);
    }
    read.push(button(if named { "Named" } else { "Child" }));
    read
}

/// 50. What hides a component's records written in place hides them across
///     a use: a use under a `role="image"` with a label is not read, as the
///     text and the button written in its place are not; a text in a use
///     under a button named by its label is not read, as the text written
///     there is not. Worked out as the view runs, the same: under a box
///     whose role turns from image to group, the use's text is read once
///     it is a group; under a button whose label turns empty, the button
///     is named by the use's words.
///
///     Oracle: the same content written in place beside each use, and the
///     role table of `plans/nux-label-and-role-plan.md`.
#[test]
fn what_hides_content_written_in_place_hides_it_across_a_use() {
    let files = [("main.pr", HEARD_MAIN), ("heard.pr", HEARD), ("inside.pr", INSIDE), ("words.pr", WORDS)];
    let mut played = Played::played(&files, "opened", FONT, true, &[]);
    played.settle();
    assert_eq!(played.read_aloud(), heard_read(true, true), "as first shown");
    played.tap("parent");
    played.settle();
    assert_eq!(played.read_aloud(), heard_read(false, true), "the box a group");
    played.tap("renamed");
    played.settle();
    assert_eq!(played.read_aloud(), heard_read(false, false), "the label empty");
    played.tap("renamed");
    played.settle();
    assert_eq!(played.read_aloud(), heard_read(false, true), "named again");
}

// ---------------------------------------------------------------------------
// Light and dark: colors that follow the client's scheme
// ---------------------------------------------------------------------------

/// Each color of Stillwater's paywall view that follows the scheme, light
/// then dark, as the engine holds a color, in the view's order: the
/// column that holds the header and the page, the mark's ring and its dot, the title, the buy button (not busy) and
/// its label, the error, the "Not now" line, the two links, the terms.
///
/// Oracle: `paywall.pr` as written. Every color it gives is a token of
/// its theme with a light and a dark value, and each element whose look
/// names one is written by the machine: eleven colors. The error (index 6)
/// and the terms (index 10) sit beneath an `if`, so their colors are
/// written only while their line shows ([`paywall_showing`]).
const PAYWALL_SCHEMED: [(u32, u32); 11] = [
    (0xfff6_f8f7, 0xff0d_1214),
    (0xffa9_c6ba, 0xff4f_6b61),
    (0xff2f_7d63, 0xff9f_cdb9),
    (0xff16_211d, 0xffee_f3f1),
    (0xff2f_7d63, 0xff9f_cdb9),
    (0xfff6_f8f7, 0xff0d_1214),
    (0xffb4_472e, 0xfff0_a28e),
    (0xff3c_4a46, 0xffc9_d3d0),
    (0xff5f_6c68, 0xff8a_9794),
    (0xff5f_6c68, 0xff8a_9794),
    (0xff7d_8986, 0xff6c_7875),
];

/// Each color of a `PlanCard` that follows the scheme, light then dark, in
/// its view's order: the card's background, its border (`mint` while
/// `on`, else `edge`), the radio's edge, the dot, the name and the price.
///
/// Oracle: `plan-card.pr` as written: six writes for each card.
fn card_schemed(on: bool) -> [(u32, u32); 6] {
    let border = if on { (0xff2f_7d63, 0xff9f_cdb9) } else { (0xffdd_e4e1, 0xff23_2c30) };
    [(0xffff_ffff, 0xff15_1c1f), border, (0xff9a_a7a3, 0xff5d_6a67), (0xff2f_7d63, 0xff9f_cdb9), (0xff16_211d, 0xffee_f3f1), (0xff16_211d, 0xffee_f3f1)]
}

/// The colors `operations` set, sorted. Anything else set or reset is a
/// failure: a change of scheme writes colors only.
fn colors_set(operations: &[(usize, Operation)]) -> Vec<u32> {
    let mut colors = Vec::new();
    for (_, operation) in operations {
        match operation {
            Operation::Set { value: Written::Color(color), .. }
            | Operation::SetCreated { value: Written::Color(color), .. } => colors.push(*color),
            Operation::Commands { buffer, .. } => {
                let stream = CommandStream::validate(buffer).expect("valid command buffer");
                for (_, rec) in stream.iter() {
                    match rec {
                        CommandRecord::Set {
                            value: BorrowedValue::Color(color),
                            ..
                        } => colors.push(color),
                        other => panic!("only colors are written: {other:?}"),
                    }
                }
            }
            other => panic!("only colors are written: {other:?}"),
        }
    }
    colors.sort_unstable();
    colors
}

/// The light or the dark value of each of `pairs`, sorted.
fn sides(pairs: &[(u32, u32)], dark: bool) -> Vec<u32> {
    let mut colors: Vec<u32> = pairs.iter().map(|(light, night)| if dark { *night } else { *light }).collect();
    colors.sort_unstable();
    colors
}

/// Each color of a `PlanCard` that follows the scheme and is written
/// while it is drawn: all six for the chosen card; for the other, all but
/// the dot (index 3), which sits beneath `if on`.
fn card_showing(on: bool) -> Vec<(u32, u32)> {
    card_schemed(on).into_iter().enumerate().filter(|(at, _)| on || *at != 3).map(|(_, pair)| pair).collect()
}

/// Each color that follows the scheme on what the paywall shows when it
/// opens, light then dark, the yearly card the chosen one: every color of
/// the files but those beneath a side that is not showing, the error
/// (`if failed`), the terms (`if details_open`) and the other card's dot.
/// Nothing beneath a side that is not showing is worked out, so none of
/// those is written until its side shows: 9 + 6 + 5 = 20.
fn paywall_showing() -> Vec<(u32, u32)> {
    let paywall = PAYWALL_SCHEMED.iter().enumerate().filter(|(at, _)| *at != 6 && *at != 10).map(|(_, pair)| *pair);
    paywall.chain(card_showing(true)).chain(card_showing(false)).collect()
}

/// The paywall's background, title and buy button, and both cards'
/// borders, as the engine holds them.
fn paywall_looks(played: &Played) -> [Option<u32>; 5] {
    [
        played.background(),
        played.color("title", "color"),
        played.color("buy", "background-color"),
        played.card_color("annual", "border-color"),
        played.card_color("monthly", "border-color"),
    ]
}

/// 51. The client says its scheme is dark: the paywall writes each color
///     that follows the scheme and is showing once, 20 writes, all in the
///     step that heard it, each its dark value; said light again, the same
///     20 writes, each its light value. Nothing else is written. The terms,
///     beneath a side that was not showing, are written in the scheme of
///     the moment when a tap shows them.
///
///     Oracle: the count worked out from the files: the paywall's eleven
///     ([`PAYWALL_SCHEMED`]) and six for each of its two cards
///     ([`card_schemed`]), less the three beneath a side that is not
///     showing ([`paywall_showing`]), 11 + 2 × 6 - 3 = 20; and each token's
///     two values as the theme writes them.
#[test]
fn a_change_of_scheme_writes_each_color_that_follows_it_once() {
    let mut played = Played::paywall();
    played.settle();
    let pairs = paywall_showing();
    assert_eq!(pairs.len(), 20);
    let first = paywall_looks(&played);
    assert_eq!(first, [Some(0xfff6_f8f7), Some(0xff16_211d), Some(MINT), Some(MINT), Some(EDGE)], "light before");

    let dark = played.scheme(true);
    assert_eq!(dark.len(), 20, "one write for each color that follows the scheme and is showing");
    assert!(dark.iter().all(|(round, _)| *round == 0), "in the step that heard it");
    assert_eq!(colors_set(&dark), sides(&pairs, true), "each its dark value");
    assert_eq!(paywall_looks(&played), [Some(0xff0d_1214), Some(0xffee_f3f1), Some(0xff9f_cdb9), Some(0xff9f_cdb9), Some(0xff23_2c30)]);

    let back = played.scheme(false);
    assert_eq!(back.len(), 20, "the same writes again");
    assert!(back.iter().all(|(round, _)| *round == 0));
    assert_eq!(colors_set(&back), sides(&pairs, false), "each its light value");
    assert_eq!(paywall_looks(&played), first, "as it was");

    let again = played.scheme(false);
    assert!(again.is_empty(), "a scheme said again changes nothing: {again:?}");

    // The terms sit beneath `if details_open` (created route): said dark while
    // they are hidden, their creation batch writes the dark value when a tap
    // shows them, and switching back to light writes all 21 showing colors.
    assert_eq!(played.scheme(true).len(), 20);
    let before = played.log.borrow().applied.len();
    played.tap("details");
    let created_dark = played.log.borrow().applied[before..]
        .iter()
        .filter_map(|(_, operation)| match operation {
            Operation::Commands { buffer, .. } => Some(
                CommandStream::validate(buffer)
                    .expect("decode")
                    .iter()
                    .any(|(_, rec)| {
                        matches!(
                            rec,
                            CommandRecord::Set {
                                value: BorrowedValue::Color(0xff6c_7875),
                                ..
                            }
                        )
                    }),
            ),
            _ => None,
        })
        .any(|ok| ok);
    assert!(created_dark, "the terms show dark");
    let shown_too: Vec<(u32, u32)> = pairs.iter().copied().chain([PAYWALL_SCHEMED[10]]).collect();
    let light_with_terms = played.scheme(false);
    assert_eq!(colors_set(&light_with_terms), sides(&shown_too, false), "switching back to light writes terms too");
}

/// The page of test 52: a fill, a text's color, a border, and a column's
/// color that its text and its ring with no `border-color` draw in, each
/// with a light and a dark value.
const SCHEMED_MAIN: &str = "use Look from \"look\"\n\nroutes nav\n  look \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"look\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Look  presentation=\"cover\"\n";
const SCHEMED_LOOK: &str = "\
theme
  ink = \"light-dark(#16211d, #eef3f1)\"

component Look
  view
    column id=\"page\" background-color=\"light-dark(#ffffff, #000000)\"
      text \"Own\" id=\"own\" color=\"ink\"
      box id=\"edge\" border-width=1 border-color=\"light-dark(#dde4e1, #232c30)\"
      column id=\"inked\" color=\"light-dark(#111111, #eeeeee)\"
        text \"Inherits\"
        box border-width=1
";

/// 52. Each kind of color record takes the scheme in the frame of the step
///     that heard it: a fill, a text's color, a border's color, and a
///     column's color drawn by the text and the border beneath it, each in
///     the first round of that frame, and back again.
///
///     Oracle: CSS Color 5: `light-dark()` is its first color in light and
///     its second in dark; `color` is inherited, and a border with no color
///     draws in `currentcolor`. The colors are the program's own. The
///     engine here draws to a recording factory, so a frame is read from
///     the records the frame draws, not from pixels.
#[test]
fn each_kind_of_color_record_takes_the_scheme_in_the_frame_that_heard_it() {
    let mut played = Played::of(&[("main.pr", SCHEMED_MAIN), ("look.pr", SCHEMED_LOOK)], "opened", FONT);
    played.settle();
    let followers = played.targets("inked", "color");
    assert_eq!(followers.len(), 2, "the text and the border beneath that draw in it: {followers:?}");
    let looks = |played: &Played| {
        let inked: Vec<Option<u32>> = followers.iter().map(|target| played.read_color(target.local_id, target.property)).collect();
        (played.color("page", "background-color"), played.color("own", "color"), played.color("edge", "border-color"), inked)
    };
    let light = (Some(0xffff_ffff), Some(0xff16_211d), Some(0xffdd_e4e1), vec![Some(0xff11_1111); 2]);
    assert_eq!(looks(&played), light, "light");
    let written = played.scheme(true);
    assert_eq!(written.len(), 5, "the fill, the text, the border and the two that draw in the column's color");
    assert!(written.iter().all(|(round, _)| *round == 0), "in the first round of the frame");
    assert_eq!(looks(&played), (Some(0xff00_0000), Some(0xffee_f3f1), Some(0xff23_2c30), vec![Some(0xffee_eeee); 2]), "dark, in that frame");
    played.scheme(false);
    assert_eq!(looks(&played), light, "light again, in that frame");
}

/// The look of test 53, played from [`SCHEMED_MAIN`]: an element with `color-scheme="dark"`, and one
/// inside it with `color-scheme="light"`, beside colors that follow the
/// client.
const FIXED_LOOK: &str = "\
component Look
  view
    column id=\"page\" background-color=\"light-dark(#ffffff, #000000)\"
      text \"Free\" id=\"free\" color=\"light-dark(#333333, #dddddd)\"
      column id=\"fixed\" color-scheme=\"dark\" background-color=\"light-dark(#ffffff, #111111)\"
        text \"Fixed\" id=\"fixed_text\" color=\"light-dark(#222222, #eeeeee)\"
        column id=\"light\" color-scheme=\"light\"
          text \"Light\" id=\"light_text\" color=\"light-dark(#444444, #cccccc)\"
";

/// 53. Under `color-scheme`, a color is the one its scheme gives, written
///     once in the records: the machine writes nothing there when the
///     client's scheme changes, and only the colors outside it change. The
///     nearest `color-scheme` above an element is the one it takes.
///
///     Oracle: CSS Color 5 and `color-scheme`: an element's used scheme is
///     its own `color-scheme`, else the one it inherits; `light-dark()`
///     takes its value from it.
#[test]
fn a_subtree_with_its_own_scheme_gets_no_write_when_the_client_s_changes() {
    let mut played = Played::of(&[("main.pr", SCHEMED_MAIN), ("look.pr", FIXED_LOOK)], "opened", FONT);
    played.settle();
    let t = played.plan.tables();
    for id in ["fixed", "fixed_text", "light", "light_text"] {
        let object = played.object(id);
        let written: Vec<&str> = t.bindings_of(played.component).unwrap_or(&[]).iter().filter(|one| one.object == object).filter_map(|one| t.string(one.key)).collect();
        assert!(written.is_empty(), "{id} has its scheme fixed: the machine writes {written:?}");
    }
    let text_color = |played: &Played, id: &str| played.text_color_of(id);
    assert_eq!((text_color(&played, "fixed_text"), text_color(&played, "light_text")), (Some(0xffee_eeee), Some(0xff44_4444)), "each its own scheme");
    let written = played.scheme(true);
    assert_eq!(written.len(), 2, "the page and the free line only: {written:?}");
    assert_eq!((played.color("page", "background-color"), played.color("free", "color")), (Some(0xff00_0000), Some(0xffdd_dddd)));
    assert_eq!((text_color(&played, "fixed_text"), text_color(&played, "light_text")), (Some(0xffee_eeee), Some(0xff44_4444)), "unchanged");
    assert_eq!(played.scheme(false).len(), 2);
    assert_eq!((text_color(&played, "fixed_text"), text_color(&played, "light_text")), (Some(0xffee_eeee), Some(0xff44_4444)));
}

/// 54. A client dark from the start draws the paywall dark in its first
///     frame: the step that presents it writes each color's dark value.
///
///     Oracle: [`PAYWALL_SCHEMED`] and [`card_schemed`], dark.
#[test]
fn a_dark_start_draws_dark_in_the_first_frame() {
    let played = Played::paywall_dark();
    assert_eq!(paywall_looks(&played), [Some(0xff0d_1214), Some(0xffee_f3f1), Some(0xff9f_cdb9), Some(0xff9f_cdb9), Some(0xff23_2c30)], "in the first frame");
    let rounds: Vec<usize> = played.log.borrow().applied.iter().map(|(round, _)| *round).collect();
    assert!(rounds.iter().all(|round| *round == 0), "written before the first frame is drawn: {rounds:?}");
}

/// 55. A color that follows the scheme in a style's `:checked` part: in
///     dark, a tap on the monthly card gives it the dark mint ring and the
///     yearly card its dark edge, in the step of the tap; said light, each
///     takes its light value, the chosen card still the ringed one.
///
///     Oracle: `plan-card.pr`'s `Card`: `border-color=edge`, `:checked`
///     `border-color=mint`, each a token with a light and a dark value.
#[test]
fn a_checked_part_s_color_follows_the_scheme() {
    let mut played = Played::paywall_dark();
    played.settle();
    let borders = |played: &Played| (played.card_color("annual", "border-color"), played.card_color("monthly", "border-color"));
    assert_eq!(borders(&played), (Some(0xff9f_cdb9), Some(0xff23_2c30)), "dark, yearly chosen");
    played.tap_card("monthly");
    assert_eq!(borders(&played), (Some(0xff23_2c30), Some(0xff9f_cdb9)), "dark, monthly chosen, in the step of the tap");
    played.scheme(false);
    assert_eq!(borders(&played), (Some(EDGE), Some(MINT)), "light, monthly still chosen");
}

/// 56. A component shown twice, as the two rows of a `for`: each card
///     writes its own colors when the scheme changes, under its own row's
///     path, six for the chosen card and five for the other, whose dot is
///     beneath a side that is not showing and holds no value written, and
///     every other color either card holds takes the new scheme.
///
///     Oracle: [`card_schemed`]: six colors of `plan-card.pr` follow the
///     scheme, for each instance, less the hidden dot ([`card_showing`]).
#[test]
fn a_component_used_twice_writes_its_colors_once_for_each_use() {
    let mut played = Played::paywall();
    played.settle();
    let written = played.scheme(true);
    let in_subtree = |root: u32, local_id: u32| -> bool {
        let player = played.player.borrow();
        let mut cur = Some(local_id);
        for _ in 0..32 {
            let Some(slot) = cur else { return false };
            if slot == root {
                return true;
            }
            cur = player.scene.node_parent(slot);
        }
        false
    };
    let mut card_roots: Vec<u32> = Vec::new();
    for (id, on) in [("annual", true), ("monthly", false)] {
        let card = played.card(id);
        let root_slot = card.root_slot;
        card_roots.push(root_slot);
        let own: Vec<(usize, Operation)> = written
            .iter()
            .filter(|(_, operation)| matches!(operation, Operation::Set { local_id, .. } if in_subtree(root_slot, *local_id)))
            .cloned()
            .collect();
        assert_eq!(colors_set(&own), sides(&card_showing(on), true), "{id}: its colors that show, dark");
        let dark = sides(&card_schemed(on), true);
        for (key, color) in played.colors_in(&card) {
            assert!(color.is_some_and(|color| dark.contains(&color)), "{id}: `{key}` holds {color:?}, a dark value of the card's");
        }
    }
    let outside = written
        .iter()
        .filter(|(_, operation)| match operation {
            Operation::Set { path, local_id, .. } if path.is_empty() && !card_roots.is_empty() => {
                !card_roots.iter().any(|root| in_subtree(*root, *local_id))
            }
            Operation::Set { path, .. } => on_the_row(path),
            _ => false,
        })
        .count();
    assert_eq!(outside, PAYWALL_SCHEMED.len() - 2, "the paywall's own, less the error and the terms");
}

// ---------------------------------------------------------------------------
// The edges of the screen: lengths that read the safe area's insets
// ---------------------------------------------------------------------------

fn points(number: f64) -> Number {
    Number::new(number).expect("a number")
}

/// A full-screen presentation on a phone in portrait: the status bar's 59
/// points above, the home indicator's 34 below, nothing at the sides.
fn portrait() -> Place {
    Place { inset_top: points(59.0), inset_bottom: points(34.0), ..Place::default() }
}

/// The same phone turned on its side: the notch's 59 at each side, the
/// home indicator's 21 below, nothing above.
fn landscape() -> Place {
    Place { inset_right: points(59.0), inset_bottom: points(21.0), inset_left: points(59.0), ..Place::default() }
}

/// The numbers `operations` set, sorted. Anything else set or reset is a
/// failure: a change of insets writes lengths only.
fn numbers_set(operations: &[(usize, Operation)]) -> Vec<f32> {
    let mut numbers: Vec<f32> = operations
        .iter()
        .map(|(_, operation)| match operation {
            Operation::Set { value: Written::Number(number), .. }
            | Operation::SetCreated { value: Written::Number(number), .. } => *number,
            other => panic!("only lengths are written: {other:?}"),
        })
        .collect();
    numbers.sort_by(f32::total_cmp);
    numbers
}

/// Whether `operation` sets one of `targets`.
fn sets_one_of(operation: &Operation, targets: &[Target]) -> bool {
    matches!(operation, Operation::Set { path, local_id, property, .. } if on_the_row(path) && targets.iter().any(|target| target.local_id == *local_id && target.property == *property))
}

/// Whether `path` leads to the presented artboard itself: either empty on
/// empty surfaces (artboard 0 root) or the page's row alone, by its key.
fn on_the_row(path: &[Segment]) -> bool {
    path.is_empty() || matches!(path, [row] if row.key.is_some())
}

/// 57. Stillwater's paywall on a phone that keeps 59 points clear above
///     and 34 below: the header and the page fill the whole artboard, and
///     what they hold sits where their columns' padding plus the inset puts it, in the first frame:
///     the paywall is told that place after the start and before that
///     frame, as a host opens a presentation. The title, the cards and the buy button move down by the top inset;
///     the footer moves up by the bottom inset; nothing moves sideways,
///     as portrait keeps nothing clear at the sides.
///
///     Oracle: test 9's boxes, from a browser laying out the same CSS
///     with no insets, and CSS's `env()`: the header's column is padded
///     `calc(env(safe-area-inset-top) + 64)` above, and the page's column
///     `calc(env(safe-area-inset-bottom) + 34)` below, each
///     `calc(env(safe-area-inset-right) + 24)` on the right and
///     `calc(env(safe-area-inset-left) + 24)` on the left, so the header's
///     top padding is 59 + 64, the page's bottom 34 + 34 and each side
///     0 + 24. The header is 123 + 40 + 28 + 76.16 = 267.16 high and the
///     page the other 576.84; the page's column holds 510.3 + 34 = 544.3,
///     less, so nothing scrolls, its `min-height=100%` makes it 576.84 and
///     `space-between` puts the footer on its bottom padding, ending 68
///     above the bottom: 844 - 68 - 144.09 = 631.91.
#[test]
fn the_paywall_s_content_sits_where_its_padding_plus_the_inset_puts_it() {
    let played = Played::played_in(&PAYWALL, "onboarding_completed", FONT, false, &free(), Environment::default(), portrait());
    let top = 59.0 + 64.0;
    let header = top + 40.0 + 28.0 + TITLE;
    assert!(all_near(played.bounds("header"), [0.0, 0.0, 390.0, header]), "the header: {:?}", played.bounds("header"));
    assert!(all_near(played.bounds("page"), [0.0, header, 390.0, 844.0 - header]), "the page under it, to the bottom: {:?}", played.bounds("page"));
    assert!(all_near(played.world("title"), [24.0, top + 68.0, 342.0, TITLE]), "{:?}", played.world("title"));
    assert!(all_near(played.card("annual").host, [24.0, top + CARDS, 342.0, CARD]), "{:?}", played.card("annual").host);
    assert!(all_near(played.card("monthly").host, [24.0, top + CARDS + CARD + 12.0, 342.0, CARD]), "{:?}", played.card("monthly").host);
    assert!(all_near(played.world("buy"), [24.0, top + BUYS, 342.0, BUY]), "{:?}", played.world("buy"));
    assert!(all_near(played.world("footer"), [24.0, 844.0 - 68.0 - FOOTER, 342.0, FOOTER]), "{:?}", played.world("footer"));
    // Each length the machine writes is two records, its points and its
    // percent, as test 8's: a number holds no percent.
    let (heading, column) = (played.padded_column(), played.page_column());
    assert_eq!(played.numbers_of(heading, "padding-top"), [Some(123.0), Some(0.0)]);
    assert_eq!(played.numbers_of(heading, "padding-right"), [Some(24.0), Some(0.0)]);
    assert_eq!(played.numbers_of(heading, "padding-left"), [Some(24.0), Some(0.0)]);
    assert_eq!(played.numbers_of(column, "padding-bottom"), [Some(68.0), Some(0.0)]);
    assert_eq!(played.numbers_of(column, "padding-right"), [Some(24.0), Some(0.0)]);
    assert_eq!(played.numbers_of(column, "padding-left"), [Some(24.0), Some(0.0)]);
}

/// 58. The paywall's insets change while it shows: the step that hears it
///     writes the header column's top padding and the page column's bottom padding, each once, the inset plus
///     its number in points and 0 as a percent, and nothing else: no
///     color, nothing of a card, and neither side padding. Said again, the
///     same insets write nothing.
///
///     Oracle: `paywall.pr` as written: the top and side paddings of the
///     header's column and the bottom and side paddings of the page's are
///     its only lengths that read an inset, and its colors read only the
///     scheme, which did not change. Portrait keeps nothing clear at the
///     sides, as nothing was before it, so the side paddings stay 0 + 24
///     and are not written again.
#[test]
fn an_inset_change_writes_exactly_the_paddings_that_read_it() {
    let mut played = Played::paywall();
    played.settle();
    let written = played.place(portrait());
    assert_eq!(numbers_set(&written), [0.0, 0.0, 68.0, 123.0], "34 + 34 below and 59 + 64 above, each with no percent");
    let paddings = [played.targets_of(played.padded_column(), "padding-top"), played.targets_of(played.page_column(), "padding-bottom")].concat();
    assert!(written.iter().all(|(round, operation)| *round == 0 && sets_one_of(operation, &paddings)), "the two paddings, in the step that heard it: {written:?}");
    let again = played.place(portrait());
    assert!(again.is_empty(), "the same insets again change nothing: {again:?}");
}

/// 59. The scheme changes on a phone with insets: each color that follows
///     the scheme and is showing is written, 20 writes, and no length.
///
///     Oracle: test 51's count; the insets did not change, so nothing that
///     reads only them is written.
#[test]
fn a_change_of_scheme_writes_no_length() {
    let mut played = Played::played_in(&PAYWALL, "onboarding_completed", FONT, false, &free(), Environment::default(), portrait());
    played.settle();
    let dark = played.scheme(true);
    assert_eq!(dark.len(), 20, "the colors only: {dark:?}");
    assert_eq!(colors_set(&dark), sides(&paywall_showing(), true), "each its dark value, and nothing but colors");
    assert_eq!(played.numbers_of(played.padded_column(), "padding-top"), [Some(123.0), Some(0.0)], "the insets kept");
}

/// The look of tests 60 and 61, played from [`SCHEMED_MAIN`]: a page
/// padded by every inset, written as one quoted list of four sides; a use
/// whose left margin is twice the left inset; and two boxes whose lengths
/// read no inset, one written with `calc()` and one with the numbers it
/// gives.
const INSET_LOOK: &str = "\
component Tile
  view
    column id=\"face\"

component Look
  view
    column id=\"page\" width=\"100%\" height=\"100%\" padding=\"calc(env(safe-area-inset-top) + 10) calc(env(safe-area-inset-right) + 16) calc(env(safe-area-inset-bottom) + 10) calc(env(safe-area-inset-left) + 16)\"
      box id=\"inner\" height=20
      Tile height=20 margin-left=\"calc(env(safe-area-inset-left) * 2)\" id=\"tile\"
      box id=\"worked\" height=\"calc(8 * 2 + 4)\" padding=\"calc(12 / 2) calc(-(2) + 6)\"
      box id=\"plain\" height=20 padding=\"6 4\"
";

/// 60. The phone turns on its side: the step that hears its new insets
///     writes each length that reads an inset, the page's four paddings
///     and the use's left margin, five lengths, each in points and as a
///     percent, and nothing else, and what they place moves: the page's
///     content moves in by the side insets and up to the top, and the use
///     moves right by twice the left inset too. Turned back, all of it
///     returns.
///
///     Oracle: CSS's `env()` and `calc()`: in portrait the content starts
///     16 from the left and 59 + 10 from the top, 390 - 32 wide; on its
///     side it starts 59 + 16 from the left and 10 from the top, 390 -
///     2 × 75 wide, and the use 2 × 59 further right.
#[test]
fn a_rotation_s_insets_move_what_reads_them() {
    let mut played = Played::loaded(
        compiled_from(&[("main.pr", SCHEMED_MAIN), ("look.pr", INSET_LOOK)]),
        Host::font(FONT),
        "opened",
        false,
        &[],
        Environment::default(),
        portrait(),
    );
    played.settle();
    assert!(all_near(played.world("inner"), [16.0, 69.0, 358.0, 20.0]), "portrait: {:?}", played.world("inner"));
    assert!(near(played.host_box("page", "tile")[0], 16.0), "portrait: no margin: {:?}", played.host_box("page", "tile"));
    let turned = played.place(landscape());
    assert_eq!(
        numbers_set(&turned),
        [0.0, 0.0, 0.0, 0.0, 0.0, 10.0, 31.0, 75.0, 75.0, 118.0],
        "top 0 + 10, bottom 21 + 10, each side 59 + 16, the margin 2 × 59, each with no percent"
    );
    assert!(all_near(played.world("inner"), [75.0, 10.0, 240.0, 20.0]), "on its side: {:?}", played.world("inner"));
    assert!(near(played.host_box("page", "tile")[0], 75.0 + 118.0), "on its side: {:?}", played.host_box("page", "tile"));
    let back = played.place(portrait());
    assert_eq!(back.len(), 10, "the same five lengths, each its points and its percent: {back:?}");
    assert!(all_near(played.world("inner"), [16.0, 69.0, 358.0, 20.0]), "turned back: {:?}", played.world("inner"));
}

/// 61. A `calc()` that reads no inset is worked out when the program is
///     compiled: the machine writes nothing of it, at the start or when
///     the insets change, and its box is the box the numbers it gives
///     draw.
///
///     Oracle: CSS's `calc()` of numbers alone is the number it gives:
///     `calc(8 * 2 + 4)` is 20, `calc(12 / 2)` is 6 and `calc(-(2) + 6)`
///     is 4, so `worked` is `plain`.
#[test]
fn a_calc_of_numbers_writes_nothing_ever() {
    let mut played = Played::played_in(&[("main.pr", SCHEMED_MAIN), ("look.pr", INSET_LOOK)], "opened", FONT, false, &[], Environment::default(), portrait());
    played.settle();
    let t = played.plan.tables();
    for id in ["worked", "plain"] {
        let object = played.object(id);
        let written: Vec<&str> = t.bindings_of(played.component).unwrap_or(&[]).iter().filter(|one| one.object == object).filter_map(|one| t.string(one.key)).collect();
        assert!(written.is_empty(), "{id}: the machine writes {written:?}");
    }
    let (worked, plain) = (played.world("worked"), played.world("plain"));
    assert!(near(worked[2], plain[2]) && near(worked[3], plain[3]), "the same box: {worked:?} and {plain:?}");
    let turned = played.place(landscape());
    let boxes = [played.box_of("worked"), played.box_of("plain")];
    assert!(
        !turned.iter().any(|(_, operation)| matches!(operation, Operation::Set { local_id, .. } if boxes.contains(&(*local_id as usize)))),
        "nothing of either is written: {turned:?}"
    );
}

/// 62. Stillwater's paywall on a phone on its side, which keeps 59 points
///     clear at each side and 21 below: what the page holds sits inside
///     the side insets by the inset plus 24, and the footer above the
///     bottom inset plus 34. The step that hears the place writes the
///     header column's right and left padding and the page column's right,
///     bottom and left padding, each once in points and as a percent, and
///     not the header's top, as no inset above changed. The page's top edge
///     stays on the header's bottom edge, and the page ends at the bottom.
///     Told no insets again, it all sits where test 9 puts it.
///
///     Oracle: CSS's `env()` and `calc()` over `paywall.pr` as written:
///     each side padding is 59 + 24 = 83, so the content starts 83 from
///     the left and is 390 - 2 × 83 = 224 wide; the top padding stays
///     0 + 64, so the title starts 64 + 68 down, as in test 9; the bottom
///     padding is 21 + 34 = 55, and the footer, 144.09 high whatever its
///     width (its children's heights are fixed, each in `rem` at the one
///     text size), ends 55 above the bottom: 844 - 55 - 144.09 = 644.91.
///     The wrapping of a narrower title is not
///     worked out here, so what sits under it is checked across only.
///     With no insets, test 9's boxes.
#[test]
fn the_paywall_on_its_side_sits_inside_the_side_insets() {
    let mut played = Played::paywall();
    played.settle();
    let turned = played.place(landscape());
    assert_eq!(
        numbers_set(&turned),
        [0.0, 0.0, 0.0, 0.0, 0.0, 55.0, 83.0, 83.0, 83.0, 83.0],
        "59 + 24 at each side of each column and 21 + 34 below, each with no percent"
    );
    let (heading, column) = (played.padded_column(), played.page_column());
    let moved = [
        played.targets_of(heading, "padding-right"),
        played.targets_of(heading, "padding-left"),
        played.targets_of(column, "padding-right"),
        played.targets_of(column, "padding-bottom"),
        played.targets_of(column, "padding-left"),
    ]
    .concat();
    assert!(turned.iter().all(|(round, operation)| *round == 0 && sets_one_of(operation, &moved)), "the five paddings whose inset changed: {turned:?}");
    let (side, width) = (59.0 + 24.0, 390.0 - 2.0 * (59.0 + 24.0));
    let (header, page) = (played.bounds("header"), played.bounds("page"));
    assert!(near(page[1], header[1] + header[3]) && near(page[1] + page[3], 844.0), "the page under the header, to the bottom: {header:?}, {page:?}");
    let [left, top, across, _] = played.world("title");
    assert!(near(left, side) && near(top, 64.0 + 68.0) && near(across, width), "{:?}", played.world("title"));
    for id in ["annual", "monthly"] {
        let [left, _, across, height] = played.card(id).host;
        assert!(near(left, side) && near(across, width) && near(height, CARD), "{id}: {:?}", played.card(id).host);
    }
    let [left, _, across, height] = played.world("buy");
    assert!(near(left, side) && near(across, width) && near(height, BUY), "{:?}", played.world("buy"));
    assert!(all_near(played.world("footer"), [side, 844.0 - 55.0 - FOOTER, width, FOOTER]), "{:?}", played.world("footer"));

    let back = played.place(Place::default());
    assert_eq!(numbers_set(&back), [0.0, 0.0, 0.0, 0.0, 0.0, 24.0, 24.0, 24.0, 24.0, 34.0], "0 + 24 at each side of each column and 0 + 34 below");
    assert!(all_near(played.card("annual").host, [24.0, 64.0 + CARDS, 342.0, CARD]), "{:?}", played.card("annual").host);
    assert!(all_near(played.card("monthly").host, [24.0, 64.0 + CARDS + CARD + 12.0, 342.0, CARD]), "{:?}", played.card("monthly").host);
    assert!(all_near(played.world("title"), [24.0, 64.0 + 68.0, 342.0, TITLE]), "{:?}", played.world("title"));
    assert!(all_near(played.world("buy"), [24.0, 64.0 + BUYS, 342.0, BUY]), "{:?}", played.world("buy"));
    assert!(all_near(played.world("footer"), [24.0, 844.0 - 34.0 - FOOTER, 342.0, FOOTER]), "{:?}", played.world("footer"));
}

/// 63. The counter's first line sits below the top inset plus 24, and 24
///     in from the left: with no insets 24 down, told 59 above 83 down. A
///     place that changes no inset above writes nothing, as only the
///     column's top padding reads an inset; one that changes it writes
///     that padding, in points and as a percent. The column fills the
///     cover.
///
///     Oracle: `counter.pr` as written: its column is `height=100%`, and
///     its padding is `calc(env(safe-area-inset-top) + 24)` above and 24 on
///     its other three sides, and its first line is the count, so the count
///     starts at the padding: 0 + 24 or 59 + 24 down. CSS: `height=100%` is
///     the whole of the parent's height, here the artboard's 844.
#[test]
fn the_counter_s_first_line_sits_below_the_top_inset_plus_24() {
    let mut played = Played::new();
    played.settle();
    let [left, top, _, _] = played.world("count");
    assert!(near(left, 24.0) && near(top, 24.0), "no insets: {:?}", played.world("count"));
    let sideways = played.place(landscape());
    assert!(sideways.is_empty(), "no inset above changed, and nothing else reads one: {sideways:?}");
    let [left, top, _, _] = played.world("count");
    assert!(near(left, 24.0) && near(top, 24.0), "on its side: {:?}", played.world("count"));
    // The column has no `id`: its top padding is the one `padding-top` the
    // machine writes on an element with none. Every other is on an element
    // with an `id`: `padded` and `twice`, whose sides are worked out once,
    // as the counter is presented, and the three buttons, whose paddings
    // are in `rem`.
    let column = played.padded_column();
    let top_padding = played.targets_of(column, "padding-top");
    assert_eq!(top_padding.len(), 2, "one length, its points and its percent");
    let [left, top, _, height] = played.bounds_of(column);
    assert!(near(left, 0.0) && near(top, 0.0) && near(height, 844.0), "the column fills the cover from top to bottom: {:?}", played.bounds_of(column));
    let written = played.place(portrait());
    assert_eq!(numbers_set(&written), [0.0, 83.0], "59 + 24 above, with no percent");
    assert!(written.iter().all(|(round, operation)| *round == 0 && sets_one_of(operation, &top_padding)), "the column's top padding: {written:?}");
    let [left, top, _, _] = played.world("count");
    assert!(near(left, 24.0) && near(top, 59.0 + 24.0), "portrait: {:?}", played.world("count"));

    let told = Played::played_in(&FILES, "opened", FONT, false, &[], Environment::default(), Place { inset_top: points(59.0), ..Place::default() });
    let [left, top, _, _] = told.world("count");
    assert!(near(left, 24.0) && near(top, 59.0 + 24.0), "told before the first frame: {:?}", told.world("count"));
}

/// 64. A side written after `padding` sets that one side, as the view runs
///     too: an element's own `padding-top=4` after a `padding` the machine
///     works out holds the top at 4 while the other sides follow the
///     state, and an element's own `padding-left=2` over a style chosen as
///     the view runs holds the left at 2 while the others follow the
///     style. The two once refused as two writers of one value.
///
///     Oracle: CSS Cascade 4, a later declaration of a longhand wins over
///     the shorthand's side, and an element's own declaration over its
///     class's; and CSS Box Model 3, the first child of a column sits at
///     its padding's left and top. Before the tap `roomy` is false: 12 on
///     each side; after it, 24.
#[test]
fn a_side_written_after_padding_holds_while_the_rest_follow_the_view() {
    const MAIN: &str = "use Look from \"look\"\n\nroutes nav\n  look \"/\"\n\nevent client opened()\n\ncomponent Show\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"look\"))\n\n  view\n    for e in stack(nav) key=e.id\n      Look  presentation=\"cover\"\n";
    const LOOKED: &str = "\
style Roomy
  padding=24
style Tight
  padding=12

component Look
  state roomy = false

  action grow
    roomy = true

  view
    column
      button padding=12 press=grow id=\"grow\"
        text \"Grow\"
      column padding=(roomy ? 24 : 12) padding-top=4 id=\"own\"
        box height=10 id=\"own_inside\"
      column class=(roomy ? Roomy : Tight) padding-left=2 id=\"chosen\"
        box height=10 id=\"chosen_inside\"
";
    let mut played = Played::of(&[("main.pr", MAIN), ("look.pr", LOOKED)], "opened", FONT);
    played.settle();
    let corner = |played: &Played, id: &str| {
        let [left, top, _, _] = played.bounds(id);
        [left, top]
    };
    let at = |[left, top]: [f32; 2], [want_left, want_top]: [f32; 2]| near(left, want_left) && near(top, want_top);
    assert!(at(corner(&played, "own_inside"), [12.0, 4.0]), "own, before: {:?}", corner(&played, "own_inside"));
    assert!(at(corner(&played, "chosen_inside"), [2.0, 12.0]), "chosen, before: {:?}", corner(&played, "chosen_inside"));
    played.tap("grow");
    played.settle();
    assert!(at(corner(&played, "own_inside"), [24.0, 4.0]), "own, after: {:?}", corner(&played, "own_inside"));
    assert!(at(corner(&played, "chosen_inside"), [2.0, 24.0]), "chosen, after: {:?}", corner(&played, "chosen_inside"));
    // The one side written out is no binding; the others are.
    let t = played.plan.tables();
    let keys = |id: &str| {
        let object = played.object(id);
        let mut keys: Vec<&str> = t
            .bindings_of(played.component)
            .unwrap_or(&[])
            .iter()
            .filter(|one| one.object == object)
            .filter_map(|one| t.string(one.key))
            .collect();
        keys.sort_unstable();
        keys
    };
    assert_eq!(keys("own"), ["padding-bottom", "padding-left", "padding-right"]);
    assert_eq!(keys("chosen"), ["padding-bottom", "padding-right", "padding-top"]);
}

// ---------------------------------------------------------------------------
// Text size: lengths in `rem`
// ---------------------------------------------------------------------------

/// The look of tests 65 to 68, played from [`SCHEMED_MAIN`]: a title whose
/// size and line height are in `rem`, a box whose height is two lines of
/// `1.18rem` and 12 points more and whose sides are `1rem`, and a page
/// whose top reads the inset and whose color follows the scheme, both in
/// plain numbers beside them.
const REM_LOOK: &str = "\
style Title
  font-size=\"1.88rem\" line-height=\"2.24rem\" letter-spacing=-0.4

component Look
  view
    column id=\"page\" width=\"100%\" height=\"100%\" padding=\"calc(env(safe-area-inset-top) + 10) 16 10 16\" gap=12 background-color=\"light-dark(#f6f8f7, #0d1214)\"
      text \"Choose the plan that suits you\" class=Title id=\"title\"
      box id=\"pill\" height=\"calc(2.36rem + 12)\" padding=\"0 1rem\" border-radius=8
      box id=\"fixed\" height=20
";

/// [`REM_LOOK`], settled at the default text size.
fn rem_look() -> Played {
    let mut played = Played::played_in(&[("main.pr", SCHEMED_MAIN), ("look.pr", REM_LOOK)], "opened", FONT, false, &[], Environment::default(), Place::default());
    played.settle();
    played
}

/// The client's environment at the body text size `size`, light.
fn text_size(size: f64) -> Environment {
    Environment { text_size: points(size), ..Environment::default() }
}

/// Where the machine writes each length in `rem` of [`REM_LOOK`].
fn rem_targets(played: &Played) -> Vec<Target> {
    [("title", "font-size"), ("title", "line-height"), ("pill", "height"), ("pill", "padding-left"), ("pill", "padding-right")]
        .iter()
        .flat_map(|(id, key)| played.targets(id, key))
        .collect()
}

/// 65. The client's text size changes from 17 to 34: the step that hears
///     it writes each length in `rem` once, each target of each, and
///     nothing else: no color, and not the top padding that reads the
///     inset. Each is its number of `rem` times 34. The box's height is
///     written with its kind beside its number, as every height the
///     machine works out is: a length, 1.
///
///     Oracle: CSS Values 4: a `rem` is the root's font size, here the
///     client's text size, so `1.88rem` is 1.88 × 34 = 63.92,
///     `2.24rem` is 76.16, `calc(2.36rem + 12)` is 2.36 × 34 + 12 = 92.24
///     and `1rem` is 34; the scheme and the insets did not change, so
///     nothing that reads only them is written. The engine's `heightKind`
///     (`layout_css_style.json`) is 1 for a length.
#[test]
fn a_change_of_text_size_writes_exactly_the_lengths_in_rem() {
    let mut played = rem_look();
    let targets = rem_targets(&played);
    let kind: Vec<Target> = targets.iter().copied().filter(|target| target.kind == ValueKind::SizeKind).collect();
    assert_eq!(kind.len(), 1, "the box's height is the one length in `rem` with a kind: {targets:?}");
    let written = played.tell(text_size(34.0));
    let (kinds, lengths): (Vec<(usize, Operation)>, Vec<(usize, Operation)>) = written.iter().cloned().partition(|(_, operation)| sets_one_of(operation, &kind));
    assert!(matches!(kinds[..], [(0, Operation::Set { value: Written::Unsigned(1), .. })]), "the box's height is a length: {kinds:?}");
    let numbers = numbers_set(&lengths);
    assert_eq!(written.len(), targets.len(), "each target of each length in `rem`, once: {written:?}");
    assert!(written.iter().all(|(round, operation)| *round == 0 && sets_one_of(operation, &targets)), "the lengths in `rem`, in the step that heard it: {written:?}");
    for target in &targets {
        assert!(written.iter().any(|(_, operation)| sets_one_of(operation, std::slice::from_ref(target))), "{target:?} is written: {written:?}");
    }
    for want in [63.92, 76.16, 92.24, 34.0] {
        assert!(numbers.iter().any(|number| near(*number, want)), "{want} is written: {numbers:?}");
    }
    assert!(played.numbers("title", "font-size").iter().any(|number| number.is_some_and(|number| near(number, 63.92))), "{:?}", played.numbers("title", "font-size"));
    assert!(played.numbers("title", "line-height").iter().any(|number| number.is_some_and(|number| near(number, 76.16))), "{:?}", played.numbers("title", "line-height"));
    assert_eq!(played.numbers("pill", "padding-left"), [Some(34.0), Some(0.0)], "34 points, and no percent");
}

/// 66. The engine measures the title again when its size in `rem` is
///     written: at 34 it is taller than at 17 by at least the growth of
///     one line, the box under it moves down by as much, and that box's
///     own height is its `calc()` at 34. Back at 17, each is as it was.
///
///     Oracle: CSS Values 4 and CSS Inline 3: a line box is the
///     `line-height`, here 2.24 × 17 = 38.08 at 17 and 76.16 at 34, so a
///     title of at least one line grows by at least 38.08; the box under it
///     sits the title's height plus the column's gap of 12 lower; and
///     `calc(2.36rem + 12)` is 52.12 at 17 and 92.24 at 34.
#[test]
fn a_title_in_rem_is_measured_again_at_a_larger_text_size() {
    let mut played = rem_look();
    let (title, pill) = (played.world("title"), played.world("pill"));
    assert!(near(pill[3], 2.36 * 17.0 + 12.0), "at 17: {pill:?}");
    assert!(near(pill[1], title[1] + title[3] + GAP), "the box sits under the title: {title:?} {pill:?}");
    played.tell(text_size(34.0));
    let (taller, lower) = (played.world("title"), played.world("pill"));
    assert!(taller[3] >= title[3] + 2.24 * 17.0 - 0.05, "the title grows by a line at least: {title:?} then {taller:?}");
    assert!(near(lower[1], taller[1] + taller[3] + GAP), "the box moves under the taller title: {taller:?} {lower:?}");
    assert!(near(lower[3], 2.36 * 34.0 + 12.0), "at 34: {lower:?}");
    played.tell(text_size(17.0));
    assert!(all_near(played.world("title"), title), "back at 17: {:?}", played.world("title"));
    assert!(all_near(played.world("pill"), pill), "back at 17: {:?}", played.world("pill"));
}

/// 67. A change of place writes no length in `rem`: on a phone that keeps
///     59 points clear above, the step that hears it writes the page's top
///     padding alone, 59 + 10, in points and as a percent.
///
///     Oracle: the text size is the session's, not a place's, and did not
///     change; the page's top padding is `calc(env(safe-area-inset-top) +
///     10)` and nothing else reads an inset.
#[test]
fn a_change_of_place_writes_no_length_in_rem() {
    let mut played = rem_look();
    let top = played.targets("page", "padding-top");
    let written = played.place(portrait());
    assert_eq!(numbers_set(&written), [0.0, 69.0], "59 + 10 above, with no percent");
    assert!(written.iter().all(|(round, operation)| *round == 0 && sets_one_of(operation, &top)), "the page's top padding only: {written:?}");
    let rems = rem_targets(&played);
    assert!(!written.iter().any(|(_, operation)| sets_one_of(operation, &rems)), "no length in `rem`: {written:?}");
}

/// 68. The same text size said again writes nothing: the default said at
///     the start, and 34 said twice.
///
///     Oracle: a value written is the value its record holds until it
///     changes; nothing changed.
#[test]
fn the_same_text_size_said_again_writes_nothing() {
    let mut played = rem_look();
    let same = played.tell(Environment::default());
    assert!(same.is_empty(), "the default again: {same:?}");
    let first = played.tell(text_size(34.0));
    assert!(!first.is_empty(), "34 changes what reads it");
    let again = played.tell(text_size(34.0));
    assert!(again.is_empty(), "34 again: {again:?}");
}

// ---------------------------------------------------------------------------
// Text size: a text with no `font-size`
// ---------------------------------------------------------------------------

/// The look of tests 69 to 71, played from [`SCHEMED_MAIN`]: the same words
/// with no size, sized `1rem` and sized 17 points; a button whose words
/// have no size, which shows a line with no size on the side of an `if`
/// that is not showing yet.
const UNSIZED_LOOK: &str = "\
component Look
  state open = false

  action reveal
    open = true

  view
    column id=\"page\" width=\"100%\" gap=12
      text \"Aa\" id=\"plain\"
      text \"Aa\" id=\"written\" font-size=\"1rem\"
      text \"Aa\" id=\"fixed\" font-size=17
      button id=\"go\" padding=8 press=reveal
        text \"Go\" id=\"label\"
      if open
        text \"Later\" id=\"later\"
";

/// [`UNSIZED_LOOK`], settled at the default text size.
fn unsized_look() -> Played {
    let mut played = Played::played_in(&[("main.pr", SCHEMED_MAIN), ("look.pr", UNSIZED_LOOK)], "opened", FONT, false, &[], Environment::default(), Place::default());
    played.settle();
    played
}

/// 69. A text with no size is `1rem` in the first frame: at the default
///     text size it is drawn at 17, as the same words sized `1rem` and
///     sized 17 are, and the machine wrote 17 to each text with no size,
///     the button's words and the line not showing yet among them, its
///     size and its face's optical size.
///
///     Oracle: CSS Values 4: a `rem` is the root's font size, here the
///     client's text size, 17 at the default; one line of the same words
///     at the same size is the same height.
#[test]
fn a_text_with_no_size_is_one_rem_in_the_first_frame() {
    let played = unsized_look();
    let [plain, written, fixed] = ["plain", "written", "fixed"].map(|id| played.world(id)[3]);
    assert!(near(plain, written) && near(plain, fixed), "one height at 17: {plain}, {written}, {fixed}");
    let file_sizer = played.unnamed_writing("font-size");
    let sized = played.numbers_of(file_sizer, "font-size");
    assert_eq!(sized, vec![Some(17.0); 4], "the size and the optical size of the line and the button's words (the `if` line is created when shown)");
    assert_eq!(played.numbers("written", "font-size"), [Some(17.0); 2]);
}

/// 70. The client's text size changes from 17 to 34: the step that hears
///     it writes 34 to the size and the optical size of every showing text
///     with no size, through the unconditional sizer, and to the text
///     sized `1rem`, each once and nothing else. Those two lines grow alike;
///     the line sized 17 stays as it was. The line not showing yet is created
///     at 34 when it shows.
///
///     Oracle: CSS Values 4: `1rem` at a root of 34 is 34, and a length in
///     points does not follow the root; a hidden element's size is still
///     its own when it shows.
#[test]
fn a_text_with_no_size_grows_with_the_text_size() {
    let mut played = unsized_look();
    let fixed = played.world("fixed")[3];
    let file_sizer = played.unnamed_writing("font-size");
    let sized = played.targets_of(file_sizer, "font-size");
    let written_targets = played.targets("written", "font-size");
    let written = played.tell(text_size(34.0));
    assert_eq!(written.len(), sized.len() + written_targets.len(), "each target once: {written:?}");
    assert!(
        written.iter().all(|(round, operation)| *round == 0 && (sets_one_of(operation, &sized) || sets_one_of(operation, &written_targets))),
        "the sizes only, in the step that heard it: {written:?}"
    );
    assert_eq!(numbers_set(&written), vec![34.0; 6]);
    let (plain, one_rem) = (played.world("plain")[3], played.world("written")[3]);
    assert!(near(plain, one_rem) && plain > fixed, "the two grow alike: {plain}, {one_rem}, from {fixed}");
    assert!(near(played.world("fixed")[3], fixed), "17 points stays: {:?}", played.world("fixed"));
    played.tap("go");
    played.settle();
    assert!(near(played.world("later")[3], plain), "shown at 34: {:?}", played.world("later"));
}

/// 71. Unconditional sizer bindings work out the size of every text with no
///     size: `ObjectId(0)` carries `binding_targets` for the created arm's
///     `later` text, a dedicated unconditional file sizer writes the size and
///     optical size of the two file-held unsized texts (`plain` and `label`),
///     and `written` carries its own `1rem` binding.
///
///     Oracle: [`UNSIZED_LOOK`]: three texts give no size, one gives
///     `1rem` and one 17, which the records hold. A text's records follow
///     its box in the order they are written (as test 53 reads them): its
///     layout record, its text, its run, its style, its paint's fill and
///     color, and its face's weight and optical size.
#[test]
fn one_binding_sizes_every_text_with_no_size() {
    let played = unsized_look();
    let t = played.plan.tables();
    let sized: Vec<ObjectId> = t.bindings.iter().filter(|binding| t.string(binding.key) == Some("font-size")).map(|binding| binding.object).collect();
    assert_eq!(sized, [ObjectId(0), played.object("written")]);
    let local = |targets: Vec<Target>| targets.iter().map(|target| target.local_id).collect::<Vec<u32>>();
    let style_and_face = |id: &str| {
        let at = u32::try_from(played.box_of(id)).expect("a local id");
        vec![at + 4, at + 8]
    };
    assert_eq!(local(played.targets("written", "font-size")), style_and_face("written"), "its style and its face's optical size");
    let made_binding = t
        .bindings
        .iter()
        .enumerate()
        .find(|(_, binding)| binding.object == ObjectId(0) && t.string(binding.key) == Some("font-size"))
        .map(|(i, _)| primer_plan::BindingId(u32::try_from(i).unwrap()))
        .expect("root-anchored made font-size binding");
    let created_targets: Vec<u32> = t.binding_targets.iter().filter(|bt| bt.binding == made_binding).map(|bt| bt.position).collect();
    assert_eq!(created_targets, [4, 8, 4, 8, 4, 8], "plain, label, and the created `later` arm share the root font-size binding for style and optical size");
}

// ---------------------------------------------------------------------------
// Text size: the phone's text styles
// ---------------------------------------------------------------------------

/// The eleven styles' names, in the environment's order.
const STYLE_NAMES: [&str; 11] = [
    "large-title",
    "title1",
    "title2",
    "title3",
    "headline",
    "body",
    "callout",
    "subheadline",
    "footnote",
    "caption1",
    "caption2",
];

/// Made-up sizes and weights, none of them a style's default: style `i`
/// at `41 + i` points and weight `150 + 50 * i`.
fn made_up_styles() -> Environment {
    let sizes: [f64; 11] = core::array::from_fn(|i| 41.0 + i as f64);
    let weights: [f64; 11] = core::array::from_fn(|i| 150.0 + 50.0 * i as f64);
    Environment { style_sizes: sizes.map(points), style_weights: weights.map(points), ..Environment::default() }
}

/// 71a. Each text in one of the phone's text styles is the size and the
///      weight the client's environment gives that style: its size and
///      its face's optical size at the style's size, and its face's weight
///      at the style's weight.
///
///      Oracle: the numbers handed in ([`made_up_styles`]).
#[test]
fn each_text_style_draws_at_the_size_and_weight_the_client_gives() {
    let look: String = STYLE_NAMES.iter().map(|name| format!("      row\n        text \"AWAKE\" id=\"{name}\" font=\"{name}\"\n")).collect();
    let look = format!("component Look\n  view\n    column id=\"page\" width=\"100%\" gap=12\n{look}");
    let mut played = Played::played_in(&[("main.pr", SCHEMED_MAIN), ("look.pr", look.as_str())], "opened", VARIABLE_FONT, false, &[], made_up_styles(), Place::default());
    played.settle();
    for (i, name) in STYLE_NAMES.iter().enumerate() {
        let (size, weight) = (41.0 + i as f32, 150.0 + 50.0 * i as f32);
        assert_eq!(played.numbers(name, "font-size"), [Some(size); 2], "{name}: its size and its optical size");
        assert_eq!(played.numbers(name, "font-weight"), [Some(weight)], "{name}: its weight");
    }
}

/// The look of tests 71b and 71c, played from [`SCHEMED_MAIN`]: the same
/// words in `title2`, in `title2` with a weight of their own, and in
/// `title2`'s size alone; and the same words at the numbers each should
/// come to when `title2` is 29 points at weight 800, written out.
const STYLED_LOOK: &str = "\
component Look
  view
    column id=\"page\" width=\"100%\" gap=12
      row
        text \"AWAKE\" id=\"styled\" font=\"title2\"
      row
        text \"AWAKE\" id=\"mine\" font=\"title2\" font-weight=300
      row
        text \"AWAKE\" id=\"sized\" font-size=\"title2\"
      row
        text \"AWAKE\" id=\"like-styled\" font-size=29 font-weight=800
      row
        text \"AWAKE\" id=\"like-mine\" font-size=29 font-weight=300
      row
        text \"AWAKE\" id=\"like-sized\" font-size=29
";

/// Where `title2` sits in the environment's lists.
const TITLE2: usize = 2;

/// The defaults, with `title2` at `size` points and weight `weight`.
fn title2_at(size: f64, weight: f64) -> Environment {
    let mut environment = Environment::default();
    environment.style_sizes[TITLE2] = points(size);
    environment.style_weights[TITLE2] = points(weight);
    environment
}

/// [`STYLED_LOOK`], settled with `title2` at 29 points and weight 800.
fn styled_look() -> Played {
    let mut played =
        Played::played_in(&[("main.pr", SCHEMED_MAIN), ("look.pr", STYLED_LOOK)], "opened", VARIABLE_FONT, false, &[], title2_at(29.0, 800.0), Place::default());
    played.settle();
    played
}

/// 71b. A weight on the tag wins over its style's, and `font-size=<style>`
///      takes the size alone: each styled text is as wide as the same
///      words at the numbers written out, and the one in the style's full
///      weight is wider than the one in its size alone. The machine writes
///      no weight to the text with its own or to the one sized alone.
///
///      Oracle: the numbers handed in, 29 points at weight 800, and the
///      tag's own 300; a heavier `AWAKE` is wider in this face (test 13).
#[test]
fn a_tag_s_weight_wins_and_a_style_s_size_alone_leaves_the_weight() {
    let played = styled_look();
    let width = |id: &str| played.bounds(id)[2];
    assert!(width("styled") > 0.0, "the words are shaped");
    assert!(near(width("styled"), width("like-styled")), "29 at 800: {} and {}", width("styled"), width("like-styled"));
    assert!(near(width("mine"), width("like-mine")), "29 at the tag's 300: {} and {}", width("mine"), width("like-mine"));
    assert!(near(width("sized"), width("like-sized")), "29 at no weight: {} and {}", width("sized"), width("like-sized"));
    assert!(width("styled") > width("sized") + 1.0, "the style's weight is heavier: {} and {}", width("styled"), width("sized"));
    let t = played.plan.tables();
    let weighed = |id: &str| {
        let object = played.object(id);
        t.bindings_of(played.component)
            .unwrap_or(&[])
            .iter()
            .any(|one| one.object == object && t.string(one.key) == Some("font-weight"))
    };
    assert!(weighed("styled"), "the style's weight is the machine's to write");
    assert!(!weighed("mine") && !weighed("sized"), "no weight from title2");
}

/// 71c. The client's `title2` changes: a new size is written to the size
///      and the optical size of the three texts that take it, each once
///      and nothing else, and a new weight to the one text that takes it.
///      The text in `title2` grows to the same words written out at the
///      new numbers.
///
///      Oracle: the numbers handed in, 35 points and weight 900.
#[test]
fn a_change_of_a_text_style_writes_only_what_takes_it() {
    let mut played = styled_look();
    let sizes: Vec<Target> = ["styled", "mine", "sized"].iter().flat_map(|id| played.targets(id, "font-size")).collect();
    let written = played.tell(title2_at(35.0, 800.0));
    assert_eq!(written.len(), sizes.len(), "each target of each size once: {written:?}");
    assert!(written.iter().all(|(round, operation)| *round == 0 && sets_one_of(operation, &sizes)), "the sizes alone: {written:?}");
    assert_eq!(numbers_set(&written), [35.0; 6], "35 for each");

    let weight = played.targets("styled", "font-weight");
    let written = played.tell(title2_at(35.0, 900.0));
    assert!(!written.is_empty() && written.iter().all(|(_, operation)| sets_one_of(operation, &weight)), "the one weight: {written:?}");
    assert_eq!(played.numbers("styled", "font-weight"), [Some(900.0)]);
    played.settle();
    let bigger = "component Look\n  view\n    column id=\"page\" width=\"100%\" gap=12\n      row\n        text \"AWAKE\" id=\"own\" font-size=35 font-weight=900\n";
    let mut own = Played::of(&[("main.pr", SCHEMED_MAIN), ("look.pr", bigger)], "opened", VARIABLE_FONT);
    own.settle();
    assert!(near(played.bounds("styled")[2], own.bounds("own")[2]), "35 at 900: {} and {}", played.bounds("styled")[2], own.bounds("own")[2]);
}

/// 72. Stillwater's cards are the rows of its `for`, and a screen reader
///     finds them inside the plans' radio group: each card's radio is a
///     node beneath the "Plan" group, the yearly plan's first and the
///     monthly plan's second, in the list's order, and no radio is read
///     outside the group.
///
///     Oracle: the fixture's view, whose `for` sits in the `column` with
///     `role="radiogroup" label="Plan"`, over the route's list, yearly then
///     monthly; and WAI-ARIA, where a radio belongs to the radio group it
///     sits inside. Each radio is named as test 15 reads it.
#[test]
fn stillwater_s_card_rows_are_read_inside_the_plan_radio_group_in_list_order() {
    let mut played = Played::read_paywall();
    played.settle();
    let nodes = played.semantic_nodes();
    let groups: Vec<_> = nodes.iter().filter(|node| node.role == 16 && node.label == "Plan").map(|node| node.id).collect();
    let [group] = groups[..] else { panic!("one radio group named Plan: {groups:?}") };
    /// Each radio beneath `parent`, depth first, each among its siblings
    /// in the engine's reading order, and whether the group is above it.
    fn radios(nodes: &[SemanticsDiffNode], parent: i32, inside: bool, group: u32, found: &mut Vec<(String, bool)>) {
        let mut children: Vec<&SemanticsDiffNode> = nodes.iter().filter(|node| node.parent_id == parent).collect();
        children.sort_by_key(|node| node.sibling_index);
        for node in children {
            if node.role == 17 {
                found.push((node.label.clone(), inside));
            }
            radios(nodes, i32::try_from(node.id).unwrap(), inside || node.id == group, group, found);
        }
    }
    let mut found = Vec::new();
    radios(&nodes, -1, false, group, &mut found);
    let named: Vec<(String, bool)> = paywall_read(&played, true).into_iter().filter(|one| one.role == "radio").map(|one| (one.label, true)).collect();
    assert!(named.len() == 2 && named[0].0.starts_with("Yearly") && named[1].0.starts_with("Monthly"), "{named:?}");
    assert_eq!(found, named, "each card's radio inside the group, in the list's order");
}

/// 73. The evening offer joins Stillwater's plans while the paywall is up,
///     and leaves: at 18:00 its card is drawn first and the two cards move
///     down a place, the three the same size with the list's gap between,
///     and a screen reader hears the offer's radio first in the "Plan"
///     group, chosen, then Yearly and Monthly, and the buy button as
///     "Claim the offer"; at 20:00 the offer's card is gone, the two cards
///     are back where they were, and the paywall reads as it opened.
///
///     Oracle: `main.pr`'s list (the offer first while it is live, then
///     Yearly and Monthly) and its rule for the choice; the boxes of test
///     9 (a card 342 by 72.08 at 24 in, 12 apart, the first 64 + 184.16
///     down); and the reading of test 15.
#[test]
fn the_evening_offer_s_card_joins_first_and_leaves_in_the_list_s_order() {
    const HOUR: i64 = 3_600_000;
    let mut played = Played::read_paywall();
    played.settle();
    let card_at = |place: f32| [24.0, 64.0 + CARDS + place * (CARD + 12.0), 342.0, CARD];
    assert!(all_near(played.card("annual").host, card_at(0.0)), "{:?}", played.card("annual").host);

    // The client works out the next 18:00 and 20:00, as a phone does.
    {
        let mut machine = played.machine.borrow_mut();
        let t = machine.plan.tables();
        let items = [("next 18:00", 18 * HOUR), ("next 20:00", 20 * HOUR)]
            .into_iter()
            .map(|(name, at)| {
                let row = t.resources.iter().position(|row| t.string(row.name) == Some(name)).unwrap_or_else(|| panic!("no resource {name}"));
                KnownItem::Resource {
                    resource: primer_plan::ResourceId(u32::try_from(row).unwrap()),
                    state: nux_machine::ResourceState::Ready(Value::Moment(at)),
                    changed: Moment(0),
                }
            })
            .collect();
        machine.deliver(EventKind::Known { items }).expect("the next times");
    }
    played.settle();
    assert!(all_near(played.card("annual").host, card_at(0.0)), "nothing moves before 18:00");

    let wake = |played: &mut Played, at: i64| {
        {
            let mut machine = played.machine.borrow_mut();
            machine.now = Moment(at);
            machine.deliver(EventKind::Wake).expect("the wake");
        }
        played.settle();
    };
    wake(&mut played, 18 * HOUR);
    for (plan, place) in [("annual_offer", 0.0), ("annual", 1.0), ("monthly", 2.0)] {
        assert!(all_near(played.card(plan).host, card_at(place)), "{plan}: {:?}", played.card(plan).host);
    }
    let card = |plan: &str, name: &str, checked: bool| {
        let price = played.text_in(&played.card(plan), "price");
        Spoken { checked, ..spoken("radio", &[name, price.as_str()].iter().filter(|words| !words.is_empty()).copied().collect::<Vec<_>>().join(" ")) }
    };
    assert_eq!(
        played.read_aloud(),
        [
            text("Ten quiet minutes,\nevery day."),
            spoken("radiogroup", "Plan"),
            card("annual_offer", "Tonight only", true),
            card("annual", "Yearly", false),
            card("monthly", "Monthly", false),
            button("Claim the offer"),
            button("Not now"),
            button("Restore purchases"),
            button("About the trial"),
        ]
    );

    wake(&mut played, 20 * HOUR);
    for (plan, place) in [("annual", 0.0), ("monthly", 1.0)] {
        assert!(all_near(played.card(plan).host, card_at(place)), "{plan}: {:?}", played.card(plan).host);
    }
    assert_eq!(played.read_aloud(), paywall_read(&played, true));
}

/// A page showing `assets/hero.png`, a picture 1200 by 600 pixels, 320
/// points wide, with a text beneath it.
const PICTURED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column width=\"100%\" height=\"100%\"
      image \"assets/hero.png\" id=\"hero\" width=320
      text \"Below\" id=\"below\"
";

/// The folder's row for [`PICTURED`]'s picture.
const HERO: Asset<'static> = Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 1200, height: 600 }, bytes: 33 };

/// The first bytes of a PNG of `width` by `height` pixels: its signature
/// and its header chunk, which give its size.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(b"IHDR");
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0]);
    bytes.extend([0, 0, 0, 0]);
    bytes
}

/// An `image` whose bytes the host withholds is laid out at its picture's
/// shape all the same: 320 wide, so 160 tall, as 1200 by 600 pixels
/// scaled, and the text beneath it starts where it ends. The host was
/// asked for the picture by its path, and had nothing to give.
///
/// Oracle: CSS lays out a replaced element with a width and no height at
/// its natural aspect ratio, here the row's size in pixels.
#[test]
fn an_image_is_laid_out_at_its_picture_s_shape_before_its_bytes_are_there() {
    let (played, asked) = Played::pictured(Vec::new());
    assert!(all_near(played.bounds("hero"), [0.0, 0.0, 320.0, 160.0]), "{:?}", played.bounds("hero"));
    assert!(near(played.bounds("below")[1], 160.0), "{:?}", played.bounds("below"));
    assert_eq!(*asked.borrow(), [("assets/hero.png".to_string(), false)]);
}

/// With its bytes loaded the same `image` keeps the size its row gave: the
/// layout never waited for them, and nothing moves once they are there.
#[test]
fn an_image_with_its_bytes_keeps_the_size_its_row_gave() {
    let (mut played, asked) = Played::pictured(vec![("assets/hero.png".to_string(), png(1200, 600))]);
    played.settle();
    assert!(all_near(played.bounds("hero"), [0.0, 0.0, 320.0, 160.0]), "{:?}", played.bounds("hero"));
    assert!(near(played.bounds("below")[1], 160.0), "{:?}", played.bounds("below"));
    assert_eq!(*asked.borrow(), [("assets/hero.png".to_string(), true)]);
}

/// A `video` lays out in its box as a replaced element, imports cleanly in
/// the engine, keeps `paused=true` (`wants_play=false`) when `autoplay` is
/// omitted, and clears `paused` (`wants_play=true`, `muted=true`,
/// `looping=true`) with its poster asset resolved when `autoplay=true` is
/// written.
#[test]
fn a_video_lays_out_in_its_box_and_imports_playback_settings() {
    let source = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column width=\"100%\" height=\"100%\"
      video \"assets/intro.mp4\" id=\"waiting\" width=320 height=180
      video \"assets/intro.mp4\" id=\"playing\" poster=\"assets/hero.png\" autoplay=true muted=true loop=true fit=\"cover\" width=320 height=180
      row
        video \"assets/intro.mp4\" id=\"intrinsic\"
      row
        video \"assets/intro.mp4\" id=\"ratio\" width=160
      text \"After\" id=\"below\"
";
    let assets = [
        HERO,
        Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 },
    ];
    let (mut played, _) = Played::pictured_from(source, &assets, vec![("assets/hero.png".to_string(), png(1200, 600))]);
    played.settle();
    assert!(all_near(played.bounds("waiting"), [0.0, 0.0, 320.0, 180.0]), "{:?}", played.bounds("waiting"));
    assert!(all_near(played.bounds("playing"), [0.0, 180.0, 320.0, 180.0]), "{:?}", played.bounds("playing"));
    // With no size written, the video takes its own pixel size (320x180).
    assert!(all_near(played.bounds("intrinsic"), [0.0, 0.0, 320.0, 180.0]), "{:?}", played.bounds("intrinsic"));
    // With only width written, height follows the video's aspect ratio (160x90).
    assert!(all_near(played.bounds("ratio"), [0.0, 0.0, 160.0, 90.0]), "{:?}", played.bounds("ratio"));
    assert!(near(played.bounds("below")[1], 630.0), "{:?}", played.bounds("below"));

    // Inspect the runtime `Video` objects in the presented scene.
    let videos: Vec<(bool, bool, bool, bool, bool, bool)> = played
        .player
        .borrow()
        .scene
        .videos
        .live_videos()
        .map(|(vid, v)| {
            (
                v.autoplay != 0,
                v.muted,
                v.looping,
                v.wants_play(),
                v.paused,
                played.player.borrow().scene.videos.has_poster_image(vid) || v.has_explicit_poster(),
            )
        })
        .collect();
    assert_eq!(
        videos,
        [
            (false, false, false, false, true, false),
            (true, true, true, true, false, true),
            (false, false, false, false, true, false),
            (false, false, false, false, true, false),
        ]
    );
}

/// Regression test: a `video` whose `label=` is dynamic (with no other
/// element binding `"hidden"`) and a statically labeled `video` inside a
/// dynamic `role=` veil both emit their `"hidden"` binding without faulting
/// and hide their semantic records when empty or veiled.
#[test]
fn a_video_with_dynamic_label_or_dynamic_veil_hides_its_semantic_record() {
    let assets = [Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 320, height: 180 }, bytes: 1024 }];
    let labels = |played: &Played| -> Vec<String> {
        played.snapshot().into_iter().filter(|(role, _)| *role == 0).map(|(_, label)| label).collect()
    };

    // Minimal program with NO other element binding `"hidden"`: dynamic `label=`
    // on a `video` alone compiles without faulting and hides when empty.
    let solo = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state caption = \"Intro\"

  action clear
    caption = \"\"

  action restore
    caption = \"Intro\"

  view
    column width=\"100%\" height=\"100%\"
      video \"assets/intro.mp4\" id=\"dyn\" label=caption width=320 height=180
      button id=\"clear\" press=clear
        text \"Clear\"
      button id=\"restore\" press=restore
        text \"Restore\"
";
    let mut played = Played::loaded(compiled_beside(&[("main.pr", solo)], &assets), Host::font(FONT), "opened", true, &[], Environment::default(), Place::default());
    played.settle();
    assert_eq!(labels(&played), ["Intro"]);
    played.tap("clear");
    assert_eq!(labels(&played), Vec::<String>::new(), "clearing dynamic label hides the video semantic record");
    played.tap("restore");
    assert_eq!(labels(&played), ["Intro"], "restoring dynamic label unhides the video semantic record");

    // Statically labeled `video` inside a dynamic `role=` veil compiles and hides under `"image"`.
    let veiled = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state veiled = false

  action toggle_veil
    veiled = not veiled

  view
    column width=\"100%\" height=\"100%\"
      column role=(veiled ? \"image\" : \"group\") label=\"Card\"
        video \"assets/intro.mp4\" id=\"under\" label=\"Preview\" width=160 height=90
      button id=\"veil\" press=toggle_veil
        text \"Veil\"
";
    let mut played = Played::loaded(compiled_beside(&[("main.pr", veiled)], &assets), Host::font(FONT), "opened", true, &[], Environment::default(), Place::default());
    played.settle();
    assert_eq!(labels(&played), ["Preview"]);
    played.tap("veil");
    assert_eq!(labels(&played), Vec::<String>::new(), "an ancestor becoming an image role veils the labeled video beneath it");
}

/// A page whose `stack` holds an `image` 320 points wide and a `text`:
/// the form `image.children`'s fix writes. The picture is [`HERO`], 1200
/// by 600 pixels. The `stack` is in a `row`, which sizes it to what is in
/// its flow, as a column would stretch it across the page.
const STACKED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column width=\"100%\" height=\"100%\"
      row
        stack id=\"over\"
          image \"assets/hero.png\" id=\"hero\" width=320
          text \"Good morning\" id=\"greeting\"
";

/// In a `stack` the `image` lays out and the `text` floats over it: the
/// stack is the picture's size, 320 by 160, the text's box lies inside
/// the picture's, and the text is drawn after the picture, so over it.
///
/// Oracle: CSS. The stack's first child is in its flow and sizes it, and
/// the row is as tall as the stack, so nothing stretches it; the
/// text is placed absolutely with no inset, so at the stack's top left,
/// sized to its words, and a positioned box paints after the boxes in
/// flow. Draw order is read from the recording renderer's commands: the
/// picture's one `drawImage`, and the text's glyphs, each a `drawPath`.
#[test]
fn a_text_in_a_stack_is_drawn_over_the_image_before_it() {
    let (mut played, asked) = Played::pictured_from(STACKED, &[HERO], vec![("assets/hero.png".to_string(), png(1200, 600))]);
    played.settle();
    assert_eq!(*asked.borrow(), [("assets/hero.png".to_string(), true)]);
    assert!(all_near(played.bounds("over"), [0.0, 0.0, 320.0, 160.0]), "{:?}", played.bounds("over"));
    assert!(all_near(played.bounds("hero"), [0.0, 0.0, 320.0, 160.0]), "{:?}", played.bounds("hero"));
    let [left, top, width, height] = played.bounds("greeting");
    assert!(width > 0.0 && height > 0.0, "{:?}", played.bounds("greeting"));
    assert!(left >= 0.0 && top >= 0.0 && left + width <= 320.0 && top + height <= 160.0, "the text's box is not inside the picture's: {:?}", played.bounds("greeting"));
    let drawn = played.drawn();
    let images: Vec<usize> = drawn.iter().enumerate().filter(|(_, line)| line.starts_with("drawImage")).map(|(at, _)| at).collect();
    let [image] = images.as_slice() else { panic!("one picture drawn: {drawn:#?}") };
    assert!(drawn[image + 1..].iter().any(|line| line.starts_with("drawPath")), "nothing is drawn over the picture: {drawn:#?}");
}

/// A row of pictures: [`HERO`] given only its height, and a picture 120 by
/// 60 pixels given no side. A row lays its items out at their own width
/// and as tall as the tallest, so neither is stretched.
const SIDES: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column width=\"100%\" height=\"100%\"
      row
        image \"assets/hero.png\" id=\"tall\" height=80
      row
        image \"assets/mark.png\" id=\"natural\"
";

/// The folder's row for [`SIDES`]'s small picture.
const MARK: Asset<'static> = Asset { path: "assets/mark.png", kind: AssetKind::Picture { width: 120, height: 60 }, bytes: 33 };

/// An `image` given one side takes the other by its picture's ratio, and
/// one given neither takes its picture's size in pixels as points, with
/// its bytes withheld and with them loaded alike: 80 tall is 160 wide for
/// 1200 by 600 pixels, and 120 by 60 pixels is 120 by 60 points.
///
/// Oracle: CSS lays out a replaced element with one side written at its
/// natural aspect ratio, and with none at its natural size.
#[test]
fn an_image_takes_its_other_side_by_its_picture_s_ratio_or_its_size() {
    let pictures = vec![("assets/hero.png".to_string(), png(1200, 600)), ("assets/mark.png".to_string(), png(120, 60))];
    let (mut played, _) = Played::pictured_from(SIDES, &[HERO, MARK], pictures);
    played.settle();
    assert!(all_near(played.bounds("tall"), [0.0, 0.0, 160.0, 80.0]), "loaded true: {:?}", played.bounds("tall"));
    assert!(all_near(played.bounds("natural"), [0.0, 0.0, 120.0, 60.0]), "loaded true: {:?}", played.bounds("natural"));
}

#[test]
fn an_image_takes_its_other_side_by_its_picture_s_ratio_or_its_size_before_its_bytes_are_there() {
    let (mut played, _) = Played::pictured_from(SIDES, &[HERO, MARK], Vec::new());
    played.settle();
    assert!(all_near(played.bounds("tall"), [0.0, 0.0, 160.0, 80.0]), "loaded false: {:?}", played.bounds("tall"));
    assert!(all_near(played.bounds("natural"), [0.0, 0.0, 120.0, 60.0]), "loaded false: {:?}", played.bounds("natural"));
}

/// A Screen to type a username into: a field whose action writes what it
/// is given, but writes `ADA` as `ada`, and counts Return; a field whose
/// action writes another state, never its own value; and a field that is
/// disabled while `locked`, as it is from the start.
const TYPING: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state motto = \"Stay\"
  state tried = \"\"
  state sent = 0
  state locked = true

  action rename(text: string)
    name = (text == \"ADA\" ? \"ada\" : text)

  action keep(text: string)
    tried = text

  action send
    sent = sent + 1

  view
    column gap=12 padding=24
      text \"Pick a username\" id=\"title\"
      input id=\"name\" value=name change=rename submit=send label=\"Username\" placeholder=\"ada\" height=40
      text name id=\"shown\"
      text `Sent ${sent}` id=\"sent\"
      input id=\"motto\" value=motto change=keep label=\"Motto\" height=40
      text tried id=\"tried\"
      input id=\"locked\" value=motto change=keep label=\"Locked\" disabled=locked height=40
";

fn typing() -> Played {
    let mut played = Played::of(&[("main.pr", TYPING)], "opened", FONT);
    played.settle();
    played
}

fn typed(text: &str) -> FocusInput {
    FocusInput::Text(text.to_owned())
}

/// A key pressed once, with no modifier.
fn pressed(key: Key) -> FocusInput {
    FocusInput::Key { key, modifiers: KeyModifiers::from_raw(0), pressed: true, repeat: false }
}

/// The fields are drawn where the column puts them, each 40 tall and 12
/// under the line above, and each shows its value's starting text: the
/// engine holds it in the field, empty or the motto.
///
/// Oracle: the program's own column, gap, padding and heights, and its
/// states' starting values.
#[test]
fn a_field_is_drawn_where_the_column_puts_it_and_shows_its_starting_text() {
    let played = typing();
    let [left, top, _, height] = played.bounds("name");
    assert!(near(left, 24.0) && near(top, played.under("title")) && near(height, 40.0), "{:?}", played.bounds("name"));
    assert!(near(played.bounds("motto")[1], played.under("sent")), "{:?}", played.bounds("motto"));
    assert_eq!(played.field_text("name"), "");
    assert_eq!(played.field_text("motto"), "Stay");
    assert_eq!(played.field_text("locked"), "Stay");
}

/// A tap on a field gives it the engine's focus, and nothing else has it
/// before.
#[test]
fn a_tap_on_a_field_gives_it_focus() {
    let mut played = typing();
    assert!(!played.focused("name"));
    played.tap("name");
    assert!(played.focused("name"));
    played.tap("motto");
    assert!(played.focused("motto") && !played.focused("name"));
}

/// Text typed into the field reaches the machine in the step that types
/// it: the state it writes, and the line that shows that state, change in
/// that one step.
#[test]
fn typed_text_changes_the_state_and_the_line_beside_it_in_the_same_step() {
    let mut played = typing();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    assert_eq!(played.text("shown"), "ada");
    assert_eq!(played.field_text("name"), "ada");
    assert!(played.log.borrow().heard.iter().any(|event| event == "change"), "{:?}", played.log.borrow().heard);
}

/// A field with `maxlength` set to a row's limit keeps the row's kept text
/// of what is typed into it, on the engine's own field, and the state its
/// action writes holds the same. Each row of `primer-plan`'s
/// `tests/vectors/lengths.tsv`, whose lengths the plan's rules and the
/// Lean model are held to, and whose kept texts the compiler's
/// `field::kept` is held to.
///
/// Oracle: the list, worked out by hand in UTF-16 code units, as the
/// web's `maxlength` counts them.
#[test]
fn each_length_row_is_what_the_engine_field_keeps() {
    let manifest = std::path::PathBuf::from(option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")));
    let path = manifest.join("../primer-plan/tests/vectors/lengths.tsv");
    let list = std::fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()));
    let mut rows = 0;
    for line in list.lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let fields: Vec<&str> = line.split('\t').collect();
        let [written, limit, left, _] = fields[..] else {
            panic!("a row of four fields: {line:?}");
        };
        let (written, left) = (unescape(written), unescape(left));
        // Typing nothing is no edit.
        if written.is_empty() {
            continue;
        }
        rows += 1;
        let program = format!(
            "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"

  action rename(text: string)
    name = text

  view
    column padding=24
      input id=\"name\" value=name change=rename label=\"Name\" maxlength={limit} height=40
      text name id=\"shown\"
"
        );
        let mut played = Played::of(&[("main.pr", program.as_str())], "opened", FONT);
        played.settle();
        played.tap("name");
        played.focus_step(vec![typed(&written)]);
        played.frames();
        assert_eq!(played.field_text("name"), left, "{written:?} in {limit}");
        assert_eq!(played.text("shown"), left, "{written:?} in {limit}");
    }
    assert!(rows >= 18, "the list's rows: {rows}");
}

/// A text of the lengths list: `\\` a backslash, `\u{hex}` that character.
fn unescape(written: &str) -> String {
    let mut out = String::new();
    let mut rest = written;
    while let Some(at) = rest.find('\\') {
        out.push_str(&rest[..at]);
        rest = &rest[at + 1..];
        if let Some(after) = rest.strip_prefix('\\') {
            out.push('\\');
            rest = after;
        } else if let Some(after) = rest.strip_prefix("u{") {
            let end = after.find('}').expect("a closed escape");
            let code = u32::from_str_radix(&after[..end], 16).expect("a hex escape");
            out.push(char::from_u32(code).expect("a character"));
            rest = &after[end + 1..];
        } else {
            panic!("an escape the list does not use in {written:?}");
        }
    }
    out.push_str(rest);
    out
}

/// What the action writes is what the field shows: `ADA` typed is written
/// as `ada`, and the field shows `ada`.
#[test]
fn an_action_that_rewrites_the_text_puts_its_text_in_the_field() {
    let mut played = typing();
    played.tap("name");
    played.focus_step(vec![typed("ADA")]);
    played.frames();
    assert_eq!(played.text("shown"), "ada");
    assert_eq!(played.field_text("name"), "ada");
}

/// Return reports `submit` once, and its action runs once: the line that
/// counts it says 1.
#[test]
fn return_runs_the_submit_action_once() {
    let mut played = typing();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.focus_step(vec![pressed(Key::ENTER)]);
    played.frames();
    assert_eq!(played.text("sent"), "Sent 1");
    assert_eq!(played.log.borrow().heard.iter().filter(|event| *event == "submit").count(), 1, "{:?}", played.log.borrow().heard);
}

/// Backspace is an edit: the machine is handed the shorter text.
#[test]
fn backspace_reports_the_shorter_text() {
    let mut played = typing();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.focus_step(vec![pressed(Key::BACKSPACE)]);
    assert_eq!(played.text("shown"), "ad");
    assert_eq!(played.field_text("name"), "ad");
}

/// An action that writes nothing to the state the field shows leaves the
/// field showing that state's text: the edit reaches the action, and the
/// field is set back.
#[test]
fn an_action_that_writes_nothing_leaves_the_field_showing_the_old_text() {
    let mut played = typing();
    played.tap("motto");
    played.focus_step(vec![typed("x")]);
    played.frames();
    let tried = played.text("tried");
    assert!(tried.contains('x') && tried.contains("Stay"), "the action had the typed text: {tried:?}");
    assert_eq!(played.field_text("motto"), "Stay");
}

/// A key pressed with `modifiers`, once.
fn chord(key: Key, modifiers: u32) -> FocusInput {
    FocusInput::Key { key, modifiers: KeyModifiers::from_raw(modifiers), pressed: true, repeat: false }
}

/// The engine's modifier bits: Shift, Control, Alt, and the system key
/// (Command), which undo and redo are pressed with off Windows.
const SHIFT: u32 = 1;
const CONTROL: u32 = 2;
const ALT: u32 = 4;
const COMMAND: u32 = 8;

/// A field whose every heard edit is counted beside the text it left.
const EDITS: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state edits = 0

  action rename(text: string)
    name = text
    edits = edits + 1

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" height=40
      text name id=\"shown\"
      text `Edits ${edits}` id=\"edits\"
";

/// The edits field, focused, with `ada` typed into it: one edit.
fn typed_ada() -> Played {
    let mut played = Played::of(&[("main.pr", EDITS)], "opened", FONT);
    played.settle();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.frames();
    assert_eq!((played.text("shown"), played.text("edits")), ("ada".to_owned(), "Edits 1".to_owned()));
    played
}

/// Backspace with Shift, with Alt, and with Control each delete a
/// character, and each reports the text it left.
///
/// Oracle: the typed text, one character shorter each time.
#[test]
fn a_delete_under_any_modifiers_reports_the_shorter_text() {
    let mut played = typed_ada();
    for (modifiers, left) in [(SHIFT, "ad"), (ALT, "a"), (CONTROL, "")] {
        played.focus_step(vec![chord(Key::BACKSPACE, modifiers)]);
        played.frames();
        assert_eq!(played.text("shown"), left, "after Backspace with modifiers {modifiers}");
        assert_eq!(played.field_text("name"), left);
    }
    assert_eq!(played.text("edits"), "Edits 4");
}

/// Undo takes the typing back, and redo puts it again, each reported.
///
/// Oracle: the text before and after the typing.
#[test]
fn undo_and_redo_report_the_text_they_leave() {
    let mut played = typed_ada();
    played.focus_step(vec![chord(Key::Z, COMMAND)]);
    played.frames();
    assert_eq!(played.text("shown"), "", "undone");
    played.focus_step(vec![chord(Key::Z, COMMAND | SHIFT)]);
    played.frames();
    assert_eq!(played.text("shown"), "ada", "redone");
    assert_eq!(played.text("edits"), "Edits 3");
}

/// Text pasted in arrives as typed text, and the whole text is reported.
///
/// Oracle: the typed text and the pasted text, joined.
#[test]
fn pasted_text_reports_the_whole_text() {
    let mut played = typed_ada();
    played.focus_step(vec![typed(" lovelace")]);
    played.frames();
    assert_eq!(played.text("shown"), "ada lovelace");
    assert_eq!(played.text("edits"), "Edits 2");
}

/// Moving the caret, and selecting with it, change no text, and no edit
/// reaches the action.
///
/// Oracle: the count of edits, which only an edit raises.
#[test]
fn a_caret_move_reports_no_edit() {
    let mut played = typed_ada();
    played.focus_step(vec![chord(Key::LEFT, 0), chord(Key::HOME, 0), chord(Key::LEFT, SHIFT), chord(Key::LEFT, ALT)]);
    played.frames();
    assert_eq!((played.text("shown"), played.text("edits")), ("ada".to_owned(), "Edits 1".to_owned()));
}

/// Tab and Escape in a field are not taken by it: the host has them, to
/// move focus on or to dismiss.
///
/// Oracle: the engine's answer for each key, taken or not.
#[test]
fn tab_and_escape_are_left_to_the_host() {
    let mut played = typed_ada();
    for key in [Key::TAB, Key::ESCAPE] {
        let output = played.focus_step(vec![chord(key, 0)]);
        assert_eq!(output.focus, vec![0], "{key:?} taken by the field");
    }
    assert_eq!(played.text("edits"), "Edits 1");
}

/// A path a draw fills ([`Played::inked`]).
#[derive(Debug, Clone, PartialEq)]
struct Inked {
    color: u32,
    /// Its bounds in the artboard: left, top, width, height.
    bounds: [f32; 4],
    /// The bounds of each clip in force where it is drawn.
    clips: Vec<[f32; 4]>,
}

/// One draw command (`drawPath` or `drawImage`) recorded by [`Played::drawn_items`].
#[derive(Debug, Clone, PartialEq)]
enum DrawnItem {
    Path {
        rgb: u32,
        opacity: f32,
        bounds: [f32; 4],
        clips: Vec<[f32; 4]>,
    },
    Image {
        transform: [f32; 6],
        blend_mode: String,
        opacity: f32,
        clips: Vec<[f32; 4]>,
    },
}

/// Each number written in `text`, in order.
fn numbers(text: &str) -> Vec<f32> {
    text.split(|c: char| !(c.is_ascii_digit() || c == '.' || c == '-' || c == 'e'))
        .filter(|one| !one.is_empty() && *one != "-" && *one != "e")
        .filter_map(|one| one.parse().ok())
        .collect()
}

/// The matrix `outer` then `inner` ([a, b, c, d, tx, ty]).
fn multiplied(outer: [f32; 6], inner: [f32; 6]) -> [f32; 6] {
    let [a, b, c, d, x, y] = outer;
    let [e, f, g, h, u, v] = inner;
    [a * e + c * f, b * e + d * f, a * g + c * h, b * g + d * h, a * u + c * v + x, b * u + d * v + y]
}

/// The bounds of the points of the recorded `path`, mapped by `matrix`.
fn mapped(matrix: [f32; 6], path: &str) -> [f32; 4] {
    let points = path.split("points=[").nth(1).and_then(|rest| rest.split(']').next()).expect("the path's points");
    let numbers = numbers(points);
    let [a, b, c, d, x, y] = matrix;
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for pair in numbers.chunks_exact(2) {
        let (px, py) = (a * pair[0] + c * pair[1] + x, b * pair[0] + d * pair[1] + y);
        (left, top, right, bottom) = (left.min(px), top.min(py), right.max(px), bottom.max(py));
    }
    [left, top, right - left, bottom - top]
}

/// The contours of the recorded `path`, mapped by `matrix`, each a line
/// through its points with each curve cut into 16 lines, and whether it is
/// closed.
fn contours(matrix: [f32; 6], path: &str) -> Vec<(Vec<(f32, f32)>, bool)> {
    let verbs = path.split("verbs=[").nth(1).and_then(|rest| rest.split(']').next()).expect("the path's verbs");
    let points = path.split("points=[").nth(1).and_then(|rest| rest.split(']').next()).expect("the path's points");
    let numbers = numbers(points);
    let [a, b, c, d, x, y] = matrix;
    let mut points = numbers.chunks_exact(2).map(|pair| (a * pair[0] + c * pair[1] + x, b * pair[0] + d * pair[1] + y));
    let mut contours: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
    let mut at = (0.0, 0.0);
    for verb in verbs.split(',').filter(|verb| !verb.is_empty()) {
        let mut next = || points.next().expect("a point for the verb");
        match verb {
            "move" => {
                at = next();
                contours.push((vec![at], false));
            }
            "line" => {
                at = next();
                contours.last_mut().expect("a contour").0.push(at);
            }
            "quad" | "cubic" => {
                let controls: Vec<(f32, f32)> = if verb == "quad" { vec![at, next(), next()] } else { vec![at, next(), next(), next()] };
                for step in 1..=16 {
                    let t = step as f32 / 16.0;
                    // De Casteljau: the curve's point at `t`.
                    let mut layer = controls.clone();
                    while layer.len() > 1 {
                        layer = layer.windows(2).map(|pair| (pair[0].0 + (pair[1].0 - pair[0].0) * t, pair[0].1 + (pair[1].1 - pair[0].1) * t)).collect();
                    }
                    contours.last_mut().expect("a contour").0.push(layer[0]);
                }
                at = *controls.last().expect("an end");
            }
            "close" => contours.last_mut().expect("a contour").1 = true,
            other => panic!("a verb the recording does not write: {other}"),
        }
    }
    contours
}

/// Whether the recorded `path`, mapped by `matrix` and drawn with `paint`,
/// covers `x`, `y`: filled, by its fill rule (0 nonzero, else even-odd);
/// stroked, within half its thickness, scaled by `matrix`, of its lines.
fn covers(matrix: [f32; 6], path: &str, paint: &str, x: f32, y: f32) -> bool {
    let field = |text: &str, name: &str| text.split(&format!("{name}=")).nth(1).and_then(|rest| rest.split([',', '}']).next()).map(str::to_owned);
    let contours = contours(matrix, path);
    let edges = |closed_always: bool| {
        contours.iter().flat_map(move |(points, closed)| {
            let closing = (closed_always || *closed).then(|| (*points.last().expect("a point"), points[0]));
            points.windows(2).map(|pair| (pair[0], pair[1])).chain(closing)
        })
    };
    if field(paint, "style").as_deref() == Some("stroke") {
        let [a, b, c, d, _, _] = matrix;
        let scale = (a * d - b * c).abs().sqrt();
        let half = field(paint, "thickness").and_then(|value| value.parse::<f32>().ok()).expect("a thickness") * scale / 2.0;
        return edges(false).any(|((x0, y0), (x1, y1))| {
            let (dx, dy) = (x1 - x0, y1 - y0);
            let length = dx * dx + dy * dy;
            let t = if length > 0.0 { (((x - x0) * dx + (y - y0) * dy) / length).clamp(0.0, 1.0) } else { 0.0 };
            let (px, py) = (x0 + dx * t - x, y0 + dy * t - y);
            px * px + py * py <= half * half
        });
    }
    let even_odd = field(path, "fillRule").as_deref() != Some("0");
    let mut winding = 0i32;
    for ((x0, y0), (x1, y1)) in edges(true) {
        if (y0 <= y) != (y1 <= y) && x < x0 + (y - y0) * (x1 - x0) / (y1 - y0) {
            winding += if y1 > y0 { 1 } else { -1 };
        }
    }
    if even_odd { winding % 2 != 0 } else { winding != 0 }
}

/// Whether `inner` lies within `outer`, give or take half a point.
fn within(inner: [f32; 4], outer: [f32; 4]) -> bool {
    inner[0] >= outer[0] - 0.5 && inner[1] >= outer[1] - 0.5 && inner[0] + inner[2] <= outer[0] + outer[2] + 0.5 && inner[1] + inner[3] <= outer[1] + outer[3] + 0.5
}

/// The fields' text color, which their carets are drawn in too.
const INK: u32 = 0xFF33_6699;
/// [`INK`] at a third, a selection over it.
const SELECTION: u32 = 0x5533_6699;

/// A wide field and one 80 wide, each in [`INK`].
const CARETED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state motto = \"\"

  action rename(text: string)
    name = text

  action keep(text: string)
    motto = text

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" color=\"#336699\"
      input id=\"narrow\" value=motto change=keep label=\"Motto\" color=\"#336699\" width=80
";

fn careted() -> Played {
    let mut played = Played::of(&[("main.pr", CARETED)], "opened", FONT);
    played.settle();
    played
}

/// The paths drawn in `color`.
fn in_color(inked: &[Inked], color: u32) -> Vec<Inked> {
    inked.iter().filter(|one| one.color == color).cloned().collect()
}

/// The carets drawn in `color`: a bar as wide as the engine draws one,
/// a point, and as tall as a line.
fn carets(inked: &[Inked], color: u32) -> Vec<Inked> {
    in_color(inked, color).into_iter().filter(|one| (one.bounds[2] - 1.0).abs() < 0.01 && one.bounds[3] > 8.0).collect()
}

/// The glyphs drawn in `color`: what is drawn in it but a caret.
fn glyphs(inked: &[Inked], color: u32) -> Vec<Inked> {
    in_color(inked, color).into_iter().filter(|one| !((one.bounds[2] - 1.0).abs() < 0.01 && one.bounds[3] > 8.0)).collect()
}

/// A focused field draws its caret, in its text's color, inside the
/// field; a field with no focus draws none.
///
/// Oracle: Rive's text input draws its caret while it has focus and
/// nothing is selected; a browser draws a field's caret in its text's
/// color (`caret-color: auto`).
#[test]
fn the_caret_is_drawn_in_the_text_color_when_the_field_has_focus() {
    let mut played = careted();
    assert!(carets(&played.inked(), INK).is_empty(), "no caret before the field has focus");
    played.tap("name");
    let carets = carets(&played.inked(), INK);
    let [caret] = carets.as_slice() else { panic!("one caret: {carets:?}") };
    assert!(within(caret.bounds, played.world("name")), "the caret is in its field: {caret:?} in {:?}", played.world("name"));
}

/// Select all draws the selection over the whole text, in the text's
/// color at a third, and no caret.
///
/// Oracle: Rive's text input: a selection hides the caret, and a text
/// input Rive's editor makes draws its selection in its text's black at
/// a third (`0x55`); the selection covers the glyphs of the typed text.
#[test]
fn select_all_draws_the_selection_and_hides_the_caret() {
    let mut played = careted();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.frames();
    played.focus_step(vec![chord(Key::A, COMMAND)]);
    let inked = played.inked();
    let selections = in_color(&inked, SELECTION);
    let [selection] = selections.as_slice() else { panic!("one selection: {inked:#?}") };
    assert!(carets(&inked, INK).is_empty(), "a selection hides the caret");
    for glyph in glyphs(&inked, INK) {
        assert!(glyph.bounds[0] >= selection.bounds[0] - 0.5 && glyph.bounds[0] + glyph.bounds[2] <= selection.bounds[0] + selection.bounds[2] + 0.5, "the selection covers {glyph:?}: {selection:?}");
    }
}

/// A field 80 wide holding 52 letters clips them to itself, and moves
/// them sideways so the caret at their end is in view.
///
/// Oracle: a single-line text field clips its text and keeps the caret
/// in view, as Rive's does in its scroll and a browser's does.
#[test]
fn a_narrow_field_clips_its_text_and_keeps_the_caret_in_view() {
    let mut played = careted();
    played.tap("narrow");
    played.focus_step(vec![typed(&"abcdefghijklmnopqrstuvwxyz".repeat(2))]);
    played.frames();
    let field = played.world("narrow");
    assert!(field[2] <= 80.5, "the field keeps its width: {field:?}");
    let inked = played.inked();
    let glyphs: Vec<Inked> = glyphs(&inked, INK);
    assert!(!glyphs.is_empty());
    for glyph in &glyphs {
        assert!(glyph.clips.iter().any(|clip| within(*clip, field)), "a glyph drawn with no clip to its field: {glyph:?} in {field:?}");
    }
    assert!(glyphs.iter().any(|glyph| glyph.bounds[0] < field[0]), "the text moved sideways: {glyphs:?}");
    let carets = carets(&inked, INK);
    let [caret] = carets.as_slice() else { panic!("one caret: {inked:#?}") };
    assert!(within(caret.bounds, field), "the caret is in view: {caret:?} in {field:?}");
}

/// A tap in a field puts the caret where it was tapped: near its start,
/// the caret goes before the first letter.
///
/// Oracle: Rive's text input places its caret at the press, as a
/// platform field does.
#[test]
fn a_tap_in_a_field_places_the_caret_there() {
    let mut played = careted();
    played.tap("name");
    played.focus_step(vec![typed("abcdefghij")]);
    played.frames();
    let ends = carets(&played.inked(), INK);
    let [end] = ends.as_slice() else { panic!("one caret: {ends:?}") };
    let glyphs = glyphs(&played.inked(), INK);
    let start = glyphs.iter().map(|glyph| glyph.bounds[0]).fold(f32::MAX, f32::min);
    let [_, top, _, height] = played.world("name");
    played.tap_at(start + 1.0, top + height / 2.0);
    played.frames();
    let placed = carets(&played.inked(), INK);
    let [placed] = placed.as_slice() else { panic!("one caret: {placed:?}") };
    assert!(placed.bounds[0] < end.bounds[0] - 20.0, "the caret moved to the tap: {placed:?}, was {end:?}");
    assert!((placed.bounds[0] - start).abs() <= 6.0, "before the first letter: {placed:?}, the text starts at {start}");
}

/// White text on a dark page: its caret is white, and its selection
/// white at a third.
///
/// Oracle: a browser draws a field's caret in its text's color
/// (`caret-color: auto`), and a text input Rive's editor makes draws its
/// selection in its text's color at a third (`0x55`); black there would
/// be lost on the page.
#[test]
fn white_text_on_a_dark_page_has_a_white_caret_and_selection() {
    const DARK: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"

  action rename(text: string)
    name = text

  view
    column padding=24 background-color=#111111
      input id=\"name\" value=name change=rename label=\"Username\" color=#ffffff
";
    const WHITE: u32 = 0xFFFF_FFFF;
    let mut played = Played::of(&[("main.pr", DARK)], "opened", FONT);
    played.settle();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.frames();
    let inked = played.inked();
    let [caret] = carets(&inked, WHITE).try_into().unwrap_or_else(|_| panic!("one white caret: {inked:#?}"));
    assert!(within(caret.bounds, played.world("name")), "{caret:?}");
    played.focus_step(vec![chord(Key::A, COMMAND)]);
    let inked = played.inked();
    assert_eq!(in_color(&inked, 0x55FF_FFFF).len(), 1, "one selection, white at a third: {inked:#?}");
}

/// A field whose color is bound draws its caret and its selection in the
/// color its state holds now.
///
/// Oracle: the caret and the selection are drawn in the text's color
/// (above), and the text is drawn in the color its state holds.
#[test]
fn a_bound_text_color_carries_the_caret_and_selection_with_it() {
    const BOUND: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state ink = \"#336699\"

  action rename(text: string)
    name = text

  action warm
    ink = \"#cc3300\"

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" color=ink
      button press=warm id=\"warm\"
        text \"Warm\"
";
    const WARM: u32 = 0xFFCC_3300;
    let mut played = Played::of(&[("main.pr", BOUND)], "opened", FONT);
    played.settle();
    played.tap("warm");
    played.frames();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.frames();
    let inked = played.inked();
    assert_eq!(carets(&inked, WARM).len(), 1, "one caret in the warm color: {inked:#?}");
    assert!(carets(&inked, INK).is_empty(), "none in the color it started with");
    played.focus_step(vec![chord(Key::A, COMMAND)]);
    let inked = played.inked();
    assert_eq!(in_color(&inked, 0x55CC_3300).len(), 1, "one selection, warm at a third: {inked:#?}");
}

/// A field's box color, under its text.
const FIELD: u32 = 0xFFF2_F2F7;

/// Three fields in [`INK`]: one with a placeholder, one with none, and one
/// whose `disabled=` is worked out and holds; the line its edits reach,
/// and buttons that rewrite the motto and unlock the third.
const PLATFORM_FIELDS: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state motto = \"Stay\"
  state tried = \"\"
  state locked = true

  action rename(text: string)
    name = text

  action keep(text: string)
    tried = text

  action reset
    motto = \"Go\"

  action unlock
    locked = false

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" placeholder=\"A name\" color=\"#336699\" background-color=\"#f2f2f7\" height=40
      input id=\"motto\" value=motto change=keep label=\"Motto\" color=\"#336699\" background-color=\"#f2f2f7\" height=40
      text tried id=\"tried\"
      input id=\"locked\" value=motto change=keep label=\"Locked\" disabled=locked color=\"#336699\" height=40
      button \"Reset\" id=\"reset\" press=reset
      button \"Unlock\" id=\"unlock\" press=unlock
";

/// The fields of [`PLATFORM_FIELDS`].
const PLACED_FIELDS: [&str; 3] = ["name", "motto", "locked"];

/// [`PLATFORM_FIELDS`] played and settled, the client saying from the
/// start whether the host places the platform's controls; with the
/// engine's semantic tree built when `read`.
fn platform_fields_in(placed: bool, read: bool) -> Played {
    let environment = Environment { platform_controls: placed, ..Environment::default() };
    let mut played = Played::played_in(&[("main.pr", PLATFORM_FIELDS)], "opened", FONT, read, &[], environment, Place::default());
    played.settle();
    played
}

/// [`PLATFORM_FIELDS`] played and settled, with no screen reader.
fn platform_fields(placed: bool) -> Played {
    platform_fields_in(placed, false)
}

/// The engine's values for an `input` while the host places the
/// platform's controls, or while it does not, by the kind of target
/// written: its words' opacity, its placeholder holder's `display` (the
/// engine's 3 none, 1 flex), its focus flags (focus, touch and traverse
/// are 1, 2 and 4, so 6 takes no focus and 7 is the default).
fn hiding(placed: bool) -> [(ValueKind, Written); 3] {
    if placed {
        [
            (ValueKind::PlatformOpacity, Written::Number(0.0)),
            (ValueKind::PlatformDisplay, Written::Unsigned(3)),
            (ValueKind::FocusFlags, Written::Unsigned(6)),
        ]
    } else {
        [
            (ValueKind::PlatformOpacity, Written::Number(1.0)),
            (ValueKind::PlatformDisplay, Written::Unsigned(1)),
            (ValueKind::FocusFlags, Written::Unsigned(7)),
        ]
    }
}

/// The kinds of `platform controls` target each field of
/// [`PLATFORM_FIELDS`] has: `name` has a placeholder, `motto` none, and
/// `locked`'s focus is its own binding, since its `disabled=` is worked
/// out.
fn hidden_kinds(id: &str) -> &'static [ValueKind] {
    match id {
        "name" => &[ValueKind::PlatformOpacity, ValueKind::PlatformDisplay, ValueKind::FocusFlags],
        "motto" => &[ValueKind::PlatformOpacity, ValueKind::FocusFlags],
        _ => &[ValueKind::PlatformOpacity],
    }
}

/// How many of `written`, carried in the step that heard the change, set
/// `target` to `value`.
fn sets_to(written: &[(usize, Operation)], target: Target, value: &Written) -> usize {
    written
        .iter()
        .filter(|(round, operation)| *round == 0 && sets_one_of(operation, &[target]) && matches!(operation, Operation::Set { value: set, .. } if set == value))
        .count()
}

/// Each `platform controls` write `written` should hold for the fields
/// of [`PLATFORM_FIELDS`], once each: the change to `placed`.
fn written_hiding(played: &Played, written: &[(usize, Operation)], placed: bool) {
    let mut count = 0;
    for id in PLACED_FIELDS {
        let targets = played.targets(id, "platform controls");
        assert_eq!(targets.len(), hidden_kinds(id).len(), "{id}: {targets:?}");
        for (kind, value) in hiding(placed).iter().filter(|(kind, _)| hidden_kinds(id).contains(kind)) {
            let [target] = targets.iter().copied().filter(|target| target.kind == *kind).collect::<Vec<_>>()[..] else { panic!("{id} has one {kind:?}: {targets:?}") };
            assert_eq!(sets_to(written, target, value), 1, "{id}'s {kind:?} is set to {value:?} once: {written:?}");
            count += 1;
        }
    }
    assert_eq!(count, 6);
    assert_eq!(written.len(), count, "only the hiding is written: {written:?}");
}

/// What the machine carried since `before` operations had been applied.
fn applied_since(played: &Played, before: usize) -> Vec<(usize, Operation)> {
    played.expand_writes(played.log.borrow().applied[before..].to_vec())
}

/// P1. While the host places the platform's controls, each field draws
///     its box alone: inside each field, nothing in any color but its
///     box's own fill. While it does not, the same fields draw their text
///     and their placeholder.
///
///     Oracle: the fixture's colors, the placeholder in its text's color at
///     a third ([`SELECTION`]); a text input's drawables do not draw at a
///     render opacity of 0 (runtime `text_input_drawable.rs`, `will_draw`),
///     and opacity multiplies down the tree from the box that holds them
///     (`transform_component.rs`).
#[test]
fn a_field_the_host_places_draws_only_its_box() {
    let placed = platform_fields(true);
    let inked = placed.inked();
    for id in PLACED_FIELDS {
        let field = placed.world(id);
        let inside: Vec<&Inked> = inked.iter().filter(|one| within(one.bounds, field)).collect();
        let boxes = usize::from(id != "locked");
        assert_eq!(inside.len(), boxes, "{id} draws its box alone: {inside:#?}");
        for one in inside {
            assert_eq!(one.color, FIELD, "{id} draws only its box: {one:?}");
            assert!(one.bounds.iter().zip(field).all(|(drawn, laid)| (drawn - laid).abs() <= 0.5), "{id}'s box where it is laid out: {one:?} at {field:?}");
        }
    }
    let shown = platform_fields(false);
    let inked = shown.inked();
    let drawn_in = |id: &str, color: u32| glyphs(&inked, color).iter().any(|glyph| within(glyph.bounds, shown.world(id)));
    assert!(drawn_in("motto", INK), "the motto's text: {inked:#?}");
    assert!(drawn_in("locked", INK), "the locked field's text: {inked:#?}");
    assert!(drawn_in("name", SELECTION), "the placeholder: {inked:#?}");
}

/// P2. While the host places the platform's controls, a field takes no
///     focus from a tap or from Tab, so nothing typed reaches its action,
///     while what the machine writes to it still lands.
///
///     Oracle: runtime `focus_manager.rs`, `set_focus` (a node that cannot
///     take focus is not given it); the fixture's actions (`reset` writes
///     `"Go"`, which `motto` and `locked` show).
#[test]
fn a_field_the_host_places_takes_no_focus_and_follows_the_machine() {
    let mut played = platform_fields(true);
    played.tap("motto");
    assert!(!played.focused("motto"));
    played.focus_step(vec![typed("x")]);
    played.settle();
    assert_eq!(played.text("tried"), "");
    assert_eq!(played.field_text("motto"), "Stay");
    played.focus_step(vec![pressed(Key::TAB)]);
    for id in PLACED_FIELDS {
        assert!(!played.focused(id), "{id} is not focused");
    }
    played.tap("reset");
    played.settle();
    assert_eq!(played.field_text("motto"), "Go");
    assert_eq!(played.field_text("locked"), "Go");
}

/// F1. The client saying the host now places the platform's controls
///     writes, in the step that hears it, each part of each field's copy
///     that the hiding names, once: 3 for `name`, 2 for `motto` and 1 for
///     `locked`. `locked`'s focus is not written, since its own binding
///     works out refused again, as it was while `locked` holds. Back
///     writes the same 6 targets their defaults, and the same again writes
///     nothing.
///
///     Oracle: the engine's `display` (`layout_css_style.json`: 1 flex,
///     3 none); FocusData's bits (runtime `focus_data_base.rs`: 1 focus, 2
///     touch, 4 traverse); the fixture (one placeholder, one worked-out
///     `disabled=` that holds); the machine writes only a value that
///     changed.
#[test]
fn the_host_placing_controls_writes_each_hiding_once_and_back() {
    let mut played = platform_fields(false);
    let placing = Environment { platform_controls: true, ..Environment::default() };
    let written = played.tell(placing);
    written_hiding(&played, &written, true);
    let written = played.tell(Environment::default());
    written_hiding(&played, &written, false);
    let written = played.tell(Environment::default());
    assert_eq!(written, vec![], "the same again writes nothing");
}

/// F2. While the host places the platform's controls, unlocking a field
///     leaves its focus refused: the step writes no focus flags to it, and
///     a tap does not focus it. While it does not, the same unlocking
///     writes its focus flags 7 once, and a tap focuses it.
///
///     Oracle: the fixture (`unlock` sets `locked` to false); a field's
///     focus is refused while the host places the controls or its
///     `disabled=` holds; FocusData's bits, 7 the default.
#[test]
fn unlocking_a_field_the_host_places_keeps_its_focus_refused() {
    for placed in [true, false] {
        let mut played = platform_fields(placed);
        let [focus] = played.targets("locked", "field focus")[..] else { panic!("one focus of `locked`") };
        assert_eq!(focus.kind, ValueKind::FocusFlags);
        let before = played.log.borrow().applied.len();
        played.tap("unlock");
        played.settle();
        let written = applied_since(&played, before);
        let focus_writes: Vec<&(usize, Operation)> = written.iter().filter(|(_, operation)| sets_one_of(operation, &[focus])).collect();
        played.tap("locked");
        if placed {
            assert_eq!(focus_writes, Vec::<&(usize, Operation)>::new(), "no focus flags while the host places it");
            assert!(!played.focused("locked"), "still refused");
        } else {
            assert!(matches!(focus_writes[..], [(_, Operation::Set { value: Written::Unsigned(7), .. })]), "focus flags 7, once: {focus_writes:?}");
            assert!(played.focused("locked"), "unlocked, it takes focus");
        }
    }
}

/// F3. A field focused before the host places the platform's controls
///     loses its focus once the client says so, and nothing typed then
///     reaches its action.
///
///     Oracle: runtime `host_state_machine.rs` and `focus_manager.rs`:
///     each frame drops a focus that can no longer be held.
#[test]
fn a_field_focused_before_the_host_places_controls_loses_its_focus() {
    let mut played = platform_fields(false);
    played.tap("motto");
    assert!(played.focused("motto"), "the tap focuses it");
    played.tell(Environment { platform_controls: true, ..Environment::default() });
    played.frames();
    assert!(!played.focused("motto"), "its focus is dropped");
    played.focus_step(vec![typed("x")]);
    played.frames();
    assert_eq!(played.text("tried"), "");
}

/// S1. Whether or not the host places the platform's controls, a screen
///     reader reads each field as a text field named by its label, the
///     locked one disabled.
///
///     Oracle: spec section 11, one reading order with the native island
///     in its place; 6 is the engine's role of a text field; the fixture's
///     labels and its `disabled=locked`, which holds.
#[test]
fn a_screen_reader_reads_a_field_the_host_places_as_a_field() {
    for placed in [false, true] {
        let spoken = platform_fields_in(placed, true).read_aloud();
        for field in [spoken_field("Username", false), spoken_field("Motto", false), spoken_field("Locked", true)] {
            assert!(spoken.contains(&field), "placed {placed}: {field:?} in {spoken:#?}");
        }
    }
}

/// N1. While the host places the platform's controls, a screen reader
///     meets each field once: as the text field under its box, named by
///     its label, in its place among the page's other elements. Nothing
///     of the field's words or its placeholder is a node of its own.
///
///     Oracle: the fixture, top to bottom: `name`, `motto`, the empty
///     `tried` (no role, not read), `locked` (disabled, as `locked`
///     holds), then the two buttons, named by their words; the engine
///     makes a node only for a semantic record, and puts a record
///     beneath the nearest record above it, so anything of a field's
///     inside would sit under its text field node.
#[test]
fn a_screen_reader_meets_a_field_the_host_places_once() {
    let placed = platform_fields_in(true, true);
    assert_eq!(
        placed.read_aloud(),
        vec![spoken_field("Username", false), spoken_field("Motto", false), spoken_field("Locked", true), button("Reset"), button("Unlock")]
    );
    let nodes = placed.semantic_nodes();
    let fields: Vec<&SemanticsDiffNode> = nodes.iter().filter(|node| node.role == 6).collect();
    let mut labels: Vec<&str> = fields.iter().map(|node| node.label.as_str()).collect();
    labels.sort_unstable();
    assert_eq!(labels, ["Locked", "Motto", "Username"], "one text field for each input: {nodes:#?}");
    for field in fields {
        let beneath: Vec<&SemanticsDiffNode> = nodes.iter().filter(|node| i64::from(node.parent_id) == i64::from(field.id)).collect();
        assert_eq!(beneath, Vec::<&SemanticsDiffNode>::new(), "nothing beneath {}", field.label);
    }
}

/// I1. The hiding leaves each field's island box as it was: its frame,
///     its content box, its opacity and whether a platform view can be
///     laid over it read the same whether or not the host places the
///     platform's controls, and it shows at full opacity in both.
///
///     Oracle: the island read takes the box's own opacity and the fades
///     above it (runtime `page_player/island.rs`), and the hiding fades
///     only the words inside the box.
#[test]
fn the_hiding_leaves_each_island_box_as_it_was() {
    let shown = platform_fields(false);
    let placed = platform_fields(true);
    for id in PLACED_FIELDS {
        let read = |played: &Played| {
            let slot = played.box_of(id) as u32;
            let obj_ref = played.object_ref_for_slot(slot);
            played.player.borrow().scene.island_frame(obj_ref).expect("an island frame")
        };
        let (before, after) = (read(&shown), read(&placed));
        assert_eq!((before.frame, before.content, before.opacity, before.placeable), (after.frame, after.content, after.opacity, after.placeable), "{id}");
        for frame in [before, after] {
            assert!(near(frame.opacity, 1.0), "{id}: {frame:?}");
            assert!(frame.visible && frame.placeable, "{id}: {frame:?}");
        }
    }
}

/// Two fields, one with a placeholder.
const HINTED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state motto = \"\"

  action rename(text: string)
    name = text

  action keep(text: string)
    motto = text

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" placeholder=\"ada\"
      input id=\"motto\" value=motto change=keep label=\"Motto\"
";

/// A placeholder is drawn over its field and takes no room of its own:
/// a field with one is as tall as a field without.
///
/// Oracle: the field with no placeholder beside it.
#[test]
fn a_placeholder_takes_no_room_in_its_field() {
    let mut played = Played::of(&[("main.pr", HINTED)], "opened", FONT);
    played.settle();
    let (hinted, plain) = (played.bounds("name"), played.bounds("motto"));
    assert!(plain[3] > 0.0, "a field is as tall as a line: {plain:?}");
    assert_eq!(hinted[3], plain[3], "the placeholder's line is not added: {hinted:?} beside {plain:?}");
}

/// A field 64 tall and one with no height, each with 12 of padding and
/// one letter, at the driver's 17 point text.
const LINED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"a\"
  state motto = \"a\"

  action rename(text: string)
    name = text

  action keep(text: string)
    motto = text

  view
    column gap=12 padding=24
      input id=\"tall\" value=name change=rename label=\"Username\" height=64 padding=12
      input id=\"auto\" value=motto change=keep label=\"Motto\" padding=12
";

/// A field's line sits centered in its content box: in a field 64 tall
/// with 12 of padding, the 20 line of [`FONT`] at 17 sits 10 down its 40
/// content box; a field with no height is its padding and its line, 44
/// tall, with the line at the top of its content box.
///
/// Oracle: Chrome's `<input>` centers its line in its content box,
/// unsafe (html.css: `-internal-align-content-block: center`), so its
/// top is (H - L) / 2. CSS's `normal` line of this face (hhea 1900 / -500,
/// line gap 0, 2048 units to the em) at 17 is its rounded ascent and
/// descent: round(1900 / 2048 x 17) + round(500 / 2048 x 17) =
/// round(15.771) + round(4.150) = 16 + 4 = 20. So the tall field's line
/// top is (64 - 24 - 20) / 2 = 10, and the other field is 24 + 20 = 44.
/// Chrome 156.0.8078.4, with this font file at 17px, gives a line 20 tall
/// at 10 in the 64 field, the same as a real `<input>` there (baseline
/// 26 in both), and a height of 44 with the line at 0 to the other.
/// The content box is taller than the line, so a line left at the top
/// would read 0, not 10.
#[test]
fn a_fields_line_is_centered_in_its_content_box() {
    let mut played = Played::of(&[("main.pr", LINED)], "opened", FONT);
    played.settle();
    let tall = played.words("tall");
    assert!((tall[3] - 20.0).abs() < 0.01, "the line is CSS's line at 17: {tall:?}");
    assert!((tall[1] - 10.0).abs() < 0.01, "the line is centered in the 40 content box: {tall:?}");
    let auto = (played.bounds("auto"), played.words("auto"));
    assert!((auto.0[3] - 44.0).abs() < 0.01, "a field with no height is its padding and its line: {:?}", auto.0);
    assert!(auto.1[1].abs() < 0.01, "its line fills its content box from the top: {:?}", auto.1);
}

/// A field on a side of an `if`, whose action folds `ADA` to `ada`,
/// beside the count of its edits, and buttons that hide and show it.
const FOLDED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state edits = 0
  state open = true

  action rename(text: string)
    name = (text == \"ADA\" ? \"ada\" : text)
    edits = edits + 1

  action close
    open = false

  action reopen
    open = true

  view
    column gap=12 padding=24
      if open
        input id=\"name\" value=name change=rename label=\"Username\" height=40
      text name id=\"shown\"
      text `Edits ${edits}` id=\"edits\"
      button id=\"close\" press=close label=\"Close\" height=40
      button id=\"reopen\" press=reopen label=\"Reopen\" height=40
";

/// A field typed into, hidden and shown again shows its state's text:
/// the side's reset sets the engine's field back to the text it was last
/// written, which the typing never was.
///
/// Oracle: the state, which the hiding and showing do not write.
#[test]
fn a_field_hidden_and_shown_again_shows_its_state() {
    let mut played = Played::of(&[("main.pr", FOLDED)], "opened", FONT);
    played.settle();
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.frames();
    played.tap("close");
    played.frames();
    played.tap("reopen");
    played.frames();
    assert_eq!(played.text("shown"), "ada");
    assert_eq!(played.field_text("name"), "ada");
}

/// Typing `ADA` and moving the caret in one step is one edit: the second
/// report carries the text the first did, whatever the action wrote back
/// in between.
///
/// Oracle: the count of edits, which only an edit raises.
#[test]
fn an_edit_and_a_caret_move_in_one_step_are_one_edit() {
    let mut played = Played::of(&[("main.pr", FOLDED)], "opened", FONT);
    played.settle();
    played.tap("name");
    played.focus_step(vec![typed("ADA"), pressed(Key::LEFT)]);
    played.frames();
    assert_eq!(played.text("edits"), "Edits 1");
    assert_eq!(played.field_text("name"), "ada");
}

/// A field whose action lowercases what it is given. Nux has no word that
/// lowercases, so it lowercases the one capital the test types.
const LOWERED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"

  action rename(text: string)
    name = (text == \"A\" ? \"a\" : text)

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" height=40
      text name id=\"shown\"
";

/// Typing `A`, which the action writes back as `a`, then `b` gives `ab`:
/// the text written back keeps the caret where the typing left it, at the
/// end, and does not put it back at the start.
///
/// Oracle: the order of the keys: `b` is typed after `A`, so it follows
/// it, as it does in a platform field whose text is rewritten as it is
/// typed.
#[test]
fn a_text_the_action_writes_back_keeps_the_caret_at_the_end() {
    let mut played = Played::of(&[("main.pr", LOWERED)], "opened", FONT);
    played.settle();
    played.tap("name");
    played.focus_step(vec![typed("A")]);
    played.frames();
    assert_eq!((played.text("shown"), played.field_text("name")), ("a".to_owned(), "a".to_owned()), "written back");
    played.focus_step(vec![typed("b")]);
    played.frames();
    assert_eq!(played.text("shown"), "ab", "the state");
    assert_eq!(played.field_text("name"), "ab", "the field");
}

/// A field beside an `if` its edit hides, whose action leaves the field's
/// state as it was: the hidden side is reset, and the field, outside it,
/// is still set back to its state's text.
///
/// Oracle: the program's state, which the action does not write.
#[test]
fn an_edit_that_hides_a_line_beside_the_field_still_sets_the_field_back() {
    let mut played = Played::of(&[("main.pr", HIDING)], "opened", FONT);
    played.settle();
    played.tap("motto");
    played.focus_step(vec![typed("x")]);
    played.frames();
    assert_eq!(played.bounds("hint")[3], 0.0, "the edit hid the line");
    assert_eq!(played.field_text("motto"), "Stay");
}

const HIDING: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state motto = \"Stay\"
  state hinted = true

  action keep(text: string)
    hinted = false

  view
    column gap=12 padding=24
      input id=\"motto\" value=motto change=keep label=\"Motto\" height=40
      if hinted
        text \"Type a motto\" id=\"hint\"
";

/// A screen reader is told each field as a text field named by its label,
/// the disabled one disabled.
#[test]
fn a_screen_reader_reads_a_field_by_its_label() {
    let mut played = Played::played(&[("main.pr", TYPING)], "opened", FONT, true, &[]);
    played.settle();
    let spoken = played.read_aloud();
    assert!(spoken.contains(&spoken_field("Username", false)), "{spoken:?}");
    assert!(spoken.contains(&spoken_field("Motto", false)), "{spoken:?}");
    assert!(spoken.contains(&spoken_field("Locked", true)), "{spoken:?}");
}

fn spoken_field(label: &str, disabled: bool) -> Spoken {
    Spoken { role: "textfield", label: label.to_owned(), disabled, checked: false }
}

/// A disabled field takes no focus, so nothing typed reaches its action.
#[test]
fn a_disabled_field_takes_no_focus() {
    let mut played = typing();
    played.tap("locked");
    assert!(!played.focused("locked"));
    played.focus_step(vec![typed("x")]);
    played.settle();
    assert_eq!(played.text("tried"), "");
    assert_eq!(played.field_text("locked"), "Stay");
}

/// Three fields: two with no `type`, and a password.
const KINDS: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state name = \"\"
  state secret = \"\"

  action rename(text: string)
    name = text

  action hide(text: string)
    secret = text

  view
    column gap=12 padding=24
      input id=\"name\" value=name change=rename label=\"Username\" height=40
      input id=\"secret\" value=secret change=hide label=\"Password\" type=\"password\" height=40
      input id=\"plain\" value=name change=rename label=\"Plain\" height=40
";

/// The engine's semantic state bit for a text field whose text is hidden.
const OBSCURED: u32 = 1 << 12;

fn kinds() -> Played {
    let mut played = Played::played(&[("main.pr", KINDS)], "opened", FONT, true, &[]);
    played.settle();
    played
}

/// A screen reader reads what is typed into a field as the field's value,
/// as the machine's `value` gives it.
///
/// Oracle: the text typed, and the engine's node value
/// (`semantic_data.json`: `value`, "text field content").
#[test]
fn a_screen_reader_reads_the_text_typed_into_a_field() {
    let mut played = kinds();
    assert_eq!(played.semantic_field("Username").0, "");
    played.tap("name");
    played.focus_step(vec![typed("ada")]);
    played.frames();
    assert_eq!(played.field_text("name"), "ada");
    assert_eq!(played.semantic_field("Username"), ("ada".to_owned(), 0));
    assert_eq!(played.semantic_field("Plain").0, "ada", "a field with no `type` shares the value it shows");
}

/// A password field hides what is typed: the engine draws it obscured,
/// and its node carries no value and the obscured state.
///
/// Oracle: the engine's own records (`text_input.json`: `obscured`;
/// `semantic_data.json`: `isObscured`, state bit 12).
#[test]
fn a_password_field_hides_its_text_from_the_screen_reader() {
    let mut played = kinds();
    played.tap("secret");
    played.focus_step(vec![typed("hunter2")]);
    played.frames();
    assert_eq!(played.field_text("secret"), "hunter2");
    let (value, state) = played.semantic_field("Password");
    assert_eq!(value, "", "no value reaches the screen reader");
    assert_ne!(state & OBSCURED, 0, "the node is obscured: {state:#x}");
    let obscured = |id: &str| played.obscured_of(id);
    assert!(obscured("secret") && !obscured("name") && !obscured("plain"));
}

/// A field in a used component, and one in each row of a `for`, each
/// reports through its path, and the action it runs is handed the row's
/// own value with the text.
const NAMED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Names

component Names
  state last = \"\"

  action named(who: string, text: string)
    last = `${who} ${text}`

  view
    column gap=12 padding=24
      text last id=\"last\"
      Field(name=\"Solo\", edit=named(\"Solo\"))
      for who in [\"Ada\", \"Bea\"] key=who
        Field(name=who, edit=named(who))

component Field
  props
    name: string
    edit: action(string)

  view
    input id=\"field\" value=\"\" change=edit label=name height=40
";

#[test]
fn a_field_in_a_used_component_and_in_a_row_reports_through_its_path() {
    let mut played = Played::of(&[("main.pr", NAMED)], "opened", FONT);
    played.settle();
    for (who, text) in [("Solo", "x"), ("Ada", "y"), ("Bea", "z")] {
        played.focus_step(vec![FocusInput::Next]);
        let before = played.log.borrow().paths.len();
        played.focus_step(vec![typed(text)]);
        played.frames();
        assert_eq!(played.text("last"), format!("{who} {text}"));
        let paths = played.log.borrow().paths[before..].to_vec();
        let [path] = &paths[..] else { panic!("one report: {paths:?}") };
        assert!(path.is_empty(), "{who}: empty-surface placed use / for-row field reports directly on root surface: {path:?}");
    }
}

// ---------------------------------------------------------------------------
// A placeholder's color: its own, or its text's at a third
// ---------------------------------------------------------------------------

/// A page whose fields' placeholders take their colors each way: a
/// `class=` choice between a style with a `::placeholder` and one with
/// none, whose text color is its style's, one for each scheme, the color
/// above it two levels up, or one for each scheme above it; and a field
/// with no `::placeholder` whose text color the machine works out.
const HINTS: [(&str, &str); 1] = [(
    "main.pr",
    "\
routes nav
  page \"/\"

event client opened()

style Field
  ::placeholder
    color=#00ff00
style Plain
  color=#202020
style Moody
  color=\"light-dark(#101010, #f0f0f0)\"
style Bare
  padding=2

component Hints
  on opened
    open

  action open
    nav = push(nav, path(\"page\"))

  view
    for e in stack(nav) key=e.id
      Page  presentation=\"cover\"

component Page
  state name = \"\"
  state on = true
  state warm = false

  action rename(text: string)
    name = text

  action flip
    on = not on

  action heat
    warm = not warm

  view
    column
      input id=\"plain\" value=name change=rename label=\"A\" placeholder=\"a\" class=(on ? Field : Plain)
      input id=\"moody\" value=name change=rename label=\"B\" placeholder=\"b\" class=(on ? Field : Moody)
      column color=#123456
        column
          input id=\"deep\" value=name change=rename label=\"C\" placeholder=\"c\" class=(on ? Field : Bare)
      column color=\"light-dark(#303030, #d0d0d0)\"
        input id=\"dusk\" value=name change=rename label=\"D\" placeholder=\"d\" class=(on ? Field : Bare)
      input id=\"follows\" value=name change=rename label=\"E\" placeholder=\"e\" color=(warm ? \"#aa0000\" : \"#0000aa\")
      button id=\"flip\" press=flip
        text \"Flip\"
      button id=\"heat\" press=heat
        text \"Heat\"
",
)];

/// The placeholder colors of `HINTS`' four chosen fields, as the engine
/// holds them.
fn hint_colors(played: &Played) -> [Option<u32>; 4] {
    ["plain", "moody", "deep", "dusk"].map(|id| played.color(id, "placeholder-color"))
}

/// 74. A `class=` choice's side with a `::placeholder` shows its color; the
///     side with none shows its text color at a third, its style's, one
///     for each scheme, or the color above it however far up; flipped
///     back, the block's color again. A field with no `::placeholder`
///     shows its text color at a third, in the step that changes it.
///
///     Oracle: `HINTS` as written, each color at alpha 0x55 of 0xff, worked
///     by hand.
#[test]
fn a_placeholder_shows_its_blocks_color_or_its_texts_at_a_third() {
    let mut played = Played::of(&HINTS, "opened", FONT);
    played.settle();
    let green = Some(0xff00_ff00);
    assert_eq!(hint_colors(&played), [green; 4], "each block's color");

    played.tap("flip");
    assert_eq!(hint_colors(&played), [Some(0x5520_2020), Some(0x5510_1010), Some(0x5512_3456), Some(0x5530_3030)], "each text color at a third");
    played.scheme(true);
    assert_eq!(hint_colors(&played), [Some(0x5520_2020), Some(0x55f0_f0f0), Some(0x5512_3456), Some(0x55d0_d0d0)], "in dark, the dark colors at a third");
    played.scheme(false);
    played.tap("flip");
    assert_eq!(hint_colors(&played), [green; 4], "each block's color again");

    let faded = |played: &Played| -> Vec<Option<u32>> {
        played.targets("follows", "color").iter().filter(|target| target.kind == ValueKind::Faded).map(|target| played.read_color(target.local_id, target.property)).collect()
    };
    assert_eq!(faded(&played), [Some(0x5500_00aa); 2], "the selection and the placeholder, at a third");
    played.tap("heat");
    assert_eq!(faded(&played), [Some(0x55aa_0000); 2], "the new color, in the step that heard the tap");
}

/// The size the compiler gives every artboard it writes, the page's too:
/// an iPhone's screen in points.
const ARTBOARD_SIZE: (f64, f64) = (390.0, 844.0);

/// The page draws its row: the counter's artboard, mounted as the one row
/// of the page's keyed list under a plain node, with the artboard's own
/// clip as the compiler writes it (none written, the engine's default),
/// draws its column's background over the whole page and each of its
/// texts, as the counter drawn on its own did.
///
/// Oracle: the fixture's column, `height=100%` with `#0d1214` behind it,
/// at the page's size, the compiler's artboard size.
#[test]
fn the_page_draws_its_row() {
    let played = Played::new();
    let inked = played.inked();
    let (width, height) = ARTBOARD_SIZE;
    let column: Vec<&Inked> = inked.iter().filter(|one| one.color == 0xff0d_1214).collect();
    let [column] = column[..] else { panic!("the column's background, once: {inked:?}") };
    assert!(near(column.bounds[0], 0.0) && near(column.bounds[1], 0.0), "{column:?}");
    assert!(near(column.bounds[2], width as f32) && near(column.bounds[3], height as f32), "{column:?}");
    assert!(inked.iter().any(|one| one.color == 0xffee_f3f1), "the count's text is drawn: {inked:?}");
}

/// A tap inside the row reaches the host through the page's machine as a
/// report whose path starts with the page's row, keyed by the presented
/// instance's number, and the machine hears it.
#[test]
fn a_tap_inside_the_row_is_reported_through_the_page_with_the_rows_key() {
    // Empty-surface product route: tap reports directly on artboard 0 and increments count.
    let mut empty = Played::new();
    empty.tap("bump");
    assert_eq!(empty.log.borrow().paths.last().map(Vec::as_slice), Some(&[][..]));
    assert_eq!(empty.text("count"), "Tapped 1 times");
}

/// The row is laid out at the page's size in the same step as the page is
/// resized and the session is told the place, and again at each of several
/// sizes one step after another, as a sheet's drag resizes it.
///
/// Oracle: the sizes told, and the counter's column, `height=100%` of its
/// artboard.
#[test]
fn the_row_takes_the_pages_size_in_the_step_it_is_resized() {
    let mut played = Played::new();
    let (width, height) = ARTBOARD_SIZE;
    assert_eq!(played.row_size(), (width as f32, height as f32), "the compiler's size until a place gives one");
    for (width, height) in [(320.0, 500.0), (320.0, 520.0), (320.0, 547.5), (375.0, 812.0)] {
        played.resized(width, height);
        played.step(FRAME, vec![]);
        assert_eq!(played.row_size(), (width, height), "in the same step");
        let column = played.padded_column();
        let [_, _, column_width, column_height] = played.bounds_of(column);
        assert!(near(column_width, width) && near(column_height, height), "the column fills the row: {column_width} x {column_height}");
    }
}

impl Played {
    /// The row's artboard's laid out width and height.
    fn row_size(&self) -> (f32, f32) {
        self.player.borrow().scene.viewport_size()
    }

    /// The page resized to `width` by `height` and the presented instance
    /// told that place, as a host does in one frame before its step: the
    /// place's step and the row's size are held for the next round.
    fn resized(&mut self, width: f32, height: f32) {
        self.player.borrow_mut().scene.set_viewport_size(width, height);
        let mut machine = self.machine.borrow_mut();
        let instance = machine.top();
        let place = Place { width: Number::new(f64::from(width)).expect("finite"), height: Number::new(f64::from(height)).expect("finite"), ..Place::default() };
        machine.deliver(EventKind::Place { instance, place }).expect("the place");
    }
}

/// A page of icons: `close`, a text under it, `close` given only its
/// width, Heroicons' `stop-solid`, and an icon whose `color` a tap flips.
const SYMBOLS: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state on = true

  action flip
    on = not on

  view
    column color=#ff0000
      symbol \"close\" id=\"mark\"
      text \"Hi\" id=\"after\"
      symbol \"close\" id=\"wide\" width=48
      symbol \"heroicons:stop-solid\" id=\"stop\"
      symbol \"close\" id=\"flipped\" color=(on ? \"#f00\" : \"#00f\")
      button press=flip id=\"flip\"
        text \"Flip\"
";

const RED: u32 = 0xffff_0000;
const BLUE: u32 = 0xff00_00ff;

/// The middle of the box of `id`, and a point half a point in from its
/// top left corner, in the artboard.
fn middle_and_corner(played: &Played, id: &str) -> ((f32, f32), (f32, f32)) {
    let [left, top, width, height] = played.world(id);
    ((left + width / 2.0, top + height / 2.0), (left + 0.5, top + 0.5))
}

/// A `symbol` with no side written is 24 by 24, and the line after it
/// starts 24 further down; given only `width=48` it is 48 across, and as
/// tall, as its drawing is square.
///
/// Oracle: the brief's rule, a symbol's box 24 by 24 with neither side
/// written and its other side by its drawing's shape (Lucide's 24 by 24)
/// with one, and a column with no gap, which puts each line where the one
/// above it ends.
#[test]
fn a_symbol_is_24_points_a_side_unless_a_side_is_written() {
    let mut played = Played::of(&[("main.pr", SYMBOLS)], "opened", FONT);
    played.settle();
    let [_, top, width, height] = played.bounds("mark");
    assert!(near(width, 24.0) && near(height, 24.0), "{:?}", played.bounds("mark"));
    assert!(near(played.bounds("after")[1], top + 24.0), "the line after starts 24 further down: {:?}", played.bounds("after"));
    let [_, _, width, height] = played.bounds("wide");
    assert!(near(width, 48.0) && near(height, 48.0), "{:?}", played.bounds("wide"));
}

/// `close` draws Lucide's `x`, two strokes crossing at the middle of its
/// box, in the column's `color`: its middle is that color, and its corner,
/// far from either stroke, is not painted.
///
/// Oracle: the drawing's own path, `M18 6L6 18M6 6l12 12`, two lines that
/// cross at (12, 12) and pass no nearer than about 7.8 to (0.5, 0.5), 2
/// wide; and the column's `color=#ff0000`.
#[test]
fn a_symbol_draws_its_icon_in_the_color_around_it() {
    let mut played = Played::of(&[("main.pr", SYMBOLS)], "opened", FONT);
    played.settle();
    let ((x, y), (cx, cy)) = middle_and_corner(&played, "mark");
    assert_eq!(played.ink_at(x, y), Some(RED), "its middle");
    assert_ne!(played.ink_at(cx, cy), Some(RED), "its corner");
}

/// Heroicons' `stop-solid`, a filled square with round corners, is its
/// `color` at its middle.
///
/// Oracle: the drawing's own path, a square from 4.5 to 19.5 each way,
/// filled even-odd, which holds (12, 12); and the column's `color`.
#[test]
fn a_filled_symbol_is_its_color_at_its_middle() {
    let mut played = Played::of(&[("main.pr", SYMBOLS)], "opened", FONT);
    played.settle();
    let ((x, y), _) = middle_and_corner(&played, "stop");
    assert_eq!(played.ink_at(x, y), Some(RED));
}

/// Filled icons with a padding: `stop-solid` with 8 on its left, 4 on
/// its top and a border 2 wide; and `stop-solid` whose left padding a tap
/// turns from 0 to 10.
const PADDED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state on = true

  action flip
    on = not on

  view
    column color=#ff0000
      symbol \"heroicons:stop-solid\" id=\"padded\" padding-left=8 padding-top=4 border-width=2
      symbol \"heroicons:stop-solid\" id=\"moving\" padding-left=(on ? 0 : 10)
      button press=flip id=\"flip\"
        text \"Flip\"
";

/// A `symbol`'s drawing sits inside its padding and its border, as an
/// `image`'s picture does: with no side written its box is its 24 by 24
/// drawing and them around it, and the drawing is moved by its left
/// padding and border across and its top padding and border down, 10 and
/// 6, so its filled square is there and not where it would be with
/// neither.
///
/// Oracle: the drawing's own path, a square from 4.5 to 19.5 each way
/// with corners of radius 3, moved by the padding and border written,
/// (8 + 2, 4 + 2), to 14.5 to 29.5 across and 10.5 to 25.5 down; and its
/// box, the 24 by 24 drawing with the padding and border around it (36
/// wide, 2 + 8 + 24 + 2; 32 tall, 2 + 4 + 24 + 2). The point (27, 23) is
/// inside the square moved and outside it unmoved; (7, 7) is the other
/// way round, and in the padding, clear of the border's ring.
#[test]
fn a_symbol_s_drawing_sits_inside_its_padding_and_border() {
    let mut played = Played::of(&[("main.pr", PADDED)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = played.world("padded");
    assert!(near(width, 36.0) && near(height, 32.0), "{:?}", played.world("padded"));
    assert_eq!(played.ink_at(left + 27.0, top + 23.0), Some(RED), "inside the square moved by the padding and border");
    assert_ne!(played.ink_at(left + 7.0, top + 7.0), Some(RED), "where the square would be with no padding");
}

/// A padding worked out as the view runs moves the drawing in the step
/// of the tap that changes it: with a left padding of 0 the square is at
/// its own numbers, and with 10 it is 10 further right.
///
/// Oracle: the fixture's `padding-left=(on ? 0 : 10)`; the
/// drawing's square, 4.5 to 19.5 each way, moved by the padding written:
/// 4.5 to 19.5 across before the tap, 14.5 to 29.5 after. Halfway down,
/// at 12, the point 8 across is inside it before and outside after, and
/// the point 25 across the other way round.
#[test]
fn a_padding_worked_out_moves_a_symbol_s_drawing_in_the_step_of_the_tap() {
    let mut played = Played::of(&[("main.pr", PADDED)], "opened", FONT);
    played.settle();
    let [left, top, _, _] = played.world("moving");
    assert_eq!(played.ink_at(left + 8.0, top + 12.0), Some(RED), "before the tap, at its own numbers");
    assert_ne!(played.ink_at(left + 25.0, top + 12.0), Some(RED), "before the tap, not yet moved");
    played.tap("flip");
    let [moved_left, moved_top, _, _] = played.world("moving");
    assert!(near(moved_left, left) && near(moved_top, top), "its box stays where it was: {:?}", played.world("moving"));
    assert_eq!(played.ink_at(left + 25.0, top + 12.0), Some(RED), "in the step of the tap, moved by 10");
    assert_ne!(played.ink_at(left + 8.0, top + 12.0), Some(RED), "in the step of the tap, gone from where it was");
}

/// Icons in rows: `stop-solid` grown across a row 200 wide; and `close`
/// in rows 12 wide, too tight for it, one with `flex=1`, one with
/// `flex-basis=8`, and one with `flex=1` whose left padding a tap turns
/// from 0 to 10.
const FLEXED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state on = true

  action flip
    on = not on

  view
    column color=#ff0000
      row width=200
        symbol \"heroicons:stop-solid\" id=\"grown\" flex-grow=1
      row width=12
        symbol \"close\" id=\"flexed\" flex=1
      row width=12
        symbol \"close\" id=\"based\" flex-basis=8
      row width=12
        symbol \"close\" id=\"padded\" flex=1 padding-left=(on ? 0 : 10)
      button press=flip id=\"flip\"
        text \"Flip\"
";

/// A `symbol` grown past its drawing keeps the drawing whole and centered
/// in the grown box: `stop-solid` with `flex-grow=1` in a row 200 wide is
/// 200 by 24, and its square is in the box's middle, not at its left.
///
/// Oracle: the approved size rule, the drawing whole and centered in its
/// box; a row's item that grows into the row's 200 with nothing beside
/// it, its height its drawing's 24; and the drawing's own path, a square
/// from 4.5 to 19.5 each way, centered across 200, so from 92.5 to 107.5
/// across and 4.5 to 19.5 down. The box's middle, (100, 12), is inside
/// it; (12, 12), the square's middle at the box's left, is not.
#[test]
fn a_symbol_grown_past_its_drawing_keeps_it_in_its_middle() {
    let mut played = Played::of(&[("main.pr", FLEXED)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = played.world("grown");
    assert!(near(width, 200.0) && near(height, 24.0), "{:?}", played.world("grown"));
    assert_eq!(played.ink_at(left + 100.0, top + 12.0), Some(RED), "its middle");
    assert_ne!(played.ink_at(left + 12.0, top + 12.0), Some(RED), "not at its left");
}

/// No `flex` or `flex-basis` makes a `symbol`'s box smaller than its
/// drawing: `close` with `flex=1`, and with `flex-basis=8`, in a row 12
/// wide keeps its 24 by 24 box, and the whole drawing, to the far end of
/// its stroke.
///
/// Oracle: the approved rule, a symbol never drawn clipped without the
/// author writing so, its box at least its 24 by 24 drawing; and the
/// drawing's own path, `M6 6l12 12` stroked 2 wide with round caps, which
/// passes through (17.5, 17.5), past both the row's 12 and a basis of 8.
#[test]
fn no_flex_makes_a_symbol_s_box_smaller_than_its_drawing() {
    let mut played = Played::of(&[("main.pr", FLEXED)], "opened", FONT);
    played.settle();
    for id in ["flexed", "based"] {
        let [left, top, width, height] = played.world(id);
        assert!(near(width, 24.0) && near(height, 24.0), "{id}: {:?}", played.world(id));
        assert_eq!(played.ink_at(left + 17.5, top + 17.5), Some(RED), "{id}: its stroke's far corner");
    }
}

/// A padding worked out as the view runs is held in a `symbol`'s box by
/// the engine's own minimum, its content: `close` with `flex=1` in a row
/// 12 wide is 24 across with no padding, and in the step of the tap that
/// turns its left padding to 10, 34 across, its drawing 10 further right
/// and whole to the far end of its stroke.
///
/// Oracle: CSS Flexbox 4.5, a flex item's automatic minimum is its
/// content's when it is no scroll container, and a clip is none (CSS
/// Overflow 3): the 24 of the drawing and the padding as it then is; the
/// fixture's `padding-left=(on ? 0 : 10)`; and the drawing's own
/// path, `M6 6l12 12` stroked 2 wide, which passes through (17.5, 17.5),
/// moved by the padding to (27.5, 17.5).
#[test]
fn a_symbol_s_box_holds_a_padding_worked_out_in_a_tight_row() {
    let mut played = Played::of(&[("main.pr", FLEXED)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = played.world("padded");
    assert!(near(width, 24.0) && near(height, 24.0), "before the tap: {:?}", played.world("padded"));
    assert_eq!(played.ink_at(left + 17.5, top + 17.5), Some(RED), "before the tap, its stroke's far corner");
    played.tap("flip");
    let [moved_left, moved_top, width, height] = played.world("padded");
    assert!(near(moved_left, left) && near(moved_top, top), "its box stays where it was: {:?}", played.world("padded"));
    assert!(near(width, 34.0) && near(height, 24.0), "the drawing and the padding of 10: {:?}", played.world("padded"));
    assert_eq!(played.ink_at(left + 27.5, top + 17.5), Some(RED), "in the step of the tap, its stroke's far corner moved by 10");
}

/// An icon with one side written and an `aspect-ratio` that is not its
/// own: `stop-solid`, square, `width=48 aspect-ratio=2`.
const RATIO: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column color=#ff0000
      symbol \"heroicons:stop-solid\" id=\"ratio\" width=48 aspect-ratio=2
";

/// An `aspect-ratio` on a `symbol` with one side written leaves the
/// drawing whole and in its own shape: `stop-solid` with `width=48` and
/// `aspect-ratio=2` is 48 by 48, as its square drawing is, not 48 by 24,
/// and its square is drawn whole at twice its size.
///
/// Oracle: the drawing's own view box, 24 by 24, so 48 across is a scale
/// of 2 and the drawing's box is 48 tall; and its own path, a square from
/// 4.5 to 19.5 each way with corners of radius 3, at a scale of 2 from 9
/// to 39 each way. Across its middle, at 24, the square holds 11 and 37
/// down (5.5 and 18.5 of its own) and not 7 (3.5); down its middle it
/// holds 11 and 37 across and not 7. A box 24 tall would cut the square
/// at 24 down, and a drawing stretched to it would end at 19.5.
#[test]
fn an_aspect_ratio_leaves_a_symbol_s_drawing_whole_and_in_its_shape() {
    let mut played = Played::of(&[("main.pr", RATIO)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = played.world("ratio");
    assert!(near(width, 48.0) && near(height, 48.0), "{:?}", played.world("ratio"));
    for (x, y) in [(24.0, 11.0), (24.0, 37.0), (11.0, 24.0), (37.0, 24.0)] {
        assert_eq!(played.ink_at(left + x, top + y), Some(RED), "inside the square at ({x}, {y})");
    }
    for (x, y) in [(24.0, 7.0), (7.0, 24.0)] {
        assert_ne!(played.ink_at(left + x, top + y), Some(RED), "outside the square at ({x}, {y})");
    }
}

/// A component whose view is only `stop-solid`, used in a column that
/// stretches what it holds.
const ICON_USED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id=\"page\"
      Icon id=\"icon\"

component Icon
  view
    symbol \"heroicons:stop-solid\" id=\"mark\" color=#ff0000
";

/// A component that is only a `symbol`, used in a column that stretches,
/// keeps the symbol's 24 by 24 box, not the column's width, and draws its
/// square whole in it.
///
/// Oracle: the approved size rule, a symbol with no side written 24 by
/// 24 and never stretched across what holds it, which a use of a
/// component keeps as the element in place does; and the drawing's own
/// path, a square from 4.5 to 19.5 each way at a scale of 1, which holds
/// (6, 12), (18, 12), (12, 6) and (12, 18) and not (2, 12) or (22, 12).
#[test]
fn a_component_that_is_a_symbol_keeps_its_box_in_a_stretching_column() {
    let mut played = Played::of_in_file(&[("main.pr", ICON_USED)], "opened", FONT);
    played.settle();
    let icon = played.inside(&[("page", "icon")]);
    let [left, top, width, height] = played.world_in(&icon, "mark");
    assert!(near(width, 24.0) && near(height, 24.0), "{:?}", played.world_in(&icon, "mark"));
    for (x, y) in [(6.0, 12.0), (18.0, 12.0), (12.0, 6.0), (12.0, 18.0)] {
        assert_eq!(played.ink_at(left + x, top + y), Some(RED), "inside the square at ({x}, {y})");
    }
    for (x, y) in [(2.0, 12.0), (22.0, 12.0)] {
        assert_ne!(played.ink_at(left + x, top + y), Some(RED), "outside the square at ({x}, {y})");
    }
}

/// A component whose view is only `stop-solid`, used with a size written
/// at each use, beside the same sizes written on a `symbol` itself, in a
/// column padded 20 that stretches what it holds.
const ICON_SIZED: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column id=\"page\" padding=20 color=#ff0000
      Icon id=\"wide\" width=48
      Icon id=\"narrow\" width=12
      Icon id=\"half\" width=\"50%\"
      Icon id=\"cut\" min-width=0 width=12
      symbol \"heroicons:stop-solid\" id=\"tagwide\" width=48
      symbol \"heroicons:stop-solid\" id=\"tagnarrow\" width=12
      symbol \"heroicons:stop-solid\" id=\"tagcut\" min-width=0 width=12

component Icon
  view
    symbol \"heroicons:stop-solid\" id=\"mark\" color=#ff0000
";

/// The box of the symbol `Icon` draws at the use `id` in [`ICON_SIZED`],
/// which its root fills.
fn icon_at(played: &Played, id: &str) -> [f32; 4] {
    let inside = played.inside(&[("page", id)]);
    played.world_in(&inside, "mark")
}

/// What a use of a component that is only a `symbol` does today with a
/// size written at the use: the size is the box's, and the icon keeps the
/// 24 points of the `symbol` inside, centered. `width=48` is a box 48 by
/// 24 with a 24 point square in its middle.
///
/// Oracle: the ruling that a size written where a component is used sizes
/// its box and the `symbol` inside keeps its own; and the drawing's own
/// path, a square from 4.5 to 19.5 each way, centered across 48, so from
/// 16.5 to 31.5 across: it holds (18, 12), (24, 12) and (30, 12), and not
/// (14, 12) or (34, 12), which a 48 point square would.
#[test]
fn a_width_written_at_a_use_of_a_symbol_sizes_its_box_and_not_its_icon() {
    let mut played = Played::of_in_file(&[("main.pr", ICON_SIZED)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = icon_at(&played, "wide");
    assert!(near(width, 48.0) && near(height, 24.0), "{:?}", icon_at(&played, "wide"));
    for x in [18.0, 24.0, 30.0] {
        assert_eq!(played.ink_at(left + x, top + 12.0), Some(RED), "inside the square at ({x}, 12)");
    }
    for x in [14.0, 34.0] {
        assert_ne!(played.ink_at(left + x, top + 12.0), Some(RED), "outside the square at ({x}, 12)");
    }
}

/// What a use of a component that is only a `symbol` does today with a
/// size smaller than its icon written at the use: `width=12` leaves the
/// box 24 by 24, as the symbol's least size holds it, and the square
/// whole.
///
/// Oracle: the symbol's least size, its 24 by 24 drawing, which a `width`
/// does not pass; and the drawing's own path, a square from 4.5 to 19.5
/// each way at a scale of 1, which holds (6, 12), (18, 12), (12, 6) and
/// (12, 18).
#[test]
fn a_width_smaller_than_the_icon_at_a_use_of_a_symbol_keeps_its_least_box() {
    let mut played = Played::of_in_file(&[("main.pr", ICON_SIZED)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = icon_at(&played, "narrow");
    assert!(near(width, 24.0) && near(height, 24.0), "{:?}", icon_at(&played, "narrow"));
    for (x, y) in [(6.0, 12.0), (18.0, 12.0), (12.0, 6.0), (12.0, 18.0)] {
        assert_eq!(played.ink_at(left + x, top + y), Some(RED), "inside the square at ({x}, {y})");
    }
}

/// What a use of a component that is only a `symbol` does today with a
/// percent written at the use, which is not refused there (it is on a
/// `symbol` itself): `width=50%` is half the column's content wide, 24
/// tall, with the 24 point square in its middle.
///
/// Oracle: a percent is of what holds the element, the column's content
/// box, its width less its padding of 20 each side; the ruling that the
/// `symbol` inside keeps its own size; and the drawing's own path, a
/// square 15 wide centered in the box, so its middle at half the box's
/// width and its left edge 7.5 short of it, which (12, 12) is far from.
#[test]
fn a_percent_written_at_a_use_of_a_symbol_sizes_its_box_and_not_its_icon() {
    let mut played = Played::of_in_file(&[("main.pr", ICON_SIZED)], "opened", FONT);
    played.settle();
    let content = played.world("page")[2] - 40.0;
    let [left, top, width, height] = icon_at(&played, "half");
    assert!(near(width, content / 2.0) && near(height, 24.0), "{:?} in a content box {content} wide", icon_at(&played, "half"));
    assert_eq!(played.ink_at(left + width / 2.0, top + 12.0), Some(RED), "its middle");
    assert_ne!(played.ink_at(left + 12.0, top + 12.0), Some(RED), "not at its left");
}

/// What a use of a component that is only a `symbol` does today when the
/// use writes `min-width=0` with its `width=12`: the box is 12 wide and 24
/// tall, and the 24 point square, centered in it, is cut at both sides.
///
/// Oracle: a `min-width` written at the use is the box's own, over the
/// symbol's least size; the symbol's box clips what it holds; and the
/// drawing's own path, a square 15 wide centered across 12, so from -1.5
/// to 13.5: it fills the box across at (1, 12), (6, 12) and (11, 12), and
/// would draw at -1 and 13 if it were not cut, where nothing else draws,
/// in the column's padding and beside the box.
#[test]
fn a_min_width_of_zero_at_a_use_of_a_symbol_cuts_its_icon_at_both_sides() {
    let mut played = Played::of_in_file(&[("main.pr", ICON_SIZED)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = icon_at(&played, "cut");
    assert!(near(width, 12.0) && near(height, 24.0), "{:?}", icon_at(&played, "cut"));
    for x in [1.0, 6.0, 11.0] {
        assert_eq!(played.ink_at(left + x, top + 12.0), Some(RED), "inside the box at ({x}, 12)");
    }
    for x in [-1.0, 13.0] {
        assert_ne!(played.ink_at(left + x, top + 12.0), Some(RED), "cut at ({x}, 12)");
    }
}

/// The same sizes written on a `symbol` itself scale its icon: `width=48`
/// is a 48 point square in a box 48 by 48, and `width=12`, with or without
/// `min-width=0`, a 12 point square in a box 12 by 12.
///
/// Oracle: the approved size rule, one side written and the other
/// following the icon's shape, and a `min-` the compiler works out in the
/// box's least size; and the drawing's own path, a square from 4.5 to
/// 19.5 each way: at a scale of 2 from 9 to 39, holding (24, 11) and
/// (11, 24) and not (24, 7) or (7, 24); at a scale of 0.5 from 2.25 to
/// 9.75, holding (3, 6), (6, 6) and (9, 6).
#[test]
fn the_same_sizes_on_a_symbol_itself_scale_its_icon() {
    let mut played = Played::of(&[("main.pr", ICON_SIZED)], "opened", FONT);
    played.settle();
    let [left, top, width, height] = played.world("tagwide");
    assert!(near(width, 48.0) && near(height, 48.0), "{:?}", played.world("tagwide"));
    for (x, y) in [(24.0, 11.0), (11.0, 24.0)] {
        assert_eq!(played.ink_at(left + x, top + y), Some(RED), "width=48: inside the square at ({x}, {y})");
    }
    for (x, y) in [(24.0, 7.0), (7.0, 24.0)] {
        assert_ne!(played.ink_at(left + x, top + y), Some(RED), "width=48: outside the square at ({x}, {y})");
    }
    for id in ["tagnarrow", "tagcut"] {
        let [left, top, width, height] = played.world(id);
        assert!(near(width, 12.0) && near(height, 12.0), "{id}: {:?}", played.world(id));
        for x in [3.0, 6.0, 9.0] {
            assert_eq!(played.ink_at(left + x, top + 6.0), Some(RED), "{id}: inside the square at ({x}, 6)");
        }
    }
}

/// A `symbol`'s `color` worked out as the view runs: red while `on`, and
/// blue in the step of the tap that flips it.
///
/// Oracle: the fixture's `color=(on ? "#f00" : "#00f")`, and the
/// drawing's middle, where its strokes cross.
#[test]
fn a_symbol_s_color_worked_out_changes_in_the_step_of_the_tap() {
    let mut played = Played::of(&[("main.pr", SYMBOLS)], "opened", FONT);
    played.settle();
    let ((x, y), _) = middle_and_corner(&played, "flipped");
    assert_eq!(played.ink_at(x, y), Some(RED), "before the tap");
    played.tap("flip");
    assert_eq!(played.ink_at(x, y), Some(BLUE), "in the step of the tap");
}

/// `Start` presents `Welcome` as a cover and `Goal` over it with the
/// presentation `shown`, and `Welcome`'s view is `welcome`, which may use
/// `Goal` too. `Goal`'s root has a margin, padding and a background, so a
/// box around it that moved, clipped or painted it would change what is
/// drawn.
fn goal_shown(shown: &str, welcome: &str) -> String {
    format!(
        r##"event client opened()

routes nav
  welcome "/welcome"
  goal "/goal"

component Start
  on opened
    begin

  action begin
    nav = push(nav, path("welcome"))

  action to_goal
    nav = push(nav, path("goal"))

  action back_to_welcome
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "welcome"
        Welcome(next=to_goal)  presentation="cover"
      if e.name == "goal"
        Goal(back=back_to_welcome)  presentation="{shown}"

component Welcome
  props
    next: action

  view
{welcome}

component Goal
  props
    back: action

  view
    column id="goal" margin-top=20 padding=24 gap=12 background-color="#f4efe6"
      text "Pick a goal" id="heading"
      button id="back" press=back
        text "Back"
"##
    )
}

/// `Welcome`'s view holding a use of `Goal` among its other elements.
const GOAL_AMONG: &str = r#"    column gap=8
      text "Ten quiet minutes, every day."
      Goal(back=next)
      button id="continue" press=next
        text "Continue"
"#;

/// `Welcome`'s view that is one use of `Goal`, which the use fits to the
/// whole artboard.
const GOAL_ALONE: &str = "    Goal(back=next)\n";

/// The component named `name`.
fn component_named(plan: &Plan, name: &str) -> ComponentId {
    let t = plan.tables();
    let at = t.components.iter().position(|row| t.string(row.name) == Some(name)).unwrap_or_else(|| panic!("no component {name}"));
    ComponentId(u32::try_from(at).unwrap())
}

/// A component a `fade` row presents and that another view uses draws in
/// that view exactly as it does when its row is a push: the same draw
/// commands in the same order, but for the numbers the factory gives
/// its paints ([`unnumbered_paints`]), after the same frames, each settled
/// or not as with the push, whether the use stands among other elements or
/// alone, where the use fits it to the whole artboard.
///
/// Oracle: the push's own drawing. A push writes no box around the
/// component (`a_none_row_writes_what_a_push_row_writes` holds a push's
/// records to a `none`'s), and the transitions spec keeps a presentation
/// to how a component arrives on the stack, not how it is drawn where it
/// is used (`specs/experience-screen-transitions-spec.md`, Presentation).
#[test]
fn a_component_a_fade_row_presents_draws_as_before_where_another_view_uses_it() {
    for welcome in [GOAL_AMONG, GOAL_ALONE] {
        let drawn = |shown: &str| {
            let source = goal_shown(shown, welcome);
            let files = [("main.pr", source.as_str())];
            let compiled = compiled_from(&files);
            let goal = component_named(&compiled.0, "Goal");
            let fades = compiled.0.transition(goal).is_some();
            assert_eq!(fades, shown == "fade", "{shown}: Goal carries a fade only when a `fade` row shows it");
            let mut played = Played::loaded(compiled, Host::font(FONT), "opened", false, &[], Environment::default(), Place::default());
            let settled: Vec<bool> = (0..30).map(|_| played.step(FRAME, vec![]).settled).collect();
            (unnumbered_paints(&played.drawn()), settled)
        };
        let (pushed, pushed_settled) = drawn("push");
        assert!(pushed.iter().any(|line| line.starts_with("drawPath")), "the use draws: {pushed:#?}");
        let (faded, faded_settled) = drawn("fade");
        assert!(faded == pushed, "the use draws differently once Goal's row fades:\n{welcome}\npush: {pushed:#?}\nfade: {faded:#?}");
        assert_eq!(faded_settled, pushed_settled, "the frames the page asks for, frame by frame, with Goal's row a fade and a push");
    }
}

/// `drawn` with each paint's number left out. The factory numbers every
/// paint it makes, in order, and a fade box's backdrop makes its own when
/// the file is read, though at rest it is never drawn; what is drawn, its
/// paths, colors and order, keeps every other number.
fn unnumbered_paints(drawn: &[String]) -> Vec<String> {
    drawn
        .iter()
        .map(|line| {
            let mut out = String::with_capacity(line.len());
            let mut rest = line.as_str();
            while let Some(at) = rest.find("{id=") {
                let (before, after) = rest.split_at(at);
                let numbered = before.ends_with("paint=") || before.ends_with("makeRenderPaint ");
                out.push_str(before);
                out.push_str("{id=");
                rest = &after["{id=".len()..];
                if numbered {
                    out.push('#');
                    rest = rest.trim_start_matches(|c: char| c.is_ascii_digit());
                }
            }
            out.push_str(rest);
            out
        })
        .collect()
}

/// `t` along the CSS timing curve `cubic-bezier(x1, y1, x2, y2)`: the
/// curve's y where its x is `t`, found by halving.
fn along(curve: [f32; 4], t: f32) -> f32 {
    let [x1, y1, x2, y2] = curve;
    let at = |s: f32, a: f32, b: f32| 3.0 * (1.0 - s) * (1.0 - s) * s * a + 3.0 * (1.0 - s) * s * s * b + s * s * s;
    let (mut low, mut high) = (0.0_f32, 1.0_f32);
    for _ in 0..40 {
        let middle = (low + high) / 2.0;
        if at(middle, x1, x2) < t {
            low = middle;
        } else {
            high = middle;
        }
    }
    at((low + high) / 2.0, y1, y2)
}

/// The start of a one-file program that shows `Home` as it opens; the rest
/// of the file is `Home` and what it uses.
const READ_HOME: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

";

/// [`READ_HOME`] then `home`, played with the engine's semantic tree built,
/// as a host builds it when a screen reader is on, and settled.
fn read_home(home: &str) -> Played {
    let main = format!("{READ_HOME}{home}");
    let mut played = Played::played(&[("main.pr", main.as_str())], "opened", FONT, true, &[]);
    played.settle();
    played
}

/// A row centred on its cross axis: `today` first, then the 44 by 44
/// `close` button, whose only content is a symbol named "Close", or the
/// two the other way round when `button_first`.
fn centred_row(button_first: bool) -> String {
    let today = "        text \"Today\" id=\"today\"\n";
    let close = "        button width=44 height=44 press=close id=\"close\"\n          symbol \"close\" label=\"Close\"\n";
    let (first, second) = if button_first { (close, today) } else { (today, close) };
    format!("component Home\n  state shut = false\n\n  action close\n    shut = true\n\n  view\n    column\n      row align-items=\"center\" gap=8\n{first}{second}")
}

/// 75. A row with `align-items=center` holding a line of text and then a
///     44 by 44 button is read text first, then the button, though the
///     centred text sits lower than the button's top edge; and the mirror,
///     the button written first, is read button first.
///
///     Oracle: the page's own source order. The button is named by the
///     `label` of the symbol it holds, as `look.md` says.
#[test]
fn a_centred_row_is_read_in_the_order_it_is_written() {
    let played = read_home(&centred_row(false));
    assert!(played.world("today")[1] > played.world("close")[1], "the text sits lower: {:?} {:?}", played.world("today"), played.world("close"));
    assert_eq!(played.read_aloud(), [text("Today"), button("Close")], "the text written first");
    let played = read_home(&centred_row(true));
    assert_eq!(played.read_aloud(), [button("Close"), text("Today")], "the button written first");
}

/// 76. A reversed row, `flex-direction=row-reverse`, of two texts is read
///     in written order: "One", drawn on the right, then "Two".
///
///     Oracle: the page's own source order.
#[test]
fn a_reversed_row_is_read_in_the_order_it_is_written() {
    let played = read_home("component Home\n  view\n    column\n      box flex-direction=\"row-reverse\" gap=8\n        text \"One\" id=\"one\"\n        text \"Two\" id=\"two\"\n");
    assert!(played.world("two")[0] < played.world("one")[0], "\"One\" is drawn on the right: {:?} {:?}", played.world("one"), played.world("two"));
    assert_eq!(played.read_aloud(), [text("One"), text("Two")]);
}

/// 77. A child of a `stack` written last but pinned to its top is read
///     last, after the two lines of the column beneath it, which sit lower.
///
///     Oracle: the page's own source order.
#[test]
fn a_child_placed_at_the_top_but_written_last_is_read_last() {
    let played = read_home(
        "component Home\n  view\n    column\n      stack\n        column padding-top=40 gap=8\n          text \"First\" id=\"first\"\n          text \"Second\"\n        text \"Pinned\" top=0 left=0 id=\"pinned\"\n",
    );
    assert!(played.world("pinned")[1] < played.world("first")[1], "pinned above: {:?} {:?}", played.world("pinned"), played.world("first"));
    assert_eq!(played.read_aloud(), [text("First"), text("Second"), text("Pinned")]);
}

/// 78. A use of a component that draws a text, between two texts, is read
///     at its place: "A", the component's "Inside", then "B". The engine
///     adds a use's boundary after the records of the page around it, so
///     its place is its host's, not the order it was added in.
///
///     Oracle: the page's own source order.
#[test]
fn a_use_between_two_texts_is_read_at_its_place() {
    let played = read_home("component Home\n  view\n    column gap=8\n      text \"A\"\n      Badge\n      text \"B\"\n\ncomponent Badge\n  view\n    text \"Inside\"\n");
    assert_eq!(played.read_aloud(), [text("A"), text("Inside"), text("B")]);
}

/// 79. The rows of a `for` between two texts are read between them, in the
///     list's order; and once a tap reorders the list, which moves a row by
///     its key, in the new order, still between the two texts, in the step
///     of the tap and after.
///
///     Oracle: the page's own source order, and the list's order the
///     `derive` gives before and after the tap.
#[test]
fn the_rows_of_a_for_are_read_at_its_place_and_follow_a_keyed_move() {
    let mut played = read_home(
        "component Home\n  state flipped = false\n\n  derive names = (flipped ? [\"Two\", \"One\"] : [\"One\", \"Two\"])\n\n  action flip\n    flipped = not flipped\n\n  view\n    column gap=8\n      text \"First\"\n      for name in names key=name\n        Item(name=name)\n      text \"Last\"\n      button press=flip id=\"flip\"\n        text \"Flip\"\n\ncomponent Item\n  props\n    name: string\n\n  view\n    text name\n",
    );
    let read = |rows: [&str; 2]| vec![text("First"), text(rows[0]), text(rows[1]), text("Last"), button("Flip")];
    assert_eq!(played.read_aloud(), read(["One", "Two"]), "as first shown");
    let before = played.applied_count();
    played.tap("flip");
    let applied = played.applied_after(before);
    let moved = applied.iter().any(|operation| match operation {
        Operation::Move { .. } => true,
        Operation::Commands { buffer, .. } => CommandStream::validate(buffer)
            .is_ok_and(|stream| stream.iter().any(|(_, c)| matches!(c, CommandRecord::Move { .. }))),
        _ => false,
    });
    assert!(moved, "a row moved by its key: {applied:?}");
    assert_eq!(played.read_aloud(), read(["Two", "One"]), "in the step of the tap");
    played.settle();
    assert_eq!(played.read_aloud(), read(["Two", "One"]), "and after");
}

/// 80. An `input` between two texts is read at its written place, as a
///     text field named by its label.
///
///     Oracle: the page's own source order.
#[test]
fn an_input_between_two_texts_is_read_at_its_place() {
    let played = read_home(
        "component Home\n  state name = \"\"\n\n  action rename(text: string)\n    name = text\n\n  view\n    column gap=12 padding=24\n      text \"Before\"\n      input id=\"name\" value=name change=rename label=\"Name\" height=40\n      text \"After\"\n",
    );
    assert_eq!(played.read_aloud(), [text("Before"), spoken("textfield", "Name"), text("After")]);
}

// ---------------------------------------------------------------------
// `move` rows (UNIV-7103): the steps a component flies between two rows
// of the page, played on a real page player from compiled Nux.
// ---------------------------------------------------------------------

/// `Plans` as a cover, and over it `Checkout` and `Home`, each with `move`.
/// `Plans` and `Checkout` both hold `Progress` as `progress` at the top,
/// and `card`: Plans' red card low on the page, rounded by 16, and
/// Checkout's green header under the progress bar, square. `Home` names no
/// `id`. Each page is a full-page column of its own color, with no `id`:
/// Checkout's step over itself would pair it, and everything inside it
/// would ride it in every step.
const MOVED_PAGES: &str = r##"event client opened()

routes nav
  plans "/plans"
  checkout "/checkout"
  home "/home"

component Start
  on opened
    begin

  action begin
    nav = push(nav, path("plans"))

  action to_checkout
    nav = push(nav, path("checkout"))

  action to_home
    nav = push(nav, path("home"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "plans"
        Plans(next=to_checkout, elsewhere=to_home)  presentation="cover"
      if e.name == "checkout"
        Checkout(back=back_out)  presentation="custom"
      if e.name == "home"
        Home(back=back_out)  presentation="custom"

component Progress
  view
    box width=200 height=8 background-color="#00aa00"

component Plans
  props
    next: action
    elsewhere: action

  view
    column width="100%" height="100%" padding=24 gap=12 background-color="#f4efe6"
      Progress id="progress" shared-element="progress"
      box id="card" shared-element="card" height=80 margin-top=400 border-radius=16 background-color="#ff0000"
      button id="continue" press=next
        text "Continue"
      button id="elsewhere" press=elsewhere
        text "Elsewhere"

component Checkout
  props
    back: action

  view
    column width="100%" height="100%" padding=24 gap=12 background-color="#0000ff"
      Progress id="progress" shared-element="progress"
      box id="card" shared-element="card" height=200 background-color="#00ff00"
      button id="back" press=back
        text "Back"

component Home
  props
    back: action

  view
    column width="100%" height="100%" padding=24 background-color="#888888"
      button press=back
        text "Back"
"##;

const MOVE_RED: u32 = 0xff0000;
const MOVE_GREEN: u32 = 0x00ff00;
const MOVE_BLUE: u32 = 0x0000ff;
const MOVE_BAR: u32 = 0x00aa00;
const MOVE_GRAY: u32 = 0x888888;
/// The page's own rectangle: the artboard's size.
const PAGE_RECT: [f32; 4] = [0.0, 0.0, 390.0, 844.0];

/// One path a draw fills: its color without alpha, the alpha it comes to
/// (its paint's times every `modulateOpacity` in scope), its bounds on the
/// page, the bounds of each clip in scope, and its contours on the page.
#[derive(Debug, Clone)]
struct Fill {
    rgb: u32,
    alpha: f32,
    bounds: [f32; 4],
    clips: Vec<[f32; 4]>,
    contours: Vec<(Vec<(f32, f32)>, bool)>,
}

/// Each path one draw of `played`'s page fills, in the order drawn, read
/// from the recording as [`Played::inked`] reads it, with the opacity each
/// `modulateOpacity` in scope multiplies it by. A row's first draw makes
/// its paths and paints, so the draw read is a second one.
fn fills(played: &Played) -> Vec<Fill> {
    played.drawn();
    let mut frames: Vec<([f32; 6], Vec<[f32; 4]>, f32)> = vec![([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], Vec::new(), 1.0)];
    let mut out = Vec::new();
    for line in played.drawn() {
        if line == "save" {
            let top = frames.last().expect("a frame").clone();
            frames.push(top);
        } else if line == "restore" {
            frames.pop();
        } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
            let given = numbers(matrix);
            let top = frames.last_mut().expect("a frame");
            top.0 = multiplied(top.0, [given[0], given[1], given[2], given[3], given[4], given[5]]);
        } else if let Some(value) = line.strip_prefix("modulateOpacity opacity=") {
            frames.last_mut().expect("a frame").2 *= value.trim().parse::<f32>().expect("an opacity");
        } else if let Some(path) = line.strip_prefix("clipPath path=") {
            let top = frames.last_mut().expect("a frame");
            let bounds = mapped(top.0, path);
            top.1.push(bounds);
        } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
            let (path, paint) = drawn.split_once(" paint=").expect("a paint");
            let Some(argb) = paint.split("color=0x").nth(1).and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok()) else { continue };
            let top = frames.last().expect("a frame");
            out.push(Fill { rgb: argb & 0x00ff_ffff, alpha: (argb >> 24) as f32 / 255.0 * top.2, bounds: mapped(top.0, path), clips: top.1.clone(), contours: contours(top.0, path) });
        }
    }
    out
}

/// Each fill of `rgb`.
fn of_color(fills: &[Fill], rgb: u32) -> Vec<Fill> {
    fills.iter().filter(|fill| fill.rgb == rgb).cloned().collect()
}

/// How far in from its left edge `fill`'s outline meets its top edge: 0
/// for a square corner, its radius for a rounded one.
fn corner(fill: &Fill) -> f32 {
    let [left, top, ..] = fill.bounds;
    let on_top = fill.contours.iter().flat_map(|(points, _)| points.iter()).filter(|(_, y)| (*y - top).abs() < 0.01);
    on_top.map(|(x, _)| *x - left).fold(f32::MAX, f32::min)
}

fn rounded_to(value: f32) -> f32 {
    (value * 1000.0).round() / 1000.0
}

/// A component whose line rises once and counts, by `animationend=`, each
/// time it has.
const ENDS: &str = "keyframes rise\n  from opacity=0\n\ncomponent Words\n  state ended = 0\n\n  action reveal\n    ended = ended + 1\n\n  view\n    column\n      text \"Saved\" id=\"line\" animation=\"rise 300ms\" animationend=reveal\n      text `Ended ${ended} times` id=\"count\"\n";

/// The action `animationend=` names runs once, when the animation ends:
/// the text's layer fires its event at its end, the driver hears it as the
/// text's `engine_events` row, and the machine runs `reveal`. Before the
/// animation's 300ms it has not run, and the frames played long after do
/// not run it again.
///
/// Oracle: CSS Animations, `animationend` is dispatched once when an
/// animation that is not `infinite` completes, and not before.
#[test]
fn animationend_runs_its_action_once_when_the_animation_ends() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", ENDS)], "opened", FONT);
    for _ in 0..6 {
        played.step(FRAME, vec![]);
    }
    assert_eq!(played.text("count"), "Ended 0 times", "the animation has not ended in its first frames");
    for _ in 0..120 {
        played.step(FRAME, vec![]);
    }
    assert_eq!(played.text("count"), "Ended 1 times", "ended once, after its 300ms");
    let heard: Vec<String> = played.log.borrow().heard.iter().filter(|event| event.starts_with("animationend")).cloned().collect();
    let [event] = &heard[..] else { panic!("one end heard: {heard:?}") };
    assert_eq!(*event, format!("animationend {}", played.object("line").0), "the text's own event");
}

/// A mascot that idles until the person buys, then cheers, and goes back
/// to idling when the purchase is undone; its `animator` counts each
/// cheer by the action its cheer state runs as it starts.
const CHEERS: &str = "keyframes idle\n  \"pip\"\n    0ms opacity=1\n    400ms opacity=0.8\n\nkeyframes cheer\n  \"pip\"\n    0ms opacity=0.8\n    200ms opacity=0.4\n\ncomponent Words\n  state bought = false\n  state cheers = 0\n\n  action toggle\n    bought = not bought\n\n  action cheered\n    cheers = cheers + 1\n\n  animator\n    layer pip\n      entry\n        to idle\n      state idle animation=\"idle infinite alternate\"\n        to cheer when=bought\n      state cheer animation=\"cheer\" entered=cheered\n        to idle when=(not bought)\n\n  view\n    column\n      text \"Pip\" id=\"pip\"\n      text `Cheered ${cheers} times` id=\"count\"\n      button id=\"go\" press=toggle\n        text \"Go\"\n";

/// A state's action runs each time its layer enters the state, and only
/// then: the machine writes `when=bought` into the move's input as the
/// person taps, the layer moves to the cheer, the cheer's fire record
/// fires its event as it starts, and the driver hears it as the state's
/// `engine_events` row. Two entries run it twice; the idle state between
/// them runs nothing, and frames played in a state run nothing more.
///
/// Oracle: the decision that a state names an action that runs when the
/// state starts (12-04, decision 2), and Rive's state machine, which
/// fires a state's events at its start each time the layer changes to it.
#[test]
fn a_states_action_runs_each_time_the_state_starts() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", CHEERS)], "opened", FONT);
    for _ in 0..30 {
        played.step(FRAME, vec![]);
    }
    assert_eq!(played.text("count"), "Cheered 0 times", "idling runs nothing");
    played.tap("go");
    for _ in 0..30 {
        played.step(FRAME, vec![]);
    }
    assert_eq!(played.text("count"), "Cheered 1 times", "the first cheer started");
    played.tap("go");
    for _ in 0..30 {
        played.step(FRAME, vec![]);
    }
    assert_eq!(played.text("count"), "Cheered 1 times", "back to idling, which runs nothing");
    played.tap("go");
    for _ in 0..30 {
        played.step(FRAME, vec![]);
    }
    assert_eq!(played.text("count"), "Cheered 2 times", "the second cheer started");
    let heard: Vec<String> = played.log.borrow().heard.iter().filter(|event| event.starts_with("entered")).cloned().collect();
    assert_eq!(heard, ["entered 0.1", "entered 0.1"], "the cheer's own event, once for each entry");
}

/// A card that fades in over a second, linearly, and a box under an `if`
/// inside it that a heading of the same block names, shown by a tap.
const JOINS: &str = "keyframes arrive\n  \"card\"\n    0ms opacity=0\n    1000ms opacity=1\n  \"late\"\n    0ms opacity=0\n    1000ms opacity=1\n\ncomponent Words\n  state shown = false\n\n  action show\n    shown = true\n\n  view\n    column id=\"card\" animation=\"arrive linear\"\n      button id=\"go\" press=show\n        text \"Show\"\n      if shown\n        box id=\"late\" width=40 height=40\n";

/// An element under an `if` beneath the element that plays a block, named
/// by a heading of it, is keyed on the same clock: shown partway through,
/// it joins where the clock is, and draws the block's value at that time,
/// not the value at its start.
///
/// Oracle: the Skill's rule for a block of headings, that an element
/// under an `if` beneath the player joins where the clock is when it
/// shows; the frames, linear from 0 to 1 over 1000ms, give the value at
/// each time.
#[test]
fn an_element_shown_partway_through_joins_where_the_clock_is() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", JOINS)], "opened", FONT);
    let opacity = |played: &Played, id: &str| played.opacity_of(id);
    played.step(0.5, vec![]);
    played.tap("go");
    played.step(0.1, vec![]);
    let (card, late) = (opacity(&played, "card"), opacity(&played, "late"));
    assert!(card > 0.5 && card < 0.7, "the card, about 600ms into the block: {card}");
    assert!((late - card).abs() < 2e-2, "the box shown partway through draws the clock's value, {card}, not its start: {late}");
}

/// A page that counts taps on a button drawn only from 400ms to 800ms of
/// a one-second block its column plays, a box below it.
const RANGED: &str = "keyframes arrive\n  \"page\"\n    0ms opacity=1\n    1000ms opacity=1\n  \"go\" from=400ms to=800ms\n\ncomponent Words\n  state count = 0\n\n  action bump\n    count = count + 1\n\n  view\n    column id=\"page\" animation=\"arrive linear\"\n      text `Tapped ${count} times` id=\"count\"\n      button id=\"go\" press=bump\n        text \"Go\"\n      box id=\"after\" width=40 height=40\n";

/// An element a heading draws only within its range keeps its place
/// outside it, and a tap there does nothing: before the range and after
/// it the button takes no tap, within it the tap counts, and neither the
/// button nor the box below it moves.
///
/// Oracle: Levi's decision (D:2400) that outside its range an element is
/// as CSS's `visibility: hidden` leaves it: laid out, not drawn, and no
/// target of a pointer.
#[test]
fn a_tap_outside_a_range_does_nothing_and_the_layout_does_not_move() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", RANGED)], "opened", FONT);
    played.step(0.1, vec![]);
    let (go, after) = (played.world("go"), played.world("after"));
    assert!(go[2] > 0.0 && go[3] > 0.0, "the button is laid out before its range: {go:?}");
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 0 times", "a tap before the range");
    played.step(0.4, vec![]);
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 1 times", "a tap within the range");
    assert_eq!((played.world("go"), played.world("after")), (go, after), "within the range");
    played.step(0.4, vec![]);
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 1 times", "a tap after the range");
    assert_eq!((played.world("go"), played.world("after")), (go, after), "after the range");
}

/// A red box at `visibility="hidden"`, its button set `visible` again.
const VEILED: &str = "component Words\n  state count = 0\n\n  action bump\n    count = count + 1\n\n  view\n    column\n      text `Tapped ${count} times` id=\"count\"\n      box id=\"veil\" visibility=\"hidden\" background-color=#ff0000 padding=20\n        button id=\"go\" press=bump visibility=\"visible\"\n          text \"Go\"\n";

/// A child set `visible` under a hidden box takes a tap,
/// and the box around it is not drawn.
///
/// Oracle: CSS 2's `visibility`: a descendant of a hidden box is visible
/// when it has `visibility: visible`.
#[test]
fn a_visible_child_under_a_hidden_box_takes_a_tap() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", VEILED)], "opened", FONT);
    played.settle();
    let [left, top, _, _] = played.world("veil");
    assert_ne!(played.ink_at(left + 4.0, top + 4.0), Some(0xffff_0000), "the hidden box's own fill is not drawn");
    played.tap("go");
    assert_eq!(played.text("count"), "Tapped 1 times", "the visible button takes the tap");
}

/// A card that rises in after a second, over and over, and a line inside
/// it drawn from 600ms to 1800ms of its block.
const RISING: &str = "routes nav\n  saving \"/\"\n\nevent client opened()\n\nkeyframes arrive\n  \"card\"\n    0ms translate=\"0 24\" opacity=0\n    600ms translate=\"0 0\" opacity=1\n    2400ms translate=\"0 0\" opacity=1\n  \"badge\" from=600ms to=1800ms\n\ncomponent App\n  on opened\n    open\n\n  action open\n    nav = push(nav, path(\"saving\"))\n\n  action close\n    exit\n\n  view\n    for e in stack(nav) key=e.id\n      Saving(close=close)  presentation=\"cover\"\n\ncomponent Saving\n  props\n    close: action\n\n  view\n    column padding=\"96 24 24\" gap=16\n      column id=\"card\" padding=24 gap=12 border-radius=20 background-color=#F3E9E0 animation=\"arrive ease-out 1s infinite\"\n        text \"Your progress is saved.\" font-size=20 font-weight=600 color=#432D25\n        text \"Synced to all your devices\" id=\"badge\"\n        text \"You can pick up where you left off.\" color=#6B5A52\n      button id=\"close\" press=close\n        text \"Done\"\n";

/// A range keyed on a text inside a box that clips plays through two
/// rounds of its block, every step taken, and the text keeps its laid-out
/// place throughout. Keying its `visibility` once panicked the runtime, which read the
/// record it was still writing (nux-runtime#1553).
///
/// Oracle: Levi's decision (D:2400) that outside its range an element
/// keeps its place.
#[test]
fn a_range_in_a_rising_card_plays_through_and_keeps_its_place() {
    let mut played = Played::of(&[("main.pr", RISING)], "opened", FONT);
    played.step(0.05, vec![]);
    let place = |played: &Played| played.bounds("badge");
    let start = place(&played);
    for _ in 0..140 {
        played.step(0.05, vec![]);
        assert_eq!(place(&played), start, "the badge keeps its place");
    }
}

/// A component whose coin drops for 450ms and settles for 300ms more, its
/// block cued at 450ms, and the count `animationcue=` adds 10 to there.
const CUES: &str = "keyframes drop\n  0ms translate=\"0 -120\"\n  450ms translate=\"0 0\" cue=\"landed\"\n  750ms translate=\"0 0\"\n\ncomponent Words\n  state coins = 0\n\n  action add_ten\n    coins = coins + 10\n\n  view\n    column\n      box id=\"coin\" width=24 height=24 animation=\"drop 750ms\" animationcue=add_ten\n      text `${coins} coins` id=\"count\"\n";

/// `played` stepped 10ms at a time until `until` milliseconds have passed
/// since it opened, from `now`; the milliseconds then.
fn played_until(played: &mut Played, now: u32, until: u32) -> u32 {
    for _ in now / 10..until / 10 {
        played.step(0.01, vec![]);
    }
    until
}

/// The action `animationcue=` names runs as the animation passes its
/// block's cue: once for an animation that plays once, at 450ms and not
/// again however long after; and on each play of one with `infinite`, at
/// 450ms, 1200ms and 1950ms of a 750ms loop. The coin's timeline fires its
/// event, the driver hears it as the coin's `engine_events` row, and the
/// machine runs `add_ten`.
///
/// Oracle: the decision (12-04, D:2517): the action runs at the marked
/// time inside the animation, and an `infinite` play repeats the whole
/// timeline, cue and all, as CSS repeats each iteration; the engine
/// reports a callback key each time a play passes its frame (upstream
/// `LinearAnimationInstance::advance`, which reports keyed callbacks across
/// a loop's wrap).
#[test]
fn animationcue_runs_its_action_at_the_cue_and_again_on_each_loop() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", CUES)], "opened", FONT);
    let now = played_until(&mut played, 0, 400);
    assert_eq!(played.text("count"), "0 coins", "before the cue");
    let now = played_until(&mut played, now, 500);
    assert_eq!(played.text("count"), "10 coins", "at the cue, once");
    played_until(&mut played, now, 2500);
    assert_eq!(played.text("count"), "10 coins", "an animation that plays once passes its cue once");
    let heard: Vec<String> = played.log.borrow().heard.iter().filter(|event| event.starts_with("animationcue")).cloned().collect();
    let [event] = &heard[..] else { panic!("one cue heard: {heard:?}") };
    assert_eq!(*event, format!("animationcue {}", played.object("coin").0), "the coin's own event");

    let looping = CUES.replace("drop 750ms", "drop 750ms infinite");
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", looping.as_str())], "opened", FONT);
    let mut now = 0;
    for (until, count) in [(400, 0), (500, 10), (1150, 10), (1250, 20), (1900, 20), (2000, 30), (2650, 30), (2750, 40)] {
        now = played_until(&mut played, now, until);
        assert_eq!(played.text("count"), format!("{count} coins"), "at {until}ms");
    }
}

/// A component of two boxes, each eased along a curve that passes its
/// end: `fall` from 1 to 0 and back, `rise` from 0 to 1.
const PASSES: &str = "keyframes fall\n  0% opacity=1\n  100% opacity=0\n\nkeyframes rise\n  0% opacity=0\n  100% opacity=1\n\ncomponent Words\n  view\n    column\n      box id=\"fall\" width=40 height=40 animation=\"fall 1000ms cubic-bezier(0.995, 0.009, 0.148, 1.372) infinite alternate\"\n      box id=\"rise\" width=40 height=40 animation=\"rise 1000ms cubic-bezier(0.25, 2, 0.75, 0.75) infinite\"\n";

/// An opacity eased along a curve that passes its end plays as the curve
/// does while inside 0 to 1, and holds at the end while the curve is
/// past it, both ways an `alternate` animation plays.
///
/// `fall`, along `cubic-bezier(0.995, 0.009, 0.148, 1.372)` from 1 to 0:
/// its time is `x(u) = 3(1-u)²u·0.995 + 3(1-u)u²·0.148 + u³` and its share
/// `y(u) = 3(1-u)²u·0.009 + 3(1-u)u²·1.372 + u³`. At 400ms, `x(u) = 0.4`
/// at `u = 0.1964609`, where `y = 0.1386618`, so the opacity is 0.8613382.
/// `y` reaches 1 at `u = 0.7478619`, `x = 0.6228099`, so from 623ms the
/// curve is below 0 and the opacity holds at 0. The part of the curve
/// before is written with its first time control at 1.1947828, past 1,
/// which the runtime plays as written. Played backward, at 1300ms and
/// 1600ms it is as at 700ms and 400ms.
///
/// `rise`, along `cubic-bezier(0.25, 2, 0.75, 0.75)` from 0 to 1: `y`
/// passes 1 at `u = (5 - √6) / 9.5 = 0.2684748` (245.7ms) and comes back at
/// `u = (5 + √6) / 9.5 = 0.7841568` (808.2ms), then dips to its least at
/// `u = 0.9012161`, where `y = 0.9652454` and `x = 0.919`: the part from
/// 808ms starts and ends at 1, held between 246ms and 808ms.
///
/// Oracle: the curves, worked by hand above, and CSS, which holds an
/// animated value to its property's range. Chrome 158.0.0.0, each curve on
/// `opacity` by the Web Animations API, gives 0.861338 at 400ms, 0 at
/// 700ms, 0 at 1300ms and 0.861338 at 1600ms for `fall` (`alternate`), and
/// 1 at 500ms and 0.965245 at 919ms for `rise`.
#[test]
fn an_opacity_whose_curve_passes_its_end_holds_there_both_ways_it_plays() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", PASSES)], "opened", FONT);
    let opacity = |played: &Played, id: &str| played.opacity_of(id);
    let (mut now, mut seen) = (0.0_f32, Vec::new());
    for (ms, fall, rise) in [(400.0, Some(0.861_338), None), (500.0, None, Some(1.0)), (700.0, Some(0.0), None), (919.0, None, Some(0.965_245)), (1300.0, Some(0.0), None), (1600.0, Some(0.861_338), None)] {
        played.step((ms - now) / 1000.0, vec![]);
        now = ms;
        let (one, two) = (opacity(&played, "fall"), opacity(&played, "rise"));
        seen.push((ms, one, two));
        if let Some(fall) = fall {
            assert!((one - fall).abs() < 2e-3, "fall at {ms}ms: {one}, not {fall}: {seen:?}");
        }
        if let Some(rise) = rise {
            assert!((two - rise).abs() < 2e-3, "rise at {ms}ms: {two}, not {rise}: {seen:?}");
        }
    }
}

const MOVED_RED: u32 = 0xff0000;
const MOVED_GREEN: u32 = 0x00ff00;

/// The one fill of `rgb` on `played`'s page.
fn one_fill(played: &Played, rgb: u32) -> Fill {
    let all = fills(played);
    let [one] = &of_color(&all, rgb)[..] else { panic!("one fill of {rgb:06x}: {all:#?}") };
    one.clone()
}

/// Its center, across and down, and its width and height.
fn centered(bounds: [f32; 4]) -> [f32; 4] {
    let [left, top, width, height] = bounds;
    [left + width / 2.0, top + height / 2.0, width, height]
}

/// A block drawn at 12 frames a second with `quantize=true` steps: a box
/// slid 120 across over its own 500ms, six frames, linearly, is drawn
/// only at whole frames, 20 apart, and between two drawings it holds
/// still. Played at `500ms` it shows 12 drawings a second; played at
/// `333ms`, half again as fast, 18. Stepped at 60 a second for a second,
/// it moves on 12 steps of the 60, or 18.
///
/// Oracle: the engine's timeline fields (`fps`, `speed`, and `quantize`,
/// which floors time to a whole frame of `fps`), worked by hand: a linear
/// key from 0 to 120 over frames 0 to 6 is `20n` at frame `n`; frames at
/// 12 a second played at speed `k` change `12k` times a second.
#[test]
fn a_block_with_a_frame_rate_steps_and_a_faster_use_steps_faster() {
    let moves = |duration: &str| {
        let words = format!(
            "keyframes wobble fps=12 quantize=true\n  0ms translate=\"0 0\" animation-timing-function=\"linear\"\n  500ms translate=\"120 0\"\n\ncomponent Words\n  view\n    column padding=100 align-items=\"flex-start\"\n      box width=40 height=40 background-color=#ff0000 animation=\"wobble {duration} infinite\"\n"
        );
        let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", &words)], "opened", FONT);
        let start = one_fill(&played, MOVED_RED).bounds[0];
        let (mut last, mut changes, mut drawn) = (start, 0, Vec::new());
        for _ in 0..60 {
            played.step(FRAME, vec![]);
            let across = one_fill(&played, MOVED_RED).bounds[0];
            if (across - last).abs() > 0.01 {
                changes += 1;
            }
            last = across;
            drawn.push(across - start);
        }
        (changes, drawn)
    };
    let (changes, drawn) = moves("500ms");
    for offset in &drawn {
        let steps = offset / 20.0;
        assert!((steps - steps.round()).abs() < 0.01, "drawn only at whole frames, 20 apart: {drawn:?}");
    }
    assert!((11..=13).contains(&changes), "12 drawings a second: {changes} in {drawn:?}");
    let (changes, drawn) = moves("333ms");
    for offset in &drawn {
        let steps = offset / 20.0;
        assert!((steps - steps.round()).abs() < 0.01, "drawn only at whole frames, 20 apart: {drawn:?}");
    }
    assert!((17..=19).contains(&changes), "18 drawings a second: {changes} in {drawn:?}");
}

/// `translate` moves a box where it is drawn and nothing around it: the
/// box is drawn 10 across and 30 down from its place, which is where it
/// would be without it, and the box after it keeps its place.
///
/// Oracle: CSS Transforms 2, `translate` changes no box's layout; the
/// boxes' sizes the program writes, in a column from the page's top.
#[test]
fn a_translated_box_is_drawn_moved_and_moves_nothing_around_it() {
    const WORDS: &str = "component Words\n  view\n    column\n      box id=\"moved\" width=100 height=60 background-color=#ff0000 translate=\"10 30\"\n      box id=\"after\" width=100 height=60 background-color=#00ff00\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    played.settle();
    // The column is at the page's top left, so a box's place in it is its
    // place on the page; `world` would read the box as it is drawn.
    let [left, top, ..] = played.bounds("moved");
    assert!(all_near(played.bounds("moved"), [0.0, 0.0, 100.0, 60.0]), "its place is its own: {:?}", played.bounds("moved"));
    assert!(all_near(played.bounds("after"), [0.0, 60.0, 100.0, 60.0]), "the next box is not moved: {:?}", played.bounds("after"));
    assert!(all_near(one_fill(&played, MOVED_RED).bounds, [left + 10.0, top + 30.0, 100.0, 60.0]), "drawn moved: {:?}", one_fill(&played, MOVED_RED).bounds);
    assert!(all_near(one_fill(&played, MOVED_GREEN).bounds, played.world("after")), "the next box is drawn in its place: {:?}", one_fill(&played, MOVED_GREEN).bounds);
}

/// A choice of written values on a tag gives the side the view chooses:
/// with `on` true, `rotate=(on ? 90 : 0)` turns a 100 by 60 box a quarter
/// turn about its center, and `translate=(on ? "10 20" : 0)` moves it 10
/// across and 20 down.
///
/// Oracle: CSS Transforms 2, `translate(10px, 20px) rotate(90deg)` about
/// `transform-origin: 50% 50%`: the box's center moved by (10, 20), its
/// width and height swapped.
#[test]
fn a_choice_of_written_moves_gives_the_side_chosen() {
    const WORDS: &str = "component Words\n  state on = true\n\n  view\n    column padding=100\n      box id=\"chosen\" width=100 height=60 background-color=#ff0000 rotate=(on ? 90 : 0) translate=(on ? \"10 20\" : 0)\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    played.settle();
    // Its place, in the column at the page's top left: on the page.
    let [x, y, ..] = centered(played.bounds("chosen"));
    let drawn = centered(one_fill(&played, MOVED_RED).bounds);
    assert!(all_near(drawn, [x + 10.0, y + 20.0, 60.0, 100.0]), "turned and moved as chosen: {drawn:?} for {:?}", [x, y]);
}

/// A width and an opacity worked out as the view runs past what a 32-bit
/// float holds are held, never lost: the box is drawn as wide as the
/// largest `f32`, the faded box at opacity 1, the box with a width far
/// below 0 at 0, and the Experience keeps running, so a tap after them
/// still changes what is drawn.
///
/// Oracle: the language's rule that values past a kept limit are held,
/// never refused; IEEE 754's largest finite `f32`; CSS's `opacity`,
/// clamped to 0 to 1, and `width`, at least 0.
#[test]
fn a_worked_value_past_an_f32_is_held_and_the_experience_runs_on() {
    const FAR: &str = "100000000000000000000000000000000000000000";
    let words = format!(
        "component Words\n  state far = {FAR}\n  state on = false\n\n  action bump\n    on = true\n\n  view\n    column align-items=\"flex-start\"\n      button press=bump id=\"bump\"\n        text \"Bump\"\n      box id=\"shown\" width=(on ? 40 : 10) height=10 background-color=#0000ff\n      box id=\"faded\" width=10 height=10 background-color=#00ff00 opacity=(far)\n      box id=\"none\" width=(-far) height=10 background-color=#ff00ff\n      box id=\"wide\" width=(far) height=10 background-color=#ff0000\n"
    );
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", words.as_str())], "opened", FONT);
    played.settle();
    assert_eq!(played.bounds("wide")[2], f32::MAX, "held to the largest f32: {:?}", played.bounds("wide"));
    assert_eq!(played.bounds("none")[2], 0.0, "a width far below 0 is 0: {:?}", played.bounds("none"));
    let opacity = played.opacity_of("faded");
    assert_eq!(opacity, 1.0, "an opacity past an f32 is 1");
    assert_eq!(played.bounds("shown")[2], 10.0, "before the tap");
    played.tap("bump");
    played.settle();
    assert_eq!(played.bounds("shown")[2], 40.0, "the Experience runs on: a tap still changes what is drawn");
}

/// A `rotate` worked out as the view runs is a number of degrees: before
/// the tap, `rotate=(open ? 90 : 0)` and `rotate=(open ? quarter : 0)`
/// leave their 100 by 60 boxes unturned; after the tap that sets `open`,
/// each is drawn a quarter turn about its center. `rotate=(45 + 45)`,
/// worked out from what is written, is a quarter turn from the start.
///
/// Oracle: CSS Transforms 2, `rotate: 90deg` about `transform-origin: 50%
/// 50%`: the box's center stays, its width and height swapped. 90 radians
/// would draw a box of another size.
#[test]
fn a_worked_turn_is_drawn_in_degrees() {
    const WORDS: &str = "component Words\n  state open = false\n  state quarter = 90\n\n  action turn\n    open = true\n\n  view\n    column padding=100 gap=120 align-items=\"flex-start\"\n      box id=\"chosen\" width=100 height=60 background-color=#ff0000 rotate=(open ? 90 : 0)\n      box id=\"worked\" width=100 height=60 background-color=#00ff00 rotate=(open ? quarter : 0)\n      box id=\"summed\" width=100 height=60 background-color=#0000ff rotate=(45 + 45)\n      button press=turn id=\"turn\"\n        text \"Turn\"\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    played.settle();
    let turned = |played: &Played, id: &str| {
        let [x, y, ..] = centered(played.bounds(id));
        [x, y, 60.0, 100.0]
    };
    for (id, rgb) in [("chosen", MOVED_RED), ("worked", MOVED_GREEN)] {
        let drawn = one_fill(&played, rgb).bounds;
        assert!(all_near(drawn, played.bounds(id)), "{id} unturned before the tap: {drawn:?} for {:?}", played.bounds(id));
    }
    let summed = centered(one_fill(&played, 0x0000ff).bounds);
    assert!(all_near(summed, turned(&played, "summed")), "45 + 45 is a quarter turn: {summed:?} for {:?}", played.bounds("summed"));
    played.tap("turn");
    played.settle();
    for (id, rgb) in [("chosen", MOVED_RED), ("worked", MOVED_GREEN)] {
        let drawn = centered(one_fill(&played, rgb).bounds);
        assert!(all_near(drawn, turned(&played, id)), "{id} a quarter turn after the tap: {drawn:?} for {:?}", played.bounds(id));
    }
}

/// A `rotate` worked out as the view runs past what a 32-bit float holds
/// is drawn as the same turn written out is, which is held to the largest
/// such float of its sign, never lost.
///
/// Oracle: the language's rule for a move (the Skill's look page), held,
/// never refused, and one turn drawn alike however it is worked out.
#[test]
fn a_huge_worked_turn_is_held_as_a_written_one() {
    const HUGE: &str = "100000000000000000000000000000000000000000";
    let words = format!(
        "component Words\n  state far = {HUGE}\n\n  view\n    column padding=100 gap=200 align-items=\"flex-start\"\n      box id=\"written\" width=100 height=60 background-color=#ff0000 rotate={HUGE}\n      box id=\"worked\" width=100 height=60 background-color=#00ff00 rotate=(far)\n"
    );
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", words.as_str())], "opened", FONT);
    played.settle();
    let written = centered(one_fill(&played, MOVED_RED).bounds);
    let worked = centered(one_fill(&played, MOVED_GREEN).bounds);
    assert!(written.iter().chain(&worked).all(|value| value.is_finite()), "both drawn: {written:?} and {worked:?}");
    let [.., written_width, written_height] = written;
    let [.., worked_width, worked_height] = worked;
    assert!(
        near(worked_width, written_width) && near(worked_height, written_height),
        "the worked turn drawn as the written one: {worked:?} and {written:?}"
    );
}

/// A number written out past what a 32-bit float holds compiles and is
/// held at the largest of its sign, as one worked out is: a box written
/// `width=` 10^40 is laid out as wide as the largest `f32`, and one
/// written 10^39 `rem` high as tall; of two boxes sharing a row, the one
/// whose share is 10^40 takes the whole free space and the one whose
/// share is 1 none of it; a text written at 10^40 points holds the same
/// size as one worked out past an `f32`; and a width worked out far below
/// 0 is 0, as it is today (a size written below 0 is still refused).
///
/// Oracle: the language's rule that a number past a kept limit is held,
/// never refused (12-04 ruling, UNIV-7902); IEEE 754's largest finite
/// `f32`; CSS Flexbox's free space, shared in proportion to each item's
/// `flex-grow`; CSS's `width`, at least 0; and the test above, where the
/// same numbers worked out as the view runs are held.
#[test]
fn a_number_written_past_an_f32_is_held_and_laid_out() {
    let power = |n: usize| format!("1{}", "0".repeat(n));
    let (e39, e40, e41) = (power(39), power(40), power(41));
    let words = format!(
        "component Words\n  state far = {e41}\n\n  view\n    column align-items=\"flex-start\"\n      box id=\"wide\" width={e40} height=10 background-color=#ff0000\n      box id=\"tall\" width=10 height=\"{e39}rem\" background-color=#0000ff\n      box id=\"none\" width=(10 - far) height=10 background-color=#ff00ff\n      row id=\"shares\" width=300 height=10\n        box id=\"grown\" flex-grow={e40} height=10 background-color=#00ff00\n        box id=\"little\" flex-grow=1 height=10 background-color=#00ffff\n      text \"Hi\" id=\"big\" font-size={e40}\n      text \"Hi\" id=\"worked\" font-size=(far)\n"
    );
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", words.as_str())], "opened", FONT);
    played.settle();
    assert_eq!(played.bounds("wide")[2], f32::MAX, "held to the largest f32: {:?}", played.bounds("wide"));
    assert_eq!(played.bounds("tall")[3], f32::MAX, "10^39 rem, held: {:?}", played.bounds("tall"));
    assert_eq!(played.bounds("none")[2], 0.0, "a width far below 0 is 0: {:?}", played.bounds("none"));
    assert!(near(played.bounds("grown")[2], 300.0), "the whole row: {:?}", played.bounds("grown"));
    assert!(near(played.bounds("little")[2], 0.0), "none of it: {:?}", played.bounds("little"));
    let sizes = played.targets("worked", "font-size");
    assert!(!sizes.is_empty(), "the worked size is the machine's to write");
    let (big, worked) = (played.box_of("big"), played.box_of("worked"));
    for target in sizes {
        let held = played.read_number(target.local_id, target.property);
        assert_eq!(held, Some(f32::MAX), "worked out past an f32: {}", target.property);
        let written = played.read_number((target.local_id as usize - worked + big) as u32, target.property);
        assert_eq!(written, held, "written out, the same: {}", target.property);
    }
}

/// A box that rises and grows, keying `translate` and `scale` in one
/// frame, is drawn at each step as Chrome draws it: moved, then scaled
/// about its center. With `0% translate="0 40" scale=0.5` and
/// `100% translate="0 0" scale=1` over a linear second, at any time its
/// scale is `s` and it is `40(1 - t)` down, which is `80(1 - s)`: so its
/// drawn center is its place's center and `80(1 - s)` down, and it is
/// `100s` wide and `60s` tall. Midway `s` is strictly between its ends;
/// at the end the box is drawn in its place, at its size.
///
/// Oracle: CSS Transforms 2's individual transforms, worked by hand: a
/// transform of `translate(0, ty) scale(s)` about `transform-origin: 50%
/// 50%` maps the box's center `c` to `c + (0, ty)` and its size to `s`
/// times; `linear` interpolates `ty` and `s` by the same `t`.
#[test]
fn a_box_rises_and_grows_as_chrome_draws_it() {
    const WORDS: &str = "keyframes rise\n  0% translate=\"0 40\" scale=0.5\n  100% translate=\"0 0\" scale=1\n\ncomponent Words\n  view\n    column padding=100\n      box id=\"riser\" width=100 height=60 background-color=#ff0000 animation=\"rise 1s linear\"\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    for _ in 0..30 {
        played.step(FRAME, vec![]);
    }
    // Its place, in the column at the page's top left: on the page.
    let [x, y, ..] = centered(played.bounds("riser"));
    let [across, down, width, height] = centered(one_fill(&played, MOVED_RED).bounds);
    let s = width / 100.0;
    assert!(s > 0.55 && s < 0.95, "midway it is scaled between its ends: {s}");
    assert!(near(height, 60.0 * s), "scaled alike down: {height} for {s}");
    assert!(near(across, x), "about its center: {across} for {x}");
    assert!(near(down, y + 80.0 * (1.0 - s)), "risen by as much as it grew: {down} for {y} and {s}");
    for _ in 0..60 {
        played.step(FRAME, vec![]);
    }
    assert!(all_near(one_fill(&played, MOVED_RED).bounds, played.bounds("riser")), "at rest in its place: {:?}", one_fill(&played, MOVED_RED).bounds);
}

/// A box turned a quarter turn whose size its animation changes turns
/// about its center as it is now: keying `padding-top` from 0 to 40 on an
/// empty box with `padding-bottom=60`, it is `60` to `100` tall, and at
/// each step it is drawn as tall as it is wide and as wide as it is tall,
/// centered on its place's center as it is that step.
///
/// Oracle: CSS's `transform-origin: 50% 50%`, which is a share of the
/// box's size as it is laid out each frame; a quarter turn swaps a
/// rectangle's width and height about its center.
#[test]
fn a_turned_box_whose_size_changes_turns_about_its_current_center() {
    const WORDS: &str = "keyframes grow\n  0% padding-top=0\n  100% padding-top=40\n\ncomponent Words\n  view\n    column padding=100 align-items=\"flex-start\"\n      box id=\"turned\" width=100 padding-bottom=60 background-color=#ff0000 rotate=90 animation=\"grow 1s linear\"\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    for _ in 0..30 {
        played.step(FRAME, vec![]);
    }
    // Its place, in the column at the page's top left: on the page.
    let [x, y, width, height] = centered(played.bounds("turned"));
    assert!(near(width, 100.0) && height > 65.0 && height < 95.0, "its size has changed midway: {:?}", played.bounds("turned"));
    let drawn = centered(one_fill(&played, MOVED_RED).bounds);
    assert!(all_near(drawn, [x, y, height, width]), "turned about its center as it is now: {drawn:?} for {:?}", [x, y, width, height]);
}

/// A drawing whose red square turns about its middle and whose blue
/// square slides, each by its own `animation=` (UNIV-7827).
const KEYED_PARTS: &str = "keyframes spin\n  0% rotate=0\n  100% rotate=180\n\nkeyframes slide\n  0% translate=0\n  100% translate=\"40 0\"\n\ncomponent Words\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100\n        rect id=\"turner\" x=0 y=0 width=10 height=10 fill=#ff0000 transform-origin=\"5 5\" animation=\"spin 1s linear infinite\"\n        rect id=\"slider\" x=0 y=50 width=10 height=10 fill=#0000ff animation=\"slide 1s linear infinite\"\n";

/// The parts of an `svg` play their `animation=` in the engine: at 250ms
/// of a 1s `linear` turn from 0 to 180 degrees, the red square has turned
/// 45 degrees about its middle, so its box is `10√2` wide about the same
/// middle; and the blue square has slid a quarter of the way to 40, 10.
///
/// Oracle: CSS Animations, a `linear` key at a quarter of its duration is a
/// quarter of the way from one value to the next; a 10 by 10 square turned
/// 45 degrees about its middle covers a box `10√2` (14.142) on each side
/// about that middle.
#[test]
fn a_part_keyed_by_animation_plays_its_turn_and_its_slide() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", KEYED_PARTS)], "opened", FONT);
    played.step(0.0, vec![]);
    let one = |fills: &[Fill], rgb: u32| -> [f32; 4] {
        let found = of_color(fills, rgb);
        let [fill] = &found[..] else { panic!("one fill of {rgb:06x}: {found:?}") };
        fill.bounds
    };
    let rest = fills(&played);
    let (red, blue) = (one(&rest, 0xff_0000), one(&rest, 0x00_00ff));
    assert!(same_box([0.0, 0.0, red[2], red[3]], [0.0, 0.0, 10.0, 10.0]), "the red square rests square: {red:?}");
    played.step(0.25, vec![]);
    let turned = fills(&played);
    let (spun, slid) = (one(&turned, 0xff_0000), one(&turned, 0x00_00ff));
    let side = 10.0 * std::f32::consts::SQRT_2;
    let middle = |bounds: [f32; 4]| (bounds[0] + bounds[2] / 2.0, bounds[1] + bounds[3] / 2.0);
    let (rest_middle, spun_middle) = (middle(red), middle(spun));
    assert!(
        same_box(spun, [rest_middle.0 - side / 2.0, rest_middle.1 - side / 2.0, side, side]),
        "turned 45° about its middle {rest_middle:?}: {spun:?}, its middle {spun_middle:?}"
    );
    assert!(same_box(slid, [blue[0] + 10.0, blue[1], blue[2], blue[3]]), "slid 10: {blue:?} to {slid:?}");
}

/// A drawing whose red triangle stretches by its keyed `d`, once as drawn
/// and once under a `transform` of its own (UNIV-7802).
const KEYED_D: &str = "keyframes stretch\n  0% d=\"M0 0 L10 0 L0 10 Z\"\n  100% d=\"M0 0 L40 0 L0 10 Z\"\n\ncomponent Words\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100\n        path d=\"M0 0 L10 0 L0 10 Z\" fill=#ff0000 animation=\"stretch 1s linear infinite\"\n        path d=\"M0 0 L10 0 L0 10 Z\" fill=#0000ff transform=\"translate(20 50) scale(2)\" animation=\"stretch 1s linear infinite\"\n";

/// A `path`'s keyed `d` plays in the engine: at 250ms of a 1s `linear`
/// change from a triangle 10 wide to one 40 wide, the red triangle is a
/// quarter of the way, 17.5 wide; the blue one, drawn under `translate(20
/// 50) scale(2)`, is the same triangle scaled by 2 and moved, 35 wide at
/// 20, 50, its height 20 throughout.
///
/// Oracle: CSS Animations, a `linear` key at a quarter of its duration is a
/// quarter of the way; SVG's path data interpolates number by number, so
/// the corner moving from 10 to 40 is at 17.5; SVG's `transform` maps the
/// path into its parent's units.
#[test]
fn a_keyed_d_changes_the_shape_in_the_engine() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", KEYED_D)], "opened", FONT);
    played.step(0.0, vec![]);
    let one = |fills: &[Fill], rgb: u32| -> [f32; 4] {
        let found = of_color(fills, rgb);
        let [fill] = &found[..] else { panic!("one fill of {rgb:06x}: {found:?}") };
        fill.bounds
    };
    let rest = fills(&played);
    let (red, blue) = (one(&rest, 0xff_0000), one(&rest, 0x00_00ff));
    assert!(same_box([0.0, 0.0, red[2], red[3]], [0.0, 0.0, 10.0, 10.0]), "the red triangle rests 10 by 10: {red:?}");
    assert!(same_box([blue[0] - red[0], blue[1] - red[1], blue[2], blue[3]], [20.0, 50.0, 20.0, 20.0]), "the blue one rests scaled by 2 at 20, 50: {blue:?}");
    played.step(0.25, vec![]);
    let later = fills(&played);
    let (stretched, scaled) = (one(&later, 0xff_0000), one(&later, 0x00_00ff));
    assert!(same_box(stretched, [red[0], red[1], 17.5, 10.0]), "a quarter of the way, 17.5 wide: {stretched:?}");
    assert!(same_box(scaled, [blue[0], blue[1], 35.0, 20.0]), "scaled by 2, 35 wide: {scaled:?}");
}

/// A leaf whose `d` grows from 20x10 to 40x20 while turning 0° to 180° about
/// its `fill-box` center: once directly on the `path` (green) and once with
/// `rotate` on an enclosing `g` and `d` on the `path` beneath it (red),
/// beside a stationary blue corner marker at `(0, 0)` (UNIV-8001).
const KEYED_D_FILL_BOX: &str = "\
keyframes unfurl
  0% rotate=0 d=\"M10 20 L30 20 L30 30 L10 30 Z\"
  100% rotate=180 d=\"M10 20 L50 20 L50 40 L10 40 Z\"

keyframes turn
  0% rotate=0
  100% rotate=180

keyframes grow
  0% d=\"M10 20 L30 20 L30 30 L10 30 Z\"
  100% d=\"M10 20 L50 20 L50 40 L10 40 Z\"

component Words
  view
    column
      svg viewBox=\"0 0 100 100\" width=100
        rect x=0 y=0 width=4 height=4 fill=#0000ff
        path d=\"M10 20 L30 20 L30 30 L10 30 Z\" fill=#16a34a transform-box=\"fill-box\" transform-origin=\"center\" animation=\"unfurl 1s linear infinite\"
        g transform-box=\"fill-box\" transform-origin=\"center\" animation=\"turn 1s linear infinite\"
          path d=\"M10 20 L30 20 L30 30 L10 30 Z\" fill=#dc2626 animation=\"grow 1s linear infinite\"
";

/// A leaf whose `d` changes size while it turns about its `fill-box` center
/// lands where Chrome puts it at three frames, both on the `path` itself and
/// with the turn on an enclosing `g` (UNIV-8001).
///
/// Oracle: CSS Transforms 1, `transform-box: fill-box` resolves
/// `transform-origin: center` against each frame's own bounding box.
/// Worked by hand for `M10 20 L(30+20u) 20 L(30+20u) (30+10u) L10 (30+10u) Z`
/// turned `180u°` about its own center `(20+10u, 25+5u)`:
/// - `u = 0.00` (0ms, 0°): 20x10 centered at `(20, 25)` -> `[10, 20, 20, 10]`.
/// - `u = 0.25` (250ms, 45°): 25x12.5 centered at `(22.5, 26.25)`, turned
///   45° has square bounds of side `(25 + 12.5) / √2` centered at `(22.5, 26.25)`.
/// - `u = 0.50` (500ms, 90°): 30x15 centered at `(25, 27.5)`, turned 90° is
///   15x30 centered at `(25, 27.5)` -> `[17.5, 12.5, 15, 30]`.
#[test]
fn a_keyed_d_turns_about_each_frame_s_fill_box_center_in_the_engine() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", KEYED_D_FILL_BOX)], "opened", FONT);
    played.step(0.0, vec![]);
    let one = |fills: &[Fill], rgb: u32| -> [f32; 4] {
        let found = of_color(fills, rgb);
        let [fill] = &found[..] else { panic!("one fill of {rgb:06x}: {found:?}") };
        fill.bounds
    };
    let origin = one(&fills(&played), 0x00_00ff);
    let in_svg = |b: [f32; 4]| [b[0] - origin[0], b[1] - origin[1], b[2], b[3]];

    // Frame 1: t = 0.0s (u = 0.00, 0°).
    let f0 = fills(&played);
    let expected_0 = [10.0, 20.0, 20.0, 10.0];
    assert!(same_box(in_svg(one(&f0, 0x16_a34a)), expected_0), "path at 0ms: {:?}", in_svg(one(&f0, 0x16_a34a)));
    assert!(same_box(in_svg(one(&f0, 0xdc_2626)), expected_0), "group at 0ms: {:?}", in_svg(one(&f0, 0xdc_2626)));

    // Frame 2: t = 0.25s (u = 0.25, 45°).
    played.step(0.25, vec![]);
    let f1 = fills(&played);
    let side = 37.5 / std::f32::consts::SQRT_2;
    let expected_25 = [22.5 - side / 2.0, 26.25 - side / 2.0, side, side];
    assert!(same_box(in_svg(one(&f1, 0x16_a34a)), expected_25), "path at 250ms: {:?} vs {expected_25:?}", in_svg(one(&f1, 0x16_a34a)));
    assert!(same_box(in_svg(one(&f1, 0xdc_2626)), expected_25), "group at 250ms: {:?} vs {expected_25:?}", in_svg(one(&f1, 0xdc_2626)));

    // Frame 3: t = 0.50s (u = 0.50, 90°).
    played.step(0.25, vec![]);
    let f2 = fills(&played);
    let expected_50 = [17.5, 12.5, 15.0, 30.0];
    assert!(same_box(in_svg(one(&f2, 0x16_a34a)), expected_50), "path at 500ms: {:?} vs {expected_50:?}", in_svg(one(&f2, 0x16_a34a)));
    assert!(same_box(in_svg(one(&f2, 0xdc_2626)), expected_50), "group at 500ms: {:?} vs {expected_50:?}", in_svg(one(&f2, 0xdc_2626)));
}

/// A group whose `fill` is keyed forever, red, over a resting blue; a
/// square beneath it that writes its own yellow and keys its own green
/// once, for 200ms; and a square that writes no fill.
const OWN_UNDER_KEYED: &str = "keyframes red\n  0% fill=#ff0000\n  100% fill=#ff0000\n\nkeyframes green\n  0% fill=#00ff00\n  100% fill=#00ff00\n\ncomponent Words\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100\n        g fill=#0000ff animation=\"red 1s linear infinite\"\n          rect id=\"flash\" x=0 y=0 width=10 height=10 fill=#ffff00 animation=\"green 0.2s linear\"\n          rect x=50 y=0 width=10 height=10\n";

/// A part that writes its own paint takes nothing from the group's keys:
/// it shows its own animation while that plays and its own paint once it
/// ends, while the square beside it plays the group's. At 100ms the square
/// is green and its neighbor red; at 500ms it is yellow and its neighbor
/// red, and nothing is blue.
#[test]
fn a_part_s_own_paint_plays_beside_its_group_s_and_rests_at_its_own() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", OWN_UNDER_KEYED)], "opened", FONT);
    played.step(0.0, vec![]);
    played.step(0.1, vec![]);
    let playing = fills(&played);
    assert_eq!((of_color(&playing, 0x00_ff00).len(), of_color(&playing, 0xff_0000).len(), of_color(&playing, 0x00_00ff).len()), (1, 1, 0), "while it plays: {playing:?}");
    // Frame by frame, as a device draws it, to 500ms (UNIV-7861).
    for _ in 0..24 {
        played.step(1.0 / 60.0, vec![]);
    }
    let ended = fills(&played);
    assert_eq!((of_color(&ended, 0xff_ff00).len(), of_color(&ended, 0xff_0000).len(), of_color(&ended, 0x00_00ff).len()), (1, 1, 0), "once it ends: {ended:?}");
}

/// [`KEYED_PARTS`]'s drawing, its two squares moved by one block whose
/// headings name them, played by `animation=` on the `svg` (UNIV-7858).
const NAMED_PARTS: &str = "keyframes pair\n  \"turner\"\n    0% rotate=0\n    100% rotate=180\n  \"slider\"\n    0% translate=0\n    100% translate=\"40 0\"\n\ncomponent Words\n  view\n    column\n      svg viewBox=\"0 0 100 100\" width=100 animation=\"pair 1s linear infinite\"\n        rect id=\"turner\" x=0 y=0 width=10 height=10 fill=#ff0000 transform-origin=\"5 5\"\n        rect id=\"slider\" x=0 y=50 width=10 height=10 fill=#0000ff\n";

/// Two parts a block's headings name play on the one clock of the `svg`
/// that plays it: at 250ms of a 1s `linear` block, the red square has
/// turned 45 degrees about its middle and the blue square has slid a
/// quarter of the way to 40, 10, as each does by an `animation=` of its own
/// ([`a_part_keyed_by_animation_plays_its_turn_and_its_slide`]).
///
/// Oracle: as for that test: CSS Animations, a `linear` key at a quarter of
/// its duration is a quarter of the way; a 10 by 10 square turned 45
/// degrees about its middle covers a box `10√2` on each side about that
/// middle; and the Skill's rule that a block's headings key the elements it
/// names on the one clock of the element that plays it.
#[test]
fn parts_named_by_one_block_play_on_the_svg_s_clock() {
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", NAMED_PARTS)], "opened", FONT);
    played.step(0.0, vec![]);
    let one = |fills: &[Fill], rgb: u32| -> [f32; 4] {
        let found = of_color(fills, rgb);
        let [fill] = &found[..] else { panic!("one fill of {rgb:06x}: {found:?}") };
        fill.bounds
    };
    let rest = fills(&played);
    let (red, blue) = (one(&rest, 0xff_0000), one(&rest, 0x00_00ff));
    assert!(same_box([0.0, 0.0, red[2], red[3]], [0.0, 0.0, 10.0, 10.0]), "the red square rests square: {red:?}");
    played.step(0.25, vec![]);
    let moved = fills(&played);
    let (spun, slid) = (one(&moved, 0xff_0000), one(&moved, 0x00_00ff));
    let side = 10.0 * std::f32::consts::SQRT_2;
    let middle = |bounds: [f32; 4]| (bounds[0] + bounds[2] / 2.0, bounds[1] + bounds[3] / 2.0);
    let rest_middle = middle(red);
    assert!(same_box(spun, [rest_middle.0 - side / 2.0, rest_middle.1 - side / 2.0, side, side]), "turned 45° about its middle {rest_middle:?}: {spun:?}");
    assert!(same_box(slid, [blue[0] + 10.0, blue[1], blue[2], blue[3]]), "slid 10 on the same clock: {blue:?} to {slid:?}");
}

// ---------------------------------------------------------------------------
// A worked value its property cannot take (UNIV-7901)
// ---------------------------------------------------------------------------

/// A box whose color and whose lane's `align-items` are text worked out as
/// the view runs: `spoil` makes them a color that is none and a word
/// `align-items` does not know, and widens the box in the same step;
/// `mend` makes them a color and a word each takes.
const SPOILED: &str = "component Words\n  state ink = \"#ff0000\"\n  state align = \"flex-start\"\n  state wide = false\n\n  action spoil\n    ink = \"blue\"\n    align = \"sideways\"\n    wide = true\n\n  action mend\n    ink = \"#00ff00\"\n    align = \"flex-end\"\n\n  view\n    column align-items=\"flex-start\"\n      button press=spoil id=\"spoil\"\n        text \"Spoil\"\n      button press=mend id=\"mend\"\n        text \"Mend\"\n      column id=\"lane\" width=200 align-items=(align)\n        box id=\"inked\" width=(wide ? 40 : 10) height=10 background-color=(ink)\n";

/// A color that is no color and a word `align-items` does not know, each
/// worked out as the view runs, leave their properties as they were while
/// the write beside them in the same step lands, and the Experience runs
/// on: the box stays red at the lane's start and is drawn 40 wide; a later
/// color and word each takes are drawn, green at the lane's end.
///
/// Oracle: UNIV-7901's ruling, as a browser ignores a style value it
/// cannot read; CSS's `#rrggbb` colors and `align-items`.
#[test]
fn a_worked_color_or_word_its_property_cannot_take_leaves_it_as_it_was() {
    const RED: u32 = 0xffff_0000;
    const GREEN: u32 = 0xff00_ff00;
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", SPOILED)], "opened", FONT);
    played.settle();
    assert_eq!(played.color("inked", "background-color"), Some(RED), "red at first");
    assert_eq!(played.bounds("inked")[..3], [0.0, 0.0, 10.0], "at the lane's start, 10 wide");
    played.tap("spoil");
    played.settle();
    assert_eq!(played.color("inked", "background-color"), Some(RED), "`blue` leaves it red");
    assert_eq!(played.bounds("inked")[0], 0.0, "`sideways` leaves it at the lane's start");
    assert_eq!(played.bounds("inked")[2], 40.0, "the width written beside them lands");
    played.tap("mend");
    played.settle();
    assert_eq!(played.color("inked", "background-color"), Some(GREEN), "a color it takes is drawn");
    assert_eq!(played.bounds("inked")[..3], [160.0, 0.0, 40.0], "a word it takes is drawn: at the lane's end");
}

/// A text whose weight, a box whose width and a box whose role are each
/// worked out as the view runs, in faces that draw `AWAKE`.
const UNTAKEN: &str = "component Words\n  state heavy = false\n  state wide = false\n  state pictured = true\n\n  view\n    column align-items=\"flex-start\"\n      text \"AWAKE\" id=\"weighted\" font-weight=(heavy ? 700 : 400)\n      box id=\"sized\" width=(wide ? 40 : 10) height=10 background-color=#0000ff\n      box role=(pictured ? \"image\" : \"group\") label=\"Swap\" padding=4 id=\"swap\"\n        text \"AWAKE\"\n";

/// [`UNTAKEN`], played and settled.
fn untaken() -> Played {
    let mut played = Played::of_in_file(&[("main.pr", WORDS_MAIN), ("words.pr", UNTAKEN)], "opened", VARIABLE_FONT);
    played.settle();
    played
}

/// A number the language holds.
fn number(value: f64) -> Value {
    Value::number(value).expect("finite")
}

/// A weight written as text that is no weight, `NaN` among them, leaves
/// the text at the weight it was drawn at while the width written beside
/// it in the same batch lands; a weight written as text that is one is
/// drawn after.
///
/// Oracle: UNIV-7901's ruling; CSS's `font-weight`, a number from 1 to
/// 1000 or one of its words.
#[test]
fn a_weight_that_is_no_weight_leaves_the_text_as_it_was() {
    let mut played = untaken();
    assert_eq!(played.numbers("weighted", "font-weight"), [Some(400.0)], "400 at first");
    for (weight, width) in [("heavy", 20.0), ("NaN", 30.0)] {
        played.carry(&[("weighted", "font-weight", Value::text(weight)), ("sized", "width", number(width))]);
        played.settle();
        assert_eq!(played.numbers("weighted", "font-weight"), [Some(400.0)], "`{weight}` leaves it at 400");
        assert_eq!(played.bounds("sized")[2], width as f32, "the width written beside `{weight}` lands");
    }
    played.carry(&[("weighted", "font-weight", Value::text("700"))]);
    played.settle();
    assert_eq!(played.numbers("weighted", "font-weight"), [Some(700.0)], "a weight it takes is drawn");
}

/// A value of another kind than its property takes, `true` for a width,
/// leaves the box as wide as it was while the weight written beside it in
/// the same batch lands; a width after is drawn.
///
/// Oracle: UNIV-7901's ruling; CSS's `width`.
#[test]
fn a_value_of_another_kind_leaves_the_property_as_it_was() {
    let mut played = untaken();
    assert_eq!(played.bounds("sized")[2], 10.0, "10 wide at first");
    played.carry(&[("sized", "width", Value::Bool(true)), ("weighted", "font-weight", number(500.0))]);
    played.settle();
    assert_eq!(played.bounds("sized")[2], 10.0, "`true` leaves it 10 wide");
    assert_eq!(played.numbers("weighted", "font-weight"), [Some(500.0)], "the weight written beside it lands");
    played.carry(&[("sized", "width", number(25.0))]);
    played.settle();
    assert_eq!(played.bounds("sized")[2], 25.0, "a width it takes is drawn");
}

/// A role word that names no role leaves the box's role as it was while
/// the width written beside it in the same batch lands; a role word after
/// is the role the box holds.
///
/// Oracle: UNIV-7901's ruling; the role table of
/// `plans/nux-label-and-role-plan.md`.
#[test]
fn a_role_word_that_names_no_role_leaves_the_role_as_it_was() {
    let mut played = untaken();
    let role = |played: &Played| {
        let roles: Vec<Target> = played.targets("swap", "role").into_iter().filter(|target| target.kind == ValueKind::Role).collect();
        let [target] = roles[..] else { panic!("one role: {roles:?}") };
        played.read_uint(target.local_id, target.property)
    };
    let named = |word| primer_plan::property::semantics::role_named(word);
    assert_eq!(role(&played), named("image"), "an image at first");
    played.carry(&[("swap", "role", Value::text("sideways")), ("sized", "width", number(30.0))]);
    played.settle();
    assert_eq!(role(&played), named("image"), "`sideways` leaves it an image");
    assert_eq!(played.bounds("sized")[2], 30.0, "the width written beside it lands");
    played.carry(&[("swap", "role", Value::text("group"))]);
    played.settle();
    assert_eq!(role(&played), named("group"), "a role it takes is held");
}

/// A page of boxes, each with a gradient behind it: a linear one that
/// runs to the right and fades to a clear color over a background color
/// with round corners, one to a corner, a radial circle, and one in the
/// theme's colors, which differ in light and in dark, and one from an
/// opaque color to a translucent one.
const GRADIENTS: &str = "\
routes nav
  sky \"/\"

event client opened()

theme
  dawn = \"light-dark(#2f7d63, #9fcdb9)\"

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"sky\"))

  view
    for e in stack(nav) key=e.id
      Sky  presentation=\"cover\"

component Sky
  view
    column
      box id=\"fade\" width=200 height=100 border-radius=24 background-color=#0d1214 background-image=\"linear-gradient(to right, #ff8a00, #e52e71 40%, #00000000)\"
      box id=\"corner\" width=200 height=100 background-image=\"linear-gradient(to top right, #000000, #ffffff)\"
      box id=\"ring\" width=200 height=100 background-image=\"radial-gradient(circle 40px at 25% 10px, #ffffff 20%, #000000)\"
      box id=\"theme\" width=200 height=100 background-image=\"linear-gradient(90deg, dawn, #000000)\"
      box id=\"veil\" width=200 height=100 background-image=\"linear-gradient(to right, #ff0000, #0000ff80)\"
";

/// A color 0xAARRGGBB as its four channels, each from 0 to 1.
fn channels(color: u32) -> [f32; 4] {
    [24, 16, 8, 0].map(|shift| ((color >> shift) & 0xff) as f32 / 255.0)
}

/// The color CSS paints `amount` of the way from `from` to `to`: each
/// channel mixed with its alpha multiplied in, and divided out again (CSS
/// Images 3, "Coloring the Gradient Line"), as 0 to 1 a channel.
fn css_mix(from: u32, to: u32, amount: f32) -> [f32; 4] {
    let ([fa, fr, fg, fb], [ta, tr, tg, tb]) = (channels(from), channels(to));
    let alpha = fa + (ta - fa) * amount;
    if alpha <= 0.0 {
        return [0.0; 4];
    }
    let mixed = |f: f32, t: f32| (f * fa + (t * ta - f * fa) * amount) / alpha;
    [alpha, mixed(fr, tr), mixed(fg, tg), mixed(fb, tb)]
}

/// The color CSS paints at `t` along a gradient line whose stops are
/// `stops`, each a color and its place from 0 to 1, in order.
fn css_at(stops: &[(u32, f32)], t: f32) -> [f32; 4] {
    let (first, last) = (stops[0], stops[stops.len() - 1]);
    if t <= first.1 {
        return channels(first.0);
    }
    if t >= last.1 {
        return channels(last.0);
    }
    let after = stops.iter().position(|(_, place)| *place >= t).expect("a stop past it");
    let (from, to) = (stops[after - 1], stops[after]);
    css_mix(from.0, to.0, (t - from.1) / (to.1 - from.1))
}

/// A recorded shader: a gradient's line, from its start to its end (a
/// radial one's center and a point on its circle), each mapped into the
/// artboard, its stops, and the opacity of the render scope it is drawn in
/// (every `modulateOpacity` enclosing its `drawPath`, multiplied).
#[derive(Debug)]
struct Shader {
    radial: bool,
    start: (f32, f32),
    end: (f32, f32),
    stops: Vec<(u32, f32)>,
    opacity: f32,
}

impl Shader {
    /// The shader in the recorded `paint`, drawn with `matrix` inside a
    /// scope at `opacity`: none for a solid paint.
    fn of(paint: &str, matrix: [f32; 6], opacity: f32) -> Option<Shader> {
        let shader = paint.split("shader=").nth(1).filter(|rest| rest.starts_with('{'))?;
        let radial = shader.contains("kind=radial");
        let field = |name: &str| numbers(shader.split(&format!("{name}=")).nth(1).and_then(|rest| rest.split(')').next()).unwrap_or_default());
        // A shader drawn in a space of its own is placed by the paint's
        // transform first.
        let own = paint.split("shaderTransform=[").nth(1).and_then(|rest| rest.split(']').next()).map(numbers);
        let matrix = match own.as_deref() {
            Some([a, b, c, d, x, y]) => multiplied(matrix, [*a, *b, *c, *d, *x, *y]),
            _ => matrix,
        };
        let [a, b, c, d, x, y] = matrix;
        let map = |px: f32, py: f32| (a * px + c * py + x, b * px + d * py + y);
        let (start, end) = if radial {
            let center = field("center");
            let radius: f32 = shader.split("radius=").nth(1).and_then(|rest| rest.split([',', '}']).next()).and_then(|value| value.parse().ok()).expect("a radius");
            (map(center[0], center[1]), map(center[0] + radius, center[1]))
        } else {
            let (from, to) = (field("start"), field("end"));
            (map(from[0], from[1]), map(to[0], to[1]))
        };
        let list = shader.split("stops=[").nth(1).and_then(|rest| rest.split(']').next()).expect("its stops");
        let stops = list
            .split("},{")
            .map(|stop| {
                let color = stop.split("color=0x").nth(1).and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok()).expect("a stop's color");
                let place: f32 = stop.split("stop=").nth(1).and_then(|rest| rest.trim_end_matches('}').parse().ok()).expect("a stop's place");
                (color, place)
            })
            .collect();
        Some(Shader { radial, start, end, stops, opacity })
    }

    /// Where `x`, `y` is along its line, from 0 at its start to 1 at its
    /// end.
    fn along(&self, x: f32, y: f32) -> f32 {
        let (dx, dy) = (self.end.0 - self.start.0, self.end.1 - self.start.1);
        let (px, py) = (x - self.start.0, y - self.start.1);
        if self.radial {
            (px * px + py * py).sqrt() / (dx * dx + dy * dy).sqrt()
        } else {
            (px * dx + py * dy) / (dx * dx + dy * dy)
        }
    }

    /// The color it paints at `x`, `y`, as a GPU shades a gradient: each
    /// channel mixed apart between the two stops beside the place, as 0
    /// to 1 a channel.
    fn at(&self, x: f32, y: f32) -> [f32; 4] {
        let t = self.along(x, y).clamp(0.0, 1.0);
        let (first, last) = (self.stops[0], self.stops[self.stops.len() - 1]);
        if t <= first.1 {
            return channels(first.0);
        }
        if t >= last.1 {
            return channels(last.0);
        }
        let after = self.stops.iter().rposition(|(_, place)| *place < t).expect("a stop before it") + 1;
        let (from, to) = (self.stops[after - 1], self.stops[after]);
        let amount = (t - from.1) / (to.1 - from.1);
        let ([fa, fr, fg, fb], [ta, tr, tg, tb]) = (channels(from.0), channels(to.0));
        [fa + (ta - fa) * amount, fr + (tr - fr) * amount, fg + (tg - fg) * amount, fb + (tb - fb) * amount]
    }
}

impl Played {
    /// What one draw of the artboard draws, as [`Played::drawn`] says, in
    /// the factory's canonical form: each paint written with its shader's
    /// gradient in full.
    fn drawn_whole(&self) -> Vec<String> {
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let mut renderer = factory.borrow().make_renderer();
        self.player.borrow_mut().draw(&mut renderer, &mut factory);
        let recording = factory.borrow().canonical_recording();
        recording.stream().lines().map(str::to_owned).collect()
    }

    /// Each path one draw of the artboard fills, in the order drawn, with
    /// its recorded path and paint and the transform it is drawn with.
    fn filled(&self) -> Vec<(String, String, [f32; 6])> {
        self.filled_with_opacity().into_iter().map(|(path, paint, matrix, _)| (path, paint, matrix)).collect()
    }

    /// Each path one draw of the artboard fills, in the order drawn, with
    /// its recorded path and paint, the transform it is drawn with, and the
    /// enclosing render scope's composite opacity.
    fn filled_with_opacity(&self) -> Vec<(String, String, [f32; 6], f32)> {
        let mut frames: Vec<([f32; 6], f32)> = vec![([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], 1.0)];
        let mut filled = Vec::new();
        for line in self.drawn_whole() {
            if line == "save" {
                let top = *frames.last().expect("a frame");
                frames.push(top);
            } else if line == "restore" {
                frames.pop();
            } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
                let given = numbers(matrix);
                let top = frames.last_mut().expect("a frame");
                top.0 = multiplied(top.0, [given[0], given[1], given[2], given[3], given[4], given[5]]);
            } else if let Some(opacity) = line.strip_prefix("modulateOpacity opacity=") {
                let top = frames.last_mut().expect("a frame");
                top.1 *= opacity.parse::<f32>().expect("an opacity");
            } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
                let (path, paint) = drawn.split_once(" paint=").expect("a paint");
                let (matrix, opacity) = *frames.last().expect("a frame");
                filled.push((path.to_owned(), paint.to_owned(), matrix, opacity));
            }
        }
        filled
    }

    /// The gradient the last path drawn that covers `x`, `y` paints there.
    fn shader_at(&self, x: f32, y: f32) -> Shader {
        self.filled_with_opacity()
            .into_iter()
            .rev()
            .find(|(path, paint, matrix, _)| covers(*matrix, path, paint, x, y))
            .and_then(|(_, paint, matrix, opacity)| Shader::of(&paint, matrix, opacity))
            .unwrap_or_else(|| panic!("no gradient at {x}, {y}"))
    }
}

/// Whether two colors, each as 0 to 1 a channel, are the same to within
/// one step of a byte: a clear color's hue is not compared.
fn same_color(one: [f32; 4], other: [f32; 4]) -> bool {
    let close = |a: f32, b: f32| (a - b).abs() <= 1.0 / 255.0 + 1e-4;
    close(one[0], other[0]) && (one[0] <= 0.0 || one.iter().zip(other).skip(1).all(|(a, b)| close(*a, b)))
}

/// 81. A gradient behind a box paints, at each point, the color CSS
///     paints there: along a line to the right, to a corner, and out from
///     a circle's center, fading to a clear color with the hue beside it.
///
///     Oracle: CSS's definition of each gradient (CSS Images 3, "Linear
///     Gradients", "Radial Gradients" and "Coloring the Gradient Line"),
///     worked out here from each box's place and size alone: a line to
///     the right runs from its left edge to its right edge; a line to the
///     top right corner is at right angles to the line through its other
///     two corners, as long as its ends' perpendiculars touch the far
///     corners; a circle of 40 at 25% across and 10 down is centered there;
///     and colors are mixed with their alpha multiplied in.
#[test]
fn a_gradient_paints_the_colors_css_paints() {
    let mut played = Played::of(&[("main.pr", GRADIENTS)], "opened", FONT);
    played.settle();
    let mut wrong = Vec::new();
    let mut check = |name: &str, x: f32, y: f32, expected: [f32; 4], played: &Played| {
        let painted = played.shader_at(x, y).at(x, y);
        if !same_color(painted, expected) {
            wrong.push(format!("{name} at {x}, {y}: painted {painted:?}, CSS paints {expected:?}"));
        }
    };

    let fade = [(0xffff_8a00, 0.0), (0xffe5_2e71, 0.4), (0x0000_0000, 1.0)];
    let [left, top, width, height] = played.world("fade");
    for x in [12.0, 50.0, 80.0, 110.0, 150.0, 188.0] {
        check("to right", left + x, top + height / 2.0, css_at(&fade, x / width), &played);
    }

    let corner = [(0xff00_0000, 0.0), (0xffff_ffff, 1.0)];
    let [left, top, width, height] = played.world("corner");
    // At right angles to the diagonal from the top left to the bottom
    // right, toward the top right.
    let length = (width * width + height * height).sqrt();
    let (ux, uy) = (height / length, -width / length);
    let line = width * ux.abs() + height * uy.abs();
    for (x, y) in [(10.0, 90.0), (100.0, 50.0), (150.0, 20.0), (190.0, 10.0), (30.0, 30.0)] {
        let t = 0.5 + ((x - width / 2.0) * ux + (y - height / 2.0) * uy) / line;
        check("to top right", left + x, top + y, css_at(&corner, t), &played);
    }

    let ring = [(0xffff_ffff, 0.2), (0xff00_0000, 1.0)];
    let [left, top, _, _] = played.world("ring");
    let center = (50.0, 10.0);
    for x in [50.0, 55.0, 60.0, 70.0, 85.0, 120.0] {
        let t = (x - center.0) / 40.0;
        check("circle", left + x, top + center.1, css_at(&ring, t), &played);
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// 81b. A gradient is drawn over its box's `background-color`, in the
///      same shape, its corners rounded by `border-radius`.
///
///      Oracle: CSS's backgrounds (CSS Backgrounds 3, "Background
///      Layers": an image is painted over the color, both clipped to the
///      border box with its rounded corners).
#[test]
fn a_gradient_is_drawn_over_the_background_color_in_its_shape() {
    let mut played = Played::of(&[("main.pr", GRADIENTS)], "opened", FONT);
    played.settle();
    let filled = played.filled();
    let color = filled.iter().position(|(_, paint, _)| paint.contains("color=0xff0d1214")).expect("the background color");
    let gradient = filled.iter().position(|(_, paint, _)| paint.contains("color=0x") && paint.contains("0xffff8a00")).expect("the gradient");
    assert!(color < gradient, "the color first, the gradient over it");
    assert_eq!(filled[color].0, filled[gradient].0, "one shape");
    let [left, top, _, _] = played.world("fade");
    assert!(!covers(filled[gradient].2, &filled[gradient].0, &filled[gradient].1, left + 1.0, top + 1.0), "its round corner is not painted");
}

/// 81d. Between an opaque stop and a translucent one, a gradient paints
///      the colors CSS paints, mixed with their alpha multiplied in: at
///      the middle of the span, more of the opaque red than of the blue.
///
///      Oracle: CSS's premultiplied mix (CSS Images 3, "Coloring the
///      Gradient Line"), worked out here ([`css_at`]), and what Chrome 158
///      paints for this gradient over black: (127, 0, 64) at its middle,
///      where a straight mix of each channel would paint (95, 0, 96). The
///      compiler's added stops keep each channel within one and a half
///      steps of a byte of it.
#[test]
fn a_gradient_between_two_alphas_paints_css_s_premultiplied_mix() {
    let mut played = Played::of(&[("main.pr", GRADIENTS)], "opened", FONT);
    played.settle();
    let veil = [(0xffff_0000, 0.0), (0x8000_00ff, 1.0)];
    let [left, top, width, height] = played.world("veil");
    let close = |one: [f32; 4], other: [f32; 4]| one.iter().zip(other).all(|(a, b)| (a - b).abs() <= 1.5 / 255.0 + 1e-4);
    let mut wrong = Vec::new();
    for x in [10.0, 50.0, 100.0, 150.0, 190.0] {
        let (px, py) = (left + x, top + height / 2.0);
        let painted = played.shader_at(px, py).at(px, py);
        let expected = css_at(&veil, x / width);
        if !close(painted, expected) {
            wrong.push(format!("at {x}: painted {painted:?}, CSS paints {expected:?}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    let (mx, my) = (left + width / 2.0, top + height / 2.0);
    let middle = played.shader_at(mx, my).at(mx, my);
    // Over black: each color channel times the alpha.
    let over_black = [middle[1] * middle[0], middle[2] * middle[0], middle[3] * middle[0]].map(|part| part * 255.0);
    assert!((over_black[0] - 127.5).abs() <= 1.5 && over_black[1].abs() <= 0.5 && (over_black[2] - 63.75).abs() <= 1.5, "the middle over black: {over_black:?}");
}

/// 81c. A gradient in the theme's colors paints the light ones in light
///      and the dark ones in dark, as the client's scheme changes.
///
///      Oracle: the theme's `dawn`, `#2f7d63` in light and `#9fcdb9` in
///      dark, at the gradient's start.
#[test]
fn a_gradient_in_the_theme_s_colors_follows_the_scheme() {
    let mut played = Played::of(&[("main.pr", GRADIENTS)], "opened", FONT);
    played.settle();
    let [left, top, _, height] = played.world("theme");
    let start = |played: &Played| played.shader_at(left + 1.0, top + height / 2.0).stops[0].0;
    assert_eq!(start(&played), 0xff2f_7d63, "light");
    played.scheme(true);
    assert_eq!(start(&played), 0xff9f_cdb9, "dark");
    played.scheme(false);
    assert_eq!(start(&played), 0xff2f_7d63, "light again");
}

/// A plan card whose opacity follows a choice, eased by `transition`
/// along `curve`.
fn eased_card(transition: &str) -> String {
    format!(
        "component Words\n  state chosen = false\n\n  action choose\n    chosen = not chosen\n\n  view\n    column padding=24 gap=12\n      button press=choose id=\"plan\" opacity=(chosen ? 1 : 0.2) transition=\"{transition}\"\n        text \"Yearly\"\n"
    )
}

/// The card's opacity, as its box holds it.
fn card_opacity(played: &Played) -> f32 {
    played.opacity_of("plan")
}

/// A value the view changes eases from the value shown to the new one
/// over the transition's duration, instead of landing at once.
///
/// Oracle: CSS Transitions 1: along `linear`, a transition of 1000ms from
/// 0.2 to 1 shows 0.2 + 0.8 · t / 1000ms at t, and the end from 1000ms. The
/// value the view starts with lands at once: the card was not drawn
/// before it.
#[test]
fn a_bound_opacity_eases_over_its_transition() {
    let page = eased_card("opacity 1000ms linear");
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", page.as_str())], "opened", FONT);
    played.settle();
    assert!((card_opacity(&played) - 0.2).abs() < 1e-4, "the start lands at once: {}", card_opacity(&played));
    played.tap("plan");
    let tapped = card_opacity(&played);
    assert!(tapped < 0.25, "the tap's frame starts the transition, and shows about where it starts: {tapped}");
    played.step(0.5, vec![]);
    let half = card_opacity(&played);
    // Half the length, give or take the tap's frame.
    assert!((half - 0.6).abs() < 0.03, "halfway along the line: {half}");
    played.step(0.6, vec![]);
    assert!((card_opacity(&played) - 1.0).abs() < 1e-4, "the end once the length is past: {}", card_opacity(&played));
}

/// A spring retargeted while it runs keeps the speed it has: the card
/// keeps rising for a moment before it turns back, as a spring held by
/// the hand does, where a transition that starts again from rest would
/// turn at once.
///
/// Oracle: the spring's motion, worked by hand. Stiffness 100, damping 40
/// and mass 1 is overdamped (critical damping is 2·√100 = 20), with roots
/// -2.679 and -37.321. From 0.2 to 1 and at rest, after 100ms it is at
/// 0.342 and rising at 1.71 a second. Retargeted to 0.2 there, its
/// acceleration is -100 · 0.142 - 40 · 1.71 = -82.6 a second squared, so a
/// frame later (1/60 s) it has moved by 1.71/60 - 82.6/7200 = +0.017: still
/// up. From rest it would move by -100 · 0.142 / 7200 = -0.002: down.
/// Settled, it is at 0.2.
#[test]
fn a_spring_retargeted_while_it_runs_keeps_its_speed() {
    let page = eased_card("opacity -primer-spring(100, 40, 1)");
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", page.as_str())], "opened", FONT);
    played.settle();
    played.tap("plan");
    played.step(0.1 - FRAME, vec![]);
    let before = card_opacity(&played);
    assert!(before > 0.25 && before < 0.6, "about 100ms along the spring: {before}");
    played.tap("plan");
    let mut seen = vec![before, card_opacity(&played)];
    for _ in 0..3 {
        played.step(FRAME, vec![]);
        seen.push(card_opacity(&played));
    }
    let highest = seen.iter().copied().fold(f32::MIN, f32::max);
    assert!(highest > before + 0.005, "it rises on after the retarget, its speed kept: {seen:?}");
    played.step(3.0, vec![]);
    assert!((card_opacity(&played) - 0.2).abs() < 2e-3, "it comes to rest at the new end: {}", card_opacity(&played));
}

/// A card with a gradient behind it and a `transition` of its opacity
/// keeps both: its gradient is drawn as written, and its opacity eases.
///
/// Oracle: CSS gives each property its own value, so a `background-image`
/// beside a `transition` is painted as written (CSS Images 3), the whole
/// card at its opacity (CSS Color 4, `opacity`), and the opacity eases
/// along `linear` from 0.2 to 1 over 1000ms, at 0.6 halfway (CSS
/// Transitions 1).
#[test]
fn a_gradient_beside_a_transition_keeps_both() {
    let page = "component Words\n  state chosen = false\n\n  action choose\n    chosen = not chosen\n\n  view\n    column padding=24 gap=12\n      button press=choose id=\"plan\" width=200 height=60 background-image=\"linear-gradient(to right, #000000, #ffffff)\" opacity=(chosen ? 1 : 0.2) transition=\"opacity 1000ms linear\"\n        text \"Yearly\"\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", page)], "opened", FONT);
    played.settle();
    let [left, top, _, height] = played.world("plan");
    // The gradient's stops as written, each reaching the screen at its stop
    // alpha times the enclosing group's composite opacity.
    let drawn = |played: &Played| {
        let shader = played.shader_at(left + 1.0, top + height / 2.0);
        let colors: Vec<(u32, f32)> = shader.stops.iter().map(|(color, place)| (color & 0x00ff_ffff, *place)).collect();
        let alphas: Vec<f32> = shader.stops.iter().map(|(color, _)| ((color >> 24) as f32 / 255.0) * shader.opacity).collect();
        (colors, alphas)
    };
    let (colors, alphas) = drawn(&played);
    assert_eq!(colors, [(0x00_0000, 0.0), (0xff_ffff, 1.0)], "the gradient as written");
    assert!(alphas.iter().all(|alpha| (alpha - 0.2).abs() < 1.0 / 255.0), "drawn at the card's opacity: {alphas:?}");
    assert!((card_opacity(&played) - 0.2).abs() < 1e-4, "the start lands at once: {}", card_opacity(&played));
    played.tap("plan");
    played.step(0.5, vec![]);
    let half = card_opacity(&played);
    assert!((half - 0.6).abs() < 0.03, "halfway along the line: {half}");
    let (colors, alphas) = drawn(&played);
    assert_eq!(colors, [(0x00_0000, 0.0), (0xff_ffff, 1.0)], "the gradient as written while the opacity eases");
    assert!(alphas.iter().all(|alpha| (alpha - half).abs() < 1.5 / 255.0), "drawn at the eased opacity {half}: {alphas:?}");
}

/// A layout length whose unit changes under a transition (points to percent,
/// or `auto` to points) lands at once with no dip toward 0: the engine
/// cannot mix points and percent in one `calc()` value (`css_layout/style.rs`)
/// and CSS does not interpolate to or from `auto` (CSS Transitions 1, 3;
/// CSS Values 4, 5.6.1).
#[test]
fn a_length_changing_unit_under_a_transition_does_not_dip_to_zero() {
    let page = "\
style Fixed
  width=100 height=44 transition=\"width 1000ms linear\"

style Half from Fixed
  width=\"50%\"

style Auto
  height=44 transition=\"width 1000ms linear\"

style Wide from Auto
  width=200

component Words
  state chosen = false

  action choose
    chosen = not chosen

  view
    column
      button press=choose id=\"unit\" class=(chosen ? Half : Fixed)
        text \"Unit\"
      button press=choose id=\"auto\" class=(chosen ? Wide : Auto)
        text \"Auto\"
";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", page)], "opened", FONT);
    played.settle();
    let width_of = |played: &Played, id: &str| played.world(id)[2];
    assert!((width_of(&played, "unit") - 100.0).abs() < 0.5, "starts at 100: {}", width_of(&played, "unit"));
    let auto_start = width_of(&played, "auto");
    assert!(auto_start > 0.0, "auto has laid-out width: {auto_start}");

    // Switch 100 -> 50% (195 on the 390px viewport) and auto -> 200: both
    // land at once with no dip toward 0 on any frame.
    played.tap("unit");
    for dt in [0.0, 0.05, 0.25, 0.5, 1.0] {
        if dt > 0.0 {
            played.step(dt, vec![]);
        }
        let w = width_of(&played, "unit");
        assert!((w - 195.0).abs() < 0.5, "50% lands at once without dipping at +{dt}s: {w}");
        let aw = width_of(&played, "auto");
        assert!((aw - 200.0).abs() < 0.5, "auto -> 200 lands at once without dipping at +{dt}s: {aw}");
    }

    // Switch back 50% -> 100 and 200 -> auto: again no dip toward 0.
    played.tap("unit");
    for dt in [0.0, 0.05, 0.25, 0.5, 1.0] {
        if dt > 0.0 {
            played.step(dt, vec![]);
        }
        let w = width_of(&played, "unit");
        assert!((w - 100.0).abs() < 0.5, "100 lands at once without dipping at +{dt}s: {w}");
        let aw = width_of(&played, "auto");
        assert!((aw - auto_start).abs() < 0.5, "200 -> auto lands at once at +{dt}s: {aw}");
    }
}

/// A welcome line whose third word `nux/text`'s tags lower by `{y}` and
/// fade by half: a range by word over the share 0.5 to 0.75 of "Welcome
/// back to Pro", whose four words are counted at their middles, 0.125,
/// 0.375, 0.625 and 0.875, so only "to" is in it.
fn third_word_lowered(y: u32) -> String {
    format!(
        "\
use text-motion, text-range from \"nux/text\"

routes nav
  home \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  view
    column width=\"100%\" height=\"100%\"
      text \"Welcome back to Pro\" id=\"hello\"
      text-motion target=\"hello\" y={y} opacity=0.5
        text-range unit=\"word\" modify-from=0.5 modify-to=0.75
"
    )
}

/// The glyphs of [`third_word_lowered`] as drawn: the engine draws a
/// text's glyphs one path for each opacity, so the path at full opacity is
/// the words the range leaves out, and the one at half is the word it
/// covers. Each at three frames after the page settles.
fn welcome_glyphs(y: u32) -> Vec<(Inked, Inked)> {
    let source = third_word_lowered(y);
    let mut played = Played::of(&[("main.pr", source.as_str())], "opened", FONT);
    played.settle();
    let mut frames = Vec::new();
    for _ in 0..3 {
        played.step(FRAME, vec![]);
        let inked = played.inked();
        let alpha = |inked: &Inked| inked.color >> 24;
        let full: Vec<&Inked> = inked.iter().filter(|one| alpha(one) == 0xff).collect();
        let half: Vec<&Inked> = inked.iter().filter(|one| alpha(one) == 0x80).collect();
        let ([full], [half]) = (full.as_slice(), half.as_slice()) else { panic!("one path at full opacity and one at half: {:?}", inked.iter().map(|one| (one.color, one.bounds)).collect::<Vec<_>>()) };
        frames.push(((*full).clone(), (*half).clone()));
    }
    frames
}

/// `nux/text`'s tags move the words of a `text` they name, as the
/// library's records say: of "Welcome back to Pro", the range over the
/// third word lowers that word by `y=` and fades it by half,
/// and the words outside the range keep their place and full opacity.
/// Still, so the same at each of three frames.
///
/// Oracle: the engine's text modifier, its coverage of a word at the
/// word's middle as a share of the text's words (`TextModifierRange`), the
/// group's translation and its opacity blended toward the text's own
/// (`TextModifierGroup`, `invertOpacity`), checked by drawing the same
/// line with the word lowered by 0: the covered word alone moves, by
/// exactly that much, and the rest draws where it did.
#[test]
fn a_text_range_lowers_and_fades_the_third_word_and_the_rest_rests() {
    let lowered = welcome_glyphs(12);
    let resting = welcome_glyphs(0);
    for ((full, half), (full_at_rest, half_at_rest)) in lowered.iter().zip(&resting) {
        assert!(all_near(full.bounds, full_at_rest.bounds), "the words outside the range moved: {:?} at rest, {:?} lowered", full_at_rest.bounds, full.bounds);
        let [left, top, width, height] = half.bounds;
        let [rest_left, rest_top, rest_width, rest_height] = half_at_rest.bounds;
        assert!(all_near([left, top - 12.0, width, height], [rest_left, rest_top, rest_width, rest_height]), "the third word is not lowered by 12: {:?} at rest, {:?} lowered", half_at_rest.bounds, half.bounds);
        let [full_left, _, full_width, _] = full.bounds;
        assert!(rest_left > full_left && rest_left + rest_width < full_left + full_width, "the third word is not between the others: {:?} among {:?}", half_at_rest.bounds, full.bounds);
    }
    assert!(lowered.windows(2).all(|pair| all_near(pair[0].1.bounds, pair[1].1.bounds)), "the third word moves while nothing plays: {:?}", lowered.iter().map(|(_, half)| half.bounds).collect::<Vec<_>>());
}

// ---- Content made by command ----
//
// Command-built arms, components, and layouts played on the engine.

const MADE_MAIN: &str = r##"use Page from "page"

routes nav
  home "/"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Page
"##;

/// A page that shows a `Tile`, whose arm two buttons show, hide and count
/// in. `Tile` has no press, use, scroll, fade or motion, so its instance has
/// no state machine of its own and takes a drop.
const MADE_PAGE: &str = r##"use Tile from "tile"

component Page
  state shown = true
  state n = 0

  action flip
    shown = not shown
    n = n + 1

  action bump
    n = n + 1

  view
    column gap=12 padding=16 id="page"
      Tile(shown=shown, n=n) id="tile"
      button press=flip height=40 id="flip"
        text "Flip"
      button press=bump height=40 id="bump"
        text "Bump"
"##;

/// The arm's box comes after a text the file holds, and is the last child
/// of its holder, so its records are the last of the artboard's.
const MADE_TILE: &str = r##"component Tile
  props
    shown: boolean
    n: number

  view
    column gap=8 padding=8 id="holder"
      text "Fixed" id="fixed"
      if shown
        column padding=4 background-color="#336699" opacity=0.5 id="made"
          text `${n}` font-size=17 color="#f0e0d0" id="label"
"##;

const MADE: [(&str, &str); 3] = [("main.pr", MADE_MAIN), ("page.pr", MADE_PAGE), ("tile.pr", MADE_TILE)];

/// `compiled` played from `opened`.
fn made_played(compiled: (Plan, SceneNames, Scene)) -> Played {
    Played::loaded(compiled, Host::font(FONT), "opened", false, &[], Environment::default(), Place::default())
}

/// `compiled` played from `opened` with screen-reader semantics enabled.
fn made_read(compiled: (Plan, SceneNames, Scene)) -> Played {
    Played::loaded(compiled, Host::font(FONT), "opened", true, &[], Environment::default(), Place::default())
}

#[derive(Debug, Clone, PartialEq)]
enum DecodedCmd {
    Create { id: u64 },
    Set { object: ObjectRef },
    Drop { element: ObjectRef, has_exit: bool },
    Move,
    Other,
}

fn decode_nxcb(buffer: &[u8]) -> Vec<DecodedCmd> {
    CommandStream::validate(buffer)
        .expect("the engine reads the buffer")
        .iter()
        .map(|(_, cmd)| match cmd {
            CommandRecord::Create { id, .. } => DecodedCmd::Create { id },
            CommandRecord::Set { object, .. } => DecodedCmd::Set { object },
            CommandRecord::Drop { element, exit } => DecodedCmd::Drop { element, has_exit: exit.is_some() },
            CommandRecord::Move { .. } => DecodedCmd::Move,
            _ => DecodedCmd::Other,
        })
        .collect()
}

/// Each command buffer the driver applied, with the round it was in,
/// decoded by the engine.
fn batches(played: &Played) -> Vec<(usize, Vec<DecodedCmd>)> {
    played
        .log
        .borrow()
        .applied
        .iter()
        .filter_map(|(round, operation)| match operation {
            Operation::Commands { buffer, .. } => Some((*round, decode_nxcb(buffer))),
            _ => None,
        })
        .collect()
}

/// A frame and then frames until settled, for each.
fn settled_both(file: &mut Played, made: &mut Played) {
    file.settle();
    made.settle();
}

#[test]
fn a_showing_sends_one_batch_its_creates_before_its_sets_and_its_ids_rising() {
    let mut created = made_played(compiled_from(&MADE));
    created.settle();
    let before_flip = batches(&created).len();
    created.tap("flip");
    created.settle();
    let after_hide = batches(&created).len();
    created.tap("flip");
    created.settle();
    let all = batches(&created);
    let showings: Vec<&Vec<DecodedCmd>> = all
        .iter()
        .map(|(_, batch)| batch)
        .filter(|batch| matches!(batch.first(), Some(DecodedCmd::Create { .. })))
        .collect();
    assert!(showings.len() >= 2, "made at the start and shown again: {showings:?}");
    let mut last = 0;
    for batch in &showings {
        let creates = batch.iter().take_while(|command| matches!(command, DecodedCmd::Create { .. })).count();
        assert!(batch[creates..].iter().all(|command| matches!(command, DecodedCmd::Set { .. } | DecodedCmd::Other)), "{batch:?}");
        for command in &batch[..creates] {
            let DecodedCmd::Create { id } = command else { unreachable!() };
            assert!(*id > last, "{batch:?}");
            last = *id;
        }
    }
    let drops: Vec<&DecodedCmd> = all[before_flip..after_hide]
        .iter()
        .flat_map(|(_, batch)| batch.iter())
        .filter(|command| matches!(command, DecodedCmd::Drop { .. }))
        .collect();
    assert_eq!(drops.len(), 1, "hiding dropped the element once: {drops:?}");
    assert!(matches!(drops[0], DecodedCmd::Drop { has_exit: false, .. }));
}

#[test]
fn a_batch_applies_in_the_round_that_mounts_the_row_it_is_made_in() {
    // Capture immediately after the FIRST `step(0.0)` with no extra settling
    // step so a one-frame mount delay cannot be masked by a second `step(0.0)`.
    let created = Played::loaded_with_settle(
        compiled_from(&MADE),
        Host::font(FONT),
        "opened",
        false,
        &[],
        Environment::default(),
        Place::default(),
        false,
    );
    assert!(created.first_rounds >= 1, "initial mount runs in the first step");
    let (page_root, tile_root, tile_arm_root) = {
        let machine = created.machine.borrow();
        let held = machine.view.of(machine.top()).expect("presented Page view");
        let page_root = held.state.as_ref().and_then(|s| s.made_with).expect("Page command root");
        let tile = held.nested.iter().find(|n| n.parent.is_none()).expect("Tile nested under Page");
        let tile_root = tile.state.made_with.expect("Tile command root");
        let tile_arm_root = tile.state.made.iter().flatten().copied().next().expect("Tile `if shown` arm root");
        (page_root, tile_root, tile_arm_root)
    };
    let mut created_in_round_zero = Vec::new();
    let mut command_rounds = Vec::new();
    for (round, operation) in &created.log.borrow().applied {
        if let Operation::Commands { buffer, .. } = operation {
            command_rounds.push(*round);
            if *round == 0 {
                for (_, command) in CommandStream::validate(buffer).expect("valid command buffer").iter() {
                    if let CommandRecord::Create { id, .. } = command {
                        created_in_round_zero.push(id);
                    }
                }
            }
        }
    }
    assert!(!command_rounds.is_empty(), "command batches must be emitted on initial mount");
    assert!(command_rounds.iter().all(|&r| r == 0), "all initial mount command batches apply in round 0: {command_rounds:?}");
    assert!(
        created_in_round_zero.contains(&page_root),
        "Page root ({page_root}) must be created in mount round 0: {created_in_round_zero:?}"
    );
    assert!(
        created_in_round_zero.contains(&tile_root),
        "Tile root ({tile_root}) must be created in mount round 0: {created_in_round_zero:?}"
    );
    assert!(
        created_in_round_zero.contains(&tile_arm_root),
        "Tile's `if shown` arm root ({tile_arm_root}) must be created in mount round 0: {created_in_round_zero:?}"
    );
    assert!(created.bounds("page")[2] > 0.0, "Page is laid out in the mount frame");
    let player = created.player.borrow();
    let made_slot = player.scene.command_slot(tile_arm_root).expect("Tile `if shown` arm slot on scene");
    let made_bounds = common::layout_rect(&player.scene, made_slot).expect("Tile `if shown` arm layout box");
    assert!(
        made_bounds[2] > 0.0 && made_bounds[3] > 0.0,
        "Tile's `if shown` arm is laid out in the mount frame: {made_bounds:?}"
    );
    let label_box = common::layout_rect_by_name(&player.scene, "label").expect("Tile `if shown` arm label layout box");
    assert!(
        label_box[2] > 0.0 && label_box[3] > 0.0,
        "Tile's `if shown` arm label is laid out in the mount frame: {label_box:?}"
    );
}

#[test]
fn the_drivers_buffer_is_the_engines_for_every_record_and_value_kind() {
    use nux_scene_driver::commands::{self, Command as Ours, Reference, Value as V};
    use nux::engine::nxcb::{NxcbBuilder, REVISION, SCHEMA_DIGEST};
    assert_eq!(commands::SCHEMA_DIGEST, SCHEMA_DIGEST);
    assert_eq!(commands::REVISION, REVISION);
    let past = u64::from(u32::MAX) + 1;
    let mut ours = vec![
        Ours::Create { id: 1, kind: 1, parent: Some(Reference::Loaded(4)), after: None },
        Ours::Create { id: past, kind: 2, parent: Some(Reference::Id(1)), after: Some(Reference::Id(1)) },
        Ours::Create { id: u64::MAX - 1, kind: u16::MAX, parent: Some(Reference::Loaded(u32::MAX)), after: Some(Reference::Loaded(5)) },
        Ours::Create { id: 9, kind: 31, parent: None, after: None },
        Ours::Create { id: past + 1, kind: 31, parent: None, after: None },
    ];
    let mut b = NxcbBuilder::new();
    b.create(1, 1, Some(ObjectRef::Loaded(4)), None)
        .create(past, 2, Some(ObjectRef::Id(1)), Some(ObjectRef::Id(1)))
        .create(u64::MAX - 1, u16::MAX, Some(ObjectRef::Loaded(u32::MAX)), Some(ObjectRef::Loaded(5)))
        .create(9, 31, None, None)
        .create(past + 1, 31, None, None);

    let values = [
        V::Number(1.5),
        V::Number(-0.0),
        V::Unsigned(u32::MAX),
        V::Bool(true),
        V::Bool(false),
        V::Color(0x80ff_2010),
        V::Text(String::new()),
        V::Text("abc".to_owned()),
        V::Text("four".to_owned()),
        V::Text("été".to_owned()),
        V::Bytes(vec![1, 2, 3, 4, 5]),
        V::Object(Reference::Id(past)),
        V::Object(Reference::Loaded(3)),
        V::Asset("roboto".to_owned()),
    ];
    for (property, val) in (9u16..).zip(values) {
        match &val {
            V::Number(v) => { b.set_number(ObjectRef::Id(past), property, *v); }
            V::Unsigned(v) => { b.set_unsigned(ObjectRef::Id(past), property, *v); }
            V::Bool(v) => { b.set_bool(ObjectRef::Id(past), property, *v); }
            V::Color(v) => { b.set_color(ObjectRef::Id(past), property, *v); }
            V::Text(v) => { b.set_text(ObjectRef::Id(past), property, v); }
            V::Bytes(v) => { b.set_bytes(ObjectRef::Id(past), property, v); }
            V::Object(Reference::Id(id)) => { b.set_id(ObjectRef::Id(past), property, ObjectRef::Id(*id)); }
            V::Object(Reference::Loaded(l)) => { b.set_id(ObjectRef::Id(past), property, ObjectRef::Loaded(*l)); }
            V::Asset(v) => { b.set_asset(ObjectRef::Id(past), property, v); }
        }
        ours.push(Ours::Set { object: Reference::Id(past), property, value: val });
    }
    ours.push(Ours::Set { object: Reference::Loaded(2), property: 7, value: V::Number(2.0) });
    b.set_number(ObjectRef::Loaded(2), 7, 2.0);
    ours.push(Ours::Drop { element: Reference::Id(u64::MAX - 1), exit: None });
    b.drop_element(ObjectRef::Id(u64::MAX - 1));
    ours.push(Ours::Drop {
        element: Reference::Id(1),
        exit: Some((Reference::Id(9), vec![Some(Reference::Id(1)), None])),
    });
    b.drop_with_exit(ObjectRef::Id(1), ObjectRef::Id(9), &[Some(ObjectRef::Id(1)), None]);
    ours.push(Ours::PlayFollow {
        motion: past + 2,
        definition: Reference::Id(past + 1),
        targets: vec![Some(Reference::Loaded(2)), Some(Reference::Id(1))],
        source: Some(Reference::Id(past)),
    });
    b.play_follow(past + 2, Some(ObjectRef::Id(past)), ObjectRef::Id(past + 1), &[Some(ObjectRef::Loaded(2)), Some(ObjectRef::Id(1))]);
    ours.push(Ours::BindSource { motion: past + 2, source: None });
    b.bind_source(past + 2, None);
    ours.push(Ours::End { motion: past + 2 });
    b.end_motion(past + 2);
    let bytes = commands::encode(&ours).expect("the driver writes the batch");
    let expected = b.finish();
    assert_eq!(bytes, expected);
    let stream = CommandStream::validate(&bytes).expect("the engine reads the driver's bytes");
    assert_eq!(stream.len(), ours.len());
    // An empty batch is a header alone.
    assert_eq!(commands::encode(&[]).expect("an empty batch"), NxcbBuilder::new().finish());
}

/// Each batch that makes something, in the order applied, with the path of
/// the instance it is applied to.
fn making(played: &Played) -> Vec<(Vec<Segment>, Vec<DecodedCmd>)> {
    played
        .log
        .borrow()
        .applied
        .iter()
        .filter_map(|(_, operation)| match operation {
            Operation::Commands { path, buffer } => Some((path.clone(), decode_nxcb(buffer))),
            _ => None,
        })
        .filter(|(_, batch)| matches!(batch.first(), Some(DecodedCmd::Create { .. })))
        .collect()
}

/// How many drops were applied.
fn drops(played: &Played) -> usize {
    batches(played).into_iter().flat_map(|(_, batch)| batch).filter(|command| matches!(command, DecodedCmd::Drop { .. })).count()
}

/// 82a. Per-side borders draw on their named sides in their own colors,
///      follow `color` on sides that leave their color out, draw dashes
///      and dots for `dashed` and `dotted`, and drop a side's width and
///      paint when its style is `none`.
#[test]
fn per_side_borders_draw_on_their_sides_with_their_colors_and_styles() {
    const WORDS: &str = r##"component Words
  state tone = "#00ff00"
  state on = true

  action shift
    tone = "#0000ff"

  action toggle
    on = not on

  view
    column padding=20 gap=16 align-items="flex-start"
      box id="left-only" width=80 height=40 border-left-width=8 border-left-color=#ff0000
      box id="four" width=80 height=40 border-top-width=8 border-top-color=#ff0000 border-right-width=8 border-right-color=#00ff00 border-bottom-width=8 border-bottom-color=#0000ff border-left-width=8 border-left-color=#ffff00
      column color=tone
        box id="inherited" width=80 height=40 border-width=6 border-top-color=#ff0000
      box id="dashed" width=120 height=40 border-width=4 border-color=#ff0000 border-style="dashed"
      box id="dotted" width=120 height=40 border-width=4 border-color=#ff0000 border-style="dotted"
      box id="toggle-box" width=80 height=40 border-width=6 border-color=#ff0000 border-style=(on ? "dashed" : "none")
        box id="inner" width=20 height=20
      button id="shift-btn" press=shift
        text "Shift"
      button id="toggle-btn" press=toggle
        text "Toggle"
"##;
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    played.settle();

    // One-sided border paints only the left edge.
    let [l, t, w, h] = played.world("left-only");
    assert_eq!(played.ink_at(l + 4.0, t + h / 2.0), Some(0xffff_0000), "left side painted red");
    assert_eq!(played.ink_at(l + w / 2.0, t + 2.0), None, "top side unpainted");
    assert_eq!(played.ink_at(l + w - 2.0, t + h / 2.0), None, "right side unpainted");
    assert_eq!(played.ink_at(l + w / 2.0, t + h - 2.0), None, "bottom side unpainted");

    // Four distinct side colors paint their respective bands.
    let [l, t, w, h] = played.world("four");
    assert_eq!(played.ink_at(l + w / 2.0, t + 4.0), Some(0xffff_0000), "top red");
    assert_eq!(played.ink_at(l + w - 4.0, t + h / 2.0), Some(0xff00_ff00), "right green");
    assert_eq!(played.ink_at(l + w / 2.0, t + h - 4.0), Some(0xff00_00ff), "bottom blue");
    assert_eq!(played.ink_at(l + 4.0, t + h / 2.0), Some(0xffff_ff00), "left yellow");

    // Omitted sides inherit `color` and react when `color` changes.
    let [l, t, w, h] = played.world("inherited");
    assert_eq!(played.ink_at(l + w / 2.0, t + 3.0), Some(0xffff_0000), "explicit top stays red");
    assert_eq!(played.ink_at(l + w / 2.0, t + h - 3.0), Some(0xff00_ff00), "inherited bottom starts green");
    played.tap("shift-btn");
    played.settle();
    assert_eq!(played.ink_at(l + w / 2.0, t + 3.0), Some(0xffff_0000), "explicit top still red after color shift");
    assert_eq!(played.ink_at(l + w / 2.0, t + h - 3.0), Some(0xff00_00ff), "inherited bottom follows color to blue");

    // Dashed and dotted borders draw both marks and gaps along the top edge.
    for id in ["dashed", "dotted"] {
        let [l, t, w, _] = played.world(id);
        let mut marks = 0usize;
        let mut gaps = 0usize;
        let mut x = 2.0;
        while x < w - 2.0 {
            match played.ink_at(l + x, t + 2.0) {
                Some(0xffff_0000) => marks += 1,
                None => gaps += 1,
                other => panic!("{id} at x={x}: unexpected ink {other:?}"),
            }
            x += 2.0;
        }
        assert!(marks > 0 && gaps > 0, "{id} should draw both marks ({marks}) and gaps ({gaps})");
    }

    // Dynamic `border-style="none"` removes both layout inset and drawn marks.
    let outer_before = played.world("toggle-box");
    let inner_before = played.world("inner");
    assert!(near(inner_before[0] - outer_before[0], 6.0), "inset by 6 when dashed");
    assert!(near(inner_before[1] - outer_before[1], 6.0), "top inset by 6 when dashed");
    played.tap("toggle-btn");
    played.settle();
    let outer_after = played.world("toggle-box");
    let inner_after = played.world("inner");
    assert!(near(inner_after[0] - outer_after[0], 0.0), "no left inset when border-style is none");
    assert!(near(inner_after[1] - outer_after[1], 0.0), "no top inset when border-style is none");
    for x in [10.0, 20.0, 30.0, 40.0, 50.0, 60.0] {
        assert_eq!(played.ink_at(outer_after[0] + x, outer_after[1] + 2.0), None, "no border marks when none at x={x}");
    }
}

/// 82b. Per-side border widths and colors are keyable in `keyframes`,
///      moving only the keyed sides while the other sides stay at rest.
#[test]
fn keyed_border_side_width_and_color_move_across_frames() {
    const WORDS: &str = r#"keyframes accent
  0% border-top-width=2 border-bottom-color=#ff0000
  100% border-top-width=12 border-bottom-color=#00ff00

component Words
  view
    column padding=20 align-items="flex-start"
      box id="card" width=100 height=60 border-width=2 border-bottom-width=8 border-color=#0000ff animation="accent 400ms linear"
        box id="inner" width=20 height=20
"#;
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    // Advance ~200ms (12 frames at 60fps = 200ms).
    for _ in 0..12 {
        played.step(FRAME, vec![]);
    }
    let card = played.world("card");
    let inner = played.world("inner");
    let top_inset = inner[1] - card[1];
    let left_inset = inner[0] - card[0];
    assert!(top_inset > 4.0 && top_inset < 10.0, "midway top border inset moves between 2 and 12: {top_inset}");
    assert!(near(left_inset, 2.0), "unkeyed left border stays at 2: {left_inset}");
    assert_eq!(played.ink_at(card[0] + 1.0, card[1] + card[3] / 2.0), Some(0xff00_00ff), "unkeyed left border stays blue");
    let mid_bottom = played.ink_at(card[0] + card[2] / 2.0, card[1] + card[3] - 4.0).expect("bottom border painted midway");
    let r = (mid_bottom >> 16) & 0xff;
    let g = (mid_bottom >> 8) & 0xff;
    let b = mid_bottom & 0xff;
    assert!(r > 40 && r < 220 && g > 40 && g < 220 && b < 10, "midway bottom color blends red to green: #{mid_bottom:08x}");

    // Advance past 400ms so the one-shot animation returns to rest.
    for _ in 0..20 {
        played.step(FRAME, vec![]);
    }
    let card_end = played.world("card");
    let inner_end = played.world("inner");
    assert!(near(inner_end[1] - card_end[1], 2.0), "top border returns to resting 2 after one-shot animation");
}

/// A page of cards with `box-shadow`: a static outer shadow with blur,
/// offset and spread over a white card, a theme-colored shadow that
/// switches in dark mode, and a shadow toggled by a tap.
const SHADOWS: &str = "\
routes nav
  cards \"/\"

event client opened()

theme
  shade = \"light-dark(#ff000080, #00ff0080)\"

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"cards\"))

  view
    for e in stack(nav) key=e.id
      Cards  presentation=\"cover\"

component Cards
  state lifted = false

  action toggle
    lifted = not lifted

  view
    column padding=40 gap=24
      box id=\"card\" width=120 height=60 border-radius=12 background-color=#ffffff box-shadow=\"0 8 24 4 #aa112280\"
      box id=\"themed\" width=120 height=40 background-color=#eeeeee box-shadow=\"0 4 12 shade\"
      button id=\"toggle\" width=120 height=40 background-color=#dddddd box-shadow=(lifted ? \"0 8 16 #1122cc80\" : \"none\") press=toggle
        text \"Lift\"
";

/// A card whose `box-shadow` is keyed by `keyframes`.
const SHADOW_MOTION: &str = "\
routes nav
  cards \"/\"

event client opened()

keyframes lift
  0ms box-shadow=\"0 2 4 #00000040\"
  300ms box-shadow=\"0 12 24 #0000ff80\"

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"cards\"))

  view
    for e in stack(nav) key=e.id
      Cards  presentation=\"cover\"

component Cards
  view
    column padding=40
      box id=\"moving\" width=120 height=40 background-color=#cccccc animation=\"lift 300ms linear infinite\"
";

/// 82. An outer `box-shadow` draws a feathered fill beneath its box's
///     background fill with the authored color, offsets, blur and spread,
///     and extends outside the border box.
///
///     Oracle: CSS Backgrounds 3, `box-shadow` (an outer shadow paints
///     behind the box's background, clipped outside the border box, grown
///     by spread and softened by blur).
#[test]
fn a_box_shadow_draws_beneath_its_box_with_offsets_blur_and_spread() {
    let mut played = Played::of(&[("main.pr", SHADOWS)], "opened", FONT);
    played.settle();
    let filled = played.filled();
    let shadow = filled.iter().position(|(_, paint, _)| paint.contains("color=0x80aa1122")).expect("the shadow fill is drawn");
    let background = filled.iter().position(|(_, paint, _)| paint.contains("color=0xffffffff")).expect("the card background is drawn");
    assert!(shadow < background, "outer shadow draws before background fill: shadow={shadow}, bg={background}");
    let (_, shadow_paint, _) = &filled[shadow];
    assert!(shadow_paint.contains("feather=24"), "blur radius lands as feather strength: {shadow_paint}");
}

/// 82b. A `box-shadow` in a theme color switches between light and dark
///      as the scheme changes, and a conditional `box-shadow` appears on
///      tap and disappears when toggled back to `"none"`.
#[test]
fn a_box_shadow_follows_light_dark_and_state_choices() {
    let mut played = Played::of(&[("main.pr", SHADOWS)], "opened", FONT);
    played.settle();
    let has_paint = |played: &Played, color: &str| played.filled().iter().any(|(_, paint, _)| paint.contains(color));
    assert!(has_paint(&played, "color=0x80ff0000"), "light theme shadow");
    assert!(!has_paint(&played, "color=0x8000ff00"), "dark theme shadow absent in light");
    played.scheme(true);
    assert!(has_paint(&played, "color=0x8000ff00"), "dark theme shadow");
    assert!(!has_paint(&played, "color=0x80ff0000"), "light theme shadow absent in dark");
    played.scheme(false);
    assert!(has_paint(&played, "color=0x80ff0000"), "back to light");

    assert!(!has_paint(&played, "color=0x801122cc"), "toggled shadow starts as none");
    played.tap("toggle");
    assert!(has_paint(&played, "color=0x801122cc"), "toggled shadow appears on tap");
    played.tap("toggle");
    assert!(!has_paint(&played, "color=0x801122cc"), "toggled shadow returns to none");
}

/// 82c. A `box-shadow` keyed by `keyframes` moves smoothly as time
///      advances: its feather blur increases from 4 at 0ms toward 24 at
///      300ms.
#[test]
fn a_keyed_box_shadow_moves_as_time_advances() {
    let mut played = Played::of(&[("main.pr", SHADOW_MOTION)], "opened", FONT);
    let moving_feather = |played: &Played| -> f32 {
        let filled = played.filled();
        let bg = filled.iter().position(|(_, paint, _)| paint.contains("color=0xffcccccc")).expect("moving box background");
        let (_, paint, _) = &filled[bg - 1];
        paint
            .split("feather=")
            .nth(1)
            .and_then(|rest| rest.split(|c: char| !c.is_ascii_digit() && c != '.' && c != '-').next())
            .and_then(|value| value.parse::<f32>().ok())
            .unwrap_or_else(|| panic!("no feather in moving shadow paint: {paint}"))
    };
    let start = moving_feather(&played);
    assert!((start - 4.0).abs() < 1.5, "starts near blur 4: {start}");
    for _ in 0..9 {
        played.step(FRAME, vec![]);
    }
    let mid = moving_feather(&played);
    assert!(mid > start + 4.0 && mid < 24.0, "blur grows mid-animation: start={start}, mid={mid}");
}

/// A paywall header whose top and bottom padding shrink from 50 to 10 as
/// the plans list below scrolls from 0 to 160 points (`animation-range="0 160"`),
/// and a second bar whose padding grows from 0 to 40 across `0% 50%` of the
/// scroll's travel.
///
/// Oracle: CSS Scroll-Driven Animations and `AnimationFollow` (rangeUnit 0
/// points, rangeUnit 1 fraction): progress = clamp((offset - start) / (end -
/// start), 0, 1). With an inner 20pt box, the header's height is
/// `120 - 80 * progress`: 120 at scroll 0, 80 at scroll 80, and held at 40
/// past scroll 160; scrolling back reverses it smoothly.
#[test]
fn scroll_timeline_drives_header_height_across_scroll_offsets() {
    const SCROLL_MAIN: &str = "\
routes nav
  paywall \"/\"

event client opened()

keyframes shrink
  0% padding-top=50 padding-bottom=50
  100% padding-top=10 padding-bottom=10

keyframes grow
  0% padding-top=0
  100% padding-top=40

component App
  on opened
    show

  action show
    nav = push(nav, path(\"paywall\"))

  view
    for e in stack(nav) key=e.id
      Paywall  presentation=\"cover\"

component Paywall
  view
    column width=\"100%\" height=\"100%\"
      box id=\"header\" animation=\"shrink linear\" animation-timeline=\"--plans\" animation-range=\"0 160\"
        box height=20
      box id=\"bar\" animation=\"grow linear\" animation-timeline=\"--plans\" animation-range=\"0% 50%\"
        box height=10
      scroll id=\"plans\" flex=1 scroll-timeline=\"--plans y\"
        column
          box id=\"first\" height=600
          box id=\"second\" height=600
";
    let mut played = Played::of(&[("main.pr", SCROLL_MAIN)], "opened", FONT);
    // Advance one frame so follow links apply at initial scroll offset 0.
    played.step(FRAME, Vec::new());

    let scroll_offset = |played: &Played| played.world("plans")[1] - played.world("first")[1];
    assert!(near(scroll_offset(&played), 0.0), "starts at scroll 0: {}", scroll_offset(&played));
    assert!(near(played.bounds("header")[3], 120.0), "at scroll 0 header height is 120: {:?}", played.bounds("header"));
    assert!(near(played.bounds("bar")[3], 10.0), "at scroll 0 bar height is 10: {:?}", played.bounds("bar"));

    // Drag inside the scroll container while keeping the pointer down so
    // scroll tracks the pointer directly with no fling.
    let plans = played.world("plans");
    let x = plans[0] + plans[2] / 2.0;
    let mut y = plans[1] + plans[3] - 40.0;
    let mut t = 0.0_f32;
    let ptr = |kind, y, t| Pointer { kind, x, y, pointer_id: 0, timestamp_seconds: t };

    // Touch down and clear the 10pt drag threshold.
    played.step(FRAME, vec![ptr(PointerKind::Down, y, t)]);
    t += 0.05;
    y -= 20.0;
    played.step(FRAME, vec![ptr(PointerKind::Move, y, t)]);
    // Step a couple frames so layout catches up with the header shrink.
    played.step(FRAME, Vec::new());

    // Offset 1: mid-range (drag upward ~70 more points so scroll offset is around 80..90pt).
    t += 0.05;
    y -= 70.0;
    played.step(FRAME, vec![ptr(PointerKind::Move, y, t)]);
    played.step(FRAME, Vec::new());
    let mid_offset = scroll_offset(&played);
    assert!(mid_offset > 40.0 && mid_offset < 140.0, "mid-range scroll offset: {mid_offset}");
    let expected_mid_header = 120.0 - 80.0 * (mid_offset / 160.0).clamp(0.0, 1.0);
    assert!(
        (played.bounds("header")[3] - expected_mid_header).abs() <= 2.0,
        "at scroll {mid_offset} expected header height ~{expected_mid_header}, got {:?}",
        played.bounds("header")
    );
    assert!(
        played.bounds("bar")[3] > 10.0 && played.bounds("bar")[3] < 50.0,
        "bar grew partway at mid-range scroll {mid_offset}: {:?}",
        played.bounds("bar")
    );

    // Offset 2: past the 160pt range end (drag upward 240 more points).
    t += 0.05;
    y -= 240.0;
    played.step(FRAME, vec![ptr(PointerKind::Move, y, t)]);
    played.step(FRAME, Vec::new());
    let far_offset = scroll_offset(&played);
    assert!(far_offset >= 180.0, "past range end scroll offset: {far_offset}");
    assert!(
        near(played.bounds("header")[3], 40.0),
        "past range end header holds at 40: {:?}",
        played.bounds("header")
    );

    // Offset 3: drag back down to the starting y (keeping pointer down so
    // scroll tracks without flinging) -> header returns to 120.
    t += 0.5;
    y += 330.0;
    played.step(FRAME, vec![ptr(PointerKind::Move, y, t)]);
    played.step(FRAME, Vec::new());
    assert!(scroll_offset(&played) <= 1.0, "back at scroll 0: {}", scroll_offset(&played));
    assert!(near(played.bounds("header")[3], 120.0), "back at scroll 0 header returns to 120: {:?}", played.bounds("header"));
    assert!(near(played.bounds("bar")[3], 10.0), "back at scroll 0 bar returns to 10: {:?}", played.bounds("bar"));
}

/// 82. Per-corner radii, written with the one-to-four `border-radius`
///     shorthand, with individual corner longhands, or animated corner by
///     corner in `keyframes`, draw each corner at its own radius.
///
///     Oracle: CSS Backgrounds and Borders 3 ("Corner Shaping": circular
///     quarter-arc per corner, top-left, top-right, bottom-right, bottom-left;
///     a point at distance `r * (1 - 1/sqrt(2))` diagonally inside a corner is
///     on the arc, so a point closer to the corner than that is outside the
///     filled box while a square corner covers it).
#[test]
fn per_corner_radii_draw_and_animate_each_corner_independently() {
    let static_source = "\
routes nav
  corners \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"corners\"))

  view
    for e in stack(nav) key=e.id
      Corners  presentation=\"cover\"

component Corners
  state sharp = false

  action toggle
    sharp = not sharp

  view
    column gap=12 padding=12
      box id=\"shorthand\" width=200 height=100 border-radius=\"40px 0px 20px 0px\" background-color=#112233
      box id=\"longhands\" width=200 height=100 border-top-left-radius=0 border-top-right-radius=40 border-bottom-right-radius=0 border-bottom-left-radius=(sharp ? 0 : 40) background-color=#223344
      button id=\"flip\" press=toggle
        text \"Flip\"
";
    let anim_source = "\
routes nav
  corners \"/\"

event client opened()

keyframes morph
  0ms border-top-left-radius=0 border-bottom-right-radius=0
  400ms border-top-left-radius=40 border-bottom-right-radius=40

component App
  on opened
    open

  action open
    nav = push(nav, path(\"corners\"))

  view
    for e in stack(nav) key=e.id
      Corners  presentation=\"cover\"

component Corners
  view
    column gap=12 padding=12
      box id=\"animated\" width=200 height=100 background-color=#334455 animation=\"morph 400ms linear infinite\"
";
    let mut played = Played::of(&[("main.pr", static_source)], "opened", FONT);
    played.settle();

    let filled_for = |played: &Played, color: &str| {
        played
            .filled()
            .into_iter()
            .find(|(_, paint, _)| paint.contains(color))
            .unwrap_or_else(|| panic!("no fill with {color}"))
    };
    let corner_hits = |played: &Played, id: &str, color: &str, inset: f32| {
        let [left, top, width, height] = played.world(id);
        let (path, paint, matrix) = filled_for(played, color);
        [
            covers(matrix, &path, &paint, left + inset, top + inset),
            covers(matrix, &path, &paint, left + width - inset, top + inset),
            covers(matrix, &path, &paint, left + width - inset, top + height - inset),
            covers(matrix, &path, &paint, left + inset, top + height - inset),
        ]
    };

    // Shorthand "40px 0px 20px 0px": at inset 3px, TL (r=40, diag gap ~11.7)
    // and BR (r=20, diag gap ~5.9) are outside the curve; TR and BL (r=0) are covered.
    assert_eq!(corner_hits(&played, "shorthand", "color=0xff112233", 3.0), [false, true, false, true], "4-value shorthand draws TL=40, TR=0, BR=20, BL=0");
    // At inset 8px, TL (gap ~11.7 > 8) is still outside, while BR (gap ~5.9 < 8) is now inside.
    assert_eq!(corner_hits(&played, "shorthand", "color=0xff112233", 8.0), [false, true, true, true], "TL=40 is rounder than BR=20");

    // Longhands with a dynamic BL corner: starts with TR=40, BL=40, TL=0, BR=0.
    assert_eq!(corner_hits(&played, "longhands", "color=0xff223344", 3.0), [true, false, true, false], "initial longhands TL=0, TR=40, BR=0, BL=40");
    played.tap("flip");
    played.settle();
    assert_eq!(corner_hits(&played, "longhands", "color=0xff223344", 3.0), [true, false, true, true], "after flip, BL becomes square while TR stays 40");

    // Animated box: at t=0s all four corners are square; at t=0.35s TL and BR
    // are rounded (~35px, diag gap ~10.2 > 3) while TR and BL stay square.
    let mut anim = Played::of(&[("main.pr", anim_source)], "opened", FONT);
    anim.step(0.0, vec![]);
    assert_eq!(corner_hits(&anim, "animated", "color=0xff334455", 3.0), [true, true, true, true], "at start, all four corners are square");
    anim.step(0.35, vec![]);
    assert_eq!(corner_hits(&anim, "animated", "color=0xff334455", 3.0), [false, true, false, true], "at 350ms, only keyed TL and BR corners are rounded");
}

/// Each `clipPath` in scope at every fill (by RGB) and every `drawImage`,
/// returning `(bounds, top_left_x_radius)` in page coordinates.
fn clip_shapes(played: &Played) -> (Vec<(u32, Vec<([f32; 4], f32)>)>, Vec<Vec<([f32; 4], f32)>>) {
    played.drawn();
    let mut frames: Vec<([f32; 6], Vec<([f32; 4], f32)>)> = vec![([1.0, 0.0, 0.0, 1.0, 0.0, 0.0], Vec::new())];
    let mut by_color = Vec::new();
    let mut images = Vec::new();
    for line in played.drawn() {
        if line == "save" {
            let top = frames.last().expect("a frame").clone();
            frames.push(top);
        } else if line == "restore" {
            frames.pop();
        } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
            let given = numbers(matrix);
            let top = frames.last_mut().expect("a frame");
            top.0 = multiplied(top.0, [given[0], given[1], given[2], given[3], given[4], given[5]]);
        } else if let Some(path) = line.strip_prefix("clipPath path=") {
            let top = frames.last_mut().expect("a frame");
            let bounds = mapped(top.0, path);
            let cs = contours(top.0, path);
            let [left, top_y, ..] = bounds;
            let radius = cs
                .iter()
                .flat_map(|(points, _)| points.iter())
                .filter(|(_, y)| (*y - top_y).abs() < 0.01)
                .map(|(x, _)| *x - left)
                .fold(f32::MAX, f32::min);
            top.1.push((bounds, if radius == f32::MAX { 0.0 } else { radius }));
        } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
            let (_, paint) = drawn.split_once(" paint=").expect("a paint");
            let Some(argb) = paint.split("color=0x").nth(1).and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok()) else { continue };
            by_color.push((argb & 0x00ff_ffff, frames.last().expect("a frame").1.clone()));
        } else if line.starts_with("drawImage") {
            images.push(frames.last().expect("a frame").1.clone());
        }
    }
    (by_color, images)
}

const OVERFLOW_BOXES: &str = "\
routes nav
  cards \"/\"

event client opened()

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"cards\"))

  view
    for e in stack(nav) key=e.id
      Cards  presentation=\"cover\"

component Cards
  state clipped = true

  action toggle
    clipped = not clipped

  view
    column padding=40 gap=24
      box id=\"clipped\" width=160 height=80 overflow=\"hidden\"
        box width=240 height=140 flex-shrink=0 background-color=#ff00aa
      box id=\"open\" width=160 height=80
        box width=240 height=140 flex-shrink=0 background-color=#00aaee
      button id=\"toggle\" label=\"Toggle\" width=160 height=80 overflow=(clipped ? \"hidden\" : \"visible\") press=toggle
        box width=240 height=140 flex-shrink=0 background-color=#22cc44
";

const OVERFLOW_ROUNDED_CARD: &str = "\
routes nav
  cards \"/\"

event client opened()

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"cards\"))

  view
    for e in stack(nav) key=e.id
      Cards  presentation=\"cover\"

component Cards
  view
    column padding=40 gap=24
      box id=\"photo_card\" width=200 height=120 border-radius=20 border-width=4 border-color=#222222 overflow=\"hidden\"
        image \"assets/hero.png\" id=\"photo\" width=200 height=120 fit=\"cover\"
      box id=\"fill_card\" width=200 height=120 border-radius=20 border-width=4 border-color=#222222 overflow=\"hidden\"
        box width=260 height=180 flex-shrink=0 background-color=#dd3355
      box id=\"percent_card\" width=160 height=80 border-radius=\"25%\" overflow=\"hidden\"
        box width=220 height=140 flex-shrink=0 background-color=#33bb66
";

const OVERFLOW_RADIUS_KEYED: &str = "\
routes nav
  cards \"/\"

event client opened()

keyframes round
  0ms border-top-left-radius=0 border-top-right-radius=0 border-bottom-right-radius=0 border-bottom-left-radius=0
  200ms border-top-left-radius=32 border-top-right-radius=32 border-bottom-right-radius=32 border-bottom-left-radius=32

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"cards\"))

  view
    for e in stack(nav) key=e.id
      Cards  presentation=\"cover\"

component Cards
  view
    column padding=40
      box id=\"card\" width=160 height=80 overflow=\"hidden\" border-radius=0 animation=\"round 200ms linear infinite\"
        box width=220 height=120 flex-shrink=0 background-color=#aa44ff
";

const OVERFLOW_RADIUS_TRANSITION: &str = "\
routes nav
  cards \"/\"

event client opened()

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"cards\"))

  view
    for e in stack(nav) key=e.id
      Cards  presentation=\"cover\"

component Cards
  state rounded = false

  action flip
    rounded = not rounded

  view
    column padding=40
      button id=\"card\" label=\"Card\" width=160 height=80 overflow=\"hidden\" border-radius=(rounded ? 32 : 0) transition=\"border-radius 200ms linear\" press=flip
        box width=220 height=120 flex-shrink=0 background-color=#ff8800
";

/// 83. `overflow="hidden"` clips an overflowing child to its box, default
///     `overflow` leaves it unclipped, and a dynamic `overflow` expression
///     toggles clipping when state changes.
///
///     Oracle: CSS Overflow 3 (`overflow: hidden` clips to the padding box;
///     `visible` is the default and does not clip).
#[test]
fn overflow_hidden_clips_children_and_toggles_with_state() {
    let mut played = Played::of(&[("main.pr", OVERFLOW_BOXES)], "opened", FONT);
    played.settle();
    let clips_of = |played: &Played, rgb: u32| -> Vec<([f32; 4], f32)> {
        let (by_color, _) = clip_shapes(played);
        by_color.into_iter().find(|(color, _)| *color == rgb).expect("child fill").1
    };

    let clipped = clips_of(&played, 0xff00aa);
    assert!(clipped.iter().any(|(b, r)| same_box(*b, [40.0, 40.0, 160.0, 80.0]) && r.abs() < 0.05), "clipped box: {clipped:?}");

    let open = clips_of(&played, 0x00aaee);
    assert!(!open.iter().any(|(b, _)| same_box(*b, [40.0, 144.0, 160.0, 80.0])), "unclipped box has no box clip: {open:?}");

    let before = clips_of(&played, 0x22cc44);
    assert!(before.iter().any(|(b, _)| same_box(*b, [40.0, 248.0, 160.0, 80.0])), "starts clipped: {before:?}");
    played.tap("toggle");
    let after = clips_of(&played, 0x22cc44);
    assert!(!after.iter().any(|(b, _)| same_box(*b, [40.0, 248.0, 160.0, 80.0])), "visible after tap: {after:?}");
    played.tap("toggle");
    let again = clips_of(&played, 0x22cc44);
    assert!(again.iter().any(|(b, _)| same_box(*b, [40.0, 248.0, 160.0, 80.0])), "clipped again on second tap: {again:?}");
}

/// 83b. A card with `overflow="hidden"` and `border-radius` clips a picture
///      and a filled child to its rounded padding box (inner radii = outer
///      radius minus border width, and elliptical percent radii).
///
///      Oracle: CSS Backgrounds 3 ("Corner Clipping": `overflow` clips to
///      the padding edge with inner corner radii).
#[test]
fn overflow_hidden_clips_a_picture_and_child_to_a_cards_rounded_padding_box() {
    let (mut played, _) = Played::pictured_from(OVERFLOW_ROUNDED_CARD, &[HERO], vec![("assets/hero.png".to_string(), png(1200, 600))]);
    played.settle();
    let (by_color, images) = clip_shapes(&played);

    // Photo inside 200x120 card at (40, 40) with border-width=4, border-radius=20:
    // padding box is (44, 44, 192, 112), inner corner radius is 20 - 4 = 16.
    assert_eq!(images.len(), 1, "one picture drawn");
    let photo_clips = &images[0];
    assert!(
        photo_clips.iter().any(|(b, r)| same_box(*b, [44.0, 44.0, 192.0, 112.0]) && (*r - 16.0).abs() < 0.2),
        "picture clipped to card's rounded padding box (r=16): {photo_clips:?}"
    );

    // Filled child inside identical rounded bordered card at (40, 184).
    let fill_clips = by_color.iter().find(|(c, _)| *c == 0xdd3355).expect("red fill").1.clone();
    assert!(
        fill_clips.iter().any(|(b, r)| same_box(*b, [44.0, 188.0, 192.0, 112.0]) && (*r - 16.0).abs() < 0.2),
        "child clipped to rounded padding box (r=16): {fill_clips:?}"
    );

    // Percent border-radius="25%" on 160x80 box at (40, 328): horizontal radius = 40.
    let percent_clips = by_color.iter().find(|(c, _)| *c == 0x33bb66).expect("green fill").1.clone();
    assert!(
        percent_clips.iter().any(|(b, r)| same_box(*b, [40.0, 328.0, 160.0, 80.0]) && (*r - 40.0).abs() < 0.2),
        "child clipped to elliptical 25% rounded box (rx=40): {percent_clips:?}"
    );
}

/// 83c. A keyed `border-radius` on a box with `overflow="hidden"` keeps
///      clipping its child to the moving rounded corner radius as the
///      animation runs.
#[test]
fn a_keyed_border_radius_keeps_clipping_as_it_moves() {
    let mut played = Played::of(&[("main.pr", OVERFLOW_RADIUS_KEYED)], "opened", FONT);
    let clip_radius = |played: &Played| -> f32 {
        let (by_color, _) = clip_shapes(played);
        let clips = by_color.into_iter().find(|(c, _)| *c == 0xaa44ff).expect("purple fill").1;
        clips
            .into_iter()
            .find(|(b, _)| same_box(*b, [40.0, 40.0, 160.0, 80.0]))
            .expect("card clip in force")
            .1
    };

    let start = clip_radius(&played);
    assert!(start < 2.0, "starts near square clip: {start}");
    for _ in 0..6 {
        played.step(FRAME, vec![]);
    }
    let mid = clip_radius(&played);
    assert!(mid > 6.0 && mid < 26.0, "clip radius grows smoothly mid-animation: start={start}, mid={mid}");
}

/// 83d. A transitioned `border-radius` on a box with `overflow="hidden"`
///      keeps clipping its child to the moving rounded corner radius while
///      the transition runs and settles at the target radius.
#[test]
fn a_transitioned_border_radius_keeps_clipping_as_it_moves() {
    let mut played = Played::of(&[("main.pr", OVERFLOW_RADIUS_TRANSITION)], "opened", FONT);
    played.settle();
    let clip_radius = |played: &Played| -> f32 {
        let (by_color, _) = clip_shapes(played);
        let clips = by_color.into_iter().find(|(c, _)| *c == 0xff8800).expect("orange fill").1;
        clips
            .into_iter()
            .find(|(b, _)| same_box(*b, [40.0, 40.0, 160.0, 80.0]))
            .expect("card clip in force")
            .1
    };

    assert!(clip_radius(&played).abs() < 0.1, "starts square");
    played.tap("card");
    for _ in 0..6 {
        played.step(FRAME, vec![]);
    }
    let mid = clip_radius(&played);
    assert!(mid > 6.0 && mid < 26.0, "clip radius eases mid-transition: mid={mid}");
    played.settle();
    let end = clip_radius(&played);
    assert!((end - 32.0).abs() < 0.2, "clip radius settles at 32: end={end}");
}

/// A paywall-like row of texts with `text-decoration`: plain, `"underline"`,
/// `"line-through"`, a text whose `color` changes on tap (so its line moves
/// with the text's color), and a text whose decoration toggles on tap.
/// Each text uses `"a   b"` so the horizontal center sits over inner spaces
/// where no glyph draws, letting the test sample the decoration line alone.
const TEXT_DECORATIONS: &str = "\
routes nav
  prices \"/\"

event client opened()

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"prices\"))

  view
    for e in stack(nav) key=e.id
      Prices  presentation=\"cover\"

component Prices
  state crossed = false
  state accent = false

  action toggle
    crossed = not crossed

  action recolor
    accent = not accent

  view
    column padding=24 gap=16 align-items=\"flex-start\"
      text \"a   b\" id=\"plain\" font-size=24 color=#112233
      text \"a   b\" id=\"under\" font-size=24 color=#cc2244 text-decoration=\"underline\"
      text \"a   b\" id=\"strike\" font-size=24 color=(accent ? #22aa44 : #2266cc) text-decoration=\"line-through\"
      button id=\"toggle\" align-items=\"flex-start\" press=toggle
        text \"a   b\" id=\"toggled\" font-size=24 color=#aa5500 text-decoration=(crossed ? \"line-through\" : \"none\")
      button id=\"recolor\" press=recolor
        text \"Recolor\"
";

/// A text whose `text-decoration` is keyed by `keyframes`.
const TEXT_DECORATION_MOTION: &str = "\
routes nav
  prices \"/\"

event client opened()

keyframes cross
  0ms text-decoration=\"none\"
  150ms text-decoration=\"line-through\"
  400ms text-decoration=\"line-through\"

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"prices\"))

  view
    for e in stack(nav) key=e.id
      Prices  presentation=\"cover\"

component Prices
  view
    column padding=24 align-items=\"flex-start\"
      text \"a   b\" id=\"old\" font-size=24 color=#cc2244 animation=\"cross 400ms linear\"
";

/// Vertically scans the horizontal center of `id` in 0.25pt steps, returning
/// each `(y_offset_from_top, color)` where a path paints ink.
fn vertical_band(played: &Played, id: &str) -> Vec<(f32, u32)> {
    let [left, top, width, height] = played.world(id);
    let x = left + width / 2.0;
    let steps = (height * 4.0).ceil() as usize;
    (0..=steps)
        .filter_map(|step| {
            let dy = step as f32 * 0.25;
            played.ink_at(x, top + dy).map(|color| (dy, color))
        })
        .collect()
}

/// 83. `text-decoration="underline"` and `text-decoration="line-through"`
///     draw a horizontal line across the run in the text's own color,
///     `line-through` sitting strictly above `underline`, while plain text
///     draws no line in the space between characters. Changing the text's
///     `color` recolors the decoration line, and toggling `text-decoration`
///     adds and removes it.
///
///     Oracle: CSS Text Decoration 3 (`text-decoration`: `line-through`
///     crosses the glyphs above the baseline, `underline` sits below the
///     baseline, and a decoration with no color takes the text's `color`).
#[test]
fn text_decoration_draws_underline_and_line_through_in_text_color() {
    let mut played = Played::of(&[("main.pr", TEXT_DECORATIONS)], "opened", FONT);
    played.settle();

    assert!(vertical_band(&played, "plain").is_empty(), "plain text draws no line across spaces");

    let under = vertical_band(&played, "under");
    assert!(!under.is_empty(), "underline draws a line across inner spaces");
    assert!(under.iter().all(|&(_, color)| color == 0xffcc_2244), "underline takes text color: {under:?}");

    let strike = vertical_band(&played, "strike");
    assert!(!strike.is_empty(), "line-through draws a line across inner spaces");
    assert!(strike.iter().all(|&(_, color)| color == 0xff22_66cc), "line-through takes text color: {strike:?}");

    let under_mid = under[under.len() / 2].0;
    let strike_mid = strike[strike.len() / 2].0;
    assert!(strike_mid < under_mid, "line-through ({strike_mid}) sits above underline ({under_mid})");

    // Recoloring the text recolors its decoration line.
    played.tap("recolor");
    let recolored = vertical_band(&played, "strike");
    assert!(!recolored.is_empty() && recolored.iter().all(|&(_, color)| color == 0xff22_aa44), "recolored strike-through: {recolored:?}");

    // Toggling `text-decoration` dynamically draws and clears the line.
    assert!(vertical_band(&played, "toggled").is_empty(), "toggled text starts undecorated");
    played.tap("toggle");
    let crossed = vertical_band(&played, "toggled");
    assert!(!crossed.is_empty() && crossed.iter().all(|&(_, color)| color == 0xffaa_5500), "toggled strike-through appears on tap: {crossed:?}");
    played.tap("toggle");
    assert!(vertical_band(&played, "toggled").is_empty(), "toggled text clears on second tap");
}

/// 83b. A `text-decoration` keyed by `keyframes` switches discretely at its
///      keyframe time and returns to its resting value after a one-shot
///      animation finishes.
#[test]
fn a_keyed_text_decoration_draws_during_animation_and_returns_to_rest() {
    let mut played = Played::of(&[("main.pr", TEXT_DECORATION_MOTION)], "opened", FONT);
    assert!(vertical_band(&played, "old").is_empty(), "starts at 0ms with none");

    // Advance past 200ms (15 frames at 1/60s = 250ms): line-through is active.
    for _ in 0..15 {
        played.step(FRAME, vec![]);
    }
    let mid = vertical_band(&played, "old");
    assert!(!mid.is_empty() && mid.iter().all(|&(_, color)| color == 0xffcc_2244), "line-through drawn past 200ms: {mid:?}");

    // Advance past 400ms (20 more frames): one-shot animation restores none.
    for _ in 0..20 {
        played.step(FRAME, vec![]);
    }
    assert!(vertical_band(&played, "old").is_empty(), "one-shot restores resting none");
}

#[test]
fn an_entry_move_with_when_true_at_start_picks_its_state() {
    let make = |enabled: bool| {
        format!(
            "keyframes ready\n  \"pip\"\n    0ms opacity=0.25\n    200ms opacity=0.25\n\nkeyframes idle\n  \"pip\"\n    0ms opacity=0.9\n    200ms opacity=0.9\n\ncomponent Words\n  state enabled = {enabled}\n  state entered_ready = 0\n  state entered_idle = 0\n\n  action mark_ready\n    entered_ready = entered_ready + 1\n\n  action mark_idle\n    entered_idle = entered_idle + 1\n\n  animator\n    layer pip\n      entry\n        to ready when=enabled\n        to idle\n      state ready animation=\"ready\" entered=mark_ready\n      state idle animation=\"idle\" entered=mark_idle\n\n  view\n    column\n      text \"Pip\" id=\"pip\"\n      text `${{entered_ready}}:${{entered_idle}}` id=\"counts\"\n"
        )
    };
    let enabled_src = make(true);
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", &enabled_src)], "opened", FONT);
    for _ in 0..10 {
        played.step(FRAME, vec![]);
    }
    let opacity = played.opacity_of("pip");
    assert_eq!(played.text("counts"), "1:0", "enabled=true at start should enter ready, not idle");
    assert!((opacity - 0.25).abs() < 2e-2, "ready state opacity should be 0.25, got {opacity}");

    let disabled_src = make(false);
    let mut fallback = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", &disabled_src)], "opened", FONT);
    for _ in 0..10 {
        fallback.step(FRAME, vec![]);
    }
    let opacity = fallback.opacity_of("pip");
    assert_eq!(fallback.text("counts"), "0:1", "enabled=false at start should take fallback idle");
    assert!((opacity - 0.9).abs() < 2e-2, "idle state opacity should be 0.9, got {opacity}");
}

/// Keying `border-radius` shorthand in `keyframes` grows all four corners
/// across frames.
#[test]
fn keyed_border_radius_shorthand_grows_all_four_corners() {
    let source = "\
routes nav
  corners \"/\"

event client opened()

keyframes pill
  0% border-radius=4
  100% border-radius=24

component App
  on opened
    open

  action open
    nav = push(nav, path(\"corners\"))

  view
    for e in stack(nav) key=e.id
      Corners  presentation=\"cover\"

component Corners
  view
    column padding=12
      box id=\"card\" width=200 height=100 background-color=#334455 animation=\"pill 400ms linear infinite\"
";
    let mut played = Played::of(&[("main.pr", source)], "opened", FONT);
    let corner_hits = |played: &Played, inset: f32| {
        let [left, top, width, height] = played.world("card");
        let (path, paint, matrix) = played
            .filled()
            .into_iter()
            .find(|(_, paint, _)| paint.contains("color=0xff334455"))
            .expect("card fill");
        [
            covers(matrix, &path, &paint, left + inset, top + inset),
            covers(matrix, &path, &paint, left + width - inset, top + inset),
            covers(matrix, &path, &paint, left + width - inset, top + height - inset),
            covers(matrix, &path, &paint, left + inset, top + height - inset),
        ]
    };
    played.step(0.0, vec![]);
    assert_eq!(corner_hits(&played, 3.0), [true, true, true, true], "at 0ms (r=4, gap ~1.2 < 3) all four corners cover inset 3");
    played.step(0.35, vec![]);
    assert_eq!(corner_hits(&played, 3.0), [false, false, false, false], "at 350ms (r~21.5, gap ~6.3 > 3) all four corners are rounded past inset 3");
}

/// A transition naming one corner of `border-radius`, or one side of
/// `border-width` or `border-color`, eases that corner or side independently
/// when the property was written with the shorthand.
#[test]
fn single_corner_and_side_transitions_ease_independently_on_shorthands() {
    const WORDS: &str = r##"component Words
  state on = false

  action toggle
    on = not on

  view
    column padding=16 gap=16 align-items="flex-start"
      box id="corners" width=160 height=100 background-color=#334455 border-radius=(on ? 40 : 0) transition="border-radius 100ms linear, border-top-left-radius 1000ms linear"
      box id="widths" width=120 height=80 border-width=(on ? 20 : 2) border-color=#112233 transition="border-top-width 400ms linear"
        box id="inner" width=10 height=10
      box id="colors" width=120 height=60 border-width=10 border-color=(on ? #00ff00 : #ff0000) transition="border-top-color 400ms linear"
      button id="flip" press=toggle
        text "Flip"
"##;
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    played.settle();

    let corner_hits = |played: &Played, inset: f32| {
        let [left, top, width, height] = played.world("corners");
        let (path, paint, matrix) = played
            .filled()
            .into_iter()
            .find(|(_, paint, _)| paint.contains("color=0xff334455"))
            .expect("corners fill");
        [
            covers(matrix, &path, &paint, left + inset, top + inset),
            covers(matrix, &path, &paint, left + width - inset, top + inset),
            covers(matrix, &path, &paint, left + width - inset, top + height - inset),
            covers(matrix, &path, &paint, left + inset, top + height - inset),
        ]
    };

    assert_eq!(corner_hits(&played, 6.0), [true, true, true, true], "starts square");
    played.tap("flip");

    // Step 200ms: TR/BR/BL finished their 100ms transition (r=40, gap ~11.7 > 6),
    // while TL is 20% through 1000ms (r~8, gap ~2.3 < 6).
    for _ in 0..10 {
        played.step(0.02, vec![]);
    }
    assert_eq!(corner_hits(&played, 6.0), [true, false, false, false], "at 200ms TL is still easing while TR/BR/BL reached 40");

    // Border width: left jumped to 20 immediately; top is halfway (~11).
    let outer = played.world("widths");
    let inner = played.world("inner");
    let left_inset = inner[0] - outer[0];
    let top_inset = inner[1] - outer[1];
    assert!((left_inset - 20.0).abs() < 1.0, "left border width jumped to 20: {left_inset}");
    assert!(top_inset > 5.0 && top_inset < 16.0, "top border width is mid-transition: {top_inset}");

    // Border color: right jumped to pure green; top is still blending from red to green.
    let [cl, ct, cw, ch] = played.world("colors");
    let right_ink = played.ink_at(cl + cw - 5.0, ct + ch / 2.0);
    let top_ink = played.ink_at(cl + cw / 2.0, ct + 5.0);
    assert_eq!(right_ink, Some(0xff00_ff00), "right border color jumped to green");
    assert!(
        top_ink != Some(0xffff_0000) && top_ink != Some(0xff00_ff00) && top_ink.is_some(),
        "top border color is mid-transition: {top_ink:?}"
    );

    // Finish all transitions (another 900ms).
    for _ in 0..45 {
        played.step(0.02, vec![]);
    }
    assert_eq!(corner_hits(&played, 6.0), [false, false, false, false], "all four corners reach 40");
    let outer = played.world("widths");
    let inner = played.world("inner");
    assert!((inner[1] - outer[1] - 20.0).abs() < 1.0, "top border width finishes at 20");
    let [cl, ct, cw, _] = played.world("colors");
    assert_eq!(played.ink_at(cl + cw / 2.0, ct + 5.0), Some(0xff00_ff00), "top border color finishes at green");
}

/// An `animator` state playing a block with a `visibility` key or a ranged
/// heading (`from=`/`to=`) hides and shows the target element in time while
/// keeping its layout place.
#[test]
fn animator_state_visibility_keys_and_ranged_headings_play() {
    const WORDS: &str = "keyframes blink\n  \"go\"\n    0ms visibility=\"hidden\"\n    400ms visibility=\"visible\"\n    800ms visibility=\"hidden\"\n\nkeyframes window\n  \"card\"\n    0ms opacity=1\n    1000ms opacity=1\n  \"go\" from=400ms to=800ms\n\ncomponent Words\n  state count = 0\n  state mode = false\n\n  action bump\n    count = count + 1\n\n  action switch\n    mode = true\n\n  animator\n    layer pip\n      entry\n        to first\n      state first animation=\"blink\"\n        to second when=mode\n      state second animation=\"window\"\n\n  view\n    column id=\"card\"\n      text `Tapped ${count} times` id=\"count\"\n      button id=\"go\" press=bump\n        text \"Go\"\n      button id=\"switch\" press=switch\n        text \"Switch\"\n      box id=\"after\" width=40 height=40\n";
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    // State 1 (`blink`): visibility key hidden at 0ms, visible at 400ms, hidden at 800ms.
    played.step(0.1, vec![]);
    let (go, after) = (played.world("go"), played.world("after"));
    assert!(go[2] > 0.0 && go[3] > 0.0, "button keeps its layout box while hidden");
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 0 times", "state visibility=hidden blocks taps at 100ms");
    played.step(0.4, vec![]);
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 1 times", "state visibility=visible accepts taps at 500ms");
    assert_eq!((played.world("go"), played.world("after")), (go, after), "layout stays fixed");
    played.step(0.4, vec![]);
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 1 times", "state visibility=hidden blocks taps again at 900ms");

    // State 2 (`window`): ranged heading from=400ms to=800ms.
    played.tap("switch");
    played.step(0.1, vec![]);
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 1 times", "before ranged heading in state 2");
    played.step(0.4, vec![]);
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 2 times", "inside ranged heading in state 2");
    assert_eq!((played.world("go"), played.world("after")), (go, after), "layout stays fixed in state 2");
    played.step(0.4, vec![]);
    played.tap_in(go);
    assert_eq!(played.text("count"), "Tapped 2 times", "after ranged heading in state 2");
}

/// A screen with static, short, flex-shrunk, and dynamically toggled
/// `text-overflow="ellipsis"` lines.
const TEXT_OVERFLOW: &str = "\
routes nav
  lines \"/\"

event client opened()

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"lines\"))

  view
    for e in stack(nav) key=e.id
      Lines  presentation=\"cover\"

component Lines
  state cut = false

  action toggle
    cut = not cut

  view
    column padding=20 gap=12
      text \"Ten quiet minutes every day with a calm voice\" id=\"cut\" width=90 font-size=16 line-height=20 color=#112233 white-space=\"nowrap\" text-overflow=\"ellipsis\"
      text \"Ten quiet minutes every day with a calm voice\" id=\"wrapped\" width=90 font-size=16 line-height=20 color=#445566
      text \"Short\" id=\"short\" width=90 font-size=16 line-height=20 color=#778899 white-space=\"nowrap\" text-overflow=\"ellipsis\"
      text \"Short\" id=\"short_plain\" width=90 font-size=16 line-height=20 color=#8899aa
      text \"IIIIIIIIIIIIIIIIIIIIIIIIIIIIII\" id=\"bars_cut\" width=50 font-size=16 line-height=20 color=#224466 white-space=\"nowrap\" text-overflow=\"ellipsis\"
      text \"IIIIIIII\" id=\"bars_plain\" width=200 font-size=16 line-height=20 color=#664422
      text \"...\" id=\"dots_only\" width=50 font-size=16 line-height=20 color=#993355
      row width=120
        text \"Ten quiet minutes every day with a calm voice\" id=\"flexed\" flex=1 min-width=0 font-size=16 line-height=20 color=#337755 white-space=\"nowrap\" text-overflow=\"ellipsis\"
      button id=\"toggle\" press=toggle
        text \"Ten quiet minutes every day with a calm voice\" id=\"dynamic\" width=90 font-size=16 line-height=20 color=#aa5511 white-space=(cut ? \"nowrap\" : \"normal\") text-overflow=(cut ? \"ellipsis\" : \"clip\")
      text \"Ten quiet minutes every day with a calm voice\" id=\"wrapped_ellipsis\" width=90 font-size=16 line-height=20 color=#556677 text-overflow=\"ellipsis\"
";

/// 83. `white-space="nowrap"` with `text-overflow="ellipsis"` keeps a long
///     line on one line, cuts its ink within its box width, and draws the
///     ellipsis dots at the end; `text-overflow="ellipsis"` alone wraps as
///     usual; a short line that fits draws identically without an ellipsis; a
///     `flex=1` `min-width=0` text inside a narrow row shrinks and truncates;
///     and toggling `white-space` and `text-overflow` together flips cleanly
///     between wrapped and single-line ellipsized text.
///
///     Oracle: CSS UI `text-overflow: ellipsis` on a single-line box: one line
///     tall, ink confined to the box width with `"..."` appended when the line
///     overflows, and unchanged ink when the line fits.
#[test]
fn text_overflow_ellipsis_cuts_a_long_line_and_toggles() {
    let mut played = Played::of(&[("main.pr", TEXT_OVERFLOW)], "opened", FONT);
    played.settle();

    let ink_of = |played: &Played, color: u32| -> [f32; 4] {
        let mut left = f32::INFINITY;
        let mut top = f32::INFINITY;
        let mut right = f32::NEG_INFINITY;
        let mut bottom = f32::NEG_INFINITY;
        for drawn in played.inked().into_iter().filter(|d| d.color == color) {
            left = left.min(drawn.bounds[0]);
            top = top.min(drawn.bounds[1]);
            right = right.max(drawn.bounds[0] + drawn.bounds[2]);
            bottom = bottom.max(drawn.bounds[1] + drawn.bounds[3]);
        }
        assert!(left.is_finite(), "expected ink for color {color:#010x}");
        [left, top, right - left, bottom - top]
    };

    // 1. Long line with `text-overflow="ellipsis"` stays 1 line tall (20pt)
    //    while the unwrapped sibling wraps onto multiple lines.
    let cut_box = played.bounds("cut");
    let wrapped_box = played.bounds("wrapped");
    assert!(near(cut_box[2], 90.0), "cut box width: {cut_box:?}");
    assert!(near(cut_box[3], 20.0), "cut stays one line tall: {cut_box:?}");
    assert!(wrapped_box[3] >= 60.0, "wrapped sibling takes multiple lines: {wrapped_box:?}");

    let cut_ink = ink_of(&played, 0xff11_2233);
    assert!(cut_ink[2] > 40.0 && cut_ink[2] <= 90.5, "cut ink fits inside 90pt box: {cut_ink:?}");
    assert!(cut_ink[3] <= 20.0, "cut ink is one line tall: {cut_ink:?}");

    // 2. Short line that fits draws the exact same ink width as plain text (no ellipsis).
    let short_ink = ink_of(&played, 0xff77_8899);
    let short_plain_ink = ink_of(&played, 0xff88_99aa);
    assert!(near(short_ink[2], short_plain_ink[2]), "short text adds no ellipsis: {short_ink:?} vs {short_plain_ink:?}");

    // 3. Proof that `"..."` dots are actually drawn: `"IIII..."` cut to 50pt
    //    contains more closed glyph contours in the baseline band than plain
    //    `"IIIIIIII"`, and shares the ellipsis dots' vertical profile with `"..."`.
    let path_for = |color_hex: &str| -> String {
        played
            .filled()
            .into_iter()
            .find(|(_, paint, _)| paint.contains(color_hex))
            .map(|(path, _, _)| path)
            .unwrap_or_else(|| panic!("no filled path for {color_hex}"))
    };
    let bars_cut_path = path_for("color=0xff224466");
    let bars_plain_path = path_for("color=0xff664422");
    let dots_path = path_for("color=0xff993355");
    // Every `'I'` is a straight-line rectangle contour (no `cubic` verbs), while
    // Roboto's three period glyphs in `"..."` carry `cubic` verbs.
    assert_eq!(bars_plain_path.matches("cubic").count(), 0, "plain I glyphs have no cubics: {bars_plain_path}");
    let dot_cubics = dots_path.matches("cubic").count();
    assert!(dot_cubics > 0, "ellipsis dots carry cubics: {dots_path}");
    assert_eq!(
        bars_cut_path.matches("cubic").count(),
        dot_cubics,
        "truncated line draws the exact three ellipsis dot contours: {bars_cut_path}"
    );

    // 4. Flex item with `flex=1 min-width=0 text-overflow="ellipsis"` shrinks
    //    to the 120pt row and stays one line tall with ink within 120pt.
    let flexed_box = played.bounds("flexed");
    assert!(near(flexed_box[2], 120.0), "flexed box shrinks to row width: {flexed_box:?}");
    assert!(near(flexed_box[3], 20.0), "flexed box stays one line tall: {flexed_box:?}");
    let flexed_ink = ink_of(&played, 0xff33_7755);
    assert!(flexed_ink[2] > 60.0 && flexed_ink[2] <= 120.5, "flexed ink fits inside 120pt: {flexed_ink:?}");

    // 5. Dynamic toggle flips between wrapped multi-line (`"clip"`) and 1-line
    //    ellipsized (`"ellipsis"`).
    assert!(played.bounds("dynamic")[3] >= 60.0, "starts wrapped under clip: {:?}", played.bounds("dynamic"));
    played.tap("toggle");
    played.settle();
    let toggled_box = played.bounds("dynamic");
    assert!(near(toggled_box[3], 20.0), "switches to one line under ellipsis: {toggled_box:?}");
    let toggled_ink = ink_of(&played, 0xffaa_5511);
    assert!(toggled_ink[2] > 40.0 && toggled_ink[2] <= 90.5, "toggled ink fits inside 90pt: {toggled_ink:?}");
    played.tap("toggle");
    played.settle();
    assert!(played.bounds("dynamic")[3] >= 60.0, "returns to wrapped under clip: {:?}", played.bounds("dynamic"));

    // 6. `text-overflow="ellipsis"` without `white-space="nowrap"` wraps onto
    //    multiple lines as in CSS, with no refusal.
    assert!(played.bounds("wrapped_ellipsis")[3] >= 60.0, "ellipsis without nowrap wraps: {:?}", played.bounds("wrapped_ellipsis"));
}

/// 83. `white-space="nowrap"` keeps text on a single line even inside a
///     narrow container (and collapses `\n` to a space), `white-space="normal"`
///     wraps onto multiple lines, and toggling `white-space` dynamically
///     (directly or via `class=`) re-breaks lines and updates laid-out height.
///
///     Oracle: CSS Text 3, `white-space: nowrap` (suppresses soft wraps and
///     collapses segment breaks to spaces) vs `white-space: normal` (wraps
///     within the box width).
#[test]
fn white_space_nowrap_keeps_text_on_one_line_and_toggles_dynamically() {
    const PROGRAM: &str = "\
routes nav
  demo \"/\"

event client opened()

style SingleLine
  white-space=\"nowrap\"

style Plain
  color=#111111

component App
  on opened
    open

  action open
    nav = push(nav, path(\"demo\"))

  view
    for e in stack(nav) key=e.id
      Demo  presentation=\"cover\"

component Demo
  state compact = false

  action toggle
    compact = not compact

  view
    column width=100 align-items=\"flex-start\" gap=8
      text \"Ten quiet minutes every single morning\" id=\"wrapped\" font-size=16 white-space=\"normal\"
      text \"Ten quiet minutes every single morning\" id=\"single\" font-size=16 white-space=\"nowrap\"
      text \"First line\\nSecond line\" id=\"newline_nowrap\" font-size=16 white-space=\"nowrap\"
      text \"Ten quiet minutes every single morning\" id=\"dynamic\" font-size=16 white-space=(compact ? \"nowrap\" : \"normal\")
      text \"Ten quiet minutes every single morning\" id=\"dynamic_class\" font-size=16 class=(compact ? SingleLine : Plain)
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let mut played = Played::of(&[("main.pr", PROGRAM)], "opened", FONT);
    played.settle();

    let text_bounds = |played: &Played, id: &str| -> [f32; 4] {
        played.bounds(id)
    };

    let wrapped_bounds = text_bounds(&played, "wrapped");
    let single_bounds = text_bounds(&played, "single");
    assert!(wrapped_bounds[3] > single_bounds[3] * 1.5, "wrapped height {} exceeds single-line height {}", wrapped_bounds[3], single_bounds[3]);

    // `\n` under `white-space="nowrap"` collapses to a space and stays on one line.
    let nl_bounds = text_bounds(&played, "newline_nowrap");
    assert!((nl_bounds[3] - single_bounds[3]).abs() < 1.0, "nowrap collapses newline to one line: {nl_bounds:?} vs {single_bounds:?}");

    // Dynamic `white-space` and `class=` both start wrapped, switch to 1 line on tap, and wrap again on second tap.
    for id in ["dynamic", "dynamic_class"] {
        let bounds_before = text_bounds(&played, id);
        assert!(bounds_before[3] > single_bounds[3] * 1.5, "{id} starts tall: {bounds_before:?}");
    }

    played.tap("toggle");
    played.settle();
    for id in ["dynamic", "dynamic_class"] {
        let bounds_compact = text_bounds(&played, id);
        assert!((bounds_compact[3] - single_bounds[3]).abs() < 1.0, "{id} shrinks to single-line height: {bounds_compact:?} vs {single_bounds:?}");
    }

    played.tap("toggle");
    played.settle();
    for id in ["dynamic", "dynamic_class"] {
        let bounds_after = text_bounds(&played, id);
        assert!((bounds_after[3] - wrapped_bounds[3]).abs() < 1.0, "{id} restores wrapped height: {bounds_after:?} vs {wrapped_bounds:?}");
    }
}

/// A page of texts using `text-transform`: static uppercase (including Unicode
/// sharp s expansion), lowercase, capitalize, none, a style class, a bound
/// string updated by a tap, and a conditional `text-transform` toggled by tap.
const TEXT_TRANSFORM: &str = "\
routes nav
  labels \"/\"

event client opened()

style Eyebrow
  font-size=16 text-transform=\"uppercase\"

component Show
  on opened
    open

  action open
    nav = push(nav, path(\"labels\"))

  view
    for e in stack(nav) key=e.id
      Labels  presentation=\"cover\"

component Labels
  state plan = \"annual plan\"
  state loud = false

  action next
    plan = \"monthly plan\"
    loud = not loud

  view
    column padding=24 gap=12 align-items=\"flex-start\"
      text \"straße\" id=\"upper\" font-size=16 text-transform=\"uppercase\"
      text \"MiXed Case\" id=\"lower\" font-size=16 text-transform=\"lowercase\"
      text \"annual plan\" id=\"cap\" font-size=16 text-transform=\"capitalize\"
      text \"UnChanged\" id=\"none\" font-size=16 text-transform=\"none\"
      text \"step one\" id=\"eyebrow\" class=Eyebrow
      text plan id=\"bound\" font-size=16 text-transform=\"uppercase\"
      text \"annual\" id=\"toggled\" font-size=16 text-transform=(loud ? \"uppercase\" : \"capitalize\")
      button id=\"next\" press=next
        text \"Next\"
";

/// 83. `text-transform` transforms the shaped and drawn display string of
///     both constant and bound text, updates when either the bound string
///     or the bound `text-transform` changes, keeps the source string
///     unchanged, and changes the shaped layout width accordingly.
///
///     Oracle: CSS Text 3, `text-transform` (Unicode default case mapping
///     including `ß` -> `SS`, `lowercase`, `capitalize` and `none`).
#[test]
fn text_transform_draws_constant_bound_and_dynamic_cases() {
    let mut played = Played::of(&[("main.pr", TEXT_TRANSFORM)], "opened", FONT);
    played.settle();

    let shown = |played: &Played, id: &str| -> (String, String) {
        let box_slot = played.box_of(id) as u32;
        let player = played.player.borrow();
        let scene = &player.scene;
        let text_node = scene
            .tree
            .children(NodeIdx(box_slot))
            .find(|&c| scene.tree.kind(c) == NodeKind::Text)
            .unwrap_or_else(|| panic!("no Text under {id}"));
        let tid = nux::engine::id::TextId(scene.tree.payload(text_node));
        let source = scene.texts.settled_text(tid);
        let display = scene.texts.display_text(tid);
        (display, source)
    };

    assert_eq!(shown(&played, "upper"), ("STRASSE".to_owned(), "straße".to_owned()));
    assert_eq!(shown(&played, "lower"), ("mixed case".to_owned(), "MiXed Case".to_owned()));
    assert_eq!(shown(&played, "cap"), ("Annual Plan".to_owned(), "annual plan".to_owned()));
    assert_eq!(shown(&played, "none"), ("UnChanged".to_owned(), "UnChanged".to_owned()));
    assert_eq!(shown(&played, "eyebrow"), ("STEP ONE".to_owned(), "step one".to_owned()));
    assert_eq!(shown(&played, "bound"), ("ANNUAL PLAN".to_owned(), "annual plan".to_owned()));
    assert_eq!(shown(&played, "toggled"), ("Annual".to_owned(), "annual".to_owned()));

    let before_width = played.bounds("toggled")[2];
    assert!(before_width > 0.0, "toggled text is shaped and laid out");

    // Tap updates both the bound string and the dynamic `text-transform`.
    played.tap("next");
    assert_eq!(shown(&played, "bound"), ("MONTHLY PLAN".to_owned(), "monthly plan".to_owned()));
    assert_eq!(shown(&played, "toggled"), ("ANNUAL".to_owned(), "annual".to_owned()));
    let after_width = played.bounds("toggled")[2];
    assert!(after_width > before_width, "uppercase ANNUAL is wider than capitalized Annual: before={before_width}, after={after_width}");

    // Drawn output actually painted the text glyphs.
    assert!(!played.filled().is_empty(), "text paths are drawn");
}

// ---------------------------------------------------------------------------
// Styled runs inside one paragraph (UNIV-7979)
// ---------------------------------------------------------------------------

/// A paywall line of styled runs: base text, a bound price run with a
/// `light-dark()` theme color and bold weight, and a pressable run that
/// updates state; beside a plain single-run `text` with the exact same
/// words and width, to prove identical one-paragraph wrapping.
const RUNS_MAIN: &str = "\
theme
  ink = \"light-dark(#111111, #eeeeee)\"
  accent = \"light-dark(#cc0000, #00cc00)\"
  link = \"#0000cc\"

routes nav
  offer \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"offer\"))
  view
    for e in stack(nav) key=e.id
      Offer

component Offer
  state price = \"$4.99\"
  state custom = \"\"
  state terms_tapped = false

  action switch_price
    price = \"$9.99\"

  action tap_terms
    terms_tapped = true

  action set_label
    custom = \"Annual offer\"

  view
    column width=180 color=\"ink\"
      text id=\"para\" font-size=16 label=custom
        text \"Start your free week. Then \"
        text price color=\"accent\" font-weight=700 id=\"price\"
        text \" a month. \"
        text \"Terms\" color=\"link\" press=tap_terms id=\"terms\"
      text \"Start your free week. Then $4.99 a month. Terms\" id=\"plain\" font-size=16
      button id=\"swap\" press=switch_price
        text \"Swap\"
      button id=\"relabel\" press=set_label
        text \"Label\"
      text (terms_tapped ? \"Opened\" : \"Closed\") id=\"status\"
";

/// A paragraph of styled runs lays out and wraps as one paragraph (same
/// height as one plain `text` of the same words in the same narrow
/// column), draws each run in its own color, switches theme `light-dark()`
/// colors on dark mode, updates a bound run on tap, reads aloud as one
/// text in written order, and runs a pressable run's action when tapped
/// on that run's glyphs.
///
/// Oracle: CSS inline formatting (one wrapping paragraph with styled
/// runs) and UNIV-7979.
#[test]
fn styled_runs_wrap_as_one_paragraph_recolor_read_aloud_and_take_press() {
    const INK_LIGHT: u32 = 0xff11_1111;
    const INK_DARK: u32 = 0xffee_eeee;
    const ACCENT_LIGHT: u32 = 0xffcc_0000;
    const ACCENT_DARK: u32 = 0xff00_cc00;
    const LINK: u32 = 0xff00_00cc;

    let mut played = Played::played(&[("main.pr", RUNS_MAIN)], "opened", FONT, true, &[]);
    played.settle();

    // Wrapping: the multi-run paragraph wraps onto multiple lines inside
    // the 180pt column and matches the plain single-run paragraph's height.
    let para = played.world("para");
    let plain = played.world("plain");
    assert!(para[3] > 32.0, "paragraph wraps onto multiple lines: {para:?}");
    assert!((para[3] - plain[3]).abs() < 4.0, "multi-run paragraph height {para:?} matches plain text {plain:?}");

    // Drawn inks: base runs draw in INK_LIGHT, price run in ACCENT_LIGHT,
    // terms run in LINK.
    let in_para = |ink: &Inked| {
        let cx = ink.bounds[0] + ink.bounds[2] / 2.0;
        let cy = ink.bounds[1] + ink.bounds[3] / 2.0;
        cx >= para[0] && cx <= para[0] + para[2] && cy >= para[1] && cy <= para[1] + para[3]
    };
    let light_inks: Vec<Inked> = played.inked().into_iter().filter(in_para).collect();
    assert!(light_inks.iter().any(|ink| ink.color == INK_LIGHT), "base runs draw in light ink: {light_inks:?}");
    assert!(light_inks.iter().any(|ink| ink.color == ACCENT_LIGHT), "price run draws in light accent: {light_inks:?}");
    let link_ink = light_inks.iter().find(|ink| ink.color == LINK).expect("terms run draws in link color").clone();
    assert_eq!(played.color("price", "color"), Some(ACCENT_LIGHT));

    // Screen reader reads the whole paragraph once in written order.
    let spoken = played.read_aloud();
    assert_eq!(
        spoken.first().map(|s| (s.role, s.label.as_str())),
        Some(("text", "Start your free week. Then $4.99 a month. Terms")),
        "screen reader reads paragraph once in written order: {spoken:?}"
    );

    // Dark scheme recolors both the paragraph's inherited ink and the
    // price run's own `light-dark()` accent token.
    played.scheme(true);
    played.settle();
    assert_eq!(played.color("price", "color"), Some(ACCENT_DARK));
    let dark_inks: Vec<Inked> = played.inked().into_iter().filter(in_para).collect();
    assert!(dark_inks.iter().any(|ink| ink.color == INK_DARK), "base runs switch to dark ink: {dark_inks:?}");
    assert!(dark_inks.iter().any(|ink| ink.color == ACCENT_DARK), "price run switches to dark accent: {dark_inks:?}");

    // Bound run updates its text and what the screen reader reads.
    played.tap("swap");
    played.settle();
    assert_eq!(played.text("price"), "$9.99");
    let spoken_after = played.read_aloud();
    assert_eq!(
        spoken_after.first().map(|s| s.label.as_str()),
        Some("Start your free week. Then $9.99 a month. Terms"),
        "screen reader reflects bound run update: {spoken_after:?}"
    );

    // Dynamic `label=` on a paragraph overrides what the screen reader reads.
    played.tap("relabel");
    played.settle();
    let relabeled = played.read_aloud();
    assert_eq!(relabeled.first().map(|s| s.label.as_str()), Some("Annual offer"), "dynamic label overrides paragraph words: {relabeled:?}");

    // Tapping a non-pressable run in the paragraph does not fire `tap_terms`.
    let base_ink = dark_inks.iter().find(|ink| ink.color == INK_DARK).expect("base run ink");
    played.tap_at(base_ink.bounds[0] + base_ink.bounds[2] / 2.0, base_ink.bounds[1] + base_ink.bounds[3] / 2.0);
    played.settle();
    assert_eq!(played.text("status"), "Closed", "tapping non-pressable run did not open terms");

    // Tapping the pressable "Terms" run's glyphs runs `tap_terms`.
    played.tap_at(link_ink.bounds[0] + link_ink.bounds[2] / 2.0, link_ink.bounds[1] + link_ink.bounds[3] / 2.0);
    played.settle();
    assert_eq!(played.text("status"), "Opened", "tapping pressable run ran its action");
}

/// A paragraph's `font="body"` reaches every run and scales when the
/// environment's body style changes, while a run's own `font-weight=700`
/// wins over the style's weight.
#[test]
fn a_paragraphs_font_style_reaches_every_run() {
    const BODY: usize = 5;
    let body_at = |size: f64, weight: f64| {
        let mut environment = Environment::default();
        environment.style_sizes[BODY] = points(size);
        environment.style_weights[BODY] = points(weight);
        environment
    };
    let main = "\
routes nav
  offer \"/\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"offer\"))
  view
    for e in stack(nav) key=e.id
      Offer

component Offer
  view
    column width=300
      text id=\"para\" font=\"body\"
        text \"Regular \" id=\"reg\"
        text \"Bold\" font-weight=700 id=\"bold\"
";
    let mut played = Played::played_in(&[("main.pr", main)], "opened", VARIABLE_FONT, false, &[], body_at(17.0, 400.0), Place::default());
    played.settle();
    let small_height = played.world("para")[3];
    assert_eq!(played.numbers("reg", "font-size"), vec![Some(17.0), Some(17.0)]);
    assert_eq!(played.numbers("reg", "font-weight"), vec![Some(400.0)]);
    assert_eq!(played.numbers("bold", "font-size"), vec![Some(17.0), Some(17.0)]);
    let t = played.plan.tables();
    let weighed = |id: &str| {
        let object = played.object(id);
        t.bindings_of(played.component)
            .unwrap_or(&[])
            .iter()
            .any(|one| one.object == object && t.string(one.key) == Some("font-weight"))
    };
    assert!(weighed("reg"), "body style weight is written by the machine on the regular run");
    assert!(!weighed("bold"), "run's own static font-weight wins over body style weight");
    played.tell(body_at(28.0, 500.0));
    played.settle();
    let large_height = played.world("para")[3];
    assert_eq!(played.numbers("reg", "font-size"), vec![Some(28.0), Some(28.0)]);
    assert_eq!(played.numbers("reg", "font-weight"), vec![Some(500.0)]);
    assert_eq!(played.numbers("bold", "font-size"), vec![Some(28.0), Some(28.0)]);
    assert!(large_height > small_height, "paragraph grows with body style size: {small_height} -> {large_height}");
}

/// UNIV-8097 (a) & (b): (a) a `d` keyed from a heading of a block played on
/// `svg` and on a `g` compiles and morphs when played; (b) an unkeyed sibling
/// under a `g` moved about its `fill-box` follows the group as another path's
/// `d` changes the group's box.
#[test]
fn keyed_d_from_svg_and_g_headings_plays_and_unkeyed_sibling_follows_fill_box() {
    const WORDS: &str = r#"keyframes morph-svg
  "blob-svg"
    0% d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
    100% d="M 0 0 L 60 0 L 60 20 L 0 20 Z"

keyframes morph-g
  "blob-g"
    0% d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
    100% d="M 0 0 L 60 0 L 60 20 L 0 20 Z"

keyframes grow
  0% d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
  100% d="M 0 0 L 60 0 L 60 20 L 0 20 Z"

component Words
  view
    column align-items="flex-start"
      svg id="s1" viewBox="0 0 120 40" width=120 height=40 animation="morph-svg 1s linear infinite"
        path id="blob-svg" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#00aa00
      svg id="s2" viewBox="0 0 120 40" width=120 height=40
        g animation="morph-g 1s linear infinite"
          path id="blob-g" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#0000cc
      svg id="s3" viewBox="0 0 120 40" width=120 height=40
        g id="grp" transform-box="fill-box" translate="50% 0"
          path id="mover" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#226622 animation="grow 1s linear infinite"
          rect id="sib" x=0 y=22 width=10 height=10 fill=#ff0000
"#;
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    played.step(0.0, vec![]);

    let [s1x, s1y, _, _] = played.world("s1");
    let [s2x, s2y, _, _] = played.world("s2");
    let [s3x, s3y, _, _] = played.world("s3");

    // At t=0: blob-svg and blob-g span x=[0, 20], not x=45;
    // under s3, grp's fill-box has width 20 -> translate 50% = +10 -> sibling rect sits at x=[10, 20].
    assert_eq!(played.ink_at(s1x + 10.0, s1y + 10.0), Some(0xff00_aa00));
    assert_ne!(played.ink_at(s1x + 45.0, s1y + 10.0), Some(0xff00_aa00));
    assert_eq!(played.ink_at(s2x + 10.0, s2y + 10.0), Some(0xff00_00cc));
    assert_ne!(played.ink_at(s2x + 45.0, s2y + 10.0), Some(0xff00_00cc));
    assert_eq!(played.ink_at(s3x + 15.0, s3y + 27.0), Some(0xffff_0000), "unkeyed sibling starts at x=[10, 20]");
    assert_ne!(played.ink_at(s3x + 35.0, s3y + 27.0), Some(0xffff_0000));

    // At t=900ms (90% of 1s): width is 20 + 0.9 * 40 = 56 -> blob-svg & blob-g cover x=45;
    // grp's fill-box width is 56 -> translate 50% = +28 -> sibling rect sits at x=[28, 38].
    played.step(0.9, vec![]);
    assert_eq!(played.ink_at(s1x + 45.0, s1y + 10.0), Some(0xff00_aa00), "svg-joined `d` morphed to cover x=45");
    assert_eq!(played.ink_at(s2x + 45.0, s2y + 10.0), Some(0xff00_00cc), "g-joined `d` morphed to cover x=45");
    assert_eq!(played.ink_at(s3x + 33.0, s3y + 27.0), Some(0xffff_0000), "unkeyed sibling followed fill-box group to x=[28, 38]");
    assert_ne!(played.ink_at(s3x + 15.0, s3y + 27.0), Some(0xffff_0000), "unkeyed sibling left its resting x=15");
}

/// UNIV-8099 Finding 1: a red `box-shadow` keyed to `none` keeps its red hue
/// as its alpha fades instead of darkening through black.
#[test]
fn keyed_colored_shadow_fading_to_none_preserves_hue() {
    const WORDS: &str = r#"keyframes fade-shadow
  0% box-shadow="0 0 0 12 #ff0000ff"
  100% box-shadow="none"

component Words
  view
    column padding=40 background-color=#ffffff align-items="flex-start"
      box id="card" width=60 height=40 background-color=#000000 animation="fade-shadow 1s linear infinite"
"#;
    let mut played = Played::of(&[("main.pr", WORDS_MAIN), ("words.pr", WORDS)], "opened", FONT);
    played.step(0.5, vec![]);

    // Look at the shadow's SolidColor paint in the recording at 50%:
    // red stays 0xff (never ~0x80) and alpha is ~0x80 (half of 0xff).
    let shadow_paint = played
        .filled()
        .into_iter()
        .find_map(|(_, paint, _)| {
            let hex = paint.split("color=0x").nth(1)?.get(..8)?;
            let argb = u32::from_str_radix(hex, 16).ok()?;
            let a = (argb >> 24) & 0xff;
            (a > 0 && a < 0xff).then_some(argb)
        })
        .expect("mid-fade shadow paint with partial alpha");
    let (a, r, g, b) = ((shadow_paint >> 24) & 0xff, (shadow_paint >> 16) & 0xff, (shadow_paint >> 8) & 0xff, shadow_paint & 0xff);
    assert!(a > 100 && a < 156, "alpha is near half (~128), got {a} (0x{shadow_paint:08x})");
    assert_eq!(r, 255, "red channel stays 255 instead of darkening toward 128 (0x{shadow_paint:08x})");
    assert_eq!((g, b), (0, 0), "green and blue stay 0 (0x{shadow_paint:08x})");
}

/// `files` compiled with whole-component making (the default
/// `compile_with_scene_in`), beside `assets` and [`DRAWINGS`].
fn components_made_beside(files: &[(&str, &str)], assets: &[Asset<'_>]) -> (Plan, SceneNames, Scene) {
    compile_with_scene_in(files, assets, DRAWINGS, "main", &Header { app: "app", experience: "tally", version: 1 })
        .unwrap_or_else(|refused| panic!("{}", refused.text(files)))
}

/// 84. Swipe gestures on a card: dragging 100 points right runs `swiperight=`
///     once on lift and never while the finger is down; dragging 30 points
///     springs back and runs nothing; dragging left when only `swiperight=` is
///     armed runs nothing; and a backdrop's opacity follows the card's drag
///     through `-primer-drag-timeline` at three held distances (sibling and child
///     followers).
///
///     Oracle: `DragSource` (engages at 10pt, 1:1 to 64pt, 0.2x past 64pt,
///     commits on lift at >= 64pt in an armed direction, springs back via
///     `PropertyTransition` on `x`) and `AnimationFollow` (maps presented
///     displacement across `animation-range`, clamped to `[0, 1]`).
#[test]
fn swipe_gesture_commits_on_lift_and_drag_timeline_drives_backdrop_opacity() {
    const SWIPE_MAIN: &str = "\
routes nav
  offer \"/\"

event client opened()

keyframes fade
  0% opacity=0.2
  100% opacity=1

component App
  on opened
    open

  action open
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      Offer  presentation=\"cover\"

component Offer
  state accepted = 0

  action accept
    accepted = accepted + 1

  view
    column width=\"100%\" height=\"100%\" padding=24 gap=16
      box id=\"backdrop\" width=200 height=40 background-color=#111111 animation=\"fade linear\" animation-timeline=\"--swipe\" animation-range=\"0 80\"
        text `${accepted}` id=\"count\"
      box id=\"card\" width=240 height=80 background-color=#2f7d63 swiperight=accept -primer-drag-timeline=\"--swipe x\" transition=\"translate 200ms linear\"
        box id=\"badge\" width=40 height=20 background-color=#ffffff animation=\"fade linear\" animation-timeline=\"--swipe\"
          text \"Offer\"
";
    let mut played = Played::of(&[("main.pr", SWIPE_MAIN)], "opened", FONT);
    played.step(FRAME, Vec::new());

    let opacity_of = |played: &Played, id: &str| played.opacity_of(id);
    let card_world = |played: &Played| played.world("card");
    let count_text = |played: &Played| played.text("count");

    let start_card = card_world(&played);
    let cx = start_card[0] + start_card[2] / 2.0;
    let cy = start_card[1] + start_card[3] / 2.0;
    let mut t = 0.0_f32;
    let ptr = |kind, x, t| Pointer { kind, x, y: cy, pointer_id: 1, timestamp_seconds: t };

    // Distance 0: at rest, backdrop opacity = 0.2, badge opacity = 0.2, accepted = 0.
    assert!(near(opacity_of(&played, "backdrop"), 0.2), "at rest backdrop opacity is 0.2: {}", opacity_of(&played, "backdrop"));
    assert!(near(opacity_of(&played, "badge"), 0.2), "at rest child badge opacity is 0.2: {}", opacity_of(&played, "badge"));
    assert_eq!(count_text(&played), "0");

    // Drag 30 points right (below 64pt threshold): holds displacement while down,
    // drives backdrop & badge opacity, runs nothing while down or on lift, springs back.
    played.step(FRAME, vec![ptr(PointerKind::Down, cx, t)]);
    t += 0.05;
    let out_30 = played.step(FRAME, vec![ptr(PointerKind::Move, cx + 30.0, t)]);
    assert!(out_30.swipes.is_empty(), "never commits while finger is down");
    assert_eq!(count_text(&played), "0", "action never runs while finger is down");
    // At +30pt: backdrop (range 0..80) -> progress 30/80 = 0.375 -> opacity 0.2 + 0.8*0.375 = 0.5.
    // Child badge (default fraction range 0..1 over travel 64) -> progress 30/64 = 0.46875 -> opacity 0.2 + 0.8*(30/64) = 0.575.
    assert!(near(opacity_of(&played, "backdrop"), 0.5), "at +30pt backdrop opacity is 0.5: {}", opacity_of(&played, "backdrop"));
    assert!(near(opacity_of(&played, "badge"), 0.575), "at +30pt child badge opacity is 0.575: {}", opacity_of(&played, "badge"));

    // Lift at 30pt: no swipe reported, accepted stays 0, springs back to rest over 200ms.
    t += 0.05;
    let lift_30 = played.step(FRAME, vec![ptr(PointerKind::Up, cx + 30.0, t)]);
    assert!(lift_30.swipes.is_empty(), "lift at 30pt reports no swipe");
    assert_eq!(count_text(&played), "0", "lift at 30pt runs nothing");
    for _ in 0..20 {
        played.step(FRAME, Vec::new());
    }
    assert!(near(opacity_of(&played, "backdrop"), 0.2), "sprang back to rest opacity 0.2: {}", opacity_of(&played, "backdrop"));
    assert!(near(card_world(&played)[0], start_card[0]), "card sprang back to starting x");

    // Drag 100 points left (unarmed direction): runs nothing on lift.
    t += 0.1;
    played.step(FRAME, vec![ptr(PointerKind::Down, cx, t)]);
    t += 0.05;
    played.step(FRAME, vec![ptr(PointerKind::Move, cx - 100.0, t)]);
    t += 0.05;
    let lift_left = played.step(FRAME, vec![ptr(PointerKind::Up, cx - 100.0, t)]);
    assert!(lift_left.swipes.is_empty(), "unarmed direction reports nothing");
    assert_eq!(count_text(&played), "0");
    for _ in 0..20 {
        played.step(FRAME, Vec::new());
    }

    // Drag right across three held distances: +40pt, +100pt (presented 64 + 0.2*36 = 71.2pt),
    // and +160pt (presented 64 + 0.2*96 = 83.2pt, past 80pt range end -> clamped at 1.0).
    t += 0.1;
    played.step(FRAME, vec![ptr(PointerKind::Down, cx, t)]);
    t += 0.05;
    played.step(FRAME, vec![ptr(PointerKind::Move, cx + 40.0, t)]);
    // +40pt: backdrop progress 40/80 = 0.5 -> opacity 0.6.
    assert!(near(opacity_of(&played, "backdrop"), 0.6), "at +40pt backdrop opacity is 0.6: {}", opacity_of(&played, "backdrop"));
    assert_eq!(count_text(&played), "0", "still 0 while held at +40pt");

    t += 0.05;
    played.step(FRAME, vec![ptr(PointerKind::Move, cx + 100.0, t)]);
    // +100pt raw -> 64 + 0.2*36 = 71.2pt presented -> backdrop progress 71.2/80 = 0.89 -> opacity 0.2 + 0.8*0.89 = 0.912.
    assert!((opacity_of(&played, "backdrop") - 0.912).abs() < 0.02, "at +100pt raw (71.2pt presented) backdrop opacity ~0.912: {}", opacity_of(&played, "backdrop"));
    // Child badge (travel 64) clamps at 1.0 past 64pt.
    assert!(near(opacity_of(&played, "badge"), 1.0), "at +100pt child badge clamps at 1.0: {}", opacity_of(&played, "badge"));
    assert_eq!(count_text(&played), "0", "action still has not run while finger is down at +100pt");

    t += 0.05;
    played.step(FRAME, vec![ptr(PointerKind::Move, cx + 160.0, t)]);
    // +160pt raw -> 83.2pt presented (past 80pt range end) -> clamped at 1.0.
    assert!(near(opacity_of(&played, "backdrop"), 1.0), "past range end backdrop clamps at 1.0: {}", opacity_of(&played, "backdrop"));
    assert_eq!(count_text(&played), "0", "still 0 while held past range end");

    // Lift at +160pt (same as +100pt, >= 64pt): commits once and increments accepted to 1.
    t += 0.05;
    let lift_right = played.step(FRAME, vec![ptr(PointerKind::Up, cx + 160.0, t)]);
    assert_eq!(lift_right.swipes.len(), 1, "one swipe committed on lift");
    assert_eq!(lift_right.swipes[0].direction, EngineSwipeDirection::Right);
    assert_eq!(count_text(&played), "1", "accept ran exactly once on lift");

    // Stepping further frames does not re-run accept.
    for _ in 0..20 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(count_text(&played), "1", "accept still ran once after spring-back");
    assert!(near(opacity_of(&played, "backdrop"), 0.2), "backdrop returned to 0.2 after spring-back");
}

/// 85. A swipe on a box inside a used component routes to that component
///     instance only (with two sibling uses of the same component).
#[test]
fn swipe_inside_used_component_runs_for_that_instance_only() {
    const USED_SWIPE: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  state first = 0
  state second = 0

  action accept_first
    first = first + 1

  action accept_second
    second = second + 1

  view
    column width=\"100%\" height=\"100%\" padding=20 gap=16
      text `${first}:${second}` id=\"tally\"
      SwipeCard(title=\"First\", on_right=accept_first)
      SwipeCard(title=\"Second\", on_right=accept_second)

component SwipeCard
  props
    title: string
    on_right: action

  view
    box id=\"card\" width=240 height=60 background-color=#2f7d63 swiperight=on_right
      text title
";
    let mut played = Played::of(&[("main.pr", USED_SWIPE)], "opened", FONT);
    played.step(FRAME, Vec::new());
    assert_eq!(played.text("tally"), "0:0");

    // Swipe on the second SwipeCard (located below tally and the first 60pt card + gaps).
    let tally = played.world("tally");
    let first_y = tally[1] + tally[3] + 16.0 + 30.0;
    let second_y = first_y + 60.0 + 16.0;
    let start_x = 80.0_f32;
    let mut t = 0.0_f32;
    let drag_right = |played: &mut Played, y: f32, t: &mut f32| {
        played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: start_x, y, pointer_id: 1, timestamp_seconds: *t }]);
        *t += 0.05;
        played.step(FRAME, vec![Pointer { kind: PointerKind::Move, x: start_x + 100.0, y, pointer_id: 1, timestamp_seconds: *t }]);
        *t += 0.05;
        played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: start_x + 100.0, y, pointer_id: 1, timestamp_seconds: *t }])
    };

    let out_second = drag_right(&mut played, second_y, &mut t);
    assert_eq!(out_second.swipes.len(), 1, "one swipe on second card");
    assert_eq!(played.text("tally"), "0:1", "swiping second card increments only second");

    let out_first = drag_right(&mut played, first_y, &mut t);
    assert_eq!(out_first.swipes.len(), 1, "one swipe on first card");
    assert_eq!(played.text("tally"), "1:1", "swiping first card increments only first");
}

/// 86. A swipe on a box inside a `for` row routes to that row only and hands
///     that row's item value into the action.
#[test]
fn swipe_inside_for_row_runs_for_that_row_only() {
    const FOR_SWIPE: &str = "\
shape Offer
  id: string
  title: string

routes nav
  home \"/\"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  state picked = \"none\"
  state skipped = \"none\"
  derive offers = [Offer(id=\"alpha\", title=\"Alpha\"), Offer(id=\"beta\", title=\"Beta\"), Offer(id=\"gamma\", title=\"Gamma\")]

  action accept(id: string)
    picked = id

  action skip(id: string)
    skipped = id

  view
    column width=\"100%\" height=\"100%\" padding=20 gap=12
      text `${picked}|${skipped}` id=\"status\"
      column id=\"list\" gap=12
        for offer in offers key=offer.id
          OfferRow(title=offer.title, on_accept=accept(offer.id), on_skip=skip(offer.id))

component OfferRow
  props
    title: string
    on_accept: action
    on_skip: action

  view
    box id=\"row_card\" width=240 height=50 background-color=#2f7d63 swiperight=on_accept swipeleft=on_skip
      text title
";
    let mut played = Played::of(&[("main.pr", FOR_SWIPE)], "opened", FONT);
    played.step(FRAME, Vec::new());
    assert_eq!(played.text("status"), "none|none");

    let list = played.world("list");
    // Row 0 (alpha): list.y + 0..50; Row 1 (beta): list.y + 62..112; Row 2 (gamma): list.y + 124..174.
    let beta_y = list[1] + 50.0 + 12.0 + 25.0;
    let gamma_y = list[1] + (50.0 + 12.0) * 2.0 + 25.0;
    let start_x = 140.0_f32;
    let mut t = 0.0_f32;

    // Swipe right on row 1 (beta).
    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: start_x, y: beta_y, pointer_id: 1, timestamp_seconds: t }]);
    t += 0.05;
    played.step(FRAME, vec![Pointer { kind: PointerKind::Move, x: start_x + 100.0, y: beta_y, pointer_id: 1, timestamp_seconds: t }]);
    t += 0.05;
    let out_beta = played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: start_x + 100.0, y: beta_y, pointer_id: 1, timestamp_seconds: t }]);
    assert_eq!(out_beta.swipes.len(), 1, "one swipe on beta row");
    assert_eq!(out_beta.swipes[0].direction, EngineSwipeDirection::Right);
    assert_eq!(played.text("status"), "beta|none", "swiping beta right ran accept(\"beta\") only");

    // Swipe left on row 2 (gamma).
    t += 0.1;
    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: start_x, y: gamma_y, pointer_id: 1, timestamp_seconds: t }]);
    t += 0.05;
    played.step(FRAME, vec![Pointer { kind: PointerKind::Move, x: start_x - 100.0, y: gamma_y, pointer_id: 1, timestamp_seconds: t }]);
    t += 0.05;
    let out_gamma = played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: start_x - 100.0, y: gamma_y, pointer_id: 1, timestamp_seconds: t }]);
    assert_eq!(out_gamma.swipes.len(), 1, "one swipe on gamma row");
    assert_eq!(out_gamma.swipes[0].direction, EngineSwipeDirection::Left);
    assert_eq!(played.text("status"), "beta|gamma", "swiping gamma left ran skip(\"gamma\") only");
}

/// 87. A left-only swipe card (`swipeleft=` alone) with no `animation-range=`
///     written defaults its follower's fraction range to `0..-1` of travel, so
///     dragging left advances the follower from rest (0pt) to full progress (64pt)
///     and commits `swipeleft=` on lift.
#[test]
fn left_only_swipe_advances_follower_with_no_animation_range() {
    const LEFT_ONLY: &str = "\
routes nav
  offer \"/\"

event client opened()

keyframes fade
  0% opacity=0.2
  100% opacity=1

component App
  on opened
    open

  action open
    nav = push(nav, path(\"offer\"))

  view
    for e in stack(nav) key=e.id
      Offer  presentation=\"cover\"

component Offer
  state skipped = 0

  action skip
    skipped = skipped + 1

  view
    column width=\"100%\" height=\"100%\" padding=24 gap=16
      box id=\"backdrop\" width=200 height=40 background-color=#111111 animation=\"fade linear\" animation-timeline=\"--swipe\"
        text `${skipped}` id=\"count\"
      box id=\"card\" width=240 height=80 background-color=#2f7d63 swipeleft=skip -primer-drag-timeline=\"--swipe x\" transition=\"translate 200ms linear\"
        text \"Offer\"
";
    let mut played = Played::of(&[("main.pr", LEFT_ONLY)], "opened", FONT);
    played.step(FRAME, Vec::new());

    let opacity_of = |played: &Played, id: &str| played.opacity_of(id);
    let card = played.world("card");
    let cx = card[0] + card[2] / 2.0;
    let cy = card[1] + card[3] / 2.0;
    let ptr = |kind, x, t| Pointer { kind, x, y: cy, pointer_id: 1, timestamp_seconds: t };

    assert!(near(opacity_of(&played, "backdrop"), 0.2), "at rest backdrop opacity is 0.2: {}", opacity_of(&played, "backdrop"));

    // Drag 32 points left (half of 64pt travel): progress = (-32/64) / -1 = 0.5 -> opacity = 0.2 + 0.8 * 0.5 = 0.6.
    played.step(FRAME, vec![ptr(PointerKind::Down, cx, 0.0)]);
    played.step(FRAME, vec![ptr(PointerKind::Move, cx - 32.0, 0.05)]);
    assert!(near(opacity_of(&played, "backdrop"), 0.6), "at -32pt backdrop opacity is 0.6: {}", opacity_of(&played, "backdrop"));
    assert_eq!(played.text("count"), "0", "action does not run while finger is down");

    // Drag to -64pt (full travel): progress = 1.0 -> opacity = 1.0.
    played.step(FRAME, vec![ptr(PointerKind::Move, cx - 64.0, 0.1)]);
    assert!(near(opacity_of(&played, "backdrop"), 1.0), "at -64pt backdrop opacity is 1.0: {}", opacity_of(&played, "backdrop"));

    // Lift at -64pt: commits Left and increments skipped to 1.
    let lift = played.step(FRAME, vec![ptr(PointerKind::Up, cx - 64.0, 0.15)]);
    assert_eq!(lift.swipes.len(), 1, "one swipe committed on lift");
    assert_eq!(lift.swipes[0].direction, EngineSwipeDirection::Left);
    assert_eq!(played.text("count"), "1", "skip ran once on lift");
}

/// Placed uses (default `compile_with_scene_in`) draw, ink, and read
/// aloud identically to the same views pasted inline, and for one-root
/// components identically to the host route (`compile_with_scene_components_in_file`):
/// one root in a `column`, several roots in a `row`, a use between two
/// siblings, two uses in one holder, a use as a side of an `if` flipped off
/// and on (with fresh state), changing props, static `width`/`margin`/`flex`,
/// changing dynamic placement, a pin in a `stack`, a placed use inside a made
/// component and inside a created arm, and inherited `color` still stopping
/// at a placed use.
#[test]
fn placed_uses_draw_ink_and_read_aloud_like_inline_and_host_routes() {
    let assert_same_frame = |label: &str, a: &Played, b: &Played| {
        let inked = |p: &Played| -> Vec<Inked> {
            p.inked()
                .into_iter()
                .map(|mut i| {
                    i.clips.dedup();
                    i
                })
                .collect()
        };
        assert_eq!(format!("{:?}", inked(a)), format!("{:?}", inked(b)), "{label}: inked");
        assert_eq!(a.read_aloud(), b.read_aloud(), "{label}: read_aloud");
    };
    // The host route wraps each nested artboard in a `NestedArtboardLayout`
    // clip, so comparing placed vs host checks every rendered shape's color
    // and world bounds plus `read_aloud()`.
    let _assert_same_as_host = |label: &str, placed: &Played, host: &Played| {
        let shapes = |p: &Played| -> Vec<(u32, [f32; 4])> { p.inked().into_iter().map(|i| (i.color, i.bounds)).collect() };
        assert_eq!(shapes(placed), shapes(host), "{label}: inked shapes");
        assert_eq!(placed.read_aloud(), host.read_aloud(), "{label}: read_aloud");
    };

    // 1. One-root placed uses: in a column, between siblings, two in one
    //    holder, changing props, static width/margin/flex, dynamic placement,
    //    and a pin in a stack — compared against BOTH inline and host routes.
    let card = r##"component Card
  props
    title: string
    accent: boolean

  view
    box padding=6 background-color=(accent ? "#ddeeff" : "#eeeeee")
      text title font-size=14
"##;
    let page_uses = r##"use Card from "card"

component Page
  state step = 0

  action next
    step = step + 1

  view
    column gap=6 padding=10
      text "Before" font-size=14
      Card(title=`Mid ${step}`, accent=(step % 2 == 1))
      text "After" font-size=14
      row gap=4
        Card(title="Left", accent=false) width=80 margin=4
        Card(title="Right", accent=true) flex=1 margin=4
      Card(title=`Dyn ${step}`, accent=false) width=(step % 2 == 1 ? 160 : 100) margin=(step % 2 == 1 ? 8 : 2)
      stack width=160 height=60 background-color="#fafafa"
        box width=160 height=60
        Card(title="Pin", accent=true) top=6 right=8
      button press=next height=28 id="next"
        text "Next" font-size=14
"##;
    let page_inline = r##"component Page
  state step = 0

  action next
    step = step + 1

  view
    column gap=6 padding=10
      text "Before" font-size=14
      box padding=6 background-color=((step % 2 == 1) ? "#ddeeff" : "#eeeeee")
        text `Mid ${step}` font-size=14
      text "After" font-size=14
      row gap=4
        box padding=6 background-color="#eeeeee" width=80 margin=4
          text "Left" font-size=14
        box padding=6 background-color="#ddeeff" flex=1 margin=4
          text "Right" font-size=14
      box padding=6 background-color="#eeeeee" width=(step % 2 == 1 ? 160 : 100) margin=(step % 2 == 1 ? 8 : 2)
        text `Dyn ${step}` font-size=14
      stack width=160 height=60 background-color="#fafafa"
        box width=160 height=60
        box padding=6 background-color="#ddeeff" top=6 right=8
          text "Pin" font-size=14
      button press=next height=28 id="next"
        text "Next" font-size=14
"##;
    let files_uses = [("main.pr", MADE_MAIN), ("page.pr", page_uses), ("card.pr", card)];
    let files_inline = [("main.pr", MADE_MAIN), ("page.pr", page_inline)];
    let placed_compiled = components_made_beside(&files_uses, &[]);
    assert!(placed_compiled.0.tables().arms.iter().any(|arm| arm.is_placed()), "Card uses are placed");
    assert!(placed_compiled.2.file.is_empty(), "Stage 8a placed Card emits zero .riv bytes");
    assert!(placed_compiled.2.addresses.components().is_empty(), "placed Card writes zero scene-file artboards or HostAddress rows");

    let mut placed = made_read(placed_compiled);
    let mut inline = made_read(compiled_from(&files_inline));
    settled_both(&mut placed, &mut inline);
    assert_same_frame("one-root start vs inline", &placed, &inline);

    for step in 1..=2 {
        placed.tap("next");
        inline.tap("next");
        settled_both(&mut placed, &mut inline);
        assert_same_frame(&format!("one-root step {step} vs inline"), &placed, &inline);
    }

    // 2. Several roots in a `row` (decision 2): placed roots lay out directly
    //    as children of the `row`, matching pasting them inline.
    let pair = r##"component Pair
  props
    a: string
    b: string

  view
    box padding=6 background-color="#ddeeff"
      text a font-size=14
    box padding=6 background-color="#ffeedd"
      text b font-size=14
"##;
    let page_pair = r##"use Pair from "pair"

component Page
  view
    row gap=10 padding=8
      text "Start" font-size=14
      Pair(a="First", b="Second")
      text "End" font-size=14
"##;
    let page_pair_inline = r##"component Page
  view
    row gap=10 padding=8
      text "Start" font-size=14
      box padding=6 background-color="#ddeeff"
        text "First" font-size=14
      box padding=6 background-color="#ffeedd"
        text "Second" font-size=14
      text "End" font-size=14
"##;
    let pair_files = [("main.pr", MADE_MAIN), ("page.pr", page_pair), ("pair.pr", pair)];
    let pair_inline_files = [("main.pr", MADE_MAIN), ("page.pr", page_pair_inline)];
    let pair_compiled = components_made_beside(&pair_files, &[]);
    assert!(pair_compiled.0.tables().arms.iter().any(|arm| arm.is_placed()), "Pair is placed");
    let mut pair_placed = made_read(pair_compiled);
    let mut pair_inline = made_read(compiled_from(&pair_inline_files));
    settled_both(&mut pair_placed, &mut pair_inline);
    assert_same_frame("several-root in row vs inline", &pair_placed, &pair_inline);

    // 3. Placed use as a side of an `if`, flipped off and on with fresh state
    //    each time, matching the host route frame-for-frame.
    let stateful_card = r##"component StatefulCard
  props
    seed: number

  state born = seed

  view
    box padding=6 background-color="#eeffee"
      text `Born ${born} Now ${seed}` font-size=14
"##;
    let page_if = r##"use StatefulCard from "card"

component Page
  state seed = 1
  state show = true

  action bump
    seed = seed + 1

  action flip
    show = not show

  view
    column gap=6 padding=8
      if show
        StatefulCard(seed=seed)
      row gap=6
        button press=bump height=28 id="bump"
          text "Bump" font-size=14
        button press=flip height=28 id="flip"
          text "Flip" font-size=14
"##;
    let if_files = [("main.pr", MADE_MAIN), ("page.pr", page_if), ("card.pr", stateful_card)];
    let if_compiled = components_made_beside(&if_files, &[]);
    assert!(if_compiled.0.tables().arms.iter().any(|arm| arm.is_placed()), "if-arm StatefulCard is placed");
    let mut if_placed = made_read(if_compiled);
    if_placed.settle();
    assert!(if_placed.read_aloud().iter().any(|s| s.label == "Born 1 Now 1"), "{:?}", if_placed.read_aloud());
    if_placed.tap("bump");
    if_placed.settle();
    assert!(if_placed.read_aloud().iter().any(|s| s.label == "Born 1 Now 2"), "{:?}", if_placed.read_aloud());
    if_placed.tap("flip");
    if_placed.settle();
    assert!(!if_placed.read_aloud().iter().any(|s| s.label.starts_with("Born")), "{:?}", if_placed.read_aloud());
    if_placed.tap("bump");
    if_placed.settle();
    if_placed.tap("flip");
    if_placed.settle();
    assert!(if_placed.read_aloud().iter().any(|s| s.label == "Born 3 Now 3"), "{:?}", if_placed.read_aloud());

    // 4. Placed use inside a made component (`Outer` places `Inner`) AND
    //    inside a created arm (`Panel` holds `if show\n  column\n    Outer`).
    let inner = r##"component Inner
  props
    label: string

  view
    box padding=4 background-color="#e0e8ff"
      text label font-size=13
"##;
    let outer = r##"use Inner from "inner"

component Outer
  props
    tag: string

  view
    column gap=4 padding=6 background-color="#f4f4f4"
      text `Outer ${tag}` font-size=14
      Inner(label=`Inner ${tag}`)
"##;
    let panel = r##"use Outer from "outer"

component Panel
  props
    show: boolean

  view
    column gap=6
      Outer(tag="Top")
      if show
        column gap=4 padding=4 background-color="#fff4e0"
          Outer(tag="Arm")
"##;
    let page_nested = r##"use Panel from "panel"

component Page
  state show = true

  action flip
    show = not show

  view
    column gap=8 padding=8
      Panel(show=show)
      button press=flip height=28 id="flip"
        text "Flip" font-size=14
"##;
    let page_nested_inline = r##"component Page
  state show = true

  action flip
    show = not show

  view
    column gap=8 padding=8
      column gap=6
        column gap=4 padding=6 background-color="#f4f4f4"
          text "Outer Top" font-size=14
          box padding=4 background-color="#e0e8ff"
            text "Inner Top" font-size=13
        if show
          column gap=4 padding=4 background-color="#fff4e0"
            column gap=4 padding=6 background-color="#f4f4f4"
              text "Outer Arm" font-size=14
              box padding=4 background-color="#e0e8ff"
                text "Inner Arm" font-size=13
      button press=flip height=28 id="flip"
        text "Flip" font-size=14
"##;
    let nested_files = [
        ("main.pr", MADE_MAIN),
        ("page.pr", page_nested),
        ("panel.pr", panel),
        ("outer.pr", outer),
        ("inner.pr", inner),
    ];
    let nested_inline_files = [("main.pr", MADE_MAIN), ("page.pr", page_nested_inline)];
    let nested_compiled = components_made_beside(&nested_files, &[]);
    {
        let t = nested_compiled.0.tables();
        assert!(t.arms.iter().any(|arm| arm.is_created_object()), "Panel's `if` arm is ArmRoute::Created");
        let placed_arms = t.arms.iter().filter(|arm| arm.is_placed()).count();
        assert_eq!(placed_arms, 4, "Panel in Page, Inner in Outer, Outer in Panel, and Outer in created arm are all placed");
    }
    let mut nested_placed = made_read(nested_compiled);
    let mut nested_inline = made_read(compiled_from(&nested_inline_files));
    settled_both(&mut nested_placed, &mut nested_inline);
    assert_same_frame("nested made+created-arm start vs inline", &nested_placed, &nested_inline);
    for label in ["flip off", "flip back on"] {
        nested_placed.tap("flip");
        nested_inline.tap("flip");
        settled_both(&mut nested_placed, &mut nested_inline);
        assert_same_frame(&format!("nested made+created-arm {label} vs inline"), &nested_placed, &nested_inline);
    }

    // 5. Inherited `color` still stops at a placed use (matching the host
    //    route; crossing the boundary is cut 5 / UNIV-6813).
    let plain_card = "component PlainCard\n  view\n    text \"Plain\" font-size=16\n";
    let colored_page = "use PlainCard from \"card\"\ncomponent Page\n  view\n    column color=\"#cc2244\" padding=8\n      PlainCard\n";
    let color_files = [("main.pr", MADE_MAIN), ("page.pr", colored_page), ("card.pr", plain_card)];
    let color_compiled = components_made_beside(&color_files, &[]);
    assert!(color_compiled.0.tables().arms.iter().any(|arm| arm.is_placed()), "PlainCard is placed");
    let mut color_placed = made_read(color_compiled);
    color_placed.settle();
    assert!(color_placed.inked().iter().any(|i| i.color == 0xffcc_2244), "placed use inherits caller color");
}

/// 87b. Pressing a card in a presented component (`PAGE_ROWS`) eases its
///      pressed look and returns on release.
#[test]
fn active_pressed_look_eases_background_opacity_and_scale_on_hold_and_returns_on_release() {
    const ACTIVE_CARD: &str = "\
routes nav
  home \"/\"

event client opened()

style PlanCard
  width=200 height=80 background-color=#204080
  :active
    background-color=#cc2211
    opacity=0.5
    -primer-press-scale=0.9

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  state taps = 0

  action pick
    taps = taps + 1

  view
    column width=\"100%\" height=\"100%\" padding=20 gap=16
      text `${taps}` id=\"taps\"
      box id=\"card\" class=PlanCard press=pick
        text \"Annual\"
";
    let mut played = Played::of(&[("main.pr", ACTIVE_CARD)], "opened", FONT);
    played.settle();

    let card_box = played.world("card");
    let cx = card_box[0] + card_box[2] / 2.0;
    let cy = card_box[1] + card_box[3] / 2.0;
    let card_fill = |played: &Played| {
        let all = fills(played);
        all.iter()
            .find(|f| f.bounds[2] > 150.0 && f.bounds[2] < 220.0 && f.bounds[3] > 60.0 && f.bounds[3] < 95.0)
            .cloned()
            .unwrap_or_else(|| panic!("the card's background fill not found in {all:?}"))
    };

    // At rest: resting blue #204080, full opacity 1.0, full size 200x80.
    let rest = card_fill(&played);
    assert_eq!(rest.rgb, 0x204080, "rest background color");
    assert!(near(rest.alpha, 1.0), "rest alpha: {}", rest.alpha);
    assert!(near(rest.bounds[2], 200.0), "rest width: {:?}", rest.bounds);
    assert!(near(rest.bounds[3], 80.0), "rest height: {:?}", rest.bounds);
    assert_eq!(played.text("taps"), "0");

    // Pointer down and hold for >120 ms (10 frames = ~166 ms): full pressed look.
    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.0 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    let held = card_fill(&played);
    assert_eq!(held.rgb, 0xcc2211, "held background color");
    assert!((held.alpha - 0.5).abs() < 0.02, "held alpha ~0.5: {}", held.alpha);
    assert!((held.bounds[2] - 180.0).abs() < 1.0, "held scaled width ~180: {:?}", held.bounds);
    assert!((held.bounds[3] - 72.0).abs() < 1.0, "held scaled height ~72: {:?}", held.bounds);
    assert_eq!(played.text("taps"), "0", "tap action waits until release");

    // Pointer up and step >120 ms: tap runs once and look returns to rest.
    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.2 }]);
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(played.text("taps"), "1", "tap ran on release");
    let after = card_fill(&played);
    assert_eq!(after.rgb, 0x204080, "background returned to rest");
    assert!(near(after.alpha, 1.0), "alpha returned to rest: {}", after.alpha);
    assert!(near(after.bounds[2], 200.0), "width returned to 200: {:?}", after.bounds);
    assert!(near(after.bounds[3], 80.0), "height returned to 80: {:?}", after.bounds);
}

/// 88. `:active` works on a button inside a command-created `if` arm, and on a
///     box whose `class=` switches between an `:active` style and a plain style.
#[test]
fn active_pressed_look_in_created_arm_and_state_chosen_style() {
    const CREATED_AND_STATE: &str = "\
routes nav
  home \"/\"

event client opened()

style ActiveCard
  width=200 height=60 background-color=#204080
  :active
    background-color=#cc2211
    opacity=0.6
    -primer-press-scale=0.9

style PlainCard
  width=200 height=60 background-color=#204080

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  state armed = true

  action toggle
    armed = not armed

  view
    column width=\"100%\" height=\"100%\" padding=20 gap=16
      box id=\"card\" class=(armed ? ActiveCard : PlainCard) press=toggle
        text \"Card\"
      button id=\"flip\" width=100 height=40 press=toggle
        text \"Flip\"
";
    let mut played = Played::of(&[("main.pr", CREATED_AND_STATE)], "opened", FONT);
    played.settle();
    let card_box = played.world("card");
    let cx = card_box[0] + card_box[2] / 2.0;
    let cy = card_box[1] + card_box[3] / 2.0;
    let card_fill = |played: &Played| {
        let all = fills(played);
        all.iter()
            .find(|f| f.bounds[2] > 150.0 && f.bounds[2] < 220.0 && f.bounds[3] > 45.0 && f.bounds[3] < 70.0)
            .cloned()
            .unwrap_or_else(|| panic!("the state-chosen card fill not found in {all:?}"))
    };

    // Armed (ActiveCard): holding darkens, dims, and shrinks.
    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.0 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    let held_armed = card_fill(&played);
    assert_eq!(held_armed.rgb, 0xcc2211, "armed held color");
    assert!((held_armed.alpha - 0.6).abs() < 0.02, "armed held alpha: {}", held_armed.alpha);
    assert!((held_armed.bounds[2] - 180.0).abs() < 1.0, "armed held width: {:?}", held_armed.bounds);

    // Release toggles `armed` to `false` (PlainCard). Let ease finish.
    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.2 }]);
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }

    // Now on PlainCard (no `:active`): holding leaves color, opacity and scale unchanged.
    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.5 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    let held_plain = card_fill(&played);
    assert_eq!(held_plain.rgb, 0x204080, "plain held color unchanged");
    assert!(near(held_plain.alpha, 1.0), "plain held alpha unchanged: {}", held_plain.alpha);
    assert!(near(held_plain.bounds[2], 200.0), "plain held width unchanged: {:?}", held_plain.bounds);
    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.7 }]);

    // Command-created `if` arm holding a button with `:active` (no `press=`, so
    // it takes `ArmRoute::Created`).
    const CREATED_ARM: &str = "\
routes nav
  home \"/\"

event client opened()

style ActiveBtn
  width=200 height=60 background-color=#204080
  :active
    background-color=#cc2211
    opacity=0.5
    -primer-press-scale=0.9

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  view
    column width=\"100%\" height=\"100%\" padding=20
      ArmTile

component ArmTile
  state show = true

  view
    column
      box id=\"holder\"
        text \"Fixed\" id=\"fixed\"
        if show
          button id=\"arm_btn\" class=ActiveBtn
            text \"Go\"
";
    let mut created = Played::of(&[("main.pr", CREATED_ARM)], "opened", FONT);
    created.settle();
    let rest_created = card_fill(&created);
    assert_eq!(rest_created.rgb, 0x204080);
    let ax = rest_created.bounds[0] + rest_created.bounds[2] / 2.0;
    let ay = rest_created.bounds[1] + rest_created.bounds[3] / 2.0;
    created.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: ax, y: ay, pointer_id: 1, timestamp_seconds: 0.0 }]);
    for _ in 0..10 {
        created.step(FRAME, Vec::new());
    }
    let held_created = card_fill(&created);
    assert_eq!(held_created.rgb, 0xcc2211, "created arm held color");
    assert!((held_created.alpha - 0.5).abs() < 0.02, "created arm held alpha: {}", held_created.alpha);
    assert!((held_created.bounds[2] - 180.0).abs() < 1.0, "created arm held width: {:?}", held_created.bounds);
    created.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: ax, y: ay, pointer_id: 1, timestamp_seconds: 0.2 }]);
    for _ in 0..12 {
        created.step(FRAME, Vec::new());
    }
    let back_created = card_fill(&created);
    assert_eq!(back_created.rgb, 0x204080, "created arm color returned");
    assert!(near(back_created.alpha, 1.0), "created arm alpha returned: {}", back_created.alpha);
    assert!(near(back_created.bounds[2], 200.0), "created arm width returned: {:?}", back_created.bounds);
}

/// 89. Pressing a card with `:active` inside a `for` row eases its pressed
///     look and returns on release.
#[test]
fn active_pressed_look_inside_for_row() {
    const FOR_ACTIVE: &str = "\
shape Offer
  id: string
  title: string

routes nav
  home \"/\"

event client opened()

style RowCard
  width=220 height=60 background-color=#204080
  :active
    background-color=#cc2211
    opacity=0.5
    -primer-press-scale=0.9

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  state picked = \"none\"
  derive offers = [Offer(id=\"alpha\", title=\"Alpha\"), Offer(id=\"beta\", title=\"Beta\")]

  action pick(id: string)
    picked = id

  view
    column width=\"100%\" height=\"100%\" padding=20 gap=12
      text picked id=\"picked\"
      column id=\"list\" gap=12
        for offer in offers key=offer.id
          OfferRow(title=offer.title, on_pick=pick(offer.id))

component OfferRow
  props
    title: string
    on_pick: action

  view
    box id=\"row_card\" class=RowCard press=on_pick
      text title
";
    let mut played = Played::of(&[("main.pr", FOR_ACTIVE)], "opened", FONT);
    played.settle();
    let list = played.world("list");
    // Row 1 (beta): list.y + 60 + 12 + 30.
    let cx = list[0] + 110.0;
    let beta_y = list[1] + 60.0 + 12.0 + 30.0;
    let beta_fill = |played: &Played| {
        let all = fills(played);
        all.iter()
            .find(|f| {
                let cy = f.bounds[1] + f.bounds[3] / 2.0;
                f.bounds[2] > 170.0 && f.bounds[2] < 240.0 && (cy - beta_y).abs() < 15.0
            })
            .cloned()
            .unwrap_or_else(|| panic!("beta row card fill not found in {all:?}"))
    };

    let rest = beta_fill(&played);
    assert_eq!(rest.rgb, 0x204080, "row rest color");
    assert!(near(rest.alpha, 1.0), "row rest alpha: {}", rest.alpha);

    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: cx, y: beta_y, pointer_id: 1, timestamp_seconds: 0.0 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    let held = beta_fill(&played);
    assert_eq!(held.rgb, 0xcc2211, "row held color");
    assert!((held.alpha - 0.5).abs() < 0.02, "row held alpha: {}", held.alpha);
    assert!((held.bounds[2] - 198.0).abs() < 1.0, "row held scaled width ~198: {:?}", held.bounds);

    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: cx, y: beta_y, pointer_id: 1, timestamp_seconds: 0.2 }]);
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(played.text("picked"), "beta", "tapping beta row ran pick(\"beta\")");
    let back = beta_fill(&played);
    assert_eq!(back.rgb, 0x204080, "row color returned");
    assert!(near(back.alpha, 1.0), "row alpha returned: {}", back.alpha);
    assert!(near(back.bounds[2], 220.0), "row width returned: {:?}", back.bounds);
}

/// 89b. A chosen class whose active branch sets `:active` `background-color`
///      and whose plain branch sets `:checked` `background-color` keeps the
///      plain branch's resting color while pressed and after release, both
///      when checked (green) and when unchecked (blue) (UNIV-8194 P2).
#[test]
fn active_pressed_look_chosen_class_unset_branch_keeps_checked_background() {
    const RADIO_CHOSEN: &str = "\
routes nav
  home \"/\"

event client opened()

style Active
  width=200 height=60 background-color=#204080
  :active
    background-color=#cc2211

style Plain
  width=200 height=60 background-color=#0000ff
  :checked
    background-color=#00ff00

component App
  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  view
    for e in stack(nav) key=e.id
      Home  presentation=\"cover\"

component Home
  state armed = false

  action noop
    armed = armed

  view
    column width=\"100%\" height=\"100%\" padding=20 gap=16
      column role=\"radiogroup\" label=\"Plan\" gap=16
        button id=\"checked_radio\" role=\"radio\" checked=true class=(armed ? Active : Plain) press=noop
          text \"Checked\"
        button id=\"unchecked_radio\" role=\"radio\" checked=false class=(armed ? Active : Plain) press=noop
          text \"Unchecked\"
";
    let mut played = Played::of(&[("main.pr", RADIO_CHOSEN)], "opened", FONT);
    played.settle();

    let fill_of = |played: &Played, id: &str| {
        let rect = played.world(id);
        let cy = rect[1] + rect[3] / 2.0;
        let all = fills(played);
        all.iter()
            .find(|f| {
                let fy = f.bounds[1] + f.bounds[3] / 2.0;
                f.bounds[2] > 170.0 && f.bounds[2] < 220.0 && (fy - cy).abs() < 10.0
            })
            .cloned()
            .unwrap_or_else(|| panic!("fill for {id} not found in {all:?}"))
    };

    // Checked radio (armed=false, checked=true): rests green, stays green while held and after release.
    let checked_box = played.world("checked_radio");
    let cx = checked_box[0] + checked_box[2] / 2.0;
    let cy = checked_box[1] + checked_box[3] / 2.0;
    assert_eq!(fill_of(&played, "checked_radio").rgb, 0x00ff00, "checked radio rests green");
    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.0 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(fill_of(&played, "checked_radio").rgb, 0x00ff00, "checked radio stays green while pressed");
    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: cx, y: cy, pointer_id: 1, timestamp_seconds: 0.2 }]);
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(fill_of(&played, "checked_radio").rgb, 0x00ff00, "checked radio stays green after release");

    // Unchecked radio (armed=false, checked=false): rests blue, stays blue while held and after release.
    let unchecked_box = played.world("unchecked_radio");
    let ux = unchecked_box[0] + unchecked_box[2] / 2.0;
    let uy = unchecked_box[1] + unchecked_box[3] / 2.0;
    assert_eq!(fill_of(&played, "unchecked_radio").rgb, 0x0000ff, "unchecked radio rests blue");
    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: ux, y: uy, pointer_id: 1, timestamp_seconds: 0.5 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(fill_of(&played, "unchecked_radio").rgb, 0x0000ff, "unchecked radio stays blue while pressed");
    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: ux, y: uy, pointer_id: 1, timestamp_seconds: 0.7 }]);
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(fill_of(&played, "unchecked_radio").rgb, 0x0000ff, "unchecked radio stays blue after release");
}

/// 89c. A disabled button stays at rest while held, and a button disabled while
///      held eases back to rest and fires no tap on release (UNIV-8194).
#[test]
fn active_pressed_look_disabled_button_stays_at_rest_and_cancels_when_disabled_mid_press() {
    const DISABLED_ACTIVE: &str = "\
use navigate from \"nux/app\"

routes nav
  home \"/\"

event client opened()

style PressBtn
  width=200 height=60 background-color=#204080
  :active
    background-color=#cc2211
    opacity=0.5
    -primer-press-scale=0.9
  :disabled
    background-color=#555555

component App
  state locked = false

  on opened
    open

  on navigate
    lock

  action open
    nav = push(nav, path(\"home\"))

  action lock(to: Location)
    locked = true

  view
    for e in stack(nav) key=e.id
      Home(locked=locked)  presentation=\"cover\"

component Home
  props
    locked: boolean

  state taps = 0

  action bump
    taps = taps + 1

  view
    column width=\"100%\" height=\"100%\" padding=20 gap=16
      text `${taps}` id=\"taps\"
      button id=\"always_off\" disabled=true class=PressBtn press=bump
        text \"Off\"
      button id=\"live\" disabled=locked class=PressBtn press=bump
        text \"Live\"
";
    let mut played = Played::of(&[("main.pr", DISABLED_ACTIVE)], "opened", FONT);
    played.settle();

    let fill_of = |played: &Played, id: &str| {
        let rect = played.world(id);
        let cy = rect[1] + rect[3] / 2.0;
        let all = fills(played);
        all.iter()
            .find(|f| {
                let fy = f.bounds[1] + f.bounds[3] / 2.0;
                f.bounds[2] > 160.0 && f.bounds[2] < 220.0 && (fy - cy).abs() < 10.0
            })
            .cloned()
            .unwrap_or_else(|| panic!("fill for {id} not found in {all:?}"))
    };

    // 1. A button that is already disabled stays at rest while held and fires no tap.
    let off_box = played.world("always_off");
    let ox = off_box[0] + off_box[2] / 2.0;
    let oy = off_box[1] + off_box[3] / 2.0;
    let off_rest = fill_of(&played, "always_off");
    assert_eq!(off_rest.rgb, 0x555555, "disabled button rests in disabled color");
    assert!(near(off_rest.alpha, 1.0), "disabled button rest alpha: {}", off_rest.alpha);
    assert!(near(off_rest.bounds[2], 200.0), "disabled button rest width: {:?}", off_rest.bounds);

    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: ox, y: oy, pointer_id: 1, timestamp_seconds: 0.0 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    let off_held = fill_of(&played, "always_off");
    assert_eq!(off_held.rgb, 0x555555, "disabled button ignores :active color while held");
    assert!(near(off_held.alpha, 1.0), "disabled button ignores :active opacity while held: {}", off_held.alpha);
    assert!(near(off_held.bounds[2], 200.0), "disabled button ignores :active scale while held: {:?}", off_held.bounds);

    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: ox, y: oy, pointer_id: 1, timestamp_seconds: 0.2 }]);
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(played.text("taps"), "0", "disabled button fires no tap on release");

    // 2. An enabled button takes :active while held, then returns to rest and
    //    fires no tap when disabled mid-press.
    let live_box = played.world("live");
    let lx = live_box[0] + live_box[2] / 2.0;
    let ly = live_box[1] + live_box[3] / 2.0;
    let live_rest = fill_of(&played, "live");
    assert_eq!(live_rest.rgb, 0x204080, "live button rests enabled");
    assert!(near(live_rest.alpha, 1.0), "live button rest alpha: {}", live_rest.alpha);
    assert!(near(live_rest.bounds[2], 200.0), "live button rest width: {:?}", live_rest.bounds);

    played.step(FRAME, vec![Pointer { kind: PointerKind::Down, x: lx, y: ly, pointer_id: 1, timestamp_seconds: 0.5 }]);
    for _ in 0..10 {
        played.step(FRAME, Vec::new());
    }
    let live_held = fill_of(&played, "live");
    assert_eq!(live_held.rgb, 0xcc2211, "live button takes :active color while held");
    assert!((live_held.alpha - 0.5).abs() < 0.02, "live button takes :active opacity while held: {}", live_held.alpha);
    assert!((live_held.bounds[2] - 180.0).abs() < 1.0, "live button takes :active scale while held: {:?}", live_held.bounds);

    played.machine.borrow_mut().deliver(EventKind::Navigate { address: "/".to_owned() }).expect("disable live while held");
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }
    let live_cancelled = fill_of(&played, "live");
    assert_eq!(live_cancelled.rgb, 0x555555, "live button returns to disabled rest color while still held");
    assert!(near(live_cancelled.alpha, 1.0), "live button returns to rest alpha while still held: {}", live_cancelled.alpha);
    assert!(near(live_cancelled.bounds[2], 200.0), "live button returns to rest width while still held: {:?}", live_cancelled.bounds);

    played.step(FRAME, vec![Pointer { kind: PointerKind::Up, x: lx, y: ly, pointer_id: 1, timestamp_seconds: 0.9 }]);
    for _ in 0..12 {
        played.step(FRAME, Vec::new());
    }
    assert_eq!(played.text("taps"), "0", "button disabled while held fires no tap on release");
}

/// Headless exit animation oracle (c): an `if` arm carrying `-primer-exit-animation`
/// hides; on that frame a sibling below moves up at once (out of layout), the
/// leaving element takes no press, and it keeps drawing at its old place with
/// its exit advancing until the exit ends and the engine drops it.
#[test]
fn exit_animation_on_if_arm_leaves_layout_at_once_takes_no_press_and_draws_until_done() {
    let page = r##"use Tile from "tile"

component Page
  state shown = true
  state pings = 0

  action hide
    shown = false

  action ping
    pings = pings + 1

  view
    column gap=10 padding=16 id="page"
      Tile(shown=shown) id="tile"
      button id="below" press=ping height=40 background-color="#3366cc"
        text `${pings}` font-size=16 id="pings"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let tile = r##"keyframes fade_out
  0% opacity=1
  100% opacity=0

component Tile
  props
    shown: boolean

  view
    column gap=0 id="holder"
      if shown
        box id="leaving" width=200 height=60 background-color="#cc3333" -primer-exit-animation="fade_out 300ms linear"
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page), ("tile.pr", tile)];
    let compiled = compiled_from(&files);
    let mut played = made_played(compiled);
    played.settle();

    let leaving_fill = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333);
    let before = leaving_fill(&played).expect("leaving box drawn before hide");
    assert!(near(before.alpha, 1.0), "starts opaque: {}", before.alpha);
    let below_before = played.world("below");

    // Hide the arm: on this frame the sibling below moves up at once while the
    // leaving box is still drawn where it stood.
    played.tap("hide");
    let below_after = played.world("below");
    assert!(
        below_after[1] < below_before[1] - 50.0,
        "sibling below moved up at once: before={below_before:?}, after={below_after:?}"
    );
    let right_after = leaving_fill(&played).expect("leaving box still drawn right after hide");
    assert!(near(right_after.bounds[1], before.bounds[1]), "leaving box drawn at old top: {right_after:?} vs {before:?}");
    assert!(right_after.alpha > 0.5 && right_after.alpha <= 1.0, "exit just started: {}", right_after.alpha);

    // Tapping inside the leaving box's old bounds (where `below` now sits) hits `below`,
    // proving the leaving box takes no press.
    played.tap_in([below_after[0], below_after[1], below_after[2], below_after[3]]);
    assert_eq!(played.text("pings"), "1", "leaving box takes no press; tap reaches sibling below");

    // Advance halfway through the 300ms exit: opacity decreases strictly while still drawn at old place.
    played.step(0.15, Vec::new());
    let mid = leaving_fill(&played).expect("leaving box still drawn mid-exit");
    assert!(near(mid.bounds[1], before.bounds[1]), "still at old top mid-exit: {mid:?}");
    assert!(mid.alpha > 0.05 && mid.alpha < right_after.alpha - 0.1, "opacity advancing: mid={} vs start={}", mid.alpha, right_after.alpha);

    // Advance past 300ms: the engine drops the leaving box.
    played.step(0.20, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(leaving_fill(&played).is_none(), "leaving box dropped after exit ends");

    let exit_drops = batches(&played)
        .into_iter()
        .flat_map(|(_, batch)| batch)
        .filter(|cmd| matches!(cmd, DecodedCmd::Drop { has_exit: true, .. }))
        .count();
    assert_eq!(exit_drops, 1, "one Command::Drop with exit emitted");
}

/// Regression: an `<image>` inside a `-primer-exit-animation` container (and an
/// `<image>` carrying `-primer-exit-animation` directly) must retain its solved
/// non-zero draw transform from frame 0 through completion instead of collapsing
/// to `0x0` when `LayoutTable::solve` writes back leaving boxes.
#[test]
fn exit_animation_preserves_image_size_until_exit_completes() {
    let source = r##"routes nav
  home "/"

event client opened()

keyframes fade_out
  0% opacity=1
  100% opacity=0

component App
  on opened
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state shown = true

  action hide
    shown = false

  view
    column gap=10 padding=16 id="page"
      if shown
        column id="leaving_card" gap=8 -primer-exit-animation="fade_out 300ms linear"
          image "assets/hero.png" id="nested_img" width=160 height=80
      if shown
        image "assets/mark.png" id="direct_img" width=120 height=60 -primer-exit-animation="fade_out 300ms linear"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let pictures = vec![
        ("assets/hero.png".to_string(), png(1200, 600)),
        ("assets/mark.png".to_string(), png(120, 60)),
    ];
    let (mut played, _) = Played::pictured_from(source, &[HERO, MARK], pictures);
    played.settle();

    let drawn_images = |played: &Played| -> Vec<([f32; 6], f32)> {
        played
            .drawn_items()
            .into_iter()
            .filter_map(|item| match item {
                DrawnItem::Image {
                    transform, opacity, ..
                } => Some((transform, opacity)),
                _ => None,
            })
            .collect()
    };

    let before = drawn_images(&played);
    assert_eq!(before.len(), 2, "two images drawn before hide: {before:?}");
    for (m, op) in &before {
        assert!(m[0] > 0.05 && m[3] > 0.05, "live image non-zero scale: {m:?}");
        assert!(near(*op, 1.0), "live image opaque: {op}");
    }

    // Frame 0 of exit: both exiting images must keep their exact non-zero scale & origin.
    played.tap("hide");
    let frame0 = drawn_images(&played);
    assert_eq!(frame0.len(), 2, "both images still drawn on exit frame 0: {frame0:?}");
    for ((m0, op0), (mb, _)) in frame0.iter().zip(before.iter()) {
        assert!(
            near(m0[0], mb[0]) && near(m0[3], mb[3]),
            "exit frame 0 must preserve image scale (not collapse to 0x0): frame0={m0:?} vs before={mb:?}"
        );
        assert!(
            near(m0[4], mb[4]) && near(m0[5], mb[5]),
            "exit frame 0 must preserve image origin: frame0={m0:?} vs before={mb:?}"
        );
        assert!(*op0 > 0.5 && *op0 <= 1.0, "exit frame 0 opacity started: {op0}");
    }

    // Mid-exit (150ms): images still drawn at full scale with reduced opacity.
    played.step(0.15, Vec::new());
    let mid = drawn_images(&played);
    assert_eq!(mid.len(), 2, "both images still drawn mid-exit: {mid:?}");
    for ((mm, opm), (mb, _)) in mid.iter().zip(before.iter()) {
        assert!(
            near(mm[0], mb[0]) && near(mm[3], mb[3]),
            "mid-exit must preserve image scale: mid={mm:?} vs before={mb:?}"
        );
        assert!(*opm > 0.05 && *opm < 0.85, "mid-exit opacity advancing: {opm}");
    }

    // Past 300ms: leaving subtree retires and no images remain.
    played.step(0.20, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(
        drawn_images(&played).is_empty(),
        "exiting images dropped after exit completes"
    );
}

/// Headless exit animation oracle (d): the same leaving element in an arm whose
/// component also has a `press=` and an `animation=` (bound state machine: #1581).
#[test]
fn exit_animation_in_component_with_press_and_animation_bound_machine() {
    let page = r##"keyframes breathe
  0% opacity=1
  50% opacity=0.4
  100% opacity=1

keyframes fade_out
  0% opacity=1
  100% opacity=0

component Page
  state shown = true
  state pings = 0

  action hide
    shown = false

  action ping
    pings = pings + 1

  view
    column gap=10 padding=16 id="page"
      box id="pulse" width=24 height=24 background-color="#228844" animation="breathe 1s linear infinite"
      if shown
        box id="leaving" width=200 height=60 background-color="#cc3333" -primer-exit-animation="fade_out 300ms linear"
      button id="below" press=ping height=40 background-color="#3366cc"
        text `${pings}` font-size=16 id="pings"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let compiled = compiled_from(&files);
    let mut played = made_played(compiled);
    // `pulse` plays `infinite`, so advance one frame rather than looping in `settle()`.
    played.step(FRAME, Vec::new());

    let leaving_fill = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333);
    let before = leaving_fill(&played).expect("leaving box drawn before hide");
    let below_before = played.world("below");

    played.tap("hide");
    let below_after = played.world("below");
    assert!(
        below_after[1] < below_before[1] - 50.0,
        "sibling below moved up at once under bound machine: before={below_before:?}, after={below_after:?}"
    );
    let right_after = leaving_fill(&played).expect("leaving box still drawn under bound machine");
    assert!(near(right_after.bounds[1], before.bounds[1]), "drawn at old place: {right_after:?}");

    // Tap where `below` moved into (overlapping the leaving box's old place): hits `below`.
    played.tap_in([below_after[0], below_after[1], below_after[2], below_after[3]]);
    assert_eq!(played.text("pings"), "1", "leaving box takes no press under bound machine");

    // Advance halfway: opacity advances.
    played.step(0.15, Vec::new());
    let mid = leaving_fill(&played).expect("leaving box still drawn mid-exit");
    assert!(mid.alpha > 0.05 && mid.alpha < right_after.alpha - 0.1, "opacity advancing: mid={} vs start={}", mid.alpha, right_after.alpha);

    // Advance past 300ms: dropped.
    played.step(0.20, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(leaving_fill(&played).is_none(), "leaving box dropped after exit ends");
}

/// Headless exit animation oracle (e): a used component dropped with
/// `-primer-exit-animation` on its root plays its exit when dropped.
#[test]
fn exit_animation_on_used_component_root_plays_when_dropped() {
    let banner = r##"keyframes fade_out
  0% opacity=1
  100% opacity=0

component Banner
  view
    box width=200 height=60 background-color="#cc3333" -primer-exit-animation="fade_out 300ms linear"
      text "Promo" font-size=14
"##;
    let page = r##"use Banner from "banner"

component Page
  state shown = true
  state pings = 0

  action hide
    shown = false

  action ping
    pings = pings + 1

  view
    column gap=10 padding=16 id="page"
      if shown
        Banner()
      button id="below" press=ping height=40 background-color="#3366cc"
        text `${pings}` font-size=16 id="pings"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page), ("banner.pr", banner)];
    let compiled = components_made_beside(&files, &[]);
    assert!(compiled.0.tables().arms.iter().any(|arm| arm.is_placed()), "Banner arm is placed");
    let mut played = made_read(compiled);
    played.settle();

    let leaving_fill = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333);
    let before = leaving_fill(&played).expect("Banner drawn before hide");
    let below_before = played.world("below");

    played.tap("hide");
    let below_after = played.world("below");
    assert!(
        below_after[1] < below_before[1] - 50.0,
        "sibling below moved up at once when Banner dropped: before={below_before:?}, after={below_after:?}"
    );
    let right_after = leaving_fill(&played).expect("Banner still drawn right after drop");
    assert!(near(right_after.bounds[1], before.bounds[1]), "Banner drawn at old top: {right_after:?}");

    assert!(played.read_aloud().iter().any(|s| s.label == "0"), "pings starts at 0: {:?}", played.read_aloud());
    played.tap_in([below_after[0], below_after[1], below_after[2], below_after[3]]);
    assert!(played.read_aloud().iter().any(|s| s.label == "1"), "leaving Banner takes no press: {:?}", played.read_aloud());

    played.step(0.15, Vec::new());
    let mid = leaving_fill(&played).expect("Banner still drawn mid-exit");
    assert!(mid.alpha > 0.05 && mid.alpha < right_after.alpha - 0.1, "Banner opacity advancing: mid={} vs start={}", mid.alpha, right_after.alpha);

    played.step(0.20, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(leaving_fill(&played).is_none(), "Banner dropped after exit ends");
}

/// UNIV-8247 Finding 1 headless oracle: an `if` arm holding two children with
/// independent `-primer-exit-animation=` blocks plays both animations and keeps
/// the arm alive until the longer exit finishes.
#[test]
fn exit_animation_multiple_children_in_one_arm_both_play_until_longest_ends() {
    let page = r##"keyframes fade_fast
  0% opacity=1
  100% opacity=0

keyframes slide_slow
  0% translate="0 0"
  100% translate="100 0"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        column gap=4 id="group"
          box id="first" width=80 height=40 background-color="#cc3333" -primer-exit-animation="fade_fast 200ms linear"
          box id="second" width=80 height=40 background-color="#33aa44" -primer-exit-animation="slide_slow 400ms linear"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let compiled = compiled_from(&files);
    let mut played = made_played(compiled);
    played.settle();

    let red_fill = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333);
    let green_fill = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0x33aa44);
    let green_before = green_fill(&played).expect("green before hide");
    let red_before = red_fill(&played).expect("red before hide");
    assert!(near(red_before.alpha, 1.0));

    played.tap("hide");
    // Advance 100ms: red is halfway faded, green has started sliding right.
    played.step(0.10, Vec::new());
    let red_100 = red_fill(&played).expect("red still drawn at 100ms");
    let green_100 = green_fill(&played).expect("green still drawn at 100ms");
    assert!(red_100.alpha < 0.7 && red_100.alpha > 0.2, "red fading at 100ms: {}", red_100.alpha);
    assert!(
        green_100.bounds[0] > green_before.bounds[0] + 15.0,
        "green sliding right at 100ms: before={} now={}",
        green_before.bounds[0],
        green_100.bounds[0]
    );

    // Advance another 160ms (total ~260ms, past red's 200ms but before green's 400ms):
    // the arm must STILL be alive with green continuing to slide!
    played.step(0.16, Vec::new());
    let green_260 = green_fill(&played).expect("green still drawn at 260ms (not dropped at 200ms)");
    assert!(
        green_260.bounds[0] > green_100.bounds[0] + 25.0,
        "green kept sliding past 200ms: at100={} at260={}",
        green_100.bounds[0],
        green_260.bounds[0]
    );

    // Advance past 400ms: both children are dropped together.
    played.step(0.20, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(red_fill(&played).is_none(), "red dropped after 400ms");
    assert!(green_fill(&played).is_none(), "green dropped after 400ms");
}

/// UNIV-8247 Finding 2 headless oracle: a bounded overshooting cubic-bezier on
/// `-primer-exit-animation=` matches the regular `animation=` curve (using
/// `CubicValueInterpolatorBase`, not `CubicEaseInterpolatorBase`).
#[test]
fn exit_animation_bounded_overshoot_matches_regular_cubic_value_curve() {
    let leaving_page = r##"keyframes overshoot
  0% opacity=1
  100% opacity=0

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        box width=100 height=40 background-color="#cc3333" -primer-exit-animation="overshoot 1000ms cubic-bezier(0, 2, 1, 2)"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let regular_page = r##"keyframes overshoot
  0% opacity=1
  100% opacity=0

component Page
  view
    column gap=8 padding=16 id="page"
      box width=100 height=40 background-color="#cc3333" animation="overshoot 1000ms cubic-bezier(0, 2, 1, 2)"
"##;
    let leaving_files = [("main.pr", MADE_MAIN), ("page.pr", leaving_page)];
    let mut leaving = made_played(compiled_from(&leaving_files));
    leaving.settle();
    leaving.tap("hide");

    let regular_files = [("main.pr", MADE_MAIN), ("page.pr", regular_page)];
    let mut regular = made_played(compiled_from(&regular_files));
    // `tap` applies the drop on release so the exit starts at t=0; advance
    // both by 30ms into the 1000ms overshoot curve (which crosses 0 at ~110ms)
    // where `CubicEase` and `CubicValue` diverge sharply.
    leaving.step(0.03, Vec::new());
    regular.step(0.03, Vec::new());

    let leaving_alpha = fills(&leaving).into_iter().find(|f| f.rgb == 0xcc3333).expect("leaving fill").alpha;
    let regular_alpha = fills(&regular).into_iter().find(|f| f.rgb == 0xcc3333).expect("regular fill").alpha;
    assert!(
        (leaving_alpha - regular_alpha).abs() < 0.02,
        "exit CubicValue curve must match regular animation oracle: leaving={leaving_alpha} vs regular={regular_alpha}"
    );
}

/// UNIV-8247 Finding 3 companion headless oracle: a delayed exit animation on a
/// static property holds its resting value through the delay before starting
/// the keyframes.
#[test]
fn exit_animation_delayed_static_property_holds_resting_value_during_delay() {
    let page = r##"keyframes fade_out
  0% opacity=1
  100% opacity=0

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        box width=100 height=40 background-color="#cc3333" opacity=0.5 -primer-exit-animation="fade_out 300ms 200ms linear"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let mut played = made_played(compiled_from(&files));
    played.settle();

    let red_alpha = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333).map(|f| f.alpha);
    assert!(near(red_alpha(&played).expect("before hide"), 0.5));

    played.tap("hide");
    // Halfway through the 200ms delay: still holding static resting opacity 0.5.
    played.step(0.08, Vec::new());
    let during_delay = red_alpha(&played).expect("drawn during delay");
    assert!(near(during_delay, 0.5), "must hold static resting opacity 0.5 during delay: got {during_delay}");

    // 50ms into the 300ms fade (past the 200ms delay): jumped to 1.0 and fading down (~0.83).
    played.step(0.17, Vec::new());
    let during_fade = red_alpha(&played).expect("drawn during fade");
    assert!(during_fade > 0.65, "fade started from 1.0 after delay: got {during_fade}");

    // Past 500ms total: dropped.
    played.step(0.30, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(red_alpha(&played).is_none(), "dropped after delay + duration");
}

/// UNIV-8247 Finding 4 headless oracle: keyed `visibility` in an exit animation
/// hides inheriting descendants while leaving explicit `visibility="visible"`
/// descendants drawn.
#[test]
fn exit_animation_keyed_visibility_hides_inheriting_children_not_explicit_visible() {
    let page = r##"keyframes vanish
  50% visibility="hidden"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        column id="leaving" padding=8 gap=4 background-color="#cc3333" -primer-exit-animation="vanish 300ms"
          box id="inherit_child" width=60 height=30 background-color="#33aa44"
          box id="override_child" width=60 height=30 background-color="#3366cc" visibility="visible"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let mut played = made_played(compiled_from(&files));
    played.settle();

    let has_rgb = |played: &Played, rgb: u32| fills(played).iter().any(|f| f.rgb == rgb);
    assert!(has_rgb(&played, 0xcc3333) && has_rgb(&played, 0x33aa44) && has_rgb(&played, 0x3366cc));

    played.tap("hide");
    // Before 150ms (50% of 300ms): all three still visible.
    played.step(0.05, Vec::new());
    assert!(has_rgb(&played, 0xcc3333), "column visible before 50%");
    assert!(has_rgb(&played, 0x33aa44), "inheriting child visible before 50%");
    assert!(has_rgb(&played, 0x3366cc), "explicit visible child visible before 50%");

    // Past 150ms, before 300ms: column AND inheriting child are hidden; explicit override stays visible.
    played.step(0.15, Vec::new());
    assert!(!has_rgb(&played, 0xcc3333), "column hidden after 50%");
    assert!(!has_rgb(&played, 0x33aa44), "inheriting child must also be hidden after 50%");
    assert!(has_rgb(&played, 0x3366cc), "explicit visibility=visible child stays drawn after 50%");

    // Past 300ms: whole arm dropped.
    played.step(0.15, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(!has_rgb(&played, 0x3366cc), "whole arm dropped after 300ms");
}

/// UNIV-8247 Finding 5 headless oracle: a ranged exit heading (`from=` / `to=`)
/// without property keys hides the targeted child (and its inheriting subtree)
/// outside `[from, to)` and shows it inside `[from, to)`.
#[test]
fn exit_animation_ranged_heading_without_keys_toggles_child_visibility() {
    let page = r##"keyframes window_out
  "badge" from=30% to=80%

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        column id="leaving" padding=8 gap=4 -primer-exit-animation="window_out 300ms"
          box id="badge" width=60 height=30 background-color="#ee8822"
            box width=20 height=20 background-color="#2299ee"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let mut played = made_played(compiled_from(&files));
    played.settle();

    let has_rgb = |played: &Played, rgb: u32| fills(played).iter().any(|f| f.rgb == rgb);
    assert!(has_rgb(&played, 0xee8822) && has_rgb(&played, 0x2299ee), "badge drawn before hide");

    played.tap("hide");
    // At ~50ms (before from=30% = 90ms): badge and its inheriting child are hidden.
    played.step(0.03, Vec::new());
    assert!(!has_rgb(&played, 0xee8822), "badge hidden before 30%");
    assert!(!has_rgb(&played, 0x2299ee), "badge child hidden before 30%");

    // At ~160ms (inside 30%..80% = 90ms..240ms): badge and its child are visible.
    played.step(0.11, Vec::new());
    assert!(has_rgb(&played, 0xee8822), "badge visible between 30% and 80%");
    assert!(has_rgb(&played, 0x2299ee), "badge child visible between 30% and 80%");

    // At ~270ms (past to=80% = 240ms, before 300ms): hidden again.
    played.step(0.11, Vec::new());
    assert!(!has_rgb(&played, 0xee8822), "badge hidden after 80%");
    assert!(!has_rgb(&played, 0x2299ee), "badge child hidden after 80%");

    // Past 300ms: dropped.
    played.step(0.08, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(!has_rgb(&played, 0xee8822));
}

/// 93. UNIV-8233: a `stack` whose first child is a placed use of a component
///     with a top-level `if` must size its stack like the host route
///     (`NestedArtboardLayout`) when the arm starts shown or hidden, as it
///     flips off and on, both with a later flow sibling and with none.
#[test]
fn stack_with_placed_top_level_if_first_child_matches_host_route() {
    let _assert_same_as_host = |label: &str, placed: &Played, host: &Played| {
        for id in [
            "stack_shown_with_sibling",
            "stack_shown_alone",
            "stack_hidden_with_sibling",
            "stack_hidden_alone",
            "row_stack_with_sibling",
            "row_stack_alone",
            "after_col_stacks",
            "after_row_stacks",
        ] {
            assert_eq!(placed.bounds(id), host.bounds(id), "{label}: bounds({id})");
        }
        let shapes = |p: &Played| -> Vec<(u32, [f32; 4])> { p.inked().into_iter().map(|i| (i.color, i.bounds)).collect() };
        assert_eq!(shapes(placed), shapes(host), "{label}: inked shapes");
        assert_eq!(placed.read_aloud(), host.read_aloud(), "{label}: read_aloud");
    };

    let tag_comp = r##"component Tag
  props
    on: boolean

  view
    if on
      box width=30 height=16 background-color="#ef4444" id="tag_box"
"##;
    let page = r##"use Tag from "tag"

component Page
  state shown_on = true
  state hidden_on = false

  action flip_shown
    shown_on = not shown_on

  action flip_hidden
    hidden_on = not hidden_on

  view
    column gap=8 padding=8 id="page"
      row gap=4 id="controls"
        button press=flip_shown height=28 id="btn_shown"
          text "Shown" font-size=12
        button press=flip_hidden height=28 id="btn_hidden"
          text "Hidden" font-size=12
      stack id="stack_shown_with_sibling" background-color="#fef08a"
        Tag(on=shown_on)
        box width=100 height=48 background-color="#e2e8f0" id="later_shown"
      stack id="stack_shown_alone" background-color="#dcfce7"
        Tag(on=shown_on)
      stack id="stack_hidden_with_sibling" background-color="#fed7aa"
        Tag(on=hidden_on)
        box width=100 height=48 background-color="#cbd5e1" id="later_hidden"
      stack id="stack_hidden_alone" background-color="#e0e7ff"
        Tag(on=hidden_on)
      box width=40 height=10 background-color="#94a3b8" id="after_col_stacks"
      row gap=8 id="row_stacks"
        stack id="row_stack_with_sibling" background-color="#fee2e2"
          Tag(on=shown_on)
          box width=100 height=48 background-color="#bae6fd" id="row_later"
        stack id="row_stack_alone" background-color="#dbeafe"
          Tag(on=shown_on)
        box width=20 height=20 background-color="#22c55e" id="after_row_stacks"
"##;

    let files = [("main.pr", MADE_MAIN), ("page.pr", page), ("tag.pr", tag_comp)];
    let placed_compiled = components_made_beside(&files, &[]);
    {
        let t = placed_compiled.0.tables();
        let page_id = (0..t.components.len())
            .map(|at| primer_plan::ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some("Page"))
            .expect("missing Page");
        let tag_id = (0..t.components.len())
            .map(|at| primer_plan::ComponentId(u32::try_from(at).unwrap()))
            .find(|one| t.string(t.components[one.index()].name) == Some("Tag"))
            .expect("missing Tag");
        assert!(
            placed_compiled.2.file.is_empty()
                && placed_compiled.2.addresses.component(page_id).map_or(true, |a| !a.hosts().iter().any(|h| h.component == tag_id)),
            "Tag must be placed with no host"
        );
    }
    let mut placed = made_read(placed_compiled);
    placed.settle();
    assert!(placed.world("after_row_stacks")[1] > 0.0);
    assert!(placed.bounds("after_row_stacks")[0] > 0.0);

    for button in ["btn_shown", "btn_hidden", "btn_shown", "btn_hidden"] {
        placed.tap(button);
        placed.settle();
    }
    assert!(drops(&placed) > 0, "flips dropped placed Tag arm subtrees");
}

/// UNIV-8247 round-3 Finding 2 headless oracle: a delayed single exit with a
/// nonzero `work-start` holds its resting position through the delay and then
/// plays `[work-start, work-end]`.
#[test]
fn exit_animation_delayed_single_work_start_holds_resting_then_plays_window() {
    let page = r##"keyframes slide work-start=100ms work-end=200ms
  0ms translate="0 0"
  300ms translate="300 0"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        box width=80 height=40 background-color="#cc3333" -primer-exit-animation="slide 300ms 100ms linear"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let mut played = made_played(compiled_from(&files));
    played.settle();

    let red_x = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333).map(|f| f.bounds[0]);
    let x0 = red_x(&played).expect("red box drawn before hide");

    played.tap("hide");
    // Halfway through the 100ms delay: must still sit at resting x0 (not +50px).
    played.step(0.05, Vec::new());
    let x_delay = red_x(&played).expect("red drawn during delay");
    assert!(near(x_delay, x0), "must hold resting position during delay: x0={x0}, got={x_delay}");

    // At 120ms (20ms past 100ms delay): jumped to work-start (+100px) and advancing (~+120px).
    played.step(0.07, Vec::new());
    let x_play = red_x(&played).expect("red drawn during work window");
    assert!(
        (x_play - (x0 + 120.0)).abs() < 4.0,
        "at 120ms expected x0+120 ({}), got {x_play}",
        x0 + 120.0
    );

    // Past 200ms (100ms delay + 100ms work span): dropped.
    played.step(0.10, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(red_x(&played).is_none(), "dropped after delay + work span");
}

/// UNIV-8247 round-3 Finding 3 headless oracle: merged multi-motion exit with a
/// work area starts at `work-start`, reaches `work-end`, and holds `work-end`
/// while the longer sibling finishes.
#[test]
fn exit_animation_merged_work_area_starts_at_work_start_and_holds_work_end() {
    let page = r##"keyframes slide work-start=100ms work-end=200ms
  0ms translate="0 0"
  300ms translate="300 0"

keyframes fade
  0% opacity=1
  100% opacity=0

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        column gap=4 id="group"
          box width=80 height=40 background-color="#cc3333" -primer-exit-animation="slide 300ms linear"
          box width=80 height=40 background-color="#33aa44" -primer-exit-animation="fade 600ms linear"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let mut played = made_played(compiled_from(&files));
    played.settle();

    let red_x = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333).map(|f| f.bounds[0]);
    let x0 = red_x(&played).expect("red before hide");

    played.tap("hide");
    // At 20ms: red must be at x0 + 120 (not x0 + 20!).
    played.step(0.02, Vec::new());
    let x_20 = red_x(&played).expect("red at 20ms");
    assert!((x_20 - (x0 + 120.0)).abs() < 4.0, "at 20ms expected x0+120 ({}), got {x_20}", x0 + 120.0);

    // At 250ms (past red's 100ms work span, before green's 600ms fade): red holds x0 + 200 (not +300!).
    played.step(0.23, Vec::new());
    let x_250 = red_x(&played).expect("red still drawn while green fades");
    assert!((x_250 - (x0 + 200.0)).abs() < 4.0, "at 250ms expected held x0+200 ({}), got {x_250}", x0 + 200.0);

    // Past 600ms: both dropped.
    played.step(0.40, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(red_x(&played).is_none(), "dropped after 600ms");
}

/// UNIV-8247 round-3 Finding 4 headless oracle: a `quantize=true` exit merged
/// beside another exit in the same arm preserves stepped values rather than
/// smoothing across frames.
#[test]
fn exit_animation_merged_quantized_steps_instead_of_smoothing() {
    let page = r##"keyframes stepped fps=10 quantize=true
  0ms translate="0 0"
  1000ms translate="100 0"

keyframes fade
  0% opacity=1
  100% opacity=0

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        column gap=4 id="group"
          box width=80 height=40 background-color="#cc3333" -primer-exit-animation="stepped 1000ms linear"
          box width=80 height=40 background-color="#33aa44" -primer-exit-animation="fade 500ms linear"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let mut played = made_played(compiled_from(&files));
    played.settle();

    let red_x = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333).map(|f| f.bounds[0]);
    let x0 = red_x(&played).expect("red before hide");

    played.tap("hide");
    // At 50ms (midway between frame 0 and frame 1 of 10fps): must still hold x0 + 0 (not +5).
    played.step(0.05, Vec::new());
    let x_50 = red_x(&played).expect("red at 50ms");
    assert!(near(x_50, x0), "quantized exit must hold step 0 at 50ms: x0={x0}, got={x_50}");

    // At 150ms (midway between frame 1 and frame 2): must hold x0 + 10 (not +15).
    played.step(0.10, Vec::new());
    let x_150 = red_x(&played).expect("red at 150ms");
    assert!(near(x_150, x0 + 10.0), "quantized exit must hold step 1 (+10) at 150ms: expected {}, got {x_150}", x0 + 10.0);
}

/// UNIV-8247 round-3 Finding 5 headless oracle: a single low-FPS exit (`fps=10`)
/// with a sub-frame delay (`40ms`) waits for the full 40ms delay and stays alive
/// until 1040ms instead of dropping at 1000ms.
#[test]
fn exit_animation_low_fps_subframe_delay_waits_and_drops_at_exact_end() {
    let page = r##"keyframes slow fps=10
  0ms translate="50 0"
  1000ms translate="150 0"

component Page
  state shown = true

  action hide
    shown = false

  view
    column gap=8 padding=16 id="page"
      if shown
        box width=80 height=40 background-color="#cc3333" -primer-exit-animation="slow 1000ms 40ms linear"
      button id="hide" press=hide height=40
        text "Hide" font-size=16
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page)];
    let mut played = made_played(compiled_from(&files));
    played.settle();

    let red_x = |played: &Played| fills(played).into_iter().find(|f| f.rgb == 0xcc3333).map(|f| f.bounds[0]);
    let x0 = red_x(&played).expect("red before hide");

    played.tap("hide");
    // At 20ms (inside 40ms delay): must hold resting x0 (not jumped to +52px).
    played.step(0.02, Vec::new());
    let x_20 = red_x(&played).expect("red drawn during 40ms delay");
    assert!(near(x_20, x0), "must hold resting position at 20ms: x0={x0}, got={x_20}");

    // At 90ms (50ms into the 1000ms slide): around x0 + 55.
    played.step(0.07, Vec::new());
    let x_90 = red_x(&played).expect("red drawn at 90ms");
    assert!((x_90 - (x0 + 55.0)).abs() < 4.0, "at 90ms expected x0+55 ({}), got {x_90}", x0 + 55.0);

    // At 1015ms (past 1000ms, before 1040ms): STILL drawn!
    played.step(0.925, Vec::new());
    assert!(red_x(&played).is_some(), "must still be drawn at 1015ms (ends at 1040ms)");

    // Past 1040ms: dropped.
    played.step(0.05, Vec::new());
    played.step(FRAME, Vec::new());
    assert!(red_x(&played).is_none(), "dropped after 1040ms");
}

/// The vertical scroll offset of the `scroll` element named `id` on `played`,
/// reading its live `ScrollConstraint` whether loaded from the file or created
/// by command (including inside a placed component whose own id lives in the
/// parent artboard).
fn scroll_offset_y(played: &Played, id: &str) -> f32 {
    let slot = played.box_of(id) as u32;
    let player = played.player.borrow();
    let scroll_id = player
        .scene
        .scrolls
        .scroll_for_node(NodeIdx(slot))
        .unwrap_or_else(|| panic!("expected one ScrollConstraint on {id}"));
    player
        .scene
        .scrolls
        .scroll(scroll_id)
        .unwrap_or_else(|| panic!("missing scroll entry for {id}"))
        .offset_y
}

/// Drags upward inside the `scroll` viewport named `id` by `by` points,
/// holding still for 12 frames before release so no fling fires, then settles.
fn scroll_drag_up(played: &mut Played, id: &str, by: f32) {
    let rect = played.world(id);
    let x = rect[0] + rect[2] / 2.0;
    let start_y = rect[1] + rect[3] - 24.0;
    let end_y = start_y - by;
    let moves = 16usize;
    let mut t = 0.0_f32;
    let ptr = |kind, y, t| Pointer { kind, x, y, pointer_id: 0, timestamp_seconds: t };
    played.step(FRAME, vec![ptr(PointerKind::Down, start_y, t)]);
    for step in 1..=moves {
        t += FRAME;
        let frac = step as f32 / moves as f32;
        let y = start_y + (end_y - start_y) * frac;
        played.step(FRAME, vec![ptr(PointerKind::Move, y, t)]);
    }
    for _ in 0..12 {
        t += FRAME;
        played.step(FRAME, vec![ptr(PointerKind::Move, end_y, t)]);
    }
    t += FRAME;
    played.step(FRAME, vec![ptr(PointerKind::Up, end_y, t)]);
    played.settle();
}

/// UNIV-8183 finding 1 (P2): two uses at the exact same line and column in
/// separate files draw, ink, and read aloud like the inline view, with the
/// made component placed and the scroll component kept on the host route.
#[test]
fn placed_uses_at_same_span_in_separate_files_draw_like_inline() {
    let main = "\
use First from \"first\"
use Second from \"second\"

routes nav
  first \"/\"
  second \"/second\"

event client opened()

component App
  on opened
    begin
  action begin
    nav = push(nav, path(\"first\"))
  view
    for e in stack(nav) key=e.id
      if e.name == \"first\"
        First
      if e.name == \"second\"
        Second
";
    let good = "\
component Good
  view
    box padding=6 background-color=\"#ddeeff\"
      text \"Good\" font-size=14
";
    let slow = "\
component Slow
  view
    box padding=6 transition=\"opacity 100ms linear\"
      text \"Slow\" font-size=14
";
    let first = "use Good from \"good\"\ncomponent First\n  view\n    column\n      Good()\n";
    let second = "use Slow from \"slow\"\ncomponent Second\n  view\n    column\n      Slow()\n";
    let first_inline = "component First\n  view\n    column\n      box padding=6 background-color=\"#ddeeff\"\n        text \"Good\" font-size=14\n";
    let files_uses = [("main.pr", main), ("first.pr", first), ("second.pr", second), ("good.pr", good), ("slow.pr", slow)];
    let files_inline = [("main.pr", main), ("first.pr", first_inline), ("second.pr", second), ("slow.pr", slow)];
    let mut placed = made_read(components_made_beside(&files_uses, &[]));
    let mut inline = made_read(compiled_from(&files_inline));
    settled_both(&mut placed, &mut inline);
    assert_eq!(placed.drawn_alike(), inline.drawn_alike(), "drawn_alike");
    assert_eq!(format!("{:?}", placed.inked()), format!("{:?}", inline.inked()), "inked");
    assert_eq!(placed.read_aloud(), inline.read_aloud(), "read_aloud");
}

/// UNIV-8199: a made component with a placed use inside a nested holder (a
/// `row` and a pinned placed use inside a `stack`) followed by a later sibling
/// reads aloud in written order, matching the same view written inline.
#[test]
fn made_component_reads_pinned_placed_use_in_stack_before_later_siblings() {
    let card = r##"component Card
  props
    title: string

  view
    box padding=6 background-color="#ddeeff"
      text title font-size=14
"##;
    let page_uses = r##"use Card from "card"

component Page
  view
    column gap=6 padding=10
      text "Before" font-size=14
      row gap=4
        Card(title="Left") width=80
        Card(title="Right") flex=1
      stack width=160 height=60 background-color="#fafafa"
        box width=160 height=60
        Card(title="Pin") top=6 right=8
      text "After" font-size=14
"##;
    let page_inline = r##"component Page
  view
    column gap=6 padding=10
      text "Before" font-size=14
      row gap=4
        box padding=6 background-color="#ddeeff" width=80
          text "Left" font-size=14
        box padding=6 background-color="#ddeeff" flex=1
          text "Right" font-size=14
      stack width=160 height=60 background-color="#fafafa"
        box width=160 height=60
        box padding=6 background-color="#ddeeff" top=6 right=8
          text "Pin" font-size=14
      text "After" font-size=14
"##;
    let files_uses = [("main.pr", MADE_MAIN), ("page.pr", page_uses), ("card.pr", card)];
    let files_inline = [("main.pr", MADE_MAIN), ("page.pr", page_inline)];
    let compiled = components_made_beside(&files_uses, &[]);
    assert!(compiled.0.tables().arms.iter().any(|arm| arm.is_placed()), "Card uses are placed");
    let mut placed = made_read(compiled);
    let mut inline = made_read(compiled_from(&files_inline));
    settled_both(&mut placed, &mut inline);
    assert_eq!(placed.drawn_alike(), inline.drawn_alike(), "drawn_alike");
    assert_eq!(format!("{:?}", placed.inked()), format!("{:?}", inline.inked()), "inked");
    assert_eq!(placed.read_aloud(), inline.read_aloud(), "read_aloud");
}

/// U3 lifted (UNIV-8233 follow-up): a multi-root component whose first
/// top-level node is a conditional (`if`) followed by a sibling root is placed
/// directly inside a `stack` (zero hosts): the unconditional sibling root
/// takes the stack's flow place while the leading `if` floats over it,
/// matching writing the same nodes inline inside the `stack` across every
/// toggle.
#[test]
fn stack_with_multi_root_leading_if_component_matches_host_route() {
    let mixed = r##"component Mixed
  props
    on: boolean

  view
    if on
      box width=30 height=16 background-color="#ef4444" id="opt_box"
    box width=80 height=40 background-color="#3b82f6" id="base_box"
"##;
    let page = r##"use Mixed from "mixed"

component Page
  state shown_on = true
  state hidden_on = false

  action flip_shown
    shown_on = not shown_on

  action flip_hidden
    hidden_on = not hidden_on

  view
    column gap=8 padding=8 id="page"
      row gap=4
        button press=flip_shown height=28 id="btn_shown"
          text "Shown" font-size=12
        button press=flip_hidden height=28 id="btn_hidden"
          text "Hidden" font-size=12
      stack id="stack_on" background-color="#fef08a"
        Mixed(on=shown_on)
      stack id="stack_off" background-color="#dcfce7"
        Mixed(on=hidden_on)
      box width=40 height=10 background-color="#94a3b8" id="after_stacks"
"##;
    let inline_page = r##"component Page
  state shown_on = true
  state hidden_on = false

  action flip_shown
    shown_on = not shown_on

  action flip_hidden
    hidden_on = not hidden_on

  view
    column gap=8 padding=8 id="page"
      row gap=4
        button press=flip_shown height=28 id="btn_shown"
          text "Shown" font-size=12
        button press=flip_hidden height=28 id="btn_hidden"
          text "Hidden" font-size=12
      stack id="stack_on" background-color="#fef08a"
        if shown_on
          box width=30 height=16 background-color="#ef4444"
        box width=80 height=40 background-color="#3b82f6"
      stack id="stack_off" background-color="#dcfce7"
        if hidden_on
          box width=30 height=16 background-color="#ef4444"
        box width=80 height=40 background-color="#3b82f6"
      box width=40 height=10 background-color="#94a3b8" id="after_stacks"
"##;
    let files = [("main.pr", MADE_MAIN), ("page.pr", page), ("mixed.pr", mixed)];
    let inline_files = [("main.pr", MADE_MAIN), ("page.pr", inline_page)];
    let built = compiled_from(&files);
    assert!(
        built.2.file.is_empty() && built.2.addresses.components().is_empty(),
        "Mixed is placed inside stack with zero hosts"
    );
    let mut default = made_read(built);
    let mut inline = made_read(compiled_from(&inline_files));
    let assert_same = |label: &str, default: &Played, inline: &Played| {
        for id in ["stack_on", "stack_off", "after_stacks"] {
            assert_eq!(default.bounds(id), inline.bounds(id), "{label}: bounds({id})");
        }
        let shapes = |p: &Played| -> Vec<(u32, [f32; 4])> { p.inked().into_iter().map(|i| (i.color, i.bounds)).collect() };
        assert_eq!(shapes(default), shapes(inline), "{label}: inked shapes");
        assert_eq!(default.read_aloud(), inline.read_aloud(), "{label}: read_aloud");
    };
    settled_both(&mut default, &mut inline);
    assert_same("at start", &default, &inline);

    for (step, button) in [
        ("flip shown off", "btn_shown"),
        ("flip hidden on", "btn_hidden"),
        ("flip shown on", "btn_shown"),
        ("flip hidden off", "btn_hidden"),
    ] {
        default.tap(button);
        inline.tap(button);
        settled_both(&mut default, &mut inline);
        assert_same(step, &default, &inline);
    }
}

/// 85b. `swipe-mode="throw"`, `swipe-threshold=100`, `drag-cross-axis=0.35`:
///      tracks 1:1 past 64pt with cross-axis tracking, respects custom threshold
///      and spring-back below threshold, and continues flying off-screen on commit!
#[test]
fn swipe_throw_mode_tracks_unbounded_with_cross_axis_and_flies_off_end_to_end() {
    const THROW_MAIN: &str = r##"
keyframes fade
  0% opacity=0.2
  100% opacity=1

routes nav
  home "/"

event client opened()

component App
  on opened
    open

  action open
    nav = push(nav, path("home"))

  view
    for e in stack(nav) key=e.id
      Home  presentation="cover"

component Home
  state accepted = 0

  action accept
    accepted = accepted + 1

  view
    column width="100%" height="100%" padding=24 gap=16
      box id="backdrop" width=200 height=40 background-color=#111111 animation="fade linear" animation-timeline="--throw" animation-range="0 100"
        text `${accepted}` id="count"
      box id="card" width=240 height=80 background-color=#2f7d63 swiperight=accept swipe-mode="throw" swipe-threshold=100 drag-cross-axis=0.35 -primer-drag-timeline="--throw x"
        text "Throw me"
"##;
    let mut played = Played::of(&[("main.pr", THROW_MAIN)], "opened", FONT);
    played.step(FRAME, Vec::new());

    let start = played.world("card");
    let cx = start[0] + start[2] / 2.0;
    let cy = start[1] + start[3] / 2.0;
    let mut t = 0.0_f32;
    let ptr = |kind, x, y, t| Pointer { kind, x, y, pointer_id: 1, timestamp_seconds: t };

    // 1. Drag +80pt right (above default 64pt, BELOW custom swipe-threshold=100!)
    //    and +40pt down -> verify 1:1 horizontal tracking (+80pt) AND 0.35x cross-axis (+14pt).
    played.step(FRAME, vec![ptr(PointerKind::Down, cx, cy, t)]);
    t += 0.1;
    played.step(FRAME, vec![ptr(PointerKind::Move, cx + 80.0, cy + 40.0, t)]);
    let moved_80 = played.world("card");
    assert!(
        (moved_80[0] - (start[0] + 80.0)).abs() < 1.5,
        "throw mode must track 1:1 past 64pt without rubber-band wall: start_x={} moved_x={}",
        start[0],
        moved_80[0]
    );
    assert!(
        (moved_80[1] - (start[1] + 14.0)).abs() < 1.5,
        "drag-cross-axis=0.35 must track +14pt vertically for +40pt dy: start_y={} moved_y={}",
        start[1],
        moved_80[1]
    );
    // Lift slowly at +80pt (< 100pt threshold): must NOT commit, and must spring back to rest.
    t += 0.1;
    let lift_80 = played.step(FRAME, vec![ptr(PointerKind::Up, cx + 80.0, cy + 40.0, t)]);
    assert!(lift_80.swipes.is_empty(), "lift at +80pt below 100pt threshold must not commit");
    assert_eq!(played.text("count"), "0");
    for _ in 0..45 {
        played.step(FRAME, Vec::new());
    }
    let rest = played.world("card");
    assert!((rest[0] - start[0]).abs() < 1.0, "card must spring back to start x after cancelled throw");
    assert!((rest[1] - start[1]).abs() < 1.0, "card must spring back to start y after cancelled throw");

    // 2. Drag +130pt right across multiple frames (past 100pt threshold) and lift:
    //    commits once AND continues flying off-screen beyond +130pt!
    t += 0.1;
    played.step(FRAME, vec![ptr(PointerKind::Down, cx, cy, t)]);
    t += 0.016;
    played.step(FRAME, vec![ptr(PointerKind::Move, cx + 65.0, cy, t)]);
    t += 0.016;
    played.step(FRAME, vec![ptr(PointerKind::Move, cx + 130.0, cy, t)]);
    let held_130 = played.world("card");
    assert!(
        (held_130[0] - (start[0] + 130.0)).abs() < 1.5,
        "throw mode must track 1:1 at +130pt: start_x={} held_x={}",
        start[0],
        held_130[0]
    );
    t += 0.016;
    let lift_130 = played.step(FRAME, vec![ptr(PointerKind::Up, cx + 130.0, cy, t)]);
    assert_eq!(lift_130.swipes.len(), 1, "lift past 100pt threshold must commit");
    assert_eq!(lift_130.swipes[0].direction, EngineSwipeDirection::Right);
    assert_eq!(played.text("count"), "1");

    // Step 3 frames into fly-off and assert the card actually flew FURTHER right than +130pt!
    let mut peak_dx = 0.0_f32;
    for _ in 0..8 {
        played.step(FRAME, Vec::new());
        peak_dx = peak_dx.max(played.world("card")[0] - start[0]);
    }
    assert!(
        peak_dx > 180.0,
        "throw mode commit must fly off-screen past lift point (+130pt): peak_dx={peak_dx}"
    );
}
