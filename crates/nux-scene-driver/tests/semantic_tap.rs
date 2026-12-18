//! A pressed element offers its tap to a screen reader, from Nux alone:
//! the compiler writes one listener on each pressed box that a screen
//! reader reads, which hears both a click and the screen reader's tap on
//! the semantic record under the box. The engine's reader loads it, a
//! page player steps it, and a host driver carries the machine's writes
//! and the engine's reports through `nux-scene-driver`, as `scroll.rs`
//! and `rows.rs` do.
//!
//! A screen reader is asked what a node offers, and taps it, as the
//! capture does (`nux-capi`'s `nux_semantic_snapshot` and
//! `nux_player_queue_semantic_action`): a node offers an action only when
//! it may be acted on (attached, shown, and not wholly clipped away), and
//! its semantic record supports it; a tap on a node that does not offer one
//! is refused.
//!
//! Oracle: the programs' own actions and texts: a tap reaches the button's
//! action once, with its item, whichever way it comes; a button offers a
//! tap and nothing else (it has no value to increase or decrease); a
//! disabled button and a button a screen reader cannot see take no tap.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used, clippy::arithmetic_side_effects, clippy::float_cmp)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Known, KnownFact, KnownItem, Moment,
    Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ComponentId, On, Plan, SceneNames, Value};
use nux_scene_driver::{Operation, PressReport, PressTarget, surface_operations, surface_press_heard};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EnginePointerEvent, EnginePressKind,
    EngineStepInput, EngineStepOutput, EngineWriter, ObjectRef,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const FRAME: f32 = 1.0 / 60.0;
/// A semantic action: a tap.
const TAP: u8 = 0;
/// A semantic record's role: a button.
const BUTTON: u32 = 1;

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

/// A button that runs `press`, named by its text.
const CHOICE: &str = "\
component Choice
  props
    name: string
    press: action

  view
    button press=press height=44 id=\"choice\"
      text name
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
}

impl Machine {
    /// The record started by the entry on the event `entry`, and the
    /// writes that present its component.
    fn start(plan: Plan, entry: &str) -> Machine {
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
        let trigger = Trigger::Event { name: entry.to_owned(), fields: Vec::new() };
        let begun = begin(&plan, &Counts::new(&plan), &known, &Held::default(), at, &trigger, Side::Client, Moment(0), RecordId(1), None).expect("the record starts");
        let view = View { environment: Environment::default(), ..View::default() };
        let mut machine = Machine { plan, record: Some(begun.record), view, pending: Vec::new(), heard: 0 };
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
            if let Effect::Scene { writes, .. } = effect {
                self.pending.extend(surface_operations(writes).map_err(|why| format!("{why:?}"))?);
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

#[derive(Clone, Debug)]
struct SemanticRow {
    id: u32,
    role: u32,
    label: String,
    min_x: f32,
    min_y: f32,
    max_x: f32,
    max_y: f32,
    actions: u32,
}

#[derive(Clone, Copy)]
enum PointerKind {
    Down,
    Move,
    Up,
}

/// The page played on `nux-engine`.
struct Played {
    _file: EngineFile,
    player: EnginePlayer,
    _names: SceneNames,
    machine: Rc<RefCell<Machine>>,
    /// The host's clock: each step's time, and each pointer's.
    clock: f32,
    _factory: PersistentFactory<RecordingFactory>,
}

impl Played {
    /// `page.pr` shown by [`ROOT`], beside `files`, on `nux-engine`.
    fn page(page: &str, files: &[(&'static str, &'static str)]) -> Played {
        let mut all: Vec<(&str, &str)> = vec![("main.pr", ROOT), ("page.pr", page)];
        all.extend_from_slice(files);
        let (plan, names, scene): (Plan, SceneNames, Scene) =
            compile_with_scene(&all, "main", &Header { app: "app", experience: "tap", version: 1 })
                .unwrap_or_else(|refused| panic!("{}", refused.text(&all)));
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(390.0, 844.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let machine = Rc::new(RefCell::new(Machine::start(plan, "opened")));
        player.set_driver(Some(Box::new(Driving(machine.clone()))));
        let mut played = Played {
            _file: file,
            player,
            _names: names,
            machine,
            clock: 0.0,
            _factory: factory,
        };
        played.step(0.0, vec![]);
        played.settle();
        played
    }

    fn step(&mut self, elapsed_seconds: f32, pointers: Vec<EnginePointerEvent>) -> EngineStepOutput {
        self.clock += elapsed_seconds;
        let output = self
            .player
            .step(&EngineStepInput { dt: elapsed_seconds, pointer_events: pointers, ..EngineStepInput::default() })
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
        if delivered {
            self.player
                .step(&EngineStepInput::default())
                .expect("settle after press");
        }
        output
    }

    /// Frames until the player says it is settled.
    fn settle(&mut self) {
        for _ in 0..60 {
            if self.step(FRAME, vec![]).settled {
                return;
            }
        }
        panic!("the player never settled");
    }

    /// One frame holding one pointer, at the host's time.
    fn pointer(&mut self, kind: PointerKind, (x, y): (f32, f32)) {
        let ev = match kind {
            PointerKind::Down => EnginePointerEvent::Down { x, y, pointer_id: 0 },
            PointerKind::Move => EnginePointerEvent::Move { x, y, dt: FRAME, pointer_id: 0 },
            PointerKind::Up => EnginePointerEvent::Up { x, y, pointer_id: 0 },
        };
        self.step(FRAME, vec![ev]);
    }

    /// A slow drag up by `by` points from `from`, held still for a fifth
    /// of a second before the release, then settled.
    fn drag_up(&mut self, from: (f32, f32), by: f32) {
        let moves = ((by / 8.0).ceil() as usize).max(4);
        self.pointer(PointerKind::Down, from);
        for n in 1..=moves {
            self.pointer(PointerKind::Move, (from.0, from.1 - by * n as f32 / moves as f32));
        }
        for _ in 0..12 {
            self.pointer(PointerKind::Move, (from.0, from.1 - by));
        }
        self.pointer(PointerKind::Up, (from.0, from.1 - by));
        self.settle();
    }

    /// A press and release at `(x, y)` in one frame, then settled.
    fn tap_at(&mut self, (x, y): (f32, f32)) {
        let pointers = vec![
            EnginePointerEvent::Down { x, y, pointer_id: 0 },
            EnginePointerEvent::Up { x, y, pointer_id: 0 },
        ];
        self.step(FRAME, pointers);
        self.settle();
    }

    /// Left, top, width and height of the page's element `id`, where it is
    /// drawn now.
    fn world(&self, id: &str) -> [f32; 4] {
        common::bounds_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live layout box `{id}`"))
    }

    /// The text the run of the page's element `id` holds.
    fn text(&self, id: &str) -> String {
        let slot = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live text `{id}`"));
        self.player.scene.collect_subtree_text(slot).concat()
    }

    /// How many reports the machine has heard.
    fn heard(&self) -> usize {
        self.machine.borrow().heard
    }

    /// The nodes a screen reader is told of now.
    fn nodes(&self) -> Vec<SemanticRow> {
        self.player
            .semantic_snapshot()
            .into_iter()
            .map(|n| SemanticRow {
                id: n.semantic_id,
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

    /// The one button node a screen reader reads as `label`.
    fn button(&self, label: &str) -> SemanticRow {
        let nodes = self.nodes();
        let found: Vec<&SemanticRow> =
            nodes.iter().filter(|node| node.role == BUTTON && node.label == label).collect();
        let [one] = found[..] else {
            let all: Vec<(u32, &str)> = nodes.iter().map(|node| (node.role, node.label.as_str())).collect();
            panic!("one button read as {label:?}, found {}: {all:?}", found.len())
        };
        one.clone()
    }

    /// Each action the node `id` offers a screen reader: 0 a tap, 1 an
    /// increase, 2 a decrease.
    fn offers(&self, id: u32) -> Vec<u8> {
        let Some(node) = self.nodes().into_iter().find(|n| n.id == id) else {
            return Vec::new();
        };
        (0..3u8).filter(|action| (node.actions & (1u32 << action)) != 0).collect()
    }

    /// A screen reader's tap on the node `id`, queued and then stepped and settled.
    fn semantic_tap(&mut self, id: u32) -> bool {
        let queued = self.player.scene.queue_semantic_action(id, u32::from(TAP)) == Some(true);
        if queued {
            self.step(FRAME, vec![]);
            self.settle();
        }
        queued
    }
}

/// The middle of a node's box.
fn middle(node: &SemanticRow) -> (f32, f32) {
    ((node.min_x + node.max_x) / 2.0, (node.min_y + node.max_y) / 2.0)
}

/// A counter: a button that adds one, and the count.
const COUNTER: &str = "\
component Page
  state count = 0

  action add
    count = count + 1

  view
    column height=\"100%\" id=\"frame\"
      button press=add height=44 id=\"add\"
        text \"Add\"
      text `${count}` id=\"count\"
";

/// 1. One listener hears both a click and a screen reader's tap: a
///    pointer tap on the button reaches its action once, and a screen
///    reader's tap on its node reaches the same action once more.
#[test]
fn one_listener_hears_a_click_and_a_screen_reader_s_tap() {
    let mut played = Played::page(COUNTER, &[]);
    assert_eq!(played.text("count"), "0");
    let [left, top, width, height] = played.world("add");
    played.tap_at((left + width / 2.0, top + height / 2.0));
    assert_eq!((played.text("count"), played.heard()), ("1".to_owned(), 1), "a pointer tap reaches `add` once");

    let add = played.button("Add");
    assert!(played.semantic_tap(add.id), "the button's node takes a tap");
    assert_eq!((played.text("count"), played.heard()), ("2".to_owned(), 2), "a screen reader's tap reaches `add` once");

    // And a pointer tap after it still reaches it once.
    played.tap_at((left + width / 2.0, top + height / 2.0));
    assert_eq!((played.text("count"), played.heard()), ("3".to_owned(), 3));
}

/// 2. A button's node offers a tap and nothing else: a button has no
///    value to increase or decrease.
#[test]
fn a_button_offers_a_tap_and_nothing_else() {
    let played = Played::page(COUNTER, &[]);
    let add = played.button("Add");
    assert_eq!(played.offers(add.id), vec![TAP]);
}

/// A page that picks a name: three from a `for`, each a used component's
/// button, and one more used on its own.
const PICKER: &str = "\
use Choice from \"choice\"

component Page
  state chosen = \"none\"
  state count = 0

  derive names = [\"Yearly\", \"Monthly\", \"Weekly\"]

  action choose(name: string)
    chosen = name
    count = count + 1

  view
    column height=\"100%\" id=\"frame\"
      text chosen id=\"chosen\"
      text `${count}` id=\"count\"
      column id=\"names\"
        for name in names key=name
          Choice(name=name, press=choose(name))
      Choice(name=\"Lifetime\", press=choose(\"Lifetime\")) id=\"lone\"
";

/// 3. A button in a `for` row and in a used component offers a tap and
///    nothing else; a screen reader's tap reaches the action with the
///    row's item once, as a pointer tap on another row does, and on the
///    used component's button with its own.
#[test]
fn a_button_in_a_row_and_in_a_used_component_takes_a_screen_reader_s_tap() {
    let mut played = Played::page(PICKER, &[("choice.pr", CHOICE)]);
    assert_eq!(played.text("chosen"), "none");
    for name in ["Yearly", "Monthly", "Weekly", "Lifetime"] {
        let node = played.button(name);
        assert_eq!(played.offers(node.id), vec![TAP], "{name}");
    }

    let monthly = played.button("Monthly");
    assert!(played.semantic_tap(monthly.id));
    assert_eq!((played.text("chosen"), played.text("count"), played.heard()), ("Monthly".to_owned(), "1".to_owned(), 1), "the row's item, once");

    let weekly = played.button("Weekly");
    played.tap_at(middle(&weekly));
    assert_eq!((played.text("chosen"), played.text("count"), played.heard()), ("Weekly".to_owned(), "2".to_owned(), 2), "a pointer tap on a row, once");

    let lifetime = played.button("Lifetime");
    assert!(played.semantic_tap(lifetime.id));
    assert_eq!((played.text("chosen"), played.text("count"), played.heard()), ("Lifetime".to_owned(), "3".to_owned(), 3), "the used component's own, once");

    played.tap_at(middle(&played.button("Yearly")));
    assert_eq!((played.text("chosen"), played.text("count"), played.heard()), ("Yearly".to_owned(), "4".to_owned(), 4));
}

/// Two disabled buttons: one always, and one once it has been pressed.
const DISABLED: &str = "\
component Page
  state count = 0

  action add
    count = count + 1

  view
    column height=\"100%\" id=\"frame\"
      button press=add disabled=true height=44 id=\"fixed\"
        text \"Fixed\"
      button press=add disabled=(count > 0) height=44 id=\"worked\"
        text \"Worked\"
      text `${count}` id=\"count\"
";

/// 4. A disabled button offers no tap, and a screen reader's tap on it is
///    refused: whether `disabled=` is written out or worked out by the
///    machine.
#[test]
fn a_disabled_button_offers_no_tap() {
    let mut played = Played::page(DISABLED, &[]);
    let fixed = played.button("Fixed");
    let worked = played.button("Worked");
    eprintln!("test 4, the engine offers: `disabled=true` {:?}; `disabled=(count > 0)` at 0 {:?}", played.offers(fixed.id), played.offers(worked.id));
    assert_eq!(played.offers(fixed.id), Vec::<u8>::new(), "`disabled=true` offers nothing");
    assert!(!played.semantic_tap(fixed.id), "and its tap is refused");
    assert_eq!((played.text("count"), played.heard()), ("0".to_owned(), 0));

    assert_eq!(played.offers(worked.id), vec![TAP], "enabled while the count is 0");
    assert!(played.semantic_tap(worked.id));
    assert_eq!((played.text("count"), played.heard()), ("1".to_owned(), 1));
    let worked = played.button("Worked");
    eprintln!("test 4, the engine offers: `disabled=(count > 0)` at 1 {:?}", played.offers(worked.id));
    assert_eq!(played.offers(worked.id), Vec::<u8>::new(), "disabled once the count is 1");
    assert!(!played.semantic_tap(worked.id), "and its tap is refused");
    assert_eq!((played.text("count"), played.heard()), ("1".to_owned(), 1));
}

/// A button at the top of a `scroll` 200 points tall, below a header 300
/// points tall, over 1000 points of content.
const SCROLLED: &str = "\
component Page
  state count = 0

  action add
    count = count + 1

  view
    column height=\"100%\" id=\"frame\"
      box height=300 id=\"header\"
      scroll height=200 id=\"page\"
        column id=\"content\"
          button press=add height=44 id=\"top\"
            text \"Top\"
          box height=1000
      text `${count}` id=\"count\"
";

/// 5. A button scrolled wholly out of its `scroll`, though still on the
///    screen above it, offers no tap, and a screen reader's tap on it is
///    refused; partly in view, it offers a tap, which reaches its action.
#[test]
fn a_button_scrolled_out_of_view_offers_no_tap() {
    let mut played = Played::page(SCROLLED, &[]);
    let page = played.world("page");
    let top = played.button("Top");
    assert_eq!(played.offers(top.id), vec![TAP], "in view");

    played.drag_up((195.0, page[1] + 150.0), 100.0);
    let at = played.world("top");
    assert!(at[1] + at[3] <= page[1] && at[1] >= 0.0, "wholly above the scroll, still on the screen: {at:?}, the scroll {page:?}");
    let top = played.button("Top");
    assert_eq!(played.offers(top.id), Vec::<u8>::new(), "scrolled out, it offers nothing");
    assert!(!played.semantic_tap(top.id), "and its tap is refused");
    assert_eq!((played.text("count"), played.heard()), ("0".to_owned(), 0));

    let mut played = Played::page(SCROLLED, &[]);
    played.drag_up((195.0, page[1] + 150.0), 20.0);
    let at = played.world("top");
    assert!(at[1] < page[1] && at[1] + at[3] > page[1], "partly in view: {at:?}, the scroll {page:?}");
    let top = played.button("Top");
    assert_eq!(played.offers(top.id), vec![TAP], "partly in view, it offers a tap");
    assert!(played.semantic_tap(top.id));
    assert_eq!((played.text("count"), played.heard()), ("1".to_owned(), 1));
}
