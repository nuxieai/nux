//! Headless real-engine C2 tests for Nux `canvas` (`use canvas from
//! "nux/graphics"`) on `nux-engine`: compiles a Nux program with a Luau
//! drawing script, multiple WGSL shaders, and all five value input kinds
//! (`number`, `boolean`, `string`, `Color` with light/dark theme token,
//! `Trigger`), runs it through `nux-machine` + `nux-scene-driver` +
//! `nux-engine` (`EngineScriptHost` + `RecordingFactory`), and proves:
//! 1. Command-built empty surfaces draw with hydrated inputs and both
//!    `context:shader(...)` shaders loaded.
//! 2. Mid-life state mutations (`number`, `boolean`, `string`, light/dark
//!    `Color` scheme flip, and `Trigger` firing) flow through `nux-scene-driver`
//!    as `SetCreated`s, reach `self[name]` / `update(self)` / trigger callback
//!    in the Luau host, and change the drawn output without rebuilding the
//!    artboard.
//! 3. Toggling an `if` arm drops and re-creates a conditional `canvas` cleanly.
//! 4. `Input<Image>`, `Input<Video>`, and nested `Input<Component>` hydrate and
//!    render with zero `.riv` scene bytes.
#![allow(clippy::expect_used, clippy::panic, clippy::indexing_slicing, clippy::unwrap_used)]

mod common;

use std::cell::RefCell;
use std::rc::Rc;

use primer_compile::{Asset, AssetKind, Header, Scene, compile_with_scene_in};
use nux_machine::{
    Counts, Effect, Environment, Event, EventKind, Held, Instance, Known, KnownFact, KnownItem,
    Moment, Place, Record, RecordId, Side, Trigger, View, begin, component_view, step,
};
use primer_plan::{On, Plan, RowId, SceneNames, Value};
use nux_scene_driver::{
    Operation, Stacked, component_artboard_size, referenced_component_artboards,
    surface_operations,
};
use primer_plan::SceneAsset;
use nux::engine::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePlayer, EngineStepInput, EngineWriter,
    ExternalScriptBackend, VideoDecoderAction, VideoId,
};
use nux::{EngineScriptBackend, EngineScriptHost};
use nux_render_api::{Factory, PersistentFactory, RecordingFactory, RenderImage};

const HEADER: Header<'static> = Header { app: "app", experience: "canvas-c2", version: 1 };
const FONT: &[u8] =
    include_bytes!("../../../fixtures/fonts/roboto-input.ttf");

const AURORA_SCRIPT: &str = r#"
type Inputs = {
    radius: Input<number>,
    active: Input<boolean>,
    mode: Input<string>,
    tint: Input<Color>,
    burst: Input<Trigger>,
}

return function(): Node<Inputs>
    return {
        radius = 10,
        active = false,
        mode = "narrow",
        tint = 0xff000000,
        shaderCount = 0,
        updateCount = 0,
        burstCount = 0,
        init = function(self, context)
            local s1 = context:shader("shaders/tint.wgsl")
            local s2 = context:shader("shaders/glow.wgsl")
            local n = 0
            if s1 ~= nil then
                n = n + 1
            end
            if s2 ~= nil then
                n = n + 1
            end
            self.shaderCount = n
            return true
        end,
        update = function(self)
            self.updateCount = self.updateCount + 1
        end,
        burst = function(self)
            self.burstCount = self.burstCount + 1
        end,
        draw = function(self, renderer)
            local w = self.radius
            if self.active then
                w = w + 10
            end
            local h = 20 + self.shaderCount * 5
            if self.mode == "wide" then
                h = h + 7
            end
            local main = Path.new()
            main:moveTo(Vector.xy(0, 0))
            main:lineTo(Vector.xy(w, 0))
            main:lineTo(Vector.xy(w, h))
            main:lineTo(Vector.xy(0, h))
            main:close()
            local paint = Paint.with({
                style = "fill",
                color = self.tint,
            })
            renderer:drawPath(main, paint)

            local marker = Path.new()
            local mw = 10 + self.updateCount * 3 + self.burstCount * 20
            marker:moveTo(Vector.xy(2, 2))
            marker:lineTo(Vector.xy(2 + mw, 2))
            marker:lineTo(Vector.xy(2 + mw, 12))
            marker:close()
            local markerPaint = Paint.with({
                style = "fill",
                color = 0xff112233,
            })
            renderer:drawPath(marker, markerPaint)
        end,
    }
end
"#;

const BADGE_SCRIPT: &str = r#"
type Inputs = {
    size: Input<number>,
}

return function(): Node<Inputs>
    return {
        size = 14,
        draw = function(self, renderer)
            local p = Path.new()
            p:moveTo(Vector.xy(5, 5))
            p:lineTo(Vector.xy(5 + self.size, 5))
            p:lineTo(Vector.xy(5 + self.size, 19))
            p:close()
            renderer:drawPath(p, Paint.with({ style = "fill", color = 0xffaa00ff }))
        end,
    }
end
"#;

const MAIN_NUX: &str = r#"
use canvas from "nux/graphics"

theme
  accent = "light-dark(#2288cc, #cc8822)"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state radius = 18
  state active = false
  state mode = "narrow"
  state pulse = 0
  state show_badge = false
  action grow
    radius = 36
  action toggle_active
    active = not active
  action widen
    mode = "wide"
  action fire_burst
    pulse = pulse + 1
  action toggle_badge
    show_badge = not show_badge
  view
    column width=300 height=300
      canvas "scripts/aurora.luau" id="hero" width=200 height=120 radius=radius active=active mode=mode tint="accent" burst=pulse
      if show_badge
        canvas "scripts/badge.luau" id="badge" width=80 height=40 size=24
      button id="grow" press=grow
        text "Grow"
      button id="active" press=toggle_active
        text "Active"
      button id="widen" press=widen
        text "Widen"
      button id="burst" press=fire_burst
        text "Burst"
      button id="toggle_badge" press=toggle_badge
        text "Badge"
"#;

const SHADER_ASSETS: &[Asset<'static>] = &[
    Asset { path: "shaders/tint.wgsl", kind: AssetKind::Shader, bytes: 64 },
    Asset { path: "shaders/glow.wgsl", kind: AssetKind::Shader, bytes: 64 },
];

fn put_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn put_string(bytes: &mut Vec<u8>, value: &str) {
    put_u16(bytes, value.len() as u16);
    bytes.extend_from_slice(value.as_bytes());
}

fn minimal_shader_payload(marker: &str) -> Vec<u8> {
    let wgsl = format!(
        "// {marker}\n@vertex fn vs() -> @builtin(position) vec4<f32> {{ return vec4<f32>(0.0, 0.0, 0.0, 1.0); }}\n\
         @fragment fn fs() -> @location(0) vec4<f32> {{ return vec4<f32>(1.0, 0.0, 0.0, 1.0); }}\n"
    );
    const EMPTY_BINDING_MAP: &[u8] = &[3, 2, 14, 0, 0, 0, 0, 0, 9, 0, 0, 0];
    let entries = [(0u8, "vs", "vs"), (1u8, "fs", "fs")];
    let mut source = vec![entries.len() as u8];
    for (stage, logical, physical) in entries {
        source.push(stage);
        put_string(&mut source, logical);
        put_string(&mut source, physical);
    }
    put_u32(&mut source, wgsl.len() as u32);
    source.extend_from_slice(wgsl.as_bytes());

    let mut payload = vec![0];
    put_u32(&mut payload, 0x5253_5442);
    put_u16(&mut payload, 4);
    payload.extend_from_slice(&[2, 0]);
    payload.push(0);
    put_u32(&mut payload, 0);
    put_u32(&mut payload, source.len() as u32);
    payload.push(16);
    put_u32(&mut payload, source.len() as u32);
    put_u32(&mut payload, EMPTY_BINDING_MAP.len() as u32);
    payload.extend(source);
    payload.extend_from_slice(EMPTY_BINDING_MAP);
    payload
}

fn compile_script_payload(source: &str) -> Vec<u8> {
    let bytecode = nux_scripting::luau::compile(source.as_bytes()).expect("Luau script compiles");
    let mut payload = Vec::with_capacity(bytecode.len() + 1);
    payload.push(0);
    payload.extend_from_slice(&bytecode);
    payload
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

    fn set_dark(&mut self, dark: bool) {
        let environment = Environment { dark, ..Environment::default() };
        self.deliver(EventKind::Environment { environment });
    }
}

struct Driver {
    state: Rc<RefCell<MachineState>>,
    command_rebuilds: Rc<RefCell<usize>>,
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
            match &op {
                Operation::Commands { path, buffer } => {
                    if !path.is_empty() {
                        return Err(
                            "nested artboard paths are unsupported on empty command surfaces"
                                .into(),
                        );
                    }
                    let receipt = scene
                        .apply_command_buffer(buffer)
                        .map_err(|why| format!("{op:?}: {why:?}"))?;
                    if receipt.structural_changed {
                        *self.command_rebuilds.borrow_mut() += 1;
                    }
                }
                _ => common::write_operation(scene, &op)?,
            }
        }
        Ok(())
    }
}

struct PlayedCanvas {
    factory: PersistentFactory<RecordingFactory>,
    file: EngineFile,
    _script_host: Rc<RefCell<EngineScriptHost>>,
    _script_factory: Rc<RefCell<Box<dyn Factory>>>,
    player: EnginePlayer,
    state: Rc<RefCell<MachineState>>,
    loaded_assets: Rc<RefCell<Vec<String>>>,
    command_rebuilds: Rc<RefCell<usize>>,
}

impl PlayedCanvas {
    fn open(plan: Plan, names: SceneNames, scene: Scene) -> Self {
        Self::open_with_assets(
            plan,
            names,
            scene,
            vec![
                ("scripts/aurora.luau".to_owned(), compile_script_payload(AURORA_SCRIPT)),
                ("scripts/badge.luau".to_owned(), compile_script_payload(BADGE_SCRIPT)),
            ],
            vec![
                ("shaders/tint.wgsl".to_owned(), minimal_shader_payload("tint")),
                ("shaders/glow.wgsl".to_owned(), minimal_shader_payload("glow")),
            ],
            Vec::new(),
        )
    }

    fn open_with_assets(
        plan: Plan,
        names: SceneNames,
        scene: Scene,
        scripts: Vec<(String, Vec<u8>)>,
        shaders: Vec<(String, Vec<u8>)>,
        images: Vec<(String, Vec<u8>)>,
    ) -> Self {
        assert!(scene.file.is_empty(), "empty surface compile emits zero .riv bytes");
        let mut factory = PersistentFactory::new(RecordingFactory::new());
        let script_host = Rc::new(RefCell::new(EngineScriptHost::new()));
        let loaded_assets = Rc::new(RefCell::new(Vec::new()));

        // Register shaders on EngineScriptHost BEFORE scripts so script VM init sees every shader.
        for asset in &scene.assets {
            if let SceneAsset::Shader { path } = asset {
                let bytes = shaders
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, b)| b.as_slice())
                    .unwrap_or(&[]);
                // SAFETY: test-owned synthetic RSTB shader payload.
                let ok = unsafe { script_host.borrow_mut().register_shader(path, bytes, false) }
                    .is_ok();
                loaded_assets.borrow_mut().push(format!("shader:{path}:{ok}"));
            }
        }

        let mut file = common::open_empty_file(
            300.0,
            300.0,
            &scene.assets,
            &mut factory,
            Some(&script_host),
            |asset| match asset {
                SceneAsset::PlatformFont { italic } => {
                    let name = if *italic { "System Italic" } else { "System" };
                    loaded_assets.borrow_mut().push(format!("font:{name}:true"));
                    common::AssetBytes::Bytes(FONT)
                }
                SceneAsset::Font { path } => {
                    loaded_assets.borrow_mut().push(format!("font:{path}:true"));
                    common::AssetBytes::Bytes(FONT)
                }
                SceneAsset::Picture { path, .. } => {
                    if let Some((_, b)) = images.iter().find(|(p, _)| p == path) {
                        loaded_assets.borrow_mut().push(format!("image:{path}:true"));
                        common::AssetBytes::Owned(b.clone())
                    } else {
                        loaded_assets.borrow_mut().push(format!("image:{path}:false"));
                        common::AssetBytes::Skip
                    }
                }
                SceneAsset::Video { path, .. } => {
                    loaded_assets.borrow_mut().push(format!("video:{path}:true"));
                    common::AssetBytes::Bytes(b"ftypmp42")
                }
                SceneAsset::Script { path, .. } => {
                    if let Some((_, b)) = scripts.iter().find(|(p, _)| p == path) {
                        loaded_assets.borrow_mut().push(format!("script:{path}:true"));
                        common::AssetBytes::Owned(b.clone())
                    } else {
                        loaded_assets.borrow_mut().push(format!("script:{path}:false"));
                        common::AssetBytes::Skip
                    }
                }
                SceneAsset::Shader { .. }
                | SceneAsset::Model3d { .. }
                | SceneAsset::Audio { .. } => common::AssetBytes::Skip,
            },
        );

        for asset in &scene.assets {
            if let SceneAsset::Shader { path } = asset {
                let bytes = shaders
                    .iter()
                    .find(|(p, _)| p == path)
                    .map(|(_, b)| b.as_slice())
                    .unwrap_or(&[]);
                file.register_shader(path, bytes.to_vec());
            }
        }

        let script_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
            factory
                .persistent_context()
                .expect("PersistentFactory provides persistent_context"),
        )));
        let mut player =
            common::instantiate_player(&file, Some(&script_host), Some(&script_factory));
        let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
        let command_rebuilds = Rc::new(RefCell::new(0usize));
        player.set_driver(Some(Box::new(Driver {
            state: state.clone(),
            command_rebuilds: command_rebuilds.clone(),
        })));
        let mut played = Self {
            factory,
            file,
            _script_host: script_host,
            _script_factory: script_factory,
            player,
            state,
            loaded_assets,
            command_rebuilds,
        };
        played.step_frame();
        played
    }

    fn step_frame(&mut self) {
        self.player
            .step(&EngineStepInput::default())
            .expect("engine player step");
    }

    fn draw_stream(&mut self) -> String {
        common::draw_canonical_stream_with_factory(&mut self.player, &mut self.factory)
            .lines()
            .filter(|line| *line != "transform matrix=[1,0,0,1,0,0]")
            .collect::<Vec<_>>()
            .join("\n")
    }

    fn tap(&mut self, button_id: &str) {
        self.state.borrow_mut().tap_button(button_id);
        self.step_frame();
    }

    fn set_dark(&mut self, dark: bool) {
        self.state.borrow_mut().set_dark(dark);
        self.step_frame();
    }

    fn live_video_ids(&self) -> Vec<VideoId> {
        self.player.scene.videos.live_videos().map(|(id, _)| id).collect()
    }
}

fn compile_made() -> (Plan, SceneNames, Scene) {
    let files = [
        ("main.pr", MAIN_NUX),
        ("scripts/aurora.luau", AURORA_SCRIPT),
        ("scripts/badge.luau", BADGE_SCRIPT),
    ];
    compile_with_scene_in(&files, SHADER_ASSETS, &[], "main", &HEADER)
        .expect("command-made compile succeeds")
}

#[test]
fn canvas_runs_script_shaders_and_all_five_input_kinds_on_both_routes() {
    let (made_plan, made_names, made_scene) = compile_made();
    let mut by_cmd = PlayedCanvas::open(made_plan, made_names, made_scene);

    // Loaded and decoded both WGSL shaders and the Luau scripts.
    {
        let loaded = by_cmd.loaded_assets.borrow();
        assert!(loaded.contains(&"shader:shaders/tint.wgsl:true".to_owned()), "{loaded:?}");
        assert!(loaded.contains(&"shader:shaders/glow.wgsl:true".to_owned()), "{loaded:?}");
        assert!(loaded.contains(&"script:scripts/aurora.luau:true".to_owned()), "{loaded:?}");
        assert!(
            by_cmd.file.has_shader("shaders/tint.wgsl")
                && by_cmd.file.shader("shaders/tint.wgsl").is_some_and(|b| !b.is_empty()),
            "shaders/tint.wgsl registered with non-empty payload"
        );
        assert!(
            by_cmd.file.has_shader("shaders/glow.wgsl")
                && by_cmd.file.shader("shaders/glow.wgsl").is_some_and(|b| !b.is_empty()),
            "shaders/glow.wgsl registered with non-empty payload"
        );
    }

    // Initial frame: radius=18, active=false, mode="narrow", h=20 under CPU
    // RecordingFactory (no Ore GPU device), tint=light accent #2288cc (ff2288cc).
    let cmd_initial = by_cmd.draw_stream();
    assert!(cmd_initial.contains("drawPath"), "command-made drew path: {cmd_initial}");
    assert!(cmd_initial.contains("(18,20)"), "radius=18 on command-made: {cmd_initial}");
    assert!(cmd_initial.contains("ff2288cc"), "light accent color on command-made: {cmd_initial}");

    // Exercise all 5 input kinds and assert ZERO artboard rebuilds for mid-life input Sets!
    let rebuilds_before = *by_cmd.command_rebuilds.borrow();

    // 1. Number: radius 18 -> 36
    by_cmd.tap("grow");
    let cmd_num = by_cmd.draw_stream();
    assert!(cmd_num.contains("(36,20)"), "command-made radius=36: {cmd_num}");

    // 2. Boolean: active false -> true (w = 36 + 10 = 46)
    by_cmd.tap("active");
    let cmd_bool = by_cmd.draw_stream();
    assert!(cmd_bool.contains("(46,20)"), "command-made active=true (w=46): {cmd_bool}");

    // 3. String: mode "narrow" -> "wide" (h = 20 + 7 = 27)
    by_cmd.tap("widen");
    let cmd_str = by_cmd.draw_stream();
    assert!(cmd_str.contains("(46,27)"), "command-made mode=wide (h=27): {cmd_str}");

    // 4. Color: light -> dark scheme (accent #2288cc -> #cc8822 = ffcc8822)
    by_cmd.set_dark(true);
    let cmd_color = by_cmd.draw_stream();
    assert!(cmd_color.contains("ffcc8822"), "command-made dark accent: {cmd_color}");

    // 5. Trigger: pulse 0 -> 1 -> 2 (each increment fires `burst(self)` -> +20 marker width)
    let before_burst_cmd = cmd_color;
    by_cmd.tap("burst");
    let after_burst1_cmd = by_cmd.draw_stream();
    assert_ne!(after_burst1_cmd, before_burst_cmd, "command-made trigger 1 redraws");

    by_cmd.tap("burst");
    let after_burst2_cmd = by_cmd.draw_stream();
    assert_ne!(after_burst2_cmd, after_burst1_cmd, "command-made trigger 2 fires again");

    assert_eq!(
        *by_cmd.command_rebuilds.borrow(),
        rebuilds_before,
        "mid-life input Sets across all 5 kinds must not trigger artboard rebuilds"
    );

    // Conditional `if show_badge` creates and drops a second `canvas` cleanly!
    assert!(!after_burst2_cmd.contains("ffaa00ff"), "badge hidden initially");
    by_cmd.tap("toggle_badge");
    let badge_shown_cmd = by_cmd.draw_stream();
    assert!(
        badge_shown_cmd.contains("ffaa00ff") && badge_shown_cmd.contains("(29,5)"),
        "command-made badge draws size=24: {badge_shown_cmd}"
    );

    by_cmd.tap("toggle_badge");
    assert!(!by_cmd.draw_stream().contains("ffaa00ff"), "command-made badge hidden again");
}

#[test]
fn publication_compiled_canvas_assets_decode_and_draw_in_runtime() {
    const TINT_WGSL: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index) - 1);
    let y = f32(i32(index & 1u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.2, 0.4, 0.8, 1.0);
}
"#;
    const GLOW_WGSL: &str = r#"
@vertex
fn vs_main(@builtin(vertex_index) index: u32) -> @builtin(position) vec4<f32> {
    let x = f32(i32(index) - 1);
    let y = f32(i32(index & 1u) * 2 - 1);
    return vec4<f32>(x, y, 0.0, 1.0);
}

@fragment
fn fs_main() -> @location(0) vec4<f32> {
    return vec4<f32>(0.9, 0.7, 0.1, 1.0);
}
"#;

    let files = [
        ("main.pr", MAIN_NUX),
        ("scripts/aurora.luau", AURORA_SCRIPT),
        ("scripts/badge.luau", BADGE_SCRIPT),
    ];
    let assets = [
        Asset { path: "shaders/glow.wgsl", kind: AssetKind::Shader, bytes: GLOW_WGSL.len() as u64 },
        Asset { path: "shaders/tint.wgsl", kind: AssetKind::Shader, bytes: TINT_WGSL.len() as u64 },
    ];
    let built = match primer_folder::compile(&primer_folder::Folder {
        root: "main",
        header: HEADER,
        files: &files,
        assets: &assets,
        drawings: &[],
    }) {
        primer_folder::Compiled::Built(built) => built,
        primer_folder::Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };

    // Publish through the real `primer_folder::publication` pipeline (no hand-rolled test encoders).
    let published = primer_folder::publication(&built, |path| match path {
        "scripts/aurora.luau" => Ok(AURORA_SCRIPT.as_bytes().to_vec()),
        "scripts/badge.luau" => Ok(BADGE_SCRIPT.as_bytes().to_vec()),
        "shaders/tint.wgsl" => Ok(TINT_WGSL.as_bytes().to_vec()),
        "shaders/glow.wgsl" => Ok(GLOW_WGSL.as_bytes().to_vec()),
        other => Err(format!("missing {other}")),
    })
    .expect("publication compiles Luau scripts and WGSL shaders cleanly");

    let mut scripts = Vec::new();
    let mut shaders = Vec::new();
    for drawn in &published.drawn {
        match drawn.kind {
            primer_folder::DrawnKind::Script => {
                assert_eq!(drawn.content_type, "application/octet-stream");
                scripts.push((drawn.path.clone(), drawn.file.bytes.clone()));
            }
            primer_folder::DrawnKind::Shader => {
                assert_eq!(drawn.content_type, "application/octet-stream");
                shaders.push((drawn.path.clone(), drawn.file.bytes.clone()));
            }
            _ => {}
        }
    }
    assert_eq!(scripts.len(), 2);
    assert_eq!(shaders.len(), 2);

    // Feed the published plan bytes directly into nux-engine empty surface + EngineScriptHost!
    let tables = primer_plan::decode_plan(&published.plan.bytes).expect("decode published plan");
    let plan = Plan::load(tables, &primer_plan::Provides::nothing()).expect("load published plan");
    let assets = plan.assets().to_vec();
    let mut played = PlayedCanvas::open_with_assets(
        plan,
        built.names,
        Scene { file: Vec::new(), addresses: Default::default(), assets },
        scripts,
        shaders,
        Vec::new(),
    );
    assert!(played.loaded_assets.borrow().iter().any(|s| s == "shader:shaders/tint.wgsl:true"), "{:?}", played.loaded_assets.borrow());
    assert!(played.loaded_assets.borrow().iter().any(|s| s == "shader:shaders/glow.wgsl:true"), "{:?}", played.loaded_assets.borrow());
    assert!(played.loaded_assets.borrow().iter().any(|s| s == "script:scripts/aurora.luau:true"), "{:?}", played.loaded_assets.borrow());
    assert!(played.loaded_assets.borrow().iter().any(|s| s == "script:scripts/badge.luau:true"), "{:?}", played.loaded_assets.borrow());
    let stream = played.draw_stream();
    assert!(stream.contains("ff2288cc") && stream.contains("(18,20)"), "published canvas drew live script output: {stream}");
}

const IMAGE_INPUT_SCRIPT: &str = r#"
type Inputs = {
    art: Input<Image>,
}

return function(): Node<Inputs>
    return {
        draw = function(self, renderer)
            if self.art ~= nil then
                renderer:drawImage(self.art, ImageSampler("clamp", "clamp", "nearest"), "srcOver", 1.0)
                local marker = Path.new()
                marker:moveTo(Vector.xy(0, 0))
                marker:lineTo(Vector.xy(self.art.width, 0))
                marker:lineTo(Vector.xy(self.art.width, self.art.height))
                marker:close()
                renderer:drawPath(marker, Paint.with({ style = "fill", color = 0xff33aa55 }))
            end
        end,
    }
end
"#;

const VIDEO_INPUT_SCRIPT: &str = r#"
type Inputs = {
    clip: Input<Video>,
}

return function(): Node<Inputs>
    return {
        init = function(self, _context)
            if self.clip ~= nil then
                self.clip:play()
            end
            return true
        end,
        draw = function(self, renderer)
            if self.clip == nil then
                return
            end
            local frame = self.clip:image()
            if frame ~= nil then
                renderer:drawImage(frame, ImageSampler("clamp", "clamp", "nearest"), "srcOver", 1.0)
                local marker = Path.new()
                marker:moveTo(Vector.xy(0, 0))
                marker:lineTo(Vector.xy(frame.width, 0))
                marker:lineTo(Vector.xy(frame.width, frame.height))
                marker:close()
                renderer:drawPath(marker, Paint.with({ style = "fill", color = 0xff5577ee }))
            end
        end,
    }
end
"#;

const MEDIA_INPUT_MAIN_NUX: &str = r#"
use canvas from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state show_vid = true
  action toggle_vid
    show_vid = not show_vid
  view
    column width=300 height=300
      canvas "scripts/image_canvas.luau" id="art" width=120 height=80 art="assets/portrait.png"
      if show_vid
        canvas "scripts/video_canvas.luau" id="vid" width=120 height=80 clip="assets/reel.mp4"
      button id="toggle_vid" press=toggle_vid
        text "Toggle"
"#;

const MEDIA_INPUT_ASSETS: &[Asset<'static>] = &[
    Asset { path: "assets/portrait.png", kind: AssetKind::Picture { width: 8, height: 6 }, bytes: 24 },
    Asset { path: "assets/reel.mp4", kind: AssetKind::Video { width: 12, height: 8 }, bytes: 64 },
];

#[test]
fn canvas_image_and_video_inputs_hydrate_play_draw_and_publish_on_both_routes() {
    let files = [
        ("main.pr", MEDIA_INPUT_MAIN_NUX),
        ("scripts/image_canvas.luau", IMAGE_INPUT_SCRIPT),
        ("scripts/video_canvas.luau", VIDEO_INPUT_SCRIPT),
    ];

    let (made_plan, made_names, made_scene) =
        compile_with_scene_in(&files, MEDIA_INPUT_ASSETS, &[], "main", &HEADER)
            .expect("command-built media canvas compiles");

    let scripts = vec![
        ("scripts/image_canvas.luau".to_owned(), compile_script_payload(IMAGE_INPUT_SCRIPT)),
        ("scripts/video_canvas.luau".to_owned(), compile_script_payload(VIDEO_INPUT_SCRIPT)),
    ];
    let images = vec![("assets/portrait.png".to_owned(), common::fake_png(8, 6))];

    let mut by_cmd =
        PlayedCanvas::open_with_assets(made_plan, made_names, made_scene, scripts, Vec::new(), images);

    // Loaded the portrait image and registered the VideoAsset.
    {
        let loaded = by_cmd.loaded_assets.borrow();
        assert!(loaded.contains(&"image:assets/portrait.png:true".to_owned()), "{loaded:?}");
        assert!(loaded.contains(&"script:scripts/image_canvas.luau:true".to_owned()), "{loaded:?}");
        assert!(loaded.contains(&"script:scripts/video_canvas.luau:true".to_owned()), "{loaded:?}");
        assert!(
            by_cmd.file.has_video("assets/reel.mp4"),
            "VideoAsset assets/reel.mp4 must be registered in scene"
        );
    }

    // Present a 12x8 video frame onto the hidden ScriptInputVideo occurrence.
    let videos = by_cmd.live_video_ids();
    assert_eq!(videos.len(), 1, "ScriptInputVideo must expose one hidden Video occurrence");
    let vid = videos[0];
    assert!(
        by_cmd.player.scene.videos.video(vid).expect("live video").drawn_by_script,
        "Video must be marked drawn_by_script"
    );
    let (actions, _, _) = by_cmd
        .player
        .scene
        .videos
        .step_host_observation(vid, 1, 0, 5.0)
        .expect("opened observation")
        .expect("live video");
    assert!(
        actions.contains(&VideoDecoderAction::Play),
        "self.clip:play() in init must enqueue VideoDecoderAction::Play: {actions:?}"
    );
    let frame: Rc<dyn RenderImage> = Rc::from(
        by_cmd
            .factory
            .decode_image(&common::fake_png(12, 8))
            .expect("decode video frame"),
    );
    assert!(
        by_cmd.player.scene.videos.submit_decoded_frame(vid, frame, 0.0, Some(5.0)),
        "presenting video frame succeeds"
    );

    let cmd_stream = by_cmd.draw_stream();
    assert!(
        cmd_stream.contains("drawImage image={") && cmd_stream.contains("width=8,height=6"),
        "Input<Image> must draw decoded 8x6 image: {cmd_stream}"
    );
    assert!(
        cmd_stream.contains("(8,6)") && cmd_stream.contains("ff33aa55"),
        "Input<Image> must expose self.art.width/height to Luau: {cmd_stream}"
    );
    assert!(
        cmd_stream.contains("width=12,height=8")
            && cmd_stream.contains("(12,8)")
            && cmd_stream.contains("ff5577ee"),
        "Input<Video> must draw presented 12x8 frame via self.clip:image(): {cmd_stream}"
    );

    // Toggling `if show_vid` off removes the hidden Video cleanly.
    by_cmd.tap("toggle_vid");
    assert_eq!(
        by_cmd.live_video_ids().len(),
        0,
        "dropping conditional video canvas must remove its hidden Video from VideoTable"
    );
    let after_drop = by_cmd.draw_stream();
    assert!(
        after_drop.contains("width=8,height=6") && !after_drop.contains("ff5577ee"),
        "image canvas remains drawn after conditional video canvas drops: {after_drop}"
    );

    // Also verify `primer_folder::publication` packs canvas-only picture & video assets cleanly.
    let built = match primer_folder::compile(&primer_folder::Folder {
        root: "main",
        header: HEADER,
        files: &files,
        assets: MEDIA_INPUT_ASSETS,
        drawings: &[],
    }) {
        primer_folder::Compiled::Built(built) => built,
        primer_folder::Compiled::Refused(refused) => panic!("{}", refused.text(&files)),
    };
    let png = common::fake_png(8, 6);
    let published = primer_folder::publication(&built, |path| match path {
        "scripts/image_canvas.luau" => Ok(IMAGE_INPUT_SCRIPT.as_bytes().to_vec()),
        "scripts/video_canvas.luau" => Ok(VIDEO_INPUT_SCRIPT.as_bytes().to_vec()),
        "assets/portrait.png" => Ok(png.clone()),
        "assets/reel.mp4" => Ok(b"\0\0\0\x18ftypmp42\0\0\0\0mp42isom".to_vec()),
        other => Err(format!("missing {other}")),
    })
    .expect("publication packs canvas-only picture and video assets cleanly");
    assert!(
        published
            .drawn
            .iter()
            .any(|d| d.path == "assets/portrait.png" && d.kind == primer_folder::DrawnKind::Picture),
        "publication must pack Input<Image> picture asset"
    );
    assert!(
        published
            .drawn
            .iter()
            .any(|d| d.path == "assets/reel.mp4" && d.kind == primer_folder::DrawnKind::Video),
        "publication must pack Input<Video> video asset"
    );
}

#[test]
fn canvas_empty_surface_zero_riv_bytes_runs_scripts_shaders_values_and_media() {
    const EMPTY_STAGE_SCRIPT: &str = r#"
type Inputs = {
    radius: Input<number>,
    active: Input<boolean>,
    mode: Input<string>,
    tint: Input<Color>,
    burst: Input<Trigger>,
    art: Input<Image>,
    clip: Input<Video>,
}

return function(): Node<Inputs>
    return {
        radius = 10,
        active = false,
        mode = "narrow",
        tint = 0xff000000,
        shaderCount = 0,
        burstCount = 0,
        init = function(self, context)
            local s1 = context:shader("shaders/tint.wgsl")
            local s2 = context:shader("shaders/glow.wgsl")
            local n = 0
            if s1 ~= nil then n = n + 1 end
            if s2 ~= nil then n = n + 1 end
            self.shaderCount = n
            if self.clip ~= nil then
                self.clip:play()
            end
            return true
        end,
        burst = function(self)
            self.burstCount = self.burstCount + 1
        end,
        draw = function(self, renderer)
            local w = self.radius + (self.active and 10 or 0) + self.burstCount * 20
            local h = 20 + self.shaderCount * 5 + (self.mode == "wide" and 7 or 0)
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(w, 0))
            p:lineTo(Vector.xy(w, h))
            p:lineTo(Vector.xy(0, h))
            p:close()
            renderer:drawPath(p, Paint.with({ style = "fill", color = self.tint }))
            if self.art ~= nil then
                renderer:drawImage(self.art, ImageSampler("clamp", "clamp", "nearest"), "srcOver", 1.0)
            end
            if self.clip ~= nil then
                local frame = self.clip:image()
                if frame ~= nil then
                    renderer:drawImage(frame, ImageSampler("clamp", "clamp", "nearest"), "srcOver", 1.0)
                end
            end
        end,
    }
end
"#;

    const EMPTY_MAIN_NUX: &str = r#"
use canvas from "nux/graphics"

theme
  accent = "light-dark(#2288cc, #cc8822)"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state radius = 18
  state active = false
  state mode = "narrow"
  state pulse = 0
  state show_stage = true
  action grow
    radius = 36
  action fire_burst
    pulse = pulse + 1
  action toggle_stage
    show_stage = not show_stage
  view
    column width=300 height=300
      if show_stage
        canvas "scripts/empty_stage.luau" id="stage" width=200 height=120 radius=radius active=active mode=mode tint="accent" burst=pulse art="assets/portrait.png" clip="assets/reel.mp4"
      button id="grow" press=grow
        text "Grow"
      button id="burst" press=fire_burst
        text "Burst"
      button id="toggle_stage" press=toggle_stage
        text "Toggle"
"#;

    let files = [
        ("main.pr", EMPTY_MAIN_NUX),
        ("scripts/empty_stage.luau", EMPTY_STAGE_SCRIPT),
    ];
    let folder_assets = [
        Asset { path: "shaders/tint.wgsl", kind: AssetKind::Shader, bytes: 64 },
        Asset { path: "shaders/glow.wgsl", kind: AssetKind::Shader, bytes: 64 },
        Asset { path: "assets/portrait.png", kind: AssetKind::Picture { width: 8, height: 6 }, bytes: 24 },
        Asset { path: "assets/reel.mp4", kind: AssetKind::Video { width: 12, height: 8 }, bytes: 64 },
    ];
    let (plan, names, scene) = compile_with_scene_in(&files, &folder_assets, &[], "main", &HEADER)
        .expect("command-built empty-surface canvas compiles");

    let mut played = PlayedCanvas::open_with_assets(
        plan,
        names,
        scene,
        vec![("scripts/empty_stage.luau".to_owned(), compile_script_payload(EMPTY_STAGE_SCRIPT))],
        vec![
            ("shaders/tint.wgsl".to_owned(), minimal_shader_payload("tint")),
            ("shaders/glow.wgsl".to_owned(), minimal_shader_payload("glow")),
        ],
        vec![("assets/portrait.png".to_owned(), common::fake_png(8, 6))],
    );

    // Verify both ShaderAssets registered with exact paths on the empty surface.
    assert!(
        played.file.has_shader("shaders/tint.wgsl")
            && played.file.shader("shaders/tint.wgsl").is_some_and(|b| !b.is_empty()),
        "empty surface must register shaders/tint.wgsl"
    );
    assert!(
        played.file.has_shader("shaders/glow.wgsl")
            && played.file.shader("shaders/glow.wgsl").is_some_and(|b| !b.is_empty()),
        "empty surface must register shaders/glow.wgsl"
    );

    // Verify hidden Video occurrence from ScriptInputVideo on empty surface, play action, and present frame.
    let videos = played.live_video_ids();
    assert_eq!(videos.len(), 1, "empty-surface ScriptInputVideo must expose one hidden Video occurrence");
    let vid = videos[0];
    assert!(played.player.scene.videos.video(vid).expect("live video").drawn_by_script);
    let (actions, _, _) = played
        .player
        .scene
        .videos
        .step_host_observation(vid, 1, 0, 5.0)
        .expect("opened observation")
        .expect("live video");
    assert!(actions.contains(&VideoDecoderAction::Play), "self.clip:play() enqueues Play: {actions:?}");
    let frame: Rc<dyn RenderImage> = Rc::from(
        played
            .factory
            .decode_image(&common::fake_png(12, 8))
            .expect("decode video frame"),
    );
    assert!(played.player.scene.videos.submit_decoded_frame(vid, frame, 0.0, Some(5.0)));

    let initial = played.draw_stream();
    assert!(
        initial.contains("ff2288cc") && initial.contains("(18,20)"),
        "empty-surface canvas must draw hydrated radius=18 + light accent under RecordingFactory: {initial}"
    );
    assert!(
        initial.contains("width=8,height=6") && initial.contains("width=12,height=8"),
        "empty-surface canvas must draw both Input<Image> (8x6) and Input<Video> (12x8): {initial}"
    );

    // Mid-life input Sets (number + Trigger) flow without rebuilding the empty-surface artboard!
    let rebuilds_before = *played.command_rebuilds.borrow();
    played.tap("grow");
    played.tap("burst");
    assert_eq!(*played.command_rebuilds.borrow(), rebuilds_before, "mid-life input Sets must not rebuild empty surface");
    let mutated = played.draw_stream();
    assert!(
        mutated.contains("(56,20)"),
        "empty-surface canvas radius=36 + burstCount=1*20 must draw width=56: {mutated}"
    );

    // Dropping conditional canvas removes hidden Video occurrence cleanly.
    played.tap("toggle_stage");
    assert_eq!(
        played.live_video_ids().len(),
        0,
        "dropping conditional canvas on empty surface must clean up its hidden Video"
    );
}

#[test]
fn empty_surface_canvas_renders_component_input_and_nested_component_input_with_zero_riv_bytes() {
    const STAGE_SCRIPT: &str = "\
type Inputs = {
    card: Input<Component>,
}

type State = {
    card: Input<Component>,
    inst: any,
}

local function draw(self: State, renderer: Renderer)
    if self.inst == nil and self.card ~= nil then
        self.inst = self.card:instance()
    end
    if self.inst ~= nil then
        self.inst:advance(0)
        self.inst:draw(renderer)
    end
end

return function(): Node<Inputs>
    return {
        draw = draw,
    }
end
";

    const BADGE_HOLDER_SCRIPT: &str = "\
type Inputs = {
    badge: Input<Component>,
}

type State = {
    badge: Input<Component>,
    inst: any,
}

local function draw(self: State, renderer: Renderer)
    if self.inst == nil and self.badge ~= nil then
        self.inst = self.badge:instance()
    end
    if self.inst ~= nil then
        self.inst:advance(0)
        self.inst:draw(renderer)
    end
end

return function(): Node<Inputs>
    return {
        draw = draw,
    }
end
";

    const COMP_MAIN_NUX: &str = "\
use canvas from \"nux/graphics\"

routes nav
  home \"/\"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path(\"home\"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Badge
  view
    box width=60 height=30 background-color=#e11d48

component Card
  view
    box width=160 height=100 background-color=#2563eb
      canvas \"scripts/badge_holder.luau\" id=\"inner\" width=60 height=30 badge=Badge

component Home
  props
    close: action
  view
    column width=240 height=160
      canvas \"scripts/stage.luau\" id=\"stage\" width=240 height=160 card=Card
";

    let files = [
        ("main.pr", COMP_MAIN_NUX),
        ("scripts/stage.luau", STAGE_SCRIPT),
        ("scripts/badge_holder.luau", BADGE_HOLDER_SCRIPT),
    ];
    let (plan, _, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .expect("Input<Component> Experience compiles cleanly");
    assert!(
        scene.file.is_empty(),
        "command-built Input<Component> Experience must emit zero .riv scene bytes"
    );

    // Verify topological order: nested `Badge` must precede `Card`.
    let referenced = referenced_component_artboards(&plan);
    let tables = plan.tables();
    let names: Vec<Option<&str>> = referenced
        .iter()
        .map(|(comp, _)| tables.components.get(comp.index()).and_then(|c| tables.string(c.name)))
        .collect();
    assert_eq!(
        names,
        vec![Some("Badge"), Some("Card")],
        "referenced_component_artboards must return [Badge, Card] in topological order: {referenced:?}"
    );
    assert_eq!(component_artboard_size(&plan, referenced[0].0, 300.0, 300.0), (60.0, 30.0));
    assert_eq!(component_artboard_size(&plan, referenced[1].0, 300.0, 300.0), (160.0, 100.0));

    let stage_payload = compile_script_payload(STAGE_SCRIPT);
    let badge_holder_payload = compile_script_payload(BADGE_HOLDER_SCRIPT);

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let script_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let mut file = common::open_empty_file(
        240.0,
        160.0,
        &scene.assets,
        &mut factory,
        Some(&script_host),
        |asset| match asset {
            SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                common::AssetBytes::Bytes(FONT)
            }
            SceneAsset::Script { path, .. } => {
                if path == "scripts/stage.luau" {
                    common::AssetBytes::Owned(stage_payload.clone())
                } else {
                    common::AssetBytes::Owned(badge_holder_payload.clone())
                }
            }
            other => panic!("unexpected asset kind in component input test: {other:?}"),
        },
    );

    let script_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        factory
            .persistent_context()
            .expect("PersistentFactory provides persistent_context"),
    )));

    struct OneShotDriver {
        ops: Vec<Operation>,
    }
    impl EngineDriver for OneShotDriver {
        fn drive(
            &mut self,
            round: EngineDriverRound<'_>,
            scene: &mut EngineWriter<'_>,
        ) -> Result<(), String> {
            if round.index > 0 {
                return Ok(());
            }
            for op in std::mem::take(&mut self.ops) {
                common::write_operation(scene, &op)?;
            }
            Ok(())
        }
    }

    // Materialize every referenced component artboard (`Badge`, then `Card`) onto the empty surface.
    for (component, artboard_name) in &referenced {
        let (w, h) = component_artboard_size(&plan, *component, 240.0, 160.0);
        let (_, _, writes) =
            component_view(&plan, *component, &[], &[], Environment::default(), Place::default())
                .expect("component_view builds component writes");
        let ops = surface_operations(&writes).expect("surface_operations lowers component writes");
        let template_index = file
            .add_empty_artboard("nux:component:template", w, h)
            .expect("add_empty_artboard template");
        let index = file
            .add_empty_artboard(artboard_name, w, h)
            .expect("add_empty_artboard component");
        let backend = Box::new(EngineScriptBackend::new(
            Rc::clone(&script_host),
            Rc::clone(&script_factory),
        )) as Box<dyn ExternalScriptBackend>;
        let mut comp_player = file
            .instantiate_with_script_backend(template_index, Some(backend))
            .expect("open component artboard");
        let _ = comp_player.set_layout_size(w, h);
        comp_player.set_driver(Some(Box::new(OneShotDriver { ops })));
        comp_player
            .step(&EngineStepInput::default())
            .expect("step component artboard");
        comp_player.set_driver(None);
        comp_player.refresh_layout();
        let batches = comp_player.recorded_batches().to_vec();
        assert!(
            file.commit_artboard_batches(index, batches),
            "commit_artboard_batches must succeed for {artboard_name}"
        );
    }

    // Now run `Home` on artboard 0 and draw under `RecordingFactory`.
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
    let view = View { environment: Environment::default(), shared_surface: true, ..View::default() };
    let generation = begun.record.generation();
    let stepped = step(
        &plan,
        begun.record,
        view,
        Event {
            now: Moment(0),
            side: Side::Client,
            plan: plan.name(),
            generation,
            kind: begun.event.kind,
        },
    );
    let mut ops = Vec::new();
    for effect in &stepped.effects {
        if let Effect::Scene { writes, .. } = effect {
            ops.extend(surface_operations(writes).expect("surface_operations for Home"));
        }
    }

    let mut player = common::instantiate_player(&file, Some(&script_host), Some(&script_factory));
    player.set_driver(Some(Box::new(OneShotDriver { ops })));
    player
        .step(&EngineStepInput::default())
        .expect("initial Home step");

    let stream = common::draw_stream_with_factory(&mut player, &mut factory);

    assert!(
        stream.contains("ff2563eb"),
        "expected Card's #2563eb fill via self.card:instance() on empty surface: {stream}"
    );
    assert!(
        stream.contains("ffe11d48"),
        "expected nested Badge's #e11d48 fill via Card's inner canvas Input<Component> on empty surface: {stream}"
    );
}

#[test]
fn primer_singing_bowl_audio_processor_runs_in_canvas_and_scene3d_and_stops_on_unmount() {
    const DSP_HELPER: &str = r#"
local M = {}
function M.soft(x: number): number
    return x / (1 + math.abs(x))
end
return M
"#;

    // 15-line singing bowl processor using ergonomic auto-injected `input.controls`
    // and `input.meter` channels plus a `require`'d DSP helper!
    const SINGING_BOWL_PROCESSOR: &str = r#"
local dsp = require("audio/dsp.luau")
return {
    init = function(self, sr, _maxFrames, ch, input)
        self.sr, self.ch, self.phase = sr, ch, 0
        self.freq = (input and input.freq) or 220
        self.gain = (input and input.gain) or 0.45
        self.controls = input and input.controls
        self.meter = input and input.meter
    end,
    process = function(self, out, frames)
        if self.controls then
            while true do
                local msg = self.controls:receive()
                if msg == nil then break end
                if msg.freq then self.freq = msg.freq end
                if msg.gain then self.gain = msg.gain end
            end
        end
        local step = (2 * math.pi * self.freq) / self.sr
        local peak = 0
        for i = 0, frames - 1 do
            local s = dsp.soft(math.sin(self.phase) * self.gain)
            self.phase = self.phase + step
            if math.abs(s) > peak then peak = math.abs(s) end
            for c = 0, self.ch - 1 do
                buffer.writef32(out, (i * self.ch + c) * 4, s)
            end
        end
        if self.meter then self.meter:publish({ peak = peak, freq = self.freq }) end
    end,
}
"#;

    const CANVAS_BOWL_SCRIPT: &str = r#"
type Inputs = {
    freq: Input<number>,
}
type Events = {
    meter: Event<number>,
}

return function(): Node<Inputs, Events>
    return {
        freq = 220,
        bowl = nil,
        reported = false,
        init = function(self)
            self.bowl = Audio.start("audio/bowl.luau", { freq = self.freq, gain = 0.5 })
            return true
        end,
        update = function(self)
            if self.bowl then
                self.bowl:send({ freq = self.freq })
            end
        end,
        advance = function(self, _dt)
            if self.bowl and not self.reported then
                local m = self.bowl:latest()
                if m ~= nil and m.peak > 0.01 then
                    self.reported = true
                end
            end
            return true
        end,
        draw = function(self, _renderer) end,
    }
end
"#;

    const SCENE3D_BOWL_SCRIPT: &str = r#"
type Inputs = {
    freq: Input<number>,
}
return function(scene: Scene3D<Inputs>)
    return {
        freq = 330,
        bowl = nil,
        init = function(self)
            self.bowl = Audio.start("audio/bowl.luau", { freq = self.freq, gain = 0.4 })
        end,
    }
end
"#;

    const MAIN_PR: &str = r#"
use canvas, scene3d from "nux/graphics"

routes nav
  home "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("home"))
  action leave
    exit
  view
    for e in stack(nav) key=e.id
      Home(close=leave)

component Home
  props
    close: action
  state show_canvas = false
  state show_scene3d = false
  state freq = 220

  action toggle_canvas
    show_canvas = not show_canvas

  action toggle_scene3d
    show_scene3d = not show_scene3d

  action set_high
    freq = 440

  view
    column width=300 height=300
      if show_canvas
        canvas "scripts/bowl_canvas.luau" freq=freq width=150 height=150
      if show_scene3d
        scene3d "scripts/bowl_scene3d.luau" freq=freq width=150 height=150
      button id="toggle_canvas" press=toggle_canvas
        text "Toggle Canvas"
      button id="toggle_scene3d" press=toggle_scene3d
        text "Toggle 3D"
      button id="high" press=set_high
        text "High"
"#;

    let files = [
        ("main.pr", MAIN_PR),
        ("scripts/bowl_canvas.luau", CANVAS_BOWL_SCRIPT),
        ("scripts/bowl_scene3d.luau", SCENE3D_BOWL_SCRIPT),
        ("audio/bowl.luau", SINGING_BOWL_PROCESSOR),
        ("audio/dsp.luau", DSP_HELPER),
    ];
    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .expect("expected clean singing bowl compile");

    // 1. Verify post-order script asset emission: `audio/dsp.luau` BEFORE `audio/bowl.luau`
    //    BEFORE the calling `<canvas>` / `<scene3d>` scripts.
    let script_paths: Vec<&str> = scene
        .assets
        .iter()
        .filter_map(|a| match a {
            SceneAsset::Script { path } => Some(path.as_str()),
            _ => None,
        })
        .collect();
    let dsp_pos = script_paths
        .iter()
        .position(|&p| p == "audio/dsp.luau")
        .expect("audio/dsp.luau bundled");
    let bowl_pos = script_paths
        .iter()
        .position(|&p| p == "audio/bowl.luau")
        .expect("audio/bowl.luau bundled");
    let canvas_pos = script_paths
        .iter()
        .position(|&p| p == "scripts/bowl_canvas.luau")
        .expect("scripts/bowl_canvas.luau bundled");
    assert!(
        dsp_pos < bowl_pos && bowl_pos < canvas_pos,
        "expected post-order script emission (dsp < bowl < canvas), got {script_paths:?}"
    );

    // 2. Verify `Plan::scene_screen_assets` includes audio processor scripts for Home.
    let home_comp = plan
        .tables()
        .components
        .iter()
        .position(|c| plan.tables().string(c.name) == Some("Home"))
        .map(|i| primer_plan::ComponentId(u32::try_from(i).unwrap()))
        .expect("Home component");
    let screen_ordinals = plan.scene_screen_assets(home_comp, false);
    let screen_scripts: Vec<&str> = screen_ordinals
        .iter()
        .filter_map(|&idx| match scene.assets.get(idx) {
            Some(SceneAsset::Script { path }) => Some(path.as_str()),
            _ => None,
        })
        .collect();
    assert!(
        screen_scripts.contains(&"audio/dsp.luau") && screen_scripts.contains(&"audio/bowl.luau"),
        "Home screen assets must include audio processor + helper scripts: {screen_scripts:?}"
    );

    // 3. Open in real engine with offline deterministic audio rendering and pull PCM.
    let mut played = PlayedCanvas::open_with_assets(
        plan,
        names,
        scene,
        vec![
            ("audio/dsp.luau".to_owned(), compile_script_payload(DSP_HELPER)),
            ("audio/bowl.luau".to_owned(), compile_script_payload(SINGING_BOWL_PROCESSOR)),
            ("scripts/bowl_canvas.luau".to_owned(), compile_script_payload(CANVAS_BOWL_SCRIPT)),
            ("scripts/bowl_scene3d.luau".to_owned(), compile_script_payload(SCENE3D_BOWL_SCRIPT)),
        ],
        Vec::new(),
        Vec::new(),
    );
    let mixer = played.player.audio_processor_mixer();
    mixer.set_offline(true, 48_000, 2, 128);
    assert_eq!(mixer.active_lane_count(), 0, "no audio processor active before mount");

    // Mount `<canvas>` which starts `audio/bowl.luau`.
    played.tap("toggle_canvas");
    assert_eq!(
        mixer.active_lane_count(),
        1,
        "expected 1 active audio processor lane from <canvas>"
    );

    let mut interleaved = vec![0.0f32; 128 * 2];
    let written = mixer.render_interleaved(&mut interleaved, 128, 2, 48_000);
    assert_eq!(written, 128);
    assert!(
        interleaved.iter().all(|s| s.is_finite() && (-1.0..=1.0).contains(s)),
        "all rendered samples must be finite and within [-1, 1]"
    );
    let peak = interleaved.iter().fold(0.0f32, |acc, s| acc.max(s.abs()));
    assert!(
        peak > 0.1,
        "expected non-zero singing bowl PCM from <canvas>, got peak={peak}"
    );

    // Also verify planar pull produces stereo non-zero finite samples.
    let mut left = vec![0.0f32; 128];
    let mut right = vec![0.0f32; 128];
    let mut planes: [&mut [f32]; 2] = [&mut left, &mut right];
    let planar_written = mixer.render_planar(&mut planes, 128, 48_000);
    assert_eq!(planar_written, 128);
    assert!(
        left.iter().zip(right.iter()).all(|(l, r)| l.is_finite() && r.is_finite() && (l - r).abs() < 1e-6),
        "expected symmetric stereo planar singing bowl signal"
    );
    assert!(left.iter().any(|s| s.abs() > 0.1));

    // Step once more so `<canvas>` reads `self.bowl:latest()` meter, and update frequency via `handle:send`.
    played.tap("high");
    played.step_frame();
    let mut after_freq = vec![0.0f32; 128 * 2];
    assert_eq!(mixer.render_interleaved(&mut after_freq, 128, 2, 48_000), 128);
    assert!(after_freq.iter().any(|s| s.abs() > 0.1));

    // Unmount `<canvas>` via `toggle_canvas` -> active count drops to 0 and PCM becomes pure silence!
    played.tap("toggle_canvas");
    assert_eq!(
        mixer.active_lane_count(),
        0,
        "unmounting <canvas> must stop its audio processor immediately"
    );
    let mut silence = vec![1.0f32; 128 * 2];
    assert_eq!(mixer.render_interleaved(&mut silence, 128, 2, 48_000), 128);
    assert!(
        silence.iter().all(|&s| s == 0.0),
        "expected exact 0.0 silence after unmounting <canvas>"
    );

    // Mount `<scene3d>` via `toggle_scene3d` -> starts `audio/bowl.luau` from `<scene3d>`!
    played.tap("toggle_scene3d");
    assert_eq!(
        mixer.active_lane_count(),
        1,
        "mounting <scene3d> must start its Luau audio processor"
    );
    let mut s3d_pcm = vec![0.0f32; 128 * 2];
    assert_eq!(mixer.render_interleaved(&mut s3d_pcm, 128, 2, 48_000), 128);
    let s3d_peak = s3d_pcm.iter().fold(0.0f32, |acc, s| acc.max(s.abs()));
    assert!(
        s3d_peak > 0.1,
        "expected non-zero singing bowl PCM from <scene3d>, got peak={s3d_peak}"
    );

    // Unmount `<scene3d>` -> active count drops back to 0 and renders pure silence!
    played.tap("toggle_scene3d");
    assert_eq!(
        mixer.active_lane_count(),
        0,
        "unmounting <scene3d> must stop its audio processor immediately"
    );
    let mut s3d_silence = vec![1.0f32; 128 * 2];
    assert_eq!(mixer.render_interleaved(&mut s3d_silence, 128, 2, 48_000), 128);
    assert!(
        s3d_silence.iter().all(|&s| s == 0.0),
        "expected exact 0.0 silence after unmounting <scene3d>"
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
        use nux::engine::{EnginePlayerEvent, EnginePressKind, ObjectRef};
        use nux_scene_driver::{PressReport, PressTarget, surface_press_heard};

        for ev in round.events {
            if let EnginePlayerEvent::Press(press) = ev
                && press.kind == EnginePressKind::Tap
                && let Some(obj) = press.object
            {
                let target = match obj {
                    ObjectRef::Loaded(id) => PressTarget::Loaded(id),
                    ObjectRef::Id(id) => PressTarget::Created(id),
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
                    if !path.is_empty() {
                        return Err("nested artboard paths are unsupported".into());
                    }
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
fn primer_canvas_tap_input_mutation_settles_same_frame_without_double_ticking_sibling() {
    use nux::engine::EnginePointerEvent;

    const MUTATED_SCRIPT: &str = r#"
type Inputs = {
    stage: Input<number>,
}

return function(): Node<Inputs>
    return {
        stage = 1,
        derivedStage = 0,
        advance = function(self, dt)
            self.derivedStage = self.stage
            return false
        end,
        draw = function(self, renderer)
            local w = self.derivedStage * 40
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(w, 0))
            p:lineTo(Vector.xy(w, 20))
            p:lineTo(Vector.xy(0, 20))
            p:close()
            renderer:drawPath(p, Paint.with({ style = "fill", color = 0xff22aa44 }))
        end,
    }
end
"#;

    const SIBLING_SCRIPT: &str = r#"
return function(): Node<{}>
    return {
        ticks = 0,
        advance = function(self, dt)
            self.ticks = self.ticks + 1
            return true
        end,
        draw = function(self, renderer)
            local w = self.ticks * 10
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(w, 0))
            p:lineTo(Vector.xy(w, 10))
            p:lineTo(Vector.xy(0, 10))
            p:close()
            renderer:drawPath(p, Paint.with({ style = "fill", color = 0xffaa4422 }))
        end,
    }
end
"#;

    const SETTLE_PR: &str = r#"
use canvas from "nux/graphics"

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
  state stage = 1
  action advance_stage
    stage = 2
  view
    column width=300 height=300
      button id="switch" width=120 height=60 press=advance_stage
        text "Switch"
      canvas "scripts/mutated.luau" id="mutated" width=120 height=40 stage=stage
      canvas "scripts/sibling.luau" id="sibling" width=120 height=40
"#;

    let files = [
        ("main.pr", SETTLE_PR),
        ("scripts/mutated.luau", MUTATED_SCRIPT),
        ("scripts/sibling.luau", SIBLING_SCRIPT),
    ];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile");

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let script_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let file = common::open_empty_file(
        300.0,
        300.0,
        &scene.assets,
        &mut factory,
        Some(&script_host),
        |asset| match asset {
            SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                common::AssetBytes::Bytes(FONT)
            }
            SceneAsset::Script { path, .. } => {
                let src = files.iter().find(|(p, _)| *p == path).expect("script").1;
                common::AssetBytes::Owned(compile_script_payload(src))
            }
            _ => common::AssetBytes::Skip,
        },
    );
    let script_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        factory
            .persistent_context()
            .expect("PersistentFactory provides persistent_context"),
    )));
    let mut player = common::instantiate_player(&file, Some(&script_host), Some(&script_factory));
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(InteractivePressDriver {
        state: Rc::clone(&state),
    })));

    // Frame 0 mounts UI: mutated settles at stage=1 (w=40), sibling settles once (ticks=1, w=10).
    let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
    assert!(s0.owes_time, "animating sibling keeps owes_time true");
    let frame0 = common::draw_canonical_stream_with_factory(&mut player, &mut factory);
    assert!(frame0.contains("(40,20)"), "frame 0 mutated should draw stage 1 (w=40): {frame0}");
    assert!(frame0.contains("(10,10)"), "frame 0 sibling should draw ticks=1 (w=10): {frame0}");

    // Tap the button via real pointer Down + Up inside Frame N (dt = 1/60):
    // Primary advance runs both canvases once (sibling ticks -> 2), Press fires -> Driver Round 0
    // mutates stage 1 -> 2 -> settle_dirty runs ONLY mutated at dt=0.0!
    let btn = common::bounds_by_name(&player.scene, "switch").expect("switch button bounds");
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
        .expect("frame N tap");
    assert!(s_tap.driver_wrote);
    assert!(s_tap.owes_time);

    // Draw Frame N BEFORE Frame N+1: mutated must ALREADY draw stage=2 (w=80), zero 1-frame flash,
    // while sibling must draw ticks=2 (w=20), NOT ticks=3 (w=30) — zero double-tick!
    let frame_n = common::draw_canonical_stream_with_factory(&mut player, &mut factory);
    assert!(
        frame_n.contains("(80,20)"),
        "Frame N must draw updated stage=2 (w=80), never stale stage=1: {frame_n}"
    );
    assert!(
        !frame_n.contains("(40,20)"),
        "Frame N must not draw stale stage=1 (w=40): {frame_n}"
    );
    assert!(
        frame_n.contains("(20,10)"),
        "untouched sibling must stay at ticks=2 (w=20), no double-tick: {frame_n}"
    );
    assert!(
        !frame_n.contains("(30,10)"),
        "untouched sibling must NOT double-tick to ticks=3 (w=30): {frame_n}"
    );
}

#[test]
fn primer_canvas_if_branch_mount_on_tap_settles_layout_before_first_draw() {
    use nux::engine::EnginePointerEvent;

    const BOUQUET_SCRIPT: &str = r#"
type Inputs = {
    count: Input<number>,
}

return function(): Node<Inputs>
    return {
        count = 0,
        layout = nil,
        init = function(self, context)
            -- Leave layout nil until advance() builds geometry (reproduces blank-flash pattern).
            self.layout = nil
            return true
        end,
        advance = function(self, dt)
            self.layout = { w = self.count * 25, h = 30 }
            return false
        end,
        draw = function(self, renderer)
            if self.layout == nil then
                return
            end
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(self.layout.w, 0))
            p:lineTo(Vector.xy(self.layout.w, self.layout.h))
            p:lineTo(Vector.xy(0, self.layout.h))
            p:close()
            renderer:drawPath(p, Paint.with({ style = "fill", color = 0xffee3377 }))
        end,
    }
end
"#;

    const BRANCH_PR: &str = r#"
use canvas from "nux/graphics"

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
  state show_flower = false
  action reveal
    show_flower = true
  view
    column width=300 height=300
      button id="reveal" width=120 height=60 press=reveal
        text "Reveal"
      if show_flower
        canvas "scripts/bouquet.luau" id="bouquet" width=120 height=60 count=3
"#;

    let files = [
        ("main.pr", BRANCH_PR),
        ("scripts/bouquet.luau", BOUQUET_SCRIPT),
    ];
    let (plan, names, scene) =
        compile_with_scene_in(&files, &[], &[], "main", &HEADER).expect("compile");

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let script_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let file = common::open_empty_file(
        300.0,
        300.0,
        &scene.assets,
        &mut factory,
        Some(&script_host),
        |asset| match asset {
            SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                common::AssetBytes::Bytes(FONT)
            }
            SceneAsset::Script { path, .. } => {
                let src = files.iter().find(|(p, _)| *p == path).expect("script").1;
                common::AssetBytes::Owned(compile_script_payload(src))
            }
            _ => common::AssetBytes::Skip,
        },
    );
    let script_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        factory
            .persistent_context()
            .expect("PersistentFactory provides persistent_context"),
    )));
    let mut player = common::instantiate_player(&file, Some(&script_host), Some(&script_factory));
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    player.set_driver(Some(Box::new(InteractivePressDriver {
        state: Rc::clone(&state),
    })));

    // Frame 0: `show_flower == false`, so bouquet canvas is NOT mounted yet.
    let s0 = player.step(&EngineStepInput::default()).expect("frame 0");
    assert!(!s0.owes_time);
    let frame0 = common::draw_canonical_stream_with_factory(&mut player, &mut factory);
    assert!(
        !frame0.contains("ffee3377"),
        "bouquet must not draw before branch is mounted: {frame0}"
    );

    // Frame N: tap #reveal -> if-branch mounts bouquet.luau -> settle_dirty runs advance(0.0)
    // populating `self.layout = { w = 75, h = 30 }` BEFORE Frame N draws!
    let btn = common::bounds_by_name(&player.scene, "reveal").expect("reveal button bounds");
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
        .expect("frame N reveal tap");
    assert!(s_tap.driver_wrote);
    assert!(!s_tap.owes_time, "mounted canvas returning false settled immediately");

    // Draw Frame N BEFORE Frame N+1: must render populated 75x30 geometry (zero blank flash!).
    let frame_n = common::draw_canonical_stream_with_factory(&mut player, &mut factory);
    assert!(
        frame_n.contains("ffee3377") && frame_n.contains("(75,30)"),
        "Frame N draw of newly mounted if-branch canvas must contain populated 75x30 geometry: {frame_n}"
    );
}

#[test]
fn drag_step_on_canvas_without_drag_timeline_delivers_pointer_drag_and_emits_without_sliding_box() {
    use nux::engine::{EnginePointerEvent, NodeIdx, NodeKind, ObjectRef as EngineObjectRef, ScriptEventPayload};
    use nux_scene_driver::surface_script_event_heard;
    use primer_plan::Number;

    const PAD_SCRIPT: &str = r#"
type Inputs = {}
type Events = {
    stroked: Event<number>,
    phases: Event<string>,
}

return function(): Node<Inputs, Events>
    return {
        ctx = nil,
        startX = 0,
        dx = 0,
        downs = 0,
        moves = 0,
        ups = 0,
        init = function(self, context)
            self.ctx = context
            return true
        end,
        pointerDown = function(self, ev)
            ev:hit()
            self.downs = self.downs + 1
            self.startX = ev.position.x
        end,
        pointerMove = function(self, ev)
            self.moves = self.moves + 1
            self.dx = ev.position.x - self.startX
        end,
        pointerUp = function(self, ev)
            self.ups = self.ups + 1
            self.dx = ev.position.x - self.startX
            if self.ctx ~= nil then
                self.ctx:emit("stroked", math.floor(self.dx + 0.5))
                self.ctx:emit("phases", string.format("d=%d,m=%d,u=%d", self.downs, self.moves, self.ups))
            end
        end,
        draw = function(self, renderer)
            local w = 10 + math.max(0, math.floor(self.dx + 0.5))
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(w, 0))
            p:lineTo(Vector.xy(w, 20))
            p:lineTo(Vector.xy(0, 20))
            p:close()
            renderer:drawPath(p, Paint.with({ style = "fill", color = 0xff22cc88 }))
        end,
    }
end
"#;

    const PAD_PR: &str = r#"use canvas from "nux/graphics"

routes nav
  pad "/"

event client started()

component App
  on started
    begin
  action begin
    nav = push(nav, path("pad"))
  view
    for e in stack(nav) key=e.id
      Pad()

component Pad
  state stroke_dx = 0
  state phase_summary = "idle"
  action on_stroked(dx: number)
    stroke_dx = dx
  action on_phases(summary: string)
    phase_summary = summary
  view
    column width=300 height=300
      text `Stroke: ${stroke_dx} (${phase_summary})` id="stroke_hud"
      canvas "scripts/pad.luau" id="pad" width=240 height=180 stroked=on_stroked phases=on_phases

take drag_canvas
  event started
  drag "pad" by 100 30 from=0.25 0.5 duration=300ms
"#;

    const PAD_TEST_PR: &str = r#"test "drag canvas compiles without drag timeline"
  event started
  expect route pad
  drag "pad" by 100 30
"#;

    let files = [
        ("main.pr", PAD_PR),
        ("main.test.pr", PAD_TEST_PR),
        ("scripts/pad.luau", PAD_SCRIPT),
    ];

    let (test_plan, tests) =
        primer_compile::compile_with_tests_in(&files, &[], &[], "main", &HEADER)
            .unwrap_or_else(|r| panic!("compile_with_tests_in failed:\n{}", r.text(&files)));
    let drag_sources = test_plan
        .tables()
        .element_objects
        .iter()
        .filter(|obj| primer_compile::engine_keys::type_symbol_for_key(obj.kind) == Some("DragSourceBase"))
        .count();
    assert_eq!(drag_sources, 0, "canvas must emit zero DragSourceBase records");

    let take_test = tests
        .iter()
        .find(|t| t.kind == primer_compile::TestKind::Take && t.name == "drag_canvas")
        .expect("drag_canvas take");
    let take_program = primer_compile::lower_take(take_test).expect("lower_take");
    let (drag_id, dx, dy, from, active_ms) = take_program
        .steps
        .iter()
        .find_map(|step| match &step.action {
            primer_plan::take::TakeAction::Drag { id, x, y } if id == "pad" => {
                Some((id.clone(), *x as f32, *y as f32, step.timing.from, step.timing.active_ms))
            }
            _ => None,
        })
        .expect("lowered TakeAction::Drag step for pad");
    assert!((dx - 100.0).abs() < 1e-4 && (dy - 30.0).abs() < 1e-4);
    assert_eq!(from, Some((0.25, 0.5)));
    assert_eq!(active_ms, 300);

    let (plan, names, scene) = compile_with_scene_in(&files, &[], &[], "main", &HEADER)
        .unwrap_or_else(|r| panic!("compile_with_scene_in failed:\n{}", r.text(&files)));

    let mut factory = PersistentFactory::new(RecordingFactory::new());
    let script_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let file = common::open_empty_file(
        300.0,
        300.0,
        &scene.assets,
        &mut factory,
        Some(&script_host),
        |asset| match asset {
            SceneAsset::PlatformFont { .. } | SceneAsset::Font { .. } => {
                common::AssetBytes::Bytes(FONT)
            }
            SceneAsset::Script { path, .. } => {
                let src = files.iter().find(|(p, _)| *p == path).expect("script").1;
                common::AssetBytes::Owned(compile_script_payload(src))
            }
            _ => common::AssetBytes::Skip,
        },
    );
    let script_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        factory
            .persistent_context()
            .expect("PersistentFactory provides persistent_context"),
    )));
    let mut player = common::instantiate_player(&file, Some(&script_host), Some(&script_factory));
    let state = Rc::new(RefCell::new(MachineState::start(plan, names)));
    let rebuilds = Rc::new(RefCell::new(0usize));
    player.set_driver(Some(Box::new(Driver {
        state: Rc::clone(&state),
        command_rebuilds: Rc::clone(&rebuilds),
    })));

    let _ = player.step(&EngineStepInput::default()).expect("init step");

    let script_node = (0..player.scene.tree.slot_count())
        .find_map(|raw| {
            let idx = NodeIdx(raw as u32);
            (player.scene.tree.is_idx_alive(idx)
                && player.scene.tree.kind(idx) == NodeKind::ScriptedDrawable)
                .then_some(idx)
        })
        .expect("live ScriptedDrawable node");
    let pad_box = player.scene.tree.parent(script_node);
    assert!(player.scene.scrolls.drag_for_node(pad_box).is_none());
    let bounds_before = player
        .scene
        .node_world_bounds(pad_box.0)
        .expect("pad bounds before drag");
    let named_bounds = common::bounds_by_name(&player.scene, &drag_id).expect("bounds by authored id");
    assert!(
        (named_bounds[0] - bounds_before.min_x).abs() < 1e-4
            && (named_bounds[1] - bounds_before.min_y).abs() < 1e-4
            && (named_bounds[2] - bounds_before.width()).abs() < 1e-4
            && (named_bounds[3] - bounds_before.height()).abs() < 1e-4,
        "authored id bounds must match pad box"
    );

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
    assert!(down_out.pointer_hit, "pointerDown must hit canvas");
    assert!(down_out.taken_pointer, "canvas ev:hit() must capture pointer");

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
        assert_eq!(player.scene.transforms.drag_offset(pad_box), (0.0, 0.0));
        let bounds_mid = player.scene.node_world_bounds(pad_box.0).expect("bounds mid");
        assert!(
            (bounds_mid.min_x - bounds_before.min_x).abs() < 1e-4
                && (bounds_mid.min_y - bounds_before.min_y).abs() < 1e-4,
            "canvas box must not slide mid-drag: before={bounds_before:?}, mid={bounds_mid:?}"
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
        .expect("pointerUp");
    assert_eq!(
        up_out.script_events.len(),
        2,
        "expected stroked + phases events from canvas pointerUp: {:?}",
        up_out.script_events
    );

    for ev in &up_out.script_events {
        let Some(EngineObjectRef::Id(created_id)) = ev.object else {
            panic!("expected ScriptedDrawable ObjectRef::Id, got {:?}", ev.object);
        };
        let (instance, comp) = state.borrow().top();
        let value = match &ev.payload {
            ScriptEventPayload::None => None,
            ScriptEventPayload::Bool(b) => Some(Value::Bool(*b)),
            ScriptEventPayload::Number(n) => Number::new(*n).map(Value::Number),
            ScriptEventPayload::String(s) => Some(Value::text(s.as_str())),
        };
        let kind = {
            let s = state.borrow();
            surface_script_event_heard(&s.plan, &s.view, comp, instance, created_id, &ev.name, value)
                .unwrap_or_else(|e| panic!("surface_script_event_heard({}) failed: {e:?}", ev.name))
        };
        state.borrow_mut().deliver(kind);
    }
    let _ = player
        .step(&EngineStepInput { dt: 1.0 / 60.0, ..EngineStepInput::default() })
        .expect("apply HUD update");

    // Verify Primer state updated from canvas outbound events AND canvas redrew with updated stroke width (10 + 100 = 110).
    let hud_text = {
        let s = state.borrow();
        let (instance, comp) = s.top();
        let t = s.plan.tables();
        let obj = s.names.object(comp, "stroke_hud").expect("stroke_hud");
        let inst_view = s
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
            Some(Value::Text(text)) => text.as_str().to_owned(),
            other => panic!("expected text binding, got {other:?}"),
        }
    };
    assert_eq!(hud_text, format!("Stroke: 100 (d=1,m={move_steps},u=1)"));

    let frame = common::draw_canonical_stream_with_factory(&mut player, &mut factory);
    assert!(
        frame.contains("ff22cc88") && frame.contains("(110,20)"),
        "canvas must draw updated 110px stroke width after drag: {frame}"
    );

    assert_eq!(player.scene.transforms.drag_offset(pad_box), (0.0, 0.0));
    let bounds_after = player.scene.node_world_bounds(pad_box.0).expect("bounds after");
    assert!(
        (bounds_after.min_x - bounds_before.min_x).abs() < 1e-4
            && (bounds_after.min_y - bounds_before.min_y).abs() < 1e-4,
        "canvas box must stay stationary after lift: before={bounds_before:?}, after={bounds_after:?}"
    );
}
