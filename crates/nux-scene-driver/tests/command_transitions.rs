//! Headless real-engine parity tests for Stage 4d command-route transitions
//! (UNIV-7604: lifting `SceneFileGate::Transition` and
//! `SceneFileGate::InheritedColorTransition`).
//!
//! Exercises real `nux-engine` execution on the command-built
//! route (`compile_with_scene`, where `PropertyTransition` and parentless
//! `CubicEaseInterpolator` / `SpringInterpolator` are built by command and
//! live updates flow through `Operation::SetCreated`).
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ArmRoute, On, Plan, RowId, SceneNames, Value};
use nux_scene_driver::{Operation, surface_operations};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EngineStepInput, EngineWriter,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "cmd-transitions", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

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
            view: View { environment: Environment::default(), ..View::default() },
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

    fn top(&self) -> (Instance, primer_plan::ComponentId) {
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
        let mut played = Self { _factory: factory, _file: file, player, state };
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

    fn find(&self, id: &str) -> u32 {
        common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no LayoutComponent with id {id:?}"))
    }

    fn has(&self, id: &str) -> bool {
        common::find_slot_by_name(&self.player.scene, id).is_some()
    }

    fn width(&self, id: &str) -> f32 {
        common::layout_rect(&self.player.scene, self.find(id)).expect("layout")[2]
    }

    fn opacity(&self, id: &str) -> f32 {
        let slot = self.find(id);
        self.player.scene.transforms.opacity[slot as usize]
    }

    fn scale_x(&self, id: &str) -> f32 {
        let slot = self.find(id);
        self.player.scene.transforms.scale_x[slot as usize]
    }

    /// Finds the first `SolidColor` inside the subtree of `id` (covering both
    /// box fills and text fills).
    fn solid_color(&self, id: &str) -> u32 {
        let slot = self.find(id);
        common::solid_color_in_subtree(&self.player.scene, slot)
            .unwrap_or_else(|| panic!("no SolidColor under {id:?}"))
    }
}

fn close(a: f32, b: f32, eps: f32, label: &str) {
    assert!((a - b).abs() <= eps, "{label}: command={a} vs file={b} (eps={eps})");
}

fn colors_close(a: u32, b: u32, label: &str) {
    for shift in [24, 16, 8, 0] {
        let ca = ((a >> shift) & 0xff) as i32;
        let cb = ((b >> shift) & 0xff) as i32;
        assert!(
            (ca - cb).abs() <= 1,
            "{label}: command=0x{a:08x} vs file=0x{b:08x}"
        );
    }
}

fn assert_all_arms_created(plan: &Plan, comp_name: &str) {
    let t = plan.tables();
    let comp_id = (0..t.components.len())
        .find(|&i| t.string(t.components[i].name) == Some(comp_name))
        .map(|i| primer_plan::ComponentId(i as u32))
        .expect("component");
    let arms: Vec<_> = t
        .regions
        .iter()
        .filter(|r| r.component == comp_id)
        .flat_map(|r| r.arms.iter().map(|id| t.arms[id.index()].route))
        .collect();
    assert!(!arms.is_empty(), "expected conditional arms on {comp_name}");
    assert!(
        arms.iter().all(|r| *r == ArmRoute::Created),
        "expected every arm on {comp_name} to use ArmRoute::Created, got {arms:?}"
    );
}

#[test]
fn created_arm_transitions_match_scene_file_for_curves_delay_color_and_springs() {
    const SOURCE: &str = "\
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
      Page

component Page
  state open = true
  state active = false

  action toggle
    active = not active

  view
    column width=\"100%\" height=\"100%\"
      if open
        column gap=8
          box id=\"fade\" width=100 height=40 opacity=(active ? 1 : 0.2) transition=\"opacity 400ms linear\"
          box id=\"resize\" width=(active ? 220 : 100) height=40 transition=\"width 400ms ease-in-out\"
          box id=\"delayed\" width=100 height=40 opacity=(active ? 1 : 0.2) transition=\"opacity 300ms linear 100ms\"
          box id=\"bg\" width=100 height=40 background-color=(active ? #00ff00 : #ff0000) transition=\"background-color 400ms linear\"
          box id=\"spring_phys\" width=100 height=40 scale=(active ? 1.5 : 1) transition=\"scale -primer-spring(170, 26, 1)\"
          box id=\"spring_bounce\" width=100 height=40 scale=(active ? 1.5 : 1) transition=\"scale 400ms -primer-spring(0.3)\"
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let files = [("main.pr", SOURCE)];
    let (cmd_plan, cmd_names, cmd_scene) = compile_with_scene(&files, "main", &HEADER).expect("cmd compile");
    assert_all_arms_created(&cmd_plan, "Page");

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);

    // Creation frame lands immediately at initial values (no transition on creation).
    close(cmd.opacity("fade"), 0.2, 1e-4, "initial fade");
    close(cmd.width("resize"), 100.0, 0.5, "initial width");
    close(cmd.opacity("delayed"), 0.2, 1e-4, "initial delayed");
    colors_close(cmd.solid_color("bg"), 0xffff_0000, "initial bg");
    close(cmd.scale_x("spring_phys"), 1.0, 1e-4, "initial spring_phys");
    close(cmd.scale_x("spring_bounce"), 1.0, 1e-4, "initial spring_bounce");

    // Trigger state change.
    cmd.tap("toggle");

    // Sample across delay, mid-flight, and settled frames.
    for (step_idx, dt) in [0.05f32, 0.10, 0.10, 0.15, 0.60].into_iter().enumerate() {
        cmd.step_by(dt);

        if step_idx == 0 {
            // Still in the 100ms delay window at t=0.05s; fade has already started moving.
            assert!(cmd.opacity("fade") > 0.25 && cmd.opacity("fade") < 0.9, "fade easing at 50ms: {}", cmd.opacity("fade"));
            close(cmd.opacity("delayed"), 0.2, 1e-4, "delayed holds start during delay");
        }
        if step_idx == 2 {
            // At t=0.25s: resize, bg, delayed, and springs are all actively mid-flight.
            assert!(cmd.width("resize") > 110.0 && cmd.width("resize") < 210.0, "resize mid-flight: {}", cmd.width("resize"));
            assert!(cmd.opacity("delayed") > 0.3 && cmd.opacity("delayed") < 0.9, "delayed easing after 100ms: {}", cmd.opacity("delayed"));
            assert!(cmd.scale_x("spring_phys") > 1.05, "spring_phys moved: {}", cmd.scale_x("spring_phys"));
            assert!(cmd.scale_x("spring_bounce") > 1.05, "spring_bounce moved: {}", cmd.scale_x("spring_bounce"));
        }
    }

    // Final settled values.
    close(cmd.opacity("fade"), 1.0, 1e-3, "final fade");
    close(cmd.width("resize"), 220.0, 0.5, "final width");
    close(cmd.opacity("delayed"), 1.0, 1e-3, "final delayed");
    colors_close(cmd.solid_color("bg"), 0xff00_ff00, "final bg");
    close(cmd.scale_x("spring_phys"), 1.5, 1e-2, "final spring_phys");
    close(cmd.scale_x("spring_bounce"), 1.5, 1e-2, "final spring_bounce");
}

#[test]
fn command_built_transitions_match_scene_file_on_mid_flight_retargeting_and_reduced_motion() {
    const SOURCE: &str = "\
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
      Page

component Page
  state open = true
  state active = false

  action toggle
    active = not active

  view
    column width=\"100%\" height=\"100%\"
      if open
        column gap=8
          box id=\"fade\" width=100 height=40 opacity=(active ? 1 : 0.0) transition=\"opacity 400ms ease-in-out\"
          box id=\"resize\" width=(active ? 260 : 100) height=40 transition=\"width 400ms linear\"
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let files = [("main.pr", SOURCE)];
    let (cmd_plan, cmd_names, cmd_scene) = compile_with_scene(&files, "main", &HEADER).expect("cmd compile");
    assert_all_arms_created(&cmd_plan, "Page");

    let mut cmd = Played::open(cmd_plan.clone(), cmd_names.clone(), cmd_scene.clone());

    // Start transition and step halfway (150ms of 400ms), then retarget back.
    cmd.tap("toggle");
    cmd.step_by(0.15);
    let mid_opacity = cmd.opacity("fade");
    let mid_width = cmd.width("resize");
    assert!(mid_opacity > 0.1 && mid_opacity < 0.9, "mid-flight opacity before retarget: {mid_opacity}");
    assert!(mid_width > 120.0 && mid_width < 240.0, "mid-flight width before retarget: {mid_width}");

    cmd.tap("toggle");
    for dt in [0.05f32, 0.10, 0.15, 0.30] {
        cmd.step_by(dt);
    }
    close(cmd.opacity("fade"), 0.0, 1e-3, "retarget settled opacity");
    close(cmd.width("resize"), 100.0, 0.5, "retarget settled width");

    // Reduced motion: layout resize lands at once (`reducible = true`) while
    // opacity still eases (`reducible = false`).
    let mut cmd_rm = Played::open(cmd_plan, cmd_names, cmd_scene);
    cmd_rm.player.set_reduce_motion(true);

    cmd_rm.tap("toggle");
    cmd_rm.step_by(0.05);
    close(cmd_rm.width("resize"), 260.0, 0.5, "reduced motion lands width immediately");
    assert!(cmd_rm.opacity("fade") < 0.5, "reduced motion still eases opacity: {}", cmd_rm.opacity("fade"));
}

#[test]
fn command_built_transition_drops_cleanly_mid_flight_and_reenters_fresh() {
    const SOURCE: &str = "\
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
      Page

component Page
  state open = true
  state active = false

  action toggle
    active = not active

  action flip_open
    open = not open

  view
    column width=\"100%\" height=\"100%\"
      if open
        box id=\"card\" width=100 height=40 opacity=(active ? 1 : 0.1) transition=\"opacity 400ms ease-in-out\"
      button id=\"toggle\" press=toggle
        text \"Toggle\"
      button id=\"flip\" press=flip_open
        text \"Flip\"
";
    let files = [("main.pr", SOURCE)];
    let (plan, names, scene) = compile_with_scene(&files, "main", &HEADER).expect("compile");
    assert_all_arms_created(&plan, "Page");
    let mut played = Played::open(plan, names, scene);

    // Start transition, step halfway, then drop the arm while easing.
    played.tap("toggle");
    played.step_by(0.15);
    let mid = played.opacity("card");
    assert!(mid > 0.15 && mid < 0.95, "card easing mid-flight: {mid}");

    played.tap("flip");
    assert!(!played.has("card"), "card dropped");
    played.step_by(0.20);
    played.step_by(0.20);

    // Re-enter the arm: newly created card lands immediately at active=true (1.0).
    played.tap("flip");
    assert!(played.has("card"), "card recreated");
    close(played.opacity("card"), 1.0, 1e-4, "recreated card lands immediately at current value");

    // Next state toggle eases smoothly on the recreated card.
    played.tap("toggle");
    played.step_by(0.20);
    let re_mid = played.opacity("card");
    assert!(re_mid > 0.2 && re_mid < 0.9, "recreated card eases smoothly: {re_mid}");
    played.step_by(0.40);
    close(played.opacity("card"), 0.1, 1e-3, "recreated card settles");
}

#[test]
fn inherited_color_transitions_match_scene_file_for_file_and_made_ancestors() {
    const SOURCE: &str = "\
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
      Page

component Page
  state open = true
  state active = false

  action toggle
    active = not active

  view
    column width=\"100%\" height=\"100%\" color=(active ? #00ff00 : #ff0000) transition=\"color 400ms linear\"
      if open
        column gap=8
          text \"From file ancestor\" id=\"from_file\"
          column transition=\"color 200ms linear\"
            text \"Overridden\" id=\"override\"
          column color=(active ? #0000ff : #ffff00) transition=\"color 400ms ease-in-out\"
            text \"From made ancestor\" id=\"from_made\"
          column color=(active ? #00ffff : #ff00ff)
            text \"Reset no transition\" id=\"reset\"
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let files = [("main.pr", SOURCE)];
    let (cmd_plan, cmd_names, cmd_scene) = compile_with_scene(&files, "main", &HEADER).expect("made compile");
    assert_all_arms_created(&cmd_plan, "Page");

    let mut cmd = Played::open(cmd_plan, cmd_names, cmd_scene);

    colors_close(cmd.solid_color("from_file"), 0xffff_0000, "initial from_file");
    colors_close(cmd.solid_color("override"), 0xffff_0000, "initial override");
    colors_close(cmd.solid_color("from_made"), 0xffff_ff00, "initial from_made");
    colors_close(cmd.solid_color("reset"), 0xffff_00ff, "initial reset");

    cmd.tap("toggle");

    // Reset (new color without transition) snaps immediately at t=0.
    colors_close(cmd.solid_color("reset"), 0xff00_ffff, "reset snaps immediately");

    for (step_idx, dt) in [0.10f32, 0.10, 0.25].into_iter().enumerate() {
        cmd.step_by(dt);
        if step_idx == 1 {
            // At t=0.20s: 200ms override has already landed at green, while 400ms from_file is halfway.
            colors_close(cmd.solid_color("override"), 0xff00_ff00, "override settled at 200ms");
            assert_ne!(cmd.solid_color("from_file"), 0xff00_ff00, "from_file still easing at 200ms");
            assert_ne!(cmd.solid_color("from_made"), 0xff00_00ff, "from_made still easing at 200ms");
        }
    }

    colors_close(cmd.solid_color("from_file"), 0xff00_ff00, "final from_file");
    colors_close(cmd.solid_color("from_made"), 0xff00_00ff, "final from_made");
}

#[test]
fn wholly_made_component_with_transitions_eases_and_settles() {
    const SOURCE: &str = "\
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
      Page

component Page
  state active = false

  action toggle
    active = not active

  view
    column width=\"100%\" height=\"100%\" color=(active ? #00ff00 : #ff0000) transition=\"color 400ms linear\"
      box id=\"panel\" width=(active ? 240 : 120) height=40 opacity=(active ? 1 : 0.2) transition=\"width 400ms ease-in-out, opacity 400ms linear\"
      text \"Made text\" id=\"label\"
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let files = [("main.pr", SOURCE)];
    let (made_plan, made_names, made_scene) = compile_with_scene(&files, "main", &HEADER).expect("made compile");

    let mut made = Played::open(made_plan, made_names, made_scene);
    close(made.width("panel"), 120.0, 0.5, "initial panel width");
    close(made.opacity("panel"), 0.2, 1e-3, "initial panel opacity");
    colors_close(made.solid_color("label"), 0xffff_0000, "initial inherited label color");

    made.tap("toggle");
    made.step_by(0.15);
    assert!(made.width("panel") > 125.0 && made.width("panel") < 235.0, "panel width mid-flight: {}", made.width("panel"));
    assert!(made.opacity("panel") > 0.25 && made.opacity("panel") < 0.95, "panel opacity mid-flight: {}", made.opacity("panel"));
    assert_ne!(made.solid_color("label"), 0xffff_0000);
    assert_ne!(made.solid_color("label"), 0xff00_ff00);

    made.step_by(0.40);
    close(made.width("panel"), 240.0, 0.5, "final panel width");
    close(made.opacity("panel"), 1.0, 1e-3, "final panel opacity");
    colors_close(made.solid_color("label"), 0xff00_ff00, "final inherited label color");
}

#[test]
fn live_r2_transitionend_reports_back_to_machine_and_runs_action() {
    const SOURCE: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  state finished = 0

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action on_done
    finished = finished + 1

  view
    for e in stack(nav) key=e.id
      Page(on_done=on_done)

component Page
  props
    on_done: action

  state active = false

  action toggle
    active = not active

  view
    column width=\"100%\" height=\"100%\"
      box id=\"panel\" width=100 height=40 opacity=(active ? 1 : 0.2) transition=\"opacity 120ms linear\" transitionend=on_done
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let files = [("main.pr", SOURCE)];
    let (plan, names, scene) = compile_with_scene(&files, "main", &HEADER).expect("transitionend compile");
    // Verify PROP_PROP_TRANSITION_END_EVENT (60051) was emitted.
    assert!(
        plan.tables().constants.iter().any(|c| c.property == 60051),
        "expected PROP_PROP_TRANSITION_END_EVENT (60051) in plan constants"
    );

    let mut played = Played::open(plan, names, scene);
    let read_finished = |p: &Played| -> f64 {
        let st = p.state.borrow();
        let t = st.plan.tables();
        let idx = t.slots.iter().position(|s| t.string(s.name) == Some("finished")).expect("finished slot");
        let rec = st.record.as_ref().expect("record");
        match rec.state().slots().get(idx) {
            Some(Value::Number(n)) => n.get(),
            other => panic!("expected number slot for finished, got {other:?}"),
        }
    };
    assert_eq!(read_finished(&played), 0.0);

    played.tap("toggle");
    // Advance past the 120ms transition and forward reported engine events through surface_report_heard.
    let mut events = Vec::new();
    for _ in 0..12 {
        let out = played
            .player
            .step(&EngineStepInput { dt: 0.02, ..EngineStepInput::default() })
            .expect("engine step");
        for ev in out.reported_events {
            events.push(ev.clone());
            let heard = {
                let st = played.state.borrow();
                let (instance, comp) = st.top();
                let report = nux_scene_driver::Report { listener_target: None, event: &ev, path: &[], text: None };
                nux_scene_driver::surface_report_heard(&st.plan, &st.view, comp, instance, &report)
            };
            if let Ok(kind) = heard {
                played.state.borrow_mut().deliver(kind);
            }
        }
    }
    assert!(
        events.iter().any(|e| e.starts_with("#t ") && e.contains(" transitionend")),
        "expected live R2 `#t <elem_id> transitionend` event, got {events:?}"
    );
    assert_eq!(read_finished(&played), 1.0, "transitionend action should have incremented `finished`");
}

#[test]
fn live_r2_richer_animator_mounts_fires_trigger_and_evaluates_blend_mix_layers() {
    const SOURCE: &str = "\
keyframes a_kf
  \"orb\"
    from opacity=0.2
    to opacity=0.4

keyframes b_kf
  \"orb\"
    from opacity=0.8
    to opacity=1

keyframes g_kf
  \"orb\"
    from scale=1
    to scale=1

keyframes h_kf
  \"orb\"
    from scale=2
    to scale=2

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
      Page

component Page
  state mix_val = 0.5
  state layer_mix = 0.8

  action go
    fire bump

  animator
    trigger bump
    layer base
      entry
        to calm
      state calm animation=\"a_kf 200ms infinite\" speed=2
        to blended on=bump
      blend blended by=mix_val
        0 animation=\"a_kf 200ms\"
        1 animation=\"b_kf 200ms\"
    layer top mix=layer_mix additive=true
      entry
        to shimmer
      mix shimmer
        animation=\"g_kf 200ms\" weight=1
        animation=\"h_kf 200ms\" weight=mix_val

  view
    column width=\"100%\" height=\"100%\"
      box id=\"orb\" width=60 height=60 opacity=0.5
      button id=\"fire\" press=go
        text \"Fire\"
";
    let files = [("main.pr", SOURCE)];
    let (plan, names, scene) = compile_with_scene(&files, "main", &HEADER).expect("rich animator compile");
    let mut played = Played::open(plan, names, scene);
    // Advance in initial `calm` state (speed=2).
    played.step_by(0.05);
    let op_before = played.opacity("orb");
    assert!(op_before.is_finite(), "orb opacity finite before trigger");

    // Tap button to execute `fire bump` -> `Write::MotionFire` -> transitions to `blend blended`.
    played.tap("fire");
    played.step_by(0.05);
    played.step_by(0.05);
    let op_after = played.opacity("orb");
    let sx_after = played.scale_x("orb");
    assert!(
        op_after > 0.45 && op_after < 0.85,
        "Blend1D at mix_val=0.5 between a_kf (0.2..0.4) and b_kf (0.8..1.0) should land in (0.45, 0.85), got {op_after}"
    );
    assert!(
        (sx_after - 1.2).abs() < 0.05,
        "BlendDirect (1.0 -> 2.0 at mix_val=0.5 => 1.5) * additive layer_mix=0.8 should be ~1.2 (not ~0.804 from 100x scaling bug), got {sx_after}"
    );
}

#[test]
fn live_r2_transitionend_fires_on_second_listed_property() {
    const SOURCE: &str = "\
routes nav
  home \"/\"

event client opened()

component App
  state big = false
  state finished = 0

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action toggle
    big = not big

  action on_done
    finished = finished + 1

  view
    for e in stack(nav) key=e.id
      Page(big=big, toggle=toggle, on_done=on_done)

component Page
  props
    big: boolean
    toggle: action
    on_done: action

  view
    column width=\"100%\" height=\"100%\"
      box id=\"card\" width=80 height=80 opacity=1 scale=(big ? 1.5 : 1) transition=\"opacity 100ms linear, scale 220ms linear\" transitionend=on_done
      button id=\"toggle\" press=toggle
        text \"Toggle\"
";
    let files = [("main.pr", SOURCE)];
    let (plan, names, scene) = compile_with_scene(&files, "main", &HEADER).expect("transitionend second property compile");
    let end_count = plan.tables().constants.iter().filter(|c| c.property == 60051).count();
    assert!(
        end_count >= 2,
        "expected PROP_PROP_TRANSITION_END_EVENT (60051) on every PropertyTransition of the element, got {end_count}"
    );

    let mut played = Played::open(plan, names, scene);
    let read_finished = |p: &Played| -> f64 {
        let st = p.state.borrow();
        let t = st.plan.tables();
        let idx = t.slots.iter().position(|s| t.string(s.name) == Some("finished")).expect("finished slot");
        let rec = st.record.as_ref().expect("record");
        match rec.state().slots().get(idx) {
            Some(Value::Number(n)) => n.get(),
            other => panic!("expected number slot for finished, got {other:?}"),
        }
    };

    played.tap("toggle");
    let mut events = Vec::new();
    // Advance 140ms (past opacity's 100ms, before scale's 220ms): must NOT have fired yet.
    for _ in 0..7 {
        let out = played
            .player
            .step(&EngineStepInput { dt: 0.02, ..EngineStepInput::default() })
            .expect("engine step");
        for ev in out.reported_events {
            events.push(ev.clone());
            let heard = {
                let st = played.state.borrow();
                let (instance, comp) = st.top();
                let report = nux_scene_driver::Report { listener_target: None, event: &ev, path: &[], text: None };
                nux_scene_driver::surface_report_heard(&st.plan, &st.view, comp, instance, &report)
            };
            if let Ok(kind) = heard {
                played.state.borrow_mut().deliver(kind);
            }
        }
    }
    assert_eq!(read_finished(&played), 0.0, "scale transition (220ms) should not finish at 140ms; events={events:?}");

    // Advance another 140ms (total 280ms, past scale's 220ms): transitionend MUST fire!
    for _ in 0..7 {
        let out = played
            .player
            .step(&EngineStepInput { dt: 0.02, ..EngineStepInput::default() })
            .expect("engine step");
        for ev in out.reported_events {
            events.push(ev.clone());
            let heard = {
                let st = played.state.borrow();
                let (instance, comp) = st.top();
                let report = nux_scene_driver::Report { listener_target: None, event: &ev, path: &[], text: None };
                nux_scene_driver::surface_report_heard(&st.plan, &st.view, comp, instance, &report)
            };
            if let Ok(kind) = heard {
                played.state.borrow_mut().deliver(kind);
            }
        }
    }
    assert!(
        events.iter().any(|e| e.starts_with("#t ") && e.contains(" transitionend")),
        "expected `#t <elem_id> transitionend` for 2nd transition property `scale`, got {events:?}"
    );
    assert!(read_finished(&played) >= 1.0, "transitionend action should have fired for `scale`");
}
