//! Headless real-engine parity tests for lifting U1–U4 under `SceneFileGate::Use`
//! (UNIV-7604, UNIV-8183) and `UNIV-8299` P1/P2 follow-ups:
//! - U1: clashing screen-reader hiding on placed `use` sites via synthetic
//!   `inherited.hidden` prop
//! - U2: `transition=` on placed `use` sites via deduplicated inert template
//!   `PropertyTransition` objects activated per site via `site_constants`
//! - U3: multi-root components starting with `if`/`match` placed inside `stack`
//! - U4: components with top-level `use` (direct or inside top-level `if`/`match`)
//!   forwarding `inherited.hidden` and `inherited.stack`
//! - UNIV-8299 P1: per-artboard `shared_defs` caching of parentless trailing
//!   objects (interpolators) so repeated arm toggles never leak
//! - UNIV-8299 P2: suppressing overridden root `PropertyTransition`s on placed
//!   uses without a site `transition=`
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ComponentId, On, Plan, RowId, SceneNames, Value};
use nux_scene_driver::{Operation, surface_operations};
use primer_plan::SceneAsset;
use nux::engine::motion::{TYPE_CUBIC_EASE_INTERPOLATOR, TYPE_SPRING_INTERPOLATOR};
use nux::engine::{
    CommandRecord, CommandStream, EngineDriver, EngineDriverRound, EngineFile, EnginePlayer,
    EngineStepInput, EngineWriter, NodeFlags, NodeIdx, NodeKind, SemanticNodeSnapshot,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "cmd-use-subcases", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

const DISABLED: u32 = 1 << 6;
const CHECK_STATE: u32 = 0b11 << 2;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Spoken {
    role: &'static str,
    label: String,
    disabled: bool,
    checked: bool,
}

struct MachineState {
    plan: Plan,
    names: SceneNames,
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
            .position(|e| matches!(e.on, On::Event(name) if t.string(name) == Some("opened")))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("opened entry");
        let mut known = Known::start(t).expect("known");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: Value::Bool(true),
                changed: Moment(0),
                became_true: Some(Moment(0)),
            });
        }
        let trigger = Trigger::Event { name: "opened".to_owned(), fields: Vec::new() };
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
        let mut this = Self {
            plan,
            names,
            record: Some(begun.record),
            view: View { environment: Environment::default(), shared_surface: true, ..View::default() },
            pending: Vec::new(),
        };
        this.deliver(begun.event.kind);
        this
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
        let stepped = step(&self.plan, record, std::mem::take(&mut self.view), event);
        self.record = Some(stepped.record);
        self.view = stepped.view;
        for effect in &stepped.effects {
            if let Effect::Scene { writes, .. } = effect {
                self.pending.extend(surface_operations(writes).expect("surface operations"));
            }
        }
    }

    fn top(&self) -> (Instance, ComponentId) {
        let stack = self.record.as_ref().expect("record").stack();
        let entry = stack.last().expect("presented");
        let comp = match entry.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        };
        (entry.instance, comp)
    }

    fn tap_button(&mut self, id: &str) {
        let (instance, comp) = self.top();
        let obj = self.names.object(comp, id).unwrap_or_else(|| panic!("no object {id:?}"));
        let t = self.plan.tables();
        let handler = t
            .handlers
            .iter()
            .enumerate()
            .find_map(|(i, h)| {
                (h.component == comp && h.object == obj && t.string(h.event) == Some("tap"))
                    .then(|| primer_plan::HandlerId(u32::try_from(i).unwrap()))
            })
            .unwrap_or_else(|| panic!("no tap handler on {id:?}"));
        self.deliver(EventKind::Scene {
            instance,
            path: Vec::new(),
            heard: nux_machine::Heard::Handler(handler),
            values: Vec::new(),
        });
    }
}

struct Driver {
    state: Rc<RefCell<MachineState>>,
    interpolators: Rc<RefCell<(usize, usize)>>,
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
            if let Operation::Commands { buffer, .. } = &op {
                let stream = CommandStream::validate(buffer).expect("valid command buffer");
                let mut counts = self.interpolators.borrow_mut();
                for record in stream.iter() {
                    if let (_, CommandRecord::Create { kind, .. }) = record {
                        if kind == TYPE_CUBIC_EASE_INTERPOLATOR {
                            counts.0 += 1;
                        } else if kind == TYPE_SPRING_INTERPOLATOR {
                            counts.1 += 1;
                        }
                    }
                }
            }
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
    interpolators: Rc<RefCell<(usize, usize)>>,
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
        let interpolators = Rc::new(RefCell::new((0usize, 0usize)));
        player.set_driver(Some(Box::new(Driver {
            state: state.clone(),
            interpolators: interpolators.clone(),
        })));
        let mut played = Self { _factory: factory, _file: file, player, state, interpolators };
        played.step_by(0.0);
        played
    }

    fn step_by(&mut self, seconds: f32) {
        self.player
            .step(&EngineStepInput { dt: seconds, ..EngineStepInput::default() })
            .expect("engine player step");
    }

    fn tap(&mut self, id: &str) {
        self.state.borrow_mut().tap_button(id);
        self.step_by(0.0);
    }

    fn find_awake_slot(&self, id: &str) -> u32 {
        let scene = &self.player.scene;
        let hidden_flags = NodeFlags(
            NodeFlags::ASLEEP.0
                | NodeFlags::COLLAPSED.0
                | NodeFlags::HIDDEN_IN_PLACE.0
                | NodeFlags::LEAVING.0,
        );
        let mut fallback = None;
        for idx in 0..scene.tree.slot_count() {
            let node = NodeIdx(idx as u32);
            if !scene.tree.is_idx_alive(node)
                || scene.tree.any_in_ancestry_has_flag(node, hidden_flags)
            {
                continue;
            }
            if scene.node_name(node) == Some(id) {
                if scene.tree.kind(node) == NodeKind::Box {
                    return idx as u32;
                }
                if fallback.is_none() {
                    fallback = Some(idx as u32);
                }
            }
        }
        fallback.unwrap_or_else(|| panic!("no awake LayoutComponent with id {id:?}"))
    }

    fn bounds(&self, id: &str) -> [f32; 4] {
        common::layout_rect(&self.player.scene, self.find_awake_slot(id))
            .unwrap_or_else(|| panic!("no layout rect for {id:?}"))
    }

    fn width(&self, id: &str) -> f32 {
        self.bounds(id)[2]
    }

    fn height(&self, id: &str) -> f32 {
        self.bounds(id)[3]
    }

    fn solid_color(&self, id: &str) -> u32 {
        common::solid_color_in_subtree(&self.player.scene, self.find_awake_slot(id))
            .unwrap_or_else(|| panic!("no SolidColor found under {id:?}"))
    }

    fn read_aloud(&self) -> Vec<Spoken> {
        let nodes = common::semantic_snapshot(&self.player);
        fn visit(nodes: &[SemanticNodeSnapshot], parent: u32, spoken: &mut Vec<Spoken>) {
            let mut children: Vec<&SemanticNodeSnapshot> =
                nodes.iter().filter(|node| node.parent_id == parent).collect();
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
                    other => panic!("unexpected semantic role: {other}"),
                };
                if let Some(role) = role {
                    let checked = (node.state_flags & CHECK_STATE) >> CHECK_STATE.trailing_zeros() == 1;
                    spoken.push(Spoken {
                        role,
                        label: node.label.clone(),
                        disabled: node.state_flags & DISABLED != 0,
                        checked,
                    });
                }
                visit(nodes, node.semantic_id, spoken);
            }
        }
        let mut spoken = Vec::new();
        visit(&nodes, 0, &mut spoken);
        spoken
    }

    fn interpolator_count(&self) -> (usize, usize) {
        *self.interpolators.borrow()
    }

    fn live_object_count(&self) -> usize {
        self.player.scene.tree.live_count()
    }
}

const MAIN: &str = r##"use Page from "page"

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

fn assert_no_hosts(_plan: &Plan, scene: &Scene, _names: &[&str]) {
    assert!(scene.file.is_empty(), "empty-surface compile should emit zero .riv bytes");
    assert!(
        scene.addresses.components().iter().all(|c| {
            c.artboard == 0
                && c.global == 0
                && c.objects().is_empty()
                && c.properties().is_empty()
                && c.handlers().is_empty()
                && c.arms().is_empty()
                && c.hosts().is_empty()
                && c.fields().is_empty()
        }),
        "empty-surface compile should emit zero scene-file hosts/artboards: {:?}",
        scene.addresses.components()
    );
}

fn assert_close(label: &str, a: f32, b: f32, eps: f32) {
    assert!((a - b).abs() <= eps, "{label}: {a} vs {b} (diff {})", (a - b).abs());
}

/// U1 (`clashing_hiding`, UNIV-8183): placed uses hidden statically or
/// dynamically over components whose own roots also have static or dynamic
/// screen-reader hiding match the host route identically across every
/// combination, with zero hosts.
#[test]
fn u1_clashing_hiding_matches_host_route_with_zero_hosts() {
    let self_dyn = r##"component SelfDyn
  props
    hide_self: boolean

  view
    box role="image" label=(hide_self ? "" : "DynLeaf") width=60 height=24
      text "DynText" font-size=12
"##;
    let self_static = r##"component SelfStatic
  view
    box role="image" width=60 height=24
      text "StaticHidden" font-size=12
"##;
    let page = r##"use SelfDyn from "self_dyn"
use SelfStatic from "self_static"

component Page
  state hide_parent = false
  state hide_child = false

  action flip_parent
    hide_parent = not hide_parent

  action flip_child
    hide_child = not hide_child

  view
    column gap=6 padding=8
      row gap=4
        button press=flip_parent height=24 id="btn_parent"
          text "Parent" font-size=12
        button press=flip_child height=24 id="btn_child"
          text "Child" font-size=12
      box role=(hide_parent ? "image" : "group") label="DynWrap"
        SelfDyn(hide_self=hide_child)
        SelfStatic
      box role="image" label="StaticWrap"
        SelfDyn(hide_self=hide_child)
      box
        SelfDyn(hide_self=hide_child)
"##;
    let inline = r##"component Page
  state hide_parent = false
  state hide_child = false

  action flip_parent
    hide_parent = not hide_parent

  action flip_child
    hide_child = not hide_child

  view
    column gap=6 padding=8
      row gap=4
        button press=flip_parent height=24 id="btn_parent"
          text "Parent" font-size=12
        button press=flip_child height=24 id="btn_child"
          text "Child" font-size=12
      box role=(hide_parent ? "image" : "group") label="DynWrap"
        box role="image" label=(hide_child ? "" : "DynLeaf") width=60 height=24
          text "DynText" font-size=12
        box role="image" width=60 height=24
          text "StaticHidden" font-size=12
      box role="image" label="StaticWrap"
        box role="image" label=(hide_child ? "" : "DynLeaf") width=60 height=24
          text "DynText" font-size=12
      box
        box role="image" label=(hide_child ? "" : "DynLeaf") width=60 height=24
          text "DynText" font-size=12
"##;
    let files = [
        ("main.pr", MAIN),
        ("page.pr", page),
        ("self_dyn.pr", self_dyn),
        ("self_static.pr", self_static),
    ];
    let inline_files = [("main.pr", MAIN), ("page.pr", inline)];
    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&cmd_plan, &cmd_scene, &["Page", "SelfDyn", "SelfStatic"]);

    let (inl_plan, inl_names, inl_scene) =
        compile_with_scene(&inline_files, "main", &HEADER)
            .unwrap_or_else(|r| panic!("{}", r.text(&inline_files)));

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);
    let mut inl = Played::open(inl_plan, inl_names, inl_scene);

    assert_eq!(cmd.read_aloud(), inl.read_aloud(), "initial (false, false)");
    for (label, btn) in [
        ("flip child -> (false, true)", "btn_child"),
        ("flip parent -> (true, true)", "btn_parent"),
        ("flip child -> (true, false)", "btn_child"),
        ("flip parent -> (false, false)", "btn_parent"),
    ] {
        cmd.tap(btn);
        inl.tap(btn);
        assert_eq!(cmd.read_aloud(), inl.read_aloud(), "{label}");
    }
}

/// U2 (`transition=` on a placed `use`): site `transition=` (cubic, spring +
/// delay, multiple sites of one component with different transitions, and site
/// `transition=` overriding lent root `transition=` while preserving non-lent
/// root transitions) matches the host route frame-by-frame with zero hosts.
#[test]
fn u2_use_site_transitions_match_host_route_with_zero_hosts() {
    let card = r##"component Card
  view
    box width=100 height=40 background-color="#3b82f6"
      text "Card" font-size=12
"##;
    let root_tr = r##"component RootTr
  props
    inner_wide: boolean
    accent: boolean

  view
    box width=(inner_wide ? 220 : 100) height=40 background-color=(accent ? "#ef4444" : "#3b82f6") transition="all 400ms linear"
      text "RootTr" font-size=12
"##;
    let page = r##"use Card from "card"
use RootTr from "root_tr"

component Page
  state wide = false
  state tall = false
  state inner_wide = false
  state accent = false

  action go
    wide = not wide
    tall = not tall
    inner_wide = not inner_wide
    accent = not accent

  view
    column gap=6 padding=8
      button press=go height=24 id="btn_go"
        text "Go" font-size=12
      Card width=(wide ? 240 : 100) transition="width 400ms cubic-bezier(0.25, 0.1, 0.25, 1)" id="site_cubic"
      Card width=(wide ? 240 : 100) id="site_snap"
      Card height=(tall ? 120 : 40) transition="height 300ms -primer-spring(0.3) 50ms" id="site_spring"
      RootTr(inner_wide=inner_wide, accent=accent) transition="width 100ms linear" id="site_override_root"
"##;
    let inline = r##"component Page
  state wide = false
  state tall = false
  state inner_wide = false
  state accent = false

  action go
    wide = not wide
    tall = not tall
    inner_wide = not inner_wide
    accent = not accent

  view
    column gap=6 padding=8
      button press=go height=24 id="btn_go"
        text "Go" font-size=12
      box width=(wide ? 240 : 100) height=40 background-color="#3b82f6" transition="width 400ms cubic-bezier(0.25, 0.1, 0.25, 1)" id="site_cubic"
        text "Card" font-size=12
      box width=(wide ? 240 : 100) height=40 background-color="#3b82f6" id="site_snap"
        text "Card" font-size=12
      box width=100 height=(tall ? 120 : 40) background-color="#3b82f6" transition="height 300ms -primer-spring(0.3) 50ms" id="site_spring"
        text "Card" font-size=12
      box width=(inner_wide ? 220 : 100) height=40 background-color=(accent ? "#ef4444" : "#3b82f6") transition="all 400ms linear, width 100ms linear" id="site_override_root"
        text "RootTr" font-size=12
"##;
    let files = [
        ("main.pr", MAIN),
        ("page.pr", page),
        ("card.pr", card),
        ("root_tr.pr", root_tr),
    ];
    let inline_files = [("main.pr", MAIN), ("page.pr", inline)];
    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&cmd_plan, &cmd_scene, &["Page", "Card", "RootTr"]);

    let (inl_plan, inl_names, inl_scene) =
        compile_with_scene(&inline_files, "main", &HEADER)
            .unwrap_or_else(|r| panic!("{}", r.text(&inline_files)));

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);
    let mut inl = Played::open(inl_plan, inl_names, inl_scene);

    cmd.tap("btn_go");
    inl.tap("btn_go");

    // Immediately after tap (0ms): `site_snap` snaps to 240, eased sites still near start.
    assert_close("snap width at 0ms", cmd.width("site_snap"), 240.0, 0.1);
    assert_close("cubic width at 0ms vs inline", cmd.width("site_cubic"), inl.width("site_cubic"), 0.5);

    // Step through intermediate frames and check parity with inline route.
    for (idx, dt) in [(1, 0.05), (2, 0.05), (3, 0.10), (4, 0.25), (5, 0.30)] {
        cmd.step_by(dt);
        inl.step_by(dt);
        assert_close(&format!("step {idx}: site_cubic width"), cmd.width("site_cubic"), inl.width("site_cubic"), 1.0);
        assert_close(&format!("step {idx}: site_snap width"), cmd.width("site_snap"), inl.width("site_snap"), 0.5);
        assert_close(&format!("step {idx}: site_spring height"), cmd.height("site_spring"), inl.height("site_spring"), 1.5);
        assert_close(&format!("step {idx}: site_override_root width"), cmd.width("site_override_root"), inl.width("site_override_root"), 1.0);
        assert_eq!(
            cmd.solid_color("site_override_root"),
            inl.solid_color("site_override_root"),
            "step {idx}: non-lent root background-color transition preserved"
        );
    }
    // Verify the site's 100ms transition finished well before 400ms and the cubic eased cleanly.
    assert_close("settled site_cubic width", cmd.width("site_cubic"), 240.0, 0.5);
    assert_close("settled site_spring height", cmd.height("site_spring"), 120.0, 0.5);
    assert_close("settled site_override_root width", cmd.width("site_override_root"), 220.0, 0.5);
}

/// U3 (multi-root component with leading `if`/`match` inside `stack`): placed
/// directly with zero hosts, matching writing the same nodes inline in `stack`.
#[test]
fn u3_multi_root_leading_choice_in_stack_matches_inline_with_zero_hosts() {
    let badge = r##"component Badge
  props
    mode: option<string>

  view
    match mode
      case some(v)
        box width=24 height=12 background-color="#ef4444"
          text v font-size=10
      case none
        box width=36 height=14 background-color="#f59e0b"
    box width=90 height=44 background-color="#3b82f6"
"##;
    let page = r##"use Badge from "badge"

component Page
  state mode: option<string> = some("A")

  action flip
    mode = mode == none ? some("A") : none

  view
    column gap=8 padding=8
      button press=flip height=24 id="btn_flip"
        text "Flip" font-size=12
      stack id="stk" background-color="#e2e8f0"
        Badge(mode=mode)
      box width=40 height=10 id="after"
"##;
    let inline = r##"component Page
  state mode: option<string> = some("A")

  action flip
    mode = mode == none ? some("A") : none

  view
    column gap=8 padding=8
      button press=flip height=24 id="btn_flip"
        text "Flip" font-size=12
      stack id="stk" background-color="#e2e8f0"
        match mode
          case some(v)
            box width=24 height=12 background-color="#ef4444"
              text v font-size=10
          case none
            box width=36 height=14 background-color="#f59e0b"
        box width=90 height=44 background-color="#3b82f6"
      box width=40 height=10 id="after"
"##;
    let files = [("main.pr", MAIN), ("page.pr", page), ("badge.pr", badge)];
    let inline_files = [("main.pr", MAIN), ("page.pr", inline)];
    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&cmd_plan, &cmd_scene, &["Page", "Badge"]);

    let (inl_plan, inl_names, inl_scene) =
        compile_with_scene(&inline_files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&inline_files)));

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);
    let mut inl = Played::open(inl_plan, inl_names, inl_scene);

    assert_eq!(cmd.bounds("stk"), inl.bounds("stk"), "mode=a stack bounds");
    assert_eq!(cmd.bounds("after"), inl.bounds("after"), "mode=a after bounds");
    cmd.tap("btn_flip");
    inl.tap("btn_flip");
    assert_eq!(cmd.bounds("stk"), inl.bounds("stk"), "mode=b stack bounds");
    assert_eq!(cmd.bounds("after"), inl.bounds("after"), "mode=b after bounds");
}

/// U4 (`top_level_use`): multi-layer wrapper components whose view is a direct
/// `use` or a top-level `if` of `use`s are wholly made and placed with zero
/// hosts, forwarding both `inherited.stack` (flow vs float, preserving a
/// `<stack>` root's relative positioning) and `inherited.hidden`.
#[test]
fn u4_top_level_use_wrapper_forwards_stack_and_hiding_with_zero_hosts() {
    let leaf = r##"component Leaf
  props
    label: string

  view
    box width=80 height=30 background-color="#3b82f6"
      text label font-size=12
"##;
    let mid = r##"use Leaf from "leaf"

component Mid
  props
    on: boolean
    label: string

  view
    if on
      Leaf(label=label)
"##;
    let outer = r##"use Mid from "mid"

component Outer
  props
    on: boolean
    label: string

  view
    Mid(on=on, label=label)
"##;
    let page = r##"use Outer from "outer"

component Page
  state on = true
  state hide = false

  action flip_on
    on = not on

  action flip_hide
    hide = not hide

  view
    column gap=8 padding=8
      row gap=4
        button press=flip_on height=24 id="btn_on"
          text "On" font-size=12
        button press=flip_hide height=24 id="btn_hide"
          text "Hide" font-size=12
      stack id="stk_flow" background-color="#fef08a"
        Outer(on=on, label="FlowLeaf")
      stack id="stk_float" background-color="#dcfce7"
        box width=120 height=50 background-color="#94a3b8"
        Outer(on=on, label="FloatLeaf")
      box role=(hide ? "image" : "group") label="HiddenWrap"
        Outer(on=on, label="SecretLeaf")
"##;
    let inline = r##"component Page
  state on = true
  state hide = false

  action flip_on
    on = not on

  action flip_hide
    hide = not hide

  view
    column gap=8 padding=8
      row gap=4
        button press=flip_on height=24 id="btn_on"
          text "On" font-size=12
        button press=flip_hide height=24 id="btn_hide"
          text "Hide" font-size=12
      stack id="stk_flow" background-color="#fef08a"
        box
          if on
            box width=80 height=30 background-color="#3b82f6"
              text "FlowLeaf" font-size=12
      stack id="stk_float" background-color="#dcfce7"
        box width=120 height=50 background-color="#94a3b8"
        if on
          box width=80 height=30 background-color="#3b82f6"
            text "FloatLeaf" font-size=12
      box role=(hide ? "image" : "group") label="HiddenWrap"
        if on
          box width=80 height=30 background-color="#3b82f6"
            text "SecretLeaf" font-size=12
"##;
    let files = [
        ("main.pr", MAIN),
        ("page.pr", page),
        ("outer.pr", outer),
        ("mid.pr", mid),
        ("leaf.pr", leaf),
    ];
    let inline_files = [("main.pr", MAIN), ("page.pr", inline)];
    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&cmd_plan, &cmd_scene, &["Page", "Outer", "Mid", "Leaf"]);

    let (inl_plan, inl_names, inl_scene) =
        compile_with_scene(&inline_files, "main", &HEADER)
            .unwrap_or_else(|r| panic!("{}", r.text(&inline_files)));

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);
    let mut inl = Played::open(inl_plan, inl_names, inl_scene);

    // `stk_flow` sizes its height to the flowing `Outer -> Mid -> Leaf` (30px) when `on=true`.
    assert_close("stk_flow height when on=true", cmd.height("stk_flow"), 30.0, 0.5);
    assert_eq!(cmd.bounds("stk_flow"), inl.bounds("stk_flow"), "stk_flow bounds at start");
    // `stk_float` sizes to the 120x50 base box; `Outer` floats over it.
    assert_eq!(cmd.bounds("stk_float"), inl.bounds("stk_float"), "stk_float bounds at start");
    assert_eq!(cmd.read_aloud(), inl.read_aloud(), "read_aloud at start");

    for (label, btn) in [
        ("hide=true", "btn_hide"),
        ("on=false", "btn_on"),
        ("on=true while hidden", "btn_on"),
        ("hide=false", "btn_hide"),
    ] {
        cmd.tap(btn);
        inl.tap(btn);
        assert_eq!(cmd.bounds("stk_flow"), inl.bounds("stk_flow"), "{label}: stk_flow bounds");
        assert_eq!(cmd.bounds("stk_float"), inl.bounds("stk_float"), "{label}: stk_float bounds");
        assert_eq!(cmd.read_aloud(), inl.read_aloud(), "{label}: read_aloud");
    }
}

/// UNIV-8299 P1: repeatedly toggling a created `if` arm carrying cubic-bezier
/// and spring transitions caches the parentless interpolator objects once per
/// artboard (`ComponentView::shared_defs`) so object counts never grow across
/// toggles, while transitions still ease cleanly after repeated rebuilds.
#[test]
fn univ_8299_p1_repeated_arm_toggles_do_not_leak_interpolators() {
    let page = r##"component Page
  state shown = true
  state wide = false

  action toggle_shown
    shown = not shown

  action toggle_wide
    wide = not wide

  view
    column gap=8 padding=8
      row gap=4
        button press=toggle_shown height=24 id="btn_shown"
          text "Shown" font-size=12
        button press=toggle_wide height=24 id="btn_wide"
          text "Wide" font-size=12
      if shown
        column gap=4
          box width=(wide ? 240 : 100) height=30 background-color="#3b82f6" transition="width 400ms cubic-bezier(0.25, 0.1, 0.25, 1)" id="cubic_box"
          box width=(wide ? 240 : 100) height=30 background-color="#ef4444" transition="width 300ms -primer-spring(0.3)" id="spring_box"
"##;
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);

    let (cubic_0, spring_0) = cmd.interpolator_count();
    assert_eq!((cubic_0, spring_0), (1, 1), "exactly one cubic + one spring interpolator created initially");

    // Toggle the arm off and on 10 times; interpolator count must stay (1, 1).
    for cycle in 1..=10 {
        cmd.tap("btn_shown"); // hide
        cmd.tap("btn_shown"); // show again
        assert_eq!(
            cmd.interpolator_count(),
            (1, 1),
            "cycle {cycle}: parentless interpolators must be reused, never leaked"
        );
    }

    // After 10 rebuilds, the live object count is strictly constant across cycles
    // and both transitions still ease cleanly and settle at 240.
    let count_before = cmd.live_object_count();
    cmd.tap("btn_shown");
    cmd.tap("btn_shown");
    assert_eq!(cmd.live_object_count(), count_before, "live artboard object count stable across cycles");

    cmd.tap("btn_wide");
    cmd.step_by(0.15);
    let mid_cubic = cmd.width("cubic_box");
    let mid_spring = cmd.width("spring_box");
    assert!(mid_cubic > 105.0 && mid_cubic < 235.0, "cubic box is mid-transition after 10 rebuilds: {mid_cubic}");
    assert!(
        (mid_spring - 100.0).abs() > 1.0 && (mid_spring - 240.0).abs() > 1.0,
        "spring box is actively easing/bouncing after 10 rebuilds: {mid_spring}"
    );
    cmd.step_by(1.0);
    assert_close("cubic width settles after 10 rebuilds", cmd.width("cubic_box"), 240.0, 1.0);
    assert_close("spring width settles after 10 rebuilds", cmd.width("spring_box"), 240.0, 1.5);
}

/// UNIV-8299 P2: when a placed `use` overrides a root placement property
/// (`width`) without a site `transition=`, the component root's own
/// `PropertyTransition` for `width` is suppressed (`propertyKey = 0`) so the
/// override snaps immediately (matching host-route `Lent` suppression), while
/// another site without an override keeps easing.
#[test]
fn univ_8299_p2_overridden_root_placement_suppresses_root_transition() {
    let card = r##"component Card
  props
    inner_wide: boolean

  view
    box width=(inner_wide ? 200 : 100) height=36 background-color="#3b82f6" transition="width 400ms linear"
      text "Card" font-size=12
"##;
    let page = r##"use Card from "card"

component Page
  state site_wide = false
  state inner_wide = false

  action flip
    site_wide = not site_wide
    inner_wide = not inner_wide

  view
    column gap=8 padding=8
      button press=flip height=24 id="btn_flip"
        text "Flip" font-size=12
      Card(inner_wide=inner_wide) width=(site_wide ? 240 : 100) id="overridden"
      Card(inner_wide=inner_wide) id="unoverridden"
"##;
    let inline = r##"component Page
  state site_wide = false
  state inner_wide = false

  action flip
    site_wide = not site_wide
    inner_wide = not inner_wide

  view
    column gap=8 padding=8
      button press=flip height=24 id="btn_flip"
        text "Flip" font-size=12
      box width=(site_wide ? 240 : 100) height=36 background-color="#3b82f6" id="overridden"
        text "Card" font-size=12
      box width=(inner_wide ? 200 : 100) height=36 background-color="#3b82f6" transition="width 400ms linear" id="unoverridden"
        text "Card" font-size=12
"##;
    let files = [("main.pr", MAIN), ("page.pr", page), ("card.pr", card)];
    let inline_files = [("main.pr", MAIN), ("page.pr", inline)];
    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&cmd_plan, &cmd_scene, &["Page", "Card"]);

    let (inl_plan, inl_names, inl_scene) =
        compile_with_scene(&inline_files, "main", &HEADER)
            .unwrap_or_else(|r| panic!("{}", r.text(&inline_files)));

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);
    let mut inl = Played::open(inl_plan, inl_names, inl_scene);

    cmd.tap("btn_flip");
    inl.tap("btn_flip");

    // Overridden site must snap immediately to 240 at 0ms (root transition suppressed).
    assert_close("overridden snaps at 0ms", cmd.width("overridden"), 240.0, 0.5);
    assert_close("overridden matches inline at 0ms", cmd.width("overridden"), inl.width("overridden"), 0.5);

    // At 200ms (halfway through 400ms linear), overridden is 240 and unoverridden is ~150.
    cmd.step_by(0.20);
    inl.step_by(0.20);
    assert_close("overridden at 200ms", cmd.width("overridden"), 240.0, 0.5);
    let unov = cmd.width("unoverridden");
    assert!(unov > 130.0 && unov < 170.0, "unoverridden still eases halfway: {unov}");
    assert_close("unoverridden matches inline at 200ms", unov, inl.width("unoverridden"), 1.0);
}

/// UNIV-8310: chained single-use wrappers (`Outer -> Inner -> Leaf`) execute
/// static/dynamic placement (`width`), `id=`, `transition=`, and `stack` pins
/// cleanly on the command route with zero hosts.
#[test]
fn univ_8310_single_use_wrapper_chain_executes_placement_id_transition_and_pins_with_zero_hosts() {
    let leaf = r##"component Leaf
  view
    box width=80 height=30 background-color="#3b82f6"
      text "Leaf" font-size=12
"##;
    let inner = r##"use Leaf from "leaf"

component Inner
  view
    Leaf height=40
"##;
    let outer = r##"use Inner from "inner"

component Outer
  view
    Inner
"##;
    let page = r##"use Outer from "outer"

component Page
  state wide = false

  action flip
    wide = not wide

  view
    column gap=8 padding=8
      button press=flip height=24 id="btn_flip"
        text "Flip" font-size=12
      Outer width=120 id="static_wrap"
      Outer width=(wide ? 220 : 100) transition="width 400ms linear" id="eased_wrap"
      Outer width=(wide ? 220 : 100) id="snap_wrap"
      stack id="stk_pin" align-self="flex-start" background-color="#e2e8f0"
        Outer top=12 left=18 width=50 height=20 id="pinned_wrap"
        box width=140 height=60 background-color="#94a3b8"
"##;
    let files = [
        ("main.pr", MAIN),
        ("page.pr", page),
        ("outer.pr", outer),
        ("inner.pr", inner),
        ("leaf.pr", leaf),
    ];
    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&cmd_plan, &cmd_scene, &["Page", "Outer", "Inner", "Leaf"]);

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);

    // Static wrapper placement: outer width=120 applied, inner height=40 preserved.
    assert_close("static_wrap width", cmd.width("static_wrap"), 120.0, 0.5);
    assert_close("static_wrap height", cmd.height("static_wrap"), 40.0, 0.5);

    // Initial dynamic widths.
    assert_close("eased_wrap initial width", cmd.width("eased_wrap"), 100.0, 0.5);
    assert_close("snap_wrap initial width", cmd.width("snap_wrap"), 100.0, 0.5);

    // Stack pin preservation: pinned wrapper floats at local (18, 12) inside `stk_pin` while unpinned box sets stack size (140x60).
    let stk = cmd.bounds("stk_pin");
    let pin = cmd.bounds("pinned_wrap");
    assert_close("stk_pin width from unpinned box", stk[2], 140.0, 0.5);
    assert_close("stk_pin height from unpinned box", stk[3], 60.0, 0.5);
    assert_close("pinned_wrap x offset", pin[0], 18.0, 0.5);
    assert_close("pinned_wrap y offset", pin[1], 12.0, 0.5);
    assert_close("pinned_wrap width", pin[2], 50.0, 0.5);
    assert_close("pinned_wrap height", pin[3], 20.0, 0.5);

    // Trigger dynamic toggle: snap_wrap snaps immediately, eased_wrap transitions over 400ms linear.
    cmd.tap("btn_flip");
    assert_close("snap_wrap snaps at 0ms", cmd.width("snap_wrap"), 220.0, 0.5);

    cmd.step_by(0.20);
    let mid = cmd.width("eased_wrap");
    assert!(mid > 140.0 && mid < 180.0, "eased_wrap mid-transition at 200ms (~160): {mid}");

    cmd.step_by(0.30);
    assert_close("eased_wrap settled width", cmd.width("eased_wrap"), 220.0, 0.5);
}

/// UNIV-8310 (Codex R2 P1): a `transferable` single-use wrapper placed with
/// `id=` and `width=` preserves its shared `ComponentId` and `MoveStep::carried`
/// pair across a `move` route, carrying live state (`count == 2`) while applying
/// the destination site's placement (`width=240`) with zero hosts.
#[test]
fn univ_8310_transferable_single_use_wrapper_carries_live_state_across_move_route() {
    let main = r##"use Home from "home"
use Detail from "detail"

routes nav
  home "/"
  detail "/detail"

event client opened()

component App
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  action go_detail
    nav = push(nav, path("detail"))

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=go_detail)
      if e.name == "detail"
        Detail presentation="custom"
"##;
    let leaf = r##"component Leaf
  props
    count: number
    inc: action

  view
    box width=80 height=40 background-color="#3b82f6"
      button press=inc height=40 id="inc_btn"
        text `Count ${count}` font-size=12
"##;
    let wrapper = r##"use Leaf from "leaf"

component TransferWrap transferable
  state count = 0

  action inc
    count = count + 1

  view
    Leaf(count=count, inc=inc)
"##;
    let home = r##"use TransferWrap from "wrapper"

component Home
  props
    go: action

  view
    column gap=8 padding=8
      TransferWrap id="carry_hero" shared-element="carry_hero" width=120
      button press=go height=24 id="go_btn"
        text "Go" font-size=12
"##;
    let detail = r##"use TransferWrap from "wrapper"

component Detail
  view
    column gap=8 padding=8
      TransferWrap id="carry_hero" shared-element="carry_hero" width=240
"##;
    let files = [
        ("main.pr", main),
        ("home.pr", home),
        ("detail.pr", detail),
        ("wrapper.pr", wrapper),
        ("leaf.pr", leaf),
    ];
    let (plan, names, scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&plan, &scene, &["Home", "Detail", "TransferWrap", "Leaf"]);

    let t = plan.tables();
    let find_comp = |name: &str| {
        (0..t.components.len())
            .map(|i| ComponentId(i as u32))
            .find(|c| t.string(t.components[c.index()].name) == Some(name))
            .unwrap_or_else(|| panic!("missing component {name}"))
    };
    let home_comp = find_comp("Home");
    let detail_comp = find_comp("Detail");
    let wrap_comp = find_comp("TransferWrap");
    let leaf_comp = find_comp("Leaf");
    let beneath_region = t
        .shared_elements_of(home_comp)
        .iter()
        .find_map(|row| match row.target {
            primer_plan::SharedElementTarget::Use(arm) => t.arms.get(arm.index()).map(|a| a.region),
            _ => None,
        })
        .expect("TransferWrap SharedElementTarget::Use on Home");
    let upper_region = t
        .shared_elements_of(detail_comp)
        .iter()
        .find_map(|row| match row.target {
            primer_plan::SharedElementTarget::Use(arm) => t.arms.get(arm.index()).map(|a| a.region),
            _ => None,
        })
        .expect("TransferWrap SharedElementTarget::Use on Detail");

    let wrap_leaf_region = primer_plan::RegionId(t.components[wrap_comp.index()].regions.start);
    let inc_obj = names.object(leaf_comp, "inc_btn").expect("inc_btn object");
    let inc_handler = t
        .handlers
        .iter()
        .enumerate()
        .find_map(|(i, h)| {
            (h.component == leaf_comp && h.object == inc_obj && t.string(h.event) == Some("tap"))
                .then(|| primer_plan::HandlerId(u32::try_from(i).unwrap()))
        })
        .expect("inc_btn tap handler");

    let mut played = Played::open(plan, names, scene);
    let (home_inst, _) = played.state.borrow().top();

    // Initial state on Home: width = 120, count = 0.
    assert_close("Home carry_hero width", played.width("carry_hero"), 120.0, 0.5);
    assert!(
        played.read_aloud().iter().any(|s| s.label.contains("Count 0")),
        "Home starts at Count 0: {:?}",
        played.read_aloud()
    );

    // Tap `inc_btn` inside Home -> TransferWrap -> Leaf twice (`count: 0 -> 2`).
    for expected in ["Count 1", "Count 2"] {
        played.state.borrow_mut().deliver(EventKind::Scene {
            instance: home_inst,
            path: vec![
                nux_machine::Step { region: beneath_region, key: nux_machine::Key::Arm(0) },
                nux_machine::Step { region: wrap_leaf_region, key: nux_machine::Key::Arm(0) },
            ],
            heard: nux_machine::Heard::Handler(inc_handler),
            values: Vec::new(),
        });
        played.step_by(0.0);
        assert!(
            played.read_aloud().iter().any(|s| s.label.contains(expected)),
            "Home updates to {expected}: {:?}",
            played.read_aloud()
        );
    }

    // Navigate to Detail (`presentation="move"`) and fire `EventKind::Carried`.
    played.tap("go_btn");
    let (detail_inst, top_comp) = played.state.borrow().top();
    assert_eq!(top_comp, detail_comp, "Detail is now top of stack");
    assert_ne!(detail_inst, home_inst);
    played.state.borrow_mut().deliver(EventKind::Carried {
        into: detail_inst,
        into_path: vec![nux_machine::Step { region: upper_region, key: nux_machine::Key::Arm(0) }],
        from: home_inst,
        from_path: vec![nux_machine::Step { region: beneath_region, key: nux_machine::Key::Arm(0) }],
    });
    played.step_by(0.0);

    assert_close("Detail carry_hero resized to 240", played.width("carry_hero"), 240.0, 0.5);
    assert!(
        played.read_aloud().iter().any(|s| s.label.contains("Count 2")),
        "TransferWrap carried live state (Count 2) onto Detail: {:?}",
        played.read_aloud()
    );
}

/// UNIV-8310 (Codex R3 P1 #1 + P2 #2/#3/#4/#5): runtime site-override chains
/// through single-use wrappers (transferable and non-transferable, nested and
/// heterogeneous) preserve omitted leaf defaults and reactive bindings per site,
/// respect outer-over-inner precedence, isolate margin shorthand vs longhand,
/// and keep leaf transitions intact on sites without `transition=`, with zero hosts.
#[test]
fn univ_8310_wrapper_site_chain_heterogeneous_precedence_margins_and_transitions() {
    let main = r##"use Page from "page"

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
    let page = r##"component Leaf
  props
    wide: boolean
    tall: boolean
  view
    box width=(wide ? 90 : 80) height=(tall ? 55 : 40) background-color="#3b82f6"

component TransferWrap transferable
  props
    wide: boolean
    tall: boolean
  view
    Leaf(wide=wide, tall=tall)

component NonTransInner
  view
    Leaf(wide=false, tall=false) width=80 height=40

component TransOuter transferable
  view
    NonTransInner

component TransInner transferable
  view
    Leaf(wide=false, tall=false) width=80 height=40

component TransOuter2 transferable
  view
    TransInner

component InnerMargin
  view
    Leaf(wide=false, tall=false) margin=8

component OuterMargin
  view
    InnerMargin

component AnimLeaf
  props
    grow: boolean
  view
    box width=(grow ? 200 : 80) height=30 transition="width 400ms linear" background-color="#10b981"

component AnimWrap transferable
  props
    grow: boolean
  view
    AnimLeaf(grow=grow)

component Page
  state wide = false
  state tall = false
  state grow = false

  action flip_dims
    wide = not wide
    tall = not tall

  action trigger_grow
    grow = true

  view
    column gap=0 padding=0
      TransferWrap(wide=wide, tall=tall) id="site_a" width=100
      TransferWrap(wide=wide, tall=tall) id="site_b" height=200
      TransOuter id="nt_chain" width=120
      TransOuter2 id="tt_chain" width=120
      column id="box_m_all"
        TransferWrap(wide=false, tall=false) id="margin_all" margin=8
      column id="box_m_top"
        TransferWrap(wide=false, tall=false) id="margin_top" margin-top=16
      column id="box_m_cascade"
        OuterMargin id="margin_cascade" margin-top=20
      AnimWrap(grow=grow) id="tr_override" transition="width 100ms linear"
      AnimWrap(grow=grow) id="tr_plain"
      button press=flip_dims height=20 id="btn_dims"
        text "Dims" font-size=12
      button press=trigger_grow height=20 id="btn_grow"
        text "Grow" font-size=12
"##;
    let files = [("main.pr", main), ("page.pr", page)];
    let (plan, names, scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(
        &plan,
        &scene,
        &[
            "Page",
            "Leaf",
            "TransferWrap",
            "NonTransInner",
            "TransOuter",
            "TransInner",
            "TransOuter2",
            "InnerMargin",
            "OuterMargin",
            "AnimLeaf",
            "AnimWrap",
        ],
    );
    let t = plan.tables();
    assert!(
        !(0..t.components.len()).any(|i| t.string(t.components[i].name).is_some_and(|n| n.contains("$wrap_"))),
        "zero $wrap_* clones synthesized"
    );

    let mut played = Played::open(plan, names, scene);

    // P1 #1: Heterogeneous sites preserve omitted defaults AND reactive bindings!
    assert_close("site_a initial width", played.width("site_a"), 100.0, 0.5);
    assert_close("site_a initial height (Leaf reactive default)", played.height("site_a"), 40.0, 0.5);
    assert_close("site_b initial width (Leaf reactive default)", played.width("site_b"), 80.0, 0.5);
    assert_close("site_b initial height", played.height("site_b"), 200.0, 0.5);

    played.tap("btn_dims");
    assert_close("site_a keeps overridden width after reactive update", played.width("site_a"), 100.0, 0.5);
    assert_close("site_a receives Leaf reactive height=55", played.height("site_a"), 55.0, 0.5);
    assert_close("site_b receives Leaf reactive width=90", played.width("site_b"), 90.0, 0.5);
    assert_close("site_b keeps overridden height after reactive update", played.height("site_b"), 200.0, 0.5);

    // P2 #2 & #3: Nested transferable->non-transferable and transferable->transferable precedence.
    assert_close("nt_chain outer width=120 overrides inner width=80", played.width("nt_chain"), 120.0, 0.5);
    assert_close("nt_chain preserves inner height=40", played.height("nt_chain"), 40.0, 0.5);
    assert_close("tt_chain outer width=120 overrides inner width=80", played.width("tt_chain"), 120.0, 0.5);
    assert_close("tt_chain preserves inner height=40", played.height("tt_chain"), 40.0, 0.5);

    // P2 #4: Margin shorthand vs longhand isolation & nested CSS cascade.
    // (`bounds(id)` returns local `[x, y, width, height]` within the parent column.)
    let m_all = played.bounds("margin_all");
    assert_close("margin_all left=8", m_all[0], 8.0, 0.5);
    assert_close("margin_all top=8", m_all[1], 8.0, 0.5);

    let m_top = played.bounds("margin_top");
    assert_close("margin_top left=0", m_top[0], 0.0, 0.5);
    assert_close("margin_top top=16", m_top[1], 16.0, 0.5);

    let m_cas = played.bounds("margin_cascade");
    assert_close("margin_cascade preserves inner left=8", m_cas[0], 8.0, 0.5);
    assert_close("margin_cascade overrides top=20", m_cas[1], 20.0, 0.5);

    // P2 #5: Transition isolation across sites (100ms override vs preserved 400ms Leaf transition).
    assert_close("tr_override initial width", played.width("tr_override"), 80.0, 0.5);
    assert_close("tr_plain initial width", played.width("tr_plain"), 80.0, 0.5);

    played.tap("btn_grow");
    played.step_by(0.15);
    assert_close("tr_override (100ms) settled by 150ms", played.width("tr_override"), 200.0, 0.5);
    let plain_mid = played.width("tr_plain");
    assert!(
        plain_mid > 100.0 && plain_mid < 160.0,
        "tr_plain preserves Leaf's 400ms transition at 150ms (~125): {plain_mid}"
    );

    played.step_by(0.35);
    assert_close("tr_plain settled at 200 after 500ms", played.width("tr_plain"), 200.0, 0.5);
}

/// UNIV-8310 (Codex R5 P2 #1): a static shorthand (`margin=8`) before a
/// reactive overlapping longhand (`margin-top=(...)`) at the same site must
/// not suppress the longhand's site transition, while a later static shorthand
/// at the same site or an outer wrapper's static shorthand still wins.
#[test]
fn univ_8310_r5_same_site_shorthand_does_not_suppress_longhand_transition() {
    let leaf = r##"component Leaf
  view
    box width=80 height=20 background-color="#3b82f6"
      text "Leaf" font-size=12
"##;
    let dyn_wrap = r##"use Leaf from "leaf"

component DynMarginWrap
  props
    expanded: boolean

  view
    Leaf margin-top=(expanded ? 40 : 10)
"##;
    let page = r##"use Leaf from "leaf"
use DynMarginWrap from "dyn_wrap"

component Page
  state expanded = false

  action flip
    expanded = not expanded

  view
    column
      button press=flip height=24 id="btn_flip"
        text "Flip" font-size=12
      column
        Leaf margin=8 margin-top=(expanded ? 40 : 10) transition="margin-top 400ms linear" id="eased"
      column
        Leaf margin-top=(expanded ? 40 : 10) margin=8 transition="margin-top 400ms linear" id="later_static"
      column
        DynMarginWrap(expanded=expanded) margin=8 transition="margin-top 400ms linear" id="outer_static"
"##;
    let files = [
        ("main.pr", MAIN),
        ("page.pr", page),
        ("leaf.pr", leaf),
        ("dyn_wrap.pr", dyn_wrap),
    ];
    let (plan, names, scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(&plan, &scene, &["Page", "Leaf", "DynMarginWrap"]);

    let mut played = Played::open(plan, names, scene);
    assert_close("eased initial left=8", played.bounds("eased")[0], 8.0, 0.5);
    assert_close("eased initial top=10", played.bounds("eased")[1], 10.0, 0.5);
    assert_close("later_static initial top=8", played.bounds("later_static")[1], 8.0, 0.5);
    assert_close("outer_static initial top=8", played.bounds("outer_static")[1], 8.0, 0.5);

    played.tap("btn_flip");
    played.step_by(0.20);
    let mid_y = played.bounds("eased")[1];
    assert!(
        mid_y > 18.0 && mid_y < 32.0,
        "eased margin-top must transition smoothly at 200ms (~25), got {mid_y}"
    );
    assert_close("later_static stays at 8", played.bounds("later_static")[1], 8.0, 0.5);
    assert_close("outer_static stays at 8", played.bounds("outer_static")[1], 8.0, 0.5);

    played.step_by(0.30);
    assert_close("eased settled top=40", played.bounds("eased")[1], 40.0, 0.5);
    assert_close("eased keeps left=8", played.bounds("eased")[0], 8.0, 0.5);
}

/// UNIV-8310 (Codex R5 P2 #3): a `<spacer>` wrapped by a single-use wrapper
/// accounts for intermediate wrapper sizing (`width`/`height`) when deciding
/// whether to emit a `flexGrow` override in a `row` or `column`.
#[test]
fn univ_8310_r5_wrapped_spacer_respects_intermediate_wrapper_sizing() {
    let spacer_h = r##"component SpacerH
  view
    spacer height=10
"##;
    let sized_wrap = r##"use SpacerH from "spacer_h"

component SizedWrap
  view
    SpacerH width=40
"##;
    let bare_spacer = r##"component BareSpacer
  view
    spacer
"##;
    let tall_wrap = r##"use BareSpacer from "bare_spacer"

component TallWrap
  view
    BareSpacer height=10
"##;
    let wide_wrap = r##"use BareSpacer from "bare_spacer"

component WideWrap
  view
    BareSpacer width=40
"##;
    let page = r##"use SizedWrap from "sized_wrap"
use TallWrap from "tall_wrap"
use WideWrap from "wide_wrap"

component Page
  view
    column gap=8
      row width=300
        SizedWrap id="gap_sized"
        box width=20 height=10 id="after_sized" background-color="#3b82f6"
      row width=300
        TallWrap id="gap_grows"
        box width=20 height=10 id="after_grows" background-color="#10b981"
      row width=300
        WideWrap id="gap_fixed"
        box width=20 height=10 id="after_fixed" background-color="#f59e0b"
"##;
    let files = [
        ("main.pr", MAIN),
        ("page.pr", page),
        ("spacer_h.pr", spacer_h),
        ("sized_wrap.pr", sized_wrap),
        ("bare_spacer.pr", bare_spacer),
        ("tall_wrap.pr", tall_wrap),
        ("wide_wrap.pr", wide_wrap),
    ];
    let (plan, names, scene) =
        compile_with_scene(&files, "main", &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_no_hosts(
        &plan,
        &scene,
        &["Page", "SpacerH", "SizedWrap", "BareSpacer", "TallWrap", "WideWrap"],
    );

    let played = Played::open(plan, names, scene);

    // SpacerH (height=10) wrapped by SizedWrap (width=40) must NOT stretch across the 300px row.
    assert_close("gap_sized width stays 40", played.width("gap_sized"), 40.0, 0.5);
    assert_close("after_sized sits at x=40", played.bounds("after_sized")[0], 40.0, 0.5);

    // BareSpacer wrapped by TallWrap (height=10, no width) MUST grow across the 300px row.
    assert_close("gap_grows stretches to 280", played.width("gap_grows"), 280.0, 0.5);
    assert_close("after_grows sits at x=280", played.bounds("after_grows")[0], 280.0, 0.5);

    // BareSpacer wrapped by WideWrap (width=40) must clear BareSpacer's default grow in a row.
    assert_close("gap_fixed width stays 40", played.width("gap_fixed"), 40.0, 0.5);
    assert_close("after_fixed sits at x=40", played.bounds("after_fixed")[0], 40.0, 0.5);
}
