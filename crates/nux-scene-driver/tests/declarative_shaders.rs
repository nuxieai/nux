//! Full-stack zero-Luau execution test for declarative GPU shaders (`shader`,
//! `shader-effect`) and native 3D models (`model3d`):
//! Primer `.pr` + `.wgsl` + `.glb`
//!   -> `primer-compile` (`NXCB` plan + `Views` + `SceneAsset`)
//!   -> `primer-folder::compile_shader_asset` (RSTB v4 + `NXIF`)
//!   -> `nux-machine` + `nux-scene-driver`
//!   -> `nux-engine` (`EngineFile` + `EnginePlayer` with NO Luau VM!)
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Asset, AssetKind, Header, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{On, Plan, SceneNames, Value};
use nux_scene_driver::{Operation, Stacked, surface_operations};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineStepInput, EngineWriter,
};
use nux_render_api::RecordingFactory;

const HEADER: Header<'static> = Header { app: "app", experience: "decl-shader-e2e", version: 1 };

const AURORA_WGSL: &str = r#"
struct Inputs {
    /// default=0.5 range=0..4
    speed: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let t = 0.5 + 0.5 * sin(nux.time * input.speed + in.uv.x * 3.14159);
    return vec4<f32>(t, 0.4, 0.9, 1.0);
}
"#;

const GLOW_EFFECT_WGSL: &str = r#"
struct Inputs {
    /// default=0.5 range=0..1
    amount: f32,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>(c.rgb + vec3<f32>(input.amount * 0.2), c.a);
}
"#;

const PROGRAM: &str = r#"use shader, shader-effect, model3d from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state speed = 1.0
  state yaw = 20
  action faster
    speed = 2.5
    yaw = 60
  view
    column width=320 height=480
      shader "shaders/aurora.wgsl" id="aurora" width=320 height=180 speed=speed
      column id="card" width=240 height=100
        shader-effect "shaders/glow.wgsl" pad=16 amount=0.6
        text "Zero Luau"
      model3d "assets/trophy.glb" id="trophy" width=180 height=180 yaw=yaw auto-rotate=10
      button "Boost" id="boost" press=faster
"#;

fn minimal_valid_glb() -> Vec<u8> {
    let mut bin = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3","min":[0,0,0],"max":[1,1,0]}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}}}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len()
    );
    let mut json = json_str.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut glb = Vec::with_capacity(total);
    glb.extend_from_slice(b"glTF");
    glb.extend_from_slice(&2u32.to_le_bytes());
    glb.extend_from_slice(&(total as u32).to_le_bytes());
    glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    glb.extend_from_slice(&json);
    glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    glb.extend_from_slice(&bin);
    glb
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
        let view = View {
            environment: Environment { dark: false, ..Environment::default() },
            shared_surface: true,
            ..View::default()
        };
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
        let comp = top.component(self.plan.tables()).expect("component");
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

struct ZeroLuauDriver {
    state: Rc<RefCell<MachineState>>,
}

impl EngineDriver for ZeroLuauDriver {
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
            match &op {
                Operation::Commands { path, buffer } => {
                    assert!(path.is_empty());
                    scene
                        .apply_command_buffer(buffer)
                        .map_err(|why| format!("{op:?}: {why:?}"))?;
                }
                _ => common::write_operation(scene, &op)?,
            }
        }
        Ok(())
    }
}

#[test]
fn primer_declarative_shader_effect_and_model3d_run_end_to_end_with_zero_luau() {
    let glb = minimal_valid_glb();
    let assets = [Asset {
        path: "assets/trophy.glb",
        kind: AssetKind::Model3d,
        bytes: glb.len() as u64,
    }];
    let files = [
        ("main.pr", PROGRAM),
        ("shaders/aurora.wgsl", AURORA_WGSL),
        ("shaders/glow.wgsl", GLOW_EFFECT_WGSL),
    ];

    let (plan, names, scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
        .expect("compile declarative shader + model3d program");
    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "must have zero Luau scripts"
    );

    let aurora_rstb =
        primer_folder::compile_shader_asset(AURORA_WGSL).expect("compile aurora hook");
    let glow_rstb =
        primer_folder::compile_shader_asset(GLOW_EFFECT_WGSL).expect("compile glow hook");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(
        320.0,
        480.0,
        &scene.assets,
        &mut factory,
        None,
        |asset| match asset {
            SceneAsset::Shader { path } if path == "shaders/aurora.wgsl" => {
                common::AssetBytes::Owned(aurora_rstb.clone())
            }
            SceneAsset::Shader { path } if path == "shaders/glow.wgsl" => {
                common::AssetBytes::Owned(glow_rstb.clone())
            }
            SceneAsset::Model3d { path } if path == "assets/trophy.glb" => {
                common::AssetBytes::Owned(glb.clone())
            }
            _ => common::AssetBytes::Skip,
        },
    );

    // Instantiate EnginePlayer with NO script host / NO Luau VM!
    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));

    let step1 = player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 1");
    assert!(step1.owes_time, "animated shader + auto-rotate model3d should wake frame loop");

    let mut renderer = factory.make_renderer();
    let _draw1 = player.scene.draw(&mut renderer, &mut factory);
    assert!(
        player.scene.shaders.has_active_time_shaders(&player.scene.tree),
        "animated declarative shader should be active in scene"
    );
    assert!(
        player.scene.models.has_active_motion(&player.scene.tree),
        "auto-rotating model3d should report active motion"
    );
    // On NullFactory (no ORE GPU backend), draw_shader evaluates and records draw_count
    // without falsely claiming a GPU composite occurred.
    let surface_id = (0u32..32)
        .map(nux::engine::ShaderId)
        .find(|&sid| {
            player
                .scene
                .shaders
                .shader(sid)
                .is_some_and(|s| s.role == nux::engine::shader::ShaderNodeRole::Surface)
        })
        .expect("Surface shader allocated");
    assert_eq!(player.scene.shaders.shader(surface_id).unwrap().draw_count, 1);
    assert_eq!(player.scene.shaders.shader(surface_id).unwrap().last_error, None);

    // Tap the Primer button -> reactive state updates flow into nux-engine without Luau!
    state.borrow_mut().tap_button("boost");
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 2");
    let _draw2 = player.scene.draw(&mut renderer, &mut factory);
    assert_eq!(player.scene.shaders.shader(surface_id).unwrap().draw_count, 2);
    assert_eq!(player.scene.shaders.shader(surface_id).unwrap().last_error, None);
}

#[test]
fn coexisting_effect_and_paint_reactive_uniforms_do_not_collide_and_int_uint_uniforms_run() {
    const EFFECT_WGSL: &str = r#"
struct Inputs {
    /// default=0.1 range=0..1
    strength: f32,
};
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>(c.rgb + vec3<f32>(input.strength), c.a);
}
"#;
    const PAINT_WGSL: &str = r#"
struct Inputs {
    /// default=0.2 range=0..1
    strength: f32,
};
fn paint(p: NuxPaint) -> vec4<f32> {
    return vec4<f32>(p.uv, input.strength, 1.0);
}
"#;
    const INT_SHADER_WGSL: &str = r#"
struct Inputs {
    seed: i32,
    fixed_seed: i32,
    count: u32,
};
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, f32((input.seed ^ input.fixed_seed ^ i32(input.count)) & 255) / 255.0, 1.0);
}
"#;
    const COMBO_PROGRAM: &str = r#"use shader, shader-effect, shader-paint from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state fx_strength = 0.25
  state paint_strength = 0.75
  state seed = 16777215
  state count = 42
  action flip
    fx_strength = 0.9
    paint_strength = 0.15
    seed = -42
    count = 1000000
  view
    column width=320 height=480
      shader "shaders/int.wgsl" id="int_surface" width=160 height=80 seed=seed fixed_seed=-16777215 count=count
      column id="card" width=240 height=120
        shader-paint "shaders/paint.wgsl" strength=paint_strength
        shader-effect "shaders/effect.wgsl" strength=fx_strength
        text "Combo"
      button "Flip" id="flip" press=flip
"#;

    let files = [
        ("main.pr", COMBO_PROGRAM),
        ("shaders/effect.wgsl", EFFECT_WGSL),
        ("shaders/paint.wgsl", PAINT_WGSL),
        ("shaders/int.wgsl", INT_SHADER_WGSL),
    ];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile combo program");

    let fx_rstb = primer_folder::compile_hook_shader_asset(
        EFFECT_WGSL,
        primer_folder::ShaderHookKind::LayerEffect,
        primer_folder::ShaderGeometryKind::Quad,
    )
    .expect("compile effect");
    let paint_rstb = primer_folder::compile_hook_shader_asset(
        PAINT_WGSL,
        primer_folder::ShaderHookKind::Paint,
        primer_folder::ShaderGeometryKind::Quad,
    )
    .expect("compile paint");
    let int_rstb = primer_folder::compile_hook_shader_asset(
        INT_SHADER_WGSL,
        primer_folder::ShaderHookKind::Surface,
        primer_folder::ShaderGeometryKind::Quad,
    )
    .expect("compile int surface");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(320.0, 480.0, &scene.assets, &mut factory, None, |asset| {
        match asset {
            SceneAsset::Shader { path } if path == "shaders/effect.wgsl" => {
                common::AssetBytes::Owned(fx_rstb.clone())
            }
            SceneAsset::Shader { path } if path == "shaders/paint.wgsl" => {
                common::AssetBytes::Owned(paint_rstb.clone())
            }
            SceneAsset::Shader { path } if path == "shaders/int.wgsl" => {
                common::AssetBytes::Owned(int_rstb.clone())
            }
            _ => common::AssetBytes::Skip,
        }
    });

    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));

    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("initial step");

    let find_role = |player: &nux::engine::EnginePlayer,
                     role: nux::engine::shader::ShaderNodeRole| {
        (0u32..32)
            .map(nux::engine::ShaderId)
            .find(|&sid| player.scene.shaders.shader(sid).is_some_and(|s| s.role == role))
            .expect("shader role allocated")
    };
    let fx_id = find_role(&player, nux::engine::shader::ShaderNodeRole::Effect);
    let paint_id = find_role(&player, nux::engine::shader::ShaderNodeRole::Paint);
    let surface_id = find_role(&player, nux::engine::shader::ShaderNodeRole::Surface);

    let read_f32_strength = |player: &nux::engine::EnginePlayer, sid| -> f32 {
        let (_, ubo) = player
            .scene
            .shaders
            .pack_frame_and_inputs(sid, 240.0, 120.0)
            .expect("packed ubo");
        f32::from_le_bytes(ubo[0..4].try_into().unwrap())
    };
    let read_int_triple = |player: &nux::engine::EnginePlayer, sid| -> (i32, i32, u32) {
        let (_, ubo) = player
            .scene
            .shaders
            .pack_frame_and_inputs(sid, 160.0, 80.0)
            .expect("packed int ubo");
        (
            i32::from_le_bytes(ubo[0..4].try_into().unwrap()),
            i32::from_le_bytes(ubo[4..8].try_into().unwrap()),
            u32::from_le_bytes(ubo[8..12].try_into().unwrap()),
        )
    };

    // Initial state: effect `strength` == 0.25, paint `strength` == 0.75 (zero collision!),
    // and reactive/fixed `i32` + reactive `u32` values flow cleanly through `nux-engine`.
    assert!((read_f32_strength(&player, fx_id) - 0.25).abs() < 1e-5);
    assert!((read_f32_strength(&player, paint_id) - 0.75).abs() < 1e-5);
    assert_eq!(read_int_triple(&player, surface_id), (16_777_215, -16_777_215, 42));

    // Tap "flip": both reactive `strength` values update independently AND `seed`/`count` update cleanly.
    state.borrow_mut().tap_button("flip");
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("after flip");
    assert!((read_f32_strength(&player, fx_id) - 0.90).abs() < 1e-5);
    assert!((read_f32_strength(&player, paint_id) - 0.15).abs() < 1e-5);
    assert_eq!(read_int_triple(&player, surface_id), (-42, -16_777_215, 1_000_000));
}

#[test]
fn text_shader_paint_attaches_to_text_node_and_runs_end_to_end() {
    const GLYPH_PAINT_WGSL: &str = r#"
struct Inputs {
    /// default=0.25 range=0..1
    phase: f32,
};

fn paint(p: NuxPaint) -> vec4<f32> {
    let denom = max(f32(p.glyph_count), 1.0);
    let t = fract(f32(p.glyph_index) / denom + input.phase + f32(p.line_index) * 0.1 + f32(p.run_index) * 0.05);
    return vec4<f32>(t, p.glyph_uv.x, p.glyph_uv.y, 1.0);
}
"#;
    const TEXT_PROGRAM: &str = r#"use shader-paint from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state phase = 0.25
  action shift
    phase = 0.85
  view
    column width=320 height=240 gap=12
      text "Hello Glyphs" id="headline"
      shader-paint "shaders/glyphs.wgsl" target="headline" phase=phase
      text id="para"
        text "Line one "
        text "Line two"
      shader-paint "shaders/glyphs.wgsl" target="para" phase=0.5
      button "Shift" id="shift" press=shift
"#;

    let files = [("main.pr", TEXT_PROGRAM), ("shaders/glyphs.wgsl", GLYPH_PAINT_WGSL)];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile text shader-paint");

    let glyph_rstb = primer_folder::compile_hook_shader_asset(
        GLYPH_PAINT_WGSL,
        primer_folder::ShaderHookKind::Paint,
        primer_folder::ShaderGeometryKind::Quad,
    )
    .expect("compile glyph paint shader");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(320.0, 240.0, &scene.assets, &mut factory, None, |asset| {
        match asset {
            SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                common::AssetBytes::Bytes(common::FONT)
            }
            SceneAsset::Shader { path } if path == "shaders/glyphs.wgsl" => {
                common::AssetBytes::Owned(glyph_rstb.clone())
            }
            _ => common::AssetBytes::Skip,
        }
    });

    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));

    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 1");

    // Verify both ShaderPaint nodes are parented directly under `NodeKind::Text`
    // (one for standalone `headline` and one for multi-run `para`).
    let mut text_paints = Vec::new();
    for raw in 0u32..32 {
        let sid = nux::engine::ShaderId(raw);
        let Some(shader) = player.scene.shaders.shader(sid) else {
            continue;
        };
        if shader.role == nux::engine::shader::ShaderNodeRole::Paint {
            let owner = player.scene.tree.parent(shader.node);
            assert_eq!(shader.owner_node, owner);
            assert_eq!(
                player.scene.tree.kind(owner),
                nux::engine::tree::NodeKind::Text,
                "text shader-paint must be parented directly under Text node, not layout Box"
            );
            assert_eq!(player.scene.shaders.owner_paint(owner), Some(sid));
            text_paints.push(sid);
        }
    }
    assert_eq!(text_paints.len(), 2, "expected both standalone text and paragraph text shader-paints");

    let read_phase = |player: &nux::engine::EnginePlayer, sid| -> f32 {
        let (_, ubo) = player
            .scene
            .shaders
            .pack_frame_and_inputs(sid, 320.0, 40.0)
            .expect("packed ubo");
        f32::from_le_bytes(ubo[0..4].try_into().unwrap())
    };
    let headline_sid = text_paints[0];
    assert!((read_phase(&player, headline_sid) - 0.25).abs() < 1e-5);

    let mut renderer = factory.make_renderer();
    let _draw = player.scene.draw(&mut renderer, &mut factory);
    for &sid in &text_paints {
        let entry = player.scene.shaders.shader(sid).unwrap();
        assert_eq!(entry.draw_count, 1, "shaped text must invoke text ShaderPaint pass");
        assert_eq!(entry.last_error, None);
    }

    // Reactive uniform update on the text ShaderPaint flows cleanly on tap and redraws.
    state.borrow_mut().tap_button("shift");
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 2");
    assert!((read_phase(&player, headline_sid) - 0.85).abs() < 1e-5);
    let _draw2 = player.scene.draw(&mut renderer, &mut factory);
    for &sid in &text_paints {
        let entry = player.scene.shaders.shader(sid).unwrap();
        assert_eq!(entry.draw_count, 2, "second frame must invoke text ShaderPaint pass again");
        assert_eq!(entry.last_error, None);
    }
}

#[test]
fn svg_shader_paint_attaches_to_shape_nodes_and_updates_reactively() {
    const STROKE_PAINT_WGSL: &str = r#"
struct Inputs {
    /// default=1.0 range=0..6
    speed: f32,
};

fn paint(p: NuxPaint) -> vec4<f32> {
    let pulse = 0.5 + 0.5 * sin(p.stroke_uv.x * 10.0 - nux.time * input.speed);
    let across = 1.0 - abs(p.stroke_uv.y * 2.0 - 1.0);
    return vec4<f32>(pulse, across, 0.95, 1.0);
}
"#;
    const SVG_PROGRAM: &str = r##"use shader-paint from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state speed = 1.0
  action boost
    speed = 4.25
  view
    column width=320 height=240 gap=12
      svg id="wave" viewBox="0 0 160 80" width=160 height=80
        path d="M 10 40 Q 50 10 80 40 T 150 40" fill="none" stroke="#ffffff" stroke-width=6 stroke-linecap="round"
        path d="M 10 62 L 150 62" fill="none" stroke="#ffffff" stroke-width=4 stroke-linecap="round"
        circle cx=80 cy=20 r=8 fill="#3399ff"
      shader-paint "shaders/stroke.wgsl" target="wave" speed=speed
      button "Boost" id="boost" press=boost
"##;

    let files = [("main.pr", SVG_PROGRAM), ("shaders/stroke.wgsl", STROKE_PAINT_WGSL)];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile svg shader-paint");
    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "svg shader-paint must have zero Luau scripts"
    );

    let stroke_rstb = primer_folder::compile_hook_shader_asset(
        STROKE_PAINT_WGSL,
        primer_folder::ShaderHookKind::Paint,
        primer_folder::ShaderGeometryKind::Quad,
    )
    .expect("compile stroke paint shader");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(320.0, 240.0, &scene.assets, &mut factory, None, |asset| {
        match asset {
            SceneAsset::Shader { path } if path == "shaders/stroke.wgsl" => {
                common::AssetBytes::Owned(stroke_rstb.clone())
            }
            _ => common::AssetBytes::Skip,
        }
    });

    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));

    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 1");

    // Verify every emitted ShaderPaint is parented directly under a `NodeKind::Shape`
    // and registered as `owner_paint(owner)`.
    let mut shape_paints = Vec::new();
    for raw in 0u32..32 {
        let sid = nux::engine::ShaderId(raw);
        let Some(shader) = player.scene.shaders.shader(sid) else {
            continue;
        };
        if shader.role == nux::engine::shader::ShaderNodeRole::Paint {
            let owner = player.scene.tree.parent(shader.node);
            assert_eq!(shader.owner_node, owner);
            assert_eq!(
                player.scene.tree.kind(owner),
                nux::engine::tree::NodeKind::Shape,
                "svg shader-paint must be parented directly under Shape node, not layout Box"
            );
            assert_eq!(player.scene.shaders.owner_paint(owner), Some(sid));
            assert!(
                player.scene.shaders.paint_uses_stroke_uv(sid),
                "shader reading p.stroke_uv must be flagged for stroke ribbon drawing"
            );
            shape_paints.push(sid);
        }
    }
    assert_eq!(shape_paints.len(), 2, "both stroked SVG paths must receive ShaderPaint nodes");

    let read_speed = |player: &nux::engine::EnginePlayer, sid| -> f32 {
        let (_, ubo) = player
            .scene
            .shaders
            .pack_frame_and_inputs(sid, 160.0, 80.0)
            .expect("packed ubo");
        f32::from_le_bytes(ubo[0..4].try_into().unwrap())
    };
    for &sid in &shape_paints {
        assert!((read_speed(&player, sid) - 1.0).abs() < 1e-5);
    }

    let mut renderer = factory.make_renderer();
    let _draw1 = player.scene.draw(&mut renderer, &mut factory);
    for &sid in &shape_paints {
        let entry = player.scene.shaders.shader(sid).unwrap();
        assert_eq!(entry.draw_count, 1, "first frame must invoke SVG Shape ShaderPaint pass");
        assert_eq!(entry.last_error, None);
    }

    // Reactive update flows to EVERY shape's ShaderPaint in the `<svg>`.
    state.borrow_mut().tap_button("boost");
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 2");
    for &sid in &shape_paints {
        assert!(
            (read_speed(&player, sid) - 4.25).abs() < 1e-5,
            "reactive uniform update must propagate to every shape ShaderPaint"
        );
    }
    let _draw2 = player.scene.draw(&mut renderer, &mut factory);
    for &sid in &shape_paints {
        let entry = player.scene.shaders.shader(sid).unwrap();
        assert_eq!(entry.draw_count, 2, "second frame must invoke SVG Shape ShaderPaint pass again");
        assert_eq!(entry.last_error, None);
    }
}

#[test]
fn svg_trim_path_trims_stroked_path_and_animates_in_nux_engine() {
    const TRIM_PROGRAM: &str = r##"routes nav
  home "/"

event client started()

keyframes draw_on
  from
    trim-end=0
  to
    trim-end=1

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column width=240 height=160
      svg id="trimmed_svg" viewBox="0 0 100 40" width=100 height=40
        path id="static_half" d="M 0 10 L 100 10" fill="none" stroke="#ff0000" stroke-width=4 trim-start=0.2 trim-end=0.7
        path id="anim_line" d="M 0 30 L 100 30" fill="none" stroke="#00ff00" stroke-width=4 animation="draw_on 1s linear"
"##;

    let files = [("main.pr", TRIM_PROGRAM)];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile trim program");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(240.0, 160.0, &scene.assets, &mut factory, None, |_| {
        common::AssetBytes::Skip
    });
    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));

    player
        .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
        .expect("step t=0");

    // Verify both stroked paints have TrimSpec attached with exact authored / initial values.
    let mut found_static = None;
    let mut found_anim = None;
    for raw in 0u32..32 {
        let Some(paint) = player.scene.shapes.paint(nux::engine::PaintId(raw)) else {
            continue;
        };
        if paint.color == 0xffff_0000 {
            found_static = paint.trim;
        } else if paint.color == 0xff00_ff00 {
            found_anim = paint.trim;
        }
    }
    let st = found_static.expect("static red stroke must have TrimSpec");
    assert!((st.start - 0.2).abs() < 1e-4, "expected start=0.2, got {}", st.start);
    assert!((st.end - 0.7).abs() < 1e-4, "expected end=0.7, got {}", st.end);
    let an0 = found_anim.expect("animated green stroke must have TrimSpec at t=0");
    assert!(an0.end < 0.05, "expected animated trim-end near 0 at t=0, got {}", an0.end);

    // Draw at t=0: static trimmed red stroke must span x=20..70 (not 0..100).
    let rec0 = common::draw_stream(&mut player);
    assert!(
        rec0.contains("color=0xffff0000"),
        "expected static trimmed red stroke in recording:\n{rec0}"
    );
    assert!(
        rec0.contains("20,10") && rec0.contains("70,10"),
        "expected trimmed red stroke endpoints (20,10)..(70,10) in recording:\n{rec0}"
    );

    // Advance 0.5s: animated green stroke's trim-end reaches ~0.5!
    player
        .step(&EngineStepInput { dt: 0.5, ..EngineStepInput::default() })
        .expect("step t=0.5");
    let mut found_anim_mid = None;
    for raw in 0u32..32 {
        let Some(paint) = player.scene.shapes.paint(nux::engine::PaintId(raw)) else {
            continue;
        };
        if paint.color == 0xff00_ff00 {
            found_anim_mid = paint.trim;
        }
    }
    let an_mid = found_anim_mid.expect("animated green stroke TrimSpec at t=0.5");
    assert!(
        (an_mid.end - 0.5).abs() < 0.05,
        "expected animated trim-end near 0.5 at t=0.5s, got {}",
        an_mid.end
    );
}


#[test]
fn static_and_keyed_dashes_with_trim_produce_identical_runtime_ribbon_bounds() {
    const PROGRAM: &str = r##"routes nav
  home "/"

event client started()

keyframes hold_dash
  from
    stroke-dasharray="10 90"
  to
    stroke-dasharray="10 90"

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  view
    column width=200 height=120
      svg id="static_svg" viewBox="0 0 100 40" width=100 height=40
        path id="static_line" d="M 0 20 L 100 20" fill="none" stroke="#ffffff" stroke-width=4 stroke-dasharray="10 90" trim-end=0.5
      svg id="keyed_svg" viewBox="0 0 100 40" width=100 height=40
        path id="keyed_line" d="M 0 20 L 100 20" fill="none" stroke="#ffffff" stroke-width=4 stroke-dasharray="10 90" trim-end=0.5 animation="hold_dash 1s linear"
"##;

    let files = [("main.pr", PROGRAM)];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(200.0, 120.0, &scene.assets, &mut factory, None, |asset| {
        match asset {
            SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                common::AssetBytes::Bytes(common::FONT)
            }
            _ => common::AssetBytes::Skip,
        }
    });
    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));
    player
        .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
        .expect("mount");
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step");
    let mut renderer = factory.make_renderer();
    let _ = player.scene.draw(&mut renderer, &mut factory);

    let mut ribbon_widths = Vec::new();
    for raw in 0u32..player.scene.tree.slot_count() as u32 {
        let node = nux::engine::NodeIdx(raw);
        if !player.scene.tree.is_idx_alive(node)
            || player.scene.tree.kind(node) != nux::engine::NodeKind::Shape
        {
            continue;
        }
        let sid = nux::engine::ShapeId(player.scene.tree.payload(node));
        let Some(shape) = player.scene.shapes.shape(sid) else {
            continue;
        };
        let Some(&pid) = shape.paints.first() else {
            continue;
        };
        let paint = player.scene.shapes.paint(pid).expect("paint");
        assert!(paint.trim.is_some(), "expected TrimPath on stroke");
        assert!(
            paint.dash.as_ref().is_some_and(|d| !d.dashes.is_empty()),
            "expected runtime DashPath on both static and keyed dashed+trimmed strokes"
        );
        let (bounds, _) = player
            .scene
            .shapes
            .build_stroke_ribbon_for_paint(sid, Some(pid), 4.0)
            .expect("stroke ribbon");
        ribbon_widths.push(bounds.max_x - bounds.min_x);
    }
    assert_eq!(ribbon_widths.len(), 2, "expected static and keyed lines: {ribbon_widths:?}");
    for w in &ribbon_widths {
        assert!(
            (*w - 10.0).abs() < 0.25,
            "expected 10pt dash after trimming 100pt line to 50pt (not 5pt), got {ribbon_widths:?}"
        );
    }
    assert!(
        (ribbon_widths[0] - ribbon_widths[1]).abs() < 0.05,
        "static and keyed dashed+trimmed widths must match: {ribbon_widths:?}"
    );
}

#[test]
fn depth_shader_and_multipass_at_pass_shader_step_and_draw_through_nux_engine() {
    const DEPTH_CUBE_WGSL: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) vid: u32) -> NuxVert {
    var out: NuxVert;
    let x = f32(vid % 3u) * 0.5 - 0.5;
    let y = f32((vid / 3u) % 3u) * 0.5 - 0.5;
    let z = f32(vid) / 36.0;
    out.pos = vec4<f32>(x, y, z, 1.0);
    out.uv = vec2<f32>(x * 0.5 + 0.5, y * 0.5 + 0.5);
    return out;
}

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(in.uv, 0.5 + 0.5 * sin(nux.time), 1.0);
}
"#;

    const MULTIPASS_BLOOM_WGSL: &str = r#"
struct Inputs {
    /// default=0.75 range=0..2
    intensity: f32,
};

/// @pass extract scale=0.5
@fragment
fn fs_extract(in: NuxVert) -> @location(0) vec4<f32> {
    let glow = smoothstep(0.4, 0.9, nux_fbm2d(in.uv * 4.0 + vec2<f32>(nux.time, 0.0)));
    return vec4<f32>(vec3<f32>(0.2, 0.7, 1.0) * glow, 1.0);
}

/// @pass composite reads=extract
@fragment
fn fs_composite(in: NuxVert) -> @location(0) vec4<f32> {
    let bloom = textureSample(extract, extract_sampler, in.uv);
    return vec4<f32>(vec3<f32>(0.05) + bloom.rgb * input.intensity, 1.0);
}
"#;

    const DEPTH_AND_MULTIPASS_PROGRAM: &str = r#"use shader from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state use_depth = true
  state intensity = 0.75
  action toggle
    use_depth = false
    intensity = 1.5
  view
    column width=320 height=480 gap=12
      shader "shaders/cube.wgsl" id="cube_fixed" width=160 height=160 geometry="custom" vertices=36 depth=true
      shader "shaders/cube.wgsl" id="cube_reactive" width=160 height=160 geometry="custom" vertices=36 depth=use_depth
      shader "shaders/bloom.wgsl" id="bloom" width=240 height=120 intensity=intensity
      button "Toggle" id="toggle" press=toggle
"#;

    let files = [
        ("main.pr", DEPTH_AND_MULTIPASS_PROGRAM),
        ("shaders/cube.wgsl", DEPTH_CUBE_WGSL),
        ("shaders/bloom.wgsl", MULTIPASS_BLOOM_WGSL),
    ];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .expect("compile depth + multi-pass program");
    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "depth + multi-pass shaders must have zero Luau scripts"
    );

    let cube_rstb = primer_folder::compile_hook_shader_asset(
        DEPTH_CUBE_WGSL,
        primer_folder::ShaderHookKind::Surface,
        primer_folder::ShaderGeometryKind::Custom,
    )
    .expect("compile custom depth shader");
    let bloom_rstb = primer_folder::compile_hook_shader_asset(
        MULTIPASS_BLOOM_WGSL,
        primer_folder::ShaderHookKind::Surface,
        primer_folder::ShaderGeometryKind::Quad,
    )
    .expect("compile 2-pass @pass bloom shader");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(320.0, 480.0, &scene.assets, &mut factory, None, |asset| {
        match asset {
            SceneAsset::Shader { path } if path == "shaders/cube.wgsl" => {
                common::AssetBytes::Owned(cube_rstb.clone())
            }
            SceneAsset::Shader { path } if path == "shaders/bloom.wgsl" => {
                common::AssetBytes::Owned(bloom_rstb.clone())
            }
            _ => common::AssetBytes::Skip,
        }
    });

    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));

    let step1 = player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 1");
    assert!(step1.owes_time, "animated depth + multi-pass shaders must wake frame loop");

    let find_by_name = |player: &nux::engine::EnginePlayer, target: &str| {
        (0u32..32)
            .map(nux::engine::ShaderId)
            .find(|&sid| player.scene.shaders.shader(sid).is_some_and(|s| s.name == target))
            .unwrap_or_else(|| panic!("expected shader named `{target}`"))
    };
    let fixed_sid = find_by_name(&player, "cube_fixed");
    let reactive_sid = find_by_name(&player, "cube_reactive");
    let bloom_sid = find_by_name(&player, "bloom");

    // 1. Both fixed and reactive `depth` shaders arrive in `nux-engine` with `depth == true`
    //    and `Custom` geometry (`vertex_count == 36`).
    let fixed = player.scene.shaders.shader(fixed_sid).unwrap();
    assert!(fixed.depth, "cube_fixed must have depth == true");
    assert_eq!(fixed.vertex_count, 36);
    assert_eq!(fixed.geometry_kind, nux_render_api::ShaderGeometryKind::Custom);

    let reactive = player.scene.shaders.shader(reactive_sid).unwrap();
    assert!(reactive.depth, "cube_reactive must start with depth == true");

    // 2. The 2-pass `@pass` shader decoded into `nux-engine`'s `nux-render-api` NXIF v2
    //    `ShaderInterface` with both stages intact (`extract` @ 0.5x -> `composite` reading `extract`).
    let bloom = player.scene.shaders.shader(bloom_sid).unwrap();
    let bloom_asset_id = bloom.asset_id.expect("bloom shader asset_id resolved");
    let registered_bloom = player
        .scene
        .shaders
        .registered_asset(bloom_asset_id)
        .expect("bloom registered asset");
    assert_eq!(registered_bloom.interface.passes.len(), 2);
    assert_eq!(registered_bloom.interface.passes[0].name, "extract");
    assert!((registered_bloom.interface.passes[0].scale - 0.5).abs() < 1e-6);
    assert_eq!(registered_bloom.interface.passes[0].entry_point, "fs_extract");
    assert!(registered_bloom.interface.passes[0].reads.is_empty());
    assert_eq!(registered_bloom.interface.passes[1].name, "composite");
    assert!((registered_bloom.interface.passes[1].scale - 1.0).abs() < 1e-6);
    assert_eq!(registered_bloom.interface.passes[1].entry_point, "fs_composite");
    assert_eq!(registered_bloom.interface.passes[1].reads, vec!["extract".to_owned()]);

    // Verify draw + reactive update on both `depth` and multi-pass `intensity` uniform!
    let mut renderer = factory.make_renderer();
    let _draw1 = player.scene.draw(&mut renderer, &mut factory);
    for sid in [fixed_sid, reactive_sid, bloom_sid] {
        let entry = player.scene.shaders.shader(sid).unwrap();
        assert_eq!(entry.draw_count, 1);
        assert_eq!(entry.last_error, None);
    }

    state.borrow_mut().tap_button("toggle");
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 2");
    assert!(player.scene.shaders.shader(fixed_sid).unwrap().depth, "cube_fixed stays depth == true");
    assert!(
        !player.scene.shaders.shader(reactive_sid).unwrap().depth,
        "cube_reactive depth must reactively update to false"
    );
    let (_, bloom_ubo) = player
        .scene
        .shaders
        .pack_frame_and_inputs(bloom_sid, 240.0, 120.0)
        .expect("bloom ubo");
    let intensity = f32::from_le_bytes(bloom_ubo[0..4].try_into().unwrap());
    assert!((intensity - 1.5).abs() < 1e-5, "bloom intensity must update to 1.5, got {intensity}");

    let _draw2 = player.scene.draw(&mut renderer, &mut factory);
    for sid in [fixed_sid, reactive_sid, bloom_sid] {
        let entry = player.scene.shaders.shader(sid).unwrap();
        assert_eq!(entry.draw_count, 2);
        assert_eq!(entry.last_error, None);
    }
}

#[test]
fn tier2_per_pass_feedback_and_model3d_presets_shadow_step_through_nux_engine() {
    const FEEDBACK_SIM_WGSL: &str = r#"
struct Inputs {
    /// default=0.94 range=0.8..0.999
    decay: f32,
};

/// @pass sim reads=sim.prev
@fragment
fn fs_sim(in: NuxVert) -> @location(0) vec4<f32> {
    let prev = textureSample(sim_prev, sim_prev_sampler, in.uv);
    let ptr = vec2<f32>(nux.pointer_x / max(nux.width, 1.0), nux.pointer_y / max(nux.height, 1.0));
    let brush = smoothstep(0.1, 0.0, length(in.uv - ptr)) * nux.pointer_down;
    return vec4<f32>(max(prev.rgb * input.decay, vec3<f32>(0.2, 0.9, 1.0) * brush), 1.0);
}

/// @pass display reads=sim
@fragment
fn fs_display(in: NuxVert) -> @location(0) vec4<f32> {
    return textureSample(sim, sim_sampler, in.uv);
}
"#;

    const TIER2_PROGRAM: &str = r#"use shader, model3d from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  view
    for e in stack(nav) key=e.id
      Home()

component Home
  state show_shadow = true
  action toggle_shadow
    show_shadow = false
  view
    column width=320 height=480 gap=12
      shader "shaders/sim.wgsl" id="sim_trail" width=200 height=120 decay=0.95
      model3d "assets/trophy.glb" id="m_sunset" width=120 height=120 environment="sunset" shadow=true
      model3d "assets/trophy.glb" id="m_neon" width=120 height=120 environment="neon" shadow=show_shadow
      button "Toggle" id="toggle" press=toggle_shadow
"#;

    let files = [
        ("main.pr", TIER2_PROGRAM),
        ("shaders/sim.wgsl", FEEDBACK_SIM_WGSL),
    ];
    let assets = [primer_compile::Asset {
        path: "assets/trophy.glb",
        kind: primer_compile::AssetKind::Model3d,
        bytes: 1_024,
    }];
    let (plan, names, scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
        .expect("compile Tier 2 program");
    assert!(
        !scene.assets.iter().any(|a| matches!(a, SceneAsset::Script { .. })),
        "Tier 2 program must have zero Luau scripts"
    );

    let sim_rstb = primer_folder::compile_hook_shader_asset(
        FEEDBACK_SIM_WGSL,
        primer_folder::ShaderHookKind::Surface,
        primer_folder::ShaderGeometryKind::Quad,
    )
    .expect("compile 2-pass per-pass feedback shader");

    let mut factory = RecordingFactory::new();
    let file = common::open_empty_file(320.0, 480.0, &scene.assets, &mut factory, None, |asset| {
        match asset {
            SceneAsset::Shader { path } if path == "shaders/sim.wgsl" => {
                common::AssetBytes::Owned(sim_rstb.clone())
            }
            _ => common::AssetBytes::Skip,
        }
    });

    let mut player = common::instantiate_player(&file, None, None);
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(ZeroLuauDriver { state: Rc::clone(&state) })));

    let step1 = player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 1");
    assert!(
        step1.owes_time,
        "per-pass <pass>.prev feedback must keep the frame loop active even without nux.time"
    );

    // 1. Verify per-pass feedback shader decoded cleanly into nux-engine with `feedback_passes = [0]`.
    let sim_sid = (0u32..32)
        .map(nux::engine::ShaderId)
        .find(|&sid| player.scene.shaders.shader(sid).is_some_and(|s| s.name == "sim_trail"))
        .expect("sim_trail shader");
    let sim_entry = player.scene.shaders.shader(sim_sid).unwrap();
    let sim_asset = player
        .scene
        .shaders
        .registered_asset(sim_entry.asset_id.expect("sim_trail asset_id"))
        .expect("registered sim_trail asset");
    assert_eq!(sim_asset.interface.passes.len(), 2);
    assert_eq!(sim_asset.interface.passes[0].reads, vec!["sim.prev".to_owned()]);
    assert_eq!(sim_asset.interface.passes[1].reads, vec!["sim".to_owned()]);
    assert!(sim_asset.interface.effective_uses_prev());
    assert!(sim_asset.interface.uses_feedback());
    let plan = sim_asset.interface.plan_passes().expect("plan passes");
    assert_eq!(plan.execution_order, vec![0, 1]);
    assert_eq!(plan.feedback_passes, vec![0]);

    // 2. Verify Model3d sunset/neon presets and fixed + reactive shadow in nux-engine.
    let find_model = |player: &nux::engine::EnginePlayer, target: &str| {
        (0u32..32)
            .map(nux::engine::Model3dId)
            .find(|&mid| player.scene.models.model(mid).is_some_and(|m| m.name == target))
            .unwrap_or_else(|| panic!("expected model3d named `{target}`"))
    };
    let sunset_mid = find_model(&player, "m_sunset");
    let neon_mid = find_model(&player, "m_neon");
    {
        let m_sunset = player.scene.models.model(sunset_mid).unwrap();
        assert_eq!(
            m_sunset.environment_preset,
            nux::engine::model3d::Model3dEnvironmentPreset::Sunset
        );
        assert!(m_sunset.shadow, "m_sunset must have shadow == true");

        let m_neon = player.scene.models.model(neon_mid).unwrap();
        assert_eq!(
            m_neon.environment_preset,
            nux::engine::model3d::Model3dEnvironmentPreset::Neon
        );
        assert!(m_neon.shadow, "m_neon must start with shadow == true");
    }

    let mut renderer = factory.make_renderer();
    let _draw1 = player.scene.draw(&mut renderer, &mut factory);
    assert_eq!(player.scene.shaders.shader(sim_sid).unwrap().draw_count, 1);
    assert_eq!(player.scene.shaders.shader(sim_sid).unwrap().last_error, None);

    // Toggle reactive shadow -> false.
    state.borrow_mut().tap_button("toggle");
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 2");
    assert!(player.scene.models.model(sunset_mid).unwrap().shadow);
    assert!(!player.scene.models.model(neon_mid).unwrap().shadow);
}
