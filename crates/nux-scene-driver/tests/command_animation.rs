//! Real-engine tests for the command-route motion pipeline on `nux-engine`
//! (`Play` / `Bind` / `MotionInput` / `End` / `PlayFollow` / `BindSource`,
//! lifting `SceneFileGate::Animation` and `SceneFileGate::AnimatorInMadeComponent`).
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

use primer_compile::{Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ArmRoute, On, Plan, SceneNames};
use nux_scene_driver::{
    Operation, PressReport, PressTarget, Report, commands, surface_operations, surface_press_heard,
    surface_report_heard,
};
use primer_plan::SceneAsset;
use nux::engine::{
    BorrowedValue, CommandRecord, CommandStream, EngineDriver, EngineDriverRound, EngineFile,
    EnginePlayer, EnginePlayerEvent, EnginePointerEvent, EnginePressKind, EngineStepInput,
    EngineStepOutput, EngineWriter, NxcbBuilder, ObjectRef,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "x", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const FRAME: f32 = 1.0 / 60.0;

const ROOT: &str = r##"use Page from "page"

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

struct Machine {
    plan: Plan,
    record: Option<Record>,
    view: View,
    pending: Vec<Operation>,
    heard: usize,
    unheard: usize,
}

impl Machine {
    fn start(plan: Plan, entry: &str) -> Machine {
        let t = plan.tables();
        let at = t
            .entries
            .iter()
            .position(|row| matches!(row.on, On::Event(name) if t.string(name) == Some(entry)))
            .map(|at| primer_plan::EntryId(u32::try_from(at).unwrap()))
            .expect("the entry");
        let mut known = Known::start(t).expect("starting world");
        for fact in [KnownFact::Here, KnownFact::Clear] {
            known.learn(KnownItem::Fact {
                fact,
                value: primer_plan::Value::Bool(true),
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
        .expect("record starts");
        let view = View {
            environment: Environment::default(),
            shared_surface: true,
            ..View::default()
        };
        let mut machine = Machine {
            plan,
            record: Some(begun.record),
            view,
            pending: Vec::new(),
            heard: 0,
            unheard: 0,
        };
        machine.deliver(begun.event.kind).expect("start delivers");
        machine
    }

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

    fn top(&self) -> Instance {
        self.record
            .as_ref()
            .and_then(|record| record.stack().last().copied())
            .expect("an instance on the stack")
            .instance
    }

    fn top_component(&self) -> primer_plan::ComponentId {
        let t = self.plan.tables();
        let top = self
            .record
            .as_ref()
            .and_then(|record| record.stack().last().copied())
            .expect("an instance on the stack");
        match top.shown {
            nux_machine::Shown::Route(r) => t.routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => t.stack_routes[e.0 as usize].component,
        }
    }
}

struct Driving(Rc<RefCell<Machine>>);

impl EngineDriver for Driving {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        scene: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        {
            let mut machine = self.0.borrow_mut();
            for ev in round.events {
                if let EnginePlayerEvent::Reported(name) = ev {
                    let instance = machine.top();
                    let comp = machine.top_component();
                    let report = Report { event: name.as_str(), path: &[], listener_target: None, text: None };
                    match surface_report_heard(&machine.plan, &machine.view, comp, instance, &report) {
                        Ok(kind) => {
                            machine.heard += 1;
                            machine.deliver(kind)?;
                        }
                        Err(_) => {
                            machine.unheard += 1;
                        }
                    }
                }
            }
        }
        let ops = std::mem::take(&mut self.0.borrow_mut().pending);
        for operation in ops {
            common::write_operation(scene, &operation)?;
        }
        Ok(())
    }
}

struct Played {
    _file: EngineFile,
    player: EnginePlayer,
    _names: SceneNames,
    machine: Rc<RefCell<Machine>>,
    last_keep_going: bool,
    last_settled: bool,
    _factory: PersistentFactory<RecordingFactory>,
}

impl Played {
    fn from_compiled(plan: Plan, names: SceneNames, scene: Scene) -> Played {
        Played::open(plan, names, scene, false)
    }

    /// As [`Played::from_compiled`], with the mount step alone: what
    /// follows is up to the caller, as for a host that steps on demand.
    fn mounted(plan: Plan, names: SceneNames, scene: Scene) -> Played {
        Played::open(plan, names, scene, true)
    }

    fn open(plan: Plan, names: SceneNames, scene: Scene, mount_only: bool) -> Played {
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
        player.set_driver(Some(Box::new(Driving(Rc::clone(&machine)))));
        let first = player.step(&EngineStepInput::default()).expect("initial mount step");
        let out = if mount_only {
            first
        } else {
            player.step(&EngineStepInput::default()).expect("initial t=0 settle")
        };
        Played {
            _file: file,
            player,
            _names: names,
            machine,
            last_keep_going: out.owes_time,
            last_settled: out.settled,
            _factory: factory,
        }
    }

    fn step_dt(&mut self, dt: f32) -> EngineStepOutput {
        self.step_with(dt, Vec::new())
    }

    fn step_with(&mut self, dt: f32, pointers: Vec<EnginePointerEvent>) -> EngineStepOutput {
        let out = self
            .player
            .step(&EngineStepInput { dt, pointer_events: pointers, ..EngineStepInput::default() })
            .expect("step");
        let mut delivered = false;
        for press in &out.presses {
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
            let stack = machine.record.as_ref().map(Record::stack).unwrap_or_default();
            let Some(instance) = stack.last().map(|one| one.instance) else { continue };
            let report = PressReport { target, path: &[] };
            let comp = machine.top_component();
            if let Ok(kind) =
                surface_press_heard(&machine.plan, &machine.view, comp, instance, &report)
            {
                machine.deliver(kind).expect("deliver press");
                delivered = true;
            }
        }
        let final_out = if delivered {
            self.player.step(&EngineStepInput::default()).expect("settle after press")
        } else {
            out
        };
        self.last_keep_going = final_out.owes_time;
        self.last_settled = final_out.settled;
        final_out
    }

    fn settle(&mut self, max_frames: usize) {
        for _ in 0..max_frames {
            let out = self.step_dt(FRAME);
            if out.settled && !out.owes_time {
                return;
            }
        }
    }

    fn find_layout(&self, id: &str) -> u32 {
        common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("missing LayoutComponent `{id}`"))
    }

    fn opacity(&self, id: &str) -> f32 {
        let slot = self.find_layout(id);
        self.player.scene.transforms.opacity[slot as usize]
    }

    fn scale_x(&self, id: &str) -> f32 {
        let slot = self.find_layout(id);
        self.player.scene.transforms.scale_x[slot as usize]
    }

    fn layout_bounds(&self, id: &str) -> [f32; 4] {
        common::bounds_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("missing LayoutComponent `{id}`"))
    }

    fn tap_id(&mut self, id: &str) {
        let [x, y, w, h] = self.layout_bounds(id);
        let (cx, cy) = (x + w / 2.0, y + h / 2.0);
        self.step_with(FRAME, vec![EnginePointerEvent::Down { x: cx, y: cy, pointer_id: 0 }]);
        self.step_with(FRAME, vec![EnginePointerEvent::Up { x: cx, y: cy, pointer_id: 0 }]);
    }

    fn text_of(&self, slot_name: &str) -> String {
        let machine = self.machine.borrow();
        let t = machine.plan.tables();
        let comp = machine.top_component();
        let slots = t.component_slots_of(comp).expect("component slots");
        let idx = slots
            .iter()
            .position(|row| t.string(row.name) == Some(slot_name))
            .unwrap_or_else(|| panic!("no state slot `{slot_name}`"));
        let top = machine.top();
        let state = machine
            .view
            .instances
            .iter()
            .find(|one| one.instance == top)
            .and_then(|one| one.state.as_ref())
            .expect("top instance state");
        match state.slots.get(idx) {
            Some(primer_plan::Value::Text(s)) => s.to_string(),
            other => panic!("slot `{slot_name}` is not text: {other:?}"),
        }
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 0.02
}

fn compile_command(files: &[(&str, &str)]) -> (Plan, SceneNames, Scene) {
    compile_with_scene_in(files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("command route failed:\n{}", r.text(files)))
}

/// 1. Command-buffer encoding parity for Play, Bind, Input, Fire, PlayFollow, BindSource, End.
#[test]
fn command_buffer_encodes_play_bind_input_fire_identically_to_engine() {
    use commands::{Command as Ours, Reference, Value as V};
    let past: u64 = (1u64 << 33) + 17;
    let ours = vec![
        Ours::Create { id: past, kind: 53, parent: None, after: None },
        Ours::Play {
            motion: past + 1,
            definition: Reference::Id(past),
            targets: vec![Some(Reference::Loaded(2)), None, Some(Reference::Id(1))],
        },
        Ours::Bind { motion: past + 1, slot: 1, object: Reference::Id(past + 2) },
        Ours::Input { motion: past + 1, input: past + 3, value: V::Number(1.0) },
        Ours::Input { motion: past + 1, input: past + 4, value: V::Bool(true) },
        Ours::Fire { motion: past + 1, input: past + 5 },
        Ours::PlayFollow {
            motion: past + 6,
            definition: Reference::Id(past),
            targets: vec![Some(Reference::Id(1))],
            source: Some(Reference::Id(2)),
        },
        Ours::BindSource { motion: past + 6, source: None },
        Ours::End { motion: past + 1 },
    ];
    let mut builder = NxcbBuilder::new();
    builder
        .create(past, 53, None, None)
        .play(
            past + 1,
            ObjectRef::Id(past),
            &[Some(ObjectRef::Loaded(2)), None, Some(ObjectRef::Id(1))],
        )
        .bind_slot(past + 1, 1, ObjectRef::Id(past + 2))
        .input_number(past + 1, past + 3, 1.0)
        .input_bool(past + 1, past + 4, true)
        .fire_trigger(past + 1, past + 5)
        .play_follow(
            past + 6,
            Some(ObjectRef::Id(2)),
            ObjectRef::Id(past),
            &[Some(ObjectRef::Id(1))],
        )
        .bind_source(past + 6, None)
        .end_motion(past + 1);
    let theirs_bytes = builder.finish();

    let bytes = commands::encode(&ours).expect("driver encodes");
    assert_eq!(bytes, theirs_bytes, "driver NXCB bytes must match nux-engine NxcbBuilder");

    let stream = CommandStream::validate(&bytes).expect("nux-engine validates driver bytes");
    let decoded: Vec<CommandRecord<'_>> = stream.iter().map(|(_, rec)| rec).collect();
    assert_eq!(decoded.len(), 9);
    assert_eq!(
        decoded[0],
        CommandRecord::Create { id: past, kind: 53, parent: None, after: None }
    );
    match decoded[1] {
        CommandRecord::Play { motion, definition, targets } => {
            assert_eq!(motion, past + 1);
            assert_eq!(definition, ObjectRef::Id(past));
            assert_eq!(
                targets.iter().collect::<Vec<_>>(),
                vec![Some(ObjectRef::Loaded(2)), None, Some(ObjectRef::Id(1))]
            );
        }
        other => panic!("expected Play, got {other:?}"),
    }
    assert_eq!(
        decoded[2],
        CommandRecord::Bind { motion: past + 1, slot: 1, object: ObjectRef::Id(past + 2) }
    );
    assert_eq!(
        decoded[3],
        CommandRecord::Input {
            motion: past + 1,
            input: past + 3,
            value: BorrowedValue::Number(1.0)
        }
    );
    assert_eq!(
        decoded[4],
        CommandRecord::Input {
            motion: past + 1,
            input: past + 4,
            value: BorrowedValue::Bool(true)
        }
    );
    assert_eq!(decoded[5], CommandRecord::Fire { motion: past + 1, input: past + 5 });
    match decoded[6] {
        CommandRecord::PlayFollow { motion, definition, targets, source } => {
            assert_eq!(motion, past + 6);
            assert_eq!(definition, ObjectRef::Id(past));
            assert_eq!(source, Some(ObjectRef::Id(2)));
            assert_eq!(targets.iter().collect::<Vec<_>>(), vec![Some(ObjectRef::Id(1))]);
        }
        other => panic!("expected PlayFollow, got {other:?}"),
    }
    assert_eq!(decoded[7], CommandRecord::BindSource { motion: past + 6, source: None });
    assert_eq!(decoded[8], CommandRecord::End { motion: past + 1 });
}

/// 2. Keyframes: one-shot with `puts_back`, `delay`, `infinite`,
/// `infinite alternate`, `fps=`/`work`/`quantize`, and `visibility` veil.
#[test]
fn keyframes_one_shot_delay_infinite_fps_and_veil_match_file_route() {
    let page = r##"keyframes fade_once
  0% opacity=0.2 scale=0.5
  100% opacity=1 scale=1

keyframes delayed
  0% opacity=0.1
  100% opacity=0.9

keyframes pulse
  0% opacity=1
  100% opacity=0.3

keyframes stepped fps=10 quantize=true work-start=0ms work-end=400ms
  0ms opacity=0.2
  400ms opacity=1

keyframes window
  "curtain" from=100ms to=300ms
    0ms opacity=0.5
    400ms opacity=1

component Page
  view
    column gap=8 animation="window 400ms linear"
      box id="once" width=60 height=20 opacity=0.8 background-color="#336699" animation="fade_once 300ms linear"
      box id="wait" width=60 height=20 opacity=0.7 background-color="#339966" animation="delayed 200ms 150ms linear"
      box id="loop" width=60 height=20 background-color="#993366" animation="pulse 200ms linear infinite alternate"
      box id="step" width=60 height=20 background-color="#663399" animation="stepped 400ms"
      box id="curtain" width=60 height=20 background-color="#996633"
        box id="child" width=20 height=10 background-color="#ffffff"
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(!plan.tables().motions.is_empty(), "command route emits motions");
    assert!(!plan.tables().elements.is_empty(), "Page is wholly made by command");

    let mut c = Played::from_compiled(plan, names, scene);

    let mut step_values = Vec::new();
    // Step across 600ms (36 frames at 60Hz) and verify keyframes behavior on every box.
    for frame in 0..36 {
        c.step_dt(FRAME);
        let t = (frame + 1) as f32 * FRAME;
        step_values.push(c.opacity("step"));

        // `once`: 300ms linear from 0.2->1.0 and scale 0.5->1.0, then restores resting 0.8 / 1.0.
        if (t - 0.15).abs() < 0.01 {
            assert!(
                near(c.opacity("once"), 0.6),
                "once mid-flight opacity at t={t}: {}",
                c.opacity("once")
            );
            assert!(
                near(c.scale_x("once"), 0.75),
                "once mid-flight scale at t={t}: {}",
                c.scale_x("once")
            );
        }

        // `wait`: 150ms delay (holds opening 0% frame 0.1), then 200ms linear 0.1->0.9, then restores 0.7.
        if (t - 0.05).abs() < 0.01 {
            assert!(
                near(c.opacity("wait"), 0.1),
                "wait holds opening 0% opacity during delay at t={t}: {}",
                c.opacity("wait")
            );
        }
        if (t - 0.25).abs() < 0.01 {
            assert!(
                near(c.opacity("wait"), 0.5),
                "wait mid-flight opacity at t={t}: {}",
                c.opacity("wait")
            );
        }

        // `loop`: 200ms linear infinite alternate 1.0 -> 0.3 -> 1.0.
        if (t - 0.10).abs() < 0.01 {
            assert!(
                near(c.opacity("loop"), 0.65),
                "loop forward mid-flight at t={t}: {}",
                c.opacity("loop")
            );
        }
        if (t - 0.20).abs() < 0.01 {
            assert!(
                near(c.opacity("loop"), 0.3),
                "loop turnaround at t={t}: {}",
                c.opacity("loop")
            );
        }
        if (t - 0.30).abs() < 0.01 {
            assert!(
                near(c.opacity("loop"), 0.65),
                "loop reverse mid-flight at t={t}: {}",
                c.opacity("loop")
            );
        }
        if (t - 0.40).abs() < 0.01 {
            assert!(
                near(c.opacity("loop"), 1.0),
                "loop returned to 1.0 at t={t}: {}",
                c.opacity("loop")
            );
        }

        // `curtain`: opacity eases 0.5->1.0 across 400ms window.
        if (t - 0.20).abs() < 0.01 {
            assert!(
                near(c.opacity("curtain"), 0.75),
                "curtain mid-window opacity at t={t}: {}",
                c.opacity("curtain")
            );
        }
    }
    // `step`: quantized at 10fps (100ms steps) across 0..400ms with default CSS `ease`.
    // At t=100ms..199ms (frame 1/4 = 0.25), ease(0.25) = 0.40851 -> opacity = 0.2 + 0.8 * 0.40851 = 0.5268.
    assert!(
        near(step_values[1], 0.2) && near(step_values[2], 0.2),
        "quantized step holds 0.2 in first 100ms: {:?}",
        &step_values[..6]
    );
    assert!(
        near(step_values[8], 0.5268) && (step_values[7] - step_values[9]).abs() < 1e-5,
        "quantized step holds 10fps plateau at 150ms: {:?}",
        &step_values[6..11]
    );

    // After 600ms, `once` (300ms) and `wait` (350ms) have put back resting values.
    assert!(near(c.opacity("once"), 0.8), "once restored to 0.8: {}", c.opacity("once"));
    assert!(near(c.scale_x("once"), 1.0), "once scale restored to 1.0: {}", c.scale_x("once"));
    assert!(near(c.opacity("wait"), 0.7), "wait restored to 0.7: {}", c.opacity("wait"));
}

/// 3. `joins` targeting siblings and an element inside a toggling `if` arm (re-bound via `Bind`).
#[test]
fn joins_across_if_arm_rebinds_and_matches_file_route() {
    let page = r##"keyframes group
  "static_target"
    0% opacity=0.2
    100% opacity=1
  "arm_target"
    0% opacity=0.1
    100% opacity=0.9

component Page
  state shown = false

  action toggle
    shown = not shown

  view
    column gap=8 animation="group 400ms linear infinite alternate"
      button id="btn" press=toggle
        text "Toggle" font-size=14
      box id="static_target" width=60 height=20 background-color="#336699"
      if shown
        box id="arm_target" width=60 height=20 background-color="#993366"
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(plan.tables().arms.iter().all(|a| a.route == ArmRoute::Created), "arm takes Created route");
    assert_eq!(plan.tables().motions.len(), 1, "one command motion with joined arm target");

    let mut c = Played::from_compiled(plan, names, scene);

    // Advance 10 frames (~167ms) with `shown = false` (arm slot starts unbound).
    let mut static_prev = c.opacity("static_target");
    for _ in 0..10 {
        c.step_dt(FRAME);
        let cur = c.opacity("static_target");
        assert!(cur >= static_prev - 0.01, "static_target rising: {static_prev} -> {cur}");
        static_prev = cur;
    }
    assert!(
        static_prev > 0.45 && static_prev < 0.75,
        "static_target mid-flight after 10 frames: {static_prev}"
    );

    // Open the `if` arm: `Bind` attaches the newly created `arm_target` to the live motion!
    c.tap_id("btn");
    let mut arm_samples = Vec::new();
    for _ in 0..15 {
        c.step_dt(FRAME);
        arm_samples.push(c.opacity("arm_target"));
    }
    let min_arm = arm_samples.iter().copied().fold(f32::INFINITY, f32::min);
    let max_arm = arm_samples.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_arm - min_arm > 0.15,
        "arm_target animates after Bind: {arm_samples:?}"
    );

    // Close and reopen: `Bind` re-attaches the fresh `arm_target`.
    c.tap_id("btn");
    c.step_dt(FRAME);
    c.tap_id("btn");
    let mut reopened_samples = Vec::new();
    for _ in 0..10 {
        c.step_dt(FRAME);
        reopened_samples.push(c.opacity("arm_target"));
    }
    let min_re = reopened_samples.iter().copied().fold(f32::INFINITY, f32::min);
    let max_re = reopened_samples.iter().copied().fold(f32::NEG_INFINITY, f32::max);
    assert!(
        max_re - min_re > 0.10,
        "reopened arm_target animates after re-Bind: {reopened_samples:?}"
    );
}

/// 4. `animationend=` and `animationcue=` on both a root made component and
/// two sibling placed child components (verifying `#m <def_base>` disambiguation).
#[test]
fn animationend_and_animationcue_on_root_and_sibling_placed_children() {
    let badge = r##"keyframes pop
  0% opacity=0.2
  50% cue="half"
  100% opacity=1

component Badge
  props
    label: string
    on_cue: action
    on_end: action

  view
    box width=80 height=24 background-color="#336699" animation="pop 200ms linear" animationcue=on_cue animationend=on_end
      text label font-size=14
"##;
    let page = r##"use Badge from "badge"

keyframes intro
  0% opacity=0.3
  50% cue="half"
  100% opacity=1

component Page
  state log = ""

  action mark(tag: string)
    log = `${log}${tag};`

  action root_cue
    mark("rc")

  action root_end
    mark("re")

  action a_cue
    mark("ac")

  action a_end
    mark("ae")

  action b_cue
    mark("bc")

  action b_end
    mark("be")

  view
    column gap=8
      box width=80 height=24 background-color="#225588" animation="intro 200ms linear" animationcue=root_cue animationend=root_end
      Badge(label="A", on_cue=a_cue, on_end=a_end)
      Badge(label="B", on_cue=b_cue, on_end=b_end)
      text log id="log" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page), ("badge.pr", badge)];
    let (plan, names, scene) = compile_command(&files);
    assert!(plan.tables().motions.iter().any(|m| m.has_events), "command motions carry events");

    let mut c = Played::from_compiled(plan, names, scene);

    // Run 30 frames (~500ms), plenty for all 200ms cues + ends to fire and settle.
    for _ in 0..30 {
        c.step_dt(FRAME);
    }
    let c_log = c.text_of("log");
    for expected in ["rc;", "re;", "ac;", "ae;", "bc;", "be;"] {
        assert!(c_log.contains(expected), "command route missing `{expected}` in `{c_log}`");
    }
    assert_eq!(c_log.len(), 18, "exact six events fired once each: `{c_log}`");
    // Once all one-shot animations have completed and settled, stepping again stays quiet.
    c.settle(10);
    assert!(c.last_settled && !c.last_keep_going, "one-shot command animations settle quietly");
}

/// 5. `scroll-timeline=` on a made `scroll` + made follower, including arm open/close/reopen.
#[test]
fn scroll_timeline_on_made_scroll_matches_file_route() {
    let page = r##"keyframes fade
  0% opacity=0.2
  100% opacity=1

component Page
  state open = true

  action toggle
    open = not open

  view
    column gap=8 height=400
      button id="btn" press=toggle
        text "Toggle" font-size=14
      box id="header" width=120 height=24 background-color="#336699" animation="fade linear" animation-timeline="--feed" animation-range="0 100"
      if open
        scroll id="feed" width=300 height=160 scroll-timeline="--feed y"
          column gap=8
            box width=280 height=120 background-color="#446688"
            box width=280 height=120 background-color="#6688aa"
            box width=280 height=120 background-color="#88aacc"
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(plan.tables().arms.iter().all(|a| a.route == ArmRoute::Created), "scroll arm takes Created route");
    assert_eq!(plan.tables().follows.len(), 1, "one command-route scroll follow");

    let mut c = Played::from_compiled(plan, names, scene);
    c.settle(10);
    assert!(near(c.opacity("header"), 0.2), "starts at 0.2: {}", c.opacity("header"));

    // Drag the scroll container upward by 50pt (progress 0.5 -> opacity 0.6).
    let [x, y, w, h] = c.layout_bounds("feed");
    let (cx, cy) = (x + w / 2.0, y + h / 2.0);
    c.step_with(FRAME, vec![EnginePointerEvent::Down { x: cx, y: cy, pointer_id: 0 }]);
    c.step_with(FRAME, vec![EnginePointerEvent::Move { x: cx, y: cy - 50.0, dt: 0.05, pointer_id: 0 }]);
    c.step_with(FRAME, vec![EnginePointerEvent::Up { x: cx, y: cy - 50.0, pointer_id: 0 }]);
    c.settle(10);
    assert!(c.opacity("header") > 0.4, "header faded in during scroll: {}", c.opacity("header"));

    // Close the `if open` arm: `BindSource(None)` resets header back to progress 0 (0.2).
    c.tap_id("btn");
    c.settle(10);
    assert!(near(c.opacity("header"), 0.2), "closed arm resets header to 0.2: {}", c.opacity("header"));
}

/// 6. Animated SVG parts (opacity, transform, fill/stroke/dash, `d` morph, part
/// `animationend=` & `animationcue=`) and SVG exit paint animation (`exit_part_paint`).
#[test]
fn animated_svg_parts_and_exit_paint_match_file_route() {
    let page = r##"keyframes spin_part
  0% rotate=0 opacity=0.3 fill=#ff0000 stroke=#00ff00 stroke-width=1 stroke-dashoffset=64
  50% cue="mid"
  100% rotate=90 opacity=1 fill=#0000ff stroke=#ff00ff stroke-width=4 stroke-dashoffset=0

keyframes morph
  0% d="M 0 0 L 10 0 L 10 10 Z"
  100% d="M 0 0 L 20 0 L 20 20 Z"

keyframes exit_tint
  0% fill=#336699 opacity=1
  100% fill=#cc3333 opacity=0

component Page
  state show_icon = true
  state events = ""

  action on_cue
    events = `${events}cue;`

  action on_end
    events = `${events}end;`

  action hide_icon
    show_icon = false

  view
    column gap=8
      button id="hide" press=hide_icon
        text "Hide" font-size=14
      svg id="art" viewBox="0 0 24 24" width=48 height=48
        rect x=2 y=2 width=16 height=16 fill=#ff0000 stroke=#00ff00 stroke-width=2 stroke-dasharray="64" stroke-dashoffset=64 animation="spin_part 200ms linear" animationcue=on_cue animationend=on_end
        path d="M 0 0 L 10 0 L 10 10 Z" fill=#222222 animation="morph 200ms linear"
      if show_icon
        svg id="leaving_svg" viewBox="0 0 24 24" width=32 height=32 -primer-exit-animation="exit_tint 200ms linear"
          rect x=0 y=0 width=24 height=24 fill=#336699
      text events id="events" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(plan.tables().arms.iter().all(|a| a.route == ArmRoute::Created), "leaving svg arm takes Created route");
    assert!(!plan.tables().motions.is_empty(), "command route emits SVG part motions");
    assert!(!plan.tables().exit_animations.is_empty(), "leaving svg emits command exit animation");

    let mut c = Played::from_compiled(plan, names, scene);
    for _ in 0..25 {
        c.step_dt(FRAME);
    }
    assert_eq!(c.text_of("events"), "cue;end;", "part cue and end both fired");

    // Hide the leaving SVG: plays `exit_tint` then drops cleanly and settles.
    c.tap_id("hide");
    c.settle(30);
    assert!(c.last_settled && !c.last_keep_going, "SVG exit finishes and settles cleanly");
}

/// 7. Made-component `animator` block: `when=` input changes (`MotionInput`),
/// `exit-time=`, `duration=` mix, `entered=` action, arm target drop/reopen (`Bind`),
/// and quiet settled state at rest.
#[test]
fn made_component_animator_inputs_mix_entered_arm_rebind_and_settle_parity() {
    let page = r##"keyframes idle
  "pip"
    0ms opacity=0.4
    200ms opacity=0.4
  "arm_pip"
    0ms opacity=0.3
    200ms opacity=0.3

keyframes active
  "pip"
    0ms opacity=0.4
    200ms opacity=1
  "arm_pip"
    0ms opacity=0.3
    200ms opacity=0.95

component Page
  state busy = false
  state show_arm = true
  state enters = ""

  action toggle_busy
    busy = not busy

  action toggle_arm
    show_arm = not show_arm

  action on_idle
    enters = `${enters}i;`

  action on_active
    enters = `${enters}a;`

  animator
    layer pip
      entry
        to idle
      state idle animation="idle" entered=on_idle
        to active when=busy duration=100ms
      state active animation="active" entered=on_active
        to idle when=(not busy) exit-time=50% duration=100ms

  view
    column gap=8
      button id="busy_btn" press=toggle_busy
        text "Busy" font-size=14
      button id="arm_btn" press=toggle_arm
        text "Arm" font-size=14
      box id="pip" width=60 height=24 background-color="#336699"
      if show_arm
        box id="arm_pip" width=60 height=24 background-color="#993366"
      text enters id="enters" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(!plan.tables().elements.is_empty(), "Page with animator is wholly made by command");
    assert_eq!(plan.tables().motions.len(), 1, "one command-route animator motion");
    assert!(!plan.tables().motion_inputs.is_empty(), "animator inputs wired via motion_inputs");

    let mut c = Played::from_compiled(plan, names, scene);

    // Initial state settles into `idle` and fires `on_idle` once.
    c.settle(30);
    assert!(near(c.opacity("pip"), 0.4), "idle pip opacity: {}", c.opacity("pip"));
    assert!(near(c.opacity("arm_pip"), 0.3), "idle arm_pip opacity: {}", c.opacity("arm_pip"));
    assert_eq!(c.text_of("enters"), "i;");
    assert!(c.last_settled && !c.last_keep_going, "settled idle animator asks for no frames");

    // Flip `busy = true`: transitions to `active` with 100ms mix, fires `on_active`, settles at 1.0 / 0.95.
    c.tap_id("busy_btn");
    for _ in 0..25 {
        c.step_dt(FRAME);
    }
    assert!(near(c.opacity("pip"), 1.0), "active pip reached 1.0: {}", c.opacity("pip"));
    assert!(near(c.opacity("arm_pip"), 0.95), "active arm_pip reached 0.95: {}", c.opacity("arm_pip"));
    assert_eq!(c.text_of("enters"), "i;a;");
    c.settle(20);
    assert!(c.last_settled && !c.last_keep_going, "settled active animator asks for no frames");

    // Drop `arm_pip` and reopen it while `active`, then flip `busy = false` back to `idle`:
    // `Bind` re-attaches `arm_pip` so transitioning back to `idle` animates the fresh `arm_pip` to 0.3!
    c.tap_id("arm_btn");
    c.settle(5);
    c.tap_id("arm_btn");
    c.settle(5);
    c.tap_id("busy_btn");
    c.settle(30);
    assert!(near(c.opacity("pip"), 0.4), "returned to idle pip 0.4: {}", c.opacity("pip"));
    assert!(near(c.opacity("arm_pip"), 0.3), "rebound arm_pip returned to idle 0.3: {}", c.opacity("arm_pip"));
    assert_eq!(c.text_of("enters"), "i;a;i;");
    assert!(c.last_settled && !c.last_keep_going, "settled back in idle quietly");
}

/// 8. UNIV-8308 P1 #3: `animationcue=` and `animationend=` on an element passed
/// inside a component's `children` slot (`RegionKind::Children`) route cleanly
/// through `surface_report_heard` and fire caller actions.
#[test]
fn animationend_and_animationcue_inside_children_slot_route_cleanly() {
    let page = r##"keyframes ping
  0% opacity=0.2
  50% cue="half"
  100% opacity=1

component Card
  slot
  view
    column gap=4
      children

component Page
  state log = ""

  action on_cue
    log = `${log}cue;`

  action on_end
    log = `${log}end;`

  view
    column gap=8
      Card
        box id="slotted" width=60 height=24 background-color="#336699" animation="ping 200ms linear" animationcue=on_cue animationend=on_end
      text log id="log" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(
        plan.tables().regions.iter().any(|r| r.kind == primer_plan::RegionKind::Children),
        "plan includes RegionKind::Children"
    );
    assert!(
        plan.tables().motions.iter().any(|m| m.has_events),
        "slotted animation emits event-bearing command motion"
    );
    let mut c = Played::from_compiled(plan, names, scene);
    for _ in 0..25 {
        c.step_dt(FRAME);
    }
    assert_eq!(c.text_of("log"), "cue;end;", "slotted animationcue and animationend both routed cleanly");
}

/// 9. UNIV-8308 P2 #2: when one engine advance queues BOTH an `animationcue`
/// and an `animationend` for placed child A, and the cue action replaces A with
/// placed child B in the same step, B gets a distinct `def_base` so A's queued
/// `animationend` report is cleanly dropped instead of misrouted to B.
#[test]
fn same_advance_cue_swap_does_not_misroute_queued_end_report() {
    let badge = r##"keyframes flash
  0% opacity=0.2
  50% cue="swap"
  100% opacity=1

component Badge
  props
    label: string
    on_cue: action
    on_end: action

  view
    box width=80 height=24 background-color="#336699" animation="flash 100ms linear" animationcue=on_cue animationend=on_end
      text label font-size=14
"##;
    let page = r##"use Badge from "badge"

component Page
  state show_a = true
  state log = ""

  action a_cue
    show_a = false
    log = `${log}swap;`

  action a_end
    log = `${log}ae;`

  action b_cue
    log = `${log}bc;`

  action b_end
    log = `${log}be;`

  view
    column gap=8
      if show_a
        Badge(label="A", on_cue=a_cue, on_end=a_end)
      else
        Badge(label="B", on_cue=b_cue, on_end=b_end)
      text log id="log" font-size=14
"##;
    let files = [("main.pr", ROOT), ("badge.pr", badge), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(
        plan.tables().motions.iter().any(|m| m.has_events),
        "Badge animation emits event-bearing command motion"
    );

    let mut c = Played::from_compiled(plan, names, scene);
    // Single coarse step (200ms > 100ms duration) crosses BOTH 50% cue and 100%
    // end of Badge A in the same engine advance, queuing both reports together.
    c.step_dt(0.2);
    assert_eq!(
        c.text_of("log"),
        "swap;",
        "Badge A's queued animationend must NOT misroute to newly mounted Badge B"
    );
    assert!(
        c.machine.borrow().unheard >= 1,
        "Badge A's stale queued animationend should be rejected as unheard (unheard={})",
        c.machine.borrow().unheard
    );

    // Advance Badge B through its own 100ms animation: now B's cue and end fire normally.
    for _ in 0..15 {
        c.step_dt(FRAME);
    }
    assert_eq!(
        c.text_of("log"),
        "swap;bc;be;",
        "Badge B runs its own cue and animationend normally after mounting"
    );
}

/// UNIV-8657: an animator that starts in a `state` with no `animation=`, as
/// New state machine writes one, plays on the engine: the layer rests in
/// that state, which plays nothing, so each element keeps its own look and
/// the player asks for no frames; its `entered=` action runs; and a move to
/// a state that plays a block, and back, works as with any other state.
///
/// Oracle: the element's own `opacity=0.6`, the `active` block's last
/// frame (1), and `entered=` running each time the layer enters a state.
#[test]
fn an_animator_that_starts_in_a_state_playing_nothing_stays_put() {
    let page = r##"keyframes active
  "pip"
    0ms opacity=0.6
    200ms opacity=1

component Page
  state busy = false
  state enters = ""

  action toggle_busy
    busy = not busy

  action on_idle
    enters = `${enters}i;`

  action on_active
    enters = `${enters}a;`

  animator
    layer main
      entry
        to idle
      state idle entered=on_idle
        to active when=busy
      state active animation="active" entered=on_active
        to idle when=(not busy)

  view
    column gap=8
      button id="busy_btn" press=toggle_busy
        text "Busy" font-size=14
      box id="pip" width=60 height=24 opacity=0.6 background-color="#336699"
      text enters id="enters" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert_eq!(plan.tables().motions.len(), 1, "one command-route animator motion");

    let mut c = Played::from_compiled(plan, names, scene);
    c.settle(30);
    assert!(near(c.opacity("pip"), 0.6), "idle keeps pip's own opacity: {}", c.opacity("pip"));
    assert_eq!(c.text_of("enters"), "i;", "the empty state is entered once");
    assert!(c.last_settled && !c.last_keep_going, "a state that plays nothing asks for no frames");
    for _ in 0..30 {
        c.step_dt(FRAME);
    }
    assert!(near(c.opacity("pip"), 0.6), "and stays put: {}", c.opacity("pip"));
    assert_eq!(c.text_of("enters"), "i;");

    c.tap_id("busy_btn");
    c.settle(40);
    assert!(near(c.opacity("pip"), 1.0), "active plays its block to its last frame: {}", c.opacity("pip"));
    assert_eq!(c.text_of("enters"), "i;a;");

    c.tap_id("busy_btn");
    c.settle(40);
    assert_eq!(c.text_of("enters"), "i;a;i;", "back in the state that plays nothing");
    assert!(c.last_settled && !c.last_keep_going, "settled back in idle quietly");
}

/// Steps a frame at a time only while the player asks for one, as a host
/// that draws on demand does, at most `max_frames`.
fn run_while_owed(c: &mut Played, max_frames: usize) {
    for _ in 0..max_frames {
        if !c.last_keep_going {
            return;
        }
        c.step_dt(FRAME);
    }
}

/// UNIV-8657: a move from a state that plays nothing, which holds as the
/// layer arrives, is taken without anything else waking the player: after
/// the entry, through two such states in a row, and after a playing
/// state's `exit-time=`, the host stepping only while the player asks for
/// frames once it is open. Stepped from the mount step alone, each ends
/// where a machine whose entry goes straight to `active` ends.
///
/// Oracle: the `active` block's last frame (1) and its `entered=` action,
/// reached with no input changed after the start; and the same machine
/// with no state between its entry and `active`.
#[test]
fn a_move_from_a_state_playing_nothing_is_taken_without_another_wake() {
    let page = |lines: &str| {
        format!(
            r##"keyframes flash
  "pip"
    0ms opacity=0.6
    100ms opacity=0.6

keyframes active
  "pip"
    0ms opacity=0.6
    200ms opacity=1

component Page
  state enters = ""

  action on_active
    enters = `${{enters}}a;`

  animator
    layer main
{lines}
      state active animation="active" entered=on_active

  view
    column gap=8
      box id="pip" width=60 height=24 opacity=0.6 background-color="#336699"
      text enters id="enters" font-size=14
"##
        )
    };
    let cases = [
        ("with no state between", "      entry\n        to active"),
        ("after the entry", "      entry\n        to idle\n      state idle\n        to active"),
        ("with `speed=0` written", "      entry\n        to idle\n      state idle speed=0\n        to active"),
        (
            "through two in a row",
            "      entry\n        to idle\n      state idle\n        to ready\n      state ready\n        to active",
        ),
        (
            "after an exit time",
            "      entry\n        to flash\n      state flash animation=\"flash\"\n        to idle exit-time=100%\n      state idle\n        to active",
        ),
    ];
    // What the layer shows once the player asks for no more frames: the
    // actions run, pip's opacity, and whether it still asks.
    let play = |lines: &str, mount_only: bool| {
        let page = page(lines);
        let files = [("main.pr", ROOT), ("page.pr", page.as_str())];
        let (plan, names, scene) = compile_command(&files);
        let mut c = if mount_only {
            Played::mounted(plan, names, scene)
        } else {
            Played::from_compiled(plan, names, scene)
        };
        run_while_owed(&mut c, 120);
        (c.text_of("enters"), (c.opacity("pip") * 100.0).round() / 100.0, c.last_keep_going)
    };
    let control_mounted = play(cases[0].1, true);
    for (what, lines) in cases {
        // Mounted and settled once, as `Played` opens every player here,
        // then stepped only while it asks: the layer reaches `active`.
        let (enters, opacity, owes) = play(lines, false);
        assert_eq!(enters, "a;", "{what}: the layer reached `active`");
        assert!(near(opacity, 1.0), "{what}: active played to its last frame: {opacity}");
        assert!(!owes, "{what}: and then asked for no frames");
        // Mounted alone: a state that plays nothing on the way changes
        // nothing against a machine whose entry goes straight to `active`.
        assert_eq!(play(lines, true), control_mounted, "{what}: from the mount step alone");
    }
}

/// UNIV-8657: one fired trigger takes one move. Through a state that plays
/// nothing, a move on a trigger waits for the trigger fired after the
/// layer arrives, as from any other state.
///
/// Oracle: `entered=` running once for each state the layer enters, and a
/// trigger fired once taking the layer one state on.
#[test]
fn one_trigger_takes_one_move_through_a_state_playing_nothing() {
    let page = r##"keyframes active
  "pip"
    0ms opacity=0.6
    200ms opacity=1

component Page
  state enters = ""

  action go
    fire next

  action on_mid
    enters = `${enters}m;`

  action on_active
    enters = `${enters}a;`

  animator
    trigger next
    layer main
      entry
        to start
      state start
        to mid on=next
      state mid entered=on_mid
        to active on=next
      state active animation="active" entered=on_active

  view
    column gap=8
      button id="go_btn" press=go
        text "Go" font-size=14
      box id="pip" width=60 height=24 opacity=0.6 background-color="#336699"
      text enters id="enters" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    let mut c = Played::from_compiled(plan, names, scene);
    c.settle(30);
    assert_eq!(c.text_of("enters"), "", "the layer rests in `start`");
    c.tap_id("go_btn");
    c.settle(40);
    assert_eq!(c.text_of("enters"), "m;", "one trigger, one move: the layer is in `mid`");
    c.tap_id("go_btn");
    c.settle(40);
    assert_eq!(c.text_of("enters"), "m;a;", "the next trigger takes it on to `active`");
    assert!(near(c.opacity("pip"), 1.0), "active played: {}", c.opacity("pip"));
}
