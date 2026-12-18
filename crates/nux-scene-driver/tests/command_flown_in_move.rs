//! Headless real-engine tests for lifting `SceneFileGate::FlownInMove`
//! (Stage 8 / UNIV-7604) on `nux-engine`:
//!
//! 1. Wholly command-made `move` screens (`Plans` -> `Checkout` with a placed
//!    `Progress id="progress"` component use, a rounded-to-square `box id="card"`,
//!    and a scaled `text id="title"`) emit `LayoutCssStyle.flightKey` by command
//!    with zero `.riv` scene bytes and zero hosts.
//! 2. A placed component `use` with a flown `id=` (`Badge id="hero"`) receives
//!    `LayoutCssStyle.flightKey` through `site_constants` with zero host
//!    artboard and flies into a target `box id="hero"` forward and back.
//! 3. A component that carries its own screen-level `flightKey`s (`Card`, also a
//!    `move` route) keeps its flight keys isolated when embedded inside another
//!    screen (`Home`) while a wholly-made `Detail` route flies `Home`'s `hero`.
//! 4. A rounded placed component (`Badge border-radius=16`) eases corners
//!    smoothly `16 -> 8` forward and `8 -> 16` reverse during native in-place
//!    surface flights without snapping to zero.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, Held, Known, KnownFact, KnownItem, Moment, Record,
    RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ArmRoute, ComponentId, ElementAt, ObjectId, On, Plan, Value};
use nux_scene_driver::{
    Operation, Stacked, SurfaceFlightCopy, surface_begin_flights_operations,
    surface_end_flights_operations, surface_flight_boxes, surface_operations, surface_press_heard,
    surface_row_root, surface_sleep_operations, surface_step_flights_operations,
};
use primer_plan::{FlightSizeMode, SceneAsset};
use nux::engine::{
    BoxId, EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EnginePointerEvent,
    EnginePressKind, EngineStepInput, EngineWriter, NodeFlags, NodeIdx, NodeKind,
    Scene as EngineScene,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "flown-in-move", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const FRAME: f32 = 1.0 / 60.0;
const PAGE_RECT: [f32; 4] = [0.0, 0.0, 390.0, 844.0];

const HERO_ORANGE: u32 = 0xff6600;
const HERO_TEAL: u32 = 0x00cc66;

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
      text "Choose a plan" id="title" shared-element="title" font-size=20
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
      text "Checkout" id="title" shared-element="title" font-size=24
      button id="back" shared-element="back" press=back
        text "Back"

component Home
  props
    back: action

  view
    column width="100%" height="100%" padding=24 background-color="#888888"
      button press=back
        text "Back"
"##;

const PLACED_USE_TO_BOX: &str = r##"event client opened()

routes nav
  first "/first"
  second "/second"

component Start
  on opened
    begin

  action begin
    nav = push(nav, path("first"))

  action go
    nav = push(nav, path("second"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "first"
        First(next=go)  presentation="cover"
      if e.name == "second"
        Second(back=back_out)  presentation="custom"

component Badge
  view
    box background-color="#ff6600"
      text "Pro"

component First
  props
    next: action

  view
    column width="100%" height="100%" padding=24 gap=16 background-color="#f0f0f0"
      Badge id="hero" shared-element="hero" width=80 height=60
      button id="go" press=next
        text "Open"

component Second
  props
    back: action

  view
    column width="100%" height="100%" padding=24 gap=16 background-color="#222244"
      box id="hero" shared-element="hero" width=240 height=140 background-color="#00cc66"
      button id="back" shared-element="back" press=back
        text "Back"
"##;

const EMBEDDED_MOVE: &str = r##"event client opened()

routes nav
  home "/home"
  detail "/detail"
  card "/card"

component Start
  on opened
    begin

  action begin
    nav = push(nav, path("home"))

  action to_detail
    nav = push(nav, path("detail"))

  action to_card
    nav = push(nav, path("card"))

  action back_out
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(next=to_detail, alone=to_card)  presentation="cover"
      if e.name == "detail"
        Detail(back=back_out)  presentation="custom"
      if e.name == "card"
        Card  presentation="custom"

component Card
  view
    box width="100%" height="100%" background-color="#0000ff"
      box id="badge" shared-element="badge" width=40 height=40 background-color="#ff00ff"

component Home
  props
    next: action
    alone: action

  view
    column id="page" width="100%" height="100%" padding=24 gap=12 background-color="#888888"
      box id="hero" shared-element="hero" height=80 background-color="#ff0000"
      Card id="placed" width=200 height=120
      box id="badge" shared-element="badge" width=40 height=40 background-color="#ffff00"
      button id="continue" press=next
        text "Continue"
      button id="alone" press=alone
        text "Card"

component Detail
  props
    back: action

  view
    column width="100%" height="100%" padding=24 gap=12 background-color="#00ffff"
      box id="hero" shared-element="hero" height=200 background-color="#00ff00"
      button id="back" shared-element="back" press=back
        text "Back"
"##;

fn component_named(plan: &Plan, name: &str) -> ComponentId {
    common::component_by_name(plan, name)
}

#[derive(Debug, Clone)]
struct Fill {
    rgb: u32,
    bounds: [f32; 4],
    contours: Vec<(Vec<(f32, f32)>, bool)>,
}

fn numbers(line: &str) -> Vec<f32> {
    let mut out = Vec::new();
    let mut cur = String::new();
    for ch in line.chars() {
        if ch.is_ascii_digit() || ch == '.' || ch == '-' || ch == 'e' || ch == 'E' || ch == '+' {
            cur.push(ch);
        } else if !cur.is_empty() {
            if let Ok(v) = cur.parse::<f32>() {
                out.push(v);
            }
            cur.clear();
        }
    }
    if !cur.is_empty()
        && let Ok(v) = cur.parse::<f32>()
    {
        out.push(v);
    }
    out
}

fn multiplied(a: [f32; 6], b: [f32; 6]) -> [f32; 6] {
    [
        a[0] * b[0] + a[2] * b[1],
        a[1] * b[0] + a[3] * b[1],
        a[0] * b[2] + a[2] * b[3],
        a[1] * b[2] + a[3] * b[3],
        a[0] * b[4] + a[2] * b[5] + a[4],
        a[1] * b[4] + a[3] * b[5] + a[5],
    ]
}

fn mapped(matrix: [f32; 6], path: &str) -> [f32; 4] {
    let points = path
        .split("points=[")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("the path's points");
    let nums = numbers(points);
    let [a, b, c, d, x, y] = matrix;
    let (mut left, mut top, mut right, mut bottom) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
    for pair in nums.chunks_exact(2) {
        let (px, py) = (a * pair[0] + c * pair[1] + x, b * pair[0] + d * pair[1] + y);
        (left, top, right, bottom) = (left.min(px), top.min(py), right.max(px), bottom.max(py));
    }
    [left, top, right - left, bottom - top]
}

fn contours(matrix: [f32; 6], path: &str) -> Vec<(Vec<(f32, f32)>, bool)> {
    let verbs = path
        .split("verbs=[")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("the path's verbs");
    let points = path
        .split("points=[")
        .nth(1)
        .and_then(|rest| rest.split(']').next())
        .expect("the path's points");
    let nums = numbers(points);
    let [a, b, c, d, x, y] = matrix;
    let mut pts = nums
        .chunks_exact(2)
        .map(|pair| (a * pair[0] + c * pair[1] + x, b * pair[0] + d * pair[1] + y));
    let mut out: Vec<(Vec<(f32, f32)>, bool)> = Vec::new();
    let mut at = (0.0, 0.0);
    for verb in verbs.split(',').filter(|verb| !verb.is_empty()) {
        let mut next = || pts.next().expect("a point for the verb");
        match verb {
            "move" => {
                at = next();
                out.push((vec![at], false));
            }
            "line" => {
                at = next();
                out.last_mut().expect("a contour").0.push(at);
            }
            "quad" | "cubic" => {
                let controls: Vec<(f32, f32)> = if verb == "quad" {
                    vec![at, next(), next()]
                } else {
                    vec![at, next(), next(), next()]
                };
                for step in 1..=16 {
                    let t = step as f32 / 16.0;
                    let mut layer = controls.clone();
                    while layer.len() > 1 {
                        layer = layer
                            .windows(2)
                            .map(|pair| {
                                (
                                    pair[0].0 + (pair[1].0 - pair[0].0) * t,
                                    pair[0].1 + (pair[1].1 - pair[0].1) * t,
                                )
                            })
                            .collect();
                    }
                    out.last_mut().expect("a contour").0.push(layer[0]);
                }
                at = *controls.last().expect("an end");
            }
            "close" => out.last_mut().expect("a contour").1 = true,
            other => panic!("unexpected verb: {other}"),
        }
    }
    out
}

fn of_color(fills: &[Fill], rgb: u32) -> Vec<Fill> {
    fills.iter().filter(|f| f.rgb == rgb).cloned().collect()
}

fn corner(fill: &Fill) -> f32 {
    let [left, top, ..] = fill.bounds;
    let on_top = fill
        .contours
        .iter()
        .flat_map(|(pts, _)| pts.iter())
        .filter(|(_, y)| (*y - top).abs() < 0.01);
    on_top.map(|(x, _)| *x - left).fold(f32::MAX, f32::min)
}

/// Opens a zero-`.riv` empty-surface runner on `nux-engine` for command-made
/// `presentation="move"` programs, returning non-zero `flight_key`s on awake
/// (non-sleeping) elements.
struct EmptyMoveSurface {
    plan: Plan,
    record: Record,
    view: View,
    _file: EngineFile,
    player: EnginePlayer,
    pending: Rc<RefCell<Vec<Operation>>>,
    factory: PersistentFactory<RecordingFactory>,
}

struct EmptyDriver {
    pending: Rc<RefCell<Vec<Operation>>>,
}

impl EngineDriver for EmptyDriver {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        scene: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        if round.index > 0 {
            return Ok(());
        }
        let ops = std::mem::take(&mut *self.pending.borrow_mut());
        for op in ops {
            common::write_operation(scene, &op)?;
        }
        Ok(())
    }
}

impl EmptyMoveSurface {
    fn open(plan: Plan, scene: Scene) -> Self {
        assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv bytes for presentation=\"move\"");
        assert!(scene.addresses.page().is_none(), "zero-.riv move compile carries no PageAddress");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(
            PAGE_RECT[2],
            PAGE_RECT[3],
            &scene.assets,
            &mut factory,
            None,
            |asset| match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                _ => common::AssetBytes::Skip,
            },
        );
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
        let start = step(
            &plan,
            begun.record,
            View { environment: Environment::default(), shared_surface: true, ..View::default() },
            begun.event,
        );
        assert_eq!(start.record.ended(), None, "start ended: {:?}", start.record.ended());
        let mut pending_ops = Vec::new();
        for effect in &start.effects {
            if let Effect::Scene { writes, .. } = effect {
                pending_ops.extend(surface_operations(writes).expect("surface ops"));
            }
        }
        let pending = Rc::new(RefCell::new(pending_ops));
        let mut player = file.instantiate(0).expect("artboard 0");
        player.set_driver(Some(Box::new(EmptyDriver { pending: pending.clone() })));
        let mut me = Self {
            plan,
            record: start.record,
            view: start.view,
            _file: file,
            player,
            pending,
            factory,
        };
        me.step_pointers(Vec::new());
        me.step_pointers(Vec::new());
        me
    }

    fn apply_ops(&mut self, ops: Vec<Operation>) {
        self.pending.borrow_mut().extend(ops);
        self.player
            .step(&EngineStepInput::default())
            .expect("apply_ops step");
    }

    fn step_pointers(&mut self, pointers: Vec<EnginePointerEvent>) {
        let output = self
            .player
            .step(&EngineStepInput {
                dt: FRAME,
                pointer_events: pointers,
                ..EngineStepInput::default()
            })
            .expect("empty surface step");
        let mut delivered = false;
        for (kind, report) in common::round_presses(&output.presses) {
            if kind != EnginePressKind::Tap {
                continue;
            }
            let stacked = self.record.stack();
            let top = stacked.last().expect("top");
            let comp = top.component(self.plan.tables()).expect("comp");
            if let Ok(event_kind) =
                surface_press_heard(&self.plan, &self.view, comp, top.instance, &report)
            {
                let event = Event {
                    now: Moment(0),
                    side: Side::Client,
                    plan: self.plan.name(),
                    generation: self.record.generation(),
                    kind: event_kind,
                };
                let result = step(&self.plan, self.record.clone(), self.view.clone(), event);
                assert_eq!(result.record.ended(), None, "step ended: {:?}", result.record.ended());
                self.record = result.record;
                self.view = result.view;
                for effect in &result.effects {
                    if let Effect::Scene { writes, .. } = effect {
                        self.pending
                            .borrow_mut()
                            .extend(surface_operations(writes).expect("surface ops"));
                    }
                }
                delivered = true;
            }
        }
        if delivered {
            self.player
                .step(&EngineStepInput::default())
                .expect("settle step");
        }
    }

    fn tap_named(&mut self, id: &str) {
        let scene = &self.player.scene;
        let slot = (0..scene.tree.slot_count())
            .rev()
            .find(|&idx| {
                let node = NodeIdx(idx as u32);
                scene.tree.is_idx_alive(node)
                    && scene.tree.kind(node) == NodeKind::Box
                    && scene.node_name(node) == Some(id)
                    && !Self::is_sleeping(scene, node)
            })
            .unwrap_or_else(|| panic!("no awake layout named {id}"));
        let b = common::world_bounds(scene, slot as u32).expect("bounds");
        let cx = b[0] + b[2] * 0.5;
        let cy = b[1] + b[3] * 0.5;
        self.step_pointers(vec![
            EnginePointerEvent::Down { x: cx, y: cy, pointer_id: 0 },
            EnginePointerEvent::Up { x: cx, y: cy, pointer_id: 0 },
        ]);
        self.step_pointers(Vec::new());
    }

    fn is_sleeping(scene: &EngineScene, node: NodeIdx) -> bool {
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

    fn awake_flight_keys(&self) -> Vec<u32> {
        let scene = &self.player.scene;
        let mut keys: Vec<u32> = (0..scene.tree.slot_count())
            .filter_map(|idx| {
                let node = NodeIdx(idx as u32);
                if !scene.tree.is_idx_alive(node)
                    || scene.tree.kind(node) != NodeKind::Box
                    || Self::is_sleeping(scene, node)
                {
                    return None;
                }
                let key = scene.layout.flight_key(BoxId(scene.tree.payload(node)));
                (key != 0).then_some(key)
            })
            .collect();
        keys.sort_unstable();
        keys
    }

    fn fills(&mut self) -> Vec<Fill> {
        let stream = common::draw_stream_with_factory(&mut self.player, &mut self.factory);
        let mut frames: Vec<[f32; 6]> = vec![[1.0, 0.0, 0.0, 1.0, 0.0, 0.0]];
        let mut out = Vec::new();
        for line in stream.lines() {
            if line == "save" {
                let top = *frames.last().expect("frame");
                frames.push(top);
            } else if line == "restore" {
                frames.pop();
            } else if let Some(matrix) = line.strip_prefix("transform matrix=") {
                let g = numbers(matrix);
                let top = frames.last_mut().expect("frame");
                *top = multiplied(*top, [g[0], g[1], g[2], g[3], g[4], g[5]]);
            } else if let Some(drawn) = line.strip_prefix("drawPath path=") {
                let (path, paint) = drawn.split_once(" paint=").expect("paint");
                let Some(argb) = paint
                    .split("color=0x")
                    .nth(1)
                    .and_then(|rest| u32::from_str_radix(&rest[..8], 16).ok())
                else {
                    continue;
                };
                let top = *frames.last().expect("frame");
                out.push(Fill {
                    rgb: argb & 0x00ff_ffff,
                    bounds: mapped(top, path),
                    contours: contours(top, path),
                });
            }
        }
        out
    }
}

#[test]
fn command_made_move_screens_fly_card_and_placed_use_with_scene_file_parity() {
    let files = [("main.pr", MOVED_PAGES)];
    let (cmd_plan, _cmd_names, cmd_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("command route: {}", r.text(&files)));

    let (plans, checkout, progress) = (
        component_named(&cmd_plan, "Plans"),
        component_named(&cmd_plan, "Checkout"),
        component_named(&cmd_plan, "Progress"),
    );
    let t = cmd_plan.tables();
    for (label, comp) in [("Plans", plans), ("Checkout", checkout), ("Progress", progress)] {
        assert!(
            t.elements.iter().any(|row| {
                row.component == comp && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })
            }),
            "{label} must be wholly made on command route"
        );
    }
    assert!(cmd_scene.addresses.component(plans).is_none(), "Plans has no hosts or move steps");
    assert!(
        cmd_scene
            .addresses
            .component(checkout)
            .is_some_and(|c| c.hosts().is_empty() && c.timing().is_some()),
        "Checkout keeps presentation timing with zero hosts"
    );
    assert!(
        t.arms
            .iter()
            .filter(|a| matches!(a.shows, primer_plan::Shows::Component { component, .. } if component == progress))
            .all(|a| a.route == ArmRoute::Created && a.is_placed()),
        "Progress uses take ArmRoute::Created (placed)"
    );

    let mut surface = EmptyMoveSurface::open(cmd_plan, cmd_scene);
    let cmd_plans_keys = surface.awake_flight_keys();
    surface.tap_named("continue");
    let cmd_checkout_keys = surface.awake_flight_keys();

    let hash = primer_plan::property::flight_key_hash;
    let mut expected_plans = vec![hash("progress"), hash("card"), hash("title")];
    expected_plans.sort_unstable();
    let mut expected_checkout = vec![hash("progress"), hash("card"), hash("title"), hash("back")];
    expected_checkout.sort_unstable();
    assert_eq!(cmd_plans_keys, expected_plans, "command-made Plans flight keys");
    assert_eq!(cmd_checkout_keys, expected_checkout, "command-made Checkout flight keys");
}

#[test]
fn command_made_placed_use_flies_into_box_with_scene_file_parity() {
    let files = [("main.pr", PLACED_USE_TO_BOX)];
    let (cmd_plan, _cmd_names, cmd_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));

    let first = component_named(&cmd_plan, "First");
    let second = component_named(&cmd_plan, "Second");
    let badge = component_named(&cmd_plan, "Badge");
    let t = cmd_plan.tables();
    assert!(cmd_scene.addresses.component(first).is_none(), "First places Badge with zero hosts");
    assert!(
        cmd_scene
            .addresses
            .component(second)
            .is_some_and(|c| c.hosts().is_empty() && c.timing().is_some()),
        "Second keeps presentation timing"
    );
    assert!(
        t.arms
            .iter()
            .any(|a| matches!(a.shows, primer_plan::Shows::Component { component, .. } if component == badge)
                && a.route == ArmRoute::Created
                && a.is_placed()),
        "Badge arm is placed"
    );

    let hash = primer_plan::property::flight_key_hash;
    let mut surface = EmptyMoveSurface::open(cmd_plan, cmd_scene);
    assert_eq!(surface.awake_flight_keys(), vec![hash("hero")], "First carries hashed flightKey on placed Badge root via site_constants");
    surface.tap_named("go");
    let mut expected_second = vec![hash("hero"), hash("back")];
    expected_second.sort_unstable();
    assert_eq!(surface.awake_flight_keys(), expected_second, "Second carries hashed flightKeys on hero and back");
}

#[test]
fn command_made_embedded_move_component_keeps_flight_keys_isolated() {
    let files = [("main.pr", EMBEDDED_MOVE)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let home = component_named(&plan, "Home");
    let detail = component_named(&plan, "Detail");
    let card = component_named(&plan, "Card");

    for (name, comp) in [("Home", home), ("Detail", detail), ("Card", card)] {
        assert!(
            plan.tables()
                .elements
                .iter()
                .any(|row| row.component == comp && matches!(row.at, ElementAt::Instance { holder: ObjectId(0), .. })),
            "{name} is wholly command-made"
        );
    }
    assert!(scene.addresses.component(home).is_none(), "Home emits zero HostAddress rows");
    assert!(scene.addresses.component(detail).is_some_and(|c| c.hosts().is_empty() && c.timing().is_some()));
    assert!(scene.addresses.component(card).is_some_and(|c| c.hosts().is_empty() && c.timing().is_some()));

    let hash = primer_plan::property::flight_key_hash;
    let mut expected_home = vec![hash("hero"), hash("badge")];
    expected_home.sort_unstable();
    let mut expected_detail = vec![hash("hero"), hash("back")];
    expected_detail.sort_unstable();
    let mut surface = EmptyMoveSurface::open(plan.clone(), scene.clone());
    assert_eq!(
        surface.awake_flight_keys(),
        expected_home,
        "Home carries only its own keys; placed Card's internal badge flightKey is suppressed to 0"
    );
    surface.tap_named("continue");
    assert_eq!(
        surface.awake_flight_keys(),
        expected_detail,
        "command-made Detail carries hashed flightKeys on hero and back"
    );

    let mut surface_card = EmptyMoveSurface::open(plan, scene);
    surface_card.tap_named("alone");
    assert_eq!(
        surface_card.awake_flight_keys(),
        vec![hash("badge")],
        "presented Card route root keeps hashed flightKey on its magenta badge"
    );
}

#[test]
fn placed_rounded_component_use_eases_corners_without_snapping_to_zero() {
    // Regression for UNIV-8303: `Badge id="hero"` has a rounded root box
    // (`border-radius=16`) flying to a target box with `border-radius=8`.
    // The outline-radius track must ease smoothly 16 -> 8 forward and 8 -> 16
    // reverse (never snapping to 0 at takeoff on the placed component's keyed CSS root).
    let rounded_source = PLACED_USE_TO_BOX
        .replace(
            "    box background-color=\"#ff6600\"",
            "    box border-radius=16 background-color=\"#ff6600\"",
        )
        .replace(
            "      box id=\"hero\" shared-element=\"hero\" width=240 height=140 background-color=\"#00cc66\"",
            "      box id=\"hero\" shared-element=\"hero\" width=240 height=140 border-radius=8 background-color=\"#00cc66\"",
        );
    let files = [("main.pr", rounded_source.as_str())];

    let (empty_plan, _, empty_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert!(empty_scene.file.is_empty(), "Stage 8b emits zero .riv bytes for rounded placed-use move");
    let first_comp = component_named(&empty_plan, "First");
    let second_comp = component_named(&empty_plan, "Second");
    let badge = component_named(&empty_plan, "Badge");
    assert!(
        empty_scene.addresses.component(first_comp).is_none(),
        "placed Badge compile must emit zero hosts on First"
    );
    assert!(
        empty_plan
            .tables()
            .arms
            .iter()
            .any(|a| matches!(a.shows, primer_plan::Shows::Component { component, .. } if component == badge)
                && a.route == ArmRoute::Created
                && a.is_placed()),
        "Badge arm is placed on empty surface"
    );

    let hash = primer_plan::property::flight_key_hash;
    let mut surface = EmptyMoveSurface::open(empty_plan, empty_scene);
    assert_eq!(surface.awake_flight_keys(), vec![hash("hero")]);
    let [placed_orange] = &of_color(&surface.fills(), HERO_ORANGE)[..] else {
        panic!("expected single orange placed Badge fill on empty surface");
    };
    assert!(
        (corner(placed_orange) - 16.0).abs() < 0.25,
        "placed Badge root corner on empty surface must be 16: {}",
        corner(placed_orange)
    );

    surface.tap_named("go");
    let mut expected_second = vec![hash("hero"), hash("back")];
    expected_second.sort_unstable();
    assert_eq!(surface.awake_flight_keys(), expected_second);
    let [target_green] = &of_color(&surface.fills(), HERO_TEAL)[..] else {
        panic!("expected single green target hero fill on empty surface");
    };
    assert!(
        (corner(target_green) - 8.0).abs() < 0.25,
        "target hero corner on empty surface must be 8: {}",
        corner(target_green)
    );

    // Exercise native in-place surface flights (`BeginFlights` -> stepped progress -> `EndFlights`)
    // forward (16 -> 8) and reverse (8 -> 16) on `nux-engine` and assert rendered
    // orange Badge root corners ease smoothly without snapping to 0.
    let stack = surface.record.stack();
    assert_eq!(stack.len(), 2, "First and Second on stack");
    let first_inst = stack[0].instance;
    let second_inst = stack[1].instance;
    let first_iv = surface.view.of(first_inst).expect("First view").clone();
    let second_iv = surface.view.of(second_inst).expect("Second view").clone();

    let first_hero_id = surface_flight_boxes(&surface.plan, first_comp, &first_iv)
        .into_iter()
        .find(|(name, _)| name == "hero")
        .expect("First hero flight box")
        .1;
    let second_hero_id = surface_flight_boxes(&surface.plan, second_comp, &second_iv)
        .into_iter()
        .find(|(name, _)| name == "hero")
        .expect("Second hero flight box")
        .1;
    let first_root = surface_row_root(&surface.plan, first_comp, &first_iv);
    let second_root = surface_row_root(&surface.plan, second_comp, &second_iv);
    let root_opacity = (
        first_root.map_or(1.0, |(_, a)| a),
        second_root.map_or(1.0, |(_, a)| a),
    );

    // Wake First so both endpoints participate in layout during the flight.
    let wake_first = surface_sleep_operations(&surface.plan, first_comp, &first_iv, false)
        .expect("wake first");
    surface.apply_ops(wake_first);

    // Forward flight: 16 -> 8
    let fwd_copies = vec![
        SurfaceFlightCopy {
            record_id: 200_001,
            key: 1,
            size_mode: FlightSizeMode::Layout,
            element_id: first_hero_id,
            from_id: first_hero_id,
            to_id: second_hero_id,
            anchor_id: second_hero_id,
            from_row_root: first_root.map(|(r, _)| r),
            to_row_root: second_root.map(|(r, _)| r),
            fade: (1.0, 1.0),
            root_opacity,
            held_under_upper_fade: Some((0.0, 1.0)),
            corners: Some([[16.0; 4], [8.0; 4]]),
        },
        SurfaceFlightCopy {
            record_id: 200_002,
            key: 2,
            size_mode: FlightSizeMode::Layout,
            element_id: second_hero_id,
            from_id: first_hero_id,
            to_id: second_hero_id,
            anchor_id: second_hero_id,
            from_row_root: first_root.map(|(r, _)| r),
            to_row_root: second_root.map(|(r, _)| r),
            fade: (0.0, 1.0),
            root_opacity,
            held_under_upper_fade: None,
            corners: Some([[16.0; 4], [8.0; 4]]),
        },
    ];
    let begin_fwd = surface_begin_flights_operations(&fwd_copies).expect("begin forward flight");
    surface.apply_ops(begin_fwd);

    let mut fwd_fill_corners = Vec::new();
    for factor in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        let step_ops = surface_step_flights_operations(&fwd_copies, factor).expect("step forward");
        surface.apply_ops(step_ops);
        let fills = surface.fills();
        let [orange] = &of_color(&fills, HERO_ORANGE)[..] else {
            panic!("expected single orange Badge fill mid-flight at factor={factor}");
        };
        fwd_fill_corners.push(corner(orange));
    }
    let end_fwd = surface_end_flights_operations(&[200_001, 200_002]).expect("end forward");
    surface.apply_ops(end_fwd);

    assert!(
        fwd_fill_corners[0] > 12.0 && fwd_fill_corners[0] <= 16.05,
        "rendered placed Badge root corner must stay near 16 at takeoff, not snap to 0: {fwd_fill_corners:?}"
    );
    assert!(
        fwd_fill_corners.iter().any(|&r| (9.0..=15.0).contains(&r)),
        "rendered placed Badge fill must pass through intermediate corners in [9, 15] mid-flight: {fwd_fill_corners:?}"
    );
    assert!(
        (*fwd_fill_corners.last().unwrap() - 8.0).abs() < 0.5,
        "rendered placed Badge fill corner must reach target radius 8 at forward landing: {fwd_fill_corners:?}"
    );
    assert!(
        fwd_fill_corners.iter().all(|&r| (7.5..=16.5).contains(&r)),
        "every forward mid-flight rendered fill corner must stay in [8, 16]: {fwd_fill_corners:?}"
    );
    assert!(
        fwd_fill_corners.windows(2).all(|w| w[1] <= w[0] + 0.1),
        "forward rendered fill corners must ease monotonically 16 -> 8: {fwd_fill_corners:?}"
    );

    // Reverse flight: 8 -> 16
    let back_copies = vec![
        SurfaceFlightCopy {
            record_id: 200_003,
            key: 3,
            size_mode: FlightSizeMode::Layout,
            element_id: first_hero_id,
            from_id: second_hero_id,
            to_id: first_hero_id,
            anchor_id: second_hero_id,
            from_row_root: second_root.map(|(r, _)| r),
            to_row_root: first_root.map(|(r, _)| r),
            fade: (1.0, 1.0),
            root_opacity,
            held_under_upper_fade: Some((1.0, 0.0)),
            corners: Some([[8.0; 4], [16.0; 4]]),
        },
        SurfaceFlightCopy {
            record_id: 200_004,
            key: 4,
            size_mode: FlightSizeMode::Layout,
            element_id: second_hero_id,
            from_id: second_hero_id,
            to_id: first_hero_id,
            anchor_id: second_hero_id,
            from_row_root: second_root.map(|(r, _)| r),
            to_row_root: first_root.map(|(r, _)| r),
            fade: (1.0, 0.0),
            root_opacity,
            held_under_upper_fade: None,
            corners: Some([[8.0; 4], [16.0; 4]]),
        },
    ];
    let begin_back = surface_begin_flights_operations(&back_copies).expect("begin reverse flight");
    surface.apply_ops(begin_back);

    let mut back_fill_corners = Vec::new();
    for factor in [0.0f32, 0.25, 0.5, 0.75, 1.0] {
        let step_ops = surface_step_flights_operations(&back_copies, factor).expect("step reverse");
        surface.apply_ops(step_ops);
        let fills = surface.fills();
        let [orange] = &of_color(&fills, HERO_ORANGE)[..] else {
            panic!("expected single orange Badge fill mid-flight on reverse at factor={factor}");
        };
        back_fill_corners.push(corner(orange));
    }
    let end_back = surface_end_flights_operations(&[200_003, 200_004]).expect("end reverse");
    surface.apply_ops(end_back);

    assert!(
        back_fill_corners[0] >= 7.5 && back_fill_corners[0] < 12.0,
        "rendered placed Badge fill corner must start near 8 at reverse takeoff: {back_fill_corners:?}"
    );
    assert!(
        back_fill_corners.iter().any(|&r| (9.0..=15.0).contains(&r)),
        "rendered placed Badge fill must pass through intermediate corners in [9, 15] on reverse mid-flight: {back_fill_corners:?}"
    );
    assert!(
        back_fill_corners.iter().all(|&r| (7.5..=16.5).contains(&r)),
        "every reverse mid-flight rendered fill corner must stay in [8, 16]: {back_fill_corners:?}"
    );
    assert!(
        back_fill_corners.windows(2).all(|w| w[1] + 0.1 >= w[0]),
        "reverse rendered fill corners must ease monotonically 8 -> 16: {back_fill_corners:?}"
    );
    assert!(
        (*back_fill_corners.last().unwrap() - 16.0).abs() < 0.5,
        "rendered Badge root corner must return to 16 at reverse landing: {back_fill_corners:?}"
    );
}
