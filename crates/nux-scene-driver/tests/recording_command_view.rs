//! End-to-end real-engine tests for command-built recording artboards
//! (`UNIV-8873`): verifies that `NuxRecording::artboard_plan` emits zero `.riv`
//! bytes, round-trips through `.nuxrec` encoding, instantiates on
//! `EngineFile::new_empty` without `nux_riv_convert` or `nux_binary`, resolves
//! every `NuxRecordingTag::object` to its live `NodeIdx`, preserves sibling
//! order beside nested `use` components and `text-motion`, scrubs `keyframes`
//! forwards and backwards (including ancestor opacity/visibility propagation),
//! interleaves 2D draw layers around device markers, detects `LayerMask`
//! parents, and preserves artboard assets (fonts, images, 3D models).
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

use nux::engine::{
    EngineFile, EnginePlayer, HbFont, InterleavedDrawOp, NodeIdx, ObjectRef,
};
use nux_machine::{
    ComponentView, Environment, Place, Write, component_view, load_plan, made_object_id,
};
use nux_render_api::{Factory, RecordingFactory};
use nux_scene_driver::{
    LAYER_MASK_TYPE_KEY, Operation, SurfaceAssetKind, SurfaceLinearAnimation,
    surface_assets, surface_layer_mask_parents, surface_linear_animation,
    surface_linear_animations, surface_operations,
};
use primer_compile::{Asset, AssetKind, Header, check_in, emit_for_host};
use primer_plan::{ObjectId, Provides, SceneAsset, decode_plan};

const HEADER: Header<'static> =
    Header { app: "app", experience: "recording-command-view", version: 1 };
const FONT: &[u8] = include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

const MAIN_PR: &str = "\
routes nav
  home \"/\"

event client go()

component App
  on go
    open
  action open
    nav = push(nav, path(\"home\"))
  action close
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=close)  presentation=\"cover\"

component Home
  props
    close: action
  view
    column
      text \"Home\" id=\"title\"
      button id=\"close\" press=close
        text \"Close\"

take demo
  event go
  tap \"close\"
  expect ended
";

struct LiveRecordingHost {
    _file: EngineFile,
    player: EnginePlayer,
    plan: primer_plan::Plan,
    component: primer_plan::ComponentId,
    state: ComponentView,
    writes: Vec<Write>,
    animation: Option<SurfaceLinearAnimation>,
    layer_mask_parents: Vec<u64>,
}

impl LiveRecordingHost {
    fn open(recording: &primer_plan::recording::NuxRecording, factory: &mut dyn Factory) -> Self {
        assert!(
            recording.artboard_plan.starts_with(&primer_plan::bytes::PLAN_MAGIC),
            "recording artboard must carry PRMP command-view bytes, never RIVE bytes"
        );
        let tables = decode_plan(&recording.artboard_plan).expect("decode recording plan");
        let plan = load_plan(tables, &Provides::nothing()).expect("load recording plan");
        assert_eq!(
            plan.tables().assets,
            recording.artboard_assets,
            "recording plan asset table must match NuxRecording::artboard_assets"
        );

        let mut file = EngineFile::new_empty(recording.width as f32, recording.height as f32)
            .expect("create empty recording file");
        for spec in surface_assets(&recording.artboard_assets) {
            match spec.kind {
                SurfaceAssetKind::Font => {
                    let font = HbFont::decode(FONT).expect("decode test font");
                    let _ = file.register_font(spec.name, font);
                }
                SurfaceAssetKind::Image => {
                    let img = std::rc::Rc::from(
                        factory
                            .decode_image(&[1, 2, 3, 4])
                            .expect("decode synthetic image"),
                    );
                    let _ = file.register_image_sized(
                        spec.name,
                        img,
                        spec.width as f32,
                        spec.height as f32,
                    );
                }
                SurfaceAssetKind::Model3d | SurfaceAssetKind::Audio => {}
                other => panic!("unexpected unsupported recording asset kind: {other:?}"),
            }
        }

        let env = Environment {
            dark: false,
            text_size: primer_plan::Number::new(16.0).expect("finite text size"),
            ..Environment::default()
        };
        let place = Place {
            width: primer_plan::Number::new(recording.width as f64).expect("recording width"),
            height: primer_plan::Number::new(recording.height as f64).expect("recording height"),
            ..Place::default()
        };
        let (state, _nested, writes) = component_view(
            &plan,
            recording.artboard_component,
            &[],
            &[],
            env,
            place,
        )
        .expect("build command view for recording component");

        let ops = surface_operations(&writes).expect("lower recording writes to surface operations");
        let mut player = file.instantiate(0).expect("instantiate empty recording artboard");
        for op in ops {
            if let Operation::Commands { buffer, .. } = op {
                player
                    .apply_command_buffer(&buffer)
                    .expect("apply recording NXCB command buffer");
            }
        }
        player.refresh_layout();

        let anims = surface_linear_animations(&plan, recording.artboard_component, &state);
        let animation = surface_linear_animation(
            &plan,
            recording.artboard_component,
            &state,
            &recording.keyframes,
        )
        .or_else(|| anims.into_iter().next());
        let layer_mask_parents = surface_layer_mask_parents(&writes);

        Self {
            _file: file,
            player,
            plan,
            component: recording.artboard_component,
            state,
            writes,
            animation,
            layer_mask_parents,
        }
    }

    fn resolve_tag(&self, object: ObjectId) -> Option<NodeIdx> {
        let cmd_id = made_object_id(&self.plan, &self.state, self.component, object)?;
        self.player.scene.resolve_ref(ObjectRef::Id(cmd_id))
    }

    fn scrub(&mut self, t_s: f32) {
        if let Some(anim) = &self.animation {
            assert!(
                self.player
                    .apply_linear_animation_def_at(anim.definition_id, &anim.targets, t_s.max(0.0)),
                "apply_linear_animation_def_at failed for `{}`",
                anim.name
            );
        } else {
            self.player.refresh_layout();
        }
    }

    fn ancestor_visibility_and_opacity(&self, object: ObjectId) -> (bool, f32) {
        let Some(node) = self.resolve_tag(object) else {
            return (true, 1.0);
        };
        if !self.player.scene.node_is_drawn(node.0) {
            return (false, 0.0);
        }
        let mut opacity = 1.0f32;
        let mut current = self.player.scene.tree.parent(node);
        let mut depth = 0usize;
        while current.is_some() && depth < 1024 {
            if current == NodeIdx::ROOT {
                break;
            }
            let own = self
                .player
                .scene
                .transforms
                .opacity
                .get(current.as_usize())
                .copied()
                .filter(|o| o.is_finite())
                .map(|o| o.clamp(0.0, 1.0))
                .unwrap_or(1.0);
            opacity *= own;
            let parent = self.player.scene.tree.parent(current);
            if parent == current {
                break;
            }
            current = parent;
            depth += 1;
        }
        (opacity > 0.0, opacity)
    }
}

fn compile_recording(rec_pr: &str, assets: &[Asset<'_>]) -> (primer_plan::Plan, primer_plan::SceneNames, primer_plan::recording::NuxRecording) {
    let files = [("main.pr", MAIN_PR), ("recordings/rec.pr", rec_pr)];
    let checked = check_in(&files, assets, &[], "main").unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let host = emit_for_host(&checked, &files, &HEADER).unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_eq!(host.recordings.len(), 1);
    let artboard_names = host.recordings[0].artboard.names.clone();
    let rec = host.recordings[0].to_nux_recording();
    // Always round-trip through `.nuxrec` wire bytes so codec bugs cannot slip through.
    let wire = primer_plan::recording::encode(&rec, &host.names, &host.plan).expect("encode .nuxrec");
    let (decoded, decoded_names) = primer_plan::recording::decode(&wire, &host.plan).expect("decode .nuxrec");
    assert_eq!(decoded, rec);
    assert_eq!(decoded_names, host.names);
    (host.plan, artboard_names, decoded)
}

#[test]
fn recording_command_view_scrubs_keyframes_and_propagates_ancestor_opacity_and_visibility() {
    let rec_pr = "\
use recording-device from \"nux/recording\"

keyframes timeline
  \"wrap\"  from=500ms  to=2.5s
    500ms  opacity=0  animation-timing-function=\"linear\"
    1.5s   opacity=0.8
    2.5s   opacity=0.2
  \"caption\"  from=1s  to=2s
    1s  opacity=0  scale=0.5  animation-timing-function=\"-primer-spring(0.2)\"
    2s  opacity=1  scale=1
  \"phone\"
    0s  time=0s  animation-timing-function=\"linear\"
    3s  time=3s

component Launch
  view
    stack id=\"stage\" width=1080 height=1920 animation=\"timeline\"
      column id=\"wrap\" width=600 height=1000 left=240 top=400
        recording-device id=\"phone\" take=demo width=400 height=800
      text \"Headline\" id=\"caption\" left=100 top=100 font-size=32 color=#ffffff
";
    let (_, artboard_names, rec) = compile_recording(rec_pr, &[]);
    let mut factory = RecordingFactory::new();
    let mut host = LiveRecordingHost::open(&rec, &mut factory);

    let phone = rec.tag_by_node("phone").expect("phone tag");
    let phone_node = host.resolve_tag(phone.object).expect("phone NodeIdx");
    assert!(host.layer_mask_parents.is_empty());

    // Measure device layout box before scrubbing (width=400, height=800 inside wrap at left=240, top=400).
    let bounds = host
        .player
        .scene
        .node_world_bounds(phone_node.0)
        .expect("phone world bounds");
    assert!((bounds.min_x - 240.0).abs() < 1.0, "min_x={}", bounds.min_x);
    assert!((bounds.min_y - 400.0).abs() < 1.0, "min_y={}", bounds.min_y);
    assert!((bounds.width() - 400.0).abs() < 1.0, "w={}", bounds.width());
    assert!((bounds.height() - 800.0).abs() < 1.0, "h={}", bounds.height());

    // t = 0.25s: outside `wrap`'s `from=500ms` range -> device is hidden via inherited visibility!
    host.scrub(0.25);
    let (vis_early, op_early) = host.ancestor_visibility_and_opacity(phone.object);
    assert!(!vis_early && op_early == 0.0, "before from=500ms device must be hidden; got ({vis_early}, {op_early})");

    // t = 1.0s: midpoint between 0.5s (0.0) and 1.5s (0.8) -> ancestor opacity ~= 0.4, visible!
    host.scrub(1.0);
    let (vis_mid, op_mid) = host.ancestor_visibility_and_opacity(phone.object);
    assert!(vis_mid, "at 1.0s device must be visible");
    assert!((op_mid - 0.4).abs() < 0.02, "expected ancestor opacity ~0.4 at 1.0s, got {op_mid}");

    // t = 1.5s: ancestor opacity ~= 0.8.
    host.scrub(1.5);
    let (vis_peak, op_peak) = host.ancestor_visibility_and_opacity(phone.object);
    assert!(vis_peak);
    assert!((op_peak - 0.8).abs() < 0.02, "expected ancestor opacity ~0.8 at 1.5s, got {op_peak}");

    // Scrub BACKWARDS to t = 0.25s: must hide again cleanly (deterministic random-access scrubbing).
    host.scrub(0.25);
    let (vis_back, _) = host.ancestor_visibility_and_opacity(phone.object);
    assert!(!vis_back, "scrubbing backwards before from=500ms must hide device again");

    // Scrub past `to=2.5s` to t = 2.75s: hidden again.
    host.scrub(2.75);
    let (vis_late, _) = host.ancestor_visibility_and_opacity(phone.object);
    assert!(!vis_late, "after to=2.5s device must be hidden");

    // Verify the spring-eased `caption` text element also scrubs cleanly (hidden at 0.5s, visible & animating at 1.5s, 1.0 at 2.0s).
    let caption_obj = artboard_names
        .object(host.component, "caption")
        .expect("caption ObjectId");
    let caption_node = host.resolve_tag(caption_obj).expect("caption NodeIdx");
    host.scrub(0.5);
    assert!(!host.player.scene.node_is_drawn(caption_node.0), "caption hidden before from=1s");
    host.scrub(1.15);
    assert!(host.player.scene.node_is_drawn(caption_node.0), "caption drawn at 1.15s");
    let op_caption_rise = host.player.scene.transforms.render_opacity(caption_node);
    assert!(op_caption_rise > 0.05 && op_caption_rise < 0.95, "spring-eased caption rising opacity={op_caption_rise}");
    host.scrub(1.5);
    let op_caption_bounce = host.player.scene.transforms.render_opacity(caption_node);
    assert!(op_caption_bounce > 1.0, "bounce=0.2 spring must overshoot past 1.0 at 1.5s, got {op_caption_bounce}");
    host.scrub(2.0);
    let op_caption_end = host.player.scene.transforms.render_opacity(caption_node);
    assert!((op_caption_end - 1.0).abs() < 0.02, "caption opacity at 2.0s={op_caption_end}");
}

#[test]
fn recording_command_view_preserves_sibling_order_interleaving_and_nested_use() {
    let rec_pr = "\
use recording-device from \"nux/recording\"
use text-motion, text-range from \"nux/text\"

keyframes timeline
  0s opacity=1
  2s opacity=1

component LeadingBadge
  view
    box id=\"leading_box\" width=120 height=30 background-color=#7C3AED

component Badge
  view
    box id=\"badge_box\" width=120 height=40 background-color=#2563EB

component Blank
  state n = 0

component Composed
  view
    column id=\"stage\" width=800 height=1200 animation=\"timeline\"
      LeadingBadge()
      box id=\"bg\" width=800 height=100 background-color=#111827
      text \"Intro\" id=\"intro\" font-size=20 color=#ffffff
      text-motion target=\"intro\" y=8 opacity=0
        text-range unit=\"word\" offset=0.5
      recording-device id=\"phone_a\" take=demo width=300 height=400
      Badge()
      Blank()
      recording-device id=\"phone_b\" take=demo width=300 height=400
      box id=\"fg\" width=800 height=100 background-color=#F59E0B
";
    let (_, _, rec) = compile_recording(rec_pr, &[]);
    let mut factory = RecordingFactory::new();
    let mut host = LiveRecordingHost::open(&rec, &mut factory);

    let phone_a = rec.tag_by_node("phone_a").expect("phone_a");
    let phone_b = rec.tag_by_node("phone_b").expect("phone_b");
    let node_a = host.resolve_tag(phone_a.object).expect("phone_a NodeIdx");
    let node_b = host.resolve_tag(phone_b.object).expect("phone_b NodeIdx");

    // In vertical column layout: bg (100) + LeadingBadge (30) + intro (~24) -> phone_a (400) -> Badge (40) -> Blank (0) -> phone_b (400).
    let bounds_a = host.player.scene.node_world_bounds(node_a.0).expect("phone_a bounds");
    let bounds_b = host.player.scene.node_world_bounds(node_b.0).expect("phone_b bounds");
    assert!(
        bounds_a.min_y >= 130.0,
        "LeadingBadge (30pt) + bg (100pt) must precede phone_a; got min_y={}",
        bounds_a.min_y
    );
    assert!((bounds_a.height() - 400.0).abs() < 1.0);
    assert!((bounds_b.height() - 400.0).abs() < 1.0);
    // `Badge()` (height=40) MUST sit between `phone_a` and `phone_b`!
    let gap_between = bounds_b.min_y - bounds_a.max_y;
    assert!(
        (gap_between - 40.0).abs() < 1.0,
        "Badge (40pt) must sit seated between phone_a and phone_b; got gap {gap_between}"
    );

    // Interleaved draw ops must place draw ops before phone_a, between phone_a & phone_b (Badge!), and after phone_b (fg!).
    let ops = host
        .player
        .prepare_interleaved_draw_ops(&[node_a, node_b], &mut factory);
    let pos_a = ops
        .iter()
        .position(|op| matches!(op, InterleavedDrawOp::Marker(idx) if *idx == node_a))
        .expect("phone_a marker in interleaved draw ops");
    let pos_b = ops
        .iter()
        .position(|op| matches!(op, InterleavedDrawOp::Marker(idx) if *idx == node_b))
        .expect("phone_b marker in interleaved draw ops");
    assert!(pos_a < pos_b, "phone_a must precede phone_b in paint order");
    let draws_before = ops[..pos_a].iter().any(|op| matches!(op, InterleavedDrawOp::Op(_)));
    let draws_between = ops[pos_a + 1..pos_b].iter().any(|op| matches!(op, InterleavedDrawOp::Op(_)));
    let draws_after = ops[pos_b + 1..].iter().any(|op| matches!(op, InterleavedDrawOp::Op(_)));
    assert!(draws_before, "expected bg/intro draw ops before phone_a");
    assert!(draws_between, "expected Badge draw ops between phone_a and phone_b");
    assert!(draws_after, "expected fg draw ops after phone_b");
}

#[test]
fn recording_command_view_handles_tag_only_keyframes_colliding_names_assets_and_layer_masks() {
    let assets = [
        Asset { path: "assets/brand.ttf", kind: AssetKind::Font, bytes: 1024 },
        Asset { path: "assets/hero.png", kind: AssetKind::Picture { width: 200, height: 100 }, bytes: 256 },
        Asset { path: "assets/phone.glb", kind: AssetKind::Model3d, bytes: 512 },
    ];
    let rec_pr = "\
use recording-device from \"nux/recording\"
use model3d from \"nux/graphics\"

font \"Brand\"
  400 = \"assets/brand.ttf\"

keyframes motion1
  \"phone\"
    0s  time=0s  animation-timing-function=\"linear\"
    2s  time=2s

keyframes pulse
  0s opacity=1
  1s opacity=0.3

component RichStage
  view
    column id=\"stage\" width=1080 height=1920 animation=\"motion1\"
      text \"Branded\" font-family=\"Brand\" font-size=24 color=#ffffff
      image \"assets/hero.png\" width=200 height=100
      model3d \"assets/phone.glb\" width=180 height=180
      box id=\"badge\" width=40 height=40 background-color=#10B981 animation=\"pulse 1s infinite\"
      recording-device id=\"phone\" take=demo width=360 height=720
";
    let (_, _, rec) = compile_recording(rec_pr, &assets);
    // Assets must preserve custom font, picture, and 3D model in `artboard_assets`.
    assert!(rec.artboard_assets.iter().any(|a| matches!(a, SceneAsset::Font { path } if path == "assets/brand.ttf")));
    assert!(rec.artboard_assets.iter().any(|a| matches!(a, SceneAsset::Picture { path, width: 200, height: 100 } if path == "assets/hero.png")));
    assert!(rec.artboard_assets.iter().any(|a| matches!(a, SceneAsset::Model3d { path } if path == "assets/phone.glb")));

    let mut factory = RecordingFactory::new();
    let mut host = LiveRecordingHost::open(&rec, &mut factory);
    // Root `motion1` timeline has 0 ordinary element tracks and coexists with child `pulse` animation.
    let anim = host.animation.as_ref().expect("root recording LinearAnimation found");
    assert_eq!(anim.name, "motion1");
    assert!(anim.targets.is_empty(), "tag-only root keyframes has zero ordinary targets");
    host.scrub(1.0);
    let phone = rec.tag_by_node("phone").expect("phone tag");
    let node = host.resolve_tag(phone.object).expect("phone NodeIdx");
    let bounds = host.player.scene.node_world_bounds(node.0).expect("phone bounds");
    assert!((bounds.width() - 360.0).abs() < 1.0);
    assert!((bounds.height() - 720.0).abs() < 1.0);

    // `surface_layer_mask_parents` detects any LayerMask parent IDs deterministically and deduplicates.
    let mut synthetic = host.writes.clone();
    synthetic.push(Write::Create {
        at: Vec::new(),
        id: 9001,
        kind: LAYER_MASK_TYPE_KEY,
        parent: Some(nux_machine::ObjectRef::Id(42)),
        after: None,
    });
    synthetic.push(Write::Create {
        at: Vec::new(),
        id: 9002,
        kind: LAYER_MASK_TYPE_KEY,
        parent: Some(nux_machine::ObjectRef::Id(42)),
        after: None,
    });
    synthetic.push(Write::Create {
        at: Vec::new(),
        id: 9003,
        kind: LAYER_MASK_TYPE_KEY,
        parent: Some(nux_machine::ObjectRef::Id(77)),
        after: None,
    });
    assert_eq!(surface_layer_mask_parents(&synthetic), vec![42, 77]);
}
