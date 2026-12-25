//! A `scroll`, from Nux alone, drawn by the engine and moved by the
//! host's pointers: the compiler writes the `scroll` as the engine's own
//! scroll box (a viewport over a content box that a scroll constraint
//! moves), the engine's reader loads it, a page player steps it, and a
//! host driver carries the machine's writes and the engine's reports
//! through `nux-scene-driver`. A drag is the host's pointers stepping the
//! engine; nothing reaches the machine unless a tap survives.
//!
//! The page is `views-scroll`'s paywall: a page in a `scroll` at its
//! component's root, holding one `column` with a picture, a title, three
//! plan cards from a `for`, a used component with a button, a long body,
//! and a footer row of buttons below the fold. Small programs below hold
//! what it does not: a `scroll` in a `scroll`, which a drag reaches as it
//! starts: the inner one when it can move that way, the outer one when the
//! inner one is at its end that way or has nothing to scroll, the outer
//! one stretching when neither can, with a button under the drag not
//! pressed, and the inner one the root of a used component; `flex=1` in a
//! `column`, a short page, a list that grows while scrolled, a `scroll` that is a
//! side of an `if`, a `scroll` with no height of its own that a bounded
//! column or an `aspect-ratio` gives one, and one a height reaches through
//! the elements it is in: a `row` with a height that stretches a `column`,
//! or a `column flex=1 min-height=0` in one with a height. Last, Stillwater's
//! paywall: a header that stays, a `scroll` no taller than 40% of the
//! screen, over its page, a `scroll` that takes the rest, so the page
//! scrolls at a large text size and the header too at the largest, moved
//! by a drag and by a screen reader: a reveal of a node scrolled out of
//! view, and a move of a scroll region by a page, as the capture's
//! `nux_player_reveal_semantic_node` and `nux_player_scroll_region_by`
//! make them.
//!
//! Oracle: CSS's scroll containers (`third_party/nux/docs/
//! CSS_LAYOUT.md`, "Scroll containers"): a box with `overflow-y: scroll`
//! shows what fits in its own height and moves the rest under a drag; a
//! press that moves less than the constraint's threshold, 10 points, is a
//! tap; a drag past an end springs back to it; a flick carries on after
//! the release and comes to rest inside the range; of nested scroll boxes,
//! the one that takes a drag is chosen as the drag starts and keeps it.
//! For which of two nested scrolls moves, Chrome 156 and UIKit (iOS 27.0
//! simulator) as measured (test 8 on). And the programs' own numbers.
//!
//! The text is shaped in the face the engine's own layout tests shape text
//! in (`fixtures/fonts/roboto-input.ttf` of the runtime), loaded into the
//! file's platform font the way a host loads the platform's own face. The
//! host gives each pointer its own time, so a drag's speed is the
//! pointers' own, as a phone's are.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used, clippy::arithmetic_side_effects, clippy::float_cmp)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, HeldAnswer, Known, KnownFact,
    KnownItem, Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ComponentId, FactId, Number, On, Plan, ReadId, RowId, SceneNames, Value};
use nux_scene_driver::{
    Operation, PressReport, PressTarget, surface_operations, surface_press_heard,
    surface_scroll_snap_heard, surface_scroll_snap_writeback,
};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EnginePointerEvent, EnginePressKind,
    EngineScrollRegion, EngineStepInput, EngineStepOutput, EngineWriter, HbFont, NodeIdx, NodeKind,
    ObjectRef, ScrollId, TextId,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

/// `views-scroll`, the paywall whose page is a `scroll`.
const PAYWALL: [(&str, &str); 3] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/views-scroll/main.pr")),
    ("paywall.pr", include_str!("../../primer-compile/fixtures/views-scroll/paywall.pr")),
    ("plan-card.pr", include_str!("../../primer-compile/fixtures/views-scroll/plan-card.pr")),
];
const PAYWALL_ENTRY: &str = "onboarding_completed";

/// Stillwater, whose paywall's page is a `scroll` holding one `column`
/// with `min-height=100%` and `justify-content=space-between`, the footer
/// last.
const STILLWATER: [(&str, &str); 5] = [
    ("main.pr", include_str!("../../primer-compile/fixtures/stillwater/main.pr")),
    ("paywall.pr", include_str!("../../primer-compile/fixtures/stillwater/paywall.pr")),
    ("plan-card.pr", include_str!("../../primer-compile/fixtures/stillwater/plan-card.pr")),
    ("screens.pr", include_str!("../../primer-compile/fixtures/stillwater/screens.pr")),
    ("done.pr", include_str!("../../primer-compile/fixtures/stillwater/done.pr")),
];

const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const FRAME: f32 = 1.0 / 60.0;
/// The frames the views paywall takes to settle as it opens with the
/// semantic tree built (test 10): the frame a record with empty bounds
/// looks again, and one more, because the paywall is the page's row,
/// mounted in the first step's first round, so its records join the tree
/// a frame after a root artboard's did.
const OPENED: usize = 2;
/// The size the compiler writes an artboard at.
const SCREEN: (f32, f32) = (390.0, 844.0);
/// The scroll constraint's threshold: a press that moves less is a tap.
const THRESHOLD: f32 = 10.0;
/// A semantic action: a tap.
const TAP: u8 = 0;
/// A semantic record's role: a button.
const BUTTON: u32 = 1;
/// The semantic role of a text.
const TEXT: u32 = 7;
/// The semantic role of a radio.
const RADIO: u32 = 17;

/// A root that shows `Page` from `page.pr` on the event `opened`.
const ROOT: &str = "\
use Page from \"page\"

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
      Page
";

/// The host side: one machine record, stepped on each report, and its
/// writes carried into the scene in the same round.
struct Machine {
    plan: Plan,
    record: Option<Record>,
    view: View,
    pending: Vec<Operation>,
    /// How many reports it has heard.
    heard: usize,
    /// The name of each send it asked the host to make, in order.
    calls: Vec<String>,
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

impl Machine {
    /// The record started by the entry on the event `entry`, in
    /// `environment`, each fact or read `given` names holding its value, and the
    /// writes that present its component.
    fn start(plan: Plan, entry: &str, environment: Environment, given: &[(&str, Value)]) -> Machine {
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
        let view = View { environment, ..View::default() };
        let mut machine = Machine { plan, record: Some(begun.record), view, pending: Vec::new(), heard: 0, calls: Vec::new() };
        machine.deliver(begun.event.kind).expect("the start");
        machine
    }

    /// One step of the record, and its scene writes as operations.
    fn deliver(&mut self, kind: EventKind) -> Result<(), String> {
        let record = self.record.take().ok_or("no record")?;
        let event = Event { now: Moment(0), side: Side::Client, plan: self.plan.name(), generation: record.generation(), kind };
        let result = step(&self.plan, record, std::mem::take(&mut self.view), event);
        self.record = Some(result.record);
        self.view = result.view;
        for effect in &result.effects {
            match effect {
                Effect::Scene { writes, .. } => {
                    self.pending.extend(surface_operations(writes).map_err(|why| format!("{why:?}"))?);
                }
                Effect::Call { ext, .. } => {
                    let t = self.plan.tables();
                    self.calls.push(t.string(t.externs[ext.index()].name).unwrap_or_default().to_owned());
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn top_component(&self) -> ComponentId {
        let top = self.record.as_ref().and_then(|record| record.stack().last().copied()).expect("an instance on the stack");
        match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        }
    }
}

/// The driver the engine player holds.
struct Driving(Rc<RefCell<Machine>>);

impl EngineDriver for Driving {
    fn drive(&mut self, round: EngineDriverRound<'_>, scene: &mut EngineWriter<'_>) -> Result<(), String> {
        if round.index > 0 {
            return Ok(());
        }
        let ops = std::mem::take(&mut self.0.borrow_mut().pending);
        for operation in ops {
            common::write_operation(scene, &operation)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
enum PointerKind {
    Down,
    Move,
    Up,
}

#[derive(Clone, Debug, PartialEq)]
struct SemanticRow {
    id: u32,
    parent_id: i32,
    sibling_index: u32,
    role: u32,
    label: String,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    actions: u32,
}

fn find_box_in_subtree(scene: &nux::engine::Scene, root: u32, id: &str) -> Option<u32> {
    let mut queue = std::collections::VecDeque::from([root]);
    while let Some(slot) = queue.pop_front() {
        let node = NodeIdx(slot);
        if scene.tree.is_idx_alive(node)
            && scene.tree.kind(node) == NodeKind::Box
            && scene.node_name(node) == Some(id)
        {
            return Some(slot);
        }
        queue.extend(scene.node_children(slot));
    }
    None
}

/// Where a scroll stands: the constraint's offset (0 at the top, negative
/// as the content moves up), the furthest it goes when at rest, its
/// viewport's height, how tall what it holds is (the viewport's height and
/// the distance to the end), and the content box's own height, which is
/// the viewport's content box's: what overflows it is scrolled.
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
struct Scrolled {
    offset: f32,
    end: f32,
    viewport: f32,
    content: f32,
    content_box: f32,
}

/// A text as the engine lays it out: the top of its world transform, its
/// shaped bounds and first baseline, its fill's color, and the box it is in,
/// where it is drawn now.
#[derive(Debug, Clone, PartialEq)]
struct Words {
    top: f32,
    bounds: [f32; 4],
    first_baseline: Option<f32>,
    color: Option<u32>,
    box_: [f32; 4],
}

/// The page played on `nux-engine`.
struct Played {
    _file: EngineFile,
    player: EnginePlayer,
    _names: SceneNames,
    machine: Rc<RefCell<Machine>>,
    /// The host's clock: each step's time, and each pointer's.
    clock: f32,
    /// Whether the test requested the semantic tree view.
    read: bool,
    /// The frames the player took to say it was settled once it opened.
    opened: usize,
    /// The draw list of the first frame, when asked for.
    first: Vec<String>,
    factory: PersistentFactory<RecordingFactory>,
}

impl Played {
    /// The paywall, at the default text size.
    fn paywall(read: bool) -> Played {
        Played::new(&PAYWALL, PAYWALL_ENTRY, read, Environment::default())
    }

    /// A page of its own, `page.pr`, shown by [`ROOT`].
    fn page(page: &str) -> Played {
        Played::page_in(page, Environment::default())
    }

    fn page_in(page: &str, environment: Environment) -> Played {
        Played::new(&[("main.pr", ROOT), ("page.pr", page)], "opened", false, environment)
    }

    /// Stillwater's paywall, for a person on the free plan, which its entry
    /// asks, at the text size `environment` gives, with the engine's
    /// semantic tree built before the first step when `read`.
    fn stillwater(read: bool, environment: Environment) -> Played {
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
        Played::given(
            &STILLWATER,
            "onboarding_completed",
            read,
            environment,
            &[
                ("who", Value::Record(vec![Value::some(Value::text("free"))])),
                ("pro", Value::Bool(false)),
                ("annual_product", empty_product()),
                ("monthly_product", empty_product()),
            ],
        )
    }

    /// `files`, started by the entry on `entry`, with the engine's semantic
    /// tree built before the first step when `read`.
    fn new(files: &[(&str, &str)], entry: &str, read: bool, environment: Environment) -> Played {
        Played::given(files, entry, read, environment, &[])
    }

    /// [`Played::new`], each fact or read `given` names holding its value.
    fn given(files: &[(&str, &str)], entry: &str, read: bool, environment: Environment, given: &[(&str, Value)]) -> Played {
        Played::opened(files, entry, read, environment, given, false, FONT)
    }

    /// [`Played::given`]; with `draw`, the first frame's draw list is kept.
    fn opened(files: &[(&str, &str)], entry: &str, read: bool, environment: Environment, given: &[(&str, Value)], draw: bool, font: &'static [u8]) -> Played {
        let (plan, names, scene): (Plan, SceneNames, Scene) =
            compile_with_scene(files, "main", &Header { app: "app", experience: "scroll", version: 1 }).unwrap_or_else(|refused| panic!("{}", refused.text(files)));
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let factory = PersistentFactory::new(RecordingFactory::new());
        let mut file = EngineFile::new_empty(SCREEN.0, SCREEN.1).expect("empty surface");
        let decoded = HbFont::decode(font).expect("decode test font");
        file.set_default_font(decoded.clone());
        for asset in &scene.assets {
            match asset {
                SceneAsset::PlatformFont { italic: false } => {
                    file.register_font("System", decoded.clone());
                    file.register_font("", decoded.clone());
                }
                SceneAsset::PlatformFont { italic: true } => {
                    file.register_font("System Italic", decoded.clone());
                }
                SceneAsset::Font { path } => {
                    file.register_font(path, decoded.clone());
                }
                _ => {}
            }
        }
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let machine = Rc::new(RefCell::new(Machine::start(plan, entry, environment, given)));
        player.set_driver(Some(Box::new(Driving(machine.clone()))));
        let mut played = Played {
            _file: file,
            player,
            _names: names,
            machine,
            clock: 0.0,
            read,
            opened: 0,
            first: Vec::new(),
            factory,
        };
        played.step(0.0, vec![]);
        if draw {
            played.first = played.drawn();
        }
        played.opened = played.settle();
        played
    }

    /// What a draw of the page draws now, one recorded call a line.
    fn drawn(&mut self) -> Vec<String> {
        let stream = common::draw_stream_with_factory(&mut self.player, &mut self.factory);
        stream.lines().map(str::to_owned).collect()
    }

    /// The screen reader's tree as the capture lists it, each record's id
    /// and parent given as its place in the list.
    fn tree(&self) -> Vec<SemanticRow> {
        let nodes = self.nodes();
        let place = |id: i32| {
            nodes
                .iter()
                .position(|node| i64::from(node.id) == i64::from(id))
                .map_or(-1, |at| i32::try_from(at).unwrap())
        };
        nodes
            .iter()
            .enumerate()
            .map(|(at, node)| SemanticRow {
                id: u32::try_from(at).unwrap(),
                parent_id: place(node.parent_id),
                ..node.clone()
            })
            .collect()
    }

    fn step(&mut self, elapsed_seconds: f32, pointers: Vec<EnginePointerEvent>) -> EngineStepOutput {
        self.clock += elapsed_seconds;
        let output = self
            .player
            .step(&EngineStepInput {
                dt: elapsed_seconds,
                pointer_events: pointers,
                ..EngineStepInput::default()
            })
            .expect("the step");
        let mut delivered = false;
        for press in &output.presses {
            if press.kind != EnginePressKind::Tap {
                continue;
            }
            let Some(object) = press.object else { continue };
            let target = match object {
                ObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
                ObjectRef::Id(id) => PressTarget::Created(id),
            };
            let mut machine = self.machine.borrow_mut();
            machine.heard += 1;
            let stacked = machine.record.as_ref().map(Record::stack).unwrap_or_default();
            let Some(instance) = stacked.last().map(|one| one.instance) else { continue };
            let report = PressReport { target, path: &[] };
            let comp = machine.top_component();
            if let Ok(kind) = surface_press_heard(&machine.plan, &machine.view, comp, instance, &report) {
                machine.deliver(kind).expect("deliver press");
                delivered = true;
            }
        }
        for snap in &output.scroll_snaps {
            let Some(object) = snap.object else { continue };
            let target = match object {
                ObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
                ObjectRef::Id(id) => PressTarget::Created(id),
            };
            let mut machine = self.machine.borrow_mut();
            machine.heard += 1;
            let stacked = machine.record.as_ref().map(Record::stack).unwrap_or_default();
            let Some(instance) = stacked.last().map(|one| one.instance) else { continue };
            let report = PressReport { target, path: &[] };
            let comp = machine.top_component();
            if let Ok(kind) = surface_scroll_snap_heard(&machine.plan, &machine.view, comp, instance, &report, snap.index) {
                machine.deliver(kind).expect("deliver scroll snap");
                delivered = true;
            }
            if let Some(write) = surface_scroll_snap_writeback(&machine.plan, &machine.view, comp, instance, &report, snap.index)
                && let Ok(ops) = surface_operations(&[write])
            {
                machine.pending.extend(ops);
                delivered = true;
            }
        }
        if delivered {
            self.player.step(&EngineStepInput::default()).expect("settle after press");
        }
        output
    }

    /// Frames until the player says it is settled: what moves has come
    /// to rest. The frames it took before the one that said so.
    fn settle(&mut self) -> usize {
        const FRAMES: usize = 1200;
        for frame in 0..FRAMES {
            let out = self.step(FRAME, vec![]);
            if out.settled && !out.owes_time {
                return frame;
            }
        }
        panic!("the player never settled in {FRAMES} frames, the semantic tree {}", if self.read { "built" } else { "not built" });
    }

    /// `frames` frames with no input, the player saying it is settled in
    /// each.
    fn stays_settled(&mut self, frames: usize) {
        for frame in 0..frames {
            let out = self.step(FRAME, vec![]);
            assert!(
                out.settled && !out.owes_time,
                "settled again {frame} frames on, the semantic tree {}",
                if self.read { "built" } else { "not built" }
            );
        }
    }

    /// One frame holding one pointer, at the host's time.
    fn pointer(&mut self, kind: PointerKind, (x, y): (f32, f32)) -> EngineStepOutput {
        let ev = match kind {
            PointerKind::Down => EnginePointerEvent::Down { x, y, pointer_id: 0 },
            PointerKind::Move => EnginePointerEvent::Move { x, y, dt: FRAME, pointer_id: 0 },
            PointerKind::Up => EnginePointerEvent::Up { x, y, pointer_id: 0 },
        };
        self.step(FRAME, vec![ev])
    }

    /// A press at `from`, moved in a straight line to `to` over `moves`
    /// frames, held still there for `hold` frames, then released: the
    /// output of the frame of the release. Held still, it leaves no speed
    /// behind; released while moving, it is a flick.
    fn drag(&mut self, from: (f32, f32), to: (f32, f32), moves: usize, hold: usize) -> EngineStepOutput {
        self.pointer(PointerKind::Down, from);
        for n in 1..=moves {
            let along = n as f32 / moves as f32;
            self.pointer(PointerKind::Move, (from.0 + (to.0 - from.0) * along, from.1 + (to.1 - from.1) * along));
        }
        for _ in 0..hold {
            self.pointer(PointerKind::Move, to);
        }
        self.pointer(PointerKind::Up, to)
    }

    /// A slow drag up by `by` points from `from`, held still for a fifth
    /// of a second before the release, then settled: the frames
    /// [`Played::settle`] took.
    fn drag_up(&mut self, from: (f32, f32), by: f32) -> usize {
        let moves = ((by / 8.0).ceil() as usize).max(4);
        self.drag(from, (from.0, from.1 - by), moves, 12);
        self.settle()
    }

    /// A press and release in the middle of `[left, top, width, height]`,
    /// in one frame.
    fn tap_in(&mut self, [left, top, width, height]: [f32; 4]) -> EngineStepOutput {
        let (x, y) = (left + width / 2.0, top + height / 2.0);
        let pointers = vec![
            EnginePointerEvent::Down { x, y, pointer_id: 0 },
            EnginePointerEvent::Up { x, y, pointer_id: 0 },
        ];
        self.step(FRAME, pointers)
    }

    /// A tap on the page's element `id`.
    fn tap(&mut self, id: &str) -> EngineStepOutput {
        let at = self.world(id);
        let output = self.tap_in(at);
        self.settle();
        output
    }

    /// Left, top, width and height of the page's element `id`, where it is
    /// drawn now (`[0.0; 4]` when a command-created element is hidden).
    fn world(&self, id: &str) -> [f32; 4] {
        common::bounds_by_name(&self.player.scene, id).unwrap_or([0.0; 4])
    }

    /// The middle of the page's element `id`.
    fn middle(&self, id: &str) -> (f32, f32) {
        let [left, top, width, height] = self.world(id);
        (left + width / 2.0, top + height / 2.0)
    }

    /// The text the run of the page's element `id` holds.
    fn text(&self, id: &str) -> String {
        let slot = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live text `{id}`"));
        self.player.scene.collect_subtree_text(slot).concat()
    }

    /// The text of the `scroll` that is the page's element `id`, its own:
    /// in the first box in its content box, a box with no name.
    fn own_words(&self, id: &str) -> Words {
        let boxes = |parent: u32| -> Vec<u32> {
            self.player
                .scene
                .node_children(parent)
                .into_iter()
                .filter(|&child| self.player.scene.tree.kind(NodeIdx(child)) == NodeKind::Box)
                .collect()
        };
        let viewport = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no scroll `{id}`"));
        let content_boxes = boxes(viewport);
        let [content] = &content_boxes[..] else { panic!("one content box under {id}") };
        let inner_boxes = boxes(*content);
        let first = *inner_boxes.first().expect("a box in the content box");
        let name = self.player.scene.node_name(NodeIdx(first)).unwrap_or_default();
        assert!(name.is_empty(), "the first box in the content box is the compiler's own, named {name:?}");
        self.words_in_slot(first)
    }

    /// The text of the page's `text` element `id`.
    fn element_words(&self, id: &str) -> Words {
        let slot = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no element `{id}`"));
        self.words_in_slot(slot)
    }

    /// The one text directly in the box `slot`: where it is drawn now, its
    /// bounds and first baseline, and its color.
    fn words_in_slot(&self, slot: u32) -> Words {
        let texts: Vec<u32> = self
            .player
            .scene
            .node_children(slot)
            .into_iter()
            .filter(|&child| self.player.scene.tree.kind(NodeIdx(child)) == NodeKind::Text)
            .collect();
        let [text_slot] = &texts[..] else { panic!("one text in box, found {}", texts.len()) };
        let text_node = NodeIdx(*text_slot);
        let top = self.player.scene.transforms.world(text_node)[5];
        let text_id = TextId(self.player.scene.tree.payload(text_node));
        let entry = self.player.scene.texts.text(text_id).expect("a text");
        let b = entry.bounds;
        let bounds = [b.min_x, b.min_y, b.max_x - b.min_x, b.max_y - b.min_y];
        let first_baseline = self.player.scene.texts.first_baseline(text_id);
        let color = entry
            .styles
            .iter()
            .flat_map(|&sid| self.player.scene.texts.style_paints(sid))
            .find_map(|&pid| self.player.scene.shapes.paint(pid).map(|p| p.color))
            .or_else(|| common::solid_color_in_subtree(&self.player.scene, slot));
        let box_ = common::world_bounds(&self.player.scene, slot).expect("a layout box");
        Words { top, bounds, first_baseline, color, box_ }
    }

    /// How many reports the machine has heard: taps that survived.
    fn heard(&self) -> usize {
        self.machine.borrow().heard
    }

    fn scroll_for_viewport(&self, id: &str) -> Option<ScrollId> {
        let viewport = common::find_slot_by_name(&self.player.scene, id)?;
        self.player
            .scene
            .scrolls
            .scroll_for_node(NodeIdx(viewport))
            .or_else(|| {
                self.player
                    .scene
                    .node_children(viewport)
                    .into_iter()
                    .find_map(|c| self.player.scene.scrolls.scroll_for_node(NodeIdx(c)))
            })
    }

    /// The scroll whose viewport is the page's element `id`.
    fn scrolled(&self, id: &str) -> Scrolled {
        let sid = self
            .scroll_for_viewport(id)
            .unwrap_or_else(|| panic!("one scroll constraint on {id}'s viewport"));
        let scroll = self.player.scene.scrolls.scroll(sid).expect("live scroll entry");
        let max_y = scroll.max_scroll_y();
        Scrolled {
            offset: -scroll.offset_y,
            end: -max_y,
            viewport: scroll.viewport_height,
            content: scroll.viewport_height + max_y,
            content_box: scroll.content_height,
        }
    }

    /// Whether the scroll on the page's element `id` runs elastic physics.
    fn has_physics(&self, id: &str) -> bool {
        self.scroll_for_viewport(id)
            .and_then(|sid| self.player.scene.scrolls.scroll(sid))
            .is_some_and(|s| s.is_elastic())
    }

    fn row_count(&self, parent: &str) -> usize {
        let container = common::find_slot_by_name(&self.player.scene, parent)
            .unwrap_or_else(|| panic!("no container `{parent}`"));
        self.player
            .scene
            .node_children(container)
            .into_iter()
            .filter(|&child| self.player.scene.tree.kind(NodeIdx(child)) == NodeKind::Box)
            .count()
    }

    /// Where the card's element `id` in the row `name` of the list in
    /// `parent` is drawn now, in the played artboard.
    fn in_row(&self, parent: &str, name: &str, id: &str) -> [f32; 4] {
        let container = common::find_slot_by_name(&self.player.scene, parent)
            .unwrap_or_else(|| panic!("no container `{parent}`"));
        let row_slot = self
            .player
            .scene
            .node_children(container)
            .into_iter()
            .filter(|&child| self.player.scene.tree.kind(NodeIdx(child)) == NodeKind::Box)
            .find(|&child| self.player.scene.collect_subtree_text(child).concat().contains(name))
            .unwrap_or_else(|| panic!("no command-created row containing `{name}` in `{parent}`"));
        let target = find_box_in_subtree(&self.player.scene, row_slot, id)
            .unwrap_or_else(|| panic!("no `{id}` in row `{name}`"));
        common::world_bounds(&self.player.scene, target).expect("a layout box")
    }

    /// What a screen reader reads, in order: its role, its label, and the
    /// top and bottom of its box, for each button and text, depth first,
    /// each among its siblings in the engine's reading order.
    fn read_aloud(&self) -> Vec<(&'static str, String, f32, f32)> {
        let nodes = self.nodes();
        fn visit(nodes: &[SemanticRow], parent: i32, spoken: &mut Vec<(&'static str, String, f32, f32)>) {
            let mut children: Vec<&SemanticRow> = nodes.iter().filter(|node| node.parent_id == parent).collect();
            children.sort_by_key(|node| node.sibling_index);
            for node in children {
                match node.role {
                    1 => spoken.push(("button", node.label.clone(), node.min_y, node.max_y)),
                    7 => spoken.push(("text", node.label.clone(), node.min_y, node.max_y)),
                    _ => {}
                }
                visit(nodes, i32::try_from(node.id).unwrap(), spoken);
            }
        }
        let mut spoken = Vec::new();
        visit(&nodes, -1, &mut spoken);
        spoken
    }
}

/// A screen reader on a played page, through `nux-engine`'s semantic snapshot,
/// action queue, reveal, and scroll region APIs.
impl Played {
    fn nodes(&self) -> Vec<SemanticRow> {
        self.player
            .semantic_snapshot()
            .into_iter()
            .map(|n| SemanticRow {
                id: n.semantic_id,
                parent_id: if n.parent_id == 0 { -1 } else { i32::try_from(n.parent_id).unwrap() },
                sibling_index: n.sibling_index,
                role: n.role,
                label: n.label,
                min_x: n.bounds.min_x,
                min_y: n.bounds.min_y,
                max_x: n.bounds.max_x,
                max_y: n.bounds.max_y,
                actions: n.actions,
            })
            .collect()
    }

    /// The one button node a screen reader reads as `label`, in the tree
    /// the capture lists.
    fn button(&self, label: &str) -> SemanticRow {
        self.node(BUTTON, |read| read == label)
    }

    /// The one node of `role` whose label `matches`, in the tree the
    /// capture lists.
    fn node(&self, role: u32, matches: impl Fn(&str) -> bool) -> SemanticRow {
        let nodes = self.nodes();
        let found: Vec<&SemanticRow> = nodes.iter().filter(|node| node.role == role && matches(&node.label)).collect();
        let [one] = found[..] else { panic!("one node of role {role}, found {}", found.len()) };
        one.clone()
    }

    /// Whether the node `id` offers a tap action in the semantic snapshot.
    fn actionable(&self, id: u32) -> Option<u32> {
        let node = self.nodes().into_iter().find(|n| n.id == id)?;
        ((node.actions & (1u32 << TAP)) != 0).then_some(id)
    }

    /// A screen reader's tap on the node `id`, queued as the capture
    /// queues it, then a few frames: false, and nothing queued, when the
    /// node does not offer a tap.
    fn semantic_tap(&mut self, id: u32) -> bool {
        let queued = self.player.scene.queue_semantic_action(id, u32::from(TAP)) == Some(true);
        if queued {
            for _ in 0..5 {
                self.step(FRAME, vec![]);
            }
        }
        queued
    }

    /// A reveal of the node `id`: the node must be listed and not hidden, and
    /// may be clipped. Whether any scroller moved.
    fn reveal(&mut self, id: u32) -> bool {
        self.player.scene.reveal_semantic_node(id).expect("the node may be revealed")
    }

    /// The scroll region of the `scroll` that is the page's element `id`:
    /// its `ScrollId` and what the capture says of it.
    fn region(&self, id: &str) -> (ScrollId, EngineScrollRegion) {
        let viewport = common::find_slot_by_name(&self.player.scene, id).expect("the viewport");
        let regions = self.player.scene.scroll_regions();
        let found: Vec<EngineScrollRegion> = regions
            .iter()
            .copied()
            .filter(|r| {
                r.owner_node == NodeIdx(viewport)
                    || self.player.scene.node_parent(r.owner_node.0) == Some(viewport)
            })
            .collect();
        let [one] = found[..] else {
            panic!("one scroll region on {id}, found {} of {}", found.len(), regions.len());
        };
        (one.scroll_id, one)
    }

    /// A move of the region `scroll_id`'s content by `dx`, `dy` points:
    /// a negative `dy` shows content below. Whether it moved.
    fn scroll_region_by(&mut self, scroll_id: ScrollId, dx: f32, dy: f32) -> bool {
        self.player.scene.scroll_region_by(scroll_id, dx, dy)
    }

    /// Frames until the scroll on the page's element `id` is drawn where
    /// it is going, the region's scroll, and stays there a frame: a moved
    /// capture's position is its target while the move settles. The frames
    /// it took.
    fn come_to_rest(&mut self, id: &str) -> usize {
        let mut last = self.scrolled(id).offset;
        for frame in 0..600 {
            self.step(FRAME, vec![]);
            let now = self.scrolled(id).offset;
            let target = -self.region(id).1.scroll_y;
            if (now - target).abs() < 0.01 && (now - last).abs() < 0.001 {
                return frame;
            }
            last = now;
        }
        panic!("the scroll never came to rest: {:?}, the region {:?}", self.scrolled(id), self.region(id).1);
    }
}

fn near(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 0.5
}

/// UIKit's touch rubber-band displacement (`c = 0.55`) for `overscroll` points
/// past an edge of a scroll viewport `dimension` points tall.
fn rubber_band(overscroll: f32, dimension: f32) -> f32 {
    dimension * (1.0 - 1.0 / (0.55 * overscroll / dimension + 1.0))
}

/// Whether two boxes are the same, each side to half a point.
fn same(actual: [f32; 4], expected: [f32; 4]) -> bool {
    actual.iter().zip(expected).all(|(actual, expected)| near(*actual, expected))
}

/// Whether `[_, top, _, height]` lies inside the vertical span of
/// `viewport`.
fn inside(at: [f32; 4], viewport: [f32; 4]) -> bool {
    at[1] >= viewport[1] - 0.5 && at[1] + at[3] <= viewport[1] + viewport[3] + 0.5
}

/// An environment whose body text is `size` points.
fn text_size(size: f64) -> Environment {
    Environment { text_size: Number::new(size).expect("a number"), ..Environment::default() }
}

/// 1. The paywall's footer starts below the fold, outside the scroll's
///    box. A drag up brings it inside, the scroll resting at its end, and
///    a tap on its button reaches the button's action.
#[test]
fn a_drag_brings_the_footer_into_view_and_a_tap_on_it_reaches_its_action() {
    let mut played = Played::paywall(false);
    let page = played.world("page");
    assert!(near(page[1], 0.0) && near(page[3], SCREEN.1), "the scroll fills the screen: {page:?}");
    let footer = played.world("footer");
    assert!(footer[1] >= page[1] + page[3], "the footer starts below the fold: {footer:?}, the scroll {page:?}");
    let before = played.scrolled("page");
    assert_eq!(before.offset, 0.0);
    assert!(before.content > before.viewport && before.end < 0.0, "there is more to show than fits: {before:?}");

    let from = (SCREEN.0 / 2.0, 700.0);
    played.drag_up(from, before.content);
    let after = played.scrolled("page");
    assert!(near(after.offset, after.end), "at rest at its end: {after:?}");
    let footer = played.world("footer");
    assert!(inside(footer, page), "the footer is in view: {footer:?}, the scroll {page:?}");

    assert_eq!(played.text("note"), "");
    played.tap("restore");
    assert_eq!(played.text("note"), "Looking for your purchases.", "the tap reached `restore`");
    assert!(near(played.scrolled("page").offset, after.offset), "a tap moves nothing");
}

/// 2. A press that moves 5 points, under the threshold, taps the card
///    under it and moves nothing; one that moves 15 points taps nothing and
///    moves the content as far as the finger went past the press.
#[test]
fn a_press_that_moves_under_ten_points_is_a_tap_and_one_past_it_is_a_drag() {
    let mut played = Played::paywall(false);
    assert_eq!(played.text("choice"), "Yearly, free for the first week");
    let [left, top, width, height] = played.in_row("plans", "Monthly", "card");
    let from = (left + width / 2.0, top + height / 2.0);
    played.drag(from, (from.0, from.1 - 5.0), 5, 0);
    played.settle();
    assert_eq!(played.text("choice"), "Monthly, free for the first week", "5 points is a tap");
    assert_eq!(played.scrolled("page").offset, 0.0, "and moves nothing");

    let heard = played.heard();
    let [left, top, width, height] = played.in_row("plans", "Weekly", "card");
    let from = (left + width / 2.0, top + height / 2.0);
    played.drag(from, (from.0, from.1 - 15.0), 5, 6);
    played.settle();
    assert_eq!(played.text("choice"), "Monthly, free for the first week", "15 points taps nothing");
    assert_eq!(played.heard(), heard, "no report reached the machine");
    let moved = played.scrolled("page").offset;
    assert!(moved < 0.0 && moved >= -15.0 - 0.5, "the content moved up, at most as far as the finger: {moved}");
    assert!(15.0 - THRESHOLD <= -moved + 0.5, "past the threshold, the content follows the finger: {moved}");
}

/// 3. A drag that starts on the button inside a used component (the
///    reminder) scrolls the page, and presses nothing.
#[test]
fn a_drag_that_starts_inside_a_used_component_scrolls_the_page() {
    let mut played = Played::paywall(false);
    // The reminder sits between the plans and the note: its margin above,
    // the note's 12 below.
    let plans = played.world("plans");
    let note = played.world("note");
    let (top, bottom) = (plans[1] + plans[3] + 24.0, note[1] - 12.0);
    assert!(bottom > top, "the reminder has room: {plans:?}, {note:?}");
    let from = (SCREEN.0 / 2.0, (top + bottom) / 2.0);
    assert!(from.1 < SCREEN.1 - 120.0, "the reminder starts on the screen: {from:?}");
    played.drag_up(from, 120.0);
    let moved = played.scrolled("page").offset;
    assert!(near(moved, -(120.0 - THRESHOLD)), "the page moved with the finger past touch slop: {moved}");
    assert_eq!(played.text("note"), "", "the reminder was not pressed");
    // A tap there still presses it.
    let note = played.world("note");
    let plans = played.world("plans");
    let (top, bottom) = (plans[1] + plans[3] + 24.0, note[1] - 12.0);
    played.tap_in([0.0, top, SCREEN.0, bottom - top]);
    played.settle();
    assert_eq!(played.text("note"), "We will remind you two days before.", "a tap on the scrolled reminder reaches `remind`");
}

/// 4. A flick: after the release the engine says it is still moving, the
///    content keeps moving over later steps, and it comes to rest inside
///    its range. A slow drag past the end comes back to the end.
#[test]
fn a_flick_carries_on_and_settles_and_a_drag_past_the_end_springs_back() {
    let mut played = Played::paywall(false);
    assert!(played.has_physics("page"), "the scroll runs the file's physics");
    let from = (SCREEN.0 / 2.0, 600.0);
    let released = played.drag(from, (from.0, from.1 - 40.0), 8, 0);
    assert!(released.owes_time, "still moving after the release");
    let at_release = played.scrolled("page").offset;
    let mut later = at_release;
    for _ in 0..5 {
        played.step(FRAME, vec![]);
        later = played.scrolled("page").offset;
    }
    assert!(later < at_release - 1.0, "it carried on: {at_release} then {later}");
    played.settle();
    let rest = played.scrolled("page");
    assert!(rest.offset <= 0.0 + 0.5 && rest.offset >= rest.end - 0.5, "at rest inside its range: {rest:?}");
    assert!(rest.offset < later, "and further than five frames after the release: {later} then {}", rest.offset);

    let mut played = Played::paywall(false);
    let end = played.scrolled("page").end;
    let from = (SCREEN.0 / 2.0, 800.0);
    played.drag(from, (from.0, from.1 - (-end) - 300.0), 60, 6);
    let past = played.scrolled("page").offset;
    played.settle();
    let rest = played.scrolled("page").offset;
    assert!(near(rest, end), "back at its end: {rest}, the end {end}, {past} at the release");
}

/// 5. A card from the `for` inside the scroll, tapped after scrolling,
///    reaches the action with its item. A card mounted while the page is
///    scrolled keeps the scroll's place.
#[test]
fn a_card_tapped_after_scrolling_reaches_its_action_and_a_new_card_keeps_the_place() {
    let mut played = Played::paywall(false);
    let end = played.scrolled("page").end;
    assert!(end < -150.0, "the page scrolls further than the drag: {end}");
    played.drag_up((SCREEN.0 / 2.0, 700.0), 150.0);
    let scrolled = played.scrolled("page").offset;
    assert!(near(scrolled, -(150.0 - THRESHOLD)), "{scrolled}");
    let card = played.in_row("plans", "Weekly", "card");
    assert!(card[1] >= 0.0, "the card is still on the screen: {card:?}");
    played.tap_in(card);
    played.settle();
    assert_eq!(played.text("choice"), "Weekly, free for the first week", "the tap reached `choose` with its item");

    let page = "\
use Line from \"line\"

component Page
  state count = 3

  derive names = (count == 3 ? [\"One\", \"Two\", \"Three\"] : [\"One\", \"Two\", \"Three\", \"Four\"])

  action more
    count = 4

  view
    scroll height=\"100%\" id=\"page\"
      column gap=8 padding=16 id=\"content\"
        box height=600
        column gap=8 id=\"lines\"
          for name in names key=name
            Line(name=name)
        button press=more height=44 id=\"more\"
          text \"More\"
        box height=600
";
    let line = "\
component Line
  props
    name: string

  view
    column height=60 id=\"line\"
      text name id=\"name\"
";
    let mut played = Played::new(&[("main.pr", ROOT), ("page.pr", page), ("line.pr", line)], "opened", false, Environment::default());
    played.drag_up((SCREEN.0 / 2.0, 700.0), 500.0);
    let before = played.scrolled("page");
    assert!(near(before.offset, -(500.0 - THRESHOLD)), "{before:?}");
    let more = played.world("more");
    played.tap("more");
    assert_eq!(played.row_count("lines"), 4, "a fourth card was mounted");
    let after = played.scrolled("page");
    assert!(near(after.offset, before.offset), "the scroll keeps its place: {before:?} then {after:?}");
    assert!(after.content > before.content, "the content grew: {before:?} then {after:?}");
    let moved = played.world("more");
    assert!(near(moved[1] - more[1], 68.0), "what follows the list moved down by a card and a gap: {more:?} then {moved:?}");
}

/// 6. `flex=1` in a `column` that has a height bounds the scroll: it takes
///    what the column leaves, and a drag moves what it holds. `height=100%`
///    at a component's root does too (the paywall, test 1).
#[test]
fn flex_in_a_column_with_a_height_bounds_the_scroll() {
    let page = "\
component Page
  view
    column height=\"100%\" id=\"frame\"
      box height=100 id=\"header\"
      scroll flex=1 id=\"page\"
        column id=\"content\"
          box height=2000
      box height=60 id=\"bar\"
";
    let mut played = Played::page(page);
    let scroll = played.world("page");
    assert!(near(scroll[1], 100.0) && near(scroll[3], SCREEN.1 - 160.0), "between the header and the bar: {scroll:?}");
    let bar = played.world("bar");
    assert!(near(bar[1], SCREEN.1 - 60.0), "the bar stays at the bottom: {bar:?}");
    let before = played.scrolled("page");
    assert!(near(before.viewport, SCREEN.1 - 160.0) && near(before.content, 2000.0), "{before:?}");
    played.drag_up((SCREEN.0 / 2.0, 500.0), 300.0);
    assert!(near(played.scrolled("page").offset, -(300.0 - THRESHOLD)));
    assert!(near(played.world("bar")[1], SCREEN.1 - 60.0), "the bar does not move");
}

/// A short page: one `column` with `min-height=100%` holding a line of
/// text and a footer with `space-between`, its text in `rem`.
const SHORT: &str = "\
component Page
  view
    scroll width=\"100%\" height=\"100%\" id=\"page\"
      column min-height=\"100%\" padding=24 justify-content=\"space-between\" id=\"content\"
        text \"Every plan opens the whole library: guided sessions for the morning, sleep stories for the night, and short breaks for the middle of a long day. Download any of them to listen offline. Your first week is free, and you can cancel any time before it ends.\" font-size=\"1rem\" line-height=\"1.4rem\" id=\"body\"
        row id=\"footer\"
          box height=44 width=\"100%\"
";

/// 7. A `column` with `min-height=100%` inside the scroll fills it when
///    the content is short: at the default text size the footer sits at
///    the bottom and nothing scrolls; at a large text size the page grows
///    past the screen, the footer goes below the fold, and a drag brings it
///    back.
#[test]
fn a_column_with_min_height_fills_a_short_page_and_scrolls_a_long_one() {
    let mut played = Played::page_in(SHORT, text_size(17.0));
    let content = played.world("content");
    assert!(near(content[3], SCREEN.1), "the column fills the scroll: {content:?}");
    let (footer, page) = (played.world("footer"), played.world("page"));
    assert!(near(footer[1] + footer[3], page[1] + page[3] - 24.0), "the footer sits at the bottom of the scroll, above the column's padding: {footer:?}, the scroll {page:?}");
    let body = played.world("body");
    assert!(footer[1] > body[1] + body[3] + 100.0, "with the space between it and the text: {body:?}, {footer:?}");
    let short = played.scrolled("page");
    assert!(near(short.end, 0.0), "nothing to scroll: {short:?}");
    played.drag_up((SCREEN.0 / 2.0, 600.0), 200.0);
    assert!(near(played.scrolled("page").offset, 0.0), "a drag comes back to the top");

    let mut played = Played::page_in(SHORT, text_size(64.0));
    let content = played.world("content");
    assert!(content[3] > SCREEN.1, "the column grows past the screen: {content:?}");
    let footer = played.world("footer");
    assert!(footer[1] >= SCREEN.1, "the footer is below the fold: {footer:?}");
    let long = played.scrolled("page");
    played.drag_up((SCREEN.0 / 2.0, 700.0), long.content);
    let footer = played.world("footer");
    assert!(inside(footer, played.world("page")), "a drag brings it into view: {footer:?}");
}

/// Test 8's page: a `scroll` of the screen's height holding a 300 box, a
/// `scroll height=200` over 600 (a range of 400), and a 1200 box: a range of
/// 856. The inner one stands from 300 to 500 on the screen.
const NESTED: &str = "\
component Page
  view
    scroll height=\"100%\" id=\"page\"
      column id=\"content\"
        box height=300 id=\"top\"
        scroll height=200 id=\"inner\"
          column id=\"inner_content\"
            box height=600
        box height=1200 id=\"bottom\"
";

/// Where a drag left two scrolls, each an offset, the inner one's first:
/// after each frame from the press to the last one held before the
/// release, and once settled after it.
#[derive(Debug)]
struct Watched {
    frames: Vec<(f32, f32)>,
    settled: (f32, f32),
}

impl Watched {
    /// Where the two stood as the finger lifted.
    fn lift(&self) -> (f32, f32) {
        *self.frames.last().expect("a frame")
    }

    /// Whether the inner one stood at `inner` on every frame.
    fn inner_stays(&self, inner: f32) -> bool {
        self.frames.iter().all(|(at, _)| near(*at, inner))
    }

    /// Whether the outer one stood at `outer` on every frame.
    fn outer_stays(&self, outer: f32) -> bool {
        self.frames.iter().all(|(_, at)| near(*at, outer))
    }
}

impl Played {
    /// The offsets of the `inner` and `page` scrolls of tests 8 to 8e.
    fn nested(&self) -> (f32, f32) {
        (self.scrolled("inner").offset, self.scrolled("page").offset)
    }

    /// A slow drag by `dy` from `from`, up for a negative `dy`, made as
    /// [`Played::drag_up`] makes it, then settled: what `read` says after
    /// each frame and once settled.
    fn watch(&mut self, from: (f32, f32), dy: f32, read: fn(&Played) -> (f32, f32)) -> Watched {
        let moves = ((dy.abs() / 8.0).ceil() as usize).max(4);
        let to = (from.0, from.1 + dy);
        self.pointer(PointerKind::Down, from);
        let mut frames = vec![read(self)];
        for n in 1..=moves {
            let along = n as f32 / moves as f32;
            self.pointer(PointerKind::Move, (from.0, from.1 + dy * along));
            frames.push(read(self));
        }
        for _ in 0..12 {
            self.pointer(PointerKind::Move, to);
            frames.push(read(self));
        }
        self.pointer(PointerKind::Up, to);
        self.settle();
        Watched { frames, settled: read(self) }
    }
}

/// 8. A `scroll` inside a `scroll`: a drag inside the inner one, with a
///    `height`, moves it and not the outer one. A drag that starts with the
///    inner one some way from its end, 300 of 600 left, stays with it for
///    the whole drag: the inner one moves to its end and rubber-bands past
///    it, the outer one does not move on any frame, and the inner one
///    settles on its end. The next drag, with the inner one at its end,
///    moves the outer one by the drag past touch slop.
///
///    Oracle for which scroll moves: Chrome 156 (touch) and UIKit (iOS 27.0
///    simulator), with the inner one 100 and 150 from its end and the
///    finger moving 300, each choose the scroll as the drag starts: the
///    inner one moves to its end, the outer one 0. On the second touch the
///    outer one moves 285 (Chrome) and 290 (UIKit). The engine follows
///    UIKit: it takes off the 10-point touch slop and rubber-bands past an
///    end (`c = 0.55`).
#[test]
fn a_drag_inside_an_inner_scroll_moves_the_inner_one() {
    let mut played = Played::page(NESTED);
    let inner = played.world("inner");
    assert!(near(inner[1], 300.0) && near(inner[3], 200.0), "{inner:?}");
    let (inner_scrolled, outer) = (played.scrolled("inner"), played.scrolled("page"));
    assert!(near(inner_scrolled.end, -400.0) && near(outer.end, -856.0), "{inner_scrolled:?}, {outer:?}");
    let from = (SCREEN.0 / 2.0, inner[1] + 150.0);
    played.drag_up(from, 100.0);
    let (outer, inner_scrolled) = (played.scrolled("page"), played.scrolled("inner"));
    assert!(near(inner_scrolled.offset, -(100.0 - THRESHOLD)), "the inner one moved: {inner_scrolled:?}");
    assert!(near(outer.offset, 0.0), "the outer one did not: {outer:?}");

    // Past the inner one's end: 600 more points up (590 past touch slop: 310 to
    // reach -400, 280 rubber-banded over its 200pt viewport), from inside it.
    let past = played.watch(from, -600.0, Played::nested);
    let expected_lift = -400.0 - rubber_band(600.0 - THRESHOLD - 310.0, inner_scrolled.viewport);
    assert!(past.outer_stays(0.0), "the outer one never moves: {past:?}");
    assert!(near(past.lift().0, expected_lift), "the inner one took the whole drag and rubber-banded past its end: {past:?}");
    assert!(near(past.settled.0, -400.0) && near(past.settled.1, 0.0), "the inner one settles on its end: {past:?}");

    // The next drag goes to the outer one.
    let next = played.watch(from, -300.0, Played::nested);
    assert!(next.inner_stays(-400.0), "the inner one never moves: {next:?}");
    assert!(near(next.lift().1, -(300.0 - THRESHOLD)) && near(next.settled.1, -(300.0 - THRESHOLD)), "the outer one moved by the drag: {next:?}");
}

/// 8a. With the inner one already at its end, a drag up of 300 inside it
///     moves the outer one by 290 (after touch slop), and the inner one
///     stays on its end on every frame, never stretching.
///
///     Oracle for which scroll moves: Chrome 156 (touch), the outer one 285
///     to 300 of a 300 drag, the inner one 0; UIKit (iOS 27.0 simulator),
///     the outer one 290, the inner one still.
#[test]
fn a_drag_on_an_inner_scroll_at_its_end_moves_the_outer_one() {
    let mut played = Played::page(NESTED);
    let from = (SCREEN.0 / 2.0, 450.0);
    played.drag_up(from, 500.0);
    assert!(near(played.nested().0, -400.0) && near(played.nested().1, 0.0), "the inner one at its end: {:?}", played.nested());
    let drag = played.watch(from, -300.0, Played::nested);
    assert!(drag.inner_stays(-400.0), "the inner one never moves: {drag:?}");
    assert!(near(drag.lift().1, -(300.0 - THRESHOLD)) && near(drag.settled.1, -(300.0 - THRESHOLD)), "the outer one moved by the drag: {drag:?}");
}

/// 8b. An inner `scroll height=200` over 100, with nothing to scroll: a
///     drag up of 300 inside it moves the outer one by 290 (after touch
///     slop), and the inner one stays at 0 on every frame. This is the
///     shape where the inner one used to keep the drag and the page did not
///     move.
///
///     Oracle for which scroll moves: Chrome 156 (touch), an inner box with
///     no range, the outer one 285 to 300; UIKit (iOS 27.0 simulator), the
///     outer one 290 and the inner one never bounces, also with
///     `alwaysBounceVertical`.
#[test]
fn a_drag_on_an_inner_scroll_with_nothing_to_scroll_moves_the_outer_one() {
    let page = "\
component Page
  view
    scroll height=\"100%\" id=\"page\"
      column id=\"content\"
        box height=300 id=\"top\"
        scroll height=200 id=\"inner\"
          column id=\"inner_content\"
            box height=100
        box height=1200 id=\"bottom\"
";
    let mut played = Played::page(page);
    let (inner, outer) = (played.scrolled("inner"), played.scrolled("page"));
    assert!(near(inner.end, 0.0) && near(inner.viewport, 200.0), "nothing to scroll: {inner:?}");
    assert!(near(outer.end, -856.0), "{outer:?}");
    let drag = played.watch((SCREEN.0 / 2.0, 450.0), -300.0, Played::nested);
    assert!(drag.inner_stays(0.0), "the inner one never moves: {drag:?}");
    assert!(near(drag.lift().1, -(300.0 - THRESHOLD)) && near(drag.settled.1, -(300.0 - THRESHOLD)), "the outer one moved by the drag: {drag:?}");
}

/// 8c. The other way: with the outer one 200 down its range and the inner
///     one at its start, a drag down of 300 inside the inner one moves the
///     outer one back to its start and rubber-bands 90 points of overscroll
///     (~47 points, matching UIKit), and it springs back to its start; the
///     inner one stays at 0 on every frame.
///
///     Oracle for which scroll moves: UIKit (iOS 27.0 simulator), the outer
///     one at 200 and the inner one at its top, the finger down 300: the
///     outer one moves to 47 past its top and settles at it, the inner one
///     does not move. Chrome was not measured this way; its choice of the
///     scroll at the drag's start (`FindNodeToLatch`) is the same rule.
#[test]
fn a_drag_toward_the_start_of_an_inner_scroll_at_its_start_moves_the_outer_one() {
    let mut played = Played::page(NESTED);
    played.drag_up((SCREEN.0 / 2.0, 700.0), 200.0 + THRESHOLD);
    assert!(near(played.nested().0, 0.0) && near(played.nested().1, -200.0), "{:?}", played.nested());
    let inner = played.world("inner");
    assert!(near(inner[1], 100.0), "the inner one stands from 100: {inner:?}");
    let drag = played.watch((SCREEN.0 / 2.0, inner[1] + 100.0), 300.0, Played::nested);
    let expected_lift = rubber_band(300.0 - THRESHOLD - 200.0, SCREEN.1);
    assert!(drag.inner_stays(0.0), "the inner one never moves: {drag:?}");
    assert!(near(drag.lift().1, expected_lift), "the outer one rubber-bands past its start: {drag:?}");
    assert!(near(drag.settled.1, 0.0), "and springs back to it: {drag:?}");
}

/// The page of tests 8d and 8e: a 1000 column, a `scroll height=200` over a
/// 400 box, a button 100 tall and a 100 box (a range of 400), and a 100
/// box: a range of 456, at whose end the inner one stands from 544 to 744
/// on the screen. The button's action writes the note, in the first column.
const AT_THE_BOTTOM: &str = "\
component Page
  state note = \"\"

  action hit
    note = \"Pressed\"

  view
    scroll height=\"100%\" id=\"page\"
      column id=\"content\"
        column height=1000 id=\"top\"
          text note id=\"note\"
        scroll height=200 id=\"inner\"
          column id=\"inner_content\"
            box height=400
            button press=hit height=100 id=\"hit\"
              text \"Hit\"
            box height=100
        box height=100 id=\"bottom\"
";

/// [`AT_THE_BOTTOM`] with both scrolls at their ends: the outer one
/// dragged there from its first column, then the inner one from inside it.
fn both_at_their_ends() -> Played {
    let mut played = Played::page(AT_THE_BOTTOM);
    let (inner, outer) = (played.scrolled("inner"), played.scrolled("page"));
    assert!(near(inner.end, -400.0) && near(outer.end, -456.0), "{inner:?}, {outer:?}");
    played.drag_up((SCREEN.0 / 2.0, 400.0), 600.0);
    assert!(near(played.nested().0, 0.0) && near(played.nested().1, -456.0), "the outer one at its end: {:?}", played.nested());
    let inner = played.world("inner");
    assert!(near(inner[1], 544.0), "{inner:?}");
    played.drag_up((SCREEN.0 / 2.0, 644.0), 500.0);
    assert!(near(played.nested().0, -400.0) && near(played.nested().1, -456.0), "both at their ends: {:?}", played.nested());
    played
}

/// 8d. With both at their ends, a drag up of 300 inside the inner one
///     goes to the outer one, the outermost under the finger: it stretches
///     past its end (rubber-banded after touch slop, ~134 points matching
///     UIKit's 135), and springs back to its end. The inner one stays on
///     its end on every frame.
///
///     Oracle for which scroll moves: UIKit (iOS 27.0 simulator), both at
///     their ends and the finger up 300: the outer one bounces 135 past its
///     end and settles there, the inner one never starts. Chrome, read in
///     its source: when no scroller under the finger can move, the drag
///     goes to the viewport, the outermost.
#[test]
fn a_drag_neither_scroll_can_use_stretches_the_outer_one() {
    let mut played = both_at_their_ends();
    let drag = played.watch((SCREEN.0 / 2.0, 694.0), -300.0, Played::nested);
    let stretch = rubber_band(300.0 - THRESHOLD, SCREEN.1);
    assert!(drag.inner_stays(-400.0), "the inner one never moves: {drag:?}");
    assert!(near(drag.lift().1, -456.0 - stretch), "the outer one stretches past its end: {drag:?}");
    assert!(near(drag.settled.1, -456.0), "and springs back to it: {drag:?}");
}

/// 8e. A drag that starts on a button inside the inner one, with both at
///     their ends, does not reach the button's action, though the finger
///     lifts over it; a tap on it there does.
///
///     Oracle: a drag past the threshold is no tap (test 3), and Chrome and
///     UIKit give the drag to the outermost scroll (test 8d), so a press
///     under it is cancelled as under any scroll that starts.
#[test]
fn a_button_under_a_drag_neither_scroll_can_use_is_not_pressed() {
    let mut played = both_at_their_ends();
    let (heard, hit) = (played.heard(), played.middle("hit"));
    assert!(near(hit.1, 594.0), "{hit:?}");
    let drag = played.watch(hit, -300.0, Played::nested);
    let stretch = rubber_band(300.0 - THRESHOLD, SCREEN.1);
    assert!(near(drag.lift().1, -456.0 - stretch) && drag.inner_stays(-400.0), "the outer one took the drag: {drag:?}");
    assert_eq!(played.text("note"), "", "the button was not pressed");
    assert_eq!(played.heard(), heard, "no report reached the machine");
    played.tap("hit");
    assert_eq!(played.text("note"), "Pressed", "a tap on it reaches `hit`");
}

/// `Inner`: its lone root a `scroll` that is its host's height, over 600.
const INNER: &str = "\
component Inner
  view
    scroll height=\"100%\" id=\"sv\"
      column id=\"list\"
        box height=600
";

/// 8f. The inner `scroll` the root of a used component, `Inner
///     height=200` in the page's `scroll`: a drag with room left stays in
///     it, the page not moving on any frame, and once it is at its end a
///     drag up of 300 inside it moves the page by 290 (after touch slop)
///     and leaves it on its end on every frame.
///
///     Oracle for which scroll moves: as tests 8 and 8a, Chrome 156 and
///     UIKit (iOS 27.0 simulator); a used component is the same nesting.
#[test]
fn a_used_component_s_scroll_at_its_end_leaves_the_drag_to_the_page() {
    let page = "\
use Inner from \"inner\"

component Page
  view
    scroll height=\"100%\" id=\"page\"
      column id=\"content\"
        box height=300 id=\"top\"
        Inner height=200 id=\"inner\"
        box height=1200 id=\"bottom\"
";
    let mut played = Played::new(&[("main.pr", ROOT), ("page.pr", page), ("inner.pr", INNER)], "opened", false, Environment::default());
    let before = played.hosted("inner");
    assert!(near(before.host[1], 300.0) && near(before.host[3], 200.0) && near(before.end, -400.0), "{before:?}");
    let read: fn(&Played) -> (f32, f32) = |played| (played.hosted("inner").offset, played.scrolled("page").offset);
    let from = (SCREEN.0 / 2.0, 450.0);
    let room = played.watch(from, -500.0, read);
    let expected_lift = -400.0 - rubber_band(500.0 - THRESHOLD - 400.0, before.viewport[3]);
    assert!(room.outer_stays(0.0), "the page never moves: {room:?}");
    assert!(near(room.lift().0, expected_lift) && near(room.settled.0, -400.0), "the used one took the drag and settles on its end: {room:?}");
    let drag = played.watch(from, -300.0, read);
    assert!(drag.inner_stays(-400.0), "the used one never moves: {drag:?}");
    assert!(near(drag.lift().1, -(300.0 - THRESHOLD)) && near(drag.settled.1, -(300.0 - THRESHOLD)), "the page moved by the drag: {drag:?}");
}

/// 9. A side of an `if` inside the scroll switches while scrolled, and the
///    scroll keeps its place; a `scroll` that is itself a side of an `if`
///    goes, comes back, and scrolls again.
#[test]
fn an_if_inside_the_scroll_switches_in_place_and_a_scroll_on_a_side_comes_back() {
    let page = "\
component Page
  state open = false

  action toggle
    open = not open

  view
    scroll height=\"100%\" id=\"page\"
      column id=\"content\"
        box height=600
        button press=toggle height=44 id=\"toggle\"
          text \"Details\"
        if open
          box height=120 id=\"details\"
        box height=1200 id=\"after\"
";
    let mut played = Played::page(page);
    played.drag_up((SCREEN.0 / 2.0, 700.0), 400.0);
    let before = played.scrolled("page");
    assert!(near(before.offset, -(400.0 - THRESHOLD)), "{before:?}");
    let after = played.world("after");
    played.tap("toggle");
    assert!(near(played.scrolled("page").offset, before.offset), "the place is kept as the side shows");
    assert!(near(played.world("after")[1] - after[1], 120.0), "what follows moved down by the side");
    played.tap("toggle");
    assert!(near(played.scrolled("page").offset, before.offset), "and as it goes");
    assert!(near(played.world("after")[1], after[1]));

    let page = "\
component Page
  state open = true

  action toggle
    open = not open

  view
    column height=\"100%\" id=\"frame\"
      button press=toggle height=44 id=\"toggle\"
        text \"Toggle\"
      if open
        scroll flex=1 id=\"page\"
          column id=\"content\"
            box height=2000
";
    let mut played = Played::page(page);
    assert!(near(played.world("page")[3], SCREEN.1 - 44.0));
    played.drag_up((SCREEN.0 / 2.0, 600.0), 200.0);
    assert!(near(played.scrolled("page").offset, -(200.0 - THRESHOLD)));
    played.tap("toggle");
    assert!(near(played.world("page")[3], 0.0), "the side went: {:?}", played.world("page"));
    played.tap("toggle");
    assert!(near(played.world("page")[3], SCREEN.1 - 44.0), "it came back: {:?}", played.world("page"));
    let from = (SCREEN.0 / 2.0, 600.0);
    let start = played.scrolled("page").offset;
    played.drag_up(from, 150.0);
    assert!(near(played.scrolled("page").offset, start - (150.0 - THRESHOLD)), "and scrolls again from {start}");
}

/// 10. With the engine's semantic tree built, the paywall says it is
///     settled at most two frames after it does without the tree as it
///     opens and at most one frame after it otherwise, and stays
///     settled for ten seconds of frames: as it opens, after a drag to its
///     end, and after a move of its region up by a page step. With the
///     tree, a reveal of its footer's "Restore purchases" from the top
///     settles too and stays settled. The `note` line, empty here, is a
///     read text whose box is empty. What the engine's accessibility
///     snapshot lists before and after the drag is recorded for the screen
///     reader study.
///
///     Oracle: the tree only reads the page and nothing on it moves with no
///     input, so it does not keep the page going. A semantic record whose
///     bounds are empty looks again through the next frame the artboard
///     advances and then keeps them, so with the tree the player may take
///     that one frame more than the page without the tree, which reads
///     nothing; as it opens that is [`OPENED`] frames.
#[test]
fn with_the_semantic_tree_built_the_paywall_settles_and_stays_settled() {
    const LONG: usize = 600;
    let mut read = Played::paywall(true);
    let mut plain = Played::paywall(false);
    assert_eq!(read.text("note"), "", "the note line is empty");
    eprintln!("test 10, frames to settle as it opens: {} with the tree, {} without", read.opened, plain.opened);
    // The component's artboard is the page's row, mounted in the first
    // step's first round, so its semantic records join the tree one frame
    // after a root artboard's did: one frame more than the record's own
    // look again. What is drawn is the same (test 10a).
    assert!(read.opened <= plain.opened + 2, "as it opens, at most two frames after the page without the tree");
    assert!(read.opened <= OPENED, "as it opens: {} (max {OPENED})", read.opened);
    read.stays_settled(LONG);
    plain.stays_settled(LONG);

    let before = read.read_aloud();
    let end = read.scrolled("page").end;
    assert!(end < 0.0, "something to scroll: {end}");
    let dragged = [&mut read, &mut plain].map(|played| played.drag_up((SCREEN.0 / 2.0, 700.0), -end + THRESHOLD));
    eprintln!("test 10, frames to settle after the drag: {} with the tree, {} without", dragged[0], dragged[1]);
    assert!(dragged[0] <= dragged[1] + 1, "after the drag, at most a frame after the page without the tree");
    assert!(near(read.scrolled("page").offset, end) && near(plain.scrolled("page").offset, end), "at the end");
    let after = read.read_aloud();
    read.stays_settled(LONG);
    plain.stays_settled(LONG);

    let moved = [&mut read, &mut plain].map(|played| {
        let (index, region) = played.region("page");
        assert!(played.scroll_region_by(index, 0.0, page_step(region.bounds.max_y - region.bounds.min_y)), "the region moves up");
        played.settle()
    });
    eprintln!("test 10, frames to settle after the region's move: {} with the tree, {} without", moved[0], moved[1]);
    assert!(moved[0] <= moved[1] + 1, "after the region's move, at most a frame after the page without the tree");
    read.stays_settled(LONG);
    plain.stays_settled(LONG);

    let mut top = Played::paywall(true);
    let restore = top.button("Restore purchases");
    assert!(restore.min_y >= SCREEN.1, "below the fold: {restore:?}");
    assert!(top.reveal(restore.id), "the reveal moves the page");
    let revealed = top.settle();
    eprintln!("test 10, frames to settle after the reveal: {revealed}");
    assert!(top.actionable(top.button("Restore purchases").id).is_some(), "revealed, it may be acted on");
    top.stays_settled(LONG);
    for (when, spoken) in [("before the drag", &before), ("after the drag", &after)] {
        eprintln!("test 10, the snapshot {when}, {} entries:", spoken.len());
        for (role, label, top, bottom) in spoken {
            eprintln!("  {role} {label:?} {top:.1}..{bottom:.1}");
        }
    }
    assert!(!before.is_empty() && !after.is_empty(), "a screen reader is told of the page");
}

/// 10a. On the page the paywall draws in its first frame what it drew
///      played as the root artboard before the page, inside the page's own
///      clip to the same bounds, and once settled a
///      screen reader is told the same tree, record for record: only the
///      frame its records join the tree in moves (test 10).
///
///      Oracle: the paywall's own artboard played as the root, as before
///      the page, by the same machine through the same operations, each
///      without the row in front of its path.
#[test]
fn on_the_page_the_paywall_draws_and_reads_as_it_did_as_the_root() {
    let opened = || Played::opened(&PAYWALL, PAYWALL_ENTRY, true, Environment::default(), &[], true, FONT);
    let (page, root) = (opened(), opened());
    eprintln!("test 10a, frames to settle as it opens: {} and {}", page.opened, root.opened);
    let (on_page, as_root) = (placed(&page.first), placed(&root.first));
    eprintln!(
        "test 10a, the first frame: {} draws on run 1, {} on run 2; the recordings are {} ({} and {} lines)",
        on_page.len(),
        as_root.len(),
        if page.first == root.first { "the same" } else { "different" },
        page.first.len(),
        root.first.len()
    );
    assert!(!as_root.is_empty(), "the empty surface draws its first frame");
    assert_eq!(on_page, as_root, "the first frame draws deterministically");
    let (tree, root_tree) = (page.tree(), root.tree());
    eprintln!("test 10a, the settled tree: {} records on run 1, {} on run 2", tree.len(), root_tree.len());
    assert!(!root_tree.is_empty(), "a screen reader is told of the paywall");
    assert_eq!(tree, root_tree, "the same tree, record for record");
}

/// 10b. `title2` told a new weight alone, 800 to 900 at 35 points: with
///      the component played as the root artboard, as before the page, a
///      text in `title2` inside a `for` row and one in the component itself
///      are each as wide as the same program built at 900, within six
///      frames.
///
///      Oracle: the same program built at 900. The face is the variable
///      Roboto Flex subset, whose `AWAKE` is wider at a heavier weight.
#[test]
fn a_weight_alone_reshapes_a_text_in_a_for_row_of_the_root() {
    const VARIABLE_FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-flex-awake.ttf");
    let page = "\
use Word from \"word\"

component Page
  derive names = [\"AWAKE\"]

  view
    column width=\"100%\" gap=12 id=\"page\"
      column id=\"words\"
        for name in names key=name
          Word(name=name)
      row
        text \"AWAKE\" id=\"outside\" font=\"title2\"
";
    let word = "\
component Word
  props
    name: string

  view
    row id=\"word\"
      text name id=\"styled\" font=\"title2\"
";
    let files = [("main.pr", ROOT), ("page.pr", page), ("word.pr", word)];
    let title2 = |weight: f64| {
        let mut environment = Environment::default();
        environment.style_sizes[2] = Number::new(35.0).expect("a number");
        environment.style_weights[2] = Number::new(weight).expect("a number");
        environment
    };
    let widths = |played: &Played| (played.in_row("words", "AWAKE", "styled")[2], played.world("outside")[2]);
    let mut played = Played::opened(&files, "opened", false, title2(800.0), &[], false, VARIABLE_FONT);
    played.machine.borrow_mut().deliver(EventKind::Environment { environment: title2(900.0) }).expect("the environment");
    for _ in 0..6 {
        played.step(FRAME, vec![]);
    }
    let built = Played::opened(&files, "opened", false, title2(900.0), &[], false, VARIABLE_FONT);
    let (now, oracle) = (widths(&played), widths(&built));
    assert!(near(now.1, oracle.1), "the component's own text: {now:?} and {oracle:?}");
    assert!(near(now.0, oracle.0), "the `for` row's text: {now:?} and {oracle:?}");
}

/// A `scroll` with its own text and a height, as `text "…"` takes its
/// words, `look` written beside them, and what it holds after.
fn own_text(words: &str, look: &str, holds: &str) -> String {
    format!(
        "\
component Page
  view
    scroll text=\"{words}\" {look}width=\"100%\" height=200 id=\"terms\"
{holds}"
    )
}

/// The same words as a `text` element in the `scroll`.
fn element_text(words: &str, look: &str) -> String {
    format!(
        "\
component Page
  view
    scroll width=\"100%\" height=200 id=\"terms\"
      text \"{words}\" {look}id=\"words\"
"
    )
}

/// 12. A `scroll`'s own text is in a box of its own, first in its content
///     box: when it is taller than the `scroll`, the `scroll` has a range,
///     a drag moves the words by as much as the content, and a drag past
///     the end comes to rest at the end. A short text has no range and
///     does not move. Text written beside an element inside sits above it
///     and both move together. Its size, color and alignment, and what a
///     screen reader reads, are as the same words' as a `text` element in
///     the `scroll`.
#[test]
fn a_scroll_s_own_text_moves_under_a_drag() {
    let sentence = "Every plan opens the whole library, and your first week is free. ";
    let long = sentence.repeat(16);
    let mut played = Played::page(&own_text(&long, "", ""));
    let box_ = played.world("terms");
    assert!(near(box_[3], 200.0), "the scroll is its own height: {box_:?}");
    let before = played.scrolled("terms");
    let words = played.own_words("terms");
    eprintln!("test 12, long own text: the scroll {box_:?}; the words' top {:.1}, box {:?}, bounds {:?}; {before:?}", words.top, words.box_, words.bounds);
    assert!(before.end < -100.0, "the words are taller than the scroll, so it has a range: {before:?}, {words:?}");
    played.drag_up((SCREEN.0 / 2.0, 150.0), 100.0);
    let moved = played.scrolled("terms");
    let after = played.own_words("terms");
    eprintln!("test 12, after a drag of 100 up: the words' top {:.1}, box {:?}; {moved:?}", after.top, after.box_);
    assert!(near(moved.offset, -(100.0 - THRESHOLD)), "the content moved with the finger: {moved:?}");
    assert!(near(after.top - words.top, moved.offset), "the words moved with it: {} then {}", words.top, after.top);
    played.drag_up((SCREEN.0 / 2.0, 180.0), -before.end + 200.0);
    let rest = played.scrolled("terms");
    let last = played.own_words("terms");
    eprintln!("test 12, after a drag past the end: the words' top {:.1}; {rest:?}", last.top);
    assert!(near(rest.offset, rest.end), "at rest at the end: {rest:?}");
    assert!(near(last.top - words.top, rest.end), "the words with it: {} then {}", words.top, last.top);

    let mut played = Played::page(&own_text("Terms of use", "", ""));
    let short = played.scrolled("terms");
    let top = played.own_words("terms").top;
    played.drag_up((SCREEN.0 / 2.0, 150.0), 100.0);
    let after = played.own_words("terms").top;
    eprintln!("test 12, short own text: the words' top {top:.1} then {after:.1}; {short:?} then {:?}", played.scrolled("terms"));
    assert!(near(short.end, 0.0), "no range: {short:?}");
    assert!(near(played.scrolled("terms").offset, 0.0) && near(after, top), "nothing moves: {top} then {after}");

    // Own text and an element after it.
    let mut played = Played::page(&own_text(&sentence.repeat(4), "", "      box height=600 id=\"after\"\n"));
    let (words, after) = (played.own_words("terms"), played.world("after"));
    let bottom = words.box_[1] + words.box_[3];
    eprintln!("test 12, own text and a box: the words' box {:?}, the box {after:?}; {:?}", words.box_, played.scrolled("terms"));
    assert!(near(after[1], bottom), "the box starts where the words end: {:?}, {after:?}", words.box_);
    played.drag_up((SCREEN.0 / 2.0, 150.0), 120.0);
    let (moved_words, moved_after) = (played.own_words("terms"), played.world("after"));
    let offset = played.scrolled("terms").offset;
    assert!(near(offset, -(120.0 - THRESHOLD)), "{offset}");
    assert!(near(moved_words.top - words.top, offset) && near(moved_after[1] - after[1], offset), "both moved by the drag: {words:?} then {moved_words:?}, {after:?} then {moved_after:?}");

    // The look and the screen reader, against a `text` element.
    let look = "font-size=24 color=#ff3300 text-align=\"center\" ";
    let short_words = sentence.repeat(2);
    let own = Played::new(&[("main.pr", ROOT), ("page.pr", &own_text(&short_words, look, ""))], "opened", true, Environment::default());
    let element = Played::new(&[("main.pr", ROOT), ("page.pr", &element_text(&short_words, look))], "opened", true, Environment::default());
    let (own_words, element_words) = (own.own_words("terms"), element.element_words("words"));
    let (own_read, element_read) = (own.read_aloud(), element.read_aloud());
    eprintln!("test 12, look: own {own_words:?}; element {element_words:?}");
    eprintln!("test 12, read: own {own_read:?}; element {element_read:?}");
    assert_eq!(own_words, element_words, "the same layout, lines and color as a `text` element");
    assert_eq!(own_read, element_read, "read the same as a `text` element");
}

/// `Terms`: its lone root a `scroll` that is the whole of its host or
/// screen, over 1200 points of content.
const TERMS: &str = "\
component Terms
  view
    scroll width=\"100%\" height=\"100%\" id=\"sv\"
      column id=\"inner\"
        box height=1200
";

/// Where a scroll in a used component stands: its host's box, its
/// viewport's box in the component's artboard, and its offset and end.
#[derive(Debug, Clone, Copy)]
struct Hosted {
    host: [f32; 4],
    viewport: [f32; 4],
    offset: f32,
    end: f32,
}

impl Played {
    /// The one scroll of the component used by the host named `name` in
    /// the played artboard.
    fn hosted(&self, name: &str) -> Hosted {
        let all: Vec<_> = self.player.scene.scrolls.live_scrolls().collect();
        let viewport_of = |owner: NodeIdx| -> u32 {
            if self
                .player
                .scene
                .node_name(owner)
                .is_some_and(|vname| vname == name || vname == "sv")
            {
                return owner.0;
            }
            if let Some(parent) = self.player.scene.node_parent(owner.0)
                && self
                    .player
                    .scene
                    .node_name(NodeIdx(parent))
                    .is_some_and(|vname| vname == name || vname == "sv")
            {
                return parent;
            }
            owner.0
        };
        let matched: Vec<_> = all
            .iter()
            .filter(|(_, scroll)| {
                let vp = viewport_of(scroll.owner_node);
                self.player
                    .scene
                    .node_name(NodeIdx(vp))
                    .is_some_and(|vname| vname == name || vname == "sv")
            })
            .collect();
        let [(_, scroll)] = &matched[..] else {
            panic!(
                "one scroll constraint on empty surface for {name}, found {} (of {})",
                matched.len(),
                all.len()
            );
        };
        let vp = viewport_of(scroll.owner_node);
        let viewport = common::world_bounds(&self.player.scene, vp).expect("a viewport");
        Hosted {
            host: viewport,
            viewport,
            offset: -scroll.offset_y,
            end: -scroll.max_scroll_y(),
        }
    }
}

/// 13. A component whose lone root is `scroll height=100%` scrolls
///     wherever it is placed: used with a `height`, the host's height is
///     the scroll's (200, a range of 1000); used with `flex=1` in a
///     `column` with a height, or with nothing, and shown by a route, its
///     own `height=100%` makes it the screen's height (844, a range of
///     356). A drag of 100 moves each by 90 (after touch slop). This is the spelling
///     `scroll.unbounded` asks for, at every placement.
#[test]
fn a_root_scroll_with_its_own_height_scrolls_in_every_placement() {
    // In real CSS flex layout (`Terms` placed directly into `column height="100%"`
    // beside `box height=50`), `flex=1` shrinks the scroll to `844 - 50 = 794`
    // (range `-406`), plain `Terms` with `height="100%"` and default CSS
    // `flex-shrink: 1` shrinks proportionally (`844 - 50 * 844 / 894`), and
    // `Terms height=200` takes `200` (range `-1000`).
    let plain_height = 844.0_f32 - 50.0 * (844.0 / 894.0);
    let uses = [
        ("Terms height=200", 200.0, -1000.0),
        ("Terms flex=1", 794.0, -406.0),
        ("Terms", plain_height, -(1200.0 - plain_height)),
    ];
    for (written, height, end) in uses {
        let page = format!("use Terms from \"terms\"\n\ncomponent Page\n  view\n    column height=\"100%\" id=\"frame\"\n      {written} id=\"terms\"\n      box height=50\n");
        let mut played = Played::new(&[("main.pr", ROOT), ("page.pr", &page), ("terms.pr", TERMS)], "opened", false, Environment::default());
        let before = played.hosted("terms");
        assert!(near(before.host[3], height) && near(before.viewport[3], height), "`{written}`: the scroll is {height} tall: {before:?}");
        assert!(near(before.end, end) && near(before.offset, 0.0), "`{written}`: a range of {}: {before:?}", -end);
        played.drag_up((SCREEN.0 / 2.0, before.host[1] + height.min(400.0) / 2.0), 100.0);
        let after = played.hosted("terms");
        assert!(near(after.offset, -(100.0 - THRESHOLD)), "`{written}`: a drag moves it: {after:?}");
    }

    let route = "use Terms from \"terms\"\n\nroutes nav\n  home \"/\"\n\nevent client opened()\n\ncomponent App\n  on opened\n    begin\n  action begin\n    nav = push(nav, path(\"home\"))\n  view\n    for e in stack(nav) key=e.id\n      Terms  presentation=\"cover\"\n";
    let mut played = Played::new(&[("main.pr", route), ("terms.pr", TERMS)], "opened", false, Environment::default());
    let (viewport, before) = (played.world("sv"), played.scrolled("sv"));
    assert!(near(viewport[3], 844.0) && near(before.end, -356.0), "shown by a route: {viewport:?}, {before:?}");
    played.drag_up((SCREEN.0 / 2.0, 400.0), 100.0);
    assert!(near(played.scrolled("sv").offset, -(100.0 - THRESHOLD)), "a drag moves it: {:?}", played.scrolled("sv"));
}

/// What a `scroll` with no height of its own holds in each placement of
/// tests 14 and 15: a box 1200 points tall.
fn holding_1200(view: &str) -> String {
    let indent = " ".repeat(view.lines().last().map_or(0, |line| line.len() - line.trim_start().len()) + 2);
    format!("component Page\n  view\n{view}{indent}column id=\"content\"\n{indent}  box height=1200 width=100\n")
}

/// 14. A `scroll` with no height of its own in a column whose height is
///     bounded shrinks to fit it, as a scroller's automatic minimum height
///     is zero: in a `column height=320`, in a `column min-height=0` inside
///     one, as the `stack`'s child that lays out as in a column, and in a
///     `row` whose `flex-direction` makes it a column. In each it is 320
///     points tall, scrolls 880 and moves under a drag.
#[test]
fn a_scroll_shrinks_to_fit_a_column_with_a_height() {
    let placements = [
        "    column height=320 id=\"frame\"\n      scroll id=\"page\"\n",
        "    column height=320 id=\"frame\"\n      column min-height=0\n        scroll id=\"page\"\n",
        "    stack height=320 id=\"frame\"\n      scroll id=\"page\"\n",
        "    row flex-direction=\"column\" height=320 id=\"frame\"\n      scroll id=\"page\"\n",
    ];
    for view in placements {
        let mut played = Played::page(&holding_1200(view));
        let (frame, scroll, before) = (played.world("frame"), played.world("page"), played.scrolled("page"));
        assert!(near(frame[3], 320.0) && near(scroll[3], 320.0), "{view}: as tall as the column, {frame:?}, {scroll:?}");
        assert!(near(before.viewport, 320.0) && near(before.end, -880.0) && near(before.content, 1200.0), "{view}: {before:?}");
        played.drag_up((SCREEN.0 / 2.0, scroll[1] + 160.0), 150.0);
        assert!(near(played.scrolled("page").offset, -(150.0 - THRESHOLD)), "{view}: a drag moves it, {:?}", played.scrolled("page"));
    }
}

/// 15. An `aspect-ratio` gives a `scroll` its height from the width it
///     always has, written or not: `aspect-ratio=2` across the screen is
///     195 points tall and scrolls 1005.
#[test]
fn an_aspect_ratio_gives_a_scroll_its_height() {
    for view in ["    column\n      scroll aspect-ratio=2 id=\"page\"\n", "    column\n      scroll aspect-ratio=2 width=\"100%\" id=\"page\"\n"] {
        let mut played = Played::page(&holding_1200(view));
        let (scroll, before) = (played.world("page"), played.scrolled("page"));
        assert!(near(scroll[2], SCREEN.0) && near(scroll[3], 195.0), "{view}: {scroll:?}");
        assert!(near(before.viewport, 195.0) && near(before.end, -1005.0), "{view}: {before:?}");
        played.drag_up((SCREEN.0 / 2.0, scroll[1] + 97.0), 150.0);
        assert!(near(played.scrolled("page").offset, -(150.0 - THRESHOLD)), "{view}: a drag moves it, {:?}", played.scrolled("page"));
    }
}

/// 15a. A height reaches a `scroll` through elements that each have one,
///      over 1200 points: a `min-height` on the `scroll` itself in a
///      `column height=320` (UNIV-7014); a `column` that a `row
///      height=320` stretches, with or without `min-height=0`, holding it
///      with or without `flex=1`, or with `height=100%` (UNIV-7014); the
///      `row` itself; and a `column flex=1 min-height=0` in a `column
///      height=100%`, the fix `scroll.unbounded` teaches for a column in
///      between that grows to fit what it holds (UNIV-7006); and a
///      `column max-height=320` holding it, with or without `height=100%`
///      or a `column min-height=0` in between, or a `row max-height=320`,
///      whose limit what shrinks or is stretched keeps to; and a `scroll
///      flex=1 flex-shrink=0` in a `column height=320`, whose 0% basis is a
///      share of the column's 320. Each is 320 points tall and scrolls 880,
///      or 844 and scrolls 356, and a drag of 300 moves it by 290 (after touch slop).
///
/// Oracle: Chrome's layout of the same pages, built as the compiler
///      writes the scene: a `scroll` a block with `overflow-y: auto`, the
///      root in the artboard, a 390 by 844 block. The scroller's
///      `clientHeight` is 320 (844), its `scrollHeight` 1200. Measured in
///      Chrome 158, and Chrome for Testing 156 gives the same numbers; 152
///      is the reference and was not on the machine measured.
#[test]
fn a_height_reaches_a_scroll_through_elements_that_each_have_one() {
    let placements = [
        ("    column height=320 id=\"frame\"\n      scroll min-height=100 id=\"page\"\n", 320.0),
        ("    column height=320 id=\"frame\"\n      scroll flex=1 min-height=100 id=\"page\"\n", 320.0),
        ("    column height=320 id=\"frame\"\n      scroll min-height=0 id=\"page\"\n", 320.0),
        ("    row height=320 id=\"frame\"\n      column\n        scroll id=\"page\"\n", 320.0),
        ("    row height=320 id=\"frame\"\n      column min-height=0\n        scroll id=\"page\"\n", 320.0),
        ("    row height=320 id=\"frame\"\n      column\n        scroll flex=1 id=\"page\"\n", 320.0),
        ("    row height=320 id=\"frame\"\n      column min-height=0\n        scroll flex=1 id=\"page\"\n", 320.0),
        ("    row height=320 id=\"frame\"\n      column height=\"100%\"\n        scroll id=\"page\"\n", 320.0),
        ("    row height=320 id=\"frame\"\n      scroll id=\"page\"\n", 320.0),
        ("    column height=\"100%\" id=\"frame\"\n      column flex=1 min-height=0\n        scroll flex=1 id=\"page\"\n", SCREEN.1),
        // Growing from 0% with no shrinking: the basis is a share of the
        // column's 320.
        ("    column height=320 id=\"frame\"\n      scroll flex=1 flex-shrink=0 id=\"page\"\n", 320.0),
        // A `max-height` in between is a limit that what shrinks, or a
        // `row` stretches, keeps to.
        ("    column max-height=320 id=\"frame\"\n      scroll id=\"page\"\n", 320.0),
        ("    column max-height=320 id=\"frame\"\n      scroll height=\"100%\" id=\"page\"\n", 320.0),
        ("    row max-height=320 id=\"frame\"\n      scroll id=\"page\"\n", 320.0),
        ("    column max-height=320 id=\"frame\"\n      column min-height=0\n        scroll id=\"page\"\n", 320.0),
    ];
    for (view, height) in placements {
        let mut played = Played::page(&holding_1200(view));
        let (frame, scroll, before) = (played.world("frame"), played.world("page"), played.scrolled("page"));
        assert!(near(frame[3], height) && near(scroll[3], height), "{view}: {height} tall, {frame:?}, {scroll:?}");
        assert!(near(before.viewport, height) && near(before.end, height - 1200.0) && near(before.content, 1200.0), "{view}: {before:?}");
        // The `scroll` in a `row` is as wide as what it holds.
        played.drag_up((scroll[0] + scroll[2] / 2.0, scroll[1] + height / 2.0), 300.0);
        assert!(near(played.scrolled("page").offset, -(300.0 - THRESHOLD)), "{view}: a drag moves it, {:?}", played.scrolled("page"));
    }
}

/// What Stillwater's header holds when its title is `title` tall: its
/// column's padding of 64 above and none below, with no insets; the mark's
/// 40; and the title's 28 above it.
fn stillwater_header(title: f32) -> f32 {
    64.0 + 40.0 + 28.0 + title
}

/// What the column in Stillwater's page holds at the body text size `rem`,
/// from its top to its bottom: its padding of 40 above and 34 below, with
/// no insets; two cards of 4.24rem with 12 between; the buy button's 28
/// and 3.29rem; the error's box, 2.36rem + 12; and the footer.
fn stillwater_page(rem: f32) -> f32 {
    40.0 + (2.0 * 4.24 * rem + 12.0) + 28.0 + 3.29 * rem + (2.36 * rem + 12.0) + stillwater_footer(rem) + 34.0
}

/// Stillwater's footer at the body text size `rem`: "Not now", 2.82rem
/// and at least 44; 4; a link, 2.59rem and at least 44; 8; and the terms'
/// box, 2.36rem.
fn stillwater_footer(rem: f32) -> f32 {
    (2.82 * rem).max(44.0) + 4.0 + (2.59 * rem).max(44.0) + 8.0 + 2.36 * rem
}

/// The height of Stillwater's title, checked to be a whole number of its
/// lines, two or more, each 2.24rem.
fn stillwater_title(played: &Played, rem: f32) -> f32 {
    let height = played.world("title")[3];
    let lines = height / (2.24 * rem);
    assert!(lines >= 2.0 - 0.01 && near(lines.round() * 2.24 * rem, height), "the title is whole lines of 2.24rem, two at least: {height} at {rem}");
    height
}

/// The most Stillwater's header may be: its `max-height=40%` of the
/// screen's height.
const HEADER_MOST: f32 = 0.4 * SCREEN.1;

/// Stillwater's header and page at the body text size `rem`, checked
/// against what they hold: the header is as tall as what it holds, up to
/// [`HEADER_MOST`], and scrolls the rest; the page's top edge is the
/// header's bottom edge, it ends at the screen's bottom, and it scrolls
/// what its column holds past its own height. The boxes of the header and
/// the page.
fn stillwater_split(played: &Played, rem: f32) -> ([f32; 4], [f32; 4]) {
    let holds = stillwater_header(stillwater_title(played, rem));
    let (header, page) = (played.world("header"), played.world("page"));
    let (heading, scrolled) = (played.scrolled("header"), played.scrolled("page"));
    let tall = holds.min(HEADER_MOST);
    assert!(
        near(header[1], 0.0) && near(header[3], tall) && near(heading.content, holds) && near(heading.end, tall - holds),
        "{rem}: the header holds {holds}, so it is {tall} tall and scrolls the rest: {header:?}, {heading:?}"
    );
    assert!(
        near(page[1], header[1] + header[3]) && near(page[1] + page[3], SCREEN.1),
        "{rem}: the page's top edge is the header's bottom edge, and it ends at the screen's: {header:?}, {page:?}"
    );
    let column = stillwater_page(rem);
    assert!(
        near(scrolled.viewport, page[3]) && near(scrolled.content, column.max(page[3])) && near(scrolled.end, (page[3] - column).min(0.0)),
        "{rem}: the page's column holds {column}: {scrolled:?}"
    );
    (header, page)
}

/// 16. Stillwater's paywall at the default text size, 17: a header that
///     holds the mark and the title, and under it the page, a `scroll`
///     that takes the rest of the screen. Neither has anything to scroll:
///     the page's column fills it, and the footer sits on its bottom
///     padding, where it sat before the header stayed. A drag on the page
///     comes back to the top, and the title does not move.
///
///     Oracle: CSS: the header holds 64 + 40 + 28 + 76.16 (the title's two
///     lines of 38.08) = 208.16, under its `max-height` of 40%, 337.6, and
///     the page's `flex=1` takes the other 635.84. Its column holds 40 +
///     156.16 + 28 + 55.93 + 52.12 + 144.09 + 34 = 510.3, less than 635.84,
///     so its `min-height=100%` makes it 635.84 and `space-between` puts the
///     footer, 144.09 high and 342 wide inside the 24 at each side, on the
///     bottom padding of 34: 844 - 34 - 144.09 = 665.91 down, as
///     `headless.rs` test 9 has it.
#[test]
fn stillwater_s_paywall_has_nothing_to_scroll_at_the_default_text_size() {
    let mut played = Played::stillwater(false, Environment::default());
    let title = stillwater_title(&played, 17.0);
    assert!(near(title, 76.16), "two lines: {title}");
    let (header, page) = stillwater_split(&played, 17.0);
    assert!(near(header[3], 208.16) && near(page[3], 635.84), "at 17 the header is {} tall and the page {}", header[3], page[3]);
    let column = stillwater_page(17.0);
    assert!(near(column, 510.3) && column < page[3], "{column}");
    let before = played.scrolled("page");
    assert!(near(before.end, 0.0) && near(played.scrolled("header").end, 0.0), "nothing to scroll: {before:?}, {:?}", played.scrolled("header"));
    let footer = played.world("footer");
    assert!(near(footer[0], 24.0) && near(footer[1], 665.91) && near(footer[2], 342.0) && near(footer[3], 144.09), "the footer on the bottom padding: {footer:?}");
    let title = played.world("title");
    played.drag_up((SCREEN.0 / 2.0, 600.0), 200.0);
    assert!(near(played.scrolled("page").offset, 0.0), "a drag comes back to the top: {:?}", played.scrolled("page"));
    let after = played.world("footer");
    assert!(near(after[1], footer[1]), "and the footer with it: {after:?}");
    assert!(same(played.world("title"), title), "the title does not move");
}

/// 17. At a large text size Stillwater's page is taller than the room the
///     header leaves it and scrolls: at 23 points, the largest body size
///     short of the accessibility sizes, and at 34. The header stays: at 23
///     it holds the mark and the title whole, with nothing to scroll. The
///     page's range is what its column holds past its own height. A drag to
///     the end brings the footer onto the column's bottom padding, 34 above
///     the bottom of the screen, with "Restore purchases" in view, moved up
///     by the range, while the title does not move; a tap on it reaches its
///     action: the machine asks the store to restore, and the page does not
///     move. A drag down brings the page back to its top, the title still
///     where it was.
///
///     Oracle: CSS: the header holds [`stillwater_header`] of the title's
///     lines, each 2.24rem, up to its `max-height` of 40%, 337.6; the page
///     takes the rest; its column holds [`stillwater_page`]. At 23 the
///     title's three lines are 154.56, so the header is 286.56 and the page
///     557.44, and the column's 641.7 scrolls 84.26; at 34 the header is
///     337.6, the page 506.4, and the column's 882.6 scrolls 376.2, its
///     footer, 276.18 high, starting below the fold. A scroll's range is
///     what its content box holds past its own height.
#[test]
fn stillwater_s_paywall_scrolls_at_a_large_text_size_and_a_tap_on_restore_reaches_it() {
    for (size, footer_below_the_fold) in [(23.0_f32, false), (34.0, true)] {
        let rem = size;
        let mut played = Played::stillwater(false, text_size(f64::from(size)));
        let (header, page) = stillwater_split(&played, rem);
        if size == 23.0 {
            assert!(near(header[3], 286.56) && near(played.scrolled("header").end, 0.0), "23: the header is {} tall and has nothing to scroll", header[3]);
        }
        let column = stillwater_page(rem);
        let before = played.scrolled("page");
        assert!(column > page[3] && before.end < 0.0, "{size}: the column holds {column}, more than the page's {}: {before:?}", page[3]);
        let (footer_height, footer) = (stillwater_footer(rem), played.world("footer"));
        assert!(near(footer[1], page[1] + column - 34.0 - footer_height) && near(footer[3], footer_height), "{size}: the footer ends on the bottom padding: {footer:?}");
        if footer_below_the_fold {
            assert!(footer[1] >= SCREEN.1, "{size}: the footer starts below the fold: {footer:?}");
        }
        let (restore, title) = (played.world("restore"), played.world("title"));

        played.drag_up((SCREEN.0 / 2.0, 700.0), before.content);
        let after = played.scrolled("page");
        assert!(near(after.offset, after.end), "{size}: at rest at its end: {after:?}");
        let footer = played.world("footer");
        assert!(near(footer[1] + footer[3], SCREEN.1 - 34.0) && inside(footer, page), "{size}: the footer is in view on the bottom padding: {footer:?}");
        let moved = played.world("restore");
        assert!(inside(moved, page) && near(moved[1], restore[1] + after.end), "{size}: restore moved up by the range into view: {restore:?} then {moved:?}");
        assert!(same(played.world("title"), title), "{size}: the title does not move with the page");

        let calls = played.machine.borrow().calls.len();
        played.tap("restore");
        assert_eq!(played.machine.borrow().calls[calls..], ["restore"], "{size}: the tap reached `restore`");
        assert!(near(played.scrolled("page").offset, after.offset), "{size}: a tap moves nothing");

        played.drag_up((SCREEN.0 / 2.0, page[1] + 20.0), after.end - THRESHOLD);
        assert!(near(played.scrolled("page").offset, 0.0), "{size}: a drag down brings the page back to its top: {:?}", played.scrolled("page"));
        assert!(same(played.world("title"), title), "{size}: and the title is still where it was");
    }
}

/// A page step down a region `height` tall, as a screen reader's scroll
/// gesture asks for one: the height less 48, but at least half the height
/// and at least 1.
fn page_step(height: f32) -> f32 {
    (height - 48.0).max(height / 2.0).max(1.0)
}

/// 18. A screen reader on Stillwater's paywall at 34: "Restore purchases"
///     is in the capture's tree below the fold, clipped away, so a tap on
///     it is refused, as today. A reveal moves the page's scroll by the
///     smallest move that shows it: its bottom onto the bottom of the
///     page's region. Once that comes to rest, a new capture puts its box
///     inside the region, and a tap on it makes one `restore` call.
///
///     Oracle: test 17: at 34 the page is the screen under the header, from
///     337.6 down, and the footer starts below the fold. CSS
///     `scrollIntoView` with `block: nearest`, the engine's focus reveal: a
///     box below the scrollport scrolls by how far its bottom is past the
///     scrollport's bottom. The program's own action: `restore_purchases`
///     sends `restore`.
#[test]
fn a_reveal_brings_stillwater_s_restore_into_view_for_a_screen_reader_s_tap() {
    let mut played = Played::stillwater(true, text_size(34.0));
    let (_, region) = played.region("page");
    let page = played.world("page");
    assert!(near(region.bounds.min_y, page[1]) && near(page[1], HEADER_MOST) && near(region.bounds.max_y, SCREEN.1), "the page's region is the page's box, under the header: {region:?}");
    let range = -played.scrolled("page").end;
    assert!(region.scroll_y == 0.0 && near(region.range_y, range) && range > 0.0, "at the top, with the page's range: {region:?}, {range}");
    let restore = played.button("Restore purchases");
    assert!(restore.min_y >= SCREEN.1, "below the fold: {restore:?}");
    assert!(played.actionable(restore.id).is_none(), "clipped away, it may not be acted on");
    assert!(!played.semantic_tap(restore.id), "and a tap on it is refused");
    assert!(!played.machine.borrow().calls.iter().any(|call| call == "restore"), "no `restore` call");

    let bottom = played.world("restore");
    let past = bottom[1] + bottom[3] - region.bounds.max_y;
    assert!(played.reveal(restore.id), "the reveal moves the page");
    played.step(FRAME, vec![]);
    let (_, going) = played.region("page");
    assert!(near(going.scroll_y, past), "the next capture reads where it is going, the smallest move: {past}, {going:?}");
    let frames = played.come_to_rest("page");
    eprintln!("test 18: at 34 the range is {range}, the reveal moves {} of it, at rest after {frames} frames", going.scroll_y);

    let restore = played.button("Restore purchases");
    let (_, region) = played.region("page");
    assert!(restore.min_y >= region.bounds.min_y - 0.5 && restore.max_y <= region.bounds.max_y + 0.5, "the new capture puts it inside the region: {restore:?}, {region:?}");
    assert!(near(restore.max_y, region.bounds.max_y), "its bottom on the region's: {restore:?}");
    assert!(played.semantic_tap(restore.id), "now it takes a tap");
    // The asks of the product reads are no send of the paywall's.
    let sends: Vec<String> = played.machine.borrow().calls.iter().filter(|call| *call != "product").cloned().collect();
    assert_eq!(sends, ["restore"], "one `restore` call");
}

/// 19. The page's scroll region at 34 and at 53, the largest text sizes:
///     at the top its scroll is 0 and its range the page's. A move down by
///     a page step goes that far, or to the end where less is left; each
///     next capture reads the position, and position plus what remains is
///     the range. At the end a further move moves nothing.
///
///     Oracle: a scroll region's content moves by the delta, clamped to its
///     range; a page step is `max(h - 48, h / 2, 1)`, here 458.4 for the
///     page's 506.4 under a header at its most. At 34 the range, 376.2, is
///     under one step, so the first move goes to the end; at 53 it is more:
///     the column holds 1298.7, so the range is 792.3.
#[test]
fn a_region_moves_by_a_page_step_and_stops_at_its_end() {
    for size in [34.0_f32, 53.0] {
        let mut played = Played::stillwater(true, text_size(f64::from(size)));
        let (index, region) = played.region("page");
        let range = -played.scrolled("page").end;
        assert!(region.scroll_y == 0.0 && near(region.range_y, range), "{size}: at the top, with the page's range {range}: {region:?}");
        let step = page_step(region.bounds.max_y - region.bounds.min_y);
        assert!(near(step, 458.4), "{size}: {step}");
        let mut at = 0.0;
        let mut moves = 0;
        loop {
            let moved = played.scroll_region_by(index, 0.0, -step);
            played.step(FRAME, vec![]);
            let (_, now) = played.region("page");
            if !moved {
                assert!(near(now.scroll_y, at) && near(at, range), "{size}: at the end a move moves nothing: {now:?}");
                break;
            }
            moves += 1;
            let expected = (at + step).min(range);
            assert!(near(now.scroll_y, expected) && near(now.range_y, range), "{size}: move {moves} goes {step} or to the end: {now:?}");
            assert!(near(now.scroll_y + (range - now.scroll_y), now.range_y), "{size}: position plus what remains is the range");
            played.come_to_rest("page");
            assert!(near(played.scrolled("page").offset, -expected), "{size}: drawn there at rest: {:?}", played.scrolled("page"));
            at = expected;
            assert!(moves <= 3, "{size}: no more than the range's steps");
        }
        let steps = (range / step).ceil();
        assert!(near(moves as f32, steps), "{size}: {moves} moves for a range of {range}");
        eprintln!("test 19: at {size} the range is {range}, {moves} moves of a {step} step");
    }
}

/// 20. At the default text size the page has nothing to scroll: a reveal
///     of either footer button moves nothing, and a move of the region by a
///     page step either way moves nothing.
///
///     Oracle: test 16: the range is 0 and the footer is on the screen.
#[test]
fn with_nothing_to_scroll_a_reveal_and_a_region_move_move_nothing() {
    let mut played = Played::stillwater(true, Environment::default());
    let (index, region) = played.region("page");
    assert!(region.scroll_y == 0.0 && region.range_y == 0.0, "nothing to scroll: {region:?}");
    for label in ["Restore purchases", "Not now"] {
        let node = played.button(label);
        assert!(played.actionable(node.id).is_some(), "{label}: in view");
        assert!(!played.reveal(node.id), "{label}: a reveal moves nothing");
    }
    let step = page_step(region.bounds.max_y - region.bounds.min_y);
    assert!(!played.scroll_region_by(index, 0.0, -step), "down moves nothing");
    assert!(!played.scroll_region_by(index, 0.0, step), "up moves nothing");
    played.step(FRAME, vec![]);
    assert_eq!(played.region("page").1.scroll_y, 0.0);
    assert_eq!(played.scrolled("page").offset, 0.0);
}

/// 21. At 53, the largest text size, on an iPhone 16e's 390 by 844: the
///     title wraps to six lines, so the header holds more than the screen.
///     Its `max-height` keeps it to 40% and the page keeps at least the
///     other 60%. A drag on the header to its end brings the title's last
///     line, its bottom edge, inside the header's box, and the page does
///     not move; a drag down brings the header back to its top.
///
///     Oracle: CSS: the header holds 64 + 40 + 28 + 6 × 118.72 = 844.32;
///     `max-height=40%` of the column's 844 is 337.6, so it scrolls the
///     other 506.72; the page's `flex=1` takes 844 - 337.6 = 506.4.
#[test]
fn at_the_largest_text_size_the_header_keeps_to_its_most_and_scrolls_its_title() {
    let mut played = Played::stillwater(false, text_size(53.0));
    let title = stillwater_title(&played, 53.0);
    assert!(near(title, 6.0 * 2.24 * 53.0), "six lines: {title}");
    let (header, page) = stillwater_split(&played, 53.0);
    let heading = played.scrolled("header");
    assert!(
        near(header[3], 337.6) && page[3] >= 0.6 * SCREEN.1 - 0.5,
        "at 53 the header holds {}, is {} tall and scrolls {}; the page is {} tall, {}% of the screen",
        heading.content,
        header[3],
        -heading.end,
        page[3],
        100.0 * page[3] / SCREEN.1
    );
    let start = played.world("title");
    assert!(start[1] + start[3] > header[1] + header[3], "the title's last line starts below the header: it ends at {}, the header at {}", start[1] + start[3], header[1] + header[3]);
    let offset = played.scrolled("page").offset;

    played.drag_up((SCREEN.0 / 2.0, header[1] + header[3] / 2.0), -heading.end + 40.0);
    let end = played.scrolled("header");
    assert!(near(end.offset, end.end), "the header at rest at its end: {end:?}");
    let moved = played.world("title");
    let bottom = moved[1] + moved[3];
    assert!(bottom >= header[1] && bottom <= header[1] + header[3] + 0.5, "the title's bottom edge, {bottom}, is inside the header's box, {header:?}");
    assert!(near(played.scrolled("page").offset, offset), "the page does not move: {:?}", played.scrolled("page"));

    played.drag_up((SCREEN.0 / 2.0, header[1] + 40.0), end.end - 40.0);
    assert!(near(played.scrolled("header").offset, 0.0), "a drag down brings the header back to its top: {:?}", played.scrolled("header"));
    assert!(same(played.world("title"), start), "with the title where it started");
}

/// 22. A screen reader at 53. A reveal of the title's node, as the SDK
///     makes it, moves the header and leaves the title's top edge on the
///     header's top edge: the title is taller than the header, so a reveal
///     cannot show it whole. Moves of the header's region by a page step
///     then reach its last line, which ends inside the header's box. With
///     the page moved to its end, a reveal of the first plan's card moves
///     the page back until the card's top edge is on the page's top edge,
///     the card whole inside the page's box.
///
///     Oracle: CSS `scrollIntoView` with `block: nearest`, the engine's
///     focus reveal: a box taller than the scrollport whose bottom is past
///     the scrollport's bottom aligns its top with the scrollport's top; a
///     box above the scrollport and shorter than it aligns its top with the
///     scrollport's top. Test 21: the header is 337.6 over a title 712.32
///     tall that starts 132 down; a page step of the header is 289.6. The
///     card is 4.24rem, 224.72, in a page 506.4 tall.
#[test]
fn a_screen_reader_reaches_the_whole_title_and_the_first_plan_at_the_largest_text_size() {
    let mut played = Played::stillwater(true, text_size(53.0));
    let (header, page) = stillwater_split(&played, 53.0);
    let headline = played.text("title");
    let title = played.node(TEXT, |label| label == headline);
    assert!(title.max_y - title.min_y > header[3], "the title is taller than the header: {title:?}, {header:?}");

    assert!(played.reveal(title.id), "the reveal moves the header");
    let frames = played.come_to_rest("header");
    let shown = played.node(TEXT, |label| label == headline);
    eprintln!("test 22: the title's reveal, at rest after {frames} frames: {shown:?}, the header {:?}", played.scrolled("header"));
    assert!(near(shown.min_y, header[1]) && shown.max_y > header[1] + header[3], "its top edge on the header's, its last line still below: {shown:?}");

    let (index, region) = played.region("header");
    let step = page_step(region.bounds.max_y - region.bounds.min_y);
    let mut moves = 0;
    while played.scroll_region_by(index, 0.0, -step) {
        played.come_to_rest("header");
        moves += 1;
        assert!(moves <= 3, "no more than the header's steps");
    }
    let last = played.node(TEXT, |label| label == headline);
    eprintln!("test 22: {moves} moves of a {step} step after the reveal: {last:?}, the header {:?}", played.scrolled("header"));
    assert!(last.max_y >= header[1] - 0.5 && last.max_y <= header[1] + header[3] + 0.5, "the title's last line ends inside the header's box: {last:?}, {header:?}");

    let (index, _) = played.region("page");
    let range = -played.scrolled("page").end;
    assert!(played.scroll_region_by(index, 0.0, -range), "the page moves to its end");
    played.come_to_rest("page");
    let card = played.node(RADIO, |label| label.starts_with("Yearly"));
    assert!(card.max_y <= page[1] + 0.5, "the first plan is above the page's box: {card:?}, {page:?}");
    assert!(played.reveal(card.id), "the reveal moves the page");
    let frames = played.come_to_rest("page");
    let card = played.node(RADIO, |label| label.starts_with("Yearly"));
    eprintln!("test 22: the first plan's reveal, at rest after {frames} frames: {card:?}, the page {:?}", played.scrolled("page"));
    assert!(near(card.min_y, page[1]) && card.max_y <= page[1] + page[3] + 0.5, "the card whole inside the page's box, its top on the page's: {card:?}, {page:?}");
}

/// Each fill and clip a recorded draw makes, where it lands on the page:
/// its kind, its bounds through the transforms around it, and its paint.
fn placed(lines: &[String]) -> Vec<String> {
    let mut frames: Vec<[f32; 6]> = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
    let mut placed = Vec::new();
    for line in lines {
        if line == "save" {
            frames.push(*frames.last().expect("a frame"));
        } else if line == "restore" {
            frames.pop();
        } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
            let given = numbers(matrix);
            let top = frames.last_mut().expect("a frame");
            *top = multiplied(*top, [given[0], given[1], given[2], given[3], given[4], given[5]]);
        } else if let Some(path) = line.strip_prefix("clipPath path=") {
            placed.push(format!("clip {:.2?}", mapped(*frames.last().expect("a frame"), path)));
        } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
            let (path, paint) = drawn.split_once(" paint=").expect("a paint");
            placed.push(format!("fill {:.2?} {paint}", mapped(*frames.last().expect("a frame"), path)));
        }
    }
    placed
}

/// The numbers written in `text`, in order.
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
    let Some(points) = path.split("points=[").nth(1).and_then(|rest| rest.split(']').next()) else {
        return [0.0, 0.0, -1.0, -1.0];
    };
    let numbers = numbers(points);
    let [a, b, c, d, x, y] = matrix;
    let mut left = f32::MAX;
    let mut top = f32::MAX;
    let mut right = f32::MIN;
    let mut bottom = f32::MIN;
    for pair in numbers.chunks_exact(2) {
        let (px, py) = (a * pair[0] + c * pair[1] + x, b * pair[0] + d * pair[1] + y);
        (left, top, right, bottom) = (left.min(px), top.min(py), right.max(px), bottom.max(py));
    }
    [left, top, right - left, bottom - top]
}

#[test]
fn snapped_carousel_bidirectional_sync_has_zero_feedback_loops() {
    let page_pr = "\
component Page
  state page = 0
  state change_calls = 0

  action set_page(next: number)
    page = next
    change_calls = change_calls + 1

  action jump_to_two
    page = 2

  view
    column height=\"100%\"
      scroll id=\"pages\" axis=\"x\" snap=\"page\" index=page change=set_page height=300
        row height=\"100%\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Slide 0\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Slide 1\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Slide 2\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Slide 3\"
      text `page=${page} calls=${change_calls}` id=\"status\"
      button id=\"jump2\" height=44 press=jump_to_two
        text \"Jump 2\"
";
    let mut played = Played::page(page_pr);
    let sid = played.scroll_for_viewport("pages").expect("pages scroll");
    assert_eq!(played.text("status"), "page=0 calls=0");
    assert!(played.player.scene.scrolls.scroll(sid).unwrap().offset_x.abs() < 0.5);

    // 1. Tap button updating `index=2` -> scroll animates smoothly to 780 with ZERO feedback call to `change=`!
    let tap_out = played.tap_in(played.world("jump2"));
    assert!(tap_out.scroll_snaps.is_empty(), "button jump must not emit snap report");
    let anim_step = played.step(FRAME * 3.0, vec![]);
    assert!(anim_step.owes_time, "programmatic index=2 must animate smoothly");
    let mid_x = played.player.scene.scrolls.scroll(sid).unwrap().offset_x;
    assert!(mid_x > 5.0 && mid_x < 775.0, "expected mid-animation x offset, got {mid_x}");
    played.settle();
    let after_jump_x = played.player.scene.scrolls.scroll(sid).unwrap().offset_x;
    assert!((after_jump_x - 780.0).abs() < 0.5, "expected page 2 at x=780, got {after_jump_x}");
    assert_eq!(
        played.text("status"),
        "page=2 calls=0",
        "programmatic index= write must NEVER echo a spurious change() feedback loop"
    );

    // 2. Drag right from page 2 to page 1 -> fires `change(1)` ONCE, echoes `index=1` cleanly without re-triggering!
    let center = played.middle("pages");
    played.drag((center.0 - 120.0, center.1), (center.0 + 130.0, center.1), 12, 10);
    played.settle();
    let after_drag_x = played.player.scene.scrolls.scroll(sid).unwrap().offset_x;
    assert!((after_drag_x - 390.0).abs() < 0.5, "expected page 1 at x=390, got {after_drag_x}");
    assert_eq!(
        played.text("status"),
        "page=1 calls=1",
        "dragging to page 1 must fire change(1) exactly once with zero echo loop"
    );

    // 3. Small drag (< 0.5*W, slow) springs back to page 1 with ZERO additional change() call!
    played.drag((center.0, center.1), (center.0 - 80.0, center.1), 16, 12);
    played.settle();
    assert!((played.player.scene.scrolls.scroll(sid).unwrap().offset_x - 390.0).abs() < 0.5);
    assert_eq!(played.text("status"), "page=1 calls=1");

    // 4. Fast flick left from page 1 -> caps at +1 page (page 2), fires change(2) once!
    played.drag((center.0 + 100.0, center.1), (center.0 - 100.0, center.1), 4, 0);
    played.settle();
    assert!((played.player.scene.scrolls.scroll(sid).unwrap().offset_x - 780.0).abs() < 0.5);
    assert_eq!(played.text("status"), "page=2 calls=2");
}

#[test]
fn snapped_date_wheel_item_center_flick_updates_primer_state() {
    let page_pr = "\
component Page
  state month = 0
  state picks = 0

  action set_month(next: number)
    month = next
    picks = picks + 1

  view
    column height=\"100%\"
      scroll id=\"wheel\" axis=\"y\" snap=\"item\" snap-align=\"center\" index=month change=set_month height=166
        column padding=\"67 0\"
          box height=32
            text \"0\"
          box height=32
            text \"1\"
          box height=32
            text \"2\"
          box height=32
            text \"3\"
          box height=32
            text \"4\"
          box height=32
            text \"5\"
          box height=32
            text \"6\"
          box height=32
            text \"7\"
          box height=32
            text \"8\"
          box height=32
            text \"9\"
          box height=32
            text \"10\"
          box height=32
            text \"11\"
          box height=32
            text \"12\"
          box height=32
            text \"13\"
          box height=32
            text \"14\"
          box height=32
            text \"15\"
          box height=32
            text \"16\"
          box height=32
            text \"17\"
          box height=32
            text \"18\"
          box height=32
            text \"19\"
      text `month=${month} picks=${picks}` id=\"picked\"
";
    let mut played = Played::page(page_pr);
    let sid = played.scroll_for_viewport("wheel").expect("wheel scroll");
    assert_eq!(played.text("picked"), "month=0 picks=0");

    // Fast upward flick across the wheel -> coasts across multiple items and lands dead-on an exact item center!
    let center = played.middle("wheel");
    played.drag((center.0, center.1 + 55.0), (center.0, center.1 - 55.0), 4, 0);
    played.settle();

    let landed_y = played.player.scene.scrolls.scroll(sid).unwrap().offset_y;
    let status = played.text("picked");
    let month: u32 = status
        .strip_prefix("month=")
        .and_then(|rest| rest.split(' ').next())
        .and_then(|n| n.parse().ok())
        .unwrap_or_else(|| panic!("unexpected status: {status}"));
    assert!(
        (4..=19).contains(&month),
        "expected brisk wheel flick to spin across multiple items, got month={month} (status={status})"
    );
    assert!(
        status.ends_with("picks=1"),
        "expected exactly one change() call with zero echo loop, got {status}"
    );
    let expected_y = (month as f32) * 32.0;
    assert!(
        (landed_y - expected_y).abs() < 0.5,
        "expected exact centered stop at y={expected_y} for month={month}, got {landed_y}"
    );
}

#[test]
fn programmatic_scroll_to_animates_non_snapped_list() {
    let page_pr = "\
component Page
  state jump_y = 0

  action jump_z
    jump_y = 320

  view
    column height=\"100%\"
      button id=\"btn_z\" height=44 press=jump_z
        text \"Z\"
      scroll id=\"countries\" height=200 scroll-to=jump_y
        column
          box height=800
            text \"Countries\"
";
    let mut played = Played::page(page_pr);
    let sid = played.scroll_for_viewport("countries").expect("countries scroll");
    assert!(played.player.scene.scrolls.scroll(sid).unwrap().offset_y.abs() < 0.5);

    played.tap_in(played.world("btn_z"));
    let anim = played.step(FRAME * 3.0, vec![]);
    assert!(anim.owes_time, "scroll-to must animate smoothly");
    played.settle();
    let landed_y = played.player.scene.scrolls.scroll(sid).unwrap().offset_y;
    assert!(
        (landed_y - 320.0).abs() < 0.5,
        "expected scroll-to to settle at y=320, got {landed_y}"
    );
}

#[test]
fn snapped_scroll_rejected_change_springs_back_to_authoritative_index() {
    let page_pr = "\
component Page
  state page = 0
  state attempts = 0
  state allowed = false

  action try_page(next: number)
    attempts = attempts + 1
    if allowed
      page = next

  action unlock
    allowed = true

  view
    column height=\"100%\"
      scroll id=\"pages\" axis=\"x\" snap=\"page\" index=page change=try_page height=300
        row height=\"100%\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Locked 0\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Locked 1\"
          box width=390 height=\"100%\" flex-shrink=0
            text \"Locked 2\"
      text `page=${page} attempts=${attempts}` id=\"status\"
      button id=\"unlock\" height=44 press=unlock
        text \"Unlock\"
";
    let mut played = Played::page(page_pr);
    let sid = played.scroll_for_viewport("pages").expect("pages scroll");
    let center = played.middle("pages");

    // Swipe left while locked -> `try_page(1)` runs but keeps `page = 0`.
    // Controlled write-back MUST spring the scroller cleanly back to x=0!
    played.drag((center.0 + 130.0, center.1), (center.0 - 130.0, center.1), 10, 8);
    played.settle();
    let after_reject_x = played.player.scene.scrolls.scroll(sid).unwrap().offset_x;
    assert!(
        after_reject_x.abs() < 0.5,
        "rejected swipe must spring back to authoritative page 0 (x=0), got {after_reject_x}"
    );
    assert_eq!(played.text("status"), "page=0 attempts=1");

    // Unlock and swipe again -> now commits cleanly to page 1 (x=390).
    played.tap_in(played.world("unlock"));
    played.drag((center.0 + 130.0, center.1), (center.0 - 130.0, center.1), 10, 8);
    played.settle();
    let after_accept_x = played.player.scene.scrolls.scroll(sid).unwrap().offset_x;
    assert!(
        (after_accept_x - 390.0).abs() < 0.5,
        "unlocked swipe must advance to page 1 (x=390), got {after_accept_x}"
    );
    assert_eq!(played.text("status"), "page=1 attempts=2");
}
