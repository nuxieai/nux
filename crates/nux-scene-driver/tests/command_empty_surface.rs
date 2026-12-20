//! Stage 8 end-to-end real-engine tests for the file-less empty command-built
//! surface (`EngineFile::new_empty` + host asset registration via
//! `register_font`, `register_image_sized`, `register_image_placeholder`,
//! `register_video`, UNIV-7604).
//!
//! Proves:
//! 1. A command-made Nux Experience (flex layout, platform upright + italic
//!    fonts, custom font, image, video with poster, placed child component,
//!    pressable button, conditional `if` arm) opens on `EngineFile::new_empty`
//!    with ZERO `.riv` scene bytes, registers assets through the host
//!    registration API in deterministic order, draws pixels, and handles real
//!    pointer taps and state toggles.
//! 2. Placeholder image registration reserves exact layout dimensions before
//!    bytes arrive (`drawImage` absent), then updates in-place on late byte
//!    arrival (`is_new == false`, no duplicate asset entries) and draws.
//! 3. Repeated asset re-registration and multi-instance teardown/rebuild on a
//!    single empty-surface `EngineFile` never leak assets or state.
//! 4. Invalid host asset / empty-surface inputs propagate errors cleanly
//!    without mutating the file's asset table.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Asset, AssetKind, Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ComponentId, Number, On, Plan, SceneNames, Value};
use nux_scene_driver::{
    Fields, Operation, PressReport, PressTarget, SceneTarget, Stacked, SurfaceAssetKind,
    referenced_image_assets, surface_assets, surface_drop_operations, surface_field_at,
    surface_field_heard, surface_operations, surface_press_heard,
};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EnginePointerEvent, EnginePressKind,
    EngineStepInput, EngineWriter, HbFont, ImageFit, NodeIdx, ObjectRef, PlayerError,
    VideoAssetEntry,
};
use nux_render_api::{Factory, PersistentFactory, RecordingFactory};

const HEADER: Header<'static> =
    Header { app: "app", experience: "stage8-empty-surface", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const BRAND_FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-flex-awake.ttf");
const FRAME: f32 = 1.0 / 60.0;
const WIDTH: f32 = 390.0;
const HEIGHT: f32 = 844.0;

const HERO_ASSET: Asset<'static> =
    Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 200, height: 100 }, bytes: 128 };
const VIDEO_ASSET: Asset<'static> =
    Asset { path: "assets/intro.mp4", kind: AssetKind::Video { width: 160, height: 90 }, bytes: 256 };
const BRAND_FONT_ASSET: Asset<'static> =
    Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 1024 };

const MAIN_NUX: &str = "\
use Page from \"page\"

routes nav
  home \"/\"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path(\"home\"))
  view
    for e in stack(nav) key=e.id
      Page
";

const CARD_NUX: &str = "\
component Card
  props
    title: string
    active: boolean
  view
    column id=\"card_root\" padding=12 gap=6 background-color=#F8FAFC border-radius=10
      text title id=\"card_title\" font-size=15 color=#0F172A
      if active
        text \"Active state\" id=\"card_badge\" font-size=12 font-style=\"italic\" color=#2563EB
";

const PAGE_NUX: &str = "\
use Card from \"card\"

font \"Brand\"
  400 = \"assets/brand.ttf\"

component Page
  state open = false
  state taps = 0
  action toggle
    open = not open
    taps = taps + 1
  view
    column id=\"page_root\" width=390 height=844 padding=20 gap=12 background-color=#FFFFFF
      column id=\"header\" gap=4
        text \"AWAKE\" id=\"brand_title\" font-family=\"Brand\" font-size=20 color=#111827
        text \"Command surface\" id=\"italic_note\" font-size=14 font-style=\"italic\" color=#475569
      image \"assets/hero.png\" id=\"hero_img\" width=200 height=100
      video \"assets/intro.mp4\" id=\"promo_video\" poster=\"assets/hero.png\" width=160 height=90 autoplay=true muted=true loop=true
      Card(title=\"Placed card\", active=open)
      button id=\"toggle_btn\" press=toggle width=180 height=44 background-color=#2563EB border-radius=8
        text (open ? \"Close details\" : \"Open details\") id=\"btn_label\" font-size=15 color=#FFFFFF
      if open
        column id=\"details_box\" padding=10 background-color=#EFF6FF border-radius=6
          text \"Rendered with zero .riv bytes\" id=\"details_text\" font-size=13 color=#1E3A8A
";

/// Register every build asset onto an empty-surface `EngineFile` in
/// deterministic order using `nux_scene_driver::surface_assets`.
fn register_build_assets(
    file: &mut EngineFile,
    factory: &mut dyn Factory,
    wanted: &[SceneAsset],
    hero_png: Option<&[u8]>,
) -> Result<Vec<(u32, bool)>, String> {
    let specs = surface_assets(wanted);
    let mut results = Vec::with_capacity(specs.len());
    for spec in specs {
        let registered = match spec.kind {
            SurfaceAssetKind::Font => {
                let bytes = if spec.name == "assets/brand.ttf" { BRAND_FONT } else { FONT };
                let font = HbFont::decode(bytes)
                    .ok_or_else(|| format!("could not decode font `{}`", spec.name))?;
                if spec.name == "System" {
                    file.set_default_font(font.clone());
                }
                file.register_font(spec.name, font)
            }
            SurfaceAssetKind::Image => {
                let w = if spec.width > 0 { spec.width as f32 } else { 1.0 };
                let h = if spec.height > 0 { spec.height as f32 } else { 1.0 };
                match hero_png {
                    Some(bytes) => {
                        let decoded = factory
                            .decode_image(bytes)
                            .map_err(|err| format!("decode image `{}`: {err}", spec.name))?;
                        file.register_image_sized(spec.name, Rc::from(decoded), w, h)
                    }
                    None => file.register_image_placeholder(spec.name, w, h),
                }
            }
            SurfaceAssetKind::Video => {
                let w = if spec.width > 0 { spec.width as f32 } else { 1.0 };
                let h = if spec.height > 0 { spec.height as f32 } else { 1.0 };
                file.register_video(
                    spec.name,
                    VideoAssetEntry {
                        asset_id: u32::MAX,
                        source_key: spec.name.to_owned(),
                        content_type: "video/mp4".to_owned(),
                        duration: 0.0,
                        width: w,
                        height: h,
                        encoded_bytes: Some(b"ftypmp42".to_vec()),
                    },
                )
            }
            SurfaceAssetKind::Script
            | SurfaceAssetKind::Shader
            | SurfaceAssetKind::Model3d
            | SurfaceAssetKind::Audio => {
                return Err(format!("unexpected script/shader/model3d/audio asset `{}`", spec.name));
            }
        };
        results.push(registered);
    }
    Ok(results)
}

#[derive(Clone, Copy)]
enum PointerKind {
    Down,
    Move,
    Up,
}

/// Machine state for the file-less empty-surface route.
struct MachineState {
    plan: Plan,
    record: Option<Record>,
    view: View,
    pending: Vec<Operation>,
    press_targets: Vec<PressTarget>,
}

impl MachineState {
    fn start(plan: Plan) -> Self {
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
        let mut state = Self {
            plan,
            record: Some(begun.record),
            view: View { environment: Environment::default(), shared_surface: true, ..View::default() },
            pending: Vec::new(),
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
                self.pending
                    .extend(surface_operations(writes).expect("empty-surface operations"));
            }
        }
    }

    fn top_instance_and_component(&self) -> (Instance, ComponentId) {
        let stacked = self.record.as_ref().expect("record").stack();
        let top = stacked.last().expect("presented");
        let comp = top.component(self.plan.tables()).expect("component");
        (top.instance, comp)
    }
}

struct Driver {
    state: Rc<RefCell<MachineState>>,
}

impl EngineDriver for Driver {
    fn drive(&mut self, round: EngineDriverRound<'_>, scene: &mut EngineWriter<'_>) -> Result<(), String> {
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

struct Runner {
    factory: PersistentFactory<RecordingFactory>,
    file: EngineFile,
    player: EnginePlayer,
    state: Rc<RefCell<MachineState>>,
}

impl Runner {
    fn open_empty_surface(plan: Plan, wanted_assets: &[SceneAsset], hero_png: Option<&[u8]>) -> Self {
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("valid empty surface size");
        register_build_assets(&mut file, &mut factory, wanted_assets, hero_png)
            .expect("host asset registration succeeds on empty surface");
        Self::attach_empty_surface(factory, file, plan)
    }

    fn attach_empty_surface(
        factory: PersistentFactory<RecordingFactory>,
        file: EngineFile,
        plan: Plan,
    ) -> Self {
        let mut player = file.instantiate(0).expect("empty surface default artboard 0");
        let state = Rc::new(RefCell::new(MachineState::start(plan)));
        player.set_driver(Some(Box::new(Driver { state: state.clone() })));
        player.step(&EngineStepInput::default()).expect("initial empty-surface step");
        let mut runner = Self { factory, file, player, state };
        runner.settle();
        runner
    }

    fn settle(&mut self) {
        for _ in 0..3 {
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
            let report = PressReport { target, path: &[] };
            let (instance, comp) = machine.top_instance_and_component();
            if let Ok(kind) =
                surface_press_heard(&machine.plan, &machine.view, comp, instance, &report)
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

    fn pointer_step(&mut self, kind: PointerKind, (x, y): (f32, f32)) {
        let ev = match kind {
            PointerKind::Down => EnginePointerEvent::Down { x, y, pointer_id: 0 },
            PointerKind::Move => EnginePointerEvent::Move { x, y, dt: FRAME, pointer_id: 0 },
            PointerKind::Up => EnginePointerEvent::Up { x, y, pointer_id: 0 },
        };
        self.step(FRAME, vec![ev]);
    }

    fn drag(&mut self, from: (f32, f32), to: (f32, f32), moves: usize, hold: usize) {
        self.pointer_step(PointerKind::Down, from);
        for n in 1..=moves {
            let along = n as f32 / moves as f32;
            let pos = (from.0 + (to.0 - from.0) * along, from.1 + (to.1 - from.1) * along);
            self.pointer_step(PointerKind::Move, pos);
        }
        for _ in 0..hold {
            self.pointer_step(PointerKind::Move, to);
        }
        self.pointer_step(PointerKind::Up, to);
    }

    /// `(offset_y, max_offset_y, has_physics)` for the scroll constraint on
    /// the viewport element `id`, in content-offset coordinates (`0` at top,
    /// negative as content moves up, positive when overscrolled past top).
    fn scroll_state(&self, id: &str) -> (f32, f32, bool) {
        let slot = common::find_slot_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("missing scroll viewport {id}"));
        let sid = self
            .player
            .scene
            .scrolls
            .scroll_for_node(NodeIdx(slot))
            .or_else(|| {
                self.player
                    .scene
                    .node_children(slot)
                    .into_iter()
                    .find_map(|c| self.player.scene.scrolls.scroll_for_node(NodeIdx(c)))
            })
            .unwrap_or_else(|| panic!("expected ScrollConstraint on {id}"));
        let scroll = self.player.scene.scrolls.scroll(sid).expect("live scroll entry");
        (-scroll.offset_y, -scroll.max_scroll_y(), scroll.is_elastic())
    }

    fn settle_scroll(&mut self, id: &str) {
        let mut last = self.scroll_state(id).0;
        for _ in 0..300 {
            self.step(FRAME, Vec::new());
            let now = self.scroll_state(id).0;
            if (now - last).abs() < 0.001 {
                return;
            }
            last = now;
        }
        panic!("scroll {id} never settled: {:?}", self.scroll_state(id));
    }

    fn draw_stream(&mut self) -> String {
        self.player.refresh_layout();
        self.factory.borrow_mut().clear();
        let mut renderer = self.factory.borrow().make_renderer();
        self.player.draw(&mut renderer, &mut self.factory);
        self.factory
            .borrow()
            .canonical_recording()
            .stream()
            .lines()
            .filter(|line| *line != "transform matrix=[1,0,0,1,0,0]")
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn bounds(&self, id: &str) -> Option<[f32; 4]> {
        common::bounds_by_name(&self.player.scene, id)
    }

    fn draw_primitives(&mut self) -> Vec<String> {
        self.draw_stream()
            .lines()
            .filter(|line| line.starts_with("drawImage") || line.starts_with("drawPath"))
            .map(|line| {
                if let Some((head, rest)) = line.split_once("path={id=")
                    && let Some((_, tail)) = rest.split_once(',')
                {
                    return format!("{head}path={{id=_,{tail}");
                }
                line.to_owned()
            })
            .collect()
    }

    fn video_summaries(&self) -> Vec<(bool, bool, bool, bool, bool, ImageFit)> {
        self.player
            .scene
            .videos
            .live_videos()
            .map(|(vid, v)| {
                (
                    v.autoplay != 0,
                    v.muted,
                    v.looping,
                    v.wants_play(),
                    v.has_explicit_poster() && self.player.scene.videos.has_poster_image(vid),
                    v.fit,
                )
            })
            .collect()
    }
}

fn compile_fixture() -> (Plan, SceneNames, Scene) {
    let files = [("main.pr", MAIN_NUX), ("page.pr", PAGE_NUX), ("card.pr", CARD_NUX)];
    let assets = [HERO_ASSET, VIDEO_ASSET, BRAND_FONT_ASSET];
    compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)))
}

#[test]
fn empty_surface_matches_riv_route_in_layout_pixels_video_and_interactive_taps() {
    let (plan_empty, _names_empty, scene_empty) = compile_fixture();
    assert!(scene_empty.file.is_empty(), "Stage 8a product compile emits zero .riv bytes");
    let png = common::fake_png(200, 100);

    // Open the empty-surface runner with ZERO `.riv` bytes (only `scene_empty.assets` list).
    let mut empty = Runner::open_empty_surface(plan_empty, &scene_empty.assets, Some(&png));

    // Every static + placed component element lays out cleanly before tap.
    for id in [
        "page_root",
        "header",
        "brand_title",
        "italic_note",
        "hero_img",
        "promo_video",
        "card_root",
        "toggle_btn",
    ] {
        let eb = empty.bounds(id).unwrap_or_else(|| panic!("empty surface missing {id}"));
        assert!(eb[2] > 0.0 && eb[3] > 0.0, "{id} must have positive size: {eb:?}");
    }
    let root_b = empty.bounds("page_root").unwrap();
    assert!((root_b[2] - WIDTH).abs() < 0.01 && (root_b[3] - HEIGHT).abs() < 0.01);
    let hero_b = empty.bounds("hero_img").unwrap();
    assert!((hero_b[2] - 200.0).abs() < 0.01 && (hero_b[3] - 100.0).abs() < 0.01);
    let video_b = empty.bounds("promo_video").unwrap();
    assert!((video_b[2] - 160.0).abs() < 0.01 && (video_b[3] - 90.0).abs() < 0.01);
    let btn_b = empty.bounds("toggle_btn").unwrap();
    assert!((btn_b[2] - 180.0).abs() < 0.01 && (btn_b[3] - 44.0).abs() < 0.01);

    assert!(empty.bounds("details_box").is_none());
    assert!(empty.bounds("card_badge").is_none());

    // Draw commands (`drawImage` + `drawPath`) contain real drawing + registered image.
    let empty_frame_0 = empty.draw_primitives();
    assert!(!empty_frame_0.is_empty(), "empty surface must draw commands");
    assert!(
        empty_frame_0.iter().any(|l| l.starts_with("drawImage")),
        "registered image must draw on empty surface"
    );
    assert!(
        empty_frame_0.iter().any(|l| l.starts_with("drawPath")),
        "boxes and text must draw paths on empty surface"
    );

    // Video enumeration and poster binding.
    let videos = empty.video_summaries();
    assert_eq!(videos.len(), 1);
    assert_eq!(videos[0], (true, true, true, true, true, ImageFit::Fill));

    // Tap the button via real pointer Down/Up.
    let btn = empty.bounds("toggle_btn").expect("toggle_btn");
    let cx = btn[0] + btn[2] * 0.5;
    let cy = btn[1] + btn[3] * 0.5;
    assert_eq!(empty.tap_at(cx, cy), 1, "empty surface button tap must dispatch");
    assert!(
        matches!(empty.state.borrow().press_targets.last(), Some(PressTarget::Created(_))),
        "empty surface must report PressTarget::Created"
    );

    // Conditional `if open` arm and placed `Card`'s badge both appear with valid bounds.
    for id in ["details_box", "details_text", "card_badge", "toggle_btn"] {
        let eb = empty.bounds(id).unwrap_or_else(|| panic!("empty surface missing {id} after tap"));
        assert!(eb[2] > 0.0 && eb[3] > 0.0, "{id} must have positive size after tap: {eb:?}");
    }
    let empty_frame_1 = empty.draw_primitives();
    assert_ne!(empty_frame_1, empty_frame_0, "opening details arm must change rendered frame");

    // Second tap closes `if open` and drops the created arms cleanly, returning to frame 0.
    assert_eq!(empty.tap_at(cx, cy), 1);
    assert!(empty.bounds("details_box").is_none());
    assert!(empty.bounds("card_badge").is_none());
    let empty_frame_2 = empty.draw_primitives();
    assert_eq!(empty_frame_2, empty_frame_0, "post-close frame must match initial frame");
}

#[test]
fn empty_surface_placeholder_image_updates_in_place_without_leaking_assets() {
    let (plan, _names, scene) = compile_fixture();
    let mut runner = Runner::open_empty_surface(plan, &scene.assets, None);

    // Placeholder image already reserves exact 200x100 layout bounds before bytes arrive.
    let before_bounds = runner.bounds("hero_img").expect("hero_img bounds");
    assert!((before_bounds[2] - 200.0).abs() < 0.01);
    assert!((before_bounds[3] - 100.0).abs() < 0.01);
    let before_draw = runner.draw_stream();
    assert!(
        !before_draw.contains("drawImage"),
        "placeholder image should not emit drawImage before bytes arrive"
    );

    // Late-arriving PNG bytes update the registered asset in place (`is_new == false`).
    let png = common::fake_png(200, 100);
    let reregistered =
        register_build_assets(&mut runner.file, &mut runner.factory, &scene.assets, Some(&png))
            .expect("in-place asset update succeeds");
    assert_eq!(reregistered.len(), scene.assets.len());
    assert!(
        reregistered.iter().enumerate().all(|(i, &(idx, is_new))| idx as usize == i && !is_new),
        "re-registration must update existing assets in place without growing IDs: {reregistered:?}"
    );

    let after_bounds = runner.bounds("hero_img").expect("hero_img bounds after bytes");
    assert_eq!(before_bounds, after_bounds);
    let after_draw = runner.draw_stream();
    assert!(
        after_draw.contains("drawImage"),
        "late-arriving image bytes must draw on next frame"
    );
}

#[test]
fn empty_surface_teardown_and_rebuild_stays_deterministic_and_propagates_errors() {
    let (plan, _names, scene) = compile_fixture();
    let png = common::fake_png(200, 100);
    let mut factory = PersistentFactory::new(RecordingFactory::new());

    // 1. Invalid surface dimensions and corrupt font bytes propagate errors cleanly.
    assert_eq!(EngineFile::new_empty(-10.0, HEIGHT).err(), Some(PlayerError::InvalidSize));
    assert_eq!(EngineFile::new_empty(f32::NAN, HEIGHT).err(), Some(PlayerError::InvalidSize));
    assert!(HbFont::decode(&[]).is_none(), "empty font bytes must fail decode");
    assert!(HbFont::decode(b"corrupt").is_none(), "corrupt font bytes must fail decode");

    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("valid empty surface");

    // 2. Deterministic first registration + idempotent re-registration across rebuilds.
    let first = register_build_assets(&mut file, &mut factory, &scene.assets, Some(&png))
        .expect("first register");
    assert_eq!(first.len(), scene.assets.len());
    assert!(first.iter().enumerate().all(|(i, &(idx, is_new))| idx as usize == i && is_new));

    let mut frames = Vec::new();
    for _ in 0..3 {
        let again = register_build_assets(&mut file, &mut factory, &scene.assets, Some(&png))
            .expect("re-register");
        assert!(again.iter().enumerate().all(|(i, &(idx, is_new))| idx as usize == i && !is_new));

        let mut runner = Runner::attach_empty_surface(factory, file.clone(), plan.clone());
        let btn = runner.bounds("toggle_btn").expect("toggle_btn");
        let frame_before = runner.draw_stream();
        assert_eq!(runner.tap_at(btn[0] + btn[2] * 0.5, btn[1] + btn[3] * 0.5), 1);
        assert!(runner.bounds("details_box").is_some());
        frames.push(frame_before);
        // Clean teardown: drop player, recover factory for next rebuild.
        factory = runner.factory;
    }
    assert_eq!(frames[0], frames[1], "rebuild 1 must match rebuild 0");
    assert_eq!(frames[1], frames[2], "rebuild 2 must match rebuild 1");
}

#[test]
fn empty_surface_scroll_runs_command_created_elastic_physics_with_zero_riv_bytes() {
    let scroll_page = "\
component Page
  state confirmed = false
  action confirm
    confirmed = true
  view
    column id=\"page_root\" width=390 height=844 padding=20 gap=12 background-color=#FFFFFF
      text \"Feed\" id=\"feed_title\" font-size=20 color=#111827
      scroll id=\"feed\" width=350 height=240 background-color=#F8FAFC
        column gap=12 padding=12
          box id=\"item_1\" height=140 background-color=#E2E8F0
            text \"Item 1\" font-size=16 color=#0F172A
          box id=\"item_2\" height=140 background-color=#CBD5E1
            text \"Item 2\" font-size=16 color=#0F172A
          box id=\"item_3\" height=140 background-color=#94A3B8
            text \"Item 3\" font-size=16 color=#0F172A
          button id=\"bottom_btn\" press=confirm width=180 height=48 background-color=#2563EB border-radius=8
            text \"Confirm\" font-size=15 color=#FFFFFF
      if confirmed
        text \"Confirmed\" id=\"confirmed_badge\" font-size=14 color=#16A34A
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", scroll_page)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(scene.file.is_empty(), "Stage 8a scroll compile emits zero .riv bytes");

    // Open on a ZERO-.riv EngineFile::new_empty: command-created ElasticScrollPhysics
    // attaches by CommandValue::Id so there is no NoSuchPhysics error.
    let mut runner = Runner::open_empty_surface(plan, &scene.assets, None);
    let (initial_offset, max_offset, has_physics) = runner.scroll_state("feed");
    assert!(has_physics, "empty-surface scroll must attach command-created ElasticScrollPhysics");
    assert!((initial_offset).abs() < 0.01, "scroll starts at top: {initial_offset}");
    assert!(max_offset < -150.0, "scroll has overflow range to scroll: {max_offset}");

    let viewport = runner.bounds("feed").expect("feed viewport bounds");
    let cx = viewport[0] + viewport[2] * 0.5;
    let mid_y = viewport[1] + viewport[3] * 0.5;

    // 1. Pull downward past top edge -> elastic overscroll (offset > 0), then bounce back to 0.
    runner.pointer_step(PointerKind::Down, (cx, viewport[1] + 40.0));
    for step_idx in 1..=10 {
        let y = viewport[1] + 40.0 + (step_idx as f32) * 14.0;
        runner.pointer_step(PointerKind::Move, (cx, y));
    }
    let overscroll = runner.scroll_state("feed").0;
    assert!(overscroll > 5.0, "pulling past top must elastic-overscroll: {overscroll}");
    runner.pointer_step(PointerKind::Up, (cx, viewport[1] + 180.0));
    runner.settle_scroll("feed");
    let bounced_back = runner.scroll_state("feed").0;
    assert!(
        bounced_back.abs() < 0.5,
        "elastic bounce must settle back to 0.0: overscroll={overscroll}, settled={bounced_back}"
    );

    // 2. Fast upward flick -> elastic momentum carries on after release.
    runner.drag((cx, viewport[1] + viewport[3] - 40.0), (cx, viewport[1] + 100.0), 4, 0);
    let at_release = runner.scroll_state("feed").0;
    for _ in 0..5 {
        runner.step(FRAME, Vec::new());
    }
    let after_momentum = runner.scroll_state("feed").0;
    assert!(
        at_release < -20.0 && after_momentum < at_release - 1.0,
        "elastic momentum must carry scroll further after flick release: at_release={at_release}, after={after_momentum}"
    );
    runner.settle_scroll("feed");

    // 3. Drag all the way to the bottom, bring `bottom_btn` into the viewport, and tap it.
    let (_, end, _) = runner.scroll_state("feed");
    runner.drag((cx, viewport[1] + viewport[3] - 20.0), (cx, mid_y - (-end) - 80.0), 24, 6);
    runner.settle_scroll("feed");
    let at_bottom = runner.scroll_state("feed").0;
    assert!((at_bottom - end).abs() < 0.5, "scroll rests at bottom: offset={at_bottom}, end={end}");
    let btn = runner.bounds("bottom_btn").expect("bottom_btn bounds");
    assert!(
        btn[1] >= viewport[1] - 0.5 && btn[1] + btn[3] <= viewport[1] + viewport[3] + 0.5,
        "bottom_btn must be inside viewport after scrolling: btn={btn:?}, viewport={viewport:?}"
    );
    assert!(runner.bounds("confirmed_badge").is_none());
    assert_eq!(runner.tap_at(btn[0] + btn[2] * 0.5, btn[1] + btn[3] * 0.5), 1);
    assert!(runner.bounds("confirmed_badge").is_some(), "tapping scrolled button must dispatch action");
}

struct OpsDriver {
    ops: Rc<RefCell<Vec<Operation>>>,
}

impl EngineDriver for OpsDriver {
    fn drive(&mut self, round: EngineDriverRound<'_>, scene: &mut EngineWriter<'_>) -> Result<(), String> {
        if round.index > 0 {
            return Ok(());
        }
        let ops = std::mem::take(&mut *self.ops.borrow_mut());
        for op in ops {
            common::write_operation(scene, &op)?;
        }
        Ok(())
    }
}

fn tap_created_id(player: &mut EnginePlayer, x: f32, y: f32) -> u64 {
    let out = player
        .step(&EngineStepInput {
            dt: FRAME,
            pointer_events: vec![
                EnginePointerEvent::Down { x, y, pointer_id: 0 },
                EnginePointerEvent::Up { x, y, pointer_id: 0 },
            ],
            ..EngineStepInput::default()
        })
        .expect("tap step");
    let press = out.presses.iter().find(|p| p.kind == EnginePressKind::Tap).expect("tap press");
    match press.object {
        Some(ObjectRef::Id(id)) => id,
        other => panic!("expected created press target on empty surface, got {other:?}"),
    }
}

fn find_bounds_by_name(player: &EnginePlayer, id: &str) -> Option<[f32; 4]> {
    common::bounds_by_name(&player.scene, id)
}

fn apply_ops(player: &mut EnginePlayer, ops: Vec<Operation>) {
    if ops.is_empty() {
        return;
    }
    let held = Rc::new(RefCell::new(ops));
    player.set_driver(Some(Box::new(OpsDriver { ops: Rc::clone(&held) })));
    player.step(&EngineStepInput::default()).expect("apply step");
    player.set_driver(None);
    player.refresh_layout();
}

fn begin_started(plan: &Plan) -> (Record, View, Vec<Effect>) {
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
        plan,
        &Counts::new(plan),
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
    let result = step(
        plan,
        begun.record,
        View { environment: Environment::default(), shared_surface: true, ..View::default() },
        begun.event,
    );
    (result.record, result.view, result.effects)
}

fn step_client(plan: &Plan, record: Record, view: View, now_ms: i64, kind: EventKind) -> (Record, View, Vec<Effect>) {
    let event = Event {
        now: Moment(now_ms),
        side: Side::Client,
        plan: plan.name(),
        generation: record.generation(),
        kind,
    };
    let result = step(plan, record, view, event);
    (result.record, result.view, result.effects)
}

#[test]
fn empty_surface_multi_row_push_tap_pop_drops_subtrees_without_leaking() {
    const MULTI_ROW_NUX: &str = r#"
routes nav
  home "/"
  detail "/detail"

event client started()

component App
  state detail_taps = 0

  on started
    open_home

  action open_home
    nav = push(nav, path("home"))

  action open_detail
    nav = push(nav, path("detail"))

  action bump_detail
    detail_taps = detail_taps + 1

  action go_back
    nav = back(nav)

  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_detail=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(taps=detail_taps, bump=bump_detail, go_back=go_back) presentation="none"

component Home
  props
    go_detail: action
  view
    column id="home_root" width=390 height=844 padding=24 gap=12 background-color=#FFFFFF
      button id="open_detail_btn" press=go_detail width=160 height=48 background-color=#2563EB
        text "Open Detail" color=#FFFFFF font-size=16

component Detail
  props
    taps: number
    bump: action
    go_back: action
  view
    column id="detail_root" width=390 height=844 padding=24 gap=12 background-color=#F8FAFC
      button id="bump_btn" press=bump width=160 height=48 background-color=#16A34A
        text `Taps: {taps}` color=#FFFFFF font-size=16
      button id="back_btn" press=go_back width=160 height=48 background-color=#DC2626
        text "Back" color=#FFFFFF font-size=16
"#;
    let files = [("main.pr", MULTI_ROW_NUX)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("multi-row fixture refused: {}", refused.text(&files)));

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("empty file");
    register_build_assets(&mut file, &mut factory, &scene.assets, None).expect("register fonts");
    let mut player = file.instantiate(0).expect("empty artboard");
    player.set_layout_size(WIDTH, HEIGHT).expect("layout size");

    let (record, mut view, init_effects) = begin_started(&plan);
    let mut init_ops = Vec::new();
    for effect in &init_effects {
        if let Effect::Scene { writes, .. } = effect {
            init_ops.extend(surface_operations(writes).expect("init surface_operations"));
        }
    }
    apply_ops(&mut player, init_ops);

    let step_and_apply = |record: &mut Option<Record>,
                          view: &mut View,
                          now_ms: i64,
                          kind: EventKind,
                          player: &mut EnginePlayer| {
        let cur = record.take().expect("record");
        let before: Vec<Instance> = cur.stack().iter().map(|s| s.instance).collect();
        let (next_record, next_view, effects) = step_client(&plan, cur, std::mem::take(view), now_ms, kind);
        *record = Some(next_record);
        *view = next_view;
        let stack = record.as_ref().unwrap().stack();
        let mut ops = Vec::new();
        for effect in &effects {
            if let Effect::Scene { writes, .. } = effect {
                ops.extend(surface_operations(writes).expect("surface_operations"));
            }
        }
        // Any popped in-scene row drops its command-created subtree cleanly.
        for prev in before {
            if !stack.iter().any(|s| s.instance == prev)
                && let Some(left) = view.left.iter().find(|one| one.view.instance == prev)
                && let Some(comp) = left.presented.component(plan.tables())
            {
                ops.extend(
                    surface_drop_operations(&plan, comp, &left.view)
                        .expect("surface_drop_operations"),
                );
            }
        }
        apply_ops(player, ops);
    };

    let home_instance = record.stack()[0].instance;
    let mut record = Some(record);
    let place = nux_machine::Place {
        width: Number::new(f64::from(WIDTH)).unwrap(),
        height: Number::new(f64::from(HEIGHT)).unwrap(),
        inset_top: Number::new(0.0).unwrap(),
        inset_right: Number::new(0.0).unwrap(),
        inset_bottom: Number::new(0.0).unwrap(),
        inset_left: Number::new(0.0).unwrap(),
        keyboard_inset_height: Number::ZERO,
        on_top: true,
    };
    step_and_apply(
        &mut record,
        &mut view,
        1,
        EventKind::Place { instance: home_instance, place },
        &mut player,
    );

    let live_objects = |p: &EnginePlayer| p.scene.alive_node_count();
    let home_only_objects = live_objects(&player);
    assert!(home_only_objects > 1, "Home created command objects: {home_only_objects}");

    let taps_slot = plan
        .tables()
        .slots
        .iter()
        .position(|s| plan.tables().string(s.name) == Some("detail_taps"))
        .expect("detail_taps slot");

    let mut now_ms = 10i64;
    for cycle in 1..=3 {
        // Tap "Open Detail" button on Home -> pushes Detail in-scene over Home.
        let open_btn = find_bounds_by_name(&player, "open_detail_btn").expect("open_detail_btn");
        let (hx, hy) = (open_btn[0] + open_btn[2] * 0.5, open_btn[1] + open_btn[3] * 0.5);
        let open_id = tap_created_id(&mut player, hx, hy);
        let home_comp = record.as_ref().unwrap().stack()[0].component(plan.tables()).expect("Home comp");
        let ev = surface_press_heard(
            &plan,
            &view,
            home_comp,
            home_instance,
            &PressReport { target: PressTarget::Created(open_id), path: &[] },
        )
        .expect("home press heard");
        now_ms += 16;
        step_and_apply(&mut record, &mut view, now_ms, ev, &mut player);
        assert_eq!(record.as_ref().unwrap().stack().len(), 2, "Detail pushed over Home");

        // Place Detail on top & Home covered (which emits Write::Sleep for Home).
        let detail_instance = record.as_ref().unwrap().stack()[1].instance;
        let home_covered = nux_machine::Place { on_top: false, ..place };
        now_ms += 16;
        step_and_apply(
            &mut record,
            &mut view,
            now_ms,
            EventKind::Place { instance: home_instance, place: home_covered },
            &mut player,
        );
        now_ms += 16;
        step_and_apply(
            &mut record,
            &mut view,
            now_ms,
            EventKind::Place { instance: detail_instance, place },
            &mut player,
        );

        let with_detail_objects = live_objects(&player);
        assert!(with_detail_objects > home_only_objects, "Detail created objects on top");

        // Tap "Bump" button on Detail -> routes to upper row (NOT bottom Home!).
        let bump_btn = find_bounds_by_name(&player, "bump_btn").expect("bump_btn");
        let (bx, by) = (bump_btn[0] + bump_btn[2] * 0.5, bump_btn[1] + bump_btn[3] * 0.5);
        let created_id = tap_created_id(&mut player, bx, by);
        let detail_comp = record.as_ref().unwrap().stack()[1].component(plan.tables()).expect("Detail comp");
        let ev = surface_press_heard(
            &plan,
            &view,
            detail_comp,
            detail_instance,
            &PressReport { target: PressTarget::Created(created_id), path: &[] },
        )
        .expect("detail bump press heard");
        now_ms += 16;
        step_and_apply(&mut record, &mut view, now_ms, ev, &mut player);
        assert_eq!(
            record.as_ref().unwrap().state().slots()[taps_slot],
            Value::Number(Number::new(cycle as f64).unwrap())
        );

        // Tap "Back" button on Detail -> pops Detail and drops its entire command-created subtree.
        let back_btn = find_bounds_by_name(&player, "back_btn").expect("back_btn");
        let (kx, ky) = (back_btn[0] + back_btn[2] * 0.5, back_btn[1] + back_btn[3] * 0.5);
        let back_id = tap_created_id(&mut player, kx, ky);
        let ev = surface_press_heard(
            &plan,
            &view,
            detail_comp,
            detail_instance,
            &PressReport { target: PressTarget::Created(back_id), path: &[] },
        )
        .expect("back press heard");
        now_ms += 16;
        step_and_apply(&mut record, &mut view, now_ms, ev, &mut player);
        assert_eq!(record.as_ref().unwrap().stack().len(), 1, "Detail popped");

        // Wake Home back on top.
        now_ms += 16;
        step_and_apply(
            &mut record,
            &mut view,
            now_ms,
            EventKind::Place { instance: home_instance, place },
            &mut player,
        );

        assert_eq!(
            live_objects(&player),
            home_only_objects,
            "cycle {cycle}: popping Detail must drop all command-created objects without leaking"
        );
    }
}

#[test]
fn empty_surface_input_fields_track_islands_maxlength_and_cleanup() {
    const INPUT_NUX: &str = r#"
routes nav
  home "/"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Form

component Form
  state open = true
  state name = ""
  state submitted = ""

  action rename(text: string)
    name = text

  action done
    submitted = name

  action toggle
    open = not open

  view
    column id="form_root" width=390 height=844 padding=24 gap=12 background-color=#FFFFFF
      if open
        input id="field" value=name change=rename submit=done maxlength=5 placeholder="Name" label="Name" height=44
      text name id="shown"
      text submitted id="submitted"
      button id="toggle" press=toggle width=160 height=44
        text "Toggle"
"#;
    let files = [("main.pr", INPUT_NUX)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("input fixture refused: {}", refused.text(&files)));

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("empty file");
    register_build_assets(&mut file, &mut factory, &scene.assets, None).expect("register fonts");
    let mut player = file.instantiate(0).expect("empty artboard");
    player.set_layout_size(WIDTH, HEIGHT).expect("layout size");

    let (mut record, mut view, init_effects) = begin_started(&plan);
    let form_instance = record.stack()[0].instance;
    let form_comp = record.stack()[0].component(plan.tables()).expect("Form comp");
    let mut fields = Fields::new();

    let mut init_ops = Vec::new();
    for effect in &init_effects {
        if let Effect::Scene { instance, writes } = effect {
            fields.surface_written(&plan, &view, form_comp, *instance, writes);
            init_ops.extend(surface_operations(writes).expect("init surface_operations"));
        }
    }
    apply_ops(&mut player, init_ops);
    fields.applied(form_instance);

    let place = nux_machine::Place {
        width: Number::new(f64::from(WIDTH)).unwrap(),
        height: Number::new(f64::from(HEIGHT)).unwrap(),
        inset_top: Number::new(0.0).unwrap(),
        inset_right: Number::new(0.0).unwrap(),
        inset_bottom: Number::new(0.0).unwrap(),
        inset_left: Number::new(0.0).unwrap(),
        keyboard_inset_height: Number::ZERO,
        on_top: true,
    };
    let (r, v, effects) = step_client(&plan, record, view, 1, EventKind::Place { instance: form_instance, place });
    record = r;
    view = v;
    let mut ops = Vec::new();
    for effect in &effects {
        if let Effect::Scene { instance, writes } = effect {
            fields.surface_written(&plan, &view, form_comp, *instance, writes);
            ops.extend(surface_operations(writes).expect("surface_operations"));
        }
    }
    apply_ops(&mut player, ops);
    fields.applied(form_instance);

    // 1. Island is exposed with empty path and SceneTarget::Created.
    let islands = fields.surface_islands(&plan, &view, form_comp, form_instance).expect("surface islands");
    assert_eq!(islands.len(), 1);
    assert!(islands[0].path.is_empty());
    let field_target = islands[0].field;
    assert!(matches!(field_target, SceneTarget::Created(_)));
    let (at, obj) = surface_field_at(&plan, &view, form_comp, form_instance, &[], field_target).expect("surface_field_at");
    assert!(fields.holds(form_instance, &at, obj));

    // 2. Typing over maxlength (5) cuts to "abcde" and produces a write-back via Fields::settled -> surface_operations.
    let change_ev = surface_field_heard(&plan, &view, form_comp, form_instance, field_target, "change", &[], Some("abcdefgh")).expect("change heard");
    assert!(fields.heard(plan.tables(), &change_ev, Some("abcdefgh")));
    let (r, v, effects) = step_client(&plan, record, view, 20, change_ev);
    record = r;
    view = v;
    let mut ops = Vec::new();
    for effect in &effects {
        if let Effect::Scene { instance, writes } = effect {
            fields.surface_written(&plan, &view, form_comp, *instance, writes);
            ops.extend(surface_operations(writes).expect("surface_operations"));
        }
    }
    let settled = fields.settled(form_instance);
    ops.extend(surface_operations(&settled).expect("settled surface ops"));
    apply_ops(&mut player, ops);
    fields.applied(form_instance);

    // 3. Submit runs and persists "abcde".
    let submit_ev = surface_field_heard(&plan, &view, form_comp, form_instance, field_target, "submit", &[], None).expect("submit heard");
    let (r, v, effects) = step_client(&plan, record, view, 30, submit_ev);
    record = r;
    view = v;
    let mut ops = Vec::new();
    for effect in &effects {
        if let Effect::Scene { instance, writes } = effect {
            fields.surface_written(&plan, &view, form_comp, *instance, writes);
            ops.extend(surface_operations(writes).expect("surface_operations"));
        }
    }
    apply_ops(&mut player, ops);
    fields.applied(form_instance);

    let text_of = |p: &EnginePlayer, name: &str| -> Option<String> {
        let slot = common::find_slot_by_name(&p.scene, name)?;
        Some(p.scene.collect_subtree_text(slot).concat())
    };
    assert_eq!(text_of(&player, "shown").as_deref(), Some("abcde"));
    assert_eq!(text_of(&player, "submitted").as_deref(), Some("abcde"));

    // 4. Closing the `if open` arm prunes the created field so surface_islands is empty.
    let toggle_btn = find_bounds_by_name(&player, "toggle").expect("toggle");
    let (tx, ty) = (toggle_btn[0] + toggle_btn[2] * 0.5, toggle_btn[1] + toggle_btn[3] * 0.5);
    let toggle_id = tap_created_id(&mut player, tx, ty);
    let toggle_ev = surface_press_heard(
        &plan,
        &view,
        form_comp,
        form_instance,
        &PressReport { target: PressTarget::Created(toggle_id), path: &[] },
    )
    .expect("toggle press heard");
    let (r, v, effects) = step_client(&plan, record, view, 40, toggle_ev);
    record = r;
    view = v;
    let mut ops = Vec::new();
    for effect in &effects {
        if let Effect::Scene { instance, writes } = effect {
            fields.surface_written(&plan, &view, form_comp, *instance, writes);
            ops.extend(surface_operations(writes).expect("surface_operations"));
        }
    }
    apply_ops(&mut player, ops);
    assert!(
        fields.surface_islands(&plan, &view, form_comp, form_instance).expect("islands after close").is_empty(),
        "closing `if open` arm must prune the created input island"
    );
    let _ = record;
}

/// P2 #4: repeated push/pop of an in-scene row carrying parentless definitions
/// (`shared_defs` transition interpolator + `motion_defs` keyframe animation)
/// on a zero-`.riv` `shared_surface` reuses those parentless definitions from
/// the native page's bottom row instead of leaking new ones on every cycle.
#[test]
fn empty_surface_push_pop_reuses_parentless_defs_without_leaking() {
    const DEFS_NUX: &str = r##"routes nav
  home "/"
  detail "/detail"

event client started()

keyframes pulse
  0% opacity=0.4
  100% opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_detail=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(go_back=go_back) presentation="none"

component Home
  props
    go_detail: action
  view
    column id="home_root" width=390 height=844 padding=24 background-color="#FFFFFF"
      button id="open_btn" press=go_detail width=160 height=48 background-color="#2563EB"
        text "Open" color="#FFFFFF" font-size=16

component Detail
  props
    go_back: action
  state active = false
  view
    column id="detail_root" width=390 height=844 padding=24 gap=12 background-color="#F8FAFC"
      box id="anim_box" width=120 height=48 background-color=(active ? "#22C55E" : "#3B82F6") transition="background-color 200ms ease-out" animation="pulse 300ms linear"
      button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
        text "Back" color="#FFFFFF" font-size=16
"##;
    let files = [("main.pr", DEFS_NUX)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("defs fixture refused: {}", refused.text(&files)));

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("empty file");
    register_build_assets(&mut file, &mut factory, &scene.assets, None).expect("register fonts");
    let mut player = file.instantiate(0).expect("empty artboard");
    player.set_layout_size(WIDTH, HEIGHT).expect("layout size");

    let (record, mut view, init_effects) = begin_started(&plan);
    let mut init_ops = Vec::new();
    for effect in &init_effects {
        if let Effect::Scene { writes, .. } = effect {
            init_ops.extend(surface_operations(writes).expect("init ops"));
        }
    }
    apply_ops(&mut player, init_ops);

    let mut record = Some(record);
    let step_and_apply = |record: &mut Option<Record>,
                          view: &mut View,
                          now_ms: i64,
                          kind: EventKind,
                          player: &mut EnginePlayer| {
        let cur = record.take().expect("record");
        let before: Vec<Instance> = cur.stack().iter().map(|s| s.instance).collect();
        let (next_record, next_view, effects) = step_client(&plan, cur, std::mem::take(view), now_ms, kind);
        *record = Some(next_record);
        *view = next_view;
        let stack = record.as_ref().unwrap().stack();
        let mut ops = Vec::new();
        for effect in &effects {
            if let Effect::Scene { writes, .. } = effect {
                ops.extend(surface_operations(writes).expect("surface_operations"));
            }
        }
        for prev in before {
            if !stack.iter().any(|s| s.instance == prev)
                && let Some(left) = view.left.iter().find(|one| one.view.instance == prev)
                && let Some(comp) = left.presented.component(plan.tables())
            {
                ops.extend(
                    nux_scene_driver::surface_drop_operations_excluding(&plan, comp, &left.view, view)
                        .expect("surface_drop_operations_excluding"),
                );
            }
        }
        apply_ops(player, ops);
    };

    let home_comp = common::component_by_name(&plan, "Home");
    let detail_comp = common::component_by_name(&plan, "Detail");
    let live_count = |p: &EnginePlayer| -> usize { p.scene.alive_node_count() };

    let mut counts_after_pop = Vec::new();
    let mut now = 10i64;
    for cycle in 0..4 {
        let home_inst = record.as_ref().unwrap().stack()[0].instance;
        let open_bounds = find_bounds_by_name(&player, "open_btn").expect("open_btn");
        let open_id = tap_created_id(
            &mut player,
            open_bounds[0] + open_bounds[2] * 0.5,
            open_bounds[1] + open_bounds[3] * 0.5,
        );
        let ev = surface_press_heard(
            &plan,
            &view,
            home_comp,
            home_inst,
            &PressReport { target: PressTarget::Created(open_id), path: &[] },
        )
        .expect("open press");
        step_and_apply(&mut record, &mut view, now, ev, &mut player);
        now += 10;

        let detail_inst = record.as_ref().unwrap().stack().last().unwrap().instance;
        let back_bounds = find_bounds_by_name(&player, "back_btn").expect("back_btn");
        let back_id = tap_created_id(
            &mut player,
            back_bounds[0] + back_bounds[2] * 0.5,
            back_bounds[1] + back_bounds[3] * 0.5,
        );
        let ev = surface_press_heard(
            &plan,
            &view,
            detail_comp,
            detail_inst,
            &PressReport { target: PressTarget::Created(back_id), path: &[] },
        )
        .expect("back press");
        step_and_apply(&mut record, &mut view, now, ev, &mut player);
        now += 10;

        let home_state = view.instances[0].state.as_ref().expect("home state");
        assert!(
            !home_state.shared_defs.is_empty() && !home_state.motion_defs.is_empty(),
            "cycle {cycle}: bottom row caches Detail's parentless shared_defs and motion_defs"
        );
        counts_after_pop.push(live_count(&player));
    }

    assert_eq!(
        counts_after_pop[0], counts_after_pop[1],
        "cycle 2 must reuse cached parentless definitions (counts: {counts_after_pop:?})"
    );
    assert_eq!(
        counts_after_pop[1], counts_after_pop[2],
        "cycle 3 must reuse cached parentless definitions (counts: {counts_after_pop:?})"
    );
    assert_eq!(
        counts_after_pop[2], counts_after_pop[3],
        "cycle 4 must reuse cached parentless definitions (counts: {counts_after_pop:?})"
    );
}

/// Gap G3 end-to-end proof (UNIV-8019): a compiled `image <runtime_string>`
/// Experience opens on `EngineFile::new_empty` with zero static picture assets:
/// 1. Initial empty string (`""`) clears `Image.assetId` and draws nothing while
///    preserving explicit layout bounds (`240x160`).
/// 2. Action setting `mine = "https://cdn.nuxie.io/gen/one.png"` surfaces the
///    URL via `referenced_image_assets`; registering a placeholder draws nothing,
///    then late-arriving PNG bytes via `register_image_sized` draw on the next frame.
/// 3. Action setting `mine = "https://cdn.nuxie.io/gen/two.png"` live-rebinds
///    `Image.assetId` to the second registered image.
/// 4. Action clearing `mine = ""` clears `Image.assetId` so `drawImage` stops.
#[test]
fn empty_surface_runtime_image_string_binds_rebinds_and_clears_live() {
    let source = r#"
routes nav
  home "/"

event client started()

component App
  on started
    open
  action open
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home

component Home
  state mine: string = ""
  action set_one
    mine = "https://cdn.nuxie.io/gen/one.png"
  action set_two
    mine = "https://cdn.nuxie.io/gen/two.png"
  action clear_pic
    mine = ""
  view
    column id="page_root" width=390 height=844 padding=20 gap=12 background-color=#FFFFFF
      image mine id="pic" width=240 height=160 fit="cover"
      button id="btn_one" width=180 height=44 press=set_one background-color=#2563EB
        text "One" font-size=14 color=#FFFFFF
      button id="btn_two" width=180 height=44 press=set_two background-color=#059669
        text "Two" font-size=14 color=#FFFFFF
      button id="btn_clear" width=180 height=44 press=clear_pic background-color=#64748B
        text "Clear" font-size=14 color=#FFFFFF
"#;
    let files = [("main.pr", source)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert!(
        !scene.assets.iter().any(|asset| matches!(asset, SceneAsset::Picture { .. })),
        "runtime `image <string>` must emit zero static Picture assets: {:?}",
        scene.assets
    );

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("empty file");
    register_build_assets(&mut file, &mut factory, &scene.assets, None).expect("register fonts");
    let mut player = file.instantiate(0).expect("empty surface default artboard");
    player.set_layout_size(WIDTH, HEIGHT).expect("layout size");

    let draw_stream = |p: &mut EnginePlayer, fac: &mut PersistentFactory<RecordingFactory>| -> String {
        p.refresh_layout();
        common::draw_stream_with_factory(p, fac)
    };

    let (mut record, mut view, effects) = begin_started(&plan);
    let home_instance = record.stack()[0].instance;
    let home_comp = record.stack()[0].component(plan.tables()).expect("Home comp");
    let mut initial_ops = Vec::new();
    for effect in &effects {
        if let Effect::Scene { writes, .. } = effect {
            assert!(
                referenced_image_assets(writes).is_empty(),
                "initial empty string must reference zero runtime image assets"
            );
            initial_ops.extend(surface_operations(writes).expect("initial surface_operations"));
        }
    }
    apply_ops(&mut player, initial_ops);

    // 1. Initial empty state keeps explicit 240x160 layout bounds and emits no drawImage.
    let pic_bounds = find_bounds_by_name(&player, "pic").expect("pic bounds");
    assert!((pic_bounds[2] - 240.0).abs() < 0.01, "pic width: {pic_bounds:?}");
    assert!((pic_bounds[3] - 160.0).abs() < 0.01, "pic height: {pic_bounds:?}");
    assert!(
        !draw_stream(&mut player, &mut factory).contains("drawImage"),
        "empty runtime image must not draw before an address is bound"
    );

    let tap_btn = |name: &str,
                   now_ms: i64,
                   rec: Record,
                   vw: View,
                   p: &mut EnginePlayer|
     -> (Record, View, Vec<Effect>) {
        let b = find_bounds_by_name(p, name).expect(name);
        let id = tap_created_id(p, b[0] + b[2] * 0.5, b[1] + b[3] * 0.5);
        let ev = surface_press_heard(
            &plan,
            &vw,
            home_comp,
            home_instance,
            &PressReport { target: PressTarget::Created(id), path: &[] },
        )
        .expect("press heard");
        step_client(&plan, rec, vw, now_ms, ev)
    };

    // 2. Tap `btn_one`: register placeholder first (draws nothing), then deliver PNG bytes.
    let (r, v, fx) = tap_btn("btn_one", 10, record, view, &mut player);
    record = r;
    view = v;
    let mut ops = Vec::new();
    let mut urls = Vec::new();
    for effect in &fx {
        if let Effect::Scene { writes, .. } = effect {
            for u in referenced_image_assets(writes) {
                urls.push(u.to_owned());
            }
            ops.extend(surface_operations(writes).expect("set_one surface_operations"));
        }
    }
    assert_eq!(urls, vec!["https://cdn.nuxie.io/gen/one.png".to_owned()]);
    file.register_image_placeholder(&urls[0], 1.0, 1.0);
    apply_ops(&mut player, ops);
    assert!(
        !draw_stream(&mut player, &mut factory).contains("drawImage"),
        "placeholder must not draw before bytes arrive"
    );
    let png_one = common::fake_png(240, 160);
    let decoded_one = factory.decode_image(&png_one).expect("decode one.png");
    let (_, is_new) = file.register_image_sized(&urls[0], Rc::from(decoded_one), 0.0, 0.0);
    assert!(!is_new, "in-place byte delivery updates placeholder without adding a new asset");
    let stream_one = draw_stream(&mut player, &mut factory);
    assert!(stream_one.contains("drawImage"), "one.png bytes must draw: {stream_one}");

    // 3. Tap `btn_two`: live-rebind Image.assetId to two.png.
    let (r, v, fx) = tap_btn("btn_two", 20, record, view, &mut player);
    record = r;
    view = v;
    let mut ops = Vec::new();
    let mut urls2 = Vec::new();
    for effect in &fx {
        if let Effect::Scene { writes, .. } = effect {
            for u in referenced_image_assets(writes) {
                urls2.push(u.to_owned());
            }
            ops.extend(surface_operations(writes).expect("set_two surface_operations"));
        }
    }
    assert_eq!(urls2, vec!["https://cdn.nuxie.io/gen/two.png".to_owned()]);
    let png_two = common::fake_png(120, 80);
    let decoded_two = factory.decode_image(&png_two).expect("decode two.png");
    file.register_image_sized(&urls2[0], Rc::from(decoded_two), 0.0, 0.0);
    apply_ops(&mut player, ops);
    let stream_two = draw_stream(&mut player, &mut factory);
    assert!(stream_two.contains("drawImage"), "two.png must draw after live rebind: {stream_two}");
    assert_ne!(stream_one, stream_two, "live rebind to a different image must change the draw stream");

    // 4. Tap `btn_clear`: empty string clears Image.assetId so drawImage stops.
    let (r, v, fx) = tap_btn("btn_clear", 30, record, view, &mut player);
    record = r;
    view = v;
    let mut ops = Vec::new();
    for effect in &fx {
        if let Effect::Scene { writes, .. } = effect {
            assert!(referenced_image_assets(writes).is_empty());
            ops.extend(surface_operations(writes).expect("clear surface_operations"));
        }
    }
    apply_ops(&mut player, ops);
    assert!(
        !draw_stream(&mut player, &mut factory).contains("drawImage"),
        "clearing runtime image to \"\" must stop drawImage"
    );
    let _ = (record, view);
}

/// UNIV-8305 r4 P2 #4 (real engine): root-component `animationend` motions on a
/// shared empty surface tag their `EventBase` with `#m <def_base> animationend 1`
/// so a departing row's completion never fires on the awakened underlying row,
/// while the awakened row's own completion still routes cleanly.
#[test]
fn empty_surface_root_motion_end_isolated_across_departing_and_awakened_rows() {
    const ROOT_ANIM_NUX: &str = r##"routes nav
  home "/"
  detail "/detail"

event client started()

keyframes fade
  0% opacity=0.4
  100% opacity=1

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  action go_back
    nav = back(nav)
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go_detail=open_detail) presentation="cover"
      if e.name == "detail"
        Detail(go_back=go_back) presentation="none"

component Home
  props
    go_detail: action
  state done_count = 0
  action on_done
    done_count = done_count + 1
  view
    column width=390 height=844 padding=24 gap=12 background-color="#FFFFFF"
      box id="home_anim" width=80 height=40 background-color="#2563EB" animation="fade 200ms linear" animationend=on_done
      button id="open_btn" press=go_detail width=160 height=48 background-color="#2563EB"
        text "Open" color="#FFFFFF" font-size=16

component Detail
  props
    go_back: action
  state done_count = 0
  action on_done
    done_count = done_count + 1
  view
    column width=390 height=844 padding=24 gap=12 background-color="#F8FAFC"
      box id="detail_anim" width=80 height=40 background-color="#16A34A" animation="fade 200ms linear" animationend=on_done
      button id="back_btn" press=go_back width=160 height=48 background-color="#DC2626"
        text "Back" color="#FFFFFF" font-size=16
"##;
    let files = [("main.pr", ROOT_ANIM_NUX)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("root anim fixture refused: {}", refused.text(&files)));

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("empty file");
    register_build_assets(&mut file, &mut factory, &scene.assets, None).expect("register fonts");
    let mut player = file.instantiate(0).expect("empty artboard");
    player.set_layout_size(WIDTH, HEIGHT).expect("layout size");

    let (record, mut view, init_effects) = begin_started(&plan);
    let mut init_ops = Vec::new();
    for effect in &init_effects {
        if let Effect::Scene { writes, .. } = effect {
            init_ops.extend(surface_operations(writes).expect("init ops"));
        }
    }
    apply_ops(&mut player, init_ops);

    let home_comp = common::component_by_name(&plan, "Home");
    let detail_comp = common::component_by_name(&plan, "Detail");
    let home_inst = record.stack()[0].instance;
    let home_def_base = view.of(home_inst).unwrap().state.as_ref().unwrap().live_motions[0].as_ref().unwrap().def_base;

    // Push Detail over Home.
    let open_bounds = find_bounds_by_name(&player, "open_btn").expect("open_btn");
    let open_id = tap_created_id(
        &mut player,
        open_bounds[0] + open_bounds[2] * 0.5,
        open_bounds[1] + open_bounds[3] * 0.5,
    );
    let ev = surface_press_heard(
        &plan,
        &view,
        home_comp,
        home_inst,
        &PressReport { target: PressTarget::Created(open_id), path: &[] },
    )
    .expect("open press");
    let (record, next_view, push_fx) = step_client(&plan, record, view, 10, ev);
    view = next_view;
    let mut push_ops = Vec::new();
    for effect in &push_fx {
        if let Effect::Scene { writes, .. } = effect {
            push_ops.extend(surface_operations(writes).expect("push ops"));
        }
    }
    apply_ops(&mut player, push_ops);
    let detail_inst = record.stack()[1].instance;
    let detail_def_base = view.of(detail_inst).unwrap().state.as_ref().unwrap().live_motions[0].as_ref().unwrap().def_base;
    assert_ne!(home_def_base, detail_def_base, "Home and Detail root motions must use distinct def_bases");

    // Advance Detail's 200ms animation on the real engine and confirm it reports `#m <detail_def_base> animationend 1`.
    let mut detail_events: Vec<String> = Vec::new();
    for _ in 0..20 {
        let out = player
            .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
            .expect("advance detail");
        detail_events.extend(out.reported_events);
    }
    let expected_detail_event = format!("#m {detail_def_base} animationend 1");
    assert!(
        detail_events.iter().any(|name| name == &expected_detail_event),
        "real engine must emit tagged root motion event {expected_detail_event:?}, got: {detail_events:?}"
    );

    // Pop Detail so Home awakens; verify Detail's tagged event AND raw `"animationend 1"`
    // are both rejected against Home, while Home's own tagged event routes to Home.
    let back_bounds = find_bounds_by_name(&player, "back_btn").expect("back_btn");
    let back_id = tap_created_id(
        &mut player,
        back_bounds[0] + back_bounds[2] * 0.5,
        back_bounds[1] + back_bounds[3] * 0.5,
    );
    let back_ev = surface_press_heard(
        &plan,
        &view,
        detail_comp,
        detail_inst,
        &PressReport { target: PressTarget::Created(back_id), path: &[] },
    )
    .expect("back press");
    let (_record, view, _pop_fx) = step_client(&plan, record, view, 20, back_ev);

    assert!(
        nux_scene_driver::surface_report_heard(
            &plan,
            &view,
            home_comp,
            home_inst,
            &nux_scene_driver::Report { listener_target: None, event: &expected_detail_event, path: &[], text: None },
        )
        .is_err(),
        "departing Detail's motion completion must not route to awakened Home"
    );
    assert!(
        nux_scene_driver::surface_report_heard(
            &plan,
            &view,
            home_comp,
            home_inst,
            &nux_scene_driver::Report { listener_target: None, event: "animationend 1", path: &[], text: None },
        )
        .is_err(),
        "unprefixed animationend 1 must not route on a shared empty surface"
    );
    let expected_home_event = format!("#m {home_def_base} animationend 1");
    assert!(
        nux_scene_driver::surface_report_heard(
            &plan,
            &view,
            home_comp,
            home_inst,
            &nux_scene_driver::Report { listener_target: None, event: &expected_home_event, path: &[], text: None },
        )
        .is_ok(),
        "Home's own tagged root motion completion must route to Home"
    );
}

/// UNIV-8345 P1: `surface_opacity_operations` drives real layout box opacity on
/// an empty surface while scaling authored root opacity cleanly, and
/// `surface_opacity_operations_excluding` skips roots carried into a surviving
/// row so fading out a leaving row never dims a back-carried component.
#[test]
fn empty_surface_opacity_operations_scale_authored_opacity_and_exclude_carried_roots() {
    const SRC: &str = r##"routes nav
  home "/"
  detail "/detail"

event client started()

component App
  on started
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail presentation="fade"

component Home
  props
    go: action
  view
    column width=390 height=844 background-color="#ffffff"
      button id="go_btn" width=120 height=44 press=go background-color="#2563eb"
        text "Go" color="#ffffff"

component Detail
  view
    column id="detail_root" width=390 height=844 opacity=0.8 background-color="#111827"
      text "Detail" color="#ffffff"
"##;
    let files = [("main.pr", SRC)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("fade opacity fixture refused: {}", refused.text(&files)));
    assert!(scene.file.is_empty(), "Stage 8b-1 emits zero .riv scene bytes");
    let home_comp = common::component_by_name(&plan, "Home");
    let detail_comp = common::component_by_name(&plan, "Detail");
    assert!(
        plan.transition(detail_comp).is_some_and(|c| c.timing.enter.duration_ms > 0 && c.timing.exit.duration_ms > 0),
        "zero-.riv fade build must preserve PresentationTiming in plan.transitions"
    );

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("empty file");
    register_build_assets(&mut file, &mut factory, &scene.assets, None).expect("register fonts");
    let mut player = file.instantiate(0).expect("artboard");
    player.set_layout_size(WIDTH, HEIGHT).expect("layout size");

    let (record, view, init_fx) = begin_started(&plan);
    let mut init_ops = Vec::new();
    for fx in &init_fx {
        if let Effect::Scene { writes, .. } = fx {
            init_ops.extend(surface_operations(writes).expect("init ops"));
        }
    }
    apply_ops(&mut player, init_ops);

    let home_inst = record.stack()[0].instance;
    let go_bounds = find_bounds_by_name(&player, "go_btn").expect("go_btn");
    let go_id = tap_created_id(&mut player, go_bounds[0] + 60.0, go_bounds[1] + 22.0);
    let go_ev = surface_press_heard(&plan, &view, home_comp, home_inst, &PressReport { target: PressTarget::Created(go_id), path: &[] })
        .expect("go press");
    let (record, view, push_fx) = step_client(&plan, record, view, 10, go_ev);
    let mut push_ops = Vec::new();
    for fx in &push_fx {
        if let Effect::Scene { writes, .. } = fx {
            push_ops.extend(surface_operations(writes).expect("push ops"));
        }
    }
    apply_ops(&mut player, push_ops);

    let detail_inst = record.stack()[1].instance;
    let detail_iv = view.of(detail_inst).expect("Detail InstanceView");
    let detail_root_id = detail_iv.state.as_ref().unwrap().made_with.unwrap();
    let root_opacity = |p: &EnginePlayer| -> f32 {
        let slot = p.scene.command_slot(detail_root_id).expect("slot");
        p.scene.transforms.opacity[slot as usize]
    };

    // Authored opacity is 0.8; scaling by 0.0 -> 0.5 -> 1.0 yields 0.0 -> 0.4 -> 0.8.
    assert!((root_opacity(&player) - 0.8).abs() < 0.01);
    for (factor, expected) in [(0.0f32, 0.0f32), (0.5, 0.4), (1.0, 0.8)] {
        let ops = nux_scene_driver::surface_opacity_operations(&plan, detail_comp, detail_iv, factor).expect("opacity ops");
        apply_ops(&mut player, ops);
        let got = root_opacity(&player);
        assert!(
            (got - expected).abs() < 0.01,
            "factor {factor} expected opacity {expected}, got {got}"
        );
    }

    // Excluding a live view that owns detail_iv's base (simulating a back-carried root)
    // produces zero opacity ops and leaves opacity unchanged.
    let mut cloned_iv = detail_iv.clone();
    cloned_iv.instance = Instance(999);
    let skipped = nux_scene_driver::surface_opacity_operations_excluding(&plan, detail_comp, &cloned_iv, &view, 0.0)
        .expect("excluding ops");
    assert!(skipped.is_empty(), "roots still owned by a surviving row must be excluded from exit fade");
}

/// UNIV-8345 r3 (P1 + P2 #1): Dynamic root `opacity=alpha` (`alpha = 0.5`)
/// preserves `0.5` across `surface_opacity_operations` settle (NOT `1.0`), and
/// `surface_flight_boxes` + `surface_begin_flights_operations` +
/// `surface_step_flights_operations` + `surface_end_flights_operations` animate
/// a non-carried `box id="hero"` (`64x64` -> `320x320`) smoothly on a real
/// empty-surface `EnginePlayer`.
#[test]
fn empty_surface_dynamic_opacity_and_shared_element_flight_operations() {
    const SRC: &str = r##"routes nav
  home "/"
  detail "/detail"

event client started()

component App
  on started
    open_home
  action open_home
    nav = push(nav, path("home"))
  action open_detail
    nav = push(nav, path("detail"))
  view
    for e in stack(nav) key=e.id
      if e.name == "home"
        Home(go=open_detail) presentation="cover"
      if e.name == "detail"
        Detail presentation="custom"

component Home
  props
    go: action
  view
    column width=390 height=844 padding=20 gap=16 background-color="#ffffff"
      box id="hero" shared-element="hero" width=64 height=64 background-color="#ff6600"
      button id="go_btn" width=120 height=44 press=go background-color="#2563eb"
        text "Go" color="#ffffff"

component Detail
  state alpha = 0.5
  view
    column width=390 height=844 padding=20 gap=16 opacity=alpha background-color="#111827"
      box id="hero" shared-element="hero" width=320 height=320 background-color="#00cc66"
"##;
    let files = [("main.pr", SRC)];
    let (plan, _names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("r3 fixture refused: {}", refused.text(&files)));
    assert!(scene.file.is_empty());
    let home_comp = common::component_by_name(&plan, "Home");
    let detail_comp = common::component_by_name(&plan, "Detail");

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let mut file = EngineFile::new_empty(WIDTH, HEIGHT).expect("empty file");
    register_build_assets(&mut file, &mut factory, &scene.assets, None).expect("register fonts");
    let mut player = file.instantiate(0).expect("artboard");
    player.set_layout_size(WIDTH, HEIGHT).expect("layout size");

    let (record, view, init_fx) = begin_started(&plan);
    let mut init_ops = Vec::new();
    for fx in &init_fx {
        if let Effect::Scene { writes, .. } = fx {
            init_ops.extend(surface_operations(writes).expect("init ops"));
        }
    }
    apply_ops(&mut player, init_ops);

    let home_inst = record.stack()[0].instance;
    let go_bounds = find_bounds_by_name(&player, "go_btn").expect("go_btn");
    let go_id = tap_created_id(&mut player, go_bounds[0] + 60.0, go_bounds[1] + 22.0);
    let go_ev = surface_press_heard(&plan, &view, home_comp, home_inst, &PressReport { target: PressTarget::Created(go_id), path: &[] })
        .expect("go press");
    let (record, view, push_fx) = step_client(&plan, record, view, 10, go_ev);
    let mut push_ops = Vec::new();
    for fx in &push_fx {
        if let Effect::Scene { writes, .. } = fx {
            push_ops.extend(surface_operations(writes).expect("push ops"));
        }
    }
    apply_ops(&mut player, push_ops);

    let home_iv = view.of(home_inst).expect("Home iv");
    let detail_inst = record.stack()[1].instance;
    let detail_iv = view.of(detail_inst).expect("Detail iv");
    let detail_root_id = detail_iv.state.as_ref().unwrap().made_with.unwrap();

    // P2 #1: dynamic `opacity=alpha` (`alpha = 0.5`) scales 0.0 -> 0.25 -> 0.5 and settles at 0.5!
    let root_opacity = |p: &EnginePlayer| -> f32 {
        let slot = p.scene.command_slot(detail_root_id).expect("slot");
        p.scene.transforms.opacity[slot as usize]
    };
    for (factor, expected) in [(0.0f32, 0.0f32), (0.5, 0.25), (1.0, 0.5)] {
        let ops = nux_scene_driver::surface_opacity_operations(&plan, detail_comp, detail_iv, factor).expect("opacity ops");
        apply_ops(&mut player, ops);
        let got = root_opacity(&player);
        assert!((got - expected).abs() < 0.01, "dynamic alpha=0.5 factor={factor} expected {expected}, got {got}");
    }

    // P1: `surface_flight_boxes` matches Home's `hero` (64x64) and Detail's `hero` (320x320).
    let home_flights = nux_scene_driver::surface_flight_boxes(&plan, home_comp, home_iv);
    let detail_flights = nux_scene_driver::surface_flight_boxes(&plan, detail_comp, detail_iv);
    assert_eq!(home_flights.len(), 1, "Home must report 1 flight box: {home_flights:?}");
    assert_eq!(detail_flights.len(), 1, "Detail must report 1 flight box: {detail_flights:?}");
    assert_eq!(home_flights[0].0, "hero");
    assert_eq!(detail_flights[0].0, "hero");
    let (home_hero_id, detail_hero_id) = (home_flights[0].1, detail_flights[0].1);
    assert_ne!(home_hero_id, detail_hero_id);

    let drawn_size = |p: &EnginePlayer, id: u64| -> (f32, f32) {
        let slot = p.scene.command_slot(id).expect("slot");
        let b = common::world_bounds(&p.scene, slot).expect("world bounds");
        (b[2], b[3])
    };

    let (d_lw, d_lh) = drawn_size(&player, detail_hero_id);
    assert!((d_lw - 320.0).abs() < 0.5 && (d_lh - 320.0).abs() < 0.5);

    // Wake Home (which nux-machine put to sleep when Detail was pushed) so both
    // endpoints are active layout participants for `BeginFlights`.
    let wake_home = nux_scene_driver::surface_sleep_operations(&plan, home_comp, home_iv, false).expect("wake home");
    apply_ops(&mut player, wake_home);

    let live_objects = |p: &EnginePlayer| p.scene.alive_node_count();
    let before_flight_objects = live_objects(&player);
    let home_root = nux_scene_driver::surface_row_root(&plan, home_comp, home_iv);
    let detail_root = nux_scene_driver::surface_row_root(&plan, detail_comp, detail_iv);
    let root_opacity = (
        home_root.map_or(1.0, |(_, a)| a),
        detail_root.map_or(1.0, |(_, a)| a),
    );
    let copies = vec![
        nux_scene_driver::SurfaceFlightCopy {
            record_id: 100_001,
            key: 1,
            size_mode: primer_plan::FlightSizeMode::Layout,
            element_id: home_hero_id,
            from_id: home_hero_id,
            to_id: detail_hero_id,
            anchor_id: detail_hero_id,
            from_row_root: home_root.map(|(r, _)| r),
            to_row_root: detail_root.map(|(r, _)| r),
            fade: (1.0, 0.0),
            root_opacity,
            held_under_upper_fade: None,
            corners: None,
        },
        nux_scene_driver::SurfaceFlightCopy {
            record_id: 100_002,
            key: 2,
            size_mode: primer_plan::FlightSizeMode::Layout,
            element_id: detail_hero_id,
            from_id: home_hero_id,
            to_id: detail_hero_id,
            anchor_id: detail_hero_id,
            from_row_root: home_root.map(|(r, _)| r),
            to_row_root: detail_root.map(|(r, _)| r),
            fade: (0.0, 1.0),
            root_opacity,
            held_under_upper_fade: None,
            corners: None,
        },
    ];
    let lifted_size = |p: &EnginePlayer, id: u64| -> (f32, f32) {
        let slot = p.scene.command_slot(id).expect("slot");
        assert!(
            p.scene.flights.is_surface_lifted(NodeIdx(slot)),
            "expected slot {slot} (id {id}) to be lifted by active surface flight"
        );
        let b = common::world_bounds(&p.scene, slot).expect("lifted world bounds");
        (b[2], b[3])
    };

    let ops_begin = nux_scene_driver::surface_begin_flights_operations(&copies).expect("begin flights");
    apply_ops(&mut player, ops_begin);
    let (w0, h0) = lifted_size(&player, detail_hero_id);
    assert!((w0 - 64.0).abs() < 0.5 && (h0 - 64.0).abs() < 0.5, "t=0 expected 64x64, got ({w0}, {h0})");

    let ops_mid = nux_scene_driver::surface_step_flights_operations(&copies, 0.5).expect("t=0.5");
    apply_ops(&mut player, ops_mid);
    let (wm, hm) = lifted_size(&player, detail_hero_id);
    assert!((wm - 192.0).abs() < 0.5 && (hm - 192.0).abs() < 0.5, "t=0.5 expected 192x192, got ({wm}, {hm})");

    let ops_end = nux_scene_driver::surface_end_flights_operations(&[copies[0].record_id, copies[1].record_id]).expect("end flights");
    apply_ops(&mut player, ops_end);
    let (wr, hr) = drawn_size(&player, detail_hero_id);
    assert!((wr - 320.0).abs() < 0.5 && (hr - 320.0).abs() < 0.5, "restored expected 320x320, got ({wr}, {hr})");
    assert_eq!(live_objects(&player), before_flight_objects, "EndFlights + Drop must leave zero leaked LiveFlight objects");
}
