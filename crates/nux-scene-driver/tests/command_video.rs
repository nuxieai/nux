//! Headless real-engine tests for command-created `video` elements
//! (lifting `SceneFileGate::Video`, UNIV-7604 / UNIV-8236): compiles Nux
//! programs with `video` elements in created `if` arms and unartboarded placed
//! components, runs them through `nux-machine` + `nux-scene-driver` +
//! `nux-engine`, and proves:
//! 1. Command-created `Video` elements match expected layout bounds (explicit,
//!    intrinsic, width-only aspect ratio), playback settings (`autoplay`,
//!    `muted`, `loop`, `fit`), poster image attachment, live video listing,
//!    video asset referencer tracking, and recorded draw stream (both poster
//!    and presented decoded frame).
//! 2. Dropping a conditional arm or placed component holding a command-created
//!    `Video` removes it from live videos, bumps the scene revision, and
//!    detaches its video asset referencers; toggling back on re-creates it
//!    cleanly.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Asset, AssetKind, Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{ArmRoute, On, Plan, RowId, SceneNames, Value};
use nux_scene_driver::{Operation, surface_operations};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EngineStepInput, EngineWriter,
    ImageFit, NodeIdx, NodeKind, VideoDecoderAction, VideoId, VideoPlaybackState,
};
use nux_render_api::{Factory, PersistentFactory, RecordingFactory};

const HEADER: Header<'static> = Header { app: "app", experience: "command-video", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");
const HERO: Asset<'static> = Asset {
    path: "assets/hero.png",
    kind: AssetKind::Picture { width: 1200, height: 600 },
    bytes: 1024,
};
const INTRO: Asset<'static> = Asset {
    path: "assets/intro.mp4",
    kind: AssetKind::Video { width: 320, height: 180 },
    bytes: 4096,
};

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
        let view = View { environment: Environment::default(), ..View::default() };
        let mut state = Self {
            plan,
            names,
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

struct PlayedVideo {
    factory: PersistentFactory<RecordingFactory>,
    _file: EngineFile,
    player: EnginePlayer,
    state: Rc<RefCell<MachineState>>,
}

impl PlayedVideo {
    fn open(plan: Plan, names: SceneNames, scene: Scene) -> Self {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let hero_png = common::fake_png(1200, 600);
        let file = common::open_empty_file(400.0, 800.0, &scene.assets, &mut factory, None, |asset| {
            match asset {
                SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                    common::AssetBytes::Bytes(FONT)
                }
                SceneAsset::Picture { .. } => common::AssetBytes::Owned(hero_png.clone()),
                SceneAsset::Video { .. } => common::AssetBytes::Bytes(b"ftypmp42"),
                _ => common::AssetBytes::Skip,
            }
        });
        let mut player = file.instantiate(0).expect("empty surface artboard 0");
        let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
        player.set_driver(Some(Box::new(Driver { state: state.clone() })));
        player.step(&EngineStepInput::default()).expect("initial step");
        Self { factory, _file: file, player, state }
    }

    fn step_frame(&mut self) -> String {
        self.player.step(&EngineStepInput::default()).expect("step");
        self.draw_stream()
    }

    fn draw_stream(&mut self) -> String {
        common::draw_stream_with_factory(&mut self.player, &mut self.factory)
            .lines()
            .filter(|line| *line != "transform matrix=[1,0,0,1,0,0]")
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn tap(&mut self, id: &str) -> String {
        self.state.borrow_mut().tap_button(id);
        self.step_frame()
    }

    fn bounds(&self, id: &str) -> [f32; 4] {
        common::bounds_by_name(&self.player.scene, id)
            .unwrap_or_else(|| panic!("no live LayoutComponent named {id:?}"))
    }

    fn revision(&self) -> u64 {
        self.player.scene.revision()
    }

    /// Live `VideoId`s in scene preorder traversal order.
    fn videos(&self) -> Vec<VideoId> {
        let scene = &self.player.scene;
        let mut out = Vec::new();
        let mut stack = vec![0u32];
        while let Some(slot) = stack.pop() {
            let node = NodeIdx(slot);
            if !scene.tree.is_idx_alive(node) {
                continue;
            }
            if scene.tree.kind(node) == NodeKind::Video {
                let vid = VideoId(scene.tree.payload(node));
                if scene.videos.video(vid).is_some() {
                    out.push(vid);
                }
            }
            for child in scene.node_children(slot).into_iter().rev() {
                stack.push(child);
            }
        }
        out
    }

    fn video_summaries(&self) -> Vec<(bool, bool, bool, bool, bool, bool, ImageFit)> {
        self.videos()
            .into_iter()
            .map(|vid| {
                let v = self.player.scene.videos.video(vid).expect("live video");
                let has_poster = self.player.scene.videos.has_poster_image(vid);
                (v.autoplay != 0, v.muted, v.looping, v.wants_play(), v.paused, has_poster, v.fit)
            })
            .collect()
    }

    fn video_asset_referencer_count(&self) -> usize {
        self.player
            .scene
            .videos
            .live_videos()
            .filter(|(_, v)| v.asset_id != u32::MAX)
            .count()
    }
}

fn all_near(a: [f32; 4], b: [f32; 4]) -> bool {
    a.into_iter().zip(b).all(|(x, y)| (x - y).abs() < 0.5)
}

#[test]
fn command_created_video_in_if_arm_matches_scene_file_and_cleans_up_on_drop() {
    let page = "\
component Page
  state shown = true

  action toggle
    shown = not shown

  view
    column width=400 height=800
      button press=toggle id=\"toggle\" height=40
        text \"Toggle\"
      if shown
        column id=\"videos\"
          video \"assets/intro.mp4\" id=\"waiting\" width=320 height=180
          video \"assets/intro.mp4\" id=\"playing\" poster=\"assets/hero.png\" autoplay=true muted=true loop=true fit=\"cover\" width=320 height=180
          row
            video \"assets/intro.mp4\" id=\"intrinsic\"
          row
            video \"assets/intro.mp4\" id=\"ratio\" width=160
      text \"After\" id=\"below\"
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page)];
    let assets = [HERO, INTRO];

    let (cmd_plan, cmd_names, cmd_scene) =
        compile_with_scene_in(&files, &assets, &[], "main", &HEADER).expect("command compile");

    assert!(
        cmd_plan.tables().arms.iter().all(|arm| arm.route == ArmRoute::Created),
        "video arm takes Created route"
    );

    let mut cmd_played = PlayedVideo::open(cmd_plan, cmd_names, cmd_scene);
    assert!(cmd_played.revision() > 0, "creating command Video must bump scene revision");

    // 1. Bounds across explicit, poster/autoplay, intrinsic, width-only ratio, and sibling below.
    assert!(
        all_near(cmd_played.bounds("waiting"), [0.0, 40.0, 320.0, 180.0]),
        "{:?}",
        cmd_played.bounds("waiting")
    );
    assert!(
        all_near(cmd_played.bounds("playing"), [0.0, 220.0, 320.0, 180.0]),
        "{:?}",
        cmd_played.bounds("playing")
    );
    assert!(
        all_near(cmd_played.bounds("intrinsic"), [0.0, 400.0, 320.0, 180.0]),
        "{:?}",
        cmd_played.bounds("intrinsic")
    );
    assert!(
        all_near(cmd_played.bounds("ratio"), [0.0, 580.0, 160.0, 90.0]),
        "{:?}",
        cmd_played.bounds("ratio")
    );
    assert!((cmd_played.bounds("below")[1] - 670.0).abs() < 0.5, "{:?}", cmd_played.bounds("below"));

    // 2. Live video listing, settings, poster attachment, and video asset referencers.
    assert_eq!(cmd_played.videos().len(), 4);
    let expected_summaries = [
        (false, false, false, false, true, false, ImageFit::Fill),
        (true, true, true, true, false, true, ImageFit::Cover),
        (false, false, false, false, true, false, ImageFit::Fill),
        (false, false, false, false, true, false, ImageFit::Fill),
    ];
    assert_eq!(cmd_played.video_summaries(), expected_summaries);
    assert_eq!(cmd_played.video_asset_referencer_count(), 4);

    // 3. Recorded poster draw stream produces draw commands.
    let cmd_poster_stream = cmd_played.step_frame();
    assert!(!cmd_poster_stream.is_empty(), "poster frame draws");

    // 4. Presenting a decoded video frame on `playing` switches it to Playing.
    let frame_bytes = common::fake_png(320, 180);
    let cmd_frame = cmd_played.factory.decode_image(&frame_bytes).expect("cmd frame");
    let playing_id = cmd_played.videos()[1];
    {
        let generation = cmd_played.player.scene.videos.video(playing_id).unwrap().seek_generation;
        let (actions, generation, _) = cmd_played
            .player
            .scene
            .videos
            .step_host_observation(playing_id, 1, generation, 4.0)
            .expect("opened observation")
            .expect("live video");
        assert!(actions.contains(&VideoDecoderAction::Play), "autoplay emits Play: {actions:?}");
        cmd_played
            .player
            .scene
            .videos
            .step_host_observation(playing_id, 2, generation, 0.0)
            .expect("playing observation")
            .expect("live video");
        assert_eq!(
            cmd_played.player.scene.videos.present_host_frame(playing_id, generation, 0.25, || {
                Ok(Rc::from(cmd_frame))
            }),
            Ok(Some(true))
        );
        let v = cmd_played.player.scene.videos.video(playing_id).unwrap();
        assert!(v.frame_image.is_some());
        assert_eq!(v.state, VideoPlaybackState::Playing);
    }
    let cmd_play_stream = cmd_played.step_frame();
    assert!(!cmd_play_stream.is_empty(), "playing video frame draws");

    // 5. Toggling `shown = false` drops the command-created Videos, bumps revision,
    //    leaves live videos empty, and detaches all video asset referencers.
    let rev_before_drop = cmd_played.revision();
    let _cmd_hidden_stream = cmd_played.tap("toggle");
    let rev_after_drop = cmd_played.revision();
    assert!(rev_after_drop > rev_before_drop, "dropping command Video must bump scene revision");
    assert!(cmd_played.videos().is_empty(), "dropped command Videos must leave live videos");
    assert_eq!(
        cmd_played.video_asset_referencer_count(),
        0,
        "dropped Videos must detach video asset referencers"
    );
    assert!(
        (cmd_played.bounds("below")[1] - 40.0).abs() < 0.5,
        "below collapses cleanly: {:?}",
        cmd_played.bounds("below")
    );

    // 6. Toggling `shown = true` re-creates all 4 Videos cleanly.
    let rev_before_recreate = cmd_played.revision();
    let _ = cmd_played.tap("toggle");
    let rev_after_recreate = cmd_played.revision();
    assert!(
        rev_after_recreate > rev_before_recreate,
        "re-creating command Video must bump scene revision"
    );
    assert_eq!(cmd_played.videos().len(), 4);
    assert_eq!(cmd_played.video_asset_referencer_count(), 4);
    assert_eq!(cmd_played.video_summaries(), expected_summaries);
    assert!((cmd_played.bounds("below")[1] - 670.0).abs() < 0.5, "{:?}", cmd_played.bounds("below"));
}

#[test]
fn placed_made_component_holding_video_emits_assets_and_cleans_up_on_drop() {
    let page = "\
use ClipCard from \"clip\"

component Page
  state open = true

  action toggle
    open = not open

  view
    column width=400 height=800
      button press=toggle id=\"toggle\" height=40
        text \"Toggle\"
      if open
        ClipCard
      text \"Tail\" id=\"tail\"
";
    let clip = "\
component ClipCard
  view
    box id=\"card\" padding=8
      video \"assets/intro.mp4\" id=\"card_video\" poster=\"assets/hero.png\" autoplay=true muted=true loop=true fit=\"cover\" width=240 height=135
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page), ("clip.pr", clip)];
    let assets = [HERO, INTRO];

    let (plan, names, scene) =
        compile_with_scene_in(&files, &assets, &[], "main", &HEADER).expect("components made compile");
    let t = plan.tables();
    let page_id = (0..t.components.len())
        .map(|i| primer_plan::ComponentId(u32::try_from(i).unwrap()))
        .find(|c| t.string(t.components[c.index()].name) == Some("Page"))
        .expect("Page component");
    let clip_id = (0..t.components.len())
        .map(|i| primer_plan::ComponentId(u32::try_from(i).unwrap()))
        .find(|c| t.string(t.components[c.index()].name) == Some("ClipCard"))
        .expect("ClipCard component");
    assert!(scene.file.is_empty(), "Stage 8 emits zero .riv bytes for command-made video views");
    assert!(scene.addresses.component(page_id).is_none(), "ClipCard is placed with no host");
    assert!(
        t.arms.iter().any(|arm| arm.is_placed()
            && matches!(arm.shows, primer_plan::Shows::Component { component, .. } if component == clip_id)),
        "ClipCard use arm is placed"
    );
    assert!(
        t.arms.iter().all(|arm| arm.route == ArmRoute::Created),
        "placed ClipCard arm takes Created route"
    );

    let mut played = PlayedVideo::open(plan, names, scene);
    assert!(played.revision() > 0, "placed ClipCard video bumps scene revision");
    assert_eq!(played.videos().len(), 1);
    assert_eq!(played.video_asset_referencer_count(), 1);
    assert_eq!(
        played.video_summaries(),
        [(true, true, true, true, false, true, ImageFit::Cover)]
    );
    assert!(
        all_near(played.bounds("card_video"), [8.0, 48.0, 240.0, 135.0]),
        "{:?}",
        played.bounds("card_video")
    );
    assert!((played.bounds("tail")[1] - 191.0).abs() < 0.5, "{:?}", played.bounds("tail"));

    let rev1 = played.revision();
    played.tap("toggle");
    assert!(played.revision() > rev1, "dropping placed ClipCard video bumps scene revision");
    assert!(played.videos().is_empty(), "dropped placed ClipCard video leaves live videos");
    assert_eq!(played.video_asset_referencer_count(), 0);
    assert!((played.bounds("tail")[1] - 40.0).abs() < 0.5, "{:?}", played.bounds("tail"));

    let rev2 = played.revision();
    played.tap("toggle");
    assert!(played.revision() > rev2, "re-creating placed ClipCard video bumps scene revision");
    assert_eq!(played.videos().len(), 1);
    assert_eq!(played.video_asset_referencer_count(), 1);
    assert!(
        all_near(played.bounds("card_video"), [8.0, 48.0, 240.0, 135.0]),
        "{:?}",
        played.bounds("card_video")
    );
}

/// Regression for UNIV-8326 #3: on an empty command-built surface (zero `.riv`
/// bytes), `SceneAsset::Video` carries declared intrinsic `(width, height)` so
/// a `320x180` video with `width=320` and omitted `height` lays out at
/// `320x180` before any video frame decodes (never `320x320` square).
#[test]
fn empty_surface_video_uses_declared_intrinsic_dimensions_before_frame_decode() {
    let page = "\
component Page
  view
    column width=400 height=800
      video \"assets/intro.mp4\" id=\"clip\" autoplay=true muted=true width=320
      text \"After\" id=\"after\"
";
    let files = [("main.pr", MAIN_NUX), ("page.pr", page)];
    let assets = [INTRO];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &assets, &[], "main", &HEADER).expect("video compiles");
    assert!(scene.file.is_empty(), "empty-surface build emits zero .riv bytes");
    assert!(
        scene.assets.contains(&SceneAsset::Video {
            path: "assets/intro.mp4".to_owned(),
            width: 320,
            height: 180,
        }),
        "SceneAsset::Video must carry declared 320x180 intrinsic dimensions: {:?}",
        scene.assets
    );
    let played = PlayedVideo::open(plan, names, scene);
    let bounds = played.bounds("clip");
    assert!(
        all_near(bounds, [0.0, 0.0, 320.0, 180.0]),
        "320x180 video with omitted height must lay out at 320x180 before frame decode, got {bounds:?}"
    );
    let after = played.bounds("after");
    assert!(
        (after[1] - 180.0).abs() < 0.5,
        "element after 320x180 video must sit at y=180, got {after:?}"
    );
}

/// End-to-end real-engine verification for UNIV-8051 settled video semantics:
/// - reactive `paused=`, `muted=`, `loop=`, `volume=`, `playback-rate=`, `current-time=`
/// - runtime clamping (`volume` -> `0..=1`, `playback-rate` -> `0.25..=4.0`)
/// - fixed `audio="ambient" | "duck" | "exclusive"` -> `AudioPolicy` `0 | 2 | 3`
/// - tap-to-toggle via `press=` directly on `video`
/// - `surface_video_events_armed` + `surface_video_heard` for `ended`, `pause`,
///   `playing`, `timeupdate(t: number)`, and `durationchange(d: number)`.
#[test]
fn reactive_video_controls_audio_policy_clamping_and_events_end_to_end() {
    let page = r#"
component Page
  state is_paused: boolean = true
  state is_muted: boolean = false
  state is_loop: boolean = false
  state vol: number = 0.6
  state rate: number = 1.5
  state seek_to: number = 0
  state last_time: number = -1
  state last_dur: number = -1
  state ended_count: number = 0
  state pause_count: number = 0
  state play_count: number = 0

  action toggle
    is_paused = not is_paused
  action toggle_mute
    is_muted = not is_muted
  action toggle_loop
    is_loop = not is_loop
  action loud_and_fast
    vol = 2.5
    rate = 9.0
    seek_to = 12.5
  action quiet_and_slow
    vol = -1.0
    rate = 0.05
  action on_ended
    ended_count = ended_count + 1
    is_paused = true
  action on_pause
    pause_count = pause_count + 1
  action on_play
    play_count = play_count + 1
  action on_time(t: number)
    last_time = t
  action on_dur(d: number)
    last_dur = d

  view
    column width=400 height=800
      video "assets/intro.mp4" id="clip" paused=is_paused muted=is_muted loop=is_loop volume=vol audio="duck" playback-rate=rate current-time=seek_to press=toggle ended=on_ended pause=on_pause playing=on_play timeupdate=on_time durationchange=on_dur width=320 height=180
      video "assets/intro.mp4" id="ambient_clip" width=160 height=90
      video "assets/intro.mp4" id="exclusive_clip" audio="exclusive" width=160 height=90
      button id="mute" press=toggle_mute
        text "Mute"
      button id="loop_btn" press=toggle_loop
        text "Loop"
      button id="clamp_hi" press=loud_and_fast
        text "Hi"
      button id="clamp_lo" press=quiet_and_slow
        text "Lo"
      text `${ended_count}:${pause_count}:${play_count}:${last_time}:${last_dur}` id="status"
"#;
    let files = [("main.pr", MAIN_NUX), ("page.pr", page)];
    let assets = [INTRO];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &assets, &[], "main", &HEADER).expect("reactive video compiles");
    let mut played = PlayedVideo::open(plan, names, scene);
    let videos = played.videos();
    assert_eq!(videos.len(), 3, "three videos mounted");

    // Check audio policies: clip="duck"(2), ambient_clip=default "ambient"(0), exclusive_clip="exclusive"(3).
    let clip_id = videos[0];
    let ambient_id = videos[1];
    let exclusive_id = videos[2];
    {
        let clip = played.player.scene.videos.video(clip_id).unwrap();
        let ambient = played.player.scene.videos.video(ambient_id).unwrap();
        let exclusive = played.player.scene.videos.video(exclusive_id).unwrap();
        assert_eq!(clip.audio_policy, 2, "duck -> AudioPolicy::Duck (2)");
        assert!(!clip.wants_play(), "paused=true starts paused");
        assert!(!clip.muted);
        assert!(!clip.looping);
        assert!((clip.volume - 0.6).abs() < 1e-4);
        assert!((clip.playback_rate - 1.5).abs() < 1e-4);
        assert_eq!(ambient.audio_policy, 0, "default ambient -> AudioPolicy::Ambient (0)");
        assert_eq!(exclusive.audio_policy, 3, "exclusive -> AudioPolicy::Exclusive (3)");
    }

    // Tap directly on `video` (`press=toggle`) -> unpauses!
    played.tap("clip");
    let _ = played.player.scene.videos.drain_decoder_actions(clip_id);
    let wants_play_after_tap = played.player.scene.videos.video(clip_id).unwrap().wants_play();
    assert!(wants_play_after_tap, "press=toggle on video must unpause playback");

    // Toggle muted and loop live.
    played.tap("mute");
    played.tap("loop_btn");
    let _ = played.player.scene.videos.drain_decoder_actions(clip_id);
    {
        let v = played.player.scene.videos.video(clip_id).unwrap();
        assert!(v.muted, "reactive muted=true updates live Video.muted");
        assert!(v.looping, "reactive loop=true updates live Video.loop");
        assert!((v.volume - 0.6).abs() < 1e-4, "volume retained while muted=true");
    }

    // Runtime clamping high (`volume=2.5 -> 1.0`, `rate=9.0 -> 4.0`) and seek (`current-time=12.5`).
    played.tap("clamp_hi");
    let actions_hi = played.player.scene.videos.drain_decoder_actions(clip_id);
    {
        let v = played.player.scene.videos.video(clip_id).unwrap();
        assert!((v.volume - 1.0).abs() < 1e-4, "volume clamps to 1.0, got {}", v.volume);
        assert!((v.playback_rate - 4.0).abs() < 1e-4, "playback-rate clamps to 4.0, got {}", v.playback_rate);
    }
    assert!(
        actions_hi.iter().any(|a| matches!(a, VideoDecoderAction::Seek { seconds, .. } if (*seconds - 12.5).abs() < 1e-3)),
        "current-time=12.5 must enqueue VideoDecoderAction::Seek(12.5), got {actions_hi:?}"
    );

    // Runtime clamping low (`volume=-1.0 -> 0.0`, `rate=0.05 -> 0.25`).
    played.tap("clamp_lo");
    let _ = played.player.scene.videos.drain_decoder_actions(clip_id);
    {
        let v = played.player.scene.videos.video(clip_id).unwrap();
        assert!((v.volume - 0.0).abs() < 1e-4, "volume clamps to 0.0, got {}", v.volume);
        assert!((v.playback_rate - 0.25).abs() < 1e-4, "playback-rate clamps to 0.25, got {}", v.playback_rate);
    }

    // Verify `surface_video_events_armed` and `surface_video_heard` on the live `clip` VideoBase.
    let (instance, comp) = played.state.borrow().top();
    let clip_obj = played.state.borrow().names.object(comp, "clip").expect("clip obj");
    let clip_video_created_id = {
        let m = played.state.borrow();
        let iv = m.view.instances.iter().find(|one| one.instance == instance).unwrap();
        let base = iv.state.as_ref().unwrap().made_with.unwrap();
        let t = m.plan.tables();
        let mut found = None;
        for &el in m.plan.instance_content(comp) {
            let objs = t.element_objects_of(el).unwrap();
            if objs.first().and_then(|o| o.object) == Some(clip_obj) {
                let before = m.plan.instance_place(el).unwrap();
                let pos = objs.iter().position(|o| o.kind == nux_scene_driver::VIDEO_TYPE_KEY).unwrap();
                found = Some(base + before + pos as u64);
                break;
            }
        }
        found.expect("clip VideoBase created id")
    };
    {
        let m = played.state.borrow();
        let armed = nux_scene_driver::surface_video_events_armed(
            &m.plan,
            &m.view,
            comp,
            instance,
            nux_scene_driver::SceneTarget::Created(clip_video_created_id),
            &[],
        )
        .expect("armed");
        assert_eq!(
            armed,
            nux_scene_driver::VIDEO_EVENT_ENDED
                | nux_scene_driver::VIDEO_EVENT_PAUSE
                | nux_scene_driver::VIDEO_EVENT_PLAYING
                | nux_scene_driver::VIDEO_EVENT_TIMEUPDATE
                | nux_scene_driver::VIDEO_EVENT_DURATIONCHANGE,
        );
    }
    for ev in [
        nux_scene_driver::VideoEvent::Playing,
        nux_scene_driver::VideoEvent::DurationChange(42.5),
        nux_scene_driver::VideoEvent::TimeUpdate(3.25),
        nux_scene_driver::VideoEvent::Pause,
        nux_scene_driver::VideoEvent::Ended,
    ] {
        let event_kind = {
            let m = played.state.borrow();
            nux_scene_driver::surface_video_heard(
                &m.plan,
                &m.view,
                comp,
                instance,
                nux_scene_driver::SceneTarget::Created(clip_video_created_id),
                ev,
                &[],
            )
            .expect("video event heard")
        };
        played.state.borrow_mut().deliver(event_kind);
    }
    // Confirm the `ended` action updated `is_paused = true` and `ended_count = 1` etc.
    let status_text = {
        let m = played.state.borrow();
        let iv = m.view.instances.iter().find(|one| one.instance == instance).unwrap();
        let status_obj = m.names.object(comp, "status").unwrap();
        let t = m.plan.tables();
        let bindings = t.bindings_of(comp).unwrap();
        let binding_idx = bindings
            .iter()
            .position(|b| b.object == status_obj && t.string(b.key) == Some("text"))
            .unwrap();
        iv.state.as_ref().unwrap().written[binding_idx].clone()
    };
    assert_eq!(status_text, Some(Value::text("1:1:1:3.25:42.5")));
}
