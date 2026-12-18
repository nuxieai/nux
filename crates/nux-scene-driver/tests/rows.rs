//! A `for`'s rows, from Nux alone, drawn by `nux-engine` and driven by the
//! machine: a page whose plan cards come from a list, each card created,
//! removed and moved by key through `nux-scene-driver`, and a tap in a row
//! heard with that row's key.
//!
//! Oracle: the program's own lists and texts, and CSS: rows are the list's
//! items in its order, each a fresh element when it joins, the same
//! element when it moves, and gone when it leaves; what is on a side that
//! goes is gone; and an element written in place is as tall as it says.
#![allow(
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::arithmetic_side_effects,
    clippy::float_cmp
)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Known, KnownFact, KnownItem, Moment,
    Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ComponentId, On, Plan, SceneNames, Value};
use nux_scene_driver::{
    Operation, PressReport, PressTarget, surface_operations, surface_press_heard,
};
use primer_plan::SceneAsset;
use nux::engine::{
    CommandRecord, CommandStream, EngineDriver, EngineDriverRound, EngineFile, EnginePlayer,
    EnginePointerEvent, EnginePressKind, EngineStepInput, EngineStepOutput, EngineWriter,
    NodeFlags, NodeIdx, NodeKind, ObjectRef, SemanticNodeSnapshot,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const MAIN: &str = "\
use Plans from \"plans\"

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
      Plans
";

/// The page: a list of plans that changes at each `next`, one card for
/// each; a line showing the plan last picked; two more cards in a
/// column on a side of an `if`; two notes; and two rows of each component
/// whose root writes a margin.
const PLANS: &str = "\
use Card from \"card\"
use Note from \"note\"
use Inset, Spaced from \"margins\"

component Plans
  state stage = 0
  state chosen = \"none\"
  state shown = true

  derive plans = (stage == 0 ? [\"Yearly\", \"Monthly\", \"Weekly\"] : (stage == 1 ? [\"Lifetime\", \"Yearly\", \"Monthly\", \"Weekly\"] : (stage == 2 ? [\"Lifetime\", \"Monthly\", \"Yearly\", \"Weekly\"] : (stage == 3 ? [\"Lifetime\", \"Yearly\", \"Weekly\"] : [\"Lifetime\", \"Yearly\", \"Weekly\", \"Monthly\"]))))

  action pick(name: string)
    chosen = name

  action next
    stage = stage + 1

  action toggle
    shown = not shown

  view
    column gap=12 padding=16 id=\"page\"
      text chosen id=\"chosen\"
      column gap=8 id=\"plans\"
        for name in plans key=name
          Card(name=name, choose=pick(name))
      button press=next height=40 id=\"next\"
        text \"Next\"
      button press=toggle height=40 id=\"toggle\"
        text \"Toggle\"
      if shown
        column gap=8 id=\"extras\"
          for name in [\"Gift\", \"Promo\"] key=name
            Card(name=name, choose=pick(name))
      column gap=8 id=\"notes\"
        for name in [\"Terms\", \"Privacy\"] key=name
          Note(name=name)
      column gap=8 id=\"tops\"
        for name in [\"Help\", \"Contact\"] key=name
          Spaced(name=name)
      column gap=8 id=\"sides\"
        for name in [\"Left\", \"Right\"] key=name
          Inset(name=name)
";

/// A card: its plan's name, a button that picks it, and a button that
/// opens and shuts a detail of its own. Its root is 120 tall, taller than
/// what it holds.
const CARD: &str = "\
component Card
  props
    name: string
    choose: action

  state open = false

  action more
    open = not open

  view
    column gap=4 height=120 id=\"card\"
      text name id=\"name\"
      button press=choose height=40 id=\"pick\"
        text `Pick ${name}` id=\"pick_label\"
      button press=more height=40 id=\"more\"
        text (open ? \"Less\" : \"More\") id=\"detail\"
";

/// A note: one line of text. Its root writes no height and no width.
const NOTE: &str = "\
component Note
  props
    name: string

  view
    column gap=4 id=\"note\"
      text name id=\"name\"
";

/// Two notes whose roots write a margin: one above, `SPACED_TOP` tall, and
/// one on the left, `INSET_LEFT` wide.
const MARGINS: &str = "\
component Spaced
  props
    name: string

  view
    column gap=4 margin-top=10 id=\"spaced\"
      text name id=\"name\"

component Inset
  props
    name: string

  view
    column gap=4 margin-left=12 id=\"inset\"
      text name id=\"name\"
";
const SPACED_TOP: f32 = 10.0;
const INSET_LEFT: f32 = 12.0;

const FILES: [(&str, &str); 5] = [
    ("main.pr", MAIN),
    ("plans.pr", PLANS),
    ("card.pr", CARD),
    ("note.pr", NOTE),
    ("margins.pr", MARGINS),
];
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const FRAME: f32 = 1.0 / 60.0;
/// The card root's own `height`.
const CARD_HEIGHT: f32 = 120.0;

/// What the driver did, for the tests to read.
#[derive(Default)]
struct Log {
    /// Each operation it applied.
    applied: Vec<Operation>,
}

/// The host side: one machine record, stepped on each report, and its
/// writes carried into the scene in the same round.
struct Machine {
    plan: Plan,
    record: Option<Record>,
    view: View,
    pending: Vec<Operation>,
    log: Rc<RefCell<Log>>,
}

impl Machine {
    /// The record started by the entry on the event `entry`, and the
    /// writes that present its component.
    fn start(plan: Plan, log: Rc<RefCell<Log>>, entry: &str) -> Machine {
        let t = plan.tables();
        let at = t
            .entries
            .iter()
            .position(|row| matches!(row.on, On::Event(name) if t.string(name) == Some(entry)))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("the entry");
        let mut known = Known::start(t).expect("the starting world");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let trigger = Trigger::Event { name: entry.to_owned(), fields: Vec::new() };
        let begun = begin(
            &plan,
            &Counts::new(&plan),
            &known,
            &Held::default(),
            at,
            &trigger,
            Side::Client,
            Moment(0),
            RecordId(1),
            None,
        )
        .expect("the record starts");
        let view = View { environment: Environment::default(), ..View::default() };
        let mut machine =
            Machine { plan, record: Some(begun.record), view, pending: Vec::new(), log };
        machine.deliver(begun.event.kind).expect("the start");
        machine
    }

    /// One step of the record, and its scene writes as operations.
    fn deliver(&mut self, kind: EventKind) -> Result<(), String> {
        let record = self.record.take().ok_or("no record")?;
        let event = Event {
            now: Moment(0),
            side: Side::Client,
            plan: self.plan.name(),
            generation: record.generation(),
            kind,
        };
        let result = step(&self.plan, record, std::mem::take(&mut self.view), event);
        self.record = Some(result.record);
        self.view = result.view;
        for effect in &result.effects {
            if let Effect::Scene { writes, .. } = effect {
                self.pending
                    .extend(surface_operations(writes).map_err(|why| format!("{why:?}"))?);
            }
        }
        Ok(())
    }

    fn top_component(&self) -> ComponentId {
        let top = self
            .record
            .as_ref()
            .and_then(|record| record.stack().last().copied())
            .expect("an instance on the stack");
        match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        }
    }
}

/// The driver the engine player holds: each pending operation applied in order.
struct Driving(Rc<RefCell<Machine>>);

impl EngineDriver for Driving {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        scene: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        if round.index > 0 {
            return Ok(());
        }
        let mut machine = self.0.borrow_mut();
        for operation in std::mem::take(&mut machine.pending) {
            common::write_operation(scene, &operation)?;
            machine.log.borrow_mut().applied.push(operation);
        }
        Ok(())
    }
}

/// One row mounted inside a `for` column: its live scene slot, its unique
/// creation command ID, and its world bounds `[left, top, width, height]`.
struct Row {
    slot: u32,
    command_id: u64,
    bounds: [f32; 4],
}

/// Summary of structural commands in a batch of applied operations.
#[derive(Debug, Default)]
struct BatchSummary {
    created_boxes: usize,
    moved_ids: Vec<ObjectRef>,
    dropped_ids: Vec<ObjectRef>,
}

/// The page played on `nux-engine`.
struct Played {
    _file: EngineFile,
    player: EnginePlayer,
    _names: SceneNames,
    machine: Rc<RefCell<Machine>>,
    log: Rc<RefCell<Log>>,
    _factory: PersistentFactory<RecordingFactory>,
}

impl Played {
    fn new() -> Played {
        let (plan, names, scene): (Plan, SceneNames, Scene) =
            compile_with_scene(&FILES, "main", &Header { app: "app", experience: "rows", version: 1 })
                .unwrap_or_else(|refused| panic!("{}", refused.text(&FILES)));
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(390.0, 1600.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let log = Rc::new(RefCell::new(Log::default()));
        let machine = Rc::new(RefCell::new(Machine::start(plan, log.clone(), "opened")));
        player.set_driver(Some(Box::new(Driving(machine.clone()))));
        let mut played =
            Played { _file: file, player, _names: names, machine, log, _factory: factory };
        played.step(0.0, vec![]);
        played
    }

    fn step(
        &mut self,
        elapsed_seconds: f32,
        pointers: Vec<EnginePointerEvent>,
    ) -> EngineStepOutput {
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
            let stacked = machine.record.as_ref().map(Record::stack).unwrap_or_default();
            let Some(instance) = stacked.last().map(|one| one.instance) else { continue };
            let report = PressReport { target, path: &[] };
            let comp = machine.top_component();
            if let Ok(kind) =
                surface_press_heard(&machine.plan, &machine.view, comp, instance, &report)
            {
                machine.deliver(kind).expect("deliver press");
                delivered = true;
            }
        }
        if delivered {
            self.player.step(&EngineStepInput::default()).expect("settle after press");
        }
        output
    }

    /// Frames until the player says it is settled.
    fn settle(&mut self) {
        for _ in 0..30 {
            if self.step(FRAME, vec![]).settled {
                return;
            }
        }
        panic!("the player never settled");
    }

    /// The world bounds `[left, top, width, height]` of the page's element `id`.
    fn world_of(&self, id: &str) -> [f32; 4] {
        common::bounds_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live layout box `{id}`"))
    }

    /// The text held by the page's element `id`.
    fn text(&self, id: &str) -> String {
        let slot = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live text `{id}`"));
        self.player.scene.collect_subtree_text(slot).concat()
    }

    /// First live descendant (or self) of `root_slot` matching `name`, preferring layout boxes.
    fn find_in(&self, root_slot: u32, name: &str) -> u32 {
        let scene = &self.player.scene;
        let mut fallback = None;
        let mut stack = vec![root_slot];
        while let Some(cur) = stack.pop() {
            let node = NodeIdx(cur);
            if !scene.tree.is_idx_alive(node) {
                continue;
            }
            if scene.node_name(node) == Some(name) {
                if scene.tree.kind(node) == NodeKind::Box {
                    return cur;
                }
                if fallback.is_none() {
                    fallback = Some(cur);
                }
            }
            for child in scene.node_children(cur).into_iter().rev() {
                stack.push(child);
            }
        }
        fallback.unwrap_or_else(|| panic!("no element `{name}` inside slot {root_slot}"))
    }

    /// The live rows mounted inside the column `parent`, in child order.
    fn rows(&self, parent: &str) -> Vec<Row> {
        let scene = &self.player.scene;
        let Some(parent_slot) = common::find_slot_by_name(scene, parent) else {
            return Vec::new();
        };
        let hidden_flags =
            NodeFlags(NodeFlags::ASLEEP.0 | NodeFlags::COLLAPSED.0 | NodeFlags::LEAVING.0);
        let mut out = Vec::new();
        for child in scene.node_children(parent_slot) {
            let node = NodeIdx(child);
            if !scene.tree.is_idx_alive(node)
                || scene.tree.kind(node) != NodeKind::Box
                || scene.tree.flags(node).intersects(hidden_flags)
            {
                continue;
            }
            let command_id = scene.node_command_id(child).expect("row command id");
            let bounds = common::world_bounds(scene, child).expect("row bounds");
            out.push(Row { slot: child, command_id, bounds });
        }
        out
    }

    /// World bounds `[left, top, width, height]` of element `id` inside `row`.
    fn bounds_in(&self, row: &Row, id: &str) -> [f32; 4] {
        let slot = self.find_in(row.slot, id);
        common::world_bounds(&self.player.scene, slot)
            .unwrap_or_else(|| panic!("no bounds for `{id}` in row slot {}", row.slot))
    }

    /// The text of element `id` inside `row`.
    fn text_in(&self, row: &Row, id: &str) -> String {
        let slot = self.find_in(row.slot, id);
        self.player.scene.collect_subtree_text(slot).concat()
    }

    /// The names the rows of the list in `parent` show, in order.
    fn names_in(&self, parent: &str) -> Vec<String> {
        self.rows(parent).iter().map(|row| self.text_in(row, "name")).collect()
    }

    /// A press and release in the middle of `[left, top, width, height]`, in one frame.
    fn tap_in(&mut self, [left, top, width, height]: [f32; 4]) -> EngineStepOutput {
        let (x, y) = (left + width / 2.0, top + height / 2.0);
        self.step(FRAME, vec![EnginePointerEvent::Down { x, y, pointer_id: 0 }, EnginePointerEvent::Up { x, y, pointer_id: 0 }])
    }

    /// A tap on the page's button `id`, in one frame.
    fn tap(&mut self, id: &str) -> EngineStepOutput {
        let at = self.world_of(id);
        self.tap_in(at)
    }

    /// A tap on the card's button `id` in the row showing `name` in `parent`, in one frame.
    fn tap_row(&mut self, parent: &str, name: &str, id: &str) -> EngineStepOutput {
        let rows = self.rows(parent);
        let row = rows
            .iter()
            .find(|row| self.text_in(row, "name") == name)
            .unwrap_or_else(|| panic!("no row {name} in {parent}"));
        let at = self.bounds_in(row, id);
        self.tap_in(at)
    }

    /// Structural summary of `CommandRecord`s applied after the first `before` operations.
    fn commands_after(&self, before: usize) -> BatchSummary {
        let mut summary = BatchSummary::default();
        for op in &self.log.borrow().applied[before..] {
            if let Operation::Commands { buffer, .. } = op {
                let stream = CommandStream::validate(buffer).expect("valid NXCB command buffer");
                for (_, rec) in stream.iter() {
                    match rec {
                        CommandRecord::Create { kind: 409, .. } => {
                            summary.created_boxes += 1;
                        }
                        CommandRecord::Move { id, .. } => {
                            summary.moved_ids.push(id);
                        }
                        CommandRecord::Drop { element, .. } => {
                            summary.dropped_ids.push(element);
                        }
                        _ => {}
                    }
                }
            }
        }
        summary
    }

    fn applied_count(&self) -> usize {
        self.log.borrow().applied.len()
    }

    /// What a screen reader reads, in order, as its role and its label: a
    /// button or a text, depth first, each among its siblings in the
    /// engine's reading order.
    fn read_aloud(&self) -> Vec<(&'static str, String)> {
        let nodes = self.player.semantic_snapshot();
        fn visit(
            nodes: &[SemanticNodeSnapshot],
            parent: u32,
            spoken: &mut Vec<(&'static str, String)>,
        ) {
            let mut children: Vec<&SemanticNodeSnapshot> =
                nodes.iter().filter(|node| node.parent_id == parent).collect();
            children.sort_by_key(|node| node.sibling_index);
            for node in children {
                match node.role {
                    1 => spoken.push(("button", node.label.clone())),
                    7 => spoken.push(("text", node.label.clone())),
                    _ => {}
                }
                visit(nodes, node.semantic_id, spoken);
            }
        }
        let mut spoken = Vec::new();
        visit(&nodes, 0, &mut spoken);
        spoken
    }
}

fn near(actual: f32, expected: f32) -> bool {
    (actual - expected).abs() < 0.05
}

fn texts(names: &[&str]) -> Vec<String> {
    names.iter().map(|name| (*name).to_owned()).collect()
}

/// 1. Three cards show, in the list's order, each with its own name and
///    the button that picks it, one under another.
#[test]
fn three_cards_show_in_order_each_with_its_own_text() {
    let played = Played::new();
    let rows = played.rows("plans");
    assert_eq!(played.names_in("plans"), texts(&["Yearly", "Monthly", "Weekly"]));
    assert_eq!(
        rows.iter().map(|row| played.text_in(row, "pick_label")).collect::<Vec<_>>(),
        texts(&["Pick Yearly", "Pick Monthly", "Pick Weekly"])
    );
    for pair in rows.windows(2) {
        assert!(
            pair[1].bounds[1] > pair[0].bounds[1],
            "one under another: {:?} then {:?}",
            pair[0].bounds,
            pair[1].bounds
        );
    }
}

/// 2. A tap on the second card's button reaches the page's `pick` with the
///    second plan's item, in the step of the tap.
#[test]
fn a_tap_in_the_second_card_reaches_the_parent_with_the_second_plan() {
    let mut played = Played::new();
    assert_eq!(played.text("chosen"), "none");
    played.tap_row("plans", "Monthly", "pick");
    assert_eq!(played.text("chosen"), "Monthly", "in the step of the tap");
    played.tap_row("plans", "Weekly", "pick");
    assert_eq!(played.text("chosen"), "Weekly");
}

/// 3. A card joins and sits first, then a card moves, then a card leaves, then
///    it comes back. Each card that stays keeps its own live node and its own
///    detail, opened before; the one that comes back is fresh, its detail shut.
#[test]
fn cards_join_move_and_leave_and_each_keeps_its_own_state() {
    let mut played = Played::new();
    for name in ["Yearly", "Monthly"] {
        played.tap_row("plans", name, "more");
        played.settle();
    }
    let details = |played: &Played| {
        played
            .rows("plans")
            .iter()
            .map(|row| (played.text_in(row, "name"), played.text_in(row, "detail")))
            .collect::<Vec<_>>()
    };
    let command_id = |played: &Played, name: &str| {
        played
            .rows("plans")
            .into_iter()
            .find(|row| played.text_in(row, "name") == name)
            .unwrap_or_else(|| panic!("no row {name}"))
            .command_id
    };
    let yearly = command_id(&played, "Yearly");
    let monthly = command_id(&played, "Monthly");

    // Lifetime joins, first.
    let before = played.applied_count();
    played.tap("next");
    let joined = played.commands_after(before);
    assert!(joined.created_boxes > 0, "prepend creates Lifetime card: {joined:?}");
    assert!(joined.dropped_ids.is_empty(), "prepend drops nothing: {joined:?}");
    assert!(joined.moved_ids.is_empty(), "pure prepend emits zero moves: {joined:?}");
    played.settle();
    let shown = |pairs: &[(&str, &str)]| {
        pairs.iter().map(|(name, detail)| ((*name).to_owned(), (*detail).to_owned())).collect::<Vec<_>>()
    };
    assert_eq!(
        details(&played),
        shown(&[("Lifetime", "More"), ("Yearly", "Less"), ("Monthly", "Less"), ("Weekly", "More")])
    );
    assert_eq!(command_id(&played, "Yearly"), yearly, "Yearly keeps its instance");

    // Monthly moves before Yearly.
    let before = played.applied_count();
    played.tap("next");
    let moved = played.commands_after(before);
    assert!(!moved.moved_ids.is_empty(), "reorder emits moves: {moved:?}");
    assert_eq!(moved.created_boxes, 0, "reorder creates nothing: {moved:?}");
    assert!(moved.dropped_ids.is_empty(), "reorder drops nothing: {moved:?}");
    played.settle();
    assert_eq!(
        details(&played),
        shown(&[("Lifetime", "More"), ("Monthly", "Less"), ("Yearly", "Less"), ("Weekly", "More")])
    );
    assert_eq!(command_id(&played, "Monthly"), monthly, "Monthly keeps its instance as it moves");

    // Monthly leaves.
    let before = played.applied_count();
    played.tap("next");
    let left = played.commands_after(before);
    assert!(
        left.dropped_ids.contains(&ObjectRef::Id(monthly)),
        "leaving row Monthly is dropped: {left:?}"
    );
    assert_eq!(left.created_boxes, 0, "leaving creates nothing: {left:?}");
    played.settle();
    assert_eq!(
        details(&played),
        shown(&[("Lifetime", "More"), ("Yearly", "Less"), ("Weekly", "More")])
    );

    // Monthly comes back, last, fresh.
    let before = played.applied_count();
    played.tap("next");
    let back = played.commands_after(before);
    assert!(back.created_boxes > 0, "rejoining Monthly creates fresh card: {back:?}");
    assert!(back.dropped_ids.is_empty(), "rejoining drops nothing: {back:?}");
    played.settle();
    assert_eq!(
        details(&played),
        shown(&[("Lifetime", "More"), ("Yearly", "Less"), ("Weekly", "More"), ("Monthly", "More")])
    );
    assert_ne!(command_id(&played, "Monthly"), monthly, "a fresh instance");
    assert_eq!(command_id(&played, "Yearly"), yearly, "Yearly kept its instance throughout");
}

/// 4. A text written into a row mounted in the same round shows in that
///    step: the card that joins shows its name, and sits first, in the step
///    of the tap that adds it.
#[test]
fn a_text_written_into_a_row_mounted_in_the_same_round_shows_in_that_step() {
    let mut played = Played::new();
    let top = played.rows("plans")[0].bounds[1];
    played.tap("next");
    let rows = played.rows("plans");
    assert_eq!(played.text_in(&rows[0], "name"), "Lifetime", "in the step of the mount");
    assert_eq!(played.text_in(&rows[0], "pick_label"), "Pick Lifetime");
    assert!(near(rows[0].bounds[1], top), "first in the list: {} for {top}", rows[0].bounds[1]);
    assert!(rows[1].bounds[1] > rows[0].bounds[1]);
}

/// 5. A screen reader reads each row's text and button in the list's
///    order, and after a move in the new order.
#[test]
fn the_snapshot_lists_each_rows_button_and_text_in_the_lists_order_after_a_move() {
    let mut played = Played::new();
    played.settle();
    let read = |played: &Played, names: &[&str]| {
        let spoken = played.read_aloud();
        let wanted: Vec<(&str, String)> = names
            .iter()
            .flat_map(|name| [("text", (*name).to_owned()), ("button", format!("Pick {name}"))])
            .collect();
        let found: Vec<(&str, String)> =
            spoken.into_iter().filter(|one| wanted.contains(one)).collect();
        assert_eq!(found, wanted);
    };
    read(&played, &["Yearly", "Monthly", "Weekly"]);
    played.tap("next");
    played.settle();
    played.tap("next");
    played.settle();
    read(&played, &["Lifetime", "Monthly", "Yearly", "Weekly"]);
}

/// 6. A `for` in a column on a side of an `if` goes when the side goes:
///    each of its rows is removed, and when the side comes back its rows
///    are mounted again, fresh.
#[test]
fn a_for_inside_an_element_on_a_side_goes_when_the_side_goes() {
    let mut played = Played::new();
    assert_eq!(played.names_in("extras"), texts(&["Gift", "Promo"]));
    played.tap_row("extras", "Gift", "more");
    played.settle();
    assert_eq!(played.text_in(&played.rows("extras")[0], "detail"), "Less");
    let before = played.applied_count();
    played.tap("toggle");
    played.settle();
    let gone = played.commands_after(before);
    assert!(!gone.dropped_ids.is_empty(), "hiding the `if` side drops its subtree: {gone:?}");
    assert!(played.rows("extras").is_empty(), "no row stays");
    played.tap("toggle");
    played.settle();
    let rows = played.rows("extras");
    assert_eq!(
        rows.iter().map(|row| played.text_in(row, "name")).collect::<Vec<_>>(),
        texts(&["Gift", "Promo"])
    );
    assert_eq!(played.text_in(&rows[0], "detail"), "More", "fresh");
    assert_eq!(
        played.names_in("plans"),
        texts(&["Yearly", "Monthly", "Weekly"]),
        "the other list is untouched"
    );
}

/// 7. A row is sized as its component's root element is written, in
///    place. The card's root says 120, taller than what it holds, so each
///    row and the card's root are 120 tall, and the rows sit 8 apart, the
///    column's gap. It writes no width, so it fills the list's width. A
///    note's root writes no height and no width: it is as tall as the
///    line it holds and fills the list's width too. A root's margin is
///    laid out as CSS lays it out in place: a root with `margin-top` sits
///    that far below its row's top, so the rows are that much further apart
///    than the notes; a root with `margin-left` sits that far in from the
///    list's left edge, its width that much smaller.
#[test]
fn a_row_is_as_tall_as_its_root_element_written_in_place() {
    let played = Played::new();
    let rows = played.rows("plans");
    let [.., wide, _] = played.world_of("plans");
    for row in &rows {
        let card = played.bounds_in(row, "card");
        assert!(
            near(row.bounds[3], CARD_HEIGHT) && near(card[3], CARD_HEIGHT),
            "row {:?}, card {card:?}",
            row.bounds
        );
        assert!(
            near(row.bounds[2], wide) && near(card[2], wide),
            "row {:?}, card {card:?}, the list {wide}",
            row.bounds
        );
    }
    assert!(
        near(rows[1].bounds[1] - rows[0].bounds[1], CARD_HEIGHT + 8.0),
        "{:?} then {:?}",
        rows[0].bounds,
        rows[1].bounds
    );

    let notes = played.rows("notes");
    assert_eq!(notes.len(), 2);
    let [notes_left, notes_top, wide, _] = played.world_of("notes");
    for row in &notes {
        let note = played.bounds_in(row, "note");
        let line = played.bounds_in(row, "name");
        assert!(
            line[3] > 0.0 && near(note[3], line[3]) && near(row.bounds[3], line[3]),
            "row {:?}, note {note:?}, its line {line:?}",
            row.bounds
        );
        assert!(
            near(row.bounds[2], wide) && near(note[2], wide),
            "row {:?}, note {note:?}, the list {wide}",
            row.bounds
        );
    }
    let notes_apart = notes[1].bounds[1] - notes[0].bounds[1];
    assert!(
        near(notes_apart, notes[0].bounds[3] + 8.0),
        "{:?} then {:?}",
        notes[0].bounds,
        notes[1].bounds
    );
    // A note's root, which writes no margin, sits flush with its list's top and left.
    assert!(near(notes[0].bounds[0] - notes_left, 0.0));
    assert!(near(notes[0].bounds[1] - notes_top, 0.0));

    let tops = played.rows("tops");
    assert_eq!(tops.len(), 2);
    let [list_left, list_top, wide, _] = played.world_of("tops");
    assert!(
        near(tops[0].bounds[1] - list_top, SPACED_TOP),
        "first spaced row below list top by {}: root {:?}, list_top {list_top}",
        tops[0].bounds[1] - list_top,
        tops[0].bounds
    );
    for row in &tops {
        let root = played.bounds_in(row, "spaced");
        let line = played.bounds_in(row, "name");
        assert!(near(root[3], line[3]), "root {root:?}, its line {line:?}");
        assert!(near(root[2], wide), "root {root:?}, the list {wide}");
        assert!(near(root[0], list_left), "root {root:?}, the list's left {list_left}");
    }
    let tops_apart = tops[1].bounds[1] - tops[0].bounds[1];
    assert!(
        near(tops_apart - notes_apart, SPACED_TOP),
        "rows {tops_apart} apart, notes {notes_apart} apart"
    );

    let sides = played.rows("sides");
    assert_eq!(sides.len(), 2);
    let [list_left, list_top, wide, _] = played.world_of("sides");
    assert!(near(sides[0].bounds[1] - list_top, 0.0));
    for row in &sides {
        let root = played.bounds_in(row, "inset");
        assert!(
            near(root[0] - list_left, INSET_LEFT),
            "in from the list's left by {}: root {root:?}, list_left {list_left}",
            root[0] - list_left
        );
        assert!(near(root[2], wide - INSET_LEFT), "root {root:?}, the list {wide}");
        assert!(near(root[3], notes[0].bounds[3]), "root {root:?}, a note's row {:?}", notes[0].bounds);
    }
    let sides_apart = sides[1].bounds[1] - sides[0].bounds[1];
    assert!(
        near(sides_apart, notes_apart),
        "rows {sides_apart} apart, notes {notes_apart} apart"
    );
}
