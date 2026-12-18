//! Headless real-engine parity tests for lifting `SceneFileGate::PressedRun`
//! (UNIV-8235 / UNIV-7604):
//!
//! 1. A paragraph holding pressed runs beside unpressed runs inside a created
//!    `if` arm (`ArmRoute::Created`) routes taps on each pressed run through
//!    `TextValueRun.pressable` (`PressTarget::Created`),
//!    ignores taps on sibling unpressed runs, and drops and rebuilds cleanly
//!    across arm toggles without emitting any `StateMachineBase` or
//!    `StateMachineListenerBase`.
//! 2. A pressed run inside a placed component use (`ArmRoute::Created`, zero
//!    artboard of its own) dispatches through `PressTarget::Created`, reports
//!    first as the innermost pressable before bubbling to an enclosing
//!    pressable `button` (while its unpressed sibling run fires only the
//!    `button`), and respects ancestor `disabled=` and `visibility="hidden"`.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ArmRoute, ComponentId, On, Plan, RegionId, RowId, SceneNames, Value};
use nux_scene_driver::{
    Operation, PressReport, PressTarget, surface_operations, surface_press_heard,
};
use primer_plan::SceneAsset;
use nux::Mat2D;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EnginePointerEvent, EnginePressKind,
    EngineStepInput, EngineWriter, ObjectRef,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "pressed-run", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const FRAME: f32 = 1.0 / 60.0;

const MAIN: &str = "\
use Page from \"page\"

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
";

struct MachineState {
    plan: Plan,
    names: SceneNames,
    record: Option<Record>,
    view: View,
    pending: Vec<Operation>,
    drops: usize,
    press_targets: Vec<PressTarget>,
}

impl MachineState {
    fn start(plan: Plan, names: SceneNames) -> Self {
        let t = plan.tables();
        let entry = t
            .entries
            .iter()
            .position(|row| matches!(row.on, On::Event(name) if t.string(name) == Some("opened")))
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
        let mut state = Self {
            plan,
            names,
            record: Some(begun.record),
            view: View { environment: Environment::default(), ..View::default() },
            pending: Vec::new(),
            drops: 0,
            press_targets: Vec::new(),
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
        self.record = Some(result.record);
        self.view = result.view;
        for effect in &result.effects {
            if let Effect::Scene { writes, .. } = effect {
                for write in writes {
                    if matches!(write, nux_machine::Write::Drop { .. }) {
                        self.drops += 1;
                    }
                }
                self.pending.extend(surface_operations(writes).expect("surface operations"));
            }
        }
    }

    fn top(&self) -> (Instance, ComponentId) {
        let stacked = self.record.as_ref().expect("record").stack();
        let top = stacked.last().expect("presented component");
        let comp = match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        };
        (top.instance, comp)
    }

    fn tap_button_handler(&mut self, id: &str) {
        let (instance, comp) = self.top();
        let object = self.names.object(comp, id).unwrap_or_else(|| panic!("no button {id:?}"));
        let t = self.plan.tables();
        let handler_idx = t
            .handlers
            .iter()
            .position(|row| {
                row.component == comp && row.object == object && t.string(row.event) == Some("tap")
            })
            .unwrap_or_else(|| panic!("no tap handler for {id:?}"));
        let handler = primer_plan::HandlerId(u32::try_from(handler_idx).unwrap());
        self.deliver(EventKind::Scene {
            instance,
            path: vec![],
            heard: nux_machine::Heard::Handler(handler),
            values: vec![],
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
    factory: PersistentFactory<RecordingFactory>,
    _file: EngineFile,
    player: EnginePlayer,
    state: Rc<RefCell<MachineState>>,
}

impl Played {
    fn open(plan: Plan, names: SceneNames, scene: Scene) -> Self {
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
        let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
        player.set_driver(Some(Box::new(Driver { state: state.clone() })));
        let mut played = Self { factory, _file: file, player, state };
        played.settle();
        played
    }

    fn settle(&mut self) {
        for _ in 0..4 {
            self.step(FRAME, Vec::new());
        }
    }

    fn step(&mut self, elapsed_seconds: f32, pointers: Vec<EnginePointerEvent>) -> usize {
        let output = self
            .player
            .step(&EngineStepInput {
                dt: elapsed_seconds,
                pointer_events: pointers,
                ..EngineStepInput::default()
            })
            .expect("player step");
        let mut delivered = 0usize;
        for press in &output.presses {
            if press.kind != EnginePressKind::Tap {
                continue;
            }
            let Some(object) = press.object else { continue };
            let target = match object {
                ObjectRef::Loaded(local_id) => PressTarget::Loaded(local_id),
                ObjectRef::Id(id) => PressTarget::Created(id),
            };
            let mut machine = self.state.borrow_mut();
            machine.press_targets.push(target);
            let (instance, comp) = machine.top();
            let report = PressReport { target, path: &[] };
            if let Ok(kind) = surface_press_heard(&machine.plan, &machine.view, comp, instance, &report)
            {
                machine.deliver(kind);
                delivered += 1;
            }
        }
        if delivered > 0 {
            self.player.step(&EngineStepInput::default()).expect("settle after press");
        }
        delivered
    }

    fn tap_at(&mut self, x: f32, y: f32) -> usize {
        let delivered = self.step(
            FRAME,
            vec![EnginePointerEvent::Down { x, y, pointer_id: 0 }, EnginePointerEvent::Up { x, y, pointer_id: 0 }],
        );
        self.settle();
        delivered
    }

    fn toggle_button(&mut self, id: &str) {
        self.state.borrow_mut().tap_button_handler(id);
        self.settle();
    }

    fn drops(&self) -> usize {
        self.state.borrow().drops
    }

    fn press_targets(&self) -> Vec<PressTarget> {
        self.state.borrow().press_targets.clone()
    }

    fn read_aloud(&self) -> Vec<String> {
        let nodes = self.player.semantic_snapshot();
        let mut labels: Vec<String> = nodes
            .into_iter()
            .filter_map(|node| {
                let label = node.label.trim().to_owned();
                (!label.is_empty()).then_some(label)
            })
            .collect();
        labels.sort();
        labels
    }

    /// Center of the union bounding box of all drawn paths matching `color`.
    fn color_center(&mut self, target_color: u32) -> [f32; 2] {
        let stream = common::draw_stream_with_factory(&mut self.player, &mut self.factory);
        let mut frames: Vec<[f32; 6]> = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
        let mut min_x = f32::INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        for line in stream.lines() {
            if line == "save" {
                let top = *frames.last().expect("frame");
                frames.push(top);
            } else if line == "restore" {
                frames.pop();
            } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
                let n = numbers(matrix);
                let top = frames.last_mut().expect("frame");
                let a = Mat2D::new(top[0], top[1], top[2], top[3], top[4], top[5]);
                let b = Mat2D::new(n[0], n[1], n[2], n[3], n[4], n[5]);
                let m = a * b;
                *top = [m.xx(), m.xy(), m.yx(), m.yy(), m.tx(), m.ty()];
            } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
                let (path, paint) = drawn.split_once(" paint=").expect("paint");
                let color = paint
                    .split("color=0x")
                    .nth(1)
                    .and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok())
                    .expect("solid color");
                if color != target_color {
                    continue;
                }
                let top = *frames.last().expect("frame");
                let m = Mat2D::new(top[0], top[1], top[2], top[3], top[4], top[5]);
                let points = path
                    .split("points=[")
                    .nth(1)
                    .and_then(|rest| rest.split(']').next())
                    .expect("path points");
                let coords = numbers(points);
                for pair in coords.chunks_exact(2) {
                    let x = m.xx() * pair[0] + m.yx() * pair[1] + m.tx();
                    let y = m.xy() * pair[0] + m.yy() * pair[1] + m.ty();
                    min_x = min_x.min(x);
                    min_y = min_y.min(y);
                    max_x = max_x.max(x);
                    max_y = max_y.max(y);
                }
            }
        }
        assert!(
            min_x.is_finite() && max_x > min_x && max_y > min_y,
            "no painted glyphs found for color 0x{target_color:08x}"
        );
        [(min_x + max_x) * 0.5, (min_y + max_y) * 0.5]
    }
}

fn numbers(text: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        let c = bytes[i];
        if c.is_ascii_digit()
            || ((c == b'-' || c == b'+') && i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit())
        {
            let start = i;
            i += 1;
            while i < bytes.len()
                && (bytes[i].is_ascii_digit() || matches!(bytes[i], b'.' | b'e' | b'E' | b'-' | b'+'))
            {
                if matches!(bytes[i], b'-' | b'+') && !matches!(bytes[i - 1], b'e' | b'E') {
                    break;
                }
                i += 1;
            }
            if let Ok(value) = text[start..i].parse::<f32>() {
                out.push(value);
            }
        } else {
            i += 1;
        }
    }
    out
}

fn find_comp(plan: &Plan, name: &str) -> ComponentId {
    let t = plan.tables();
    (0..t.components.len())
        .map(|at| ComponentId(u32::try_from(at).unwrap()))
        .find(|one| t.string(t.components[one.index()].name) == Some(name))
        .unwrap_or_else(|| panic!("missing component {name}"))
}

#[test]
fn pressed_run_in_created_if_arm_taps_and_rebuilds_with_file_parity() {
    const PLAIN_COLOR: u32 = 0xff22_4466;
    const TERMS_COLOR: u32 = 0xffcc_0000;
    const PRIVACY_COLOR: u32 = 0xff00_8800;

    let page = r##"component Page
  state shown = true
  state terms_taps = 0
  state privacy_taps = 0
  derive summary = `terms=${terms_taps} privacy=${privacy_taps}`

  action toggle
    shown = not shown

  action open_terms
    terms_taps = terms_taps + 1

  action open_privacy
    privacy_taps = privacy_taps + 1

  view
    column gap=12 padding=16 width=360
      text summary font-size=16 id="summary"
      button press=toggle height=32 id="toggle"
        text "Toggle" font-size=14
      if shown
        text font-size=22 id="legal"
          text "Read " color=#224466
          text "Terms" color=#cc0000 press=open_terms id="terms"
          text " and " color=#556677
          text "Privacy" color=#008800 press=open_privacy id="privacy"
"##;
    let files = [("main.pr", MAIN), ("page.pr", page)];
    let (created_plan, created_names, created_scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("{}", r.text(&files)));

    // Verify created route emits zero .riv bytes and no artboards.
    let ct = created_plan.tables();
    let page_id = find_comp(&created_plan, "Page");
    let region_start = ct.components[page_id.index()].regions.start;
    assert_eq!(
        ct.arms_of(RegionId(region_start)).unwrap()[0].route,
        ArmRoute::Created,
        "pressed-run paragraph arm takes ArmRoute::Created"
    );
    assert!(created_scene.file.is_empty(), "Stage 8a created route emits zero .riv bytes");
    assert!(created_scene.addresses.components().is_empty(), "no scene-file artboards on created route");

    let mut created = Played::open(created_plan, created_names, created_scene);

    assert!(created.read_aloud().iter().any(|s| s == "terms=0 privacy=0"));

    // Locate each run's painted glyphs.
    let plain_pt = created.color_center(PLAIN_COLOR);
    let terms_pt = created.color_center(TERMS_COLOR);
    let privacy_pt = created.color_center(PRIVACY_COLOR);

    // 1. Tapping the non-pressed sibling run ("Read ") fires nothing.
    assert_eq!(created.tap_at(plain_pt[0], plain_pt[1]), 0, "unpressed sibling run fires nothing");
    assert!(created.press_targets().is_empty(), "no press reported for unpressed run");
    assert!(created.read_aloud().iter().any(|s| s == "terms=0 privacy=0"));

    // 2. Tapping "Terms" fires open_terms through PressTarget::Created.
    assert_eq!(created.tap_at(terms_pt[0], terms_pt[1]), 1, "created pressed run dispatches tap");
    assert!(matches!(created.press_targets().last(), Some(PressTarget::Created(_))));
    assert!(created.read_aloud().iter().any(|s| s == "terms=1 privacy=0"));

    // 3. Tapping "Privacy" fires open_privacy independently.
    assert_eq!(created.tap_at(privacy_pt[0], privacy_pt[1]), 1, "second pressed run dispatches tap");
    assert!(created.read_aloud().iter().any(|s| s == "terms=1 privacy=1"));

    // 4. Hiding the arm drops the created paragraph; tapping the old coordinates fires nothing.
    created.toggle_button("toggle");
    assert!(created.drops() >= 1, "hiding arm dropped created paragraph");
    assert_eq!(created.tap_at(terms_pt[0], terms_pt[1]), 0, "dropped run takes no press");
    assert!(created.read_aloud().iter().any(|s| s == "terms=1 privacy=1"));

    // 5. Re-showing the arm rebuilds the paragraph with fresh ids; tapping "Terms" works again.
    created.toggle_button("toggle");
    let rebuilt_terms = created.color_center(TERMS_COLOR);
    assert_eq!(created.tap_at(rebuilt_terms[0], rebuilt_terms[1]), 1, "rebuilt pressed run fires again");
    assert!(created.read_aloud().iter().any(|s| s == "terms=2 privacy=1"));
}

#[test]
fn pressed_run_in_placed_use_and_nested_button_respects_priority_disabled_and_hidden() {
    const PLACED_PLAIN: u32 = 0xff22_4466;
    const PLACED_TERMS: u32 = 0xffcc_0000;
    const CARD_PLAIN: u32 = 0xff33_5577;
    const CARD_LINK: u32 = 0xffaa_00aa;
    const SECRET_LINK: u32 = 0xffbb_6600;

    let legal_card = r##"component LegalCard
  props
    on_terms: action

  view
    column padding=8
      text font-size=20
        text "See " color=#224466
        text "Terms" color=#cc0000 press=on_terms id="placed_terms"
"##;

    let page = r##"use LegalCard from "legal"

component Page
  state terms = 0
  state card = 0
  state link = 0
  state hidden_hits = 0
  state locked = false
  derive summary = `t=${terms} c=${card} l=${link} h=${hidden_hits}`

  action hit_terms
    terms = terms + 1

  action hit_card
    card = card + 1

  action hit_link
    link = link + 1

  action hit_hidden
    hidden_hits = hidden_hits + 1

  action flip_lock
    locked = not locked

  view
    column gap=12 padding=16 width=360
      text summary font-size=16 id="summary"
      button press=flip_lock height=32 id="lock"
        text "Lock" font-size=14
      LegalCard(on_terms=hit_terms)
      button press=hit_card disabled=locked padding=10 background-color=#e2e8f0 id="card_btn"
        text font-size=20
          text "Card " color=#335577
          text "Link" color=#aa00aa press=hit_link id="card_link"
      stack width=160 height=36
        box width=160 height=36 background-color=#bb6600
        column visibility="hidden" width=160 height=36
          text font-size=20
            text "HiddenLink" press=hit_hidden id="hidden_link"
"##;
    let files = [("main.pr", MAIN), ("page.pr", page), ("legal.pr", legal_card)];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));

    let _page_id = find_comp(&plan, "Page");
    let _legal_id = find_comp(&plan, "LegalCard");
    assert!(scene.file.is_empty(), "Stage 8a placed LegalCard with pressed run emits zero .riv bytes");
    assert!(scene.addresses.components().is_empty(), "no scene-file hosts or artboards emitted");

    let mut played = Played::open(plan, names, scene);
    assert!(played.read_aloud().iter().any(|s| s == "t=0 c=0 l=0 h=0"));

    // 1. Placed LegalCard: non-pressed sibling does nothing, pressed run fires hit_terms.
    let placed_plain = played.color_center(PLACED_PLAIN);
    let placed_terms = played.color_center(PLACED_TERMS);
    assert_eq!(played.tap_at(placed_plain[0], placed_plain[1]), 0);
    assert!(played.read_aloud().iter().any(|s| s == "t=0 c=0 l=0 h=0"));
    assert_eq!(played.tap_at(placed_terms[0], placed_terms[1]), 1);
    assert!(matches!(played.press_targets().last(), Some(PressTarget::Created(_))));
    assert!(played.read_aloud().iter().any(|s| s == "t=1 c=0 l=0 h=0"));

    // 2. Pressed run inside a pressable button: per CSS_LAYOUT 4.8 bubbling,
    //    tapping the pressed run reports the run first (innermost pressable)
    //    then bubbles to the enclosing button; tapping the unpressed sibling
    //    run fires only the enclosing button.
    let card_link = played.color_center(CARD_LINK);
    let card_plain = played.color_center(CARD_PLAIN);
    let targets_before = played.press_targets().len();
    assert_eq!(played.tap_at(card_link[0], card_link[1]), 2);
    let fired = &played.press_targets()[targets_before..];
    assert_eq!(fired.len(), 2, "innermost run then enclosing button both report: {fired:?}");
    assert!(matches!(fired[0], PressTarget::Created(_)), "run reports as Created");
    assert!(matches!(fired[1], PressTarget::Created(_)), "button reports as Created");
    assert_ne!(fired[0], fired[1], "run reports its own created id distinct from the button");
    assert!(played.read_aloud().iter().any(|s| s == "t=1 c=1 l=1 h=0"));
    assert_eq!(played.tap_at(card_plain[0], card_plain[1]), 1);
    assert!(played.read_aloud().iter().any(|s| s == "t=1 c=2 l=1 h=0"));

    // 3. Disabling the enclosing button suppresses presses on both the button and the inner run.
    played.toggle_button("lock");
    assert_eq!(played.tap_at(card_link[0], card_link[1]), 0, "disabled ancestor blocks pressed run");
    assert!(played.read_aloud().iter().any(|s| s == "t=1 c=2 l=1 h=0"));
    played.toggle_button("lock");
    assert_eq!(played.tap_at(card_link[0], card_link[1]), 2, "re-enabled ancestor allows pressed run");
    assert!(played.read_aloud().iter().any(|s| s == "t=1 c=3 l=2 h=0"));

    // 4. Static `visibility="hidden"` ancestor suppresses presses on its pressed run.
    let hidden_pt = played.color_center(SECRET_LINK);
    assert_eq!(played.tap_at(hidden_pt[0], hidden_pt[1]), 0, "visibility=hidden ancestor blocks pressed run");
    assert!(played.read_aloud().iter().any(|s| s == "t=1 c=3 l=2 h=0"));
}
