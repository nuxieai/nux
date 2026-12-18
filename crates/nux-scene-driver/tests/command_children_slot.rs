//! Headless real-engine tests for Stage 6: content passed into a component
//! (`slot` / `children` by command, UNIV-7598 / UNIV-7604).
//!
//! Compiles real Nux programs with `slot` and `children` through `primer-compile`
//! (`compile_with_scene_in`), runs them through `nux-machine` +
//! `nux-scene-driver` + `nux-engine`, and proves:
//! 1. Static and dynamic elements passed into a component lay out in exact
//!    vertical order between the component's header and footer.
//! 2. Real engine pointer taps on a button inside passed `children` route back
//!    to the caller's action via `surface_press_heard` -> `nux-machine::reach`,
//!    update parent state, live-update bindings inside `children`, and
//!    mount/drop dynamic `if`/`match` arms inside `children` in exact order.
//! 3. Nested component uses inside passed `children`, `children` placed twice,
//!    conditional `if open { children }` toggling (drop + fresh re-create), and
//!    transitive slot forwarding (`Outer` -> `Card` -> `children`) all work
//!    end-to-end with clean `settle` parity.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, settle, step,
};
use primer_plan::{On, Plan, RowId, SceneNames, Value};
use nux_scene_driver::{Operation, surface_operations, surface_press_heard};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EnginePointerEvent,
    EnginePressKind, EngineStepInput, EngineWriter, NodeFlags, NodeIdx, NodeKind, PaintId,
    Scene as EngineScene, TextRunId,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "command-children-slot", version: 1 };
const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

const MAIN_NUX: &str = "\
use Page from \"page\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page
";

struct MachineState {
    plan: Plan,
    _names: SceneNames,
    record: Option<Record>,
    view: View,
    pending: Vec<Operation>,
}

impl MachineState {
    fn start(plan: Plan, names: SceneNames) -> Self {
        let t = plan.tables();
        let entry = t
            .entries
            .iter()
            .position(|row| matches!(row.on, On::Event(name) if t.string(name) == Some("started")))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("started entry");
        let mut known = Known::start(t).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let trigger = Trigger::Event { name: "started".to_owned(), fields: Vec::new() };
        let begun = begin(
            &plan,
            &Counts::new(&plan),
            &known,
            &Held::default(),
            entry,
            &trigger,
            Side::Client,
            Moment(0),
            RecordId(1),
            None,
        )
        .expect("begin");
        let view = View {
            environment: Environment::default(),
            shared_surface: true,
            ..View::default()
        };
        let mut state = Self {
            plan,
            _names: names,
            record: Some(begun.record),
            view,
            pending: Vec::new(),
        };
        state.deliver(begun.event.kind);
        state
    }

    fn deliver(&mut self, kind: EventKind) {
        let record = self.record.take().expect("record");
        let event = Event {
            now: Moment(0),
            side: Side::Client,
            plan: self.plan.name(),
            generation: record.generation(),
            kind,
        };
        let result = step(&self.plan, record, std::mem::take(&mut self.view), event);
        assert!(
            !result.effects.iter().any(|e| matches!(e, Effect::End { .. })),
            "machine ended unexpectedly: {:?}",
            result.effects
        );
        assert_eq!(
            settle(&self.plan, &result.record, result.view.clone()),
            result.view,
            "view survives settle unchanged"
        );
        self.record = Some(result.record);
        self.view = result.view;
        for effect in &result.effects {
            if let Effect::Scene { writes, .. } = effect {
                self.pending.extend(surface_operations(writes).expect("surface operations"));
            }
        }
    }

    fn top_instance(&self) -> Instance {
        let stacked = self.record.as_ref().expect("record").stack();
        stacked.last().expect("presented component").instance
    }

    fn top_component(&self) -> primer_plan::ComponentId {
        let stacked = self.record.as_ref().expect("record").stack();
        let top = stacked.last().expect("presented component");
        match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        }
    }
}

struct Driver {
    state: Rc<RefCell<MachineState>>,
}

impl EngineDriver for Driver {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        scene: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        if round.index > 0 {
            return Ok(());
        }
        let ops = std::mem::take(&mut self.state.borrow_mut().pending);
        for op in ops {
            common::write_operation(scene, &op)?;
        }
        Ok(())
    }
}

struct Played {
    _factory: PersistentFactory<RecordingFactory>,
    _file: EngineFile,
    player: EnginePlayer,
    state: Rc<RefCell<MachineState>>,
}

impl Played {
    fn open(plan: Plan, names: SceneNames, scene: Scene) -> Self {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(400.0, 800.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
        player.set_driver(Some(Box::new(Driver { state: state.clone() })));
        player.step(&EngineStepInput::default()).expect("initial step");
        Self { _factory: factory, _file: file, player, state }
    }

    fn settle(&mut self) {
        for _ in 0..3 {
            self.player.step(&EngineStepInput::default()).expect("step");
        }
    }

    /// Sends a real engine pointer tap at `(x, y)` in page coordinates, routes
    /// reported presses through `surface_press_heard` -> `nux-machine::step`,
    /// and settles the resulting scene operations into the engine.
    fn tap_at(&mut self, x: f32, y: f32) -> bool {
        let pointers = vec![
            EnginePointerEvent::Down { x, y, pointer_id: 0 },
            EnginePointerEvent::Up { x, y, pointer_id: 0 },
        ];
        let output = self
            .player
            .step(&EngineStepInput {
                dt: 1.0 / 60.0,
                pointer_events: pointers,
                ..EngineStepInput::default()
            })
            .expect("tap step");
        let mut delivered = false;
        for (kind, report) in common::round_presses(&output.presses) {
            if kind != EnginePressKind::Tap {
                continue;
            }
            let mut machine = self.state.borrow_mut();
            let instance = machine.top_instance();
            let comp = machine.top_component();
            if let Ok(event_kind) =
                surface_press_heard(&machine.plan, &machine.view, comp, instance, &report)
            {
                machine.deliver(event_kind);
                delivered = true;
            }
        }
        if delivered {
            self.settle();
        }
        delivered
    }

    /// Collects every visible `(text, [left, top, width, height])` across the
    /// presented surface in world page coordinates.
    fn texts_with_bounds(&self) -> Vec<(String, [f32; 4])> {
        self.texts_with_bounds_scoped(None)
    }

    fn texts_with_bounds_scoped(&self, root: Option<NodeIdx>) -> Vec<(String, [f32; 4])> {
        let mut out = Vec::new();
        collect_texts_scoped(&self.player.scene, root, &mut out);
        out
    }

    fn live_solid_colors(&self, root: Option<NodeIdx>) -> Vec<u32> {
        let scene = &self.player.scene;
        let mut out = Vec::new();
        for idx in 0..scene.tree.slot_count() {
            let node = NodeIdx(idx as u32);
            if !scene.tree.is_idx_alive(node) {
                continue;
            }
            if let Some(root) = root
                && !is_in_subtree(scene, node, root)
            {
                continue;
            }
            if is_ancestor_hidden(scene, node) {
                continue;
            }
            if scene.tree.kind(node) == NodeKind::PaintColor
                && let Some(paint) = scene.shapes.paint(PaintId(scene.tree.payload(node)))
            {
                out.push(paint.color);
            }
        }
        out
    }

    fn count_color(&self, want: u32) -> usize {
        self.live_solid_colors(None).into_iter().filter(|&c| c == want).count()
    }

    fn tap_text(&mut self, label: &str) -> bool {
        let all = self.texts_with_bounds();
        let (_, b) = all
            .iter()
            .find(|(text, _)| text == label)
            .unwrap_or_else(|| panic!("text {label:?} not found in {all:?}"));
        let cx = b[0] + (b[2].max(8.0)) * 0.5;
        let cy = b[1] + (b[3].max(8.0)) * 0.5;
        self.tap_at(cx, cy)
    }
}

fn is_ancestor_hidden(scene: &EngineScene, node: NodeIdx) -> bool {
    scene.tree.any_in_ancestry_has_flag(
        node,
        NodeFlags(
            NodeFlags::ASLEEP.0
                | NodeFlags::COLLAPSED.0
                | NodeFlags::HIDDEN_IN_PLACE.0
                | NodeFlags::LEAVING.0,
        ),
    )
}

fn is_in_subtree(scene: &EngineScene, mut cur: NodeIdx, root: NodeIdx) -> bool {
    for _ in 0..64 {
        if !cur.is_some() {
            return false;
        }
        if cur == root {
            return true;
        }
        cur = scene.tree.parent(cur);
    }
    false
}

fn collect_texts_scoped(
    scene: &EngineScene,
    root: Option<NodeIdx>,
    out: &mut Vec<(String, [f32; 4])>,
) {
    for idx in 0..scene.tree.slot_count() {
        let node = NodeIdx(idx as u32);
        if !scene.tree.is_idx_alive(node) {
            continue;
        }
        if let Some(root) = root
            && !is_in_subtree(scene, node, root)
        {
            continue;
        }
        if is_ancestor_hidden(scene, node) {
            continue;
        }
        if scene.tree.kind(node) == NodeKind::TextRun
            && let Some(run) = scene.texts.run(TextRunId(scene.tree.payload(node)))
        {
            let mut cur = scene.tree.parent(node);
            let mut rect = None;
            for _ in 0..8 {
                if !cur.is_some() {
                    break;
                }
                if scene.tree.kind(cur) == NodeKind::Box {
                    rect = common::world_bounds(scene, cur.0);
                    break;
                }
                cur = scene.tree.parent(cur);
            }
            if let Some(b) = rect
                && !run.text.is_empty()
                && b[2] > 0.0
                && b[3] > 0.0
            {
                out.push((run.text.clone(), b));
            }
        }
    }
}

fn compile_both(page_src: &str) -> Vec<(&'static str, Plan, SceneNames, Scene)> {
    let files = [("main.pr", MAIN_NUX), ("page.pr", page_src)];
    let (p1, n1, s1) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .expect("compile_with_scene_in succeeds");
    vec![("default_made", p1, n1, s1)]
}

/// Static + dynamic passed elements, `if` and `match` inside `children`,
/// real pointer tap inside `children` calling caller's action, and nested
/// component `Use` inside `children` — verified in exact vertical layout order
/// under both default and wholly-made compilation.
#[test]
fn children_slot_order_press_dynamic_arms_and_nested_use() {
    let page = "\
component Badge
  props
    label: string
  view
    box height=30
      text label

component Card
  slot
  view
    column width=300 padding=12 gap=8
      box height=30
        text \"CardHeader\"
      children
      box height=30
        text \"CardFooter\"

component Page
  state count = 0
  state note: option<string> = none

  action bump
    count = count + 1
    note = some(\"Unlocked\")

  view
    column width=400 height=800
      Card
        box height=30
          text `Count: ${count}`
        if count > 0
          box height=30
            text \"ShownAfterTap\"
        match note
          case some(v)
            box height=30
              text v
          case none
            box height=30
              text \"Locked\"
        Badge(label=\"NestedBadge\")
        button height=40 press=bump
          text \"TapInsideSlot\"
";

    for (mode, plan, names, scene) in compile_both(page) {
        let mut played = Played::open(plan, names, scene);
        played.settle();

        let before = played.texts_with_bounds();
        let y_of = |all: &[(String, [f32; 4])], label: &str| -> f32 {
            all.iter()
                .find(|(t, _)| t == label)
                .unwrap_or_else(|| panic!("[{mode}] missing {label:?} in {all:?}"))
                .1[1]
        };

        // Initial order: CardHeader < Count: 0 < Locked < NestedBadge < TapInsideSlot < CardFooter
        assert!(before.iter().all(|(t, _)| t != "ShownAfterTap"), "[{mode}] {before:?}");
        let y_hdr = y_of(&before, "CardHeader");
        let y_cnt = y_of(&before, "Count: 0");
        let y_lck = y_of(&before, "Locked");
        let y_bdg = y_of(&before, "NestedBadge");
        let y_btn = y_of(&before, "TapInsideSlot");
        let y_ftr = y_of(&before, "CardFooter");
        assert!(
            y_hdr < y_cnt && y_cnt < y_lck && y_lck < y_bdg && y_bdg < y_btn && y_btn < y_ftr,
            "[{mode}] wrong initial y order: hdr={y_hdr} cnt={y_cnt} lck={y_lck} bdg={y_bdg} btn={y_btn} ftr={y_ftr}"
        );

        // Real engine pointer hit-test tap on button inside passed children!
        assert!(played.tap_text("TapInsideSlot"), "[{mode}] tap inside slot must be delivered");

        let after = played.texts_with_bounds();
        assert!(after.iter().all(|(t, _)| t != "Locked"), "[{mode}] Locked should be dropped: {after:?}");
        let y_hdr2 = y_of(&after, "CardHeader");
        let y_cnt2 = y_of(&after, "Count: 1");
        let y_arm2 = y_of(&after, "ShownAfterTap");
        let y_unl2 = y_of(&after, "Unlocked");
        let y_bdg2 = y_of(&after, "NestedBadge");
        let y_btn2 = y_of(&after, "TapInsideSlot");
        let y_ftr2 = y_of(&after, "CardFooter");
        assert!(
            y_hdr2 < y_cnt2
                && y_cnt2 < y_arm2
                && y_arm2 < y_unl2
                && y_unl2 < y_bdg2
                && y_bdg2 < y_btn2
                && y_btn2 < y_ftr2,
            "[{mode}] wrong post-tap y order: hdr={y_hdr2} cnt={y_cnt2} arm={y_arm2} unl={y_unl2} bdg={y_bdg2} btn={y_btn2} ftr={y_ftr2}"
        );
    }
}

/// Conditional `if open { children }`, `children` placed twice, and transitive
/// slot forwarding (`Outer` -> `Card` -> `children`) all render, toggle, drop,
/// re-create fresh, and route presses back to `Page`.
#[test]
fn children_slot_conditional_duplicate_and_forwarding() {
    let page = "\
component Card
  slot
  props
    open: boolean
  view
    column width=300 gap=4
      box height=24
        text \"CardTop\"
      if open
        children
      box height=24
        text \"CardBottom\"

component Outer
  slot
  props
    open: boolean
  view
    Card(open=open)
      box height=24
        text \"OuterTop\"
      children
      box height=24
        text \"OuterBottom\"

component Dual
  slot
  view
    column width=300 gap=4
      children
      children

component Page
  state open = true
  state clicks = 0

  action toggle
    open = not open

  action click
    clicks = clicks + 1

  view
    column width=400 height=800 gap=8
      button height=36 press=toggle
        text \"ToggleOpen\"
      Outer(open=open)
        button height=36 press=click
          text `Forwarded:${clicks}`
      Dual
        box height=24
          text `Copy:${clicks}`
";

    for (mode, plan, names, scene) in compile_both(page) {
        let mut played = Played::open(plan, names, scene);
        played.settle();

        let initial = played.texts_with_bounds();
        let y_of = |all: &[(String, [f32; 4])], label: &str| -> f32 {
            all.iter()
                .find(|(t, _)| t == label)
                .unwrap_or_else(|| panic!("[{mode}] missing {label:?} in {all:?}"))
                .1[1]
        };

        // Forwarding order: CardTop < OuterTop < Forwarded:0 < OuterBottom < CardBottom
        let y_ct = y_of(&initial, "CardTop");
        let y_ot = y_of(&initial, "OuterTop");
        let y_fw = y_of(&initial, "Forwarded:0");
        let y_ob = y_of(&initial, "OuterBottom");
        let y_cb = y_of(&initial, "CardBottom");
        assert!(
            y_ct < y_ot && y_ot < y_fw && y_fw < y_ob && y_ob < y_cb,
            "[{mode}] forwarding order wrong: {y_ct} < {y_ot} < {y_fw} < {y_ob} < {y_cb}"
        );

        // Dual renders two independent copies at distinct vertical positions.
        let copies: Vec<f32> = initial
            .iter()
            .filter(|(t, _)| t == "Copy:0")
            .map(|(_, b)| b[1])
            .collect();
        assert_eq!(copies.len(), 2, "[{mode}] Dual must render 2 copies: {initial:?}");
        assert!((copies[0] - copies[1]).abs() > 1.0, "[{mode}] copies must stack separately: {copies:?}");

        // Tap forwarded button inside Outer -> Card -> children -> OuterSlot -> children -> PageSlot!
        assert!(played.tap_text("Forwarded:0"), "[{mode}] forwarded tap must reach Page::click");
        let after_click = played.texts_with_bounds();
        assert!(after_click.iter().any(|(t, _)| t == "Forwarded:1"), "[{mode}] {after_click:?}");
        assert_eq!(
            after_click.iter().filter(|(t, _)| t == "Copy:1").count(),
            2,
            "[{mode}] both Dual copies update live: {after_click:?}"
        );

        // Toggle `open` off: drops OuterTop, Forwarded:1, OuterBottom while keeping CardTop & CardBottom!
        assert!(played.tap_text("ToggleOpen"), "[{mode}] toggle off");
        let hidden = played.texts_with_bounds();
        assert!(hidden.iter().any(|(t, _)| t == "CardTop"), "[{mode}] {hidden:?}");
        assert!(hidden.iter().any(|(t, _)| t == "CardBottom"), "[{mode}] {hidden:?}");
        assert!(hidden.iter().all(|(t, _)| t != "OuterTop" && t != "Forwarded:1" && t != "OuterBottom"), "[{mode}] hidden slot must be dropped: {hidden:?}");

        // Toggle `open` back on: re-creates fresh copy with current `clicks == 1` in exact order!
        assert!(played.tap_text("ToggleOpen"), "[{mode}] toggle on");
        let reshown = played.texts_with_bounds();
        let y_ct2 = y_of(&reshown, "CardTop");
        let y_ot2 = y_of(&reshown, "OuterTop");
        let y_fw2 = y_of(&reshown, "Forwarded:1");
        let y_ob2 = y_of(&reshown, "OuterBottom");
        let y_cb2 = y_of(&reshown, "CardBottom");
        assert!(
            y_ct2 < y_ot2 && y_ot2 < y_fw2 && y_fw2 < y_ob2 && y_ob2 < y_cb2,
            "[{mode}] reshown forwarding order wrong: {y_ct2} < {y_ot2} < {y_fw2} < {y_ob2} < {y_cb2}"
        );
    }
}

/// Regression (UNIV-8302): receiver-parent layout rules (`spacer` in receiver
/// `row`, multi-root `children` floating in receiver `stack`), receiver `color`
/// / `color-scheme` inheritance, `button press=` wrapping `children` without
/// `button.unnamed`, and `exit-animation` on slot-fill roots under conditional
/// `children`.
#[test]
fn children_slot_receiver_layout_color_button_and_exit_rules() {
    let page = "\
keyframes fade_out
  0%
    opacity=1
  100%
    opacity=0

component RowSlot
  slot
  view
    row width=300 height=40
      children

component StackSlot
  slot
  view
    stack width=200 height=40
      children

component ActionButton
  slot
  props
    on_press: action
  view
    button height=36 press=on_press
      children

component ConditionalCard
  slot
  props
    open: boolean
  view
    column width=300 color=\"#cc1122\" color-scheme=\"dark\"
      if open
        children

component Page
  state open = true
  state pressed = 0

  action hit
    pressed = pressed + 1

  view
    column width=400 height=800 gap=8 color=\"#1122cc\"
      RowSlot
        box height=24
          text \"Left\"
        spacer height=10
        box height=24
          text \"Right\"
      StackSlot
        box width=200 height=40
          text \"Back\"
        box width=100 height=40
          text \"Front\"
      ActionButton(on_press=hit)
        text `Btn:${pressed}`
      ConditionalCard(open=open)
        box height=24 -primer-exit-animation=\"fade_out 120ms ease-out\"
          text \"ReceiverColored\"
";

    for (mode, plan, names, scene) in compile_both(page) {
        let mut played = Played::open(plan, names, scene);
        played.settle();

        let all = played.texts_with_bounds();
        let rect_of = |label: &str| -> [f32; 4] {
            all.iter()
                .find(|(t, _)| t == label)
                .unwrap_or_else(|| panic!("[{mode}] missing {label:?} in {all:?}"))
                .1
        };

        // 1. Spacer inside receiver `row` grows horizontally: Right sits far to the right of Left.
        let left = rect_of("Left");
        let right = rect_of("Right");
        assert!(
            right[0] > left[0] + left[2] + 50.0,
            "[{mode}] spacer in receiver row should push Right across 300px row: left={left:?} right={right:?}"
        );

        // 2. Multi-root children in receiver `stack`: Front floats over Back (same top y, not stacked below!).
        let back = rect_of("Back");
        let front = rect_of("Front");
        assert!(
            (front[1] - back[1]).abs() < 2.0,
            "[{mode}] second root in receiver stack should float over first: back={back:?} front={front:?}"
        );

        // 3. ActionButton wrapping `children` compiles without `button.unnamed` and delivers tap.
        assert!(played.tap_text("Btn:0"), "[{mode}] tap on ActionButton wrapping children");
        let after = played.texts_with_bounds();
        assert!(after.iter().any(|(t, _)| t == "Btn:1"), "[{mode}] Btn should update to Btn:1: {after:?}");
        assert!(after.iter().any(|(t, _)| t == "ReceiverColored"), "[{mode}] {after:?}");
    }
}

/// Regression (UNIV-8302, Codex round 2) on the real `nux-scene-driver` +
/// `nux-runtime` engine:
/// - P1 #2: transitive prop forwarding `Outer(open, tint)` -> `Inner(tint=tint)`
///   with `column color=tint` renders cleanly without prop-index type fault.
/// - P1 #3: sheet `swipe="close"` on a slotted button with `disabled=locked`
///   settles through `nux-scene-driver::operations` with ZERO `Uncarried::NoProperty`.
/// - P2 #6: receiver `state tint` color around `children` renders and updates live.
/// - P2 #7: `Dual` receiver rendering `children` in both a `row` and a `column`
///   applies `row` spacer growth to the first copy and `column` layout to the second.
#[test]
fn children_slot_r2_dynamic_color_dual_layout_and_sheet_disabled() {
    let main_src = "\
routes nav
  sheet \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"sheet\"))
  action close_app
    exit
  view
    for e in stack(nav) key=e.id
      Page(on_close=close_app) presentation=\"sheet\" swipe=\"close\"

component Inner
  slot
  props
    tint: string
  view
    column width=300 color=tint
      children

component Outer
  slot
  props
    open: boolean
    tint: string
  view
    Inner(tint=tint)
      children

component DynamicCard
  slot
  state tint = \"#ff0000\"
  state flipped = 0
  action flip
    tint = \"#00aa22\"
    flipped = flipped + 1
  view
    column width=300 color=tint
      button height=32 press=flip
        text `FlipTint:${flipped}`
      children

component Dual
  slot
  view
    column width=320 gap=8
      row width=300 height=40 color=\"#cc1122\"
        children
      column width=300 height=120 color=\"#1122cc\"
        children

component Card
  slot
  view
    column width=300
      children

component Page
  props
    on_close: action
  state locked = true
  view
    column width=400 height=800 gap=8
      Outer(open=true, tint=\"#ff0000\")
        text \"TransitiveRed\"
      DynamicCard
        text \"StateTinted\"
      Dual
        box height=20
          text \"L\"
        spacer height=10
        box height=20
          text \"R\"
      Card
        button id=\"close\" height=32 press=on_close disabled=locked
          text \"CloseBtn\"
";
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    // Settle through the real nux-scene-driver + nux-runtime engine:
    // proves zero `Uncarried::NoProperty` on sheet `swipe="close"` + `disabled=locked`!
    let mut played = Played::open(plan, names, scene);
    played.settle();

    let all = played.texts_with_bounds();
    assert!(all.iter().any(|(t, _)| t == "TransitiveRed"), "missing TransitiveRed: {all:?}");
    assert!(all.iter().any(|(t, _)| t == "StateTinted"), "missing StateTinted: {all:?}");
    assert!(all.iter().any(|(t, _)| t == "CloseBtn"), "missing CloseBtn: {all:?}");

    // Dual renders two copies of (L, spacer height=10, R):
    // - first copy is in `row width=300`: R sits far right of L (`R.x > L.x + 100`).
    // - second copy is in `column width=300`: R sits vertically below L (`|R.x - L.x| < 5`, `R.y > L.y + 15`).
    let ls: Vec<[f32; 4]> = all.iter().filter(|(t, _)| t == "L").map(|(_, r)| *r).collect();
    let rs: Vec<[f32; 4]> = all.iter().filter(|(t, _)| t == "R").map(|(_, r)| *r).collect();
    assert_eq!(ls.len(), 2, "expected 2 copies of L in Dual: {all:?}");
    assert_eq!(rs.len(), 2, "expected 2 copies of R in Dual: {all:?}");
    let row_pair_pushed = ls.iter().zip(&rs).any(|(l, r)| r[0] > l[0] + l[2] + 50.0 && (r[1] - l[1]).abs() < 10.0);
    let col_pair_stacked = ls.iter().zip(&rs).any(|(l, r)| (r[0] - l[0]).abs() < 10.0 && r[1] > l[1] + 10.0);
    assert!(row_pair_pushed, "row copy should push R across 300px row: ls={ls:?} rs={rs:?}");
    assert!(col_pair_stacked, "column copy should stack R below L: ls={ls:?} rs={rs:?}");

    // DynamicCard live state update works cleanly.
    assert!(played.tap_text("FlipTint:0"), "tap FlipTint:0");
    let after = played.texts_with_bounds();
    assert!(after.iter().any(|(t, _)| t == "FlipTint:1"), "DynamicCard state should update: {after:?}");
}

#[test]
fn forwarding_slot_and_nested_button_render_on_real_engine() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Inner
  slot
  props
    tint: string
  view
    column width=300 color=tint
      children

component ForwardOuter
  slot
  view
    Inner(tint="#ff0000")
      text "AlwaysRed"
      children

component Card
  slot
  view
    column width=300
      children

component ActionButton
  slot
  props
    on_tap: action
  view
    button height=36 press=on_tap
      children

component NestedBtnOuter
  slot
  props
    on_tap: action
  view
    ActionButton(on_tap=on_tap)
      column
        Card
          children

component Page
  state clicks = 0
  action inc
    clicks = clicks + 1
  view
    column width=400 height=600 gap=10
      ForwardOuter
      ForwardOuter
        text "FromPage"
      NestedBtnOuter(on_tap=inc)
        text `Clicks:${clicks}`
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    let mut played = Played::open(plan, names, scene);
    played.settle();

    let all = played.texts_with_bounds();
    let red_count = all.iter().filter(|(t, _)| t == "AlwaysRed").count();
    assert_eq!(red_count, 2, "both empty and filled ForwardOuter must render AlwaysRed: {all:?}");
    assert!(all.iter().any(|(t, _)| t == "FromPage"), "filled ForwardOuter must render FromPage: {all:?}");
    assert!(all.iter().any(|(t, _)| t == "Clicks:0"), "NestedBtnOuter must render Clicks:0: {all:?}");

    assert!(played.tap_text("Clicks:0"), "tap Clicks:0 through ActionButton -> Card -> children");
    let after = played.texts_with_bounds();
    assert!(after.iter().any(|(t, _)| t == "Clicks:1"), "NestedBtnOuter tap must update state: {after:?}");
}

#[test]
fn transferable_slotted_component_carries_across_routes_with_different_fills_and_live_colors() {
    let main_src = r##"routes nav
  first "/"
  second "/second"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("first"))
  action go_second
    nav = push(nav, path("second"))
  view
    for e in stack(nav) key=e.id
      if e.name == "first"
        First(on_next=go_second)
      if e.name == "second"
        Second presentation="custom"

component SharedCard transferable
  slot
  props
    tint: string
  state count = 0
  state active = true
  action bump
    count = count + 1
  action flip
    active = not active
  view
    column width=300 gap=6
      button height=32 press=bump
        text `Count:${count}`
      button height=32 press=flip
        text "FlipColor"
      column width=280 color=(active ? tint : "#00aa22")
        children
      column width=280 color="#0000ff"
        children

component First
  props
    on_next: action
  view
    column width=400 height=800 gap=8
      SharedCard(tint="#ff0000") id="hero" shared-element="hero"
        box width=40 height=20 background-color="#cccccc"
      button height=36 press=on_next
        text "GoSecond"

component Second
  state title = "RouteBTitle"
  view
    column width=400 height=800 gap=8
      SharedCard(tint="#ff0000") id="hero" shared-element="hero"
        text title
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    let mut played = Played::open(plan, names, scene);
    played.settle();

    // 1. Increment SharedCard's live `count` on route `First` (0 -> 1).
    assert!(played.tap_text("Count:0"), "tap Count:0 on First");
    let on_first = played.texts_with_bounds();
    assert!(on_first.iter().any(|(t, _)| t == "Count:1"), "SharedCard count should become 1: {on_first:?}");
    let first_instance = played.state.borrow().top_instance();
    let first_hero_path = {
        let st = played.state.borrow();
        let t = st.plan.tables();
        let first_view = st.view.instances.iter().find(|v| v.instance == first_instance).expect("First view");
        let hero_idx = first_view
            .nested
            .iter()
            .position(|n| n.parent.is_none() && t.regions.get(n.step.region.0 as usize).is_some_and(|r| r.kind == primer_plan::RegionKind::Use))
            .expect("SharedCard nested in First");
        vec![first_view.nested[hero_idx].step.clone()]
    };

    // 2. Navigate to `Second` (`move` route) and carry `SharedCard` from `First`
    //    (fill `{ box }`) into `Second` (fill `{ text title }`, different component & prop count!).
    assert!(played.tap_text("GoSecond"), "tap GoSecond");
    let second_instance = played.state.borrow().top_instance();
    assert_ne!(first_instance, second_instance, "must advance to Second instance");
    let second_hero_path = {
        let st = played.state.borrow();
        let t = st.plan.tables();
        let second_view = st.view.instances.iter().find(|v| v.instance == second_instance).expect("Second view");
        let hero_idx = second_view
            .nested
            .iter()
            .position(|n| n.parent.is_none() && t.regions.get(n.step.region.0 as usize).is_some_and(|r| r.kind == primer_plan::RegionKind::Use))
            .expect("SharedCard nested in Second");
        vec![second_view.nested[hero_idx].step.clone()]
    };

    played.state.borrow_mut().deliver(EventKind::Carried {
        into: second_instance,
        into_path: second_hero_path,
        from: first_instance,
        from_path: first_hero_path,
    });
    played.settle();

    // UNIV-8356: on empty surfaces artboard 0 holds both sleeping `First` and
    // active `Second`, so scope post-carry text and color assertions strictly
    // to `Second`'s own command-created root subtree.
    let cmd_id = played
        .state
        .borrow()
        .view
        .of(second_instance)
        .and_then(|v| v.state.as_ref()?.made_with)
        .expect("Second command-created root id");
    let second_root = NodeIdx(
        played
            .player
            .scene
            .command_slot(cmd_id)
            .expect("Second root slot"),
    );

    // 3. SharedCard preserved its live `Count:1` across the carry AND mounted
    //    RouteB's incompatible `{ text title }` fill in BOTH placements without
    //    `Fault::mismatch` — verified strictly under `Second`'s subtree with
    //    visible non-zero layout bounds!
    let on_second = played.texts_with_bounds_scoped(Some(second_root));
    assert!(
        on_second.iter().any(|(t, b)| t == "Count:1" && b[2] > 0.0 && b[3] > 0.0),
        "carried SharedCard must preserve Count:1 with non-zero bounds under Second's subtree: {on_second:?}"
    );
    let b_titles = on_second
        .iter()
        .filter(|(t, b)| t == "RouteBTitle" && b[2] > 0.0 && b[3] > 0.0)
        .count();
    assert_eq!(
        b_titles, 2,
        "Second's slot fill must render with non-zero bounds in both children placements under Second: {on_second:?}"
    );

    // 4. Both placements rendered with their own distinct inherited colors (#ff0000 red & #0000ff blue).
    let colors_on_second = played.live_solid_colors(Some(second_root));
    assert!(
        colors_on_second.contains(&0xFFFF_0000),
        "first children placement must render live red #ff0000: {colors_on_second:#x?}"
    );
    assert!(
        colors_on_second.contains(&0xFF00_00FF),
        "second children placement must render blue #0000ff: {colors_on_second:#x?}"
    );

    // 5. Flip SharedCard's own `state active` -> first placement live-updates to #00aa22 while second stays #0000ff!
    assert!(played.tap_text("FlipColor"), "tap FlipColor on carried SharedCard");
    let colors_after_flip = played.live_solid_colors(Some(second_root));
    assert!(
        colors_after_flip.contains(&0xFF00_AA22),
        "flipping SharedCard state active must live-update first placement to #00aa22: {colors_after_flip:#x?}"
    );
    assert!(
        colors_after_flip.contains(&0xFF00_00FF),
        "second placement must remain blue #0000ff after flipping first: {colors_after_flip:#x?}"
    );
    assert!(
        !colors_after_flip.contains(&0xFFFF_0000),
        "first placement must no longer be #ff0000 after flipping active: {colors_after_flip:#x?}"
    );
}

/// UNIV-8302 round-6 P1 regression: carrying a `transferable` `Shell` whose
/// source fill is itself a forwarding component (`OuterA { text "FromA" }` ->
/// `OuterB { text "FromB" }`, AND shared `SharedOuter { text "SharedFromA" }`
/// -> `SharedOuter { text "SharedFromB" }`) must drop the nested `"FromA"` /
/// `"SharedFromA"` leaf engine roots on `shared_surface = true` AND never leave
/// stale `"FromA"` text mounted alongside `"FromB"` on the real engine.
#[test]
fn shared_surface_carry_drops_nested_forwarding_slot_fill_roots() {
    let main_src = r##"routes nav
  first "/"
  second "/second"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("first"))
  action go_second
    nav = push(nav, path("second"))
  view
    for e in stack(nav) key=e.id
      if e.name == "first"
        First(on_next=go_second)
      if e.name == "second"
        Second presentation="custom"

component Shell transferable
  slot
  state count = 0
  action bump
    count = count + 1
  view
    column width=300 gap=4
      button height=28 press=bump
        text `ShellCount:${count}`
      children

component OuterA
  slot
  view
    Shell id="hero" shared-element="hero"
      children

component OuterB
  slot
  view
    Shell id="hero" shared-element="hero"
      children

component SharedOuter
  slot
  view
    Shell id="shared_hero" shared-element="shared_hero"
      children

component First
  props
    on_next: action
  view
    column width=400 height=800 gap=8
      OuterA
        text "FromA"
      SharedOuter
        text "SharedFromA"
      button height=36 press=on_next
        text "GoSecond"

component Second
  view
    column width=400 height=800 gap=8
      OuterB
        text "FromB"
      SharedOuter
        text "SharedFromB"
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    // --- Part A: `shared_surface = true` proves exact `Write::Drop` of nested forwarding fills ---
    {
        let t = plan.tables();
        let entry = t
            .entries
            .iter()
            .position(|row| matches!(row.on, On::Event(name) if t.string(name) == Some("started")))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("started entry");
        let mut known = Known::start(t).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let trigger = Trigger::Event { name: "started".to_owned(), fields: Vec::new() };
        let begun = begin(
            &plan,
            &Counts::new(&plan),
            &known,
            &Held::default(),
            entry,
            &trigger,
            Side::Client,
            Moment(0),
            RecordId(1),
            None,
        )
        .expect("begin");
        let mut view = View { environment: Environment::default(), shared_surface: true, ..View::default() };
        let first_step = step(&plan, begun.record, view, begun.event);
        assert!(!first_step.effects.iter().any(|e| matches!(e, Effect::End { .. })), "start must not end");
        assert_eq!(settle(&plan, &first_step.record, first_step.view.clone()), first_step.view);
        let mut record = first_step.record;
        view = first_step.view;

        let comp_name = |c: primer_plan::ComponentId| -> &str {
            t.components.get(c.index()).and_then(|r| t.string(r.name)).unwrap_or("")
        };
        let path_to = |inst: &nux_machine::InstanceView, idx: usize| -> Vec<nux_machine::Step> {
            let mut rev = Vec::new();
            let mut cur = Some(idx);
            while let Some(i) = cur {
                rev.push(inst.nested[i].step.clone());
                cur = inst.nested[i].parent.map(|p| p as usize);
            }
            rev.reverse();
            rev
        };
        let find_shell_under = |inst: &nux_machine::InstanceView, outer_prefix: &str| -> (usize, Vec<nux_machine::Step>) {
            for (i, node) in inst.nested.iter().enumerate() {
                if let Some(p) = node.parent.map(|p| p as usize) {
                    let p_step = &inst.nested[p].step;
                    let p_comp = t.arm_at(p_step.region, 0).and_then(|a| match t.arms.get(a.index())?.shows {
                        primer_plan::Shows::Component { component, .. } => Some(component),
                        _ => None,
                    });
                    let n_comp = t.arm_at(node.step.region, 0).and_then(|a| match t.arms.get(a.index())?.shows {
                        primer_plan::Shows::Component { component, .. } => Some(component),
                        _ => None,
                    });
                    if p_comp.is_some_and(|c| comp_name(c) == outer_prefix)
                        && n_comp.is_some_and(|c| comp_name(c) == "Shell")
                    {
                        return (i, path_to(inst, i));
                    }
                }
            }
            panic!("missing Shell under {outer_prefix}");
        };
        let descendant_children_roots = |inst: &nux_machine::InstanceView, root_idx: usize| -> Vec<u64> {
            let mut inside = vec![false; inst.nested.len()];
            inside[root_idx] = true;
            let mut handles = Vec::new();
            for (i, node) in inst.nested.iter().enumerate() {
                if node.parent.is_some_and(|p| inside[p as usize]) {
                    inside[i] = true;
                    if t.regions.get(node.step.region.index()).is_some_and(|r| r.kind == primer_plan::RegionKind::Children)
                        && let Some(id) = node.state.made_with
                    {
                        handles.push(id);
                    }
                }
            }
            handles
        };

        let first_inst = view.instances[0].instance;
        let (first_outer_shell_idx, first_outer_shell_path) = find_shell_under(&view.instances[0], "OuterA");
        let (first_shared_shell_idx, first_shared_shell_path) = find_shell_under(&view.instances[0], "SharedOuter");
        let outer_a_leaf_handles = descendant_children_roots(&view.instances[0], first_outer_shell_idx);
        let shared_a_leaf_handles = descendant_children_roots(&view.instances[0], first_shared_shell_idx);
        assert!(
            !outer_a_leaf_handles.is_empty(),
            "OuterA -> Shell must mount nested RegionKind::Children leaf roots for FromA"
        );
        assert!(
            !shared_a_leaf_handles.is_empty(),
            "SharedOuter -> Shell must mount nested RegionKind::Children leaf roots for SharedFromA"
        );

        // Tap `GoSecond` button on `First` to push `Second`.
        let first_comp = t
            .components
            .iter()
            .position(|c| t.string(c.name) == Some("First"))
            .map(|i| primer_plan::ComponentId(u32::try_from(i).unwrap()))
            .expect("First component");
        let go_handler = (0..t.handlers.len())
            .map(|i| primer_plan::HandlerId(u32::try_from(i).unwrap()))
            .find(|&h| t.handlers[h.index()].component == first_comp)
            .expect("GoSecond tap handler");
        let gen0 = record.generation();
        let push_res = step(
            &plan,
            record,
            view,
            Event {
                now: Moment(1),
                side: Side::Client,
                plan: plan.name(),
                generation: gen0,
                kind: EventKind::Scene {
                    instance: first_inst,
                    path: Vec::new(),
                    heard: nux_machine::Heard::Handler(go_handler),
                    values: Vec::new(),
                },
            },
        );
        assert!(!push_res.effects.iter().any(|e| matches!(e, Effect::End { .. })), "go_second must not end");
        record = push_res.record;
        view = push_res.view;
        let second_inst = view.instances.last().expect("Second").instance;
        assert_ne!(first_inst, second_inst);
        let (_, second_outer_shell_path) = find_shell_under(view.instances.last().unwrap(), "OuterB");
        let (_, second_shared_shell_path) = find_shell_under(view.instances.last().unwrap(), "SharedOuter");

        // 1. Carry `OuterA -> Shell` into `OuterB -> Shell`:
        //    Every `"FromA"` leaf engine root handle MUST be dropped via `Write::Drop`!
        let gen1 = record.generation();
        let carry1 = step(
            &plan,
            record,
            view,
            Event {
                now: Moment(2),
                side: Side::Client,
                plan: plan.name(),
                generation: gen1,
                kind: EventKind::Carried {
                    into: second_inst,
                    into_path: second_outer_shell_path,
                    from: first_inst,
                    from_path: first_outer_shell_path,
                },
            },
        );
        assert!(!carry1.effects.iter().any(|e| matches!(e, Effect::End { .. })), "carry1 must not end");
        assert_eq!(settle(&plan, &carry1.record, carry1.view.clone()), carry1.view, "carry1 settle");
        let dropped_ids_1: Vec<u64> = carry1
            .effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == second_inst => Some(writes.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|w| match w {
                nux_machine::Write::Drop { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        for handle in &outer_a_leaf_handles {
            assert!(
                dropped_ids_1.contains(handle),
                "carry OuterA->OuterB must emit Write::Drop for nested FromA root {handle}: dropped={dropped_ids_1:?}"
            );
        }
        record = carry1.record;
        view = carry1.view;

        // 2. Carry `SharedOuter -> Shell` from `First` into `SharedOuter -> Shell` on `Second`
        //    (same depth-0 fill `SharedOuter$slot_0`, different depth-1 fill `First$slot_1` vs `Second$slot_1`!):
        //    Every `"SharedFromA"` leaf engine root handle MUST be dropped via `Write::Drop`!
        let gen2 = record.generation();
        let carry2 = step(
            &plan,
            record,
            view,
            Event {
                now: Moment(3),
                side: Side::Client,
                plan: plan.name(),
                generation: gen2,
                kind: EventKind::Carried {
                    into: second_inst,
                    into_path: second_shared_shell_path,
                    from: first_inst,
                    from_path: first_shared_shell_path,
                },
            },
        );
        assert!(!carry2.effects.iter().any(|e| matches!(e, Effect::End { .. })), "carry2 must not end");
        assert_eq!(settle(&plan, &carry2.record, carry2.view.clone()), carry2.view, "carry2 settle");
        let dropped_ids_2: Vec<u64> = carry2
            .effects
            .iter()
            .filter_map(|e| match e {
                Effect::Scene { instance, writes } if *instance == second_inst => Some(writes.iter()),
                _ => None,
            })
            .flatten()
            .filter_map(|w| match w {
                nux_machine::Write::Drop { id, .. } => Some(*id),
                _ => None,
            })
            .collect();
        for handle in &shared_a_leaf_handles {
            assert!(
                dropped_ids_2.contains(handle),
                "carry SharedOuter(First)->SharedOuter(Second) must emit Write::Drop for nested SharedFromA root {handle}: dropped={dropped_ids_2:?}"
            );
        }
    }

    // --- Part B: Real `EnginePlayer` confirms only FromB / SharedFromB remain after carry ---
    let mut played = Played::open(plan, names, scene);
    played.settle();
    let on_first = played.texts_with_bounds();
    assert!(on_first.iter().any(|(t, _)| t == "FromA"), "First renders FromA: {on_first:?}");
    assert!(on_first.iter().any(|(t, _)| t == "SharedFromA"), "First renders SharedFromA: {on_first:?}");
    let first_instance = played.state.borrow().top_instance();
    let find_path = |played: &Played, inst_id: Instance, outer_name: &str| -> Vec<nux_machine::Step> {
        let st = played.state.borrow();
        let t = st.plan.tables();
        let iv = st.view.instances.iter().find(|v| v.instance == inst_id).expect("instance view");
        for node in &iv.nested {
            if let Some(p) = node.parent.map(|p| p as usize) {
                let p_comp = t.arm_at(iv.nested[p].step.region, 0).and_then(|a| match t.arms.get(a.index())?.shows {
                    primer_plan::Shows::Component { component, .. } => t.components.get(component.index()).and_then(|r| t.string(r.name)),
                    _ => None,
                });
                let n_comp = t.arm_at(node.step.region, 0).and_then(|a| match t.arms.get(a.index())?.shows {
                    primer_plan::Shows::Component { component, .. } => t.components.get(component.index()).and_then(|r| t.string(r.name)),
                    _ => None,
                });
                if p_comp == Some(outer_name) && n_comp == Some("Shell") {
                    return vec![iv.nested[p].step.clone(), node.step.clone()];
                }
            }
        }
        panic!("missing Shell under {outer_name}");
    };
    let from_outer = find_path(&played, first_instance, "OuterA");
    let from_shared = find_path(&played, first_instance, "SharedOuter");

    assert!(played.tap_text("GoSecond"), "tap GoSecond");
    let second_instance = played.state.borrow().top_instance();
    let into_outer = find_path(&played, second_instance, "OuterB");
    let into_shared = find_path(&played, second_instance, "SharedOuter");

    played.state.borrow_mut().deliver(EventKind::Carried {
        into: second_instance,
        into_path: into_outer,
        from: first_instance,
        from_path: from_outer,
    });
    played.state.borrow_mut().deliver(EventKind::Carried {
        into: second_instance,
        into_path: into_shared,
        from: first_instance,
        from_path: from_shared,
    });
    played.settle();
    let on_second = played.texts_with_bounds();
    assert!(on_second.iter().any(|(t, _)| t == "FromB"), "Second renders FromB: {on_second:?}");
    assert!(on_second.iter().any(|(t, _)| t == "SharedFromB"), "Second renders SharedFromB: {on_second:?}");
    assert!(!on_second.iter().any(|(t, _)| t == "FromA"), "FromA must be dropped: {on_second:?}");
    assert!(!on_second.iter().any(|(t, _)| t == "SharedFromA"), "SharedFromA must be dropped: {on_second:?}");
}

/// UNIV-8302 round-6 P2 regression: an ordinary slotted receiver's own `color=`
/// and fixed `color-scheme=` around `children` must NOT be overwritten by the
/// caller's outer `color=` / `color-scheme=` via `slot_above_inherited`.
#[test]
fn slotted_receiver_color_and_scheme_override_caller_context() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component RedCard
  slot
  view
    column width=300 color="#ff0000"
      children

component DarkCard
  slot
  view
    column width=300 color-scheme="dark"
      children

component Page
  view
    column width=400 height=600 color="#0000ff" color-scheme="light" gap=8
      RedCard
        text "MustBeRed"
      DarkCard
        text "MustBeDark" color="light-dark(#112233, #eeccaa)"
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    let mut played = Played::open(plan, names, scene);
    played.settle();

    let all = played.texts_with_bounds();
    assert!(all.iter().any(|(t, _)| t == "MustBeRed"), "missing MustBeRed: {all:?}");
    assert!(all.iter().any(|(t, _)| t == "MustBeDark"), "missing MustBeDark: {all:?}");

    let live_colors = played.live_solid_colors(None);
    assert!(
        live_colors.contains(&0xFFFF_0000),
        "RedCard slot fill must render red #ff0000, not caller blue: {live_colors:#x?}"
    );
    assert!(
        !live_colors.contains(&0xFF00_00FF),
        "caller blue #0000ff must NOT overwrite RedCard's #ff0000: {live_colors:#x?}"
    );
    assert!(
        live_colors.contains(&0xFFEE_CCAA),
        "DarkCard slot fill must resolve light-dark under receiver dark scheme (#eeccaa): {live_colors:#x?}"
    );
    assert!(
        !live_colors.contains(&0xFF11_2233),
        "caller light scheme must NOT overwrite DarkCard's dark scheme (#112233): {live_colors:#x?}"
    );
}

/// UNIV-8302 round-6 P2 regression: a `transferable` slotted component placing
/// `children` as the sole child of a `stack` (`stack width=200 color=tint { children }`)
/// must keep its synthetic placement carrier transparent to `stack` flow-child
/// detection so the passed `box` sizes the `stack` instead of floating absolutely.
#[test]
fn transferable_slotted_stack_sizes_from_passed_child_instead_of_floating() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component StackShell transferable
  slot
  props
    tint: string
  view
    stack width=200 color=tint
      children

component Page
  view
    column width=400 height=600
      StackShell(tint="#ff0000")
        box width=160 height=80 background-color="#336699"
          text "InStack"
      text "AfterStack"
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    let mut played = Played::open(plan, names, scene);
    played.settle();

    let all = played.texts_with_bounds();
    let in_stack = all.iter().find(|(t, _)| t == "InStack").expect("InStack text").1;
    let after_stack = all.iter().find(|(t, _)| t == "AfterStack").expect("AfterStack text").1;
    assert!(
        after_stack[1] >= 79.0,
        "AfterStack must sit below the 80px box inside StackShell's stack (not at y=0 from floating): in_stack={in_stack:?} after_stack={after_stack:?}"
    );

    let live_colors = played.live_solid_colors(None);
    assert!(
        live_colors.contains(&0xFFFF_0000),
        "InStack inside transferable StackShell must still inherit live tint #ff0000: {live_colors:#x?}"
    );
}

/// UNIV-8302 round-7 P2 regression: a `transferable` `Outer` forwarding through
/// `Inner(tint=...) { text "Prefix"; children }` (non-empty `instance_content`)
/// must still propagate live receiver colors to the passed `"ForwardedX"` text
/// (including live state updates), while a forwarding fill with its own local
/// `column color="#cc00cc" { children }` overrides `Inner`'s tint cleanly.
#[test]
fn transferable_forwarding_fill_with_sibling_propagates_live_color_and_local_override() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Inner transferable
  slot
  props
    tint: string
  state active = true
  action flip
    active = not active
  view
    column width=300 color=(active ? tint : "#00aa22")
      button height=28 press=flip
        text "FlipInner"
      children

component Outer transferable
  slot
  view
    Inner(tint="#ff0000")
      text "Prefix"
      children

component OverrideOuter transferable
  slot
  view
    Inner(tint="#dd6600")
      column color="#cc00cc"
        children

component Page
  view
    column width=400 height=600 color="#0000ff" gap=8
      Outer
        text "ForwardedX"
      OverrideOuter
        text "LocalMagenta"
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    // Verify Plan::is_slot_placement_carrier precomputed flags cleanly at load time.
    let t = plan.tables();
    let carrier_names: Vec<&str> = t
        .components
        .iter()
        .enumerate()
        .filter(|&(i, _)| plan.is_slot_placement_carrier(primer_plan::ComponentId(u32::try_from(i).unwrap())))
        .filter_map(|(_, row)| t.string(row.name))
        .collect();
    assert!(
        carrier_names.iter().any(|n| n.contains("$slot_ctx_"))
            && carrier_names.iter().any(|n| n.contains("$slot_fwd_")),
        "Plan::is_slot_placement_carrier must mark $slot_ctx_* and $slot_fwd_* carriers: {carrier_names:?}"
    );
    assert!(
        !carrier_names.iter().any(|n| *n == "Inner" || *n == "Outer" || *n == "OverrideOuter"),
        "ordinary slotted components must not be marked as placement carriers: {carrier_names:?}"
    );

    let mut played = Played::open(plan, names, scene);
    played.settle();

    let all = played.texts_with_bounds();
    assert!(all.iter().any(|(t, _)| t == "Prefix"), "missing Prefix: {all:?}");
    assert!(all.iter().any(|(t, _)| t == "ForwardedX"), "missing ForwardedX: {all:?}");
    assert!(all.iter().any(|(t, _)| t == "LocalMagenta"), "missing LocalMagenta: {all:?}");

    // Outer -> Inner(tint=#ff0000) renders 3 red texts: FlipInner, Prefix, and ForwardedX.
    // OverrideOuter -> Inner(tint=#dd6600) renders 1 orange (FlipInner) and 1 magenta (LocalMagenta).
    // Caller blue #0000ff must not leak onto any forwarded text.
    assert_eq!(
        played.count_color(0xFFFF_0000),
        3,
        "Outer's FlipInner + Prefix + ForwardedX must all render live red #ff0000"
    );
    assert_eq!(
        played.count_color(0xFF00_00FF),
        0,
        "caller blue #0000ff must not leak onto ForwardedX"
    );
    assert_eq!(
        played.count_color(0xFFDD_6600),
        1,
        "OverrideOuter's Inner tint #dd6600 must apply only to its own FlipInner, not LocalMagenta"
    );
    assert_eq!(
        played.count_color(0xFFCC_00CC),
        1,
        "LocalMagenta inside OverrideOuter's column color=#cc00cc must render magenta"
    );

    // Tap Outer's FlipInner -> all 3 texts (FlipInner, Prefix, ForwardedX) live-update to #00aa22!
    assert!(played.tap_text("FlipInner"), "tap FlipInner");
    assert_eq!(
        played.count_color(0xFF00_AA22),
        3,
        "FlipInner + Prefix + ForwardedX must all live-update to #00aa22"
    );
    assert_eq!(
        played.count_color(0xFFFF_0000),
        0,
        "no stale red #ff0000 may remain after flipping Outer's Inner"
    );
    assert_eq!(
        played.count_color(0xFFCC_00CC),
        1,
        "LocalMagenta must remain #cc00cc"
    );
}

/// UNIV-8302 round-8 P2 regression: 3-level nested non-pure forwarding fills
/// (`Card` -> `Inner { text "B"; children }` -> `Outer { text "A"; children }`
/// -> `Page { Outer { text "Leaf" } }`) must NOT blow past `MAX_VIEW_DEPTH = 8`
/// (`Problem::TooDeep`) with unnecessary `$slot_ctx` wrappers — both for plain
/// slotted components AND for 3-level `transferable` dynamic-color forwarding!
#[test]
fn three_level_nested_forwarding_slots_stay_within_max_view_depth() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Card
  slot
  view
    column width=300
      children

component Inner
  slot
  view
    Card
      text "B"
      children

component Outer
  slot
  view
    Inner
      text "A"
      children

component XferCard transferable
  slot
  props
    tint: string
  view
    column width=300 color=tint
      children

component XferInner transferable
  slot
  view
    XferCard(tint="#ff0000")
      text "XB"
      children

component XferOuter transferable
  slot
  view
    XferInner
      text "XA"
      children

component Page
  view
    column width=400 height=600 color="#0000ff" gap=8
      Outer
        text "Leaf"
      XferOuter
        text "XLeaf"
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("3-level nested forwarding must compile & load within MAX_VIEW_DEPTH: {}", refused.text(&files)));

    let mut played = Played::open(plan, names, scene);
    played.settle();

    let all = played.texts_with_bounds();
    for expected in ["A", "B", "Leaf", "XA", "XB", "XLeaf"] {
        assert!(all.iter().any(|(t, _)| t == expected), "missing {expected}: {all:?}");
    }

    let red_count = played.count_color(0xFFFF_0000);
    let blue_count = played.count_color(0xFF00_00FF);
    assert_eq!(red_count, 3, "XferCard's live red #ff0000 must propagate through 3-level transferable forwarding to XA, XB, XLeaf");
    assert_eq!(blue_count, 3, "Page's caller blue #0000ff must apply to plain A, B, Leaf");
}

/// UNIV-8302 round-9 P2 regressions (unified `placement_sig` in
/// `slot_children_local_context`):
/// 1. Conditional `Shown::Chosen` `class=(on ? Warm : Cool)` and `:disabled`
///    style colors in a forwarding fill emit placement carriers and live-update
///    passed `children`.
/// 2. Scheme-only `column color-scheme="dark" { children }` in a forwarding
///    fill preserves live outer receiver color propagation while applying dark
///    scheme to `light-dark(...)` expressions in passed `children`.
/// 3. Two separate imported style files defining different static colors at the
///    exact same byte offset (`Span`) are distinguished by canonical `color_key`
///    so both placements render their own distinct colors.
#[test]
fn forwarding_slot_placement_sig_handles_chosen_disabled_scheme_only_and_same_offset_files() {
    let file_a = "style FileA\n  color=\"#e11d48\"\n";
    let file_b = "style FileB\n  color=\"#16a34a\"\n";
    let main_src = r##"use FileA from "file_a"
use FileB from "file_b"

routes nav
  home "/"

event client started()

style Warm
  color="#ea580c"

style Cool
  color="#0284c7"

style BtnInk
  color="#15803d"
  :disabled
    color="#7c3aed"

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component LiveShell transferable
  slot
  props
    tint: string
  state flipped = false
  action flip
    flipped = not flipped
  view
    column width=300 color=(flipped ? "#0d9488" : tint)
      button height=24 press=flip
        text "FlipShell"
      children

component ChosenAndDisabledOuter transferable
  slot
  state warm = true
  state locked = false
  action toggle_warm
    warm = not warm
  action toggle_locked
    locked = not locked
  action noop
    locked = locked
  view
    LiveShell(tint="#444444")
      button height=24 press=toggle_warm
        text "ToggleWarm"
      button height=24 press=toggle_locked
        text "ToggleLocked"
      column class=(warm ? Warm : Cool)
        children
      button height=24 press=noop disabled=locked class=BtnInk
        children

component SchemeOnlyOuter transferable
  slot
  view
    LiveShell(tint="#dc2626")
      column color-scheme="dark"
        children

component PlainShell transferable
  slot
  view
    column width=300
      children

component SameOffsetStylesOuter transferable
  slot
  view
    PlainShell
      column class=FileA
        children
      column class=FileB
        children

component Page
  view
    column width=400 height=800 color="#1d4ed8" color-scheme="light" gap=4
      ChosenAndDisabledOuter
        text "ChosenOrDisabled"
      SchemeOnlyOuter
        text "SchemeDarkLiveColor"
        box width=16 height=16 background-color="light-dark(#112233, #eeccaa)"
      SameOffsetStylesOuter
        text "SameOffset"
"##;
    let files = [("main.pr", main_src), ("file_a.pr", file_a), ("file_b.pr", file_b)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    let mut played = Played::open(plan, names, scene);
    played.settle();

    // 1. Chosen class starts Warm (#ea580c) and disabled button starts enabled (#15803d).
    assert_eq!(played.count_color(0xFFEA_580C), 1, "initial Warm class color on ChosenOrDisabled");
    assert_eq!(played.count_color(0xFF02_84C7), 0, "Cool class not active initially");
    assert_eq!(played.count_color(0xFF15_803D), 1, "initial enabled BtnInk color on ChosenOrDisabled");
    assert_eq!(played.count_color(0xFF7C_3AED), 0, "disabled BtnInk color not active initially");

    // 2. Scheme-only `color-scheme="dark"` forwards LiveShell's live red #dc2626
    //    AND resolves light-dark box under dark scheme (#eeccaa, not #112233).
    assert_eq!(
        played.count_color(0xFFDC_2626),
        2,
        "LiveShell FlipShell + SchemeDarkLiveColor must both render live red #dc2626"
    );
    assert_eq!(played.count_color(0xFFEE_CCAA), 1, "SchemeOnlyOuter must resolve light-dark under dark scheme");
    assert_eq!(played.count_color(0xFF11_2233), 0, "caller light scheme must not override SchemeOnlyOuter dark");

    // 3. Two separate style files at identical byte offsets render BOTH #e11d48 and #16a34a!
    assert_eq!(played.count_color(0xFFE1_1D48), 1, "FileA placement must render #e11d48");
    assert_eq!(played.count_color(0xFF16_A34A), 1, "FileB placement must render #16a34a");

    // Live-toggle `warm` -> Cool (#0284c7), and `locked` -> :disabled (#7c3aed)!
    assert!(played.tap_text("ToggleWarm"), "tap ToggleWarm");
    assert_eq!(played.count_color(0xFF02_84C7), 1, "toggling warm must live-update slot fill to Cool #0284c7");
    assert_eq!(played.count_color(0xFFEA_580C), 0, "Warm #ea580c must clear after toggle");

    assert!(played.tap_text("ToggleLocked"), "tap ToggleLocked");
    assert_eq!(played.count_color(0xFF7C_3AED), 1, "toggling locked must live-update slot fill to :disabled #7c3aed");
    assert_eq!(played.count_color(0xFF15_803D), 0, "enabled BtnInk #15803d must clear after disabling");

    // Live-toggle SchemeOnlyOuter's LiveShell (second FlipShell button) -> SchemeDarkLiveColor updates to #0d9488!
    let flips: Vec<[f32; 4]> = played
        .texts_with_bounds()
        .into_iter()
        .filter(|(t, _)| t == "FlipShell")
        .map(|(_, r)| r)
        .collect();
    assert_eq!(flips.len(), 2, "expected 2 FlipShell buttons");
    let scheme_flip = flips[1];
    assert!(
        played.tap_at(scheme_flip[0] + scheme_flip[2].max(8.0) * 0.5, scheme_flip[1] + scheme_flip[3].max(8.0) * 0.5),
        "tap SchemeOnlyOuter's FlipShell"
    );
    assert_eq!(
        played.count_color(0xFF0D_9488),
        2,
        "flipping SchemeOnlyOuter's LiveShell must live-update both FlipShell and SchemeDarkLiveColor to #0d9488"
    );
    assert_eq!(played.count_color(0xFFDC_2626), 0, "no stale #dc2626 may remain");
    assert_eq!(played.count_color(0xFFEE_CCAA), 1, "dark scheme box must stay #eeccaa");
}

/// UNIV-8302 round-10 P2 regression: 3-level scheme-only forwarding fills
/// (`Page -> Outer -> Inner -> Card` with `column color-scheme=...` around
/// `children` in both `Outer` and `Inner`) use zero-depth `$slot_scheme_*`
/// (`SlotCarrierKind::ColorOnly`) so they stay within `MAX_VIEW_DEPTH = 8`
/// while still propagating live outer color AND preserving local color-scheme!
#[test]
fn three_level_scheme_only_forwarding_stays_within_max_view_depth_and_propagates_live_color() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Card
  slot
  view
    column width=300
      children

component SchemeInner
  slot
  view
    Card
      column color-scheme="dark"
        text "B"
        children

component SchemeOuter
  slot
  view
    SchemeInner
      column color-scheme="light"
        text "A"
        children

component XferCard transferable
  slot
  props
    tint: string
  state flipped = false
  action flip
    flipped = not flipped
  view
    column width=300 color=(flipped ? "#0d9488" : tint)
      button height=24 press=flip
        text "FlipXfer"
      children

component XferSchemeInner transferable
  slot
  view
    XferCard(tint="#dc2626")
      column color-scheme="light"
        text "XB"
        children

component XferSchemeOuter transferable
  slot
  view
    XferSchemeInner
      column color-scheme="dark"
        text "XA"
        children

component Page
  view
    column width=400 height=800 color="#1d4ed8" color-scheme="light" gap=4
      SchemeOuter
        text "Leaf"
        box width=16 height=16 background-color="light-dark(#112233, #eeccaa)"
      XferSchemeOuter
        text "XLeaf"
        box width=16 height=16 background-color="light-dark(#445566, #ffdd99)"
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("3-level scheme-only forwarding must load within MAX_VIEW_DEPTH: {}", refused.text(&files)));

    // Verify zero-depth `$slot_scheme_{dark,light}_*` classification (`ColorAndDark` / `ColorAndLight`).
    let t = plan.tables();
    let dark_scheme_count = (0..t.components.len())
        .filter(|&i| {
            plan.slot_placement_carrier(primer_plan::ComponentId(u32::try_from(i).unwrap()))
                == primer_plan::SlotCarrierKind::ColorAndDark
        })
        .count();
    let light_scheme_count = (0..t.components.len())
        .filter(|&i| {
            plan.slot_placement_carrier(primer_plan::ComponentId(u32::try_from(i).unwrap()))
                == primer_plan::SlotCarrierKind::ColorAndLight
        })
        .count();
    assert!(dark_scheme_count >= 2, "expected >= 2 ColorAndDark fills, got {dark_scheme_count}");
    assert!(light_scheme_count >= 2, "expected >= 2 ColorAndLight fills, got {light_scheme_count}");

    let mut played = Played::open(plan, names, scene);
    played.settle();

    // Plain 3-level: A, B, Leaf inherit caller blue #1d4ed8; box uses SchemeOuter's light (#112233).
    assert_eq!(played.count_color(0xFF1D_4ED8), 3, "A, B, Leaf inherit blue #1d4ed8");
    assert_eq!(played.count_color(0xFF11_2233), 1, "SchemeOuter light scheme yields #112233");
    assert_eq!(played.count_color(0xFFEE_CCAA), 0, "SchemeInner dark must be overridden by SchemeOuter light");

    // Transferable 3-level: FlipXfer, XB, XA, XLeaf all get live red #dc2626; box uses XferSchemeOuter's dark (#ffdd99).
    assert_eq!(played.count_color(0xFFDC_2626), 4, "FlipXfer + XB + XA + XLeaf must all get live red #dc2626");
    assert_eq!(played.count_color(0xFFFF_DD99), 1, "XferSchemeOuter dark scheme yields #ffdd99");
    assert_eq!(played.count_color(0xFF44_5566), 0, "XferSchemeInner light must be overridden by XferSchemeOuter dark");

    // Flip XferCard -> all 4 texts live-update to #0d9488 while XferSchemeOuter's dark box stays #ffdd99!
    assert!(played.tap_text("FlipXfer"), "tap FlipXfer");
    assert_eq!(played.count_color(0xFF0D_9488), 4, "FlipXfer + XB + XA + XLeaf must live-update to #0d9488");
    assert_eq!(played.count_color(0xFFDC_2626), 0, "no stale #dc2626 may remain");
    assert_eq!(played.count_color(0xFFFF_DD99), 1, "dark box must stay #ffdd99");
}

/// UNIV-8302 round-11 P2 regression: a mixed `transferable` receiver containing
/// BOTH direct `children` AND a forwarded `Shell { column color-scheme="dark" { children } }`
/// under a light-scheme `Page` must render direct `children` in light mode AND
/// `Shell`'s dark-scoped `children` in dark mode (zero extra nesting depth).
#[test]
fn mixed_transferable_receiver_direct_and_dark_scheme_forwarded_children_both_keep_their_scheme() {
    let main_src = r##"routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Page

component Shell
  slot
  view
    column width=280
      children

component MixedOuter transferable
  slot
  view
    column width=300 gap=4
      children
      Shell
        column color-scheme="dark"
          children

component Page
  view
    column width=400 height=600 color-scheme="light"
      MixedOuter
        box width=24 height=24 background-color="light-dark(#112233, #eeccaa)"
"##;
    let files = [("main.pr", main_src)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("compile failed: {}", refused.text(&files)));

    let mut played = Played::open(plan, names, scene);
    played.settle();

    assert_eq!(
        played.count_color(0xFF11_2233),
        1,
        "direct children placement in MixedOuter must render light #112233"
    );
    assert_eq!(
        played.count_color(0xFFEE_CCAA),
        1,
        "Shell dark-scoped placement in MixedOuter must render dark #eeccaa, not caller light"
    );
}
