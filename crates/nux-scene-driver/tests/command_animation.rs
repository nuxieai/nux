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

/// Real end-to-end runtime test: a single `<svg>` mascot rig with inner named
/// `<g id="head">`, `<g id="wing_left">`, `<path id="mouth">`, and
/// `<path id="scarf">` driven by a multi-layer component `animator`
/// (`blend by=mood` + `mix` + `layer react additive=true` + `trigger boop`)
/// animates transforms, additive translation around non-zero `transform-origin`
/// without origin double-addition, fill/stroke color, path `d` vertices, and
/// stroke trim live in `nux-engine`.
#[test]
fn single_svg_mascot_animator_blend_additive_trigger_and_morph_live() {
    let page = r##"keyframes mood_calm
  "head"
    0ms rotate=0 translate="0 0"
    200ms rotate=0 translate="0 0"
  "mouth"
    0ms d="M 38 42 Q 50 42 62 42" stroke=#0000ff
    200ms d="M 38 42 Q 50 42 62 42" stroke=#0000ff

keyframes mood_happy
  "head"
    0ms rotate=20 translate="0 -8"
    200ms rotate=20 translate="0 -8"
  "mouth"
    0ms d="M 38 42 Q 50 62 62 42" stroke=#00ff00
    200ms d="M 38 42 Q 50 62 62 42" stroke=#00ff00

keyframes wing_a
  "wing_left"
    0ms rotate=0 opacity=0.4
    200ms rotate=0 opacity=0.4
  "scarf"
    0ms trim-end=0.25
    200ms trim-end=0.25

keyframes wing_b
  "wing_left"
    0ms rotate=40 opacity=1
    200ms rotate=40 opacity=1
  "scarf"
    0ms trim-end=0.75
    200ms trim-end=0.75

keyframes boop_react
  "head"
    0ms rotate=-15 translate="0 -6"
    200ms rotate=-15 translate="0 -6"

component Page
  state mood = 0.0
  state wing_w = 0.0

  action set_half
    mood = 0.5
    wing_w = 0.5

  action set_happy
    mood = 1.0
    wing_w = 1.0

  action do_boop
    fire boop

  animator
    trigger boop
    layer body
      entry
        to mood_blend
      blend mood_blend by=mood
        0 animation="mood_calm infinite"
        1 animation="mood_happy infinite"
    layer wings
      entry
        to wing_mix
      mix wing_mix
        animation="wing_a infinite" weight=1
        animation="wing_b infinite" weight=wing_w
    layer react additive=true
      entry
        to rest
      state rest
        to booped on=boop
      state booped animation="boop_react"
        to rest exit-time=100%

  view
    column gap=8
      svg id="mascot" viewBox="0 0 100 100" width=100 height=100
        g id="wing_left" transform-origin="25 55"
          path d="M 25 55 L 8 45 L 14 68 Z" fill=#f59e0b
        g id="head" transform-origin="50 35"
          circle cx=50 cy=35 r=22 fill=#fbbf24
          path id="mouth" d="M 38 42 Q 50 42 62 42" fill="none" stroke=#0000ff stroke-width=3
        path id="scarf" d="M 30 60 L 70 60" fill="none" stroke=#ea580c stroke-width=4 trim-start=0 trim-end=1
      button id="half_btn" press=set_half
        text "Half" font-size=14
      button id="happy_btn" press=set_happy
        text "Happy" font-size=14
      button id="boop_btn" press=do_boop
        text "Boop" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    let mut c = Played::from_compiled(plan, names, scene);
    c.step_dt(FRAME);
    c.step_dt(FRAME);

    let mascot_bounds = c.layout_bounds("mascot");
    let head_slot = common::find_slot_by_name(&c.player.scene, "head").expect("head node");
    let wing_slot = common::find_slot_by_name(&c.player.scene, "wing_left").expect("wing_left node");
    let mouth_slot = common::find_slot_by_name(&c.player.scene, "mouth").expect("mouth node");
    let scarf_slot = common::find_slot_by_name(&c.player.scene, "scarf").expect("scarf node");

    let head_rot = |played: &Played| played.player.scene.transforms.rotation[head_slot as usize].to_degrees();
    let head_y = |played: &Played| played.player.scene.transforms.y[head_slot as usize];
    let head_world_ty = |played: &Played| played.player.scene.transforms.world[head_slot as usize].ty();
    let wing_rot = |played: &Played| played.player.scene.transforms.rotation[wing_slot as usize].to_degrees();
    let wing_op = |played: &Played| played.player.scene.transforms.opacity[wing_slot as usize];
    let mouth_color = |played: &Played| common::solid_color_in_subtree(&played.player.scene, mouth_slot).expect("mouth stroke color");
    let first_shape_in = |played: &Played, root_slot: u32| -> nux::engine::ShapeId {
        let mut stack = vec![root_slot];
        while let Some(cur) = stack.pop() {
            let node = nux::engine::NodeIdx(cur);
            if played.player.scene.tree.kind(node) == nux::engine::NodeKind::Shape {
                return nux::engine::ShapeId(played.player.scene.tree.payload(node));
            }
            stack.extend(played.player.scene.node_children(cur));
        }
        panic!("missing Shape under slot {root_slot}");
    };
    let mouth_shape_id = first_shape_in(&c, mouth_slot);
    let scarf_shape_id = first_shape_in(&c, scarf_slot);
    let mouth_bounds_max_y = |played: &mut Played| {
        let _ = common::draw_stream(&mut played.player);
        played.player.scene.shapes.shape(mouth_shape_id).expect("mouth shape").bounds.max_y
    };
    let scarf_trim_end = |played: &Played| -> f32 {
        let shape = played.player.scene.shapes.shape(scarf_shape_id).expect("scarf shape");
        shape
            .paints
            .iter()
            .filter_map(|&pid| played.player.scene.shapes.paint(pid))
            .find_map(|p| p.trim.as_ref().map(|t| t.end))
            .expect("scarf trim spec")
    };

    // 1. Calm baseline (mood = 0.0, wing_w = 0.0).
    assert!((head_rot(&c) - 0.0).abs() < 0.5, "calm head rotation ~0deg, got {}", head_rot(&c));
    assert!((head_y(&c) - 0.0).abs() < 0.25, "calm head local translate y ~0, got {}", head_y(&c));
    let expected_origin_ty = mascot_bounds[1] + 35.0;
    assert!(
        (head_world_ty(&c) - expected_origin_ty).abs() < 0.5,
        "calm head world ty should match transform-origin y ({expected_origin_ty}), got {}",
        head_world_ty(&c)
    );
    assert_eq!(mouth_color(&c), 0xFF00_00FF, "calm mouth stroke color is blue");
    assert!((wing_rot(&c) - 0.0).abs() < 0.5, "wing_a rotation ~0deg, got {}", wing_rot(&c));
    assert!((wing_op(&c) - 0.4).abs() < 0.05, "wing_a opacity ~0.4, got {}", wing_op(&c));
    assert!((scarf_trim_end(&c) - 0.25).abs() < 0.05, "wing_a scarf trim-end ~0.25, got {}", scarf_trim_end(&c));
    let calm_mouth_y = mouth_bounds_max_y(&mut c);

    // 2. Blend halfway (mood = 0.5, wing_w = 0.5).
    c.tap_id("half_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    assert!((head_rot(&c) - 10.0).abs() < 0.5, "mood=0.5 head rotation ~10deg, got {}", head_rot(&c));
    assert!((head_y(&c) - (-4.0)).abs() < 0.25, "mood=0.5 head translate y ~-4, got {}", head_y(&c));
    assert!(
        (head_world_ty(&c) - (expected_origin_ty - 4.0)).abs() < 0.5,
        "mood=0.5 head world ty should be origin-4 ({}), got {}",
        expected_origin_ty - 4.0,
        head_world_ty(&c)
    );
    assert!((wing_rot(&c) - 20.0).abs() < 0.5, "wing_w=0.5 rotation ~20deg, got {}", wing_rot(&c));
    assert!((wing_op(&c) - 0.7).abs() < 0.05, "wing_w=0.5 opacity ~0.7, got {}", wing_op(&c));
    assert!((scarf_trim_end(&c) - 0.50).abs() < 0.05, "wing_w=0.5 scarf trim-end ~0.50, got {}", scarf_trim_end(&c));
    let half_color = mouth_color(&c);
    let half_g = (half_color >> 8) & 0xFF;
    let half_b = half_color & 0xFF;
    assert!(half_g > 100 && half_g < 160 && half_b > 100 && half_b < 160, "mouth color blended halfway: {half_color:#010x}");
    let half_mouth_y = mouth_bounds_max_y(&mut c);
    assert!(
        half_mouth_y > calm_mouth_y + 2.0,
        "mouth quadratic curve bends downward at mood=0.5 (calm={calm_mouth_y}, half={half_mouth_y})"
    );

    // 3. Full happy (mood = 1.0, wing_w = 1.0).
    c.tap_id("happy_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    assert!((head_rot(&c) - 20.0).abs() < 0.5, "mood=1.0 head rotation ~20deg, got {}", head_rot(&c));
    assert!((head_y(&c) - (-8.0)).abs() < 0.25, "mood=1.0 head translate y ~-8, got {}", head_y(&c));
    assert_eq!(mouth_color(&c), 0xFF00_FF00, "happy mouth stroke color is green");
    assert!((wing_rot(&c) - 40.0).abs() < 0.5, "wing_w=1.0 rotation ~40deg, got {}", wing_rot(&c));
    assert!((wing_op(&c) - 1.0).abs() < 0.05, "wing_w=1.0 opacity ~1.0, got {}", wing_op(&c));
    assert!((scarf_trim_end(&c) - 0.75).abs() < 0.05, "wing_w=1.0 scarf trim-end ~0.75, got {}", scarf_trim_end(&c));
    let happy_mouth_y = mouth_bounds_max_y(&mut c);
    assert!(
        happy_mouth_y > half_mouth_y + 2.0,
        "mouth curve bends further downward at mood=1.0 (calm={calm_mouth_y}, half={half_mouth_y}, happy={happy_mouth_y})"
    );
    let mouth_stream_happy = common::draw_stream(&mut c.player);
    assert!(mouth_stream_happy.contains("drawPath"), "rendered live vector drawPath commands");

    // 4. Fire `trigger boop`: additive layer adds rotation (-15deg) and translate
    //    y (-6) ON TOP of base (20deg, -8) WITHOUT double-adding transform-origin (50, 35)!
    c.tap_id("boop_btn");
    c.step_dt(FRAME);
    assert!(
        (head_rot(&c) - 5.0).abs() < 0.5,
        "additive boop (-15deg) + happy (20deg) = ~5deg, got {}",
        head_rot(&c)
    );
    assert!(
        (head_y(&c) - (-14.0)).abs() < 0.25,
        "additive boop (-6) + happy (-8) = ~-14, got {}",
        head_y(&c)
    );
    assert!(
        (head_world_ty(&c) - (expected_origin_ty - 14.0)).abs() < 0.5,
        "world ty must be origin-14 ({}) with zero origin double-addition, got {}",
        expected_origin_ty - 14.0,
        head_world_ty(&c)
    );

    // 5. After boop's 200ms duration completes, additive layer returns to `rest`
    //    and `head` returns cleanly to base `happy` pose (20deg, -8).
    for _ in 0..20 {
        c.step_dt(FRAME);
    }
    assert!(
        (head_rot(&c) - 20.0).abs() < 0.5,
        "after boop finishes, head returns to happy ~20deg, got {}",
        head_rot(&c)
    );
    assert!(
        (head_y(&c) - (-8.0)).abs() < 0.25,
        "after boop finishes, head returns to happy y ~-8, got {}",
        head_y(&c)
    );
}

/// Real end-to-end runtime test: an ancestor `<column -primer-exit-animation=...>`
/// targeting inner `<g id="head">` and `<path id="mouth">` inside `<svg>` animates
/// the inner SVG parts while leaving and drops/settles cleanly.
#[test]
fn outer_exit_animation_on_svg_parts_plays_and_settles() {
    let page = r##"keyframes leave_rig
  "card"
    0ms opacity=1
    200ms opacity=0
  "head"
    0ms rotate=0
    200ms rotate=40
  "mouth"
    0ms fill=#00ff00
    200ms fill=#ff0000

component Page
  state show = true

  action hide
    show = false

  view
    column gap=8
      button id="hide_btn" press=hide
        text "Hide" font-size=14
      if show
        column id="card" -primer-exit-animation="leave_rig"
          svg viewBox="0 0 100 100" width=100 height=100
            g id="head" transform-origin="50 50"
              circle cx=50 cy=50 r=20 fill=#fbbf24
              path id="mouth" d="M 40 55 L 60 55 L 50 65 Z" fill=#00ff00
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    assert!(!plan.tables().exit_animations.is_empty(), "exit animation emitted for outer column + inner SVG parts");
    let mut c = Played::from_compiled(plan, names, scene);
    c.settle(10);
    let head_slot = common::find_slot_by_name(&c.player.scene, "head").expect("head node");
    assert!((c.player.scene.transforms.rotation[head_slot as usize].to_degrees() - 0.0).abs() < 0.5);

    // Hide card: advance halfway (~100ms) and verify inner `<g id="head">` rotated!
    c.tap_id("hide_btn");
    for _ in 0..6 {
        c.step_dt(FRAME);
    }
    let mid_rot = c.player.scene.transforms.rotation[head_slot as usize].to_degrees();
    assert!(mid_rot > 5.0 && mid_rot < 38.0, "inner SVG `<g id=\"head\">` rotates mid-exit, got {mid_rot}deg");

    // Finish exit: drops cleanly and settles.
    c.settle(30);
    assert!(c.last_settled && !c.last_keep_going, "outer exit animation on SVG parts settles cleanly");
}

/// Real end-to-end runtime test: an `animator` with multiple states morphing a
/// `<path id="blade">` `d` inside a `transform-box="fill-box"` `<g id="wing">`
/// updates the `KeyedOrigin` wrapper node's pivot per state and restores the
/// resting bbox pivot when transitioning back.
#[test]
fn svg_fill_box_keyed_origin_updates_across_animator_states() {
    let page = r##"keyframes short_blade
  "blade"
    0ms d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
    200ms d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
  "wing"
    0ms rotate=90
    200ms rotate=90

keyframes wide_blade
  "blade"
    0ms d="M 0 0 L 80 0 L 80 20 L 0 20 Z"
    200ms d="M 0 0 L 80 0 L 80 20 L 0 20 Z"
  "wing"
    0ms rotate=90
    200ms rotate=90

component Page
  state wide = false

  action toggle
    wide = not wide

  animator
    layer main
      entry
        to short
      state short animation="short_blade infinite"
        to wide when=wide
      state wide animation="wide_blade infinite"
        to short when=(not wide)

  view
    column gap=8
      svg id="rig" viewBox="0 0 100 100" width=100 height=100
        g id="wing" transform-box="fill-box" transform-origin="50% 50%"
          path id="blade" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#38bdf8
      button id="toggle_btn" press=toggle
        text "Toggle" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    let mut c = Played::from_compiled(plan, names, scene);
    c.step_dt(FRAME);
    c.step_dt(FRAME);

    let rig_bounds = c.layout_bounds("rig");
    let wing_slot = common::find_slot_by_name(&c.player.scene, "wing").expect("wing node");
    let wing_world_tx = |played: &Played| played.player.scene.transforms.world[wing_slot as usize].tx();

    // Resting/short_blade bbox is 0..20 => 50% pivot x = 10.
    let expected_short_tx = rig_bounds[0] + 10.0;
    assert!(
        (wing_world_tx(&c) - expected_short_tx).abs() < 0.5,
        "short_blade fill-box pivot world tx should be {expected_short_tx}, got {}",
        wing_world_tx(&c)
    );

    // Switch to wide_blade: bbox is 0..80 => 50% pivot x = 40.
    c.tap_id("toggle_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    let expected_wide_tx = rig_bounds[0] + 40.0;
    assert!(
        (wing_world_tx(&c) - expected_wide_tx).abs() < 0.5,
        "wide_blade fill-box pivot world tx should be {expected_wide_tx}, got {}",
        wing_world_tx(&c)
    );

    // Switch back to short_blade: restores resting 50% pivot x = 10.
    c.tap_id("toggle_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    assert!(
        (wing_world_tx(&c) - expected_short_tx).abs() < 0.5,
        "returning to short_blade restores fill-box pivot world tx {expected_short_tx}, got {}",
        wing_world_tx(&c)
    );
}

/// Real end-to-end runtime test: a `fill-box` `<path>` with static percentage
/// `translate="50% 0"` whose `d` is morphed in one animator state (width 20 -> 40)
/// while a sibling state keys `translate="0 0"` preserves its live percentage
/// translation (`50%` of width 40 = 20) during the morph-only state and shifts
/// cleanly to `0` in the translate state.
#[test]
fn svg_fill_box_percent_translate_follows_morph_only_animator_state() {
    let page = r##"keyframes morph_only
  "box"
    0ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"
    200ms d="M 0 0 L 40 0 L 40 20 L 0 20 Z"

keyframes move_only
  "box"
    0ms translate="0 0"
    200ms translate="0 0"

component Page
  state shifted = false

  action toggle
    shifted = not shifted

  animator
    layer main
      entry
        to morph
      state morph animation="morph_only infinite"
        to shift when=shifted
      state shift animation="move_only infinite"
        to morph when=(not shifted)

  view
    column gap=8
      svg id="rig" viewBox="0 0 100 100" width=100 height=100
        path id="box" transform-box="fill-box" transform-origin="0 0" translate="50% 0" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#38bdf8
      button id="toggle_btn" press=toggle
        text "Toggle" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    let mut c = Played::from_compiled(plan, names, scene);
    c.step_dt(FRAME);
    c.step_dt(FRAME);

    let rig_bounds = c.layout_bounds("rig");
    let box_slot = common::find_slot_by_name(&c.player.scene, "box").expect("box node");
    let box_world_tx = |played: &Played| played.player.scene.transforms.world[box_slot as usize].tx();

    // In `morph_only`, width is 40 so `translate="50% 0"` must resolve to +20 (not resting +10).
    let expected_morph_tx = rig_bounds[0] + 20.0;
    assert!(
        (box_world_tx(&c) - expected_morph_tx).abs() < 0.5,
        "morph_only state must translate 50% of morphed width 40 (+20 => {expected_morph_tx}), got {}",
        box_world_tx(&c)
    );

    // Switch to `shift`: `translate="0 0"` moves node cleanly to +0.
    c.tap_id("toggle_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    let expected_shift_tx = rig_bounds[0];
    assert!(
        (box_world_tx(&c) - expected_shift_tx).abs() < 0.5,
        "shift state must translate to 0 ({expected_shift_tx}), got {}",
        box_world_tx(&c)
    );

    // Switch back to `morph`: returns to +20.
    c.tap_id("toggle_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    assert!(
        (box_world_tx(&c) - expected_morph_tx).abs() < 0.5,
        "returning to morph state restores +20 ({expected_morph_tx}), got {}",
        box_world_tx(&c)
    );
}

/// Real end-to-end runtime test: switching from an animator state with extended
/// cubic Bézier handles back to a straight state (where resting `d` and the
/// straight state both have zero-length handles) restores the straight curve
/// without leaving stale handles behind.
#[test]
fn svg_animator_cubic_morph_restores_zero_handles_in_straight_state() {
    let page = r##"keyframes straight_state
  "lip"
    0ms d="M 20 50 C 20 50 80 50 80 50"
    200ms d="M 20 50 C 20 50 80 50 80 50"

keyframes curved_state
  "lip"
    0ms d="M 20 50 C 35 90 65 90 80 50"
    200ms d="M 20 50 C 35 90 65 90 80 50"

component Page
  state smiling = true

  action toggle
    smiling = not smiling

  animator
    layer face
      entry
        to curved
      state curved animation="curved_state infinite"
        to flat when=(not smiling)
      state flat animation="straight_state infinite"
        to curved when=smiling

  view
    column gap=8
      svg id="rig" viewBox="0 0 100 100" width=100 height=100
        path id="lip" d="M 20 50 C 20 50 80 50 80 50" fill="none" stroke=#ffffff stroke-width=3
      button id="toggle_btn" press=toggle
        text "Toggle" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    let mut c = Played::from_compiled(plan, names, scene);
    c.step_dt(FRAME);
    c.step_dt(FRAME);

    let lip_slot = common::find_slot_by_name(&c.player.scene, "lip").expect("lip node");
    let mut lip_shape_id = None;
    let mut stack = vec![lip_slot];
    while let Some(cur) = stack.pop() {
        let node = nux::engine::NodeIdx(cur);
        if c.player.scene.tree.kind(node) == nux::engine::NodeKind::Shape {
            lip_shape_id = Some(nux::engine::ShapeId(c.player.scene.tree.payload(node)));
            break;
        }
        stack.extend(c.player.scene.node_children(cur));
    }
    let lip_shape_id = lip_shape_id.expect("lip shape");
    let lip_max_y = |played: &mut Played| {
        let _ = common::draw_stream(&mut played.player);
        played.player.scene.shapes.shape(lip_shape_id).expect("lip shape").bounds.max_y
    };

    // In `curved` state, cubic handles bend the lip down toward y=80.
    let curved_y = lip_max_y(&mut c);
    assert!(curved_y > 65.0, "curved state must extend cubic handles downward, got max_y={curved_y}");

    // Switch to `flat` state: cubic handles must collapse back to zero length (max_y ~ 50).
    c.tap_id("toggle_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    let flat_y = lip_max_y(&mut c);
    assert!(
        (flat_y - 50.0).abs() < 2.0,
        "switching to straight state must restore zero-length cubic handles (max_y ~50), got {flat_y}"
    );
}

/// Real end-to-end runtime test: an exit animation keying `d` back to resting
/// bounds on a rotated `fill-box` group whose pivot was shifted by an animator
/// emits resting origin tracks so the exiting shape restores the resting pivot.
#[test]
fn svg_exit_morph_restores_fill_box_origin_after_shifted_animator() {
    let page = r##"keyframes wide_blade
  0ms d="M 0 0 L 80 0 L 80 20 L 0 20 Z"
  200ms d="M 0 0 L 80 0 L 80 20 L 0 20 Z"

keyframes exit_rest
  "card"
    0ms opacity=1
    200ms opacity=0
  "blade"
    0ms d="M 0 0 L 20 0 L 20 20 L 0 20 Z"
    200ms d="M 0 0 L 20 0 L 20 20 L 0 20 Z"

component Page
  state show = true

  action hide
    show = false

  view
    column gap=8
      button id="hide_btn" press=hide
        text "Hide" font-size=14
      if show
        column id="card" -primer-exit-animation="exit_rest"
          svg id="rig" viewBox="0 0 100 100" width=100 height=100
            g id="wing" transform-box="fill-box" transform-origin="50% 50%" rotate=90
              rect x=0 y=0 width=10 height=10 fill=#ffffff
              path id="blade" d="M 0 0 L 20 0 L 20 20 L 0 20 Z" fill=#38bdf8 animation="wide_blade infinite"
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    let mut c = Played::from_compiled(plan, names, scene);
    c.step_dt(FRAME);
    c.step_dt(FRAME);

    let rig_bounds = c.layout_bounds("rig");
    let wing_slot = common::find_slot_by_name(&c.player.scene, "wing").expect("wing node");
    let wing_world_tx = |played: &Played| played.player.scene.transforms.world[wing_slot as usize].tx();

    // While shown, `wide_state` puts fill-box 50% pivot at x = 40.
    let expected_wide_tx = rig_bounds[0] + 40.0;
    assert!(
        (wing_world_tx(&c) - expected_wide_tx).abs() < 0.5,
        "wide_state shifts pivot to {expected_wide_tx}, got {}",
        wing_world_tx(&c)
    );

    // Trigger exit: `exit_rest` morphs `blade` back to 0..20 and restores pivot to x = 10.
    c.tap_id("hide_btn");
    c.step_dt(FRAME);
    c.step_dt(FRAME);
    let expected_rest_tx = rig_bounds[0] + 10.0;
    assert!(
        (wing_world_tx(&c) - expected_rest_tx).abs() < 0.5,
        "exit animation restoring resting d must also restore resting fill-box pivot {expected_rest_tx}, got {}",
        wing_world_tx(&c)
    );
    c.settle(30);
    assert!(c.last_settled && !c.last_keep_going, "exit animation settles cleanly");
}

/// Elements whose only scale or rotate comes from `-primer-enter-animation=`
/// must still emit `ComponentOriginBase(0.5, 0.5)` so `nux-engine` pivots
/// around the laid-out center across frame 0, mid-animation, and completion
/// rather than scaling/rotating diagonally out of the top-left corner.
#[test]
fn enter_animation_scale_and_rotate_stay_centered_from_frame_zero() {
    let page = r##"keyframes pop
  0% scale=0.2 opacity=0
  100% scale=1 opacity=1

keyframes spin_in
  0% rotate="-45deg" opacity=0
  100% rotate="0deg" opacity=1

component Page
  state shown = false

  action reveal
    shown = true

  view
    column width="100%" height="100%" align-items="center" gap=16 padding-top=60
      column id="col_pop" width="100%" align-items="center" justify-content="center" gap=8 -primer-enter-animation="pop 350ms ease-out"
        text "Card" font-size=16
      column id="spring_pop" width=200 height=60 align-items="center" justify-content="center" background-color=#38bdf8 -primer-enter-animation="pop 500ms -primer-spring(0.23)"
        text "Spring" font-size=16
      box id="delayed_pop" width=120 height=44 background-color=#a855f7 -primer-enter-animation="pop 350ms 100ms ease-out"
      text "Hello" id="txt_pop" font-size=28 -primer-enter-animation="pop 350ms ease-out"
      image "" id="img_pop" width=120 height=80 -primer-enter-animation="pop 350ms ease-out"
      button id="btn_pop" width=160 height=48 align-items="center" justify-content="center" press=reveal -primer-enter-animation="pop 350ms ease-out"
        text "Reveal" font-size=14
      box id="rot_in" width=100 height=60 background-color=#f97316 -primer-enter-animation="spin_in 350ms ease-out"
      if shown
        column id="dyn_pop" width=180 height=70 align-items="center" justify-content="center" background-color=#22c55e -primer-enter-animation="pop 350ms ease-out"
          text "Dynamic" font-size=14
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    // Start at mount_only to check frame 0 immediately after driver mount + settle.
    let mut c = Played::mounted(plan, names, scene);

    let center_of = |played: &Played, id: &str| -> (f32, f32) {
        let [x, y, w, h] = played.layout_bounds(id);
        (x + w * 0.5, y + h * 0.5)
    };
    let origin_of = |played: &Played, id: &str| -> (f32, f32) {
        let slot = played.find_layout(id) as usize;
        (played.player.scene.transforms.origin_x[slot], played.player.scene.transforms.origin_y[slot])
    };
    let layout_center_of = |played: &Played, id: &str| -> (f32, f32) {
        let slot = played.find_layout(id);
        let [_, _, lw, lh] = common::layout_rect(&played.player.scene, slot).expect("layout rect");
        // Compute unscaled layout top-left in world space by accumulating layout_x/layout_y up the tree.
        let mut wx = 0.0f32;
        let mut wy = 0.0f32;
        let mut cur = nux::engine::NodeIdx(slot);
        while cur.is_some() {
            let i = cur.as_usize();
            wx += played.player.scene.transforms.layout_x[i];
            wy += played.player.scene.transforms.layout_y[i];
            cur = played.player.scene.tree.parent(cur);
        }
        (wx + lw * 0.5, wy + lh * 0.5)
    };

    let initial_ids = ["col_pop", "spring_pop", "delayed_pop", "txt_pop", "img_pop", "btn_pop", "rot_in"];
    for id in initial_ids {
        assert_eq!(origin_of(&c, id), (0.5, 0.5), "{id} must have center origin (0.5, 0.5)");
    }

    // Check t=0ms (mount frame), t=50ms, t=175ms, t=350ms.
    let expected: Vec<(&str, (f32, f32))> = initial_ids.iter().map(|&id| (id, layout_center_of(&c, id))).collect();
    let sample_dts = [0.0f32, 0.050, 0.125, 0.175];
    let mut elapsed_ms = 0.0f32;
    for dt in sample_dts {
        if dt > 0.0 {
            c.step_dt(dt);
            elapsed_ms += dt * 1000.0;
        }
        for &(id, (ex, ey)) in &expected {
            let (cx, cy) = center_of(&c, id);
            assert!(
                (cx - ex).abs() < 0.5 && (cy - ey).abs() < 0.5,
                "{id} drifted off laid-out center at t={elapsed_ms:.0}ms: got ({cx:.2}, {cy:.2}), expected ({ex:.2}, {ey:.2}), scale_x={:.3}",
                c.scale_x(id)
            );
        }
    }

    // Now mount a dynamic `if` branch with `-primer-enter-animation="pop 350ms ease-out"` and verify frame 0..350ms.
    c.tap_id("btn_pop");
    assert_eq!(origin_of(&c, "dyn_pop"), (0.5, 0.5), "dynamic if-mounted element must have center origin (0.5, 0.5)");
    let (dex, dey) = layout_center_of(&c, "dyn_pop");
    let mut dyn_ms = 0.0f32;
    for dt in [0.0f32, 0.050, 0.125, 0.175] {
        if dt > 0.0 {
            c.step_dt(dt);
            dyn_ms += dt * 1000.0;
        }
        let (cx, cy) = center_of(&c, "dyn_pop");
        assert!(
            (cx - dex).abs() < 0.5 && (cy - dey).abs() < 0.5,
            "dyn_pop drifted off laid-out center at t={dyn_ms:.0}ms: got ({cx:.2}, {cy:.2}), expected ({dex:.2}, {dey:.2}), scale_x={:.3}",
            c.scale_x("dyn_pop")
        );
    }
}

/// Regression check modeled on `her-75` Splash (`text "75" ... animation="shrink 540ms ease-out"`):
/// a centered `text` scaling from 4.8x -> 0.92x -> 1.0x must stay locked to its laid-out
/// center from frame 0 (`mount_only`) through mid-animation and settle.
#[test]
fn centered_text_shrink_animation_stays_centered_from_frame_zero() {
    let page = r##"keyframes shrink
  0% scale=4.8 opacity=1
  65% scale=0.92 opacity=1
  100% scale=1 opacity=1

component Page
  view
    column width="100%" height="100%" align-items="center" justify-content="center"
      text "75" id="brand" font-size=39 line-height=50 text-align="center" animation="shrink 540ms ease-out"
"##;
    let files = [("main.pr", ROOT), ("page.pr", page)];
    let (plan, names, scene) = compile_command(&files);
    let mut c = Played::mounted(plan, names, scene);

    let slot = c.find_layout("brand") as usize;
    assert_eq!(
        (c.player.scene.transforms.origin_x[slot], c.player.scene.transforms.origin_y[slot]),
        (0.5, 0.5),
        "brand text must have center origin (0.5, 0.5)"
    );
    let [_, _, lw, lh] = common::layout_rect(&c.player.scene, slot as u32).expect("layout rect");
    let expected_cx = c.player.scene.transforms.layout_x[slot] + lw * 0.5;
    let expected_cy = c.player.scene.transforms.layout_y[slot] + lh * 0.5;
    assert!((expected_cx - 195.0).abs() < 1.0 && (expected_cy - 422.0).abs() < 1.0, "expected centered in 390x844, got ({expected_cx}, {expected_cy})");

    let mut elapsed_ms = 0.0f32;
    for dt in [0.0f32, 0.050, 0.125, 0.175, 0.190] {
        if dt > 0.0 {
            c.step_dt(dt);
            elapsed_ms += dt * 1000.0;
        }
        let [x, y, w, h] = c.layout_bounds("brand");
        let (cx, cy) = (x + w * 0.5, y + h * 0.5);
        assert!(
            (cx - expected_cx).abs() < 0.5 && (cy - expected_cy).abs() < 0.5,
            "brand drifted at t={elapsed_ms:.0}ms: got ({cx:.2}, {cy:.2}), expected ({expected_cx:.2}, {expected_cy:.2}), scale_x={:.3}",
            c.scale_x("brand")
        );
    }
}
