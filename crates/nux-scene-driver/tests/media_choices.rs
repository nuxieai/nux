//! Headless real-engine regression tests for Level-2 multi-choice publish-time
//! `nuxie/media` `image` elements (UNIV-8278 P1 #2):
//!
//! Each choice of a multi-choice `image <expr>` is wrapped in its own child
//! `LayoutComponent` holding a single `ImageBase` + `LayoutParticipantBase`, so
//! `LayoutComponent::css_picture_host()` recognizes every choice as a replaced
//! element and computes intrinsic sizing and aspect ratio identically to a
//! single static `image` across:
//! 1. Unsized `image` (natural width x height).
//! 2. Width-only `image width=320` (height computed from natural aspect ratio).
//! 3. Height-only `image height=80` (width computed from natural aspect ratio).
//! 4. Both axes explicit (`width=200 height=100` with `fit="cover"` and `fit="contain"`).
//! 5. Live state switching between a 200x100 landscape picture and a 100x200
//!    portrait picture, updating both rendered frame and laid-out intrinsic size.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{
    Asset, AssetKind, Header, ResolvedMedia, Scene, check_in_with_media, compile_with_scene_in,
    emit_for_host,
};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{On, Plan, SceneNames, Value};
use nux_scene_driver::{Operation, surface_operations};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EngineStepInput, EngineWriter,
};
use nux_render_api::{PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "media-choices", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

const MULTI_CHOICE_SOURCE: &str = "\
use picture, Picture from \"nuxie/media\"

routes nav
  home \"/\"

event client opened()

component App
  state kind: enum<\"landscape\", \"portrait\"> = \"landscape\"
  resource hero = picture(model=\"xai/grok-imagine-image-2.0\", prompt=kind == \"landscape\" ? \"wide landscape\" : \"tall portrait\")

  on opened
    open

  action open
    nav = push(nav, path(\"home\"))

  action swap
    kind = kind == \"landscape\" ? \"portrait\" : \"landscape\"

  view
    for e in stack(nav) key=e.id
      Page(hero=hero.address, swap=swap)

component Page
  props
    hero: string
    swap: action

  view
    column width=\"100%\" height=\"100%\"
      row
        image hero id=\"natural_row\"
      image hero id=\"natural_col\"
      image hero id=\"wide\" width=320
      row
        image hero id=\"tall\" height=80
      image hero id=\"cover_box\" width=200 height=100 fit=\"cover\"
      image hero id=\"contain_box\" width=200 height=100 fit=\"contain\"
      button id=\"swap\" press=swap
        text \"Swap\"
";

fn single_image_oracle_source(path: &str) -> String {
    format!(
        "\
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
  view
    column width=\"100%\" height=\"100%\"
      row
        image \"{path}\" id=\"natural_row\"
      image \"{path}\" id=\"natural_col\"
      image \"{path}\" id=\"wide\" width=320
      row
        image \"{path}\" id=\"tall\" height=80
      image \"{path}\" id=\"cover_box\" width=200 height=100 fit=\"cover\"
      image \"{path}\" id=\"contain_box\" width=200 height=100 fit=\"contain\"
"
    )
}

/// Valid PNG signature + IHDR chunk carrying `width` by `height` pixels.
fn png(width: u32, height: u32) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(13u32.to_be_bytes());
    bytes.extend(b"IHDR");
    bytes.extend(width.to_be_bytes());
    bytes.extend(height.to_be_bytes());
    bytes.extend([8, 6, 0, 0, 0]);
    bytes.extend([0, 0, 0, 0]);
    bytes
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
                self.pending.extend(surface_operations(writes).expect("surface operations"));
            }
        }
    }

    fn top(&self) -> (Instance, primer_plan::ComponentId) {
        let stacked = self.record.as_ref().expect("record").stack();
        let top = stacked.last().expect("presented component");
        let comp = match top.shown {
            nux_machine::Shown::Route(r) => self.plan.tables().routes[r.0 as usize].component,
            nux_machine::Shown::Entry(e) => self.plan.tables().stack_routes[e.0 as usize].component,
        };
        (top.instance, comp)
    }

    fn tap_button(&mut self, id: &str) {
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
    fn open(plan: Plan, names: SceneNames, scene: Scene, pictures: Vec<(String, Vec<u8>)>) -> Self {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let file = common::open_empty_file(400.0, 1000.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                SceneAsset::Picture { path, .. } => {
                    let bytes = pictures
                        .iter()
                        .find(|(held, _)| held == path)
                        .map(|(_, b)| b.clone())
                        .unwrap_or_else(|| panic!("missing picture bytes for {path}"));
                    common::AssetBytes::Owned(bytes)
                }
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
        player.set_driver(Some(Box::new(Driver { state: state.clone() })));
        let mut played = Self { factory, _file: file, player, state };
        played.step_frame();
        played
    }

    fn step_frame(&mut self) {
        self.player.step(&EngineStepInput::default()).expect("engine player step");
    }

    fn tap(&mut self, id: &str) {
        self.state.borrow_mut().tap_button(id);
        self.step_frame();
    }

    fn size(&self, id: &str) -> [f32; 2] {
        let rect = common::layout_rect_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no LayoutComponent with id {id:?}"));
        [rect[2], rect[3]]
    }

    fn drawn_images(&mut self) -> Vec<String> {
        let stream = common::draw_stream_with_factory(&mut self.player, &mut self.factory);
        stream
            .lines()
            .filter(|line| line.starts_with("drawImage"))
            .map(str::to_owned)
            .collect()
    }
}

fn near(actual: [f32; 2], expected: [f32; 2]) -> bool {
    (actual[0] - expected[0]).abs() < 0.5 && (actual[1] - expected[1]).abs() < 0.5
}

fn open_single_oracle(path: &str, width: u32, height: u32) -> Played {
    let source = single_image_oracle_source(path);
    let files = [("main.pr", source.as_str())];
    let assets = [Asset { path, kind: AssetKind::Picture { width, height }, bytes: 33 }];
    let (plan, names, scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    Played::open(plan, names, scene, vec![(path.to_owned(), png(width, height))])
}

#[test]
fn multi_choice_image_matches_single_image_intrinsic_sizing_and_live_switches() {
    let files = [("main.pr", MULTI_CHOICE_SOURCE)];
    let discovered = check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    assert_eq!(discovered.media_steps.len(), 2);
    let landscape_step = discovered
        .media_steps
        .iter()
        .find(|s| s.key == "hero/landscape")
        .expect("landscape step");
    let portrait_step = discovered
        .media_steps
        .iter()
        .find(|s| s.key == "hero/portrait")
        .expect("portrait step");
    let resolved = [
        ResolvedMedia {
            recipe: &landscape_step.recipe,
            chosen: "sha256:1111111111111111111111111111111111111111111111111111111111111111",
            path: ".nuxie/media/landscape.png",
            width: 200,
            height: 100,
            bytes: 33,
            duration_ms: 0,
            poster: None,
        },
        ResolvedMedia {
            recipe: &portrait_step.recipe,
            chosen: "sha256:2222222222222222222222222222222222222222222222222222222222222222",
            path: ".nuxie/media/portrait.png",
            width: 100,
            height: 200,
            bytes: 33,
            duration_ms: 0,
            poster: None,
        },
    ];
    let checked = check_in_with_media(&files, &[], &[], &resolved, "main")
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|refused| panic!("{}", refused.text(&files)));

    let pictures = vec![
        (".nuxie/media/landscape.png".to_owned(), png(200, 100)),
        (".nuxie/media/portrait.png".to_owned(), png(100, 200)),
    ];
    let mut multi = Played::open(host.plan, host.names, host.scene, pictures);
    let landscape_oracle = open_single_oracle("assets/landscape.png", 200, 100);
    let portrait_oracle = open_single_oracle("assets/portrait.png", 100, 200);

    let ids = ["natural_row", "natural_col", "wide", "tall", "cover_box", "contain_box"];

    // 1. Initial state (`kind == "landscape"`, natural 200x100):
    assert!(near(multi.size("natural_row"), [200.0, 100.0]), "natural_row: {:?}", multi.size("natural_row"));
    assert!(near(multi.size("wide"), [320.0, 160.0]), "wide: {:?}", multi.size("wide"));
    assert!(near(multi.size("tall"), [160.0, 80.0]), "tall: {:?}", multi.size("tall"));
    assert!(near(multi.size("cover_box"), [200.0, 100.0]), "cover_box: {:?}", multi.size("cover_box"));
    assert!(near(multi.size("contain_box"), [200.0, 100.0]), "contain_box: {:?}", multi.size("contain_box"));
    for id in ids {
        assert!(
            near(multi.size(id), landscape_oracle.size(id)),
            "landscape mismatch on {id}: multi={:?}, single_oracle={:?}",
            multi.size(id),
            landscape_oracle.size(id)
        );
    }
    let drawn_before = multi.drawn_images();
    assert_eq!(drawn_before.len(), ids.len(), "one active image drawn per element: {drawn_before:#?}");

    // 2. Live state switch to `kind == "portrait"` (natural 100x200):
    multi.tap("swap");
    assert!(near(multi.size("natural_row"), [100.0, 200.0]), "portrait natural_row: {:?}", multi.size("natural_row"));
    assert!(near(multi.size("wide"), [320.0, 640.0]), "portrait wide: {:?}", multi.size("wide"));
    assert!(near(multi.size("tall"), [40.0, 80.0]), "portrait tall: {:?}", multi.size("tall"));
    assert!(near(multi.size("cover_box"), [200.0, 100.0]), "portrait cover_box: {:?}", multi.size("cover_box"));
    assert!(near(multi.size("contain_box"), [200.0, 100.0]), "portrait contain_box: {:?}", multi.size("contain_box"));
    for id in ids {
        assert!(
            near(multi.size(id), portrait_oracle.size(id)),
            "portrait mismatch on {id}: multi={:?}, single_oracle={:?}",
            multi.size(id),
            portrait_oracle.size(id)
        );
    }
    let drawn_after = multi.drawn_images();
    assert_eq!(drawn_after.len(), ids.len(), "one active image drawn per element after swap: {drawn_after:#?}");
    assert_ne!(drawn_before, drawn_after, "rendered drawImage calls must change when swapping landscape -> portrait");
}
