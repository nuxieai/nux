//! Full-stack end-to-end execution tests for procedural `<scene3d>`:
//! Primer `.pr` + Luau `Scene3D<Inputs, Events>` + `Material3D` `.wgsl` + `.glb`
//!   -> `primer-compile` (`NXCB` plan + `Views` + `SceneAsset`)
//!   -> `primer-folder::compile_script_asset` & `compile_hook_shader_asset(..., Material3d, Quad)`
//!   -> `primer-machine` + `primer-scene-driver` (`surface_operations` + `surface_script_event_heard`)
//!   -> `nux-engine` (`EngineFile` + `EnginePlayer` + hardened `nuxie-luau-vm` + `Scene3dGpuCache`)
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePointerEvent, EngineStepInput, EngineWriter,
    NodeIdx, NodeKind, ObjectRef as EngineObjectRef, Scene3dId, ScriptEventPayload,
};
use nux_render_api::RecordingFactory;
use primer_compile::{Asset, AssetKind, Header, compile_with_scene_in};
use primer_folder::{
    ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset, compile_script_asset,
};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Record, RecordId, Side, Trigger, View, begin, step,
};
use primer_plan::{Number, On, Plan, SceneNames, Value};
use nux_scene_driver::{Operation, Stacked, surface_operations, surface_script_event_heard};
use primer_plan::SceneAsset;

const HEADER: Header<'static> = Header { app: "app", experience: "scene3d-e2e", version: 1 };

const HOLO_MATERIAL_WGSL: &str = r#"/// @material3d

struct Inputs {
    /// color default=#38bdf8
    tint: vec4<f32>,
    /// default=1.0 range=0..4
    pulse: f32,
}

fn vs_material(v: NuxVert3d) -> NuxVert3d {
    var out = v;
    out.position.y += sin(nux.time * 2.0 + v.position.x) * 0.02;
    return out;
}

fn fs_material(f: NuxFrag3d) -> NuxMaterialOut {
    var mat = nux_pbr_default(f);
    let n = normalize(f.world_normal);
    let v = normalize(nux.camera_pos.xyz - f.world_pos);
    let rim = pow(1.0 - max(dot(n, v), 0.0), 2.0);
    mat.emissive = input.tint.rgb * (0.3 + 0.7 * rim) * input.pulse;
    return mat;
}
"#;

const GAME_PR: &str = r#"use scene3d from "nux/graphics"

routes nav
  arena "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("arena"))
  view
    for e in stack(nav) key=e.id
      Arena()

component Arena
  state score = 0
  state pulse = 1.0
  action on_scored(points: number)
    score = score + points
  action boost
    pulse = 2.5
  view
    column width=320 height=480
      text `Score: ${score}` id="score_hud"
      scene3d "scripts/game.luau" id="arena" width=320 height=320 environment="studio" exposure=1.1 tone-mapping="agx" shadow="directional" pulse=pulse scored=on_scored
      button "Boost" id="boost" press=boost
"#;

const GAME_LUAU: &str = r#"
type Inputs = {
    pulse: Input<number>,
}

type Events = {
    scored: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
    local holo = scene:material("shaders/holo.wgsl")
    local trophy = scene:spawn(scene:model("assets/trophy.glb"), {
        position = vector.create(-1.5, 0, 0),
        scale = 0.5,
        tag = "trophy",
    })
    local target = scene:spawn(Mesh3D.box(2.0, 2.0, 2.0), {
        position = vector.create(0, 0, 0),
        material = holo,
        tag = "target",
    })
    local swarm = scene:spawnBatch(Mesh3D.box(0.1, 0.1, 0.1), 32, { material = holo })
    swarm:setCount(32)
    for i = 0, 31 do
        local a = (i / 32) * math.pi * 2
        swarm:setTransform(i, vector.create(math.cos(a) * 1.8, -0.5, math.sin(a) * 1.8), Quat.fromEuler(0, a, 0), 1)
        swarm:setColor(i, Color.rgb(56, 189, 248))
        swarm:setCustom(i, i / 32, 1, 0, 1)
    end
    scene:addLight({
        kind = "directional",
        direction = vector.create(-0.4, -1.0, -0.5),
        intensity = 2.0,
        castShadow = true,
    })
    scene.camera:setPosition(vector.create(0, 0, 5))
    scene.camera:lookAt(vector.create(0, 0, 0))
    scene.camera:perspective(45, 0.1, 100)

    return {
        pulse = 1.0,
        advance = function(self: Inputs, dt: number): boolean
            holo:set("pulse", self.pulse)
            trophy:setRotation(Quat.fromEuler(0, dt, 0))
            return target:alive()
        end,
        pointerDown = function(self: Inputs, ev: PointerEvent)
            local ray = scene.camera:screenToRay(ev.x, ev.y)
            local hit = scene:raycast(ray.origin, ray.dir, 50)
            if hit.hit and hit.tag == "target" then
                scene:emit("scored", 10)
                ev:consume()
            end
        end,
    }
end
"#;

const CONFIGURATOR_PR: &str = r#"use scene3d from "nux/graphics"

routes nav
  cfg "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("cfg"))
  view
    for e in stack(nav) key=e.id
      Configurator()

component Configurator
  state size = 1.0
  state updates = 0
  action bigger
    size = 2.5
  action mark_updated(count: number)
    updates = count
  view
    column width=320 height=480
      text `Updates: ${updates}` id="updates_hud"
      scene3d "scripts/configurator.luau" id="viewer" width=320 height=320 size=size updated=mark_updated
      button "Bigger" id="bigger" press=bigger
"#;

const CONFIGURATOR_LUAU: &str = r#"
type Inputs = {
    size: Input<number>,
}

type Events = {
    updated: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
    local cube = scene:spawn(Mesh3D.box(1, 1, 1), { tag = "hero" })
    scene.camera:setPosition(vector.create(0, 1.5, 4))
    scene.camera:lookAt(vector.create(0, 0, 0))
    local runs = 0
    return {
        size = 1.0,
        update = function(self: Inputs)
            runs += 1
            cube:setScale(self.size)
            scene:emit("updated", runs)
        end,
    }
end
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

    fn forward_script_event(&mut self, created_id: u64, name: &str, payload: &ScriptEventPayload) {
        let (instance, comp) = self.top();
        let value = match payload {
            ScriptEventPayload::None => None,
            ScriptEventPayload::Bool(b) => Some(Value::Bool(*b)),
            ScriptEventPayload::Number(n) => Number::new(*n).map(Value::Number),
            ScriptEventPayload::String(s) => Some(Value::text(s.as_str())),
        };
        let kind =
            surface_script_event_heard(&self.plan, &self.view, comp, instance, created_id, name, value)
                .unwrap_or_else(|e| panic!("surface_script_event_heard({name}) failed: {e:?}"));
        self.deliver(kind);
    }

    fn bound_text(&self, id: &str) -> String {
        let (instance, comp) = self.top();
        let t = self.plan.tables();
        let obj = self.names.object(comp, id).unwrap_or_else(|| panic!("no element {id:?}"));
        let inst_view = self
            .view
            .instances
            .iter()
            .find(|one| one.instance == instance)
            .and_then(|one| one.state.as_ref())
            .expect("instance state");
        let binding_idx = t
            .bindings_of(comp)
            .unwrap()
            .iter()
            .position(|b| b.object == obj && t.string(b.key) == Some("text"))
            .expect("text binding");
        match inst_view.written.get(binding_idx).and_then(Option::as_ref) {
            Some(Value::Text(s)) => s.as_str().to_owned(),
            other => panic!("expected text binding for {id:?}, got {other:?}"),
        }
    }
}

struct TestDriver {
    state: Rc<RefCell<MachineState>>,
}

impl EngineDriver for TestDriver {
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

fn find_first_scene3d(scene: &nux::engine::Scene) -> (NodeIdx, Scene3dId) {
    for idx in 0..scene.tree.slot_count() {
        let node = NodeIdx(idx as u32);
        if scene.tree.is_idx_alive(node) && scene.tree.kind(node) == NodeKind::Scene3d {
            return (node, Scene3dId(scene.tree.payload(node)));
        }
    }
    panic!("no live Scene3d node found in scene");
}

#[test]
fn scene3d_interactive_game_pointer_raycast_emits_to_primer_and_updates_hud() {
    let glb = minimal_valid_glb();
    let assets = [Asset {
        path: "assets/trophy.glb",
        kind: AssetKind::Model3d,
        bytes: glb.len() as u64,
    }];
    let files = [
        ("main.pr", GAME_PR),
        ("scripts/game.luau", GAME_LUAU),
        ("shaders/holo.wgsl", HOLO_MATERIAL_WGSL),
    ];

    let (plan, names, compiled_scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        match asset {
            SceneAsset::Script { path } => {
                let src = files.iter().find(|(p, _)| *p == path).expect("script source").1;
                let bc = compile_script_asset(src).expect("compile luau");
                file.register_script(path.as_str(), bc);
            }
            SceneAsset::Shader { path } => {
                let src = files.iter().find(|(p, _)| *p == path).expect("shader source").1;
                let rstb = compile_hook_shader_asset(
                    src,
                    ShaderHookKind::Material3d,
                    ShaderGeometryKind::Quad,
                )
                .expect("compile Material3D shader");
                file.register_shader(path.as_str(), rstb);
            }
            SceneAsset::Model3d { path } => {
                file.register_model3d(path.as_str(), glb.clone());
            }
            _ => {}
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    assert_eq!(state.borrow().bound_text("score_hud"), "Score: 0");

    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver { state: Rc::clone(&state) })));

    // Step 0: materialize scene, initialize Luau controller, run first advance & draw.
    let init_out = player
        .step(&EngineStepInput { dt: 1.0 / 60.0, ..EngineStepInput::default() })
        .expect("init step");

    let (s3_node, s3_id) = find_first_scene3d(&player.scene);
    {
        let entry = player.scene.scene3d.entry(s3_id).expect("scene3d entry");
        assert!(entry.last_error.is_none(), "unexpected luau error: {:?}", entry.last_error);
        let w = entry.world.borrow();
        assert_eq!(w.live_entity_count, 2, "trophy + target box");
        assert_eq!(w.total_batch_instances, 32, "32 instanced ring cubes");
        assert_eq!(w.live_light_count, 1, "directional shadow light");
    }
    assert!(init_out.owes_time, "active game advance() returning true must owe time");

    // Draw through RecordingFactory to verify ORE submission & scene3d_drawn stats.
    let mut factory = RecordingFactory::new();
    let mut renderer = factory.make_renderer();
    let draw_stats = player.scene.draw(&mut renderer, &mut factory);
    // RecordingFactory has no GPU ORE device, so no composite image is emitted
    // and `draw_count` stays 0 until a real GPU device executes the pass.
    assert_eq!(draw_stats.draw.scene3d_drawn, 0);
    assert_eq!(player.scene.scene3d.entry(s3_id).expect("scene3d").draw_count, 0);

    // Find center of the `<scene3d>` node's layout bounds in artboard space.
    let box_node = player.scene.tree.parent(s3_node);
    let aabb = player.scene.node_world_bounds(box_node.0).expect("scene3d box bounds");
    let tap_x = (aabb.min_x + aabb.max_x) * 0.5;
    let tap_y = (aabb.min_y + aabb.max_y) * 0.5;

    // Tap off-target top-right corner of `<scene3d>` -> raycast misses cleanly without error or emit.
    let miss_out = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![EnginePointerEvent::Down {
                x: aabb.max_x - 4.0,
                y: aabb.min_y + 4.0,
                pointer_id: 2,
            }],
            ..EngineStepInput::default()
        })
        .expect("miss tap step");
    assert!(
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error.is_none(),
        "off-target raycast miss must not throw a Luau error: {:?}",
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error
    );
    assert!(!miss_out.taken_pointer, "unconsumed miss must not capture pointer");
    assert!(miss_out.script_events.is_empty(), "miss must not emit scored");

    // Tap center of `<scene3d>` -> raycast hits target box -> emits `scored(10)`.
    let tap_out = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![EnginePointerEvent::Down {
                x: tap_x,
                y: tap_y,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("tap step");

    assert!(tap_out.pointer_hit, "pointer down on scene3d must hit");
    assert!(tap_out.taken_pointer, "ev:consume() must claim pointer");
    assert_eq!(tap_out.script_events.len(), 1);
    assert_eq!(tap_out.script_events[0].name, "scored");
    assert_eq!(tap_out.script_events[0].payload, ScriptEventPayload::Number(10.0));

    // Route the script event back into Primer machine and step once to apply HUD writes.
    for ev in &tap_out.script_events {
        let Some(EngineObjectRef::Id(created_id)) = ev.object else {
            panic!("expected command-created Scene3d ObjectRef::Id, got {:?}", ev.object);
        };
        state.borrow_mut().forward_script_event(created_id, &ev.name, &ev.payload);
    }
    player
        .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
        .expect("apply HUD update step");

    assert_eq!(
        state.borrow().bound_text("score_hud"),
        "Score: 10",
        "Primer HUD text must reflect score emitted from Luau raycast"
    );
}

#[test]
fn scene3d_reactive_configurator_update_only_sleeps_at_zero_idle_cost() {
    let files = [
        ("main.pr", CONFIGURATOR_PR),
        ("scripts/configurator.luau", CONFIGURATOR_LUAU),
    ];

    let (plan, names, compiled_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        if let SceneAsset::Script { path } = asset {
            let src = files.iter().find(|(p, _)| *p == path).expect("script source").1;
            let bc = compile_script_asset(src).expect("compile luau");
            file.register_script(path.as_str(), bc);
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver { state: Rc::clone(&state) })));

    // Initial step: update(self) runs once with size=1.0, emits updated(1), then sleeps!
    let init_out = player
        .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
        .expect("init step");
    assert!(!init_out.owes_time, "update-only configurator must sleep with owes_time == false");
    assert_eq!(init_out.script_events.len(), 1);
    assert_eq!(init_out.script_events[0].name, "updated");
    assert_eq!(init_out.script_events[0].payload, ScriptEventPayload::Number(1.0));
    for ev in &init_out.script_events {
        let Some(EngineObjectRef::Id(cid)) = ev.object else { panic!("expected Id") };
        state.borrow_mut().forward_script_event(cid, &ev.name, &ev.payload);
    }
    assert_eq!(state.borrow().bound_text("updates_hud"), "Updates: 1");

    // Idle frame: 0%-idle -> update must NOT fire again!
    let idle_out = player
        .step(&EngineStepInput { dt: 1.0 / 60.0, ..EngineStepInput::default() })
        .expect("idle step");
    assert!(!idle_out.owes_time);
    assert_eq!(idle_out.advance.scene3d.scenes_advanced, 0);
    assert!(idle_out.script_events.is_empty());

    // Tap Primer button ("bigger") -> sets size = 2.5 -> wakes update(self) ONCE -> returns to sleep!
    state.borrow_mut().tap_button("bigger");
    let wake_out = player
        .step(&EngineStepInput { dt: 1.0 / 60.0, ..EngineStepInput::default() })
        .expect("wake step");
    assert!(!wake_out.owes_time, "configurator must return to sleep after reactive update");
    assert_eq!(wake_out.script_events.len(), 1);
    assert_eq!(wake_out.script_events[0].payload, ScriptEventPayload::Number(2.0));
    for ev in &wake_out.script_events {
        let Some(EngineObjectRef::Id(cid)) = ev.object else { panic!("expected Id") };
        state.borrow_mut().forward_script_event(cid, &ev.name, &ev.payload);
    }
    assert_eq!(state.borrow().bound_text("updates_hud"), "Updates: 2");

    let (_, s3_id) = find_first_scene3d(&player.scene);
    let entry = player.scene.scene3d.entry(s3_id).expect("scene3d entry");
    let w = entry.world.borrow();
    assert!((w.local_scale[0][0] - 2.5).abs() < 1e-4, "cube scale must update to 2.5");
}

#[test]
fn scene3d_dispatches_declared_video_named_events_end_to_end() {
    const TIMELINE_PR: &str = r#"use scene3d from "nux/graphics"

routes nav
  stage "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("stage"))
  view
    for e in stack(nav) key=e.id
      Stage()

component Stage
  state tick = 1
  state paused_hits = 0
  state playing_hits = 0
  state cur_time = 0
  state cur_dur = 0

  action on_pause
    paused_hits = paused_hits + 1

  action on_playing
    playing_hits = playing_hits + 1

  action on_time(secs: number)
    cur_time = secs

  action on_dur(secs: number)
    cur_dur = secs

  view
    column width=320 height=480
      text `p=${paused_hits} pl=${playing_hits} t=${cur_time} d=${cur_dur}` id="hud"
      scene3d "scripts/timeline.luau" id="stage3d" width=320 height=320 tick=tick press=on_pause pause=on_pause playing=on_playing timeupdate=on_time durationchange=on_dur
"#;

    const TIMELINE_LUAU: &str = r#"
type Inputs = {
    tick: Input<number>,
}
type Events = {
    pause: Event,
    playing: Event,
    timeupdate: Event<number>,
    durationchange: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
    return {
        tick = 1,
        update = function(self: Inputs)
            scene:emit("pause")
            scene:emit("playing")
            scene:emit("timeupdate", 4.5)
            scene:emit("durationchange", 30.0)
        end,
    }
end
"#;

    let files = [
        ("main.pr", TIMELINE_PR),
        ("scripts/timeline.luau", TIMELINE_LUAU),
    ];

    let (plan, names, compiled_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        if let SceneAsset::Script { path } = asset {
            let src = files.iter().find(|(p, _)| *p == path).expect("script source").1;
            let bc = compile_script_asset(src).expect("compile luau");
            file.register_script(path.as_str(), bc);
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver { state: Rc::clone(&state) })));

    let out = player
        .step(&EngineStepInput { dt: 0.0, ..EngineStepInput::default() })
        .expect("step");
    assert_eq!(out.script_events.len(), 4, "expected all 4 declared events emitted");
    let mut scene3d_created_id = None;
    for ev in &out.script_events {
        let Some(EngineObjectRef::Id(cid)) = ev.object else {
            panic!("expected Scene3d ObjectRef::Id, got {:?}", ev.object);
        };
        scene3d_created_id = Some(cid);
        state.borrow_mut().forward_script_event(cid, &ev.name, &ev.payload);
    }

    assert_eq!(
        state.borrow().bound_text("hud"),
        "p=1 pl=1 t=4.5 d=30",
        "declared pause/playing/timeupdate/durationchange events must dispatch on <scene3d>"
    );

    // Built-in `tap` remains rejected by `surface_script_event_heard` even when `press=` is wired.
    let cid = scene3d_created_id.expect("scene3d created_id");
    let (instance, comp) = state.borrow().top();
    let tap_res = surface_script_event_heard(
        &state.borrow().plan,
        &state.borrow().view,
        comp,
        instance,
        cid,
        "tap",
        None,
    );
    assert!(
        matches!(tap_res, Err(nux_scene_driver::Uncarried::NoHandler { ref event, .. }) if event == "tap"),
        "built-in `tap` must still be rejected by surface_script_event_heard, got {tap_res:?}"
    );
}

#[test]
fn drag_timeline_scrubs_shader_model3d_and_scene3d_inputs_end_to_end() {
    const SCRUB_WGSL: &str = r#"
struct Inputs {
    /// default=0.0 range=0..1
    progress: f32,
    /// color default=#000000
    tint: vec4<f32>,
};

@group(1) @binding(0) var<uniform> input: Inputs;

@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    return vec4<f32>(input.tint.rgb * input.progress, 1.0);
}
"#;

    const SCRUB_LUAU: &str = r#"
type Inputs = {
    progress: Input<number>,
}
type Events = {}

return function(scene: Scene3D<Inputs, Events>)
    local cube = scene:spawn(Mesh3D.box(1, 1, 1), { tag = "hero" })
    return {
        progress = 0.0,
        update = function(self: Inputs)
            cube:setPosition(vector.create(self.progress * 10.0, 0, 0))
        end,
    }
end
"#;

    const SCRUB_PR: &str = r##"use shader, model3d, scene3d from "nux/graphics"

keyframes shader_drag
  0% progress=0 tint=#000000
  100% progress=1 tint=#ff8040

keyframes model_drag
  0% yaw=-20 pitch=-10
  100% yaw=20 pitch=10

keyframes scene_drag
  0% progress=0 exposure=1
  100% progress=1 exposure=2

routes nav
  stage "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("stage"))
  view
    for e in stack(nav) key=e.id
      Stage()

component Stage
  state count = 0
  action done
    count = count + 1
  view
    column width=320 height=480 gap=8
      box id="card" width=240 height=60 swiperight=done -primer-drag-timeline="--swipe x"
        text "Drag"
      shader "shaders/scrub.wgsl" id="fx" width=120 height=80 animation="shader_drag linear" animation-timeline="--swipe"
      model3d "assets/trophy.glb" id="trophy" width=120 height=80 animation="model_drag linear" animation-timeline="--swipe"
      scene3d "scripts/scrub.luau" id="arena" width=120 height=80 animation="scene_drag linear" animation-timeline="--swipe"
"##;

    let assets = [Asset {
        path: "assets/trophy.glb",
        kind: AssetKind::Model3d,
        bytes: 1024,
    }];
    let files = [
        ("main.pr", SCRUB_PR),
        ("shaders/scrub.wgsl", SCRUB_WGSL),
        ("scripts/scrub.luau", SCRUB_LUAU),
    ];

    let (plan, names, compiled_scene) = compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        match asset {
            SceneAsset::Script { path } => {
                let src = files.iter().find(|(p, _)| *p == path).expect("script source").1;
                let bc = compile_script_asset(src).expect("compile luau");
                file.register_script(path.as_str(), bc);
            }
            SceneAsset::Shader { path } => {
                let src = files.iter().find(|(p, _)| *p == path).expect("shader source").1;
                let compiled = compile_hook_shader_asset(src, ShaderHookKind::Surface, ShaderGeometryKind::Quad)
                    .expect("compile wgsl");
                file.register_shader(path.as_str(), compiled);
            }
            _ => {}
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver { state: Rc::clone(&state) })));

    // Initial frame at drag = 0.
    player
        .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
        .expect("step 0");

    let card_bounds = common::bounds_by_name(&player.scene, "card").expect("card bounds");
    let cx = card_bounds[0] + card_bounds[2] * 0.5;
    let cy = card_bounds[1] + card_bounds[3] * 0.5;

    let read_graphics = |player: &nux::engine::EnginePlayer| -> (f32, u32, f32, f32, f32, f32) {
        let mut progress_f = f32::NAN;
        let mut tint_c = 0u32;
        let mut yaw = f32::NAN;
        let mut pitch = f32::NAN;
        let mut s3d_exposure = f32::NAN;
        let mut cube_x = f32::NAN;
        for raw in 0..player.scene.tree.slot_count() {
            let idx = NodeIdx(raw as u32);
            if !player.scene.tree.is_idx_alive(idx) {
                continue;
            }
            match player.scene.tree.kind(idx) {
                NodeKind::ShaderInput => {
                    if let Some(slot) = player.scene.shaders.input_slot(player.scene.tree.payload(idx)) {
                        match (&slot.name[..], &slot.value) {
                            ("progress", nux::engine::shader::ShaderInputSlotValue::Float(v)) => progress_f = *v,
                            ("tint", nux::engine::shader::ShaderInputSlotValue::Color(c)) => tint_c = *c,
                            _ => {}
                        }
                    }
                }
                NodeKind::Model3d => {
                    if let Some(m) = player.scene.models.model(nux::engine::Model3dId(player.scene.tree.payload(idx))) {
                        yaw = m.yaw;
                        pitch = m.pitch;
                    }
                }
                NodeKind::Scene3d => {
                    if let Some(entry) = player.scene.scene3d.entry(Scene3dId(player.scene.tree.payload(idx))) {
                        let w = entry.world.borrow();
                        s3d_exposure = w.exposure;
                        if let Some(pos) = w.local_pos.first() {
                            cube_x = pos[0];
                        }
                    }
                }
                _ => {}
            }
        }
        (progress_f, tint_c, yaw, pitch, s3d_exposure, cube_x)
    };

    // At rest (progress = 0): shader progress=0, model3d yaw=-20/pitch=-10, scene3d exposure=1 & cube_x=0.
    let (p0, c0, yaw0, pitch0, exp0, cx0) = read_graphics(&player);
    assert!((p0 - 0.0).abs() < 0.02, "rest shader progress ~0, got {p0}");
    assert_eq!(c0 & 0x00FF_FFFF, 0x000000, "rest shader tint #000000, got {c0:#010x}");
    assert!((yaw0 - (-20.0)).abs() < 0.5, "rest model3d yaw ~-20, got {yaw0}");
    assert!((pitch0 - (-10.0)).abs() < 0.5, "rest model3d pitch ~-10, got {pitch0}");
    assert!((exp0 - 1.0).abs() < 0.05, "rest scene3d exposure ~1.0, got {exp0}");
    assert!((cx0 - 0.0).abs() < 0.05, "rest scene3d cube_x ~0.0, got {cx0}");

    // Drag halfway (+32pt of 64pt travel -> progress = 0.5):
    player
        .step(&EngineStepInput {
            dt: 0.016,
            pointer_events: vec![EnginePointerEvent::Down {
                x: cx,
                y: cy,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("down");
    player
        .step(&EngineStepInput {
            dt: 0.016,
            pointer_events: vec![EnginePointerEvent::Move {
                x: cx + 32.0,
                y: cy,
                pointer_id: 1,
                dt: 0.05,
            }],
            ..EngineStepInput::default()
        })
        .expect("move 32");

    let (p50, c50, yaw50, pitch50, exp50, cx50) = read_graphics(&player);
    assert!((p50 - 0.5).abs() < 0.03, "at +32pt shader progress ~0.5, got {p50}");
    let r50 = (c50 >> 16) & 0xFF;
    let g50 = (c50 >> 8) & 0xFF;
    assert!((120..=135).contains(&r50) && (58..=70).contains(&g50), "at +32pt shader tint ~midway to #ff8040, got {c50:#010x}");
    assert!(yaw50.abs() < 1.0, "at +32pt model3d yaw ~0, got {yaw50}");
    assert!(pitch50.abs() < 1.0, "at +32pt model3d pitch ~0, got {pitch50}");
    assert!((exp50 - 1.5).abs() < 0.05, "at +32pt scene3d exposure ~1.5, got {exp50}");
    assert!((cx50 - 5.0).abs() < 0.25, "at +32pt scene3d cube_x ~5.0 (via ScriptInputNumber), got {cx50}");

    // Lift below threshold -> springs back to 0 in lockstep!
    player
        .step(&EngineStepInput {
            dt: 0.016,
            pointer_events: vec![EnginePointerEvent::Up {
                x: cx + 32.0,
                y: cy,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("up");
    for _ in 0..45 {
        player
            .step(&EngineStepInput { dt: 0.016, ..EngineStepInput::default() })
            .expect("spring step");
    }
    let (p_end, _, yaw_end, pitch_end, exp_end, cx_end) = read_graphics(&player);
    assert!(p_end.abs() < 0.02, "sprang back shader progress ~0, got {p_end}");
    assert!((yaw_end - (-20.0)).abs() < 0.5, "sprang back model3d yaw ~-20, got {yaw_end}");
    assert!((pitch_end - (-10.0)).abs() < 0.5, "sprang back model3d pitch ~-10, got {pitch_end}");
    assert!((exp_end - 1.0).abs() < 0.05, "sprang back scene3d exposure ~1.0, got {exp_end}");
    assert!(cx_end.abs() < 0.1, "sprang back scene3d cube_x ~0.0, got {cx_end}");
}

fn rigged_morphed_mascot_glb() -> Vec<u8> {
    use std::f32::consts::FRAC_PI_2;

    let mut bin = Vec::new();
    let mut bvs = Vec::new();
    let mut accs = Vec::new();
    fn push_f32s(
        bin: &mut Vec<u8>,
        bvs: &mut Vec<String>,
        accs: &mut Vec<String>,
        vals: &[f32],
        acc_type: &str,
        count: usize,
    ) -> usize {
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let off = bin.len();
        for &v in vals {
            bin.extend_from_slice(&v.to_le_bytes());
        }
        let len = bin.len() - off;
        let bv_idx = bvs.len();
        bvs.push(format!(
            r#"{{"buffer":0,"byteOffset":{off},"byteLength":{len}}}"#
        ));
        let acc_idx = accs.len();
        accs.push(format!(
            r#"{{"bufferView":{bv_idx},"componentType":5126,"count":{count},"type":"{acc_type}"}}"#
        ));
        acc_idx
    }

    let pos_acc = push_f32s(
        &mut bin,
        &mut bvs,
        &mut accs,
        &[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0],
        "VEC3",
        3,
    );
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let j_off = bin.len();
    bin.extend_from_slice(&[1u8, 0, 0, 0, 1, 0, 0, 0, 1, 0, 0, 0]);
    let j_bv = bvs.len();
    bvs.push(format!(
        r#"{{"buffer":0,"byteOffset":{j_off},"byteLength":12}}"#
    ));
    let joints_acc = accs.len();
    accs.push(format!(
        r#"{{"bufferView":{j_bv},"componentType":5121,"count":3,"type":"VEC4"}}"#
    ));
    let weights_acc = push_f32s(
        &mut bin,
        &mut bvs,
        &mut accs,
        &[1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
        "VEC4",
        3,
    );
    let identity: [f32; 16] = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 1.0,
    ];
    let mut ibms = Vec::with_capacity(32);
    ibms.extend_from_slice(&identity);
    ibms.extend_from_slice(&identity);
    let ibm_acc = push_f32s(&mut bin, &mut bvs, &mut accs, &ibms, "MAT4", 2);
    let morph0_acc = push_f32s(
        &mut bin,
        &mut bvs,
        &mut accs,
        &[0.0, 0.1, 0.0, 0.0, 0.1, 0.0, 0.0, 0.1, 0.0],
        "VEC3",
        3,
    );
    let morph1_acc = push_f32s(
        &mut bin,
        &mut bvs,
        &mut accs,
        &[0.0, 0.2, 0.0, 0.0, 0.2, 0.0, 0.0, 0.2, 0.0],
        "VEC3",
        3,
    );
    let time_acc = push_f32s(&mut bin, &mut bvs, &mut accs, &[0.0, 1.0], "SCALAR", 2);

    let (s45, c45) = (FRAC_PI_2 * 0.5).sin_cos();
    let q_id = [0.0f32, 0.0, 0.0, 1.0];
    let q_y90_neg = [0.0f32, -s45, 0.0, -c45];

    let mut make_clip = |name: &str, t: [f32; 3], r: [f32; 4], w: [f32; 2]| -> String {
        let t_acc = push_f32s(
            &mut bin,
            &mut bvs,
            &mut accs,
            &[t[0], t[1], t[2], t[0], t[1], t[2]],
            "VEC3",
            2,
        );
        let r_acc = push_f32s(
            &mut bin,
            &mut bvs,
            &mut accs,
            &[r[0], r[1], r[2], r[3], r[0], r[1], r[2], r[3]],
            "VEC4",
            2,
        );
        let w_acc = push_f32s(
            &mut bin,
            &mut bvs,
            &mut accs,
            &[w[0], w[1], w[0], w[1]],
            "SCALAR",
            4,
        );
        format!(
            r#"{{"name":"{name}","samplers":[{{"input":{time_acc},"output":{t_acc},"interpolation":"LINEAR"}},{{"input":{time_acc},"output":{r_acc},"interpolation":"LINEAR"}},{{"input":{time_acc},"output":{w_acc},"interpolation":"LINEAR"}}],"channels":[{{"sampler":0,"target":{{"node":2,"path":"translation"}}}},{{"sampler":1,"target":{{"node":2,"path":"rotation"}}}},{{"sampler":2,"target":{{"node":0,"path":"weights"}}}}]}}"#
        )
    };
    let clip_idle = make_clip("Idle", [0.0, 2.0, 0.0], q_id, [0.0, 0.2]);
    let clip_wave = make_clip("Wave", [0.0, 4.0, 0.0], q_y90_neg, [0.8, 1.0]);

    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"buffers":[{{"byteLength":{}}}],"bufferViews":[{}],"accessors":[{}],"meshes":[{{"extras":{{"targetNames":["Blink","Smile"]}},"weights":[0.0,0.0],"primitives":[{{"attributes":{{"POSITION":{pos_acc},"JOINTS_0":{joints_acc},"WEIGHTS_0":{weights_acc}}},"targets":[{{"POSITION":{morph0_acc}}},{{"POSITION":{morph1_acc}}}]}}]}}],"skins":[{{"joints":[1,2],"inverseBindMatrices":{ibm_acc}}}],"nodes":[{{"name":"BodyMesh","mesh":0,"skin":0}},{{"name":"Root","translation":[0,1,0],"children":[2]}},{{"name":"Head","translation":[0,2,0]}}],"animations":[{clip_idle},{clip_wave}],"scenes":[{{"nodes":[0,1]}}],"scene":0}}"#,
        bin.len(),
        bvs.join(","),
        accs.join(","),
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

#[test]
fn scene3d_mascot_crossfade_additive_bones_sockets_and_morph_clear_end_to_end() {
    const MASCOT_PR: &str = r#"use scene3d from "nux/graphics"

routes nav
  stage "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("stage"))
  view
    for e in stack(nav) key=e.id
      Stage()

component Stage
  state phase = 0
  state verified = 0
  action on_verified(code: number)
    verified = code
  action wave
    phase = 1
  view
    column width=320 height=480
      text `Verified: ${verified}` id="status_hud"
      scene3d "scripts/mascot.luau" id="stage" width=320 height=320 phase=phase verified=on_verified
      button "Wave" id="wave_btn" press=wave
"#;

    const MASCOT_LUAU: &str = r#"
type Inputs = {
    phase: Input<number>,
}

type Events = {
    verified: Event<number>,
}

return function(scene: Scene3D<Inputs, Events>)
    local model = scene:model("assets/mascot.glb")
    local morphs = model:morphNames()
    assert(#morphs == 2 and morphs[1] == "Blink" and morphs[2] == "Smile", "morphNames mismatch")

    local mascot = scene:spawn(model, { position = vector.create(2, 0, 0), tag = "mascot" })
    local hat = scene:spawn(Mesh3D.box(0.4, 0.2, 0.4), { tag = "hat" })
    assert(hat:boneWorldPosition("Head") == nil and hat:boneWorldRotation("Head") == nil, "mesh has no skeleton")

    mascot:playClip("Idle")
    mascot:setMorphWeight("Blink", 0.5)
    mascot:setMorphWeight(1, 0.9)

    scene.camera:setPosition(vector.create(0, 3, 8))
    scene.camera:lookAt(vector.create(2, 3, 0))

    local crossfading = false
    local elapsed = 0
    local emittedMid = false
    local emittedDone = false

    return {
        phase = 0,
        update = function(self: Inputs)
            if self.phase == 1 and not crossfading then
                crossfading = true
                elapsed = 0
                mascot:crossfadeClip("Wave", 0.4, { loop = true, speed = 1.0 })
                mascot:setBoneEuler("Head", 0.5, 0, 0, { additive = true, weight = 0.5 })
            end
        end,
        advance = function(self: Inputs, dt: number): boolean
            local hp = mascot:boneWorldPosition("Head")
            local hr = mascot:boneWorldRotation("Head")
            assert(hp ~= nil and hr ~= nil, "Head bone world transform missing")
            hat:setPosition(hp)
            hat:setRotation(hr)

            if crossfading then
                elapsed += dt
                if not emittedMid and elapsed >= 0.19 then
                    emittedMid = true
                    -- Midpoint of Idle (y=3) -> Wave (y=5): hat y ~= 4.0
                    assert(math.abs(hp.x - 2.0) < 0.05 and math.abs(hp.y - 4.0) < 0.15, "midpoint bone position mismatch")
                    mascot:clearMorphWeight("Blink")
                    scene:emit("verified", 1)
                elseif not emittedDone and elapsed >= 0.42 then
                    emittedDone = true
                    -- Crossfade completed to Wave (y=5)
                    assert(math.abs(hp.y - 5.0) < 0.05, "completed crossfade bone position mismatch")
                    mascot:clearMorphWeight()
                    mascot:clearBoneOverride("Head")
                    scene:emit("verified", 2)
                    return false
                end
            end
            return true
        end,
    }
end
"#;

    let glb = rigged_morphed_mascot_glb();
    let assets = [Asset {
        path: "assets/mascot.glb",
        kind: AssetKind::Model3d,
        bytes: glb.len() as u64,
    }];
    let files = [("main.pr", MASCOT_PR), ("scripts/mascot.luau", MASCOT_LUAU)];
    let (plan, names, compiled_scene) =
        compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        match asset {
            SceneAsset::Script { path } => {
                let src = files
                    .iter()
                    .find(|(p, _)| *p == path)
                    .expect("script source")
                    .1;
                let bc = compile_script_asset(src).expect("compile luau");
                file.register_script(path.as_str(), bc);
            }
            SceneAsset::Model3d { path } => {
                file.register_model3d(path.as_str(), glb.clone());
            }
            _ => {}
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver {
        state: Rc::clone(&state),
    })));

    // Step 0: init + Idle pose; hat attaches to Idle Head at (2, 3, 0).
    let mut factory = RecordingFactory::new();
    let mut renderer = factory.make_renderer();
    player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 0");
    let _ = player.scene.draw(&mut renderer, &mut factory);
    let (_, s3_id) = find_first_scene3d(&player.scene);
    assert!(
        player
            .scene
            .scene3d
            .entry(s3_id)
            .expect("scene3d entry")
            .last_error
            .is_none(),
        "unexpected init luau error: {:?}",
        player
            .scene
            .scene3d
            .entry(s3_id)
            .expect("scene3d entry")
            .last_error
    );

    // Trigger "Wave" action to kick off smooth 0.4s crossfade + additive gaze override.
    state.borrow_mut().tap_button("wave_btn");
    let _ = player
        .step(&EngineStepInput {
            dt: 0.0,
            ..EngineStepInput::default()
        })
        .expect("apply wave action");

    // Step 0.2s -> midpoint emits verified(1), hat sits at Head midpoint (2, 4, 0), draw succeeds.
    let mid_out = player
        .step(&EngineStepInput {
            dt: 0.2,
            ..EngineStepInput::default()
        })
        .expect("step midpoint");
    let _ = player.scene.draw(&mut renderer, &mut factory);
    assert!(
        player
            .scene
            .scene3d
            .entry(s3_id)
            .expect("scene3d entry")
            .last_error
            .is_none(),
        "unexpected midpoint luau error: {:?}",
        player
            .scene
            .scene3d
            .entry(s3_id)
            .expect("scene3d entry")
            .last_error
    );
    for ev in &mid_out.script_events {
        let EngineObjectRef::Id(created_id) = ev.object.expect("object ref") else {
            panic!("expected created id");
        };
        state
            .borrow_mut()
            .forward_script_event(created_id, &ev.name, &ev.payload);
    }
    let _ = player
        .step(&EngineStepInput {
            dt: 0.0,
            ..EngineStepInput::default()
        })
        .expect("apply midpoint hud");
    assert_eq!(state.borrow().bound_text("status_hud"), "Verified: 1");

    // Step 0.25s -> crossfade completes, emits verified(2), morphs & bone overrides cleared, hat at (2, 5, 0).
    let done_out = player
        .step(&EngineStepInput {
            dt: 0.25,
            ..EngineStepInput::default()
        })
        .expect("step complete");
    let _ = player.scene.draw(&mut renderer, &mut factory);
    assert!(
        player
            .scene
            .scene3d
            .entry(s3_id)
            .expect("scene3d entry")
            .last_error
            .is_none(),
        "unexpected completion luau error: {:?}",
        player
            .scene
            .scene3d
            .entry(s3_id)
            .expect("scene3d entry")
            .last_error
    );
    for ev in &done_out.script_events {
        let EngineObjectRef::Id(created_id) = ev.object.expect("object ref") else {
            panic!("expected created id");
        };
        state
            .borrow_mut()
            .forward_script_event(created_id, &ev.name, &ev.payload);
    }
    let _ = player
        .step(&EngineStepInput {
            dt: 0.0,
            ..EngineStepInput::default()
        })
        .expect("apply complete hud");
    assert_eq!(state.borrow().bound_text("status_hud"), "Verified: 2");
}

#[test]
fn model3d_and_scene3d_mount_and_spawn_ext_texture_webp_glb_end_to_end() {
    const VALID_2X1_WEBP: &[u8] = &[
        0x52, 0x49, 0x46, 0x46, 0x22, 0x00, 0x00, 0x00, 0x57, 0x45, 0x42, 0x50, 0x56, 0x50, 0x38,
        0x4c, 0x15, 0x00, 0x00, 0x00, 0x2f, 0x01, 0x00, 0x00, 0x10, 0x0f, 0x70, 0x04, 0xbc, 0x43,
        0xc2, 0x9f, 0x67, 0xb8, 0x80, 0x31, 0xa2, 0x02, 0x11, 0xfd, 0x0f, 0x00,
    ];
    const EXPECTED_RGBA: [u8; 8] = [240, 120, 60, 128, 128, 128, 255, 0];
    let mut bin = Vec::new();
    for f in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bin.extend_from_slice(&f.to_le_bytes());
    }
    let img_offset = bin.len();
    bin.extend_from_slice(VALID_2X1_WEBP);
    while bin.len() % 4 != 0 {
        bin.push(0);
    }
    let json_str = format!(
        r#"{{"asset":{{"version":"2.0"}},"extensionsUsed":["EXT_texture_webp"],"extensionsRequired":["EXT_texture_webp"],"buffers":[{{"byteLength":{}}}],"bufferViews":[{{"buffer":0,"byteOffset":0,"byteLength":36}},{{"buffer":0,"byteOffset":{img_offset},"byteLength":{}}}],"accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}}],"images":[{{"bufferView":1,"mimeType":"image/webp"}}],"textures":[{{"extensions":{{"EXT_texture_webp":{{"source":0}}}}}}],"materials":[{{"pbrMetallicRoughness":{{"baseColorTexture":{{"index":0}}}}}}],"meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"material":0}}]}}],"nodes":[{{"mesh":0}}],"scenes":[{{"nodes":[0]}}],"scene":0}}"#,
        bin.len(),
        VALID_2X1_WEBP.len()
    );
    let mut json = json_str.into_bytes();
    while json.len() % 4 != 0 {
        json.push(b' ');
    }
    let total = 12 + 8 + json.len() + 8 + bin.len();
    let mut webp_glb = Vec::with_capacity(total);
    webp_glb.extend_from_slice(b"glTF");
    webp_glb.extend_from_slice(&2u32.to_le_bytes());
    webp_glb.extend_from_slice(&(total as u32).to_le_bytes());
    webp_glb.extend_from_slice(&(json.len() as u32).to_le_bytes());
    webp_glb.extend_from_slice(&0x4E4F_534Au32.to_le_bytes());
    webp_glb.extend_from_slice(&json);
    webp_glb.extend_from_slice(&(bin.len() as u32).to_le_bytes());
    webp_glb.extend_from_slice(&0x004E_4942u32.to_le_bytes());
    webp_glb.extend_from_slice(&bin);

    const WEBP_PR: &str = r##"use model3d, scene3d from "nux/graphics"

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
      Page()

component Page
  view
    column width=320 height=480
      model3d "assets/webp_hero.glb" id="hero_m3d" width=160 height=160
      scene3d "scripts/stage.luau" id="hero_s3d" width=160 height=160
"##;

    const STAGE_LUAU: &str = r#"type Inputs = {}

return function(scene: Scene3D<Inputs>)
    local m = scene:model("assets/webp_hero.glb")
    assert(m ~= nil, "EXT_texture_webp model must load in scene3d")
    scene:spawn(m, { tag = "hero" })
    return {
        advance = function(self: Inputs, dt: number): boolean
            return false
        end,
    }
end
"#;

    let files = [("main.pr", WEBP_PR), ("scripts/stage.luau", STAGE_LUAU)];
    let assets = [Asset {
        path: "assets/webp_hero.glb",
        kind: AssetKind::Model3d,
        bytes: webp_glb.len() as u64,
    }];
    let (plan, names, compiled_scene) =
        compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        match asset {
            SceneAsset::Script { path } => {
                let src = files
                    .iter()
                    .find(|(p, _)| *p == path)
                    .expect("script source")
                    .1;
                let bc = compile_script_asset(src).expect("compile luau");
                file.register_script(path.as_str(), bc);
            }
            SceneAsset::Model3d { path } => {
                file.register_model3d_validated(path.as_str(), webp_glb.clone())
                    .expect("register EXT_texture_webp GLB");
            }
            _ => {}
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver {
        state: Rc::clone(&state),
    })));

    let mut factory = RecordingFactory::new();
    let mut renderer = factory.make_renderer();
    player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 0");
    let _ = player.scene.draw(&mut renderer, &mut factory);

    // Verify the standalone `<model3d>` node mounted the `EXT_texture_webp` asset cleanly
    // with its WebP image and decoded straight-alpha RGBA8 pixels.
    let mut mounted_model3d = None;
    for raw in 0..player.scene.tree.slot_count() {
        let idx = NodeIdx(raw as u32);
        if !player.scene.tree.is_idx_alive(idx) {
            continue;
        }
        if player.scene.tree.kind(idx) == NodeKind::Model3d {
            mounted_model3d = Some(nux::engine::Model3dId(player.scene.tree.payload(idx)));
            break;
        }
    }
    let m3d_id = mounted_model3d.expect("expected mounted <model3d> node");
    let m3d_entry = player.scene.models.model(m3d_id).expect("live <model3d> entry");
    assert!(
        m3d_entry.last_error.is_none(),
        "unexpected <model3d> error: {:?}",
        m3d_entry.last_error
    );
    let m3d_asset_id = m3d_entry.asset_id.expect("<model3d> must resolve asset_id");
    let registered = player
        .scene
        .models
        .registered_asset(m3d_asset_id)
        .expect("registered WebP model3d asset");
    assert_eq!(registered.model.images.len(), 1);
    assert_eq!(registered.model.images[0].format.mime_type(), "image/webp");
    let decoded_tex = registered.baked.images[0]
        .as_ref()
        .expect("decoded WebP texture on <model3d> asset");
    assert_eq!((decoded_tex.width, decoded_tex.height), (2, 1));
    assert_eq!(decoded_tex.pixels, EXPECTED_RGBA);

    // Verify `<scene3d>` mounted cleanly and spawned the WebP model entity in its 3D world.
    let (_, s3_id) = find_first_scene3d(&player.scene);
    let s3_entry = player.scene.scene3d.entry(s3_id).expect("scene3d entry");
    assert!(
        s3_entry.last_error.is_none(),
        "unexpected scene3d luau error: {:?}",
        s3_entry.last_error
    );
    assert_eq!(
        s3_entry.world.borrow().live_entity_count,
        1,
        "scene3d must spawn the EXT_texture_webp model entity"
    );
}

#[test]
fn scene3d_media_audio_input_emits_resolved_and_reactive_audio_commands_end_to_end() {
    let media_pr = r#"use audio, Audio from "nuxie/media"

source mood_sfx(mood: enum<"calm", "hype">): Audio  needs server
  let prompt = mood == "calm" ? "soft ceramic chime" : "bright celebratory chime"
  let clip = audio(model="elevenlabs/sound-effects/v3", prompt=prompt)
  clip
"#;
    let main_pr = r#"use mood_sfx from "media"
use scene3d from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  state mood: enum<"calm", "hype"> = "calm"
  resource chime = mood_sfx(mood=mood)

  on started
    open

  action open
    nav = push(nav, path("home"))

  action toggle_mood
    mood = mood == "calm" ? "hype" : "calm"

  view
    for e in stack(nav) key=e.id
      Stage(chime=chime.address, toggle=toggle_mood)

component Stage
  props
    chime: string
    toggle: action

  view
    column width=320 height=320
      scene3d "scripts/stage.luau" id="stage" width=320 height=240 chime=chime
      button id="swap" press=toggle width=120 height=40
        text "Swap"
"#;
    let stage_luau = r#"
type Inputs = {
  chime: Input<Audio>,
}

return function(scene: Scene3D<Inputs>)
  return {
    init = function(self)
      local clip = scene:audio(self.chime)
      clip:play({ volume = 0.85, pitch = 1.15 })
      return true
    end,
    update = function(self)
      local clip = scene:audio(self.chime)
      clip:play({ volume = 0.95, pitch = 1.25 })
    end,
  }
end
"#;
    let files = [
        ("main.pr", main_pr),
        ("media.pr", media_pr),
        ("scripts/stage.luau", stage_luau),
    ];
    let discovered = primer_compile::check_in_with_media(&files, &[], &[], &[], "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    assert_eq!(discovered.media_steps.len(), 2);

    let calm_path = ".nuxie/media/1111111111111111111111111111111111111111111111111111111111111111.mp3";
    let hype_path = ".nuxie/media/2222222222222222222222222222222222222222222222222222222222222222.mp3";
    let resolved = [
        primer_compile::ResolvedMedia {
            recipe: &discovered.media_steps[0].recipe,
            chosen: "sha256:1111111111111111111111111111111111111111111111111111111111111111",
            path: calm_path,
            width: 0,
            height: 0,
            bytes: 1024,
            duration_ms: 800,
            poster: None,
        },
        primer_compile::ResolvedMedia {
            recipe: &discovered.media_steps[1].recipe,
            chosen: "sha256:2222222222222222222222222222222222222222222222222222222222222222",
            path: hype_path,
            width: 0,
            height: 0,
            bytes: 1024,
            duration_ms: 900,
            poster: None,
        },
    ];
    let checked = primer_compile::check_in_with_media(&files, &[], &[], &resolved, "main")
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let host = primer_compile::emit_for_host(&checked, &files, &HEADER)
        .unwrap_or_else(|r| panic!("{}", r.text(&files)));
    let (plan, names, scene) = (host.plan, host.names, host.scene);

    assert!(
        scene.assets.iter().any(|a| matches!(a, SceneAsset::Audio { path } if path == calm_path))
            && scene.assets.iter().any(|a| matches!(a, SceneAsset::Audio { path } if path == hype_path)),
        "expected both Level-2 audio clips in scene.assets: {:?}",
        scene.assets
    );

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &scene.assets {
        if let SceneAsset::Script { path } = asset {
            let src = files
                .iter()
                .find(|(p, _)| *p == path.as_str())
                .map(|(_, s)| *s)
                .unwrap_or_else(|| panic!("missing script {path}"));
            let bc = compile_script_asset(src).expect("compile scene3d audio script");
            file.register_script(path.as_str(), bc);
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver {
        state: Rc::clone(&state),
    })));

    // Step 0: init runs `scene:audio(self.chime):play(...)` with resolved calm MP3 path!
    let step0 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 0");
    let (_, s3_id) = find_first_scene3d(&player.scene);
    assert!(
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error.is_none(),
        "unexpected scene3d luau error: {:?}",
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error
    );
    assert!(
        step0.audio_commands.iter().any(|cmd| {
            !cmd.stop
                && cmd.path == calm_path
                && (cmd.volume - 0.85).abs() < 1e-4
                && (cmd.pitch - 1.15).abs() < 1e-4
        }),
        "expected init to emit calm MP3 audio command, got: {:?}",
        step0.audio_commands
    );
    assert!(
        step0.audio_commands.iter().all(|cmd| cmd.path == calm_path),
        "expected only calm MP3 before mood swap, got: {:?}",
        step0.audio_commands
    );

    // Trigger `toggle_mood` via pressing button "swap" -> reactive `self.chime` updates to hype MP3!
    state.borrow_mut().tap_button("swap");
    let step1 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("post-tap step");
    assert!(
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error.is_none(),
        "unexpected scene3d luau error after mood swap: {:?}",
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error
    );
    assert!(
        step1.audio_commands.iter().any(|cmd| {
            !cmd.stop
                && cmd.path == hype_path
                && (cmd.volume - 0.95).abs() < 1e-4
                && (cmd.pitch - 1.25).abs() < 1e-4
        }),
        "expected reactive Level-2 update to emit hype MP3 audio command, got: {:?}",
        step1.audio_commands
    );
}

struct InteractivePressDriver {
    state: Rc<RefCell<MachineState>>,
}

impl EngineDriver for InteractivePressDriver {
    fn drive(
        &mut self,
        round: EngineDriverRound<'_>,
        scene: &mut EngineWriter<'_>,
    ) -> Result<(), String> {
        use nux::engine::{EnginePlayerEvent, EnginePressKind};
        use nux_scene_driver::{PressReport, PressTarget, surface_press_heard};

        for ev in round.events {
            if let EnginePlayerEvent::Press(press) = ev
                && press.kind == EnginePressKind::Tap
                && let Some(obj) = press.object
            {
                let target = match obj {
                    EngineObjectRef::Loaded(id) => PressTarget::Loaded(id),
                    EngineObjectRef::Id(id) => PressTarget::Created(id),
                };
                let mut st = self.state.borrow_mut();
                let (instance, comp) = st.top();
                if let Ok(kind) = surface_press_heard(
                    &st.plan,
                    &st.view,
                    comp,
                    instance,
                    &PressReport { target, path: &[] },
                ) {
                    st.deliver(kind);
                }
            }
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

fn find_scene3d_by_parent_name(scene: &nux::engine::Scene, name: &str) -> Option<Scene3dId> {
    for idx in 0..scene.tree.slot_count() {
        let node = NodeIdx(idx as u32);
        if scene.tree.is_idx_alive(node) && scene.tree.kind(node) == NodeKind::Scene3d {
            let parent = scene.tree.parent(node);
            if scene.node_name(node) == Some(name)
                || (parent.is_some() && scene.node_name(parent) == Some(name))
            {
                return Some(Scene3dId(scene.tree.payload(node)));
            }
        }
    }
    None
}

#[test]
fn primer_scene3d_frame0_if_branch_and_tap_resize_settle_same_frame_without_double_ticking_sibling()
{
    use nux::engine::scene3d::CameraProjection;

    const HERO_LUAU: &str = r#"
type Inputs = {
    stage: Input<number>,
}

return function(scene: Scene3D<Inputs>)
    local crate = scene:spawn(Mesh3D.box(1, 1, 1), { tag = "crate" })
    -- Deliberately omit camera/entity framing during init so Frame 0 and resize
    -- reconciliation depend entirely on dirty `advance(self, 0.0)` settlement.
    return {
        stage = 1,
        advance = function(self: Inputs, dt: number): boolean
            local fov = 35 + scene.height * 0.05
            scene.camera:setPosition(vector.create(0, 2.5, 6.0))
            scene.camera:lookAt(vector.create(0, 0, 0))
            scene.camera:perspective(fov, 0.1, 100)
            crate:setPosition(self.stage * 2.0, scene.dt, 0)
            return false
        end,
    }
end
"#;

    const TURNTABLE_LUAU: &str = r#"
return function(scene: Scene3D<{}>)
    local platter = scene:spawn(Mesh3D.box(1, 0.2, 1), { tag = "platter" })
    local ticks = 0
    return {
        advance = function(self, dt: number): boolean
            ticks = ticks + 1
            platter:setPosition(ticks, 0, 0)
            return true
        end,
    }
end
"#;

    const DETAIL_LUAU: &str = r#"
type Inputs = {
    index: Input<number>,
}

return function(scene: Scene3D<Inputs>)
    local sleeve = scene:spawn(Mesh3D.box(1, 1, 0.1), { tag = "sleeve" })
    return {
        index = 0,
        advance = function(self: Inputs, dt: number): boolean
            scene.camera:setPosition(vector.create(2.0, 4.0, 8.0))
            scene.camera:lookAt(vector.create(0, 0, 0))
            scene.camera:perspective(52, 0.1, 100)
            sleeve:setPosition(self.index * 3.0, 0, 0)
            return false
        end,
    }
end
"#;

    const CRATE_TUNER_PR: &str = r#"use scene3d from "nux/graphics"

routes nav
  tuner "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("tuner"))
  view
    for e in stack(nav) key=e.id
      CrateTuner()

component CrateTuner
  state stage = 1
  state hero_height = 320
  state show_detail = false

  action inspect
    stage = 2
    hero_height = 180
    show_detail = true

  view
    column width=320 height=600
      button "Inspect" id="inspect" width=120 height=50 press=inspect
      scene3d "scripts/hero.luau" id="hero" width=320 height=hero_height stage=stage
      scene3d "scripts/turntable.luau" id="turntable" width=120 height=80
      if show_detail
        scene3d "scripts/detail.luau" id="detail" width=160 height=120 index=3
"#;

    let files = [
        ("main.pr", CRATE_TUNER_PR),
        ("scripts/hero.luau", HERO_LUAU),
        ("scripts/turntable.luau", TURNTABLE_LUAU),
        ("scripts/detail.luau", DETAIL_LUAU),
    ];

    let (plan, names, compiled_scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 600.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        if let SceneAsset::Script { path } = asset {
            let src = files
                .iter()
                .find(|(p, _)| *p == path.as_str())
                .expect("script source")
                .1;
            let bc = compile_script_asset(src).expect("compile luau");
            file.register_script(path.as_str(), bc);
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(InteractivePressDriver {
        state: Rc::clone(&state),
    })));

    // Frame 0: hero and turntable mount & settle at dt=0.0 BEFORE Frame 0 draws!
    let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
    assert!(s0.driver_wrote);
    assert!(s0.owes_time, "animating turntable keeps owes_time true");
    let hero_id = find_scene3d_by_parent_name(&player.scene, "hero").expect("hero scene3d");
    let turntable_id =
        find_scene3d_by_parent_name(&player.scene, "turntable").expect("turntable scene3d");
    assert!(
        find_scene3d_by_parent_name(&player.scene, "detail").is_none(),
        "detail if-branch must not be mounted on Frame 0"
    );
    {
        let hw = player.scene.scene3d.entry(hero_id).unwrap().world.borrow();
        assert!(
            (hw.camera.position[1] - 2.5).abs() < 1e-4 && (hw.camera.position[2] - 6.0).abs() < 1e-4,
            "Frame 0 hero camera must be settled (no default 0,1.5,4 flash): {:?}",
            hw.camera.position
        );
        assert!(
            matches!(
                hw.camera.projection,
                CameraProjection::Perspective { fov_deg, .. } if (fov_deg - 51.0).abs() < 1e-3
            ),
            "Frame 0 hero FOV must be 51.0 (35 + 320*0.05): {:?}",
            hw.camera.projection
        );
        assert!(
            (hw.world_matrix[0][12] - 2.0).abs() < 1e-4,
            "Frame 0 hero entity world X must be 2.0 (stage=1), got {}",
            hw.world_matrix[0][12]
        );
        let tw = player
            .scene
            .scene3d
            .entry(turntable_id)
            .unwrap()
            .world
            .borrow();
        assert!(
            (tw.local_pos[0][0] - 1.0).abs() < 1e-4,
            "Frame 0 turntable must tick once (ticks=1), got {}",
            tw.local_pos[0][0]
        );
    }

    // Frame N (dt = 1/60): tap #inspect via real pointer Down + Up!
    // Driver mutates hero stage=2 + resizes hero height 320 -> 180 + mounts if-branch `detail`,
    // while `turntable` is untouched and must NOT double-tick!
    let btn = common::bounds_by_name(&player.scene, "inspect").expect("inspect button bounds");
    let cx = btn[0] + btn[2] * 0.5;
    let cy = btn[1] + btn[3] * 0.5;
    let s_tap = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![
                EnginePointerEvent::Down {
                    x: cx,
                    y: cy,
                    pointer_id: 1,
                },
                EnginePointerEvent::Up {
                    x: cx,
                    y: cy,
                    pointer_id: 1,
                },
            ],
            ..EngineStepInput::default()
        })
        .expect("frame N inspect tap");
    assert!(s_tap.driver_wrote);
    assert!(s_tap.owes_time);

    let detail_id =
        find_scene3d_by_parent_name(&player.scene, "detail").expect("mounted detail scene3d");
    {
        let hw = player.scene.scene3d.entry(hero_id).unwrap().world.borrow();
        assert!(
            matches!(
                hw.camera.projection,
                CameraProjection::Perspective { fov_deg, .. } if (fov_deg - 44.0).abs() < 1e-3
            ),
            "Frame N resized hero FOV must settle to 44.0 (35 + 180*0.05) BEFORE draw: {:?}",
            hw.camera.projection
        );
        assert!(
            (hw.world_matrix[0][12] - 4.0).abs() < 1e-4,
            "Frame N hero entity world X must be 4.0 (stage=2) BEFORE draw, got {}",
            hw.world_matrix[0][12]
        );
        assert!(
            hw.local_pos[0][1].abs() < 1e-6,
            "Frame N settle advance must see scene.dt == 0.0, got {}",
            hw.local_pos[0][1]
        );

        let dw = player.scene.scene3d.entry(detail_id).unwrap().world.borrow();
        assert!(
            (dw.camera.position[0] - 2.0).abs() < 1e-4
                && (dw.camera.position[1] - 4.0).abs() < 1e-4
                && (dw.camera.position[2] - 8.0).abs() < 1e-4,
            "Frame N newly mounted if-branch detail camera must settle BEFORE draw: {:?}",
            dw.camera.position
        );
        assert!(
            matches!(
                dw.camera.projection,
                CameraProjection::Perspective { fov_deg, .. } if (fov_deg - 52.0).abs() < 1e-3
            ),
            "Frame N newly mounted detail FOV must be 52.0: {:?}",
            dw.camera.projection
        );
        assert!(
            (dw.world_matrix[0][12] - 9.0).abs() < 1e-4,
            "Frame N newly mounted detail entity world X must be 9.0 (index=3), got {}",
            dw.world_matrix[0][12]
        );

        let tw = player
            .scene
            .scene3d
            .entry(turntable_id)
            .unwrap()
            .world
            .borrow();
        assert!(
            (tw.local_pos[0][0] - 2.0).abs() < 1e-4,
            "untouched animating turntable must stay at ticks=2 (zero double-tick), got {}",
            tw.local_pos[0][0]
        );
    }

    // Clean step_settle() must not replay advance() on any <scene3d> while keeping owes_time true.
    let s_clean = player.step_settle().expect("clean step_settle");
    assert!(s_clean.owes_time);
    assert_eq!(s_clean.advance.scene3d.scenes_advanced, 0);
    let tw = player
        .scene
        .scene3d
        .entry(turntable_id)
        .unwrap()
        .world
        .borrow();
    assert!((tw.local_pos[0][0] - 2.0).abs() < 1e-4);
}

#[test]
fn drag_step_on_scene3d_without_drag_timeline_delivers_pointer_drag_without_sliding_box() {
    const DRAG_PR: &str = r#"use scene3d from "nux/graphics"

routes nav
  arena "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("arena"))
  view
    for e in stack(nav) key=e.id
      Arena()

component Arena
  state drag_dx = 0
  state phase_summary = "idle"
  action on_dragged(dx: number)
    drag_dx = dx
  action on_phases(summary: string)
    phase_summary = summary
  view
    column width=320 height=480
      text `Dragged: ${drag_dx} (${phase_summary})` id="drag_hud"
      scene3d "scripts/drag_arena.luau" id="arena" width=320 height=320 dragged=on_dragged phases=on_phases

take drag_scene3d
  event started
  drag "arena" by 120 -40 from=0.25 0.5 duration=300ms
"#;

    const DRAG_TEST_PR: &str = r#"test "drag scene3d compiles without drag timeline"
  event started
  expect route arena
  drag "arena" by 120 -40
"#;

    const DRAG_LUAU: &str = r#"
type Inputs = {}

type Events = {
    dragged: Event<number>,
    phases: Event<string>,
}

return function(scene: Scene3D<Inputs, Events>)
    local cube = scene:spawn(Mesh3D.box(1, 1, 1), { tag = "hero" })
    scene.camera:setPosition(vector.create(0, 0, 5))
    scene.camera:lookAt(vector.create(0, 0, 0))

    local start_x = 0
    local start_y = 0
    local down_count = 0
    local move_count = 0
    local up_count = 0
    local total_dx = 0

    return {
        pointerDown = function(self: Inputs, ev: PointerEvent)
            down_count += 1
            start_x = ev.x
            start_y = ev.y
            ev:consume()
        end,
        pointerMove = function(self: Inputs, ev: PointerEvent)
            move_count += 1
            total_dx = ev.x - start_x
            cube:setPosition(vector.create(total_dx * 0.01, (ev.y - start_y) * -0.01, 0))
        end,
        pointerUp = function(self: Inputs, ev: PointerEvent)
            up_count += 1
            total_dx = ev.x - start_x
            scene:emit("dragged", math.floor(total_dx + 0.5))
            scene:emit("phases", string.format("d=%d,m=%d,u=%d", down_count, move_count, up_count))
        end,
    }
end
"#;

    let files = [
        ("main.pr", DRAG_PR),
        ("main.test.pr", DRAG_TEST_PR),
        ("scripts/drag_arena.luau", DRAG_LUAU),
    ];

    // Compile both tests/takes and scene assets without any `swipe*` or `-primer-drag-timeline=`.
    let (test_plan, tests) =
        primer_compile::compile_with_tests_in(&files, &[], &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("compile_with_tests_in failed:\n{}", r.text(&files)));
    let drag_sources = test_plan
        .tables()
        .element_objects
        .iter()
        .filter(|obj| primer_compile::engine_keys::type_symbol_for_key(obj.kind) == Some("DragSourceBase"))
        .count();
    assert_eq!(drag_sources, 0, "scene3d must emit zero DragSourceBase records");

    let take_test = tests
        .iter()
        .find(|t| t.kind == primer_compile::TestKind::Take && t.name == "drag_scene3d")
        .expect("drag_scene3d take");
    let take_program = primer_compile::lower_take(take_test).expect("lower_take");
    let (drag_id, dx, dy, from, active_ms) = take_program
        .steps
        .iter()
        .find_map(|step| match &step.action {
            primer_plan::take::TakeAction::Drag { id, x, y } => {
                Some((id.clone(), *x as f32, *y as f32, step.timing.from, step.timing.active_ms))
            }
            _ => None,
        })
        .expect("lowered TakeAction::Drag step");
    assert_eq!(drag_id, "arena");
    assert!((dx - 120.0).abs() < 1e-4 && (dy + 40.0).abs() < 1e-4);
    assert_eq!(from, Some((0.25, 0.5)));
    assert_eq!(active_ms, 300);

    let (plan, names, compiled_scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("compile_with_scene_in failed:\n{}", r.text(&files)));

    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    for asset in &compiled_scene.assets {
        if let SceneAsset::Script { path } = asset {
            let src = files.iter().find(|(p, _)| *p == path).expect("script").1;
            let bc = compile_script_asset(src).expect("compile luau");
            file.register_script(path.as_str(), bc);
        }
    }

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver { state: Rc::clone(&state) })));

    player
        .step(&EngineStepInput { dt: 1.0 / 60.0, ..EngineStepInput::default() })
        .expect("init step");

    let (s3_node, s3_id) = find_first_scene3d(&player.scene);
    let arena_box = player.scene.tree.parent(s3_node);
    assert!(
        player.scene.scrolls.drag_for_node(arena_box).is_none(),
        "scene3d box must have no DragSource registered in ScrollTable"
    );
    let bounds_before = player
        .scene
        .node_world_bounds(arena_box.0)
        .expect("arena bounds before drag");
    let named_bounds = common::bounds_by_name(&player.scene, &drag_id).expect("arena bounds by authored id");
    assert!(
        (named_bounds[0] - bounds_before.min_x).abs() < 1e-4
            && (named_bounds[1] - bounds_before.min_y).abs() < 1e-4
            && (named_bounds[2] - bounds_before.width()).abs() < 1e-4
            && (named_bounds[3] - bounds_before.height()).abs() < 1e-4,
        "authored id bounds must match scene3d box"
    );

    // Drive the compiled TakeAction::Drag pointer path (matching NuxTakePlayer):
    // pointerDown at from=(0.25, 0.5) -> interpolated pointerMove steps over active_ms -> pointerUp at start + (dx, dy).
    let (fx, fy) = from.map_or((0.5f32, 0.5f32), |(a, b)| (a as f32, b as f32));
    let start_x = named_bounds[0] + named_bounds[2] * fx;
    let start_y = named_bounds[1] + named_bounds[3] * fy;
    let end_x = start_x + dx;
    let end_y = start_y + dy;

    let down_out = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![EnginePointerEvent::Down {
                x: start_x,
                y: start_y,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("pointerDown step");
    assert!(down_out.pointer_hit, "pointerDown must hit scene3d");
    assert!(down_out.taken_pointer, "scene3d ev:consume() must capture pointer");

    let move_steps = ((active_ms as f32) / (1000.0 / 60.0)).round().max(1.0) as usize;
    let step_dt = (active_ms as f32 / 1000.0) / move_steps as f32;
    for i in 1..=move_steps {
        let t = i as f32 / move_steps as f32;
        let mx = start_x + (end_x - start_x) * t;
        let my = start_y + (end_y - start_y) * t;
        let _ = player
            .step(&EngineStepInput {
                dt: step_dt,
                pointer_events: vec![EnginePointerEvent::Move {
                    x: mx,
                    y: my,
                    dt: step_dt,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("pointerMove step");

        // Box must NEVER translate sideways during drag.
        assert_eq!(
            player.scene.transforms.drag_offset(arena_box),
            (0.0, 0.0),
            "scene3d box must not accumulate DragSource translation mid-drag"
        );
        let bounds_mid = player.scene.node_world_bounds(arena_box.0).expect("bounds mid");
        assert!(
            (bounds_mid.min_x - bounds_before.min_x).abs() < 1e-4
                && (bounds_mid.min_y - bounds_before.min_y).abs() < 1e-4,
            "scene3d box must not slide mid-drag: before={bounds_before:?}, mid={bounds_mid:?}"
        );
    }

    let up_out = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![EnginePointerEvent::Up {
                x: end_x,
                y: end_y,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("pointerUp step");
    assert!(
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error.is_none(),
        "unexpected Luau error: {:?}",
        player.scene.scene3d.entry(s3_id).expect("scene3d").last_error
    );
    assert_eq!(up_out.script_events.len(), 2, "expected dragged + phases events: {:?}", up_out.script_events);

    for ev in &up_out.script_events {
        let Some(EngineObjectRef::Id(created_id)) = ev.object else {
            panic!("expected Scene3d ObjectRef::Id, got {:?}", ev.object);
        };
        state.borrow_mut().forward_script_event(created_id, &ev.name, &ev.payload);
    }
    player
        .step(&EngineStepInput { dt: 1.0 / 60.0, ..EngineStepInput::default() })
        .expect("apply HUD update");

    assert_eq!(
        state.borrow().bound_text("drag_hud"),
        format!("Dragged: 120 (d=1,m={move_steps},u=1)"),
        "Primer HUD must reflect Luau pointerDown -> {move_steps}x pointerMove -> pointerUp"
    );
    // Box position stays locked after lift too (zero spring-back).
    assert_eq!(player.scene.transforms.drag_offset(arena_box), (0.0, 0.0));
    let bounds_after = player.scene.node_world_bounds(arena_box.0).expect("bounds after");
    assert!(
        (bounds_after.min_x - bounds_before.min_x).abs() < 1e-4
            && (bounds_after.min_y - bounds_before.min_y).abs() < 1e-4,
        "scene3d box must stay stationary after lift: before={bounds_before:?}, after={bounds_after:?}"
    );
}

#[test]
fn drag_step_on_model3d_orbit_without_drag_timeline_rotates_model_without_sliding_box() {
    const MODEL_PR: &str = r#"use model3d from "nux/graphics"

routes nav
  stage "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("stage"))
  view
    for e in stack(nav) key=e.id
      Stage()

component Stage
  view
    column width=320 height=480
      model3d "assets/trophy.glb" id="trophy" width=200 height=200 yaw=0 pitch=0 orbit="drag"

take orbit_drag
  event started
  drag "trophy" by 90 20 from=0.5 0.5 duration=240ms
"#;

    let glb = minimal_valid_glb();
    let assets = [Asset {
        path: "assets/trophy.glb",
        kind: AssetKind::Model3d,
        bytes: glb.len() as u64,
    }];
    let files = [("main.pr", MODEL_PR)];

    let (test_plan, tests) =
        primer_compile::compile_with_tests_in(&files, &assets, &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("compile_with_tests_in failed:\n{}", r.text(&files)));
    let drag_sources = test_plan
        .tables()
        .element_objects
        .iter()
        .filter(|obj| primer_compile::engine_keys::type_symbol_for_key(obj.kind) == Some("DragSourceBase"))
        .count();
    assert_eq!(drag_sources, 0, "orbiting model3d must emit zero DragSourceBase records");

    let take_test = tests
        .iter()
        .find(|t| t.kind == primer_compile::TestKind::Take && t.name == "orbit_drag")
        .expect("orbit_drag take");
    let take_program = primer_compile::lower_take(take_test).expect("lower_take");
    let (drag_id, dx, dy, from, active_ms) = take_program
        .steps
        .iter()
        .find_map(|step| match &step.action {
            primer_plan::take::TakeAction::Drag { id, x, y } if id == "trophy" => {
                Some((id.clone(), *x as f32, *y as f32, step.timing.from, step.timing.active_ms))
            }
            _ => None,
        })
        .expect("lowered TakeAction::Drag step for trophy");
    assert_eq!(active_ms, 240);

    let (plan, names, _compiled_scene) =
        compile_with_scene_in(&files, &assets, &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("compile_with_scene_in failed:\n{}", r.text(&files)));
    let mut file = EngineFile::new_empty(320.0, 480.0).expect("new_empty");
    file.register_model3d("assets/trophy.glb", glb);

    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let mut player = file.instantiate(0).expect("instantiate");
    player.set_driver(Some(Box::new(TestDriver { state: Rc::clone(&state) })));

    player
        .step(&EngineStepInput { dt: 1.0 / 60.0, ..EngineStepInput::default() })
        .expect("init step");

    let (model_node, model_id) = (0..player.scene.tree.slot_count())
        .find_map(|raw| {
            let idx = NodeIdx(raw as u32);
            (player.scene.tree.is_idx_alive(idx) && player.scene.tree.kind(idx) == NodeKind::Model3d)
                .then(|| (idx, nux::engine::Model3dId(player.scene.tree.payload(idx))))
        })
        .expect("live Model3d node");
    let trophy_box = player.scene.tree.parent(model_node);
    assert!(player.scene.scrolls.drag_for_node(trophy_box).is_none());

    let bounds_before = player
        .scene
        .node_world_bounds(trophy_box.0)
        .expect("trophy bounds before");
    let named_bounds = common::bounds_by_name(&player.scene, &drag_id).expect("trophy bounds by authored id");
    assert!(
        (named_bounds[0] - bounds_before.min_x).abs() < 1e-4
            && (named_bounds[1] - bounds_before.min_y).abs() < 1e-4
            && (named_bounds[2] - bounds_before.width()).abs() < 1e-4
            && (named_bounds[3] - bounds_before.height()).abs() < 1e-4,
        "authored id bounds must match model3d box"
    );
    let (yaw0, pitch0) = {
        let m = player.scene.models.model(model_id).expect("model3d entry");
        assert!(m.orbit_enabled, "model3d must have orbit_enabled=true");
        (m.yaw, m.pitch)
    };

    let (fx, fy) = from.map_or((0.5f32, 0.5f32), |(a, b)| (a as f32, b as f32));
    let start_x = named_bounds[0] + named_bounds[2] * fx;
    let start_y = named_bounds[1] + named_bounds[3] * fy;
    let end_x = start_x + dx;
    let end_y = start_y + dy;

    let down_out = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![EnginePointerEvent::Down {
                x: start_x,
                y: start_y,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("pointerDown");
    assert!(down_out.pointer_hit, "pointerDown must hit model3d");
    assert!(down_out.taken_pointer, "orbit model3d must claim pointer");

    let move_steps = ((active_ms as f32) / (1000.0 / 60.0)).round().max(1.0) as usize;
    let step_dt = (active_ms as f32 / 1000.0) / move_steps as f32;
    for i in 1..=move_steps {
        let t = i as f32 / move_steps as f32;
        let _ = player
            .step(&EngineStepInput {
                dt: step_dt,
                pointer_events: vec![EnginePointerEvent::Move {
                    x: start_x + dx * t,
                    y: start_y + dy * t,
                    dt: step_dt,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .expect("pointerMove");
        assert_eq!(player.scene.transforms.drag_offset(trophy_box), (0.0, 0.0));
    }

    let _ = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![EnginePointerEvent::Up {
                x: end_x,
                y: end_y,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("pointerUp");

    let (yaw1, pitch1) = {
        let m = player.scene.models.model(model_id).expect("model3d entry");
        (m.yaw, m.pitch)
    };
    // 200px tall model3d: 90px dx -> ~162 deg yaw, 20px dy -> ~36 deg pitch.
    assert!(
        (yaw1 - yaw0).abs() > 100.0 && (pitch1 - pitch0).abs() > 20.0,
        "orbit drag must rotate model3d: before=({yaw0}, {pitch0}), after=({yaw1}, {pitch1})"
    );
    let bounds_after = player
        .scene
        .node_world_bounds(trophy_box.0)
        .expect("trophy bounds after");
    assert!(
        (bounds_after.min_x - bounds_before.min_x).abs() < 1e-4
            && (bounds_after.min_y - bounds_before.min_y).abs() < 1e-4,
        "model3d box must stay stationary during orbit drag: before={bounds_before:?}, after={bounds_after:?}"
    );
}
