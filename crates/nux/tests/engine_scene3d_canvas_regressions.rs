#![cfg(feature = "scripting")]

use std::cell::RefCell;
use std::rc::Rc;

use nux::engine::haptic::{EngineHapticCommand, EngineHapticCommandKind};
use nux::engine::id::{ObjectRef, ScriptId};
use nux::engine::model3d::{PROP_MODEL3D_ASSET_ID, TYPE_MODEL3D};
use nux::engine::nxcb::NxcbBuilder;
use nux::engine::player::{EngineFile, EnginePlayer, EnginePointerEvent, EngineStepInput};
use nux::engine::scene::{Scene, TYPE_LAYOUT_COMPONENT};
use nux::engine::scene3d::{
    PROP_SCENE3D_EVENT_PAYLOAD_KIND, PROP_SCENE3D_SCRIPT_ASSET_ID, ScriptEventPayload,
    TYPE_SCENE3D, TYPE_SCENE3D_EVENT_SLOT,
};
use nux::engine::script::{
    PROP_COMPONENT_NAME, PROP_CUSTOM_NUMBER_VALUE, PROP_CUSTOM_TRIGGER_VALUE,
    PROP_SCRIPT_INPUT_ARTBOARD_ID, PROP_SCRIPTED_DRAWABLE_ASSET_ID, ScriptArtboardTemplate,
    ScriptTable, TYPE_SCRIPT_INPUT_ARTBOARD, TYPE_SCRIPT_INPUT_NUMBER, TYPE_SCRIPT_INPUT_TRIGGER,
    TYPE_SCRIPTED_DRAWABLE,
};
use nux::kernels::css_layout::keys as css_keys;
use nux::kernels::math::mat2d::Mat2D;
use nux::{EngineScriptBackend, EngineScriptHost};
use nux_render_api::{Factory, PersistentFactory, RecordingFactory};

fn compile_luau(source: &str) -> Vec<u8> {
    let bytes = source.as_bytes();
    let mut output_size = 0;
    let output = nux_luau_compiler::functions::luau_compile::luau_compile(
        bytes.as_ptr().cast(),
        bytes.len(),
        std::ptr::null_mut(),
        &mut output_size,
    );
    assert!(!output.is_null());
    // SAFETY: `luau_compile` returns a buffer of `output_size` bytes.
    let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
    bytecode.to_vec()
}

fn compile_luau_envelope(source: &str) -> Vec<u8> {
    let raw = compile_luau(source);
    let mut env = Vec::with_capacity(1 + raw.len());
    env.push(0);
    env.extend_from_slice(&raw);
    env
}

struct ScriptHostHarness {
    host: Rc<RefCell<EngineScriptHost>>,
    factory: Rc<RefCell<Box<dyn Factory>>>,
}

impl ScriptHostHarness {
    fn new() -> Self {
        let factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
            PersistentFactory::new(RecordingFactory::new()),
        )));
        let host = Rc::new(RefCell::new(EngineScriptHost::new()));
        Self { host, factory }
    }

    fn attach(&self, scene: &mut Scene) {
        let backend = Box::new(EngineScriptBackend::new(
            Rc::clone(&self.host),
            Rc::clone(&self.factory),
        ));
        scene.scripts.set_external_backend(backend);
    }

    fn instantiate(&self, file: &EngineFile) -> EnginePlayer {
        let backend = Box::new(EngineScriptBackend::new(
            Rc::clone(&self.host),
            Rc::clone(&self.factory),
        ));
        file.instantiate_with_script_backend(0, Some(backend))
            .expect("instantiate player with EngineScriptBackend")
    }

    fn register_scene_script(&self, scene: &mut Scene, asset_id: u32, name: &str, source: &str) {
        let env = compile_luau_envelope(source);
        self.register_scene_enveloped(scene, asset_id, name, env);
    }

    fn register_scene_enveloped(
        &self,
        scene: &mut Scene,
        asset_id: u32,
        name: &str,
        enveloped: Vec<u8>,
    ) {
        {
            let mut f = self.factory.borrow_mut();
            self.host
                .borrow_mut()
                .register_script(name, &enveloped, f.as_mut())
                .unwrap_or_else(|e| panic!("register_script({name}) failed: {e}"));
        }
        scene.register_script_bytecode(asset_id, name, enveloped);
    }

    fn register_file_script(&self, file: &mut EngineFile, name: &str, source: &str) -> u32 {
        let env = compile_luau_envelope(source);
        {
            let mut f = self.factory.borrow_mut();
            self.host
                .borrow_mut()
                .register_script(name, &env, f.as_mut())
                .unwrap_or_else(|e| panic!("register_script({name}) failed: {e}"));
        }
        file.register_script(name, env).0
    }

    fn register_file_script_with_id(
        &self,
        file: &mut EngineFile,
        asset_id: u32,
        name: &str,
        source: &str,
    ) {
        let env = compile_luau_envelope(source);
        {
            let mut f = self.factory.borrow_mut();
            self.host
                .borrow_mut()
                .register_script(name, &env, f.as_mut())
                .unwrap_or_else(|e| panic!("register_script({name}) failed: {e}"));
        }
        file.register_script_with_id(asset_id, name, env);
    }
}

fn minimal_test_glb() -> Vec<u8> {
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

#[test]
fn canvas_scripted_drawable_receives_pointer_down_and_consume_capture() {
    let luau = r#"
        return function()
            local self_t = {
                tapped = 0,
                pointerDown = function(self, ev)
                    ev:hit()
                    self.tapped = ev.position.x
                end,
            }
            return self_t
        end
    "#;
    let mut scene = Scene::with_size(300.0, 300.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut scene);
    harness.register_scene_script(&mut scene, 7, "canvas.luau", luau);
    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
    b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
    b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
    b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
    b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
    b.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    b.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 7);
    scene.apply_command_buffer(&b.finish()).expect("apply");
    let _ = scene.step(0.016);

    let out = scene.pointer_down_with_id(75.0, 50.0, 1);
    assert!(
        out.script_captured.is_some(),
        "canvas ScriptedDrawable ev:hit() must capture pointer"
    );
    assert_eq!(
        scene.scripts.read_self_number(ScriptId(0), "tapped"),
        Some(75.0)
    );
}

#[test]
fn dropping_scene3d_subtree_preserves_surviving_canvas_input_slots() {
    let canvas_luau = r#"
        return function()
            return {
                val = 0,
                update = function(self) end,
            }
        end
    "#;
    let s3d_luau = r#"
        return function(scene)
            return {
                update = function(self) end,
            }
        end
    "#;
    let mut scene = Scene::with_size(400.0, 400.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut scene);
    harness.register_scene_script(&mut scene, 1, "canvas.luau", canvas_luau);
    scene.register_script_bytecode(2, "s3d.luau", compile_luau(s3d_luau));

    let mut b = NxcbBuilder::new();
    // Box 1 holds surviving <canvas> (input slot 0 in ScriptTable)
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    b.create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    b.set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
    b.create(3, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None);
    b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "val");
    b.set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 10.0);

    // Box 4 holds <scene3d> (input slot 0 in Scene3dTable)
    b.create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    b.create(5, TYPE_SCENE3D, Some(ObjectRef::Id(4)), None);
    b.set_unsigned(ObjectRef::Id(5), PROP_SCENE3D_SCRIPT_ASSET_ID, 2);
    b.create(6, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(5)), None);
    b.set_text(ObjectRef::Id(6), PROP_COMPONENT_NAME, "level");
    b.set_number(ObjectRef::Id(6), PROP_CUSTOM_NUMBER_VALUE, 1.0);
    scene.apply_command_buffer(&b.finish()).expect("apply");
    let _ = scene.step(0.016);
    assert_eq!(
        scene.scripts.read_self_number(ScriptId(0), "val"),
        Some(10.0)
    );

    // Drop Box 4 (containing Scene3d + its input slot 0).
    let mut drop_b = NxcbBuilder::new();
    drop_b.drop_element(ObjectRef::Id(4));
    scene.apply_command_buffer(&drop_b.finish()).expect("drop");

    // Surviving canvas input (CommandId 3) must still accept updates cleanly!
    let mut upd = NxcbBuilder::new();
    upd.set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 42.0);
    scene
        .apply_command_buffer(&upd.finish())
        .expect("update surviving canvas input");
    let _ = scene.step(0.016);
    assert_eq!(
        scene.scripts.read_self_number(ScriptId(0), "val"),
        Some(42.0),
        "dropping Scene3d subtree must not retire surviving canvas input slot"
    );
}

#[test]
fn signed_envelope_canvas_script_initializes_through_engine_script_host() {
    let raw_canvas_bc = compile_luau("return function() return { count = 7 } end");
    let mut signed_env = Vec::with_capacity(1 + 64 + raw_canvas_bc.len());
    signed_env.push(0x81u8);
    signed_env.extend_from_slice(&[0xCDu8; 64]);
    signed_env.extend_from_slice(&raw_canvas_bc);
    assert!(ScriptTable::validate_bytecode(&signed_env));

    let mut sc = Scene::with_size(200.0, 200.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut sc);
    harness.register_scene_enveloped(&mut sc, 1, "signed_canvas.luau", signed_env);
    let mut bc = NxcbBuilder::new();
    bc.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    bc.create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    bc.set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
    sc.apply_command_buffer(&bc.finish()).expect("canvas");
    assert_eq!(
        sc.scripts.read_self_number(ScriptId(0), "count"),
        Some(7.0),
        "signed envelope canvas bytecode must initialize in EngineScriptHost"
    );
}

#[test]
fn canvas_pointer_capture_releases_and_delivers_cancel_on_sleep() {
    // 1. Canvas pointer capture is released when parent subtree sleeps.
    {
        let mut s = Scene::with_size(200.0, 200.0);
        let harness = ScriptHostHarness::new();
        harness.attach(&mut s);
        harness.register_scene_script(
            &mut s,
            1,
            "canvas_cap.luau",
            r#"return function()
                return {
                    pointerDown = function(self, ev)
                        ev:hit()
                    end,
                    pointerUp = function(self, ev)
                        error("sleeping canvas must not receive pointerUp")
                    end,
                    draw = function(self, r) end,
                }
            end"#,
        );
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
        b.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
        s.apply_command_buffer(&b.finish()).expect("apply");
        let _ = s.step(0.0);
        let down = s.pointer_down_with_id(50.0, 50.0, 9);
        assert!(down.script_captured.is_some());
        assert!(s.scripts.is_captured_pointer(9));
        assert!(s.set_sleep(ObjectRef::Id(1), true));
        assert!(
            !s.scripts.is_captured_pointer(9),
            "sleeping parent must release canvas script pointer capture"
        );
        let up = s.pointer_up_with_id(50.0, 50.0, 9);
        assert!(up.script_captured.is_none());
    }

    // 2. Sleeping captured canvas delivers `pointerCancel` before dropping capture.
    {
        let mut s = Scene::with_size(200.0, 200.0);
        let harness = ScriptHostHarness::new();
        harness.attach(&mut s);
        harness.register_scene_script(
            &mut s,
            1,
            "canvas_cancel.luau",
            r#"return function()
                return {
                    canceled = false,
                    pointerDown = function(self, ev)
                        if not self.canceled then
                            ev:hit()
                        end
                    end,
                    pointerCancel = function(self, ev)
                        self.canceled = true
                    end,
                    draw = function(self, r) end,
                }
            end"#,
        );
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
        b.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
        s.apply_command_buffer(&b.finish()).expect("apply");
        let _ = s.step(0.0);
        assert!(
            s.pointer_down_with_id(50.0, 50.0, 12)
                .script_captured
                .is_some()
        );
        assert!(s.set_sleep(ObjectRef::Id(1), true));
        assert!(!s.scripts.is_captured_pointer(12));
        // Wake back up and verify `pointerCancel` actually ran (`self.canceled == true`).
        assert!(s.set_sleep(ObjectRef::Id(1), false));
        let _ = s.step(0.0);
        assert!(
            s.pointer_down_with_id(50.0, 50.0, 13)
                .script_captured
                .is_none(),
            "sleeping captured canvas script must deliver pointerCancel"
        );
    }
}

#[test]
fn canvas_script_failed_init_waiting_on_artboard_template_recovers() {
    let mut s = Scene::with_size(200.0, 200.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut s);
    harness.register_scene_script(
        &mut s,
        1,
        "needs_ab.luau",
        r#"return function()
            return {
                init = function(self)
                    local inst = self.card:instance()
                    assert(inst ~= nil, "missing card template")
                    return true
                end,
                draw = function(self, r) end,
            }
        end"#,
    );
    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    b.create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    b.set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
    b.create(3, TYPE_SCRIPT_INPUT_ARTBOARD, Some(ObjectRef::Id(2)), None);
    b.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "card");
    b.set_asset(ObjectRef::Id(3), PROP_SCRIPT_INPUT_ARTBOARD_ID, "Card");
    s.apply_command_buffer(&b.finish()).expect("apply");
    assert!(
        !s.scripts.has_initialized_script(),
        "script must fail init before template arrives"
    );

    s.scripts
        .register_artboard_template(ScriptArtboardTemplate {
            name: "Card".to_owned(),
            width: 100.0,
            height: 100.0,
            init_batches: Vec::new(),
        });
    let _ = s.step(0.0);
    assert!(
        s.scripts.has_initialized_script(),
        "registering matching artboard template must rearm and recover canvas script"
    );
}

#[test]
fn css_positioned_canvas_and_overlay_passthrough_regressions() {
    // 1. Freshly mounted interactive `<canvas>` inside a CSS-positioned box resolves
    //    layout before the very first pointer event even with no `<scene3d>` present.
    {
        let mut file = EngineFile::new_empty(300.0, 300.0).unwrap();
        let harness = ScriptHostHarness::new();
        let script_id = harness.register_file_script(
            &mut file,
            "box_canvas.luau",
            r#"
            return function()
                return {
                    pointerDown = function(self, ev)
                        ev:hit()
                    end,
                }
            end
            "#,
        );
        let mut player = harness.instantiate(&file);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::POSITION, 2); // Absolute
        b.set_unsigned(ObjectRef::Id(2), css_keys::INSET_TOP_KIND + 9, 1);
        b.set_number(ObjectRef::Id(2), css_keys::INSET_TOP_KIND + 10, 100.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::INSET_TOP_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::INSET_TOP_KIND + 1, 80.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 60.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 40.0);
        b.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, script_id);
        player.scene.apply_command_buffer(&b.finish()).unwrap();
        // Dispatch pointer BEFORE `advance()` has ever run.
        let step_out = player
            .step(&EngineStepInput {
                dt: 0.0,
                pointer_events: vec![EnginePointerEvent::Down {
                    x: 130.0,
                    y: 100.0,
                    pointer_id: 1,
                }],
                ..EngineStepInput::default()
            })
            .unwrap();
        assert!(
            step_out.pointer_hit && step_out.taken_pointer,
            "first-step pointer inside CSS-positioned interactive canvas must hit and capture"
        );
    }

    // 2. Declined canvas overlays never accumulate when an underlying Scene3D captures the pointer.
    {
        let mut s = Scene::with_size(200.0, 200.0);
        let harness = ScriptHostHarness::new();
        harness.attach(&mut s);
        harness.register_scene_script(
            &mut s,
            1,
            "decline.luau",
            r#"
            return function()
                return {
                    pointerDown = function(self, ev) end,
                }
            end
            "#,
        );
        let capturing_scene3d = compile_luau(
            r#"
            return function(scene)
                return {
                    pointerDown = function(self, ev)
                        ev:consume()
                    end,
                }
            end
            "#,
        );
        s.register_script_bytecode(2, "capture3d.luau", capturing_scene3d);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
        // Scene3D underneath.
        b.create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 2);
        // Declining canvas painted on top of Scene3D (`after = Some(Id(3))`).
        b.create(
            4,
            TYPE_SCRIPTED_DRAWABLE,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(3)),
        );
        b.set_unsigned(ObjectRef::Id(4), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
        s.apply_command_buffer(&b.finish()).unwrap();
        let _ = s.step(0.0);
        for pid in 10..15 {
            let down = s.pointer_down_with_id(100.0, 100.0, pid);
            assert!(down.script_captured.is_some());
            let _ = s.pointer_up_with_id(100.0, 100.0, pid);
        }
        assert_eq!(
            s.declined_script_overlays_len(),
            0,
            "declined overlay map must stay empty after captured pointer releases"
        );
    }

    // 3. Wheel-only (`pointerScroll`) and down-declining `<canvas>` overlays pass
    //    uncaptured Down/Move/Up through to underlying `<scene3d>`, while `pointerScroll`
    //    still handles wheel events.
    {
        let mut s = Scene::with_size(200.0, 200.0);
        let harness = ScriptHostHarness::new();
        harness.attach(&mut s);
        harness.register_scene_script(
            &mut s,
            1,
            "wheel.luau",
            r#"
            return function()
                return {
                    pointerScroll = function(self, ev)
                        ev:hit()
                    end,
                }
            end
            "#,
        );
        harness.register_scene_script(
            &mut s,
            2,
            "decline.luau",
            r#"
            return function()
                return {
                    pointerDown = function(self, ev) end,
                }
            end
            "#,
        );
        let uncaptured_s3d = compile_luau(
            r#"
            return function(scene)
                return {
                    pointerDown = function(self, ev)
                        scene:emit("phase", "down")
                    end,
                    pointerMove = function(self, ev)
                        scene:emit("phase", "move")
                    end,
                    pointerUp = function(self, ev)
                        scene:emit("phase", "up")
                    end,
                }
            end
            "#,
        );
        s.register_script_bytecode(3, "s3d.luau", uncaptured_s3d);
        let mut b = NxcbBuilder::new();
        b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
        b.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
        b.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
        b.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
        b.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
        b.create(
            3,
            TYPE_SCENE3D,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(2)),
        );
        b.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 3);
        b.create(
            4,
            TYPE_SCRIPTED_DRAWABLE,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(3)),
        );
        b.set_unsigned(ObjectRef::Id(4), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
        b.create(
            5,
            TYPE_SCRIPTED_DRAWABLE,
            Some(ObjectRef::Id(1)),
            Some(ObjectRef::Id(4)),
        );
        b.set_unsigned(ObjectRef::Id(5), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 2);
        s.apply_command_buffer(&b.finish()).unwrap();
        let _ = s.step(0.0);

        // Verify declining canvas is genuinely the front-most hit on pointer down.
        assert_eq!(s.hit_test(50.0, 50.0), s.resolve_ref(ObjectRef::Id(5)));
        let _ = s.pointer_down_with_id(50.0, 50.0, 9);
        let _ = s.pointer_move_with_id(60.0, 60.0, 0.016, 9);
        let _ = s.pointer_up_with_id(60.0, 60.0, 9);
        let step = s.step(0.0);
        let phases: Vec<String> = step
            .script_events
            .iter()
            .filter_map(|ev| match &ev.payload {
                ScriptEventPayload::String(v) => Some(v.clone()),
                _ => None,
            })
            .collect();
        assert_eq!(
            phases,
            vec!["down", "move", "up"],
            "uncaptured Scene3D must receive down, move, and up beneath wheel-only and declining canvases"
        );
        assert!(
            s.scroll_wheel(50.0, 50.0, 0.0, -10.0),
            "pointerScroll-only canvas must still handle scroll_wheel in EngineScriptHost"
        );
        assert_eq!(s.declined_script_overlays_len(), 0);
    }
}

#[test]
fn lazy_sync_stages_canvas_alongside_model3d_and_bumps_revision_on_late_script() {
    let glb = minimal_test_glb();

    // 1. Replacing a canvas script before an NXCB batch creates both a 200x200
    //    `<canvas>` and a `<model3d>` node must NOT instantiate the canvas before
    //    layout resolves its 200x200 box size.
    let mut file4 = EngineFile::new_empty(400.0, 400.0).expect("file4");
    let harness4 = ScriptHostHarness::new();
    let canvas_sid =
        harness4.register_file_script(&mut file4, "box_canvas.luau", r#"return function() return {} end"#);
    file4
        .register_model3d_validated("hero.glb", glb)
        .expect("register hero.glb on file4");
    let mut player4 = harness4.instantiate(&file4);
    // Replace canvas script before batch creates both <canvas> and <model3d>.
    harness4.register_file_script(
        &mut file4,
        "box_canvas.luau",
        r#"
        return function()
            return {
                init = function(self, context)
                    local w, _h = context:size()
                    context:emit("canvas_w", w)
                    return true
                end,
            }
        end
        "#,
    );

    let mut mixed = NxcbBuilder::new();
    mixed.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    mixed.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
    mixed.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
    mixed.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0);
    mixed.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
    mixed.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0);
    mixed.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    mixed.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, canvas_sid);
    mixed.create(4, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(3)), None);
    mixed.set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "canvas_w");
    mixed.set_unsigned(ObjectRef::Id(4), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 1);
    mixed.create(5, TYPE_MODEL3D, Some(ObjectRef::Id(1)), None);
    mixed.set_asset(ObjectRef::Id(5), PROP_MODEL3D_ASSET_ID, "hero.glb");
    player4
        .apply_command_buffer(&mixed.finish())
        .expect("apply mixed canvas + model3d batch");
    let s4 = player4.step(&EngineStepInput::default()).expect("step 4");
    assert!(
        s4.script_events.iter().any(|ev| {
            ev.name == "canvas_w"
                && matches!(ev.payload, ScriptEventPayload::Number(w) if (w - 200.0).abs() < 1e-3)
        }),
        "canvas factory staged alongside 3D lazy sync must observe resolved 200px width: {:?}",
        s4.script_events
    );

    // 2. Late-arriving canvas script bytecode staged on a pre-existing `<canvas>` node
    //    must advance `scene.revision()` so static drawables invalidate redraw caches.
    let mut file5 = EngineFile::new_empty(400.0, 400.0).expect("file5");
    let harness5 = ScriptHostHarness::new();
    let mut player5 = harness5.instantiate(&file5);
    let mut late_canvas = NxcbBuilder::new();
    late_canvas.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    late_canvas.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
    late_canvas.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
    late_canvas.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 160.0);
    late_canvas.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
    late_canvas.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 160.0);
    late_canvas.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    late_canvas.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 777);
    player5
        .apply_command_buffer(&late_canvas.finish())
        .expect("create waiting canvas");
    let _ = player5
        .step(&EngineStepInput::default())
        .expect("initial step before late script");
    let rev_before_late_canvas = player5.scene.revision();
    harness5.register_file_script_with_id(
        &mut file5,
        777,
        "late_static.luau",
        r#"return function() return { draw = function() end } end"#,
    );
    player5.sync_assets();
    assert!(
        player5.scene.revision() > rev_before_late_canvas,
        "staging and instantiating a late canvas script must bump scene revision for redraw invalidation"
    );

    // 3. `apply_command_buffer` receipt revision must match final `scene.revision()`
    //    even when a canvas resize callback bumps revision at the end of the batch.
    let mut file8 = EngineFile::new_empty(400.0, 400.0).expect("file8");
    let harness8 = ScriptHostHarness::new();
    let cid8 = harness8.register_file_script(
        &mut file8,
        "resize_rev.luau",
        r#"
        return function()
            return {
                resize = function(self, w, h) end,
                draw = function(self, r) end,
            }
        end
        "#,
    );
    let mut player8 = harness8.instantiate(&file8);
    let mut c8 = NxcbBuilder::new();
    c8.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    c8.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
    c8.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
    c8.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 100.0);
    c8.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
    c8.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
    c8.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    c8.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, cid8);
    let r8_init = player8
        .apply_command_buffer(&c8.finish())
        .expect("create resizable canvas");
    assert_eq!(r8_init.revision, player8.scene.revision());
    let mut c8_resize = NxcbBuilder::new();
    c8_resize.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 220.0);
    let r8_resize = player8
        .apply_command_buffer(&c8_resize.finish())
        .expect("resize canvas width");
    assert_eq!(
        r8_resize.revision,
        player8.scene.revision(),
        "batch receipt revision must capture post-layout/post-resize revision bumps"
    );

    // 4. Failed staged reload on a working `<canvas>` drawable tears down the superseded
    //    instance cleanly (clearing owes_time) while keeping batch receipt revision consistent.
    let mut file9 = EngineFile::new_empty(400.0, 400.0).expect("file9");
    let harness9 = ScriptHostHarness::new();
    let cid9 = harness9.register_file_script(
        &mut file9,
        "hot_reload.luau",
        r#"
        return function()
            return {
                init = function(self, ctx)
                    ctx:emit("reload_ok", 1)
                    return true
                end,
                resize = function(self, w, h)
                    self._resized_w = w
                end,
                advance = function(self, dt)
                    return true
                end,
                draw = function(self, r) end,
            }
        end
        "#,
    );
    let mut player9 = harness9.instantiate(&file9);
    let mut c9 = NxcbBuilder::new();
    c9.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None);
    c9.create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None);
    c9.set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1);
    c9.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 210.0);
    c9.set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1);
    c9.set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 100.0);
    c9.create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    c9.set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, cid9);
    player9
        .apply_command_buffer(&c9.finish())
        .expect("mount working canvas");
    let s9_ok = player9
        .step(&EngineStepInput::default())
        .expect("initial working step");
    assert!(s9_ok.owes_time, "working canvas advance must run");
    let script_idx9 = player9
        .scene
        .resolve_ref(ObjectRef::Id(3))
        .expect("script node");
    let script_id9 = ScriptId(player9.scene.tree.payload(script_idx9));
    assert_eq!(
        player9
            .scene
            .scripts
            .script(script_id9)
            .map(|s| s.solved_width),
        Some(210.0)
    );

    let rev_before_resize_reload = player9.scene.revision();
    harness9.register_file_script(
        &mut file9,
        "hot_reload.luau",
        r#"
        return function()
            return {
                init = function(self, ctx)
                    error("reload boom")
                end,
            }
        end
        "#,
    );
    player9.sync_assets();
    let mut c9_resize = NxcbBuilder::new();
    c9_resize.set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 220.0);
    let r9_resize = player9
        .apply_command_buffer(&c9_resize.finish())
        .expect("resize during throwing reload");
    assert_eq!(r9_resize.revision, player9.scene.revision());
    assert!(r9_resize.revision > rev_before_resize_reload);
    let s9_after = player9
        .step(&EngineStepInput::default())
        .expect("step after failed reload");
    assert!(
        !s9_after.owes_time,
        "failed staged reload must retire broken canvas instance and stop advancing"
    );
    assert!(
        player9
            .scene
            .scripts
            .script(script_id9)
            .is_some_and(|s| !s.initialized)
    );
}

#[test]
fn luau_canvas_and_scene3d_haptics_overloads_reentrancy_and_fault_isolation() {
    let canvas_src = r#"
        return function(context)
            local ctx = context
            local frame = 0
            return {
                init = function(self, c)
                    ctx = c
                    -- Validation assertions + empty table no-op + single pulse table:
                    assert(not pcall(function() c:haptic("light", "bad") end))
                    assert(not pcall(function() c:haptic({ { duration = 10 }, "bad" }) end))
                    assert(not pcall(function() c:haptic() end))
                    c:haptic({})
                    c:haptic({ at = 20, duration = 500, intensity = 0.8 })
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    frame = frame + 1
                    if frame == 1 then
                        -- Reentrant __index calling stopHaptics during haptic(proxy):
                        local proxy = setmetatable({}, {
                            __index = function(_t, k)
                                if k == "duration" then
                                    ctx:stopHaptics()
                                    return 500
                                elseif k == "at" then
                                    return 10
                                elseif k == "intensity" then
                                    return 0.6
                                end
                                return nil
                            end
                        })
                        ctx:haptic(proxy)
                    elseif frame == 2 then
                        -- Error on frame 2 must discard this haptic and stop prior active 500ms pattern!
                        ctx:haptic("heavy")
                        error("canvas boom")
                    end
                    return true
                end,
                draw = function(self, _renderer)
                    -- Accidental draw-time haptics must be discarded!
                    ctx:haptic("buzz")
                end,
            }
        end
    "#;

    let scene3d_src = r#"
        return function(scene)
            local frame = 0
            return {
                init = function(self)
                    assert(not pcall(function() scene:haptic("light", "bad") end))
                    assert(not pcall(function() scene.haptic("light", "bad") end))
                    scene:haptic({})
                    -- Dot syntax with single preset:
                    scene.haptic("medium", 0.75)
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    frame = frame + 1
                    if frame == 1 then
                        -- After 50ms dt, 25ms "medium" preset already expired at top of advance_inner,
                        -- so calling stopHaptics() must emit ZERO stale Stop commands!
                        scene:stopHaptics()
                    elseif frame == 2 then
                        -- Multi-pulse delayed pattern (500ms + 500ms = 1000ms active window):
                        scene:haptic({
                            { at = 500, duration = 500, intensity = 0.9 },
                        })
                    end
                    return true
                end,
            }
        end
    "#;

    let mut scene = Scene::with_size(200.0, 200.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut scene);
    harness.register_scene_script(&mut scene, 1, "canvas_h.luau", canvas_src);
    scene.register_script_bytecode(2, "scene3d_h.luau", compile_luau(scene3d_src));

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1)
        .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(4, TYPE_SCENE3D, Some(ObjectRef::Id(3)), None)
        .set_unsigned(ObjectRef::Id(4), PROP_SCENE3D_SCRIPT_ASSET_ID, 2)
        .create(
            5,
            css_keys::LAYOUT_CSS_STYLE,
            Some(ObjectRef::Id(3)),
            None,
        );
    scene.apply_command_buffer(&b.finish()).expect("initial mount");

    // Step 0 (dt = 0): both init() run and emit disjoint owner IDs!
    let r0 = scene.step(0.0);
    let mut canvas_owner = 0u64;
    let mut scene3d_owner = 0u64;
    for cmd in &r0.haptic_commands {
        match &cmd.kind {
            EngineHapticCommandKind::Pulses { owner_id, pulses } => {
                canvas_owner = *owner_id;
                assert_eq!(pulses.len(), 1);
                assert_eq!(pulses[0].delay_ms, 20);
                assert_eq!(pulses[0].duration_ms, 500);
                assert!((pulses[0].intensity - 0.8).abs() < 1e-6);
            }
            EngineHapticCommandKind::Preset {
                owner_id,
                preset,
                intensity,
            } => {
                scene3d_owner = *owner_id;
                assert_eq!(*preset, "medium");
                assert!((*intensity - 0.75).abs() < 1e-6);
            }
            other => panic!("unexpected step 0 haptic: {other:?}"),
        }
    }
    assert!(canvas_owner >= 1 && scene3d_owner >= 1 && canvas_owner != scene3d_owner);

    // Draw canvas: draw-time `ctx:haptic("buzz")` must be discarded!
    let canvas_node = scene.resolve_ref(ObjectRef::Id(2)).expect("canvas node");
    let canvas_sid = ScriptId(scene.tree.payload(canvas_node));
    let mut noop_factory = RecordingFactory::new();
    let mut noop_renderer = noop_factory.make_renderer();
    let _ = scene.scripts.draw_script(
        canvas_sid,
        Mat2D::default(),
        1.0,
        &mut noop_renderer,
        &mut noop_factory,
    );
    assert!(
        scene.scripts.take_pending_haptics().is_empty(),
        "draw-time haptics must be discarded"
    );

    // Step 1 (dt = 0.050s):
    // - scene3d's 25ms "medium" preset expired at top of advance_inner -> scene:stopHaptics() emits ZERO Stop!
    // - canvas's 520ms pattern is still active -> reentrant __index stopHaptics + Pulses emits Stop + Pulses!
    let r1 = scene.step(0.050);
    assert_eq!(r1.haptic_commands.len(), 2, "{:?}", r1.haptic_commands);
    assert_eq!(
        r1.haptic_commands[0].kind,
        EngineHapticCommandKind::Stop {
            owner_id: canvas_owner
        }
    );
    match &r1.haptic_commands[1].kind {
        EngineHapticCommandKind::Pulses { owner_id, pulses } => {
            assert_eq!(*owner_id, canvas_owner);
            assert_eq!(pulses[0].delay_ms, 10);
            assert_eq!(pulses[0].duration_ms, 500);
        }
        other => panic!("expected Pulses, got {other:?}"),
    }

    // Step 2 (dt = 0.016s):
    // - canvas frame 2 errors after calling ctx:haptic("heavy"): must discard "heavy" AND emit Stop!
    // - scene3d frame 2 queues 500ms-delayed + 500ms-duration pattern!
    let r2 = scene.step(0.016);
    assert_eq!(r2.haptic_commands.len(), 2, "{:?}", r2.haptic_commands);
    assert_eq!(
        r2.haptic_commands[0].kind,
        EngineHapticCommandKind::Stop {
            owner_id: canvas_owner
        }
    );
    match &r2.haptic_commands[1].kind {
        EngineHapticCommandKind::Pulses { owner_id, pulses } => {
            assert_eq!(*owner_id, scene3d_owner);
            assert_eq!(pulses[0].delay_ms, 500);
            assert_eq!(pulses[0].duration_ms, 500);
        }
        other => panic!("expected scene3d Pulses, got {other:?}"),
    }

    // Step 3: CSS visibility: hidden on scene3d's parent Box stops active scene3d haptic!
    let mut hide_b = NxcbBuilder::new();
    hide_b.set_unsigned(ObjectRef::Id(5), css_keys::VISIBILITY, 1); // hidden
    scene.apply_command_buffer(&hide_b.finish()).expect("hide_b");
    let r3 = scene.step(0.016);
    assert_eq!(
        r3.haptic_commands,
        vec![EngineHapticCommand {
            offset_ms: 0.0,
            kind: EngineHapticCommandKind::Stop {
                owner_id: scene3d_owner
            },
        }]
    );
}

#[test]
fn canvas_failed_reload_discards_broken_haptics_and_stops_prior() {
    let live_src = r#"
        return function(ctx)
            return {
                init = function(self, c)
                    self.ctx = c
                    c:haptic({ at = 0, duration = 2000, intensity = 0.5 })
                    return true
                end,
                advance = function(self, dt)
                    return true
                end,
            }
        end
    "#;
    let broken_reload_src = r#"
        return function(ctx)
            return {
                init = function(self, c)
                    c:haptic("heavy")
                    error("bad reload init")
                end,
            }
        end
    "#;

    let mut scene = Scene::with_size(200.0, 200.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut scene);
    harness.register_scene_script(&mut scene, 1, "live_reload.luau", live_src);
    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
    scene.apply_command_buffer(&b.finish()).expect("mount");

    let r0 = scene.step(0.0);
    assert_eq!(r0.haptic_commands.len(), 1, "{:?}", r0.haptic_commands);
    let owner_id = match &r0.haptic_commands[0].kind {
        EngineHapticCommandKind::Pulses { owner_id, .. } => *owner_id,
        other => panic!("expected Pulses, got {other:?}"),
    };

    // Reload with broken bytecode that queues "heavy" then throws in init():
    // - broken init's "heavy" is discarded
    // - prior active haptic pattern is stopped
    // - script is marked uninitialized and clears owes_time / needs_advance.
    harness.register_scene_script(&mut scene, 1, "live_reload.luau", broken_reload_src);
    let r1 = scene.step(0.050);
    assert_eq!(
        r1.haptic_commands,
        vec![EngineHapticCommand {
            offset_ms: 0.0,
            kind: EngineHapticCommandKind::Stop { owner_id },
        }],
        "failed reload must discard broken init haptics and stop prior active pattern"
    );
    let node = scene.resolve_ref(ObjectRef::Id(2)).expect("canvas node");
    let sid = ScriptId(scene.tree.payload(node));
    let entry = scene.scripts.script(sid).unwrap();
    assert!(!entry.initialized);
    assert!(!entry.last_owes_time && !entry.needs_advance);
    assert!(!r1.owes_time);
}

#[test]
fn canvas_init_returning_false_discards_haptics_and_stops_prior() {
    let reject_init_src = r#"
        return function()
            return {
                init = function(self, ctx)
                    ctx:haptic("heavy")
                    return false
                end,
                advance = function(self, dt)
                    return true
                end,
            }
        end
    "#;
    let active_src = r#"
        return function()
            return {
                init = function(self, ctx)
                    ctx:haptic({ at = 0, duration = 2000, intensity = 0.8 })
                    return true
                end,
            }
        end
    "#;

    let mut scene = Scene::with_size(200.0, 200.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut scene);
    harness.register_scene_script(&mut scene, 1, "reject.luau", reject_init_src);
    harness.register_scene_script(&mut scene, 2, "active.luau", active_src);

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1)
        .create(3, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(4, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(3)), None)
        .set_unsigned(ObjectRef::Id(4), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 2);
    scene.apply_command_buffer(&b.finish()).expect("mount");

    // Step 0: script 1's init returns false -> its "heavy" must be discarded; only script 2 emits!
    let r0 = scene.step(0.0);
    assert_eq!(r0.haptic_commands.len(), 1, "{:?}", r0.haptic_commands);
    let active_owner = match &r0.haptic_commands[0].kind {
        EngineHapticCommandKind::Pulses { owner_id, .. } => *owner_id,
        other => panic!("expected only script 2 Pulses, got {other:?}"),
    };
    let reject_node = scene.resolve_ref(ObjectRef::Id(2)).expect("reject node");
    let reject_sid = ScriptId(scene.tree.payload(reject_node));
    let reject_entry = scene.scripts.script(reject_sid).unwrap();
    assert!(
        !reject_entry.initialized,
        "script whose init returned false must not be marked initialized"
    );
    assert!(
        !reject_entry.last_owes_time && !reject_entry.needs_advance,
        "script whose init returned false must clear last_owes_time and needs_advance"
    );

    // Reload active script 2 with bytecode whose init queues "heavy" then returns false:
    // must emit Stop for prior active pattern, discard "heavy", and clear owes_time!
    harness.register_scene_script(&mut scene, 2, "active.luau", reject_init_src);
    let r1 = scene.step(0.016);
    assert_eq!(
        r1.haptic_commands,
        vec![EngineHapticCommand {
            offset_ms: 0.0,
            kind: EngineHapticCommandKind::Stop {
                owner_id: active_owner
            },
        }]
    );
    let active_node = scene.resolve_ref(ObjectRef::Id(4)).expect("active node");
    let active_sid = ScriptId(scene.tree.payload(active_node));
    let active_entry = scene.scripts.script(active_sid).unwrap();
    assert!(!active_entry.last_owes_time && !active_entry.needs_advance);
    assert!(!r1.owes_time);
}

#[test]
fn player_step_advances_haptic_expiry_before_pointer_callbacks() {
    let src = r#"
        return function()
            return {
                init = function(self, ctx)
                    self.ctx = ctx
                    self.presses = 0
                    ctx:haptic("selection") -- 8ms preset
                    return true
                end,
                pointerDown = function(self, ev)
                    ev:hit()
                    self.presses += 1
                    if self.presses == 1 then
                        -- Fired after dt = 16ms (> 8ms): selection already expired -> ZERO Stop!
                        self.ctx:stopHaptics()
                    elseif self.presses == 2 then
                        -- Start a fresh 8ms selection preset
                        self.ctx:haptic("selection")
                    elseif self.presses == 3 then
                        -- Fired after dt = 4ms (< 8ms): selection STILL active -> emits Stop!
                        self.ctx:stopHaptics()
                    end
                end,
            }
        end
    "#;

    let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
    let harness = ScriptHostHarness::new();
    let sid = harness.register_file_script(&mut file, "ptr_haptic.luau", src);
    let mut player = harness.instantiate(&file);

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(2), css_keys::WIDTH_KIND + 1, 200.0)
        .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(2), css_keys::HEIGHT_KIND + 1, 200.0)
        .create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, sid);
    player.apply_command_buffer(&b.finish()).expect("mount");

    let out0 = player.step(&EngineStepInput::default()).expect("step 0");
    assert_eq!(out0.haptic_commands.len(), 1);
    let owner_id = match &out0.haptic_commands[0].kind {
        EngineHapticCommandKind::Preset {
            owner_id, preset, ..
        } => {
            assert_eq!(*preset, "selection");
            *owner_id
        }
        other => panic!("expected selection Preset, got {other:?}"),
    };

    // Step 1 (dt = 16ms > 8ms): pointerDown calls stopHaptics() -> ZERO stale Stop!
    let out1 = player
        .step(&EngineStepInput {
            dt: 0.016,
            pointer_events: vec![
                EnginePointerEvent::Down {
                    x: 50.0,
                    y: 50.0,
                    pointer_id: 1,
                },
                EnginePointerEvent::Up {
                    x: 50.0,
                    y: 50.0,
                    pointer_id: 1,
                },
            ],
            ..EngineStepInput::default()
        })
        .expect("step 1");
    assert!(
        out1.haptic_commands.is_empty(),
        "expired 8ms selection preset must not emit stale Stop from pointerDown after 16ms: {:?}",
        out1.haptic_commands
    );

    // Step 2 (dt = 16ms): pointerDown triggers a fresh 8ms selection preset.
    let out2 = player
        .step(&EngineStepInput {
            dt: 0.016,
            pointer_events: vec![
                EnginePointerEvent::Down {
                    x: 50.0,
                    y: 50.0,
                    pointer_id: 2,
                },
                EnginePointerEvent::Up {
                    x: 50.0,
                    y: 50.0,
                    pointer_id: 2,
                },
            ],
            ..EngineStepInput::default()
        })
        .expect("step 2");
    assert_eq!(out2.haptic_commands.len(), 1);

    // Step 3 (dt = 4ms < 8ms): pointerDown calls stopHaptics() -> MUST emit Stop!
    let out3 = player
        .step(&EngineStepInput {
            dt: 0.004,
            pointer_events: vec![
                EnginePointerEvent::Down {
                    x: 50.0,
                    y: 50.0,
                    pointer_id: 3,
                },
                EnginePointerEvent::Up {
                    x: 50.0,
                    y: 50.0,
                    pointer_id: 3,
                },
            ],
            ..EngineStepInput::default()
        })
        .expect("step 3");
    assert_eq!(
        out3.haptic_commands,
        vec![EngineHapticCommand {
            offset_ms: 0.0,
            kind: EngineHapticCommandKind::Stop { owner_id },
        }]
    );
}

#[test]
fn non_haptic_canvases_skip_visibility_sweep_while_pending_haptic_still_cancels_on_hide() {
    let plain_src = r#"
        return function()
            return {
                val = 0,
                draw = function(self, _r) end,
            }
        end
    "#;
    let pending_haptic_src = r#"
        return function()
            return {
                init = function(self, ctx)
                    ctx:haptic({ at = 0, duration = 500, intensity = 0.8 })
                    return true
                end,
            }
        end
    "#;

    let mut scene = Scene::with_size(200.0, 200.0);
    let harness = ScriptHostHarness::new();
    harness.attach(&mut scene);
    harness.register_scene_script(&mut scene, 1, "plain.luau", plain_src);
    harness.register_scene_script(&mut scene, 2, "pending.luau", pending_haptic_src);

    // Mount 64 non-haptic canvases with numeric inputs: `has_any_live_owners()` remains false.
    let mut b = NxcbBuilder::new();
    let mut next_id = 1u64;
    for _ in 0..64 {
        let box_id = next_id;
        let canvas_id = next_id + 1;
        let input_id = next_id + 2;
        next_id += 3;
        b.create(box_id, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(canvas_id, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(box_id)), None)
            .set_unsigned(ObjectRef::Id(canvas_id), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1)
            .create(input_id, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(canvas_id)), None)
            .set_text(ObjectRef::Id(input_id), PROP_COMPONENT_NAME, "val")
            .set_number(ObjectRef::Id(input_id), PROP_CUSTOM_NUMBER_VALUE, 1.0);
    }
    scene.apply_command_buffer(&b.finish()).expect("mount 64");
    assert!(
        !scene.haptics.has_any_live_owners(),
        "non-haptic canvases must leave HapticQueue empty (O(1) visibility fast-path)"
    );
    let r0 = scene.step(0.016);
    assert!(r0.haptic_commands.is_empty());
    assert!(!scene.haptics.has_any_live_owners());

    // Mount a haptic canvas with CssStyle, advance without draining (so play sits in pending_plays),
    // then hide it BEFORE step commits -> unpublished pending play must be canceled!
    let mut b2 = NxcbBuilder::new();
    let h_box = next_id;
    let h_css = next_id + 1;
    let h_canvas = next_id + 2;
    b2.create(h_box, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(h_css, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(h_box)), None)
        .create(h_canvas, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(h_box)), None)
        .set_unsigned(ObjectRef::Id(h_canvas), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 2);
    scene.apply_command_buffer(&b2.finish()).expect("mount haptic");
    let _ = scene.advance(0.0);
    assert!(
        scene.haptics.has_any_live_owners(),
        "unpublished queued play must register as live owner for visibility cancellation"
    );
    let mut hide = NxcbBuilder::new();
    hide.set_unsigned(ObjectRef::Id(h_css), css_keys::VISIBILITY, 1);
    scene.apply_command_buffer(&hide.finish()).expect("hide");
    // Standalone `Scene::advance(dt)` must cancel the hidden unpublished
    // script haptic immediately even before `step()` drains it.
    let _ = scene.advance(0.016);
    assert!(
        !scene.haptics.has_any_live_owners(),
        "standalone Scene::advance must drop hidden unpublished script haptic"
    );
    let r1 = scene.step(0.016);
    assert!(
        r1.haptic_commands.is_empty(),
        "unpublished play on newly hidden node must be dropped without publishing: {:?}",
        r1.haptic_commands
    );

    // Also verify Scene3D trigger input writes flush pending haptics (without requiring a
    // full visibility sweep on each write) while step-end visibility sweep still stops it
    // when hidden later.
    let s3d_trigger_src = r#"
        return function(scene)
            return {
                onPing = function(self)
                    scene:haptic({ at = 0, duration = 1000, intensity = 0.7 })
                end,
            }
        end
    "#;
    scene.register_script_bytecode(3, "s3d_trig.luau", compile_luau(s3d_trigger_src));
    let s_box = h_canvas + 1;
    let s_css = s_box + 1;
    let s_node = s_box + 2;
    let s_trig = s_box + 3;
    let mut b3 = NxcbBuilder::new();
    b3.create(s_box, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(s_css, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(s_box)), None)
        .create(s_node, TYPE_SCENE3D, Some(ObjectRef::Id(s_box)), None)
        .set_unsigned(ObjectRef::Id(s_node), PROP_SCENE3D_SCRIPT_ASSET_ID, 3)
        .create(s_trig, TYPE_SCRIPT_INPUT_TRIGGER, Some(ObjectRef::Id(s_node)), None)
        .set_text(ObjectRef::Id(s_trig), PROP_COMPONENT_NAME, "onPing");
    scene.apply_command_buffer(&b3.finish()).expect("mount s3d");
    let _ = scene.step(0.0);

    let mut fire = NxcbBuilder::new();
    fire.set_unsigned(ObjectRef::Id(s_trig), PROP_CUSTOM_TRIGGER_VALUE, 1);
    scene.apply_command_buffer(&fire.finish()).expect("fire s3d trigger");
    let r2 = scene.step(0.016);
    assert_eq!(r2.haptic_commands.len(), 1, "{:?}", r2.haptic_commands);
    let s3d_owner = match &r2.haptic_commands[0].kind {
        EngineHapticCommandKind::Pulses { owner_id, .. } => *owner_id,
        other => panic!("expected Scene3D trigger Pulses, got {other:?}"),
    };

    let mut hide_s3d = NxcbBuilder::new();
    hide_s3d.set_unsigned(ObjectRef::Id(s_css), css_keys::VISIBILITY, 1);
    scene.apply_command_buffer(&hide_s3d.finish()).expect("hide s3d");
    let r3 = scene.step(0.016);
    assert_eq!(
        r3.haptic_commands,
        vec![EngineHapticCommand {
            offset_ms: 0.0,
            kind: EngineHapticCommandKind::Stop {
                owner_id: s3d_owner,
            },
        }]
    );
}

#[test]
fn deferred_session_scene3d_cached_bg1_reuses_backed_images_and_recovers_cleanly() {
    use nux_ore_metal::context::{
        ActiveRenderPass, CanvasTextureInfo, Context, ContextApi, FrameDescriptor, ReplayCaps,
        ShaderTarget,
    };
    use nux_ore_metal::gpu_resource::{AnyResourceHandle, ResourceHandle};
    use nux_ore_metal::ore_cmd::ore_deferred_resource::{
        DeferredBindGroup, DeferredBindGroupLayout, DeferredBuffer, DeferredPipeline,
        DeferredSampler, DeferredShaderModule, DeferredTexture, DeferredTextureView,
    };
    use nux_ore_metal::render_pass::RenderPassApi;
    use nux_ore_metal::types::{
        BindGroupDesc, BindGroupLayoutDesc, BufferDesc, Features, IndexFormat, PipelineDesc,
        RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureFormat, TextureViewDesc,
        TextureViewDimension,
    };
    use nux_render_api::shader_asset::{
        NUX_INTERFACE_SECTION, RSTB_MAGIC, RSTB_VERSION, WGSL_BINDING_MAP_TARGET,
        WGSL_SOURCE_TARGET,
    };
    use nux_render_api::{
        ColorInt, DeferredCanvasHost, DeferredCanvasHostHandle, FillRule, ImageDecodeError,
        Material3dFlags, NullFactory, NullRenderer, OreContextHandle, PersistentFactoryContext,
        RawPath, RenderBuffer, RenderBufferFlags, RenderBufferType, RenderCanvas,
        RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode, RenderCanvasHandle,
        RenderImage, RenderImageSizeState, RenderPaint, RenderPath, RenderShader, Renderer,
        ShaderGeometryKind, ShaderHookKind, ShaderInterface, ShaderReadFlags, TextureSlot,
        encode_shader_interface,
    };
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::deferred_session::DeferredSession;
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;
    use std::any::Any;
    use std::cell::Cell;
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    // Valid 1x1 RGBA PNGs with distinct bytes so `DeferredFactory::decode_image`
    // does not deduplicate them across distinct image assets.
    let make_1x1_png = |rgba: [u8; 4]| -> Vec<u8> {
        let mut out = Vec::new();
        // Minimal valid uncompressed PNG built via adler32/crc32 using standard chunks.
        // We only need distinct pixel payloads; encode using zlib store block (level 0).
        fn crc32(bytes: &[u8]) -> u32 {
            let mut crc = 0xFFFF_FFFFu32;
            for &b in bytes {
                crc ^= u32::from(b);
                for _ in 0..8 {
                    let mask = (crc & 1).wrapping_neg();
                    crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
                }
            }
            !crc
        }
        fn push_chunk(out: &mut Vec<u8>, kind: &[u8; 4], data: &[u8]) {
            let len = u32::try_from(data.len()).expect("png chunk fits u32");
            out.extend_from_slice(&len.to_be_bytes());
            out.extend_from_slice(kind);
            out.extend_from_slice(data);
            let mut crc_in = Vec::with_capacity(4usize.saturating_add(data.len()));
            crc_in.extend_from_slice(kind);
            crc_in.extend_from_slice(data);
            out.extend_from_slice(&crc32(&crc_in).to_be_bytes());
        }
        out.extend_from_slice(b"\x89PNG\r\n\x1a\n");
        let ihdr = [
            0, 0, 0, 1, // width = 1
            0, 0, 0, 1, // height = 1
            8, // bit depth
            6, // RGBA
            0, 0, 0,
        ];
        push_chunk(&mut out, b"IHDR", &ihdr);
        let raw = [0u8, rgba[0], rgba[1], rgba[2], rgba[3]];
        let mut s1: u32 = 1;
        let mut s2: u32 = 0;
        for &b in &raw {
            s1 = (s1.saturating_add(u32::from(b))) % 65521;
            s2 = (s2.saturating_add(s1)) % 65521;
        }
        let adler = (s2 << 16) | s1;
        let mut zlib = vec![0x78, 0x01, 0x01, 0x05, 0x00, 0xFA, 0xFF];
        zlib.extend_from_slice(&raw);
        zlib.extend_from_slice(&adler.to_be_bytes());
        push_chunk(&mut out, b"IDAT", &zlib);
        push_chunk(&mut out, b"IEND", &[]);
        out
    };

    // Build a minimal valid Material3D RSTB v4 + NXIF artifact with Group 0 PBR
    // bindings (UBO + 6 textures + 6 samplers) and Group 1 user texture binding 1
    // + sampler binding 9.
    let make_material3d_tex_rstb = || -> Vec<u8> {
        let iface = ShaderInterface {
            hook_kind: ShaderHookKind::Material3d,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags::default(),
            ubo_size: 0,
            fields: Vec::new(),
            textures: vec![TextureSlot {
                name: "albedoTex".to_owned(),
                group: 1,
                binding: 1,
                sampled: true,
            }],
            passes: Vec::new(),
            material_flags: Material3dFlags::default(),
        };
        let nxif = encode_shader_interface(&iface).expect("encode NXIF");
        let wgsl_src = b"@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); } @fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let mut wgsl_blob = vec![2u8];
        for (stage, name) in [(0u8, b"vs_main" as &[u8]), (1u8, b"fs_main" as &[u8])] {
            wgsl_blob.push(stage);
            let name_len = u16::try_from(name.len()).expect("entry name fits u16");
            wgsl_blob.extend_from_slice(&name_len.to_le_bytes());
            wgsl_blob.extend_from_slice(name);
            wgsl_blob.extend_from_slice(&name_len.to_le_bytes());
            wgsl_blob.extend_from_slice(name);
        }
        let src_len = u32::try_from(wgsl_src.len()).expect("wgsl src fits u32");
        wgsl_blob.extend_from_slice(&src_len.to_le_bytes());
        wgsl_blob.extend_from_slice(wgsl_src);

        // BindingMap v3 / alloc v2, 18-byte entries:
        // Group 0: binding 0 UBO, bindings 1..=6 sampledTexture (kind=3), bindings 7..=12 sampler (kind=5)
        // Group 1: binding 1 sampledTexture (kind=3), binding 9 sampler (kind=5)
        let mut entries: Vec<(u8, u8, u8, u8)> = vec![(0, 0, 0, 3)];
        for b in 1..=6u8 {
            entries.push((0, b, 3, 2));
        }
        for b in 7..=12u8 {
            entries.push((0, b, 5, 2));
        }
        entries.push((1, 1, 3, 2));
        entries.push((1, 9, 5, 2));
        let mut bmap = Vec::new();
        bmap.push(3); // blob_version
        bmap.push(2); // allocator_version
        bmap.extend_from_slice(&18u16.to_le_bytes());
        let entry_count = u32::try_from(entries.len()).expect("entries fit u32");
        bmap.extend_from_slice(&entry_count.to_le_bytes());
        bmap.extend_from_slice(&9u16.to_le_bytes());
        bmap.extend_from_slice(&0u16.to_le_bytes());
        for (group, binding, kind, stage_mask) in entries {
            bmap.push(group);
            bmap.push(binding);
            bmap.push(kind);
            bmap.push(stage_mask);
            bmap.push(0); // backendSpace
            bmap.extend_from_slice(&u16::from(binding).to_le_bytes()); // VS slot
            bmap.extend_from_slice(&u16::from(binding).to_le_bytes()); // FS slot
            bmap.extend_from_slice(&0u16.to_le_bytes()); // CS slot
            bmap.push(0); // TextureViewDim::2D
            bmap.push(0); // TextureSampleType::Float
            bmap.push(0); // multisampled = false
            bmap.extend_from_slice(&0u32.to_le_bytes()); // minBindingSize
        }

        let variants: &[(u8, &[u8])] = &[
            (WGSL_SOURCE_TARGET, &wgsl_blob),
            (WGSL_BINDING_MAP_TARGET, &bmap),
        ];
        let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, &nxif)];
        let mut out = vec![0x00u8];
        out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
        out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
        out.push(u8::try_from(variants.len()).expect("variants fit u8"));
        out.push(u8::try_from(sections.len()).expect("sections fit u8"));
        let mut offset = 0u32;
        for &(target, blob) in variants {
            let blob_len = u32::try_from(blob.len()).expect("blob fits u32");
            out.push(target);
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&blob_len.to_le_bytes());
            offset = offset.saturating_add(blob_len);
        }
        for &(tag, payload) in sections {
            let payload_len = u16::try_from(payload.len()).expect("section fits u16");
            out.push(tag);
            out.extend_from_slice(&payload_len.to_le_bytes());
            out.extend_from_slice(payload);
        }
        for &(_, blob) in variants {
            out.extend_from_slice(blob);
        }
        out
    };

    #[derive(Clone)]
    struct BackedReplayImage {
        size_state: RenderImageSizeState,
        identity: Rc<()>,
        tex_token: usize,
        width: u32,
        height: u32,
    }
    impl RenderImage for BackedReplayImage {
        fn image_size_state(&self) -> &RenderImageSizeState {
            &self.size_state
        }
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn retain_image(&self) -> Rc<dyn RenderImage> {
            Rc::new(self.clone())
        }
        fn image_identity(&self) -> usize {
            Rc::as_ptr(&self.identity) as usize
        }
        fn ore_texture_info(&self) -> Option<CanvasTextureInfo> {
            Some(CanvasTextureInfo {
                canvas: std::ptr::null_mut(),
                texture: self.tex_token as *mut c_void,
                width: self.width,
                height: self.height,
                owner: None,
            })
        }
        fn width(&self) -> u32 {
            self.width
        }
        fn height(&self) -> u32 {
            self.height
        }
        fn has_immutable_content(&self) -> bool {
            true
        }
    }

    struct ReplayDecodeFactory {
        inner: NullFactory,
        fail_decode: Rc<Cell<bool>>,
        next_tex_token: Rc<Cell<usize>>,
    }
    impl Factory for ReplayDecodeFactory {
        fn make_render_buffer(
            &mut self,
            t: RenderBufferType,
            f: RenderBufferFlags,
            s: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner.make_render_buffer(t, f, s)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            c: &[ColorInt],
            s: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner.make_linear_gradient(sx, sy, ex, ey, c, s)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            r: f32,
            c: &[ColorInt],
            s: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner.make_radial_gradient(cx, cy, r, c, s)
        }
        fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(p, f)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.inner.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, _: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            if self.fail_decode.get() {
                return Err(ImageDecodeError);
            }
            let token = self.next_tex_token.get();
            self.next_tex_token.set(token.saturating_add(1));
            Ok(Box::new(BackedReplayImage {
                size_state: RenderImageSizeState::default(),
                identity: Rc::new(()),
                tex_token: token,
                width: 1,
                height: 1,
            }))
        }
    }

    struct ReplayActivePass;
    impl ActiveRenderPass for ReplayActivePass {
        fn isFinished(&self) -> bool {
            false
        }
        fn finish(&self) {}
    }
    struct ReplayPass {
        draws: Rc<Cell<usize>>,
        bound_bg1: Rc<RefCell<Vec<u32>>>,
        current_bg1: Option<u32>,
    }
    impl RenderPassApi for ReplayPass {
        fn asAny(&self) -> &dyn Any {
            self
        }
        fn asAnyMut(&mut self) -> &mut dyn Any {
            self
        }
        fn intoAny(self: Box<Self>) -> Box<dyn Any> {
            self
        }
        fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
            std::rc::Weak::<ReplayActivePass>::new()
        }
        fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
        fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
        fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
        fn setBindGroup(
            &mut self,
            group_index: u32,
            bg: Option<&AnyResourceHandle>,
            _: Option<&[u32]>,
            _: u32,
        ) {
            if group_index == 1 {
                self.current_bg1 = bg
                    .and_then(|h| h.downcast_ref::<DeferredBindGroup>())
                    .map(DeferredBindGroup::clientHandle);
            }
        }
        fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
        fn setStencilReference(&mut self, _: u32) {}
        fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {
            self.draws.set(self.draws.get().saturating_add(1));
            if let Some(bg_id) = self.current_bg1 {
                self.bound_bg1.borrow_mut().push(bg_id);
            }
        }
        fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
            self.draws.set(self.draws.get().saturating_add(1));
            if let Some(bg_id) = self.current_bg1 {
                self.bound_bg1.borrow_mut().push(bg_id);
            }
        }
        fn finish(&mut self) {}
        fn validate(&self) {}
    }

    struct ReplayOreSpy {
        base: Context,
        next_id: u32,
        wrap_rive_textures: Rc<RefCell<Vec<usize>>>,
        bg1_allocs: Rc<Cell<usize>>,
        draws: Rc<Cell<usize>>,
        bound_bg1: Rc<RefCell<Vec<u32>>>,
    }
    impl ReplayOreSpy {
        fn alloc(&mut self) -> u32 {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            id
        }
    }
    #[allow(non_snake_case)]
    impl ContextApi for ReplayOreSpy {
        fn contextBase(&self) -> &Context {
            &self.base
        }
        fn isRecording(&self) -> bool {
            false
        }
        fn featuresKnown(&self) -> bool {
            true
        }
        fn features(&self) -> Features {
            self.base.features()
        }
        fn lastError(&self) -> String {
            self.base.lastError()
        }
        fn clearLastError(&self) {
            self.base.clearLastError();
        }
        fn setLastError(&self, m: &str) {
            self.base.setLastError(m);
        }
        fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(
                ResourceHandle::new_buffer(
                    None,
                    DeferredBuffer::new(h, 1, None, None, desc.size, desc.usage),
                )
                .erase(),
            )
        }
        fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(
                ResourceHandle::new_texture(None, DeferredTexture::new(h, 1, None, None, desc))
                    .erase(),
            )
        }
        fn makeTextureViewImpl(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(
                ResourceHandle::new(
                    None,
                    DeferredTextureView::new(h, 1, None, None, desc.texture.cloned(), desc),
                )
                .erase(),
            )
        }
        fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(ResourceHandle::new(None, DeferredSampler::new(h, 1, None, None)).erase())
        }
        fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            let mut m = DeferredShaderModule::new(h, 1, None, None);
            if desc.bindingMapBytes.is_some() && desc.bindingMapSize > 0 {
                m.base.applyBindingMapFromDesc(desc);
            }
            Some(ResourceHandle::new(None, m).erase())
        }
        fn makeBindGroupLayout(
            &mut self,
            desc: &BindGroupLayoutDesc<'_>,
        ) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(
                ResourceHandle::new(None, DeferredBindGroupLayout::new(h, 1, None, None, desc))
                    .erase(),
            )
        }
        fn makePipeline(
            &mut self,
            desc: &PipelineDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            let p = DeferredPipeline::new(h, 1, None, None, desc)?;
            Some(ResourceHandle::new(None, p).erase())
        }
        fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            if desc.label == Some("nux.scene3d.bg1") {
                self.bg1_allocs.set(self.bg1_allocs.get().saturating_add(1));
            }
            Some(ResourceHandle::new(None, DeferredBindGroup::new(h, 1, None, None, desc)).erase())
        }
        fn beginRenderPass(
            &mut self,
            _: &RenderPassDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<Box<dyn RenderPassApi>> {
            Some(Box::new(ReplayPass {
                draws: Rc::clone(&self.draws),
                bound_bg1: Rc::clone(&self.bound_bg1),
                current_bg1: None,
            }))
        }
        fn beginFrame(&mut self, _: &FrameDescriptor) {}
        fn endFrame(&mut self) {}
        fn waitForGPU(&mut self) {}
        unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
            let tex = self.makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                depthOrArrayLayers: 1,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                numMipmaps: 1,
                sampleCount: 1,
                ..TextureDesc::default()
            })?;
            self.makeTextureViewImpl(&TextureViewDesc {
                texture: Some(&tex),
                dimension: TextureViewDimension::texture2D,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
                ..TextureViewDesc::default()
            })
        }
        unsafe fn wrapRiveTexture(
            &mut self,
            texture: *mut c_void,
            w: u32,
            h: u32,
        ) -> Option<AnyResourceHandle> {
            self.wrap_rive_textures.borrow_mut().push(texture as usize);
            let tex = self.makeTexture(&TextureDesc {
                width: w.max(1),
                height: h.max(1),
                depthOrArrayLayers: 1,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                numMipmaps: 1,
                sampleCount: 1,
                ..TextureDesc::default()
            })?;
            self.makeTextureViewImpl(&TextureViewDesc {
                texture: Some(&tex),
                dimension: TextureViewDimension::texture2D,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
                ..TextureViewDesc::default()
            })
        }
        fn shaderTarget(&self) -> ShaderTarget {
            ShaderTarget::wgsl
        }
    }

    struct DummyCanvas(u32, u32, Rc<dyn RenderImage>);
    impl RenderCanvas for DummyCanvas {
        fn width(&self) -> u32 {
            self.0
        }
        fn height(&self) -> u32 {
            self.1
        }
        fn is_backed(&self) -> bool {
            true
        }
        fn render_image(&self) -> Rc<dyn RenderImage> {
            Rc::clone(&self.2)
        }
        fn ore_texture_info(&self) -> Option<CanvasTextureInfo> {
            Some(CanvasTextureInfo {
                canvas: std::ptr::dangling_mut::<c_void>(),
                texture: 2usize as *mut c_void,
                width: self.0,
                height: self.1,
                owner: None,
            })
        }
        fn begin_frame_with_mode(
            &mut self,
            _: ColorInt,
            _: RenderCanvasFrameMode,
        ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
            Err(RenderCanvasError::unsupported())
        }
    }

    struct SessionCanvasHost {
        session: DeferredSession,
    }
    impl DeferredCanvasHost for SessionCanvasHost {
        fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Some(Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img)))))
        }
        fn content_canvas_image(
            &mut self,
            canvas: &RenderCanvasHandle,
        ) -> Option<Rc<dyn RenderImage>> {
            self.session.content_canvas_image(canvas)
        }
        fn begin_canvas_content(
            &mut self,
            canvas: RenderCanvasHandle,
            clear_color: ColorInt,
        ) -> Option<Box<dyn Renderer>> {
            self.session.begin_canvas_content(canvas, clear_color)
        }
        fn end_canvas_content(&mut self, canvas: &RenderCanvasHandle) {
            self.session.end_canvas_content(canvas);
        }
        fn supports_interleaved_ore(&self) -> bool {
            self.session.supports_interleaved_ore()
        }
        fn is_recording_canvas_content(&self) -> Option<bool> {
            self.session.is_recording_canvas_content()
        }
        fn deferred_frame_commit_token(
            &self,
        ) -> Option<Arc<nux_render_api::DeferredFrameCommitToken>> {
            self.session.deferred_frame_commit_token()
        }
        fn resume_canvas_content(
            &mut self,
            canvas: RenderCanvasHandle,
        ) -> Option<Box<dyn Renderer>> {
            self.session.resume_canvas_content(canvas)
        }
        fn flush_interleaved_ore(&mut self) {
            self.session.flush_interleaved_ore();
        }
        fn begin_independent_ore(&self) -> Option<u32> {
            self.session.begin_independent_ore()
        }
        fn hoist_independent_ore(
            &mut self,
            output_canvas: &RenderCanvasHandle,
            ore_begin: Option<u32>,
        ) {
            self.session.hoist_independent_ore(output_canvas, ore_begin);
        }
    }

    struct SessionFactory {
        session: DeferredSession,
        host: DeferredCanvasHostHandle,
    }
    impl Factory for SessionFactory {
        fn ore(&mut self) -> Option<OreContextHandle> {
            self.session.ore()
        }
        fn gpu_canvas_shader_profile(&self) -> nux_render_api::GpuCanvasShaderProfile {
            self.session.gpu_canvas_shader_profile()
        }
        fn make_render_canvas(
            &mut self,
            width: u32,
            height: u32,
        ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Ok(Box::new(DummyCanvas(width, height, img)))
        }
        fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
            Some(Rc::clone(&self.host))
        }
        fn make_render_buffer(
            &mut self,
            t: RenderBufferType,
            f: RenderBufferFlags,
            s: usize,
        ) -> Box<dyn RenderBuffer> {
            self.session.make_render_buffer(t, f, s)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            c: &[ColorInt],
            s: &[f32],
        ) -> Box<dyn RenderShader> {
            self.session.make_linear_gradient(sx, sy, ex, ey, c, s)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            r: f32,
            c: &[ColorInt],
            s: &[f32],
        ) -> Box<dyn RenderShader> {
            self.session.make_radial_gradient(cx, cy, r, c, s)
        }
        fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
            self.session.make_render_path(p, f)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.session.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.session.make_render_paint()
        }
        fn decode_image(&mut self, bytes: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.session.decode_image(bytes)
        }
    }

    struct ReplaySink {
        factory: PersistentFactory<ReplayDecodeFactory>,
        ore: OreContextHandle,
    }
    impl DeferredFrameSink for ReplaySink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory
                .persistent_context()
                .expect("replay factory context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            Some(Rc::clone(&self.ore))
        }
        fn begin_screen_frame(&mut self, _: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
        }
    }

    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: true,
        shaderTarget: ShaderTarget::wgsl,
        canvasTargetFormat: TextureFormat::rgba8unorm,
    };
    let session = DeferredSession::with_caps(caps);
    let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(SessionCanvasHost {
        session: session.clone(),
    }));
    let mut factory = SessionFactory {
        session: session.clone(),
        host,
    };

    let fail_decode = Rc::new(Cell::new(false));
    let next_tex_token = Rc::new(Cell::new(0x100usize));
    let wrap_rive_textures = Rc::new(RefCell::new(Vec::new()));
    let bg1_allocs = Rc::new(Cell::new(0usize));
    let replay_draws = Rc::new(Cell::new(0usize));
    let bound_bg1 = Rc::new(RefCell::new(Vec::new()));
    let replay_ore: OreContextHandle = Rc::new(RefCell::new(ReplayOreSpy {
        base: nux_ore_metal::new_context_backend_base(Features::default(), None),
        next_id: 1,
        wrap_rive_textures: Rc::clone(&wrap_rive_textures),
        bg1_allocs: Rc::clone(&bg1_allocs),
        draws: Rc::clone(&replay_draws),
        bound_bg1: Rc::clone(&bound_bg1),
    }));
    let mut sink = ReplaySink {
        factory: PersistentFactory::new(ReplayDecodeFactory {
            inner: NullFactory::new(),
            fail_decode: Rc::clone(&fail_decode),
            next_tex_token: Rc::clone(&next_tex_token),
        }),
        ore: replay_ore,
    };
    let mut replayer = DeferredReplayer::default();

    let mut scene = Scene::with_size(256.0, 256.0);
    scene
        .register_shader_asset(10, "shaders/textured.wgsl", make_material3d_tex_rstb())
        .expect("register Material3d shader");
    let s3d_script = r#"
        return function(scene)
            local box = Mesh3D.box(1.0, 1.0, 1.0)
            local mat = scene:material("shaders/textured.wgsl")
            mat:setTexture("albedoTex", "tex")
            local ent = scene:spawn(box)
            ent:setMaterial(mat)
            local angle = 0.0
            return {
                advance = function(self, dt)
                    angle = angle + dt
                    ent:setEuler(0, angle, 0)
                    return true
                end,
            }
        end
    "#;
    scene.register_script_bytecode(20, "s3d_bg1.luau", compile_luau(s3d_script));

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
        .set_number(
            ObjectRef::Id(2),
            css_keys::WIDTH_KIND.saturating_add(1),
            256.0,
        )
        .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
        .set_number(
            ObjectRef::Id(2),
            css_keys::HEIGHT_KIND.saturating_add(1),
            256.0,
        )
        .create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 20);
    scene
        .apply_command_buffer(&b.finish())
        .expect("mount scene3d");

    let render_and_replay = |scene: &mut Scene,
                             factory: &mut SessionFactory,
                             session: &mut DeferredSession,
                             replayer: &mut DeferredReplayer,
                             sink: &mut ReplaySink,
                             replay: bool|
     -> bool {
        let _ = scene.step(0.016);
        {
            let mut renderer = session.make_screen_renderer(0);
            let _ = scene.draw(renderer.as_mut(), factory);
        }
        let frame = take_frame(session);
        if replay {
            replayer.replay_frame(&frame, sink);
        }
        frame.frame_commit_token.is_committed()
    };

    // 1. Unbacked replay failure on Frame 0: `decode_image` fails during replay so
    //    `WrapCanvasView` + `MakeBindGroup` skip as unresolved, dropping draws and
    //    leaving `frame_commit_token == false`.
    let img0: Rc<dyn RenderImage> = Rc::from(
        factory
            .decode_image(&make_1x1_png([10, 20, 30, 255]))
            .expect("decode deferred img0"),
    );
    assert!(img0.deferred_image_id().is_some());
    assert!(img0.deferred_image_generation().is_some());
    assert!(img0.has_immutable_content());
    scene
        .scene3d
        .register_image_asset_with_id(1, Some("tex".to_owned()), img0);
    fail_decode.set(true);
    let mut sess = session.clone();
    let f0_ok = render_and_replay(
        &mut scene,
        &mut factory,
        &mut sess,
        &mut replayer,
        &mut sink,
        true,
    );
    assert!(
        !f0_ok,
        "unbacked deferred user texture must fail commit token on replay"
    );
    assert_eq!(replay_draws.get(), 0);
    assert_eq!(bg1_allocs.get(), 0);

    // 2. Replace with backed `DeferredRenderImage` (`img1`): replays cleanly, wraps
    //    once, allocates 1 Group 1 BindGroup, commits `frame_commit_token == true`!
    fail_decode.set(false);
    let img1: Rc<dyn RenderImage> = Rc::from(
        factory
            .decode_image(&make_1x1_png([40, 50, 60, 255]))
            .expect("decode deferred img1"),
    );
    let img1_id = img1.deferred_image_id().expect("img1 deferred id");
    let img1_gen = img1.deferred_image_generation().expect("img1 deferred gen");
    scene
        .scene3d
        .register_image_asset_with_id(1, Some("tex".to_owned()), img1);
    let f1_ok = render_and_replay(
        &mut scene,
        &mut factory,
        &mut sess,
        &mut replayer,
        &mut sink,
        true,
    );
    assert!(f1_ok, "backed deferred image must commit cleanly");
    assert_eq!(wrap_rive_textures.borrow().len(), 1);
    assert_eq!(bg1_allocs.get(), 1);
    assert_eq!(replay_draws.get(), 1);
    let first_bg1_handle = *bound_bg1
        .borrow()
        .first()
        .expect("frame 1 draw must bind Group 1");
    let first_tex_token = *wrap_rive_textures
        .borrow()
        .first()
        .expect("first wrapped texture");

    // 3. Steady warm deferred frames: 0 warm wraps, 0 warm BindGroup allocs, draws bind the
    //    exact cached Group 1 handle every frame!
    for expected_draws in 2..=5usize {
        let ok = render_and_replay(
            &mut scene,
            &mut factory,
            &mut sess,
            &mut replayer,
            &mut sink,
            true,
        );
        assert!(ok, "warm deferred frame must commit cleanly");
        assert_eq!(
            wrap_rive_textures.borrow().len(),
            1,
            "warm deferred frames must not re-wrap cached immutable texture"
        );
        assert_eq!(
            bg1_allocs.get(),
            1,
            "warm deferred frames must allocate 0 Group 1 BindGroups after warmup"
        );
        assert_eq!(replay_draws.get(), expected_draws);
        assert_eq!(bound_bg1.borrow().len(), expected_draws);
        assert_eq!(
            bound_bg1.borrow().last().copied(),
            Some(first_bg1_handle),
            "warm deferred draw must bind the cached Group 1 handle"
        );
    }

    // 4. Replace image asset & drain destroys so `DeferredRenderImage` ID recycles
    //    with a bumped generation: `cached_bg1` invalidates cleanly and binds the
    //    new GPU texture without stale handles!
    scene.scene3d.unregister_image_asset(1, Some("tex"));
    let pending = sess.take_pending_destroys();
    replayer.replay_destroys(&pending.commands, &pending.ore_commands);
    let img2: Rc<dyn RenderImage> = Rc::from(
        factory
            .decode_image(&make_1x1_png([70, 80, 90, 255]))
            .expect("decode deferred img2"),
    );
    let img2_id = img2.deferred_image_id().expect("img2 deferred id");
    let img2_gen = img2.deferred_image_generation().expect("img2 deferred gen");
    assert_eq!(
        img2_id, img1_id,
        "draining destroys after unregistering image must release and recycle the deferred image slot"
    );
    assert!(
        img2_gen > img1_gen,
        "recycled deferred image slot must advance its generation ({img2_gen} > {img1_gen})"
    );
    scene
        .scene3d
        .register_image_asset_with_id(1, Some("tex".to_owned()), img2);
    let f_rep_ok = render_and_replay(
        &mut scene,
        &mut factory,
        &mut sess,
        &mut replayer,
        &mut sink,
        true,
    );
    assert!(f_rep_ok, "replacement deferred image must commit cleanly");
    assert_eq!(wrap_rive_textures.borrow().len(), 2);
    assert_eq!(bg1_allocs.get(), 2);
    assert_eq!(replay_draws.get(), 6);
    assert_eq!(bound_bg1.borrow().len(), 6);
    let second_bg1_handle = *bound_bg1
        .borrow()
        .last()
        .expect("replacement draw must bind Group 1");
    assert_ne!(
        second_bg1_handle, first_bg1_handle,
        "replacement deferred texture must bind a newly created Group 1 handle"
    );
    let second_tex_token = *wrap_rive_textures
        .borrow()
        .get(1)
        .expect("second wrapped texture");
    assert_ne!(
        first_tex_token, second_tex_token,
        "replacement texture must bind the new GPU texture backing"
    );
    // Warm hit after replacement -> 0 new allocs, binds `second_bg1_handle`!
    let f_rep_warm = render_and_replay(
        &mut scene,
        &mut factory,
        &mut sess,
        &mut replayer,
        &mut sink,
        true,
    );
    assert!(f_rep_warm);
    assert_eq!(wrap_rive_textures.borrow().len(), 2);
    assert_eq!(bg1_allocs.get(), 2);
    assert_eq!(replay_draws.get(), 7);
    assert_eq!(bound_bg1.borrow().len(), 7);
    assert_eq!(bound_bg1.borrow().last().copied(), Some(second_bg1_handle));

    // 5. Abandoned frame after decoding `img3`: decode & replay `img3` first so its
    //    pixels exist in `replayer.table.images`, then abandon the first Scene3D
    //    frame using `img3`. The following replayed frame MUST evict the uncommitted
    //    Group 1 entry and re-record `WrapCanvasView` + `MakeBindGroup` cleanly!
    let img3: Rc<dyn RenderImage> = Rc::from(
        factory
            .decode_image(&make_1x1_png([110, 120, 130, 255]))
            .expect("decode deferred img3"),
    );
    // Commit `DecodeImage(img3)` onto `replayer.table.images` before switching material.
    let commit_decode_frame = take_frame(&mut sess);
    replayer.replay_frame(&commit_decode_frame, &mut sink);
    scene
        .scene3d
        .register_image_asset_with_id(1, Some("tex".to_owned()), img3);
    let abandoned_ok = render_and_replay(
        &mut scene,
        &mut factory,
        &mut sess,
        &mut replayer,
        &mut sink,
        false, // abandon without replaying!
    );
    assert!(!abandoned_ok);
    assert_eq!(bg1_allocs.get(), 2);
    let recovered_ok = render_and_replay(
        &mut scene,
        &mut factory,
        &mut sess,
        &mut replayer,
        &mut sink,
        true,
    );
    assert!(
        recovered_ok,
        "frame after abandoned deferred frame must evict uncommitted bg1 and commit cleanly"
    );
    assert_eq!(wrap_rive_textures.borrow().len(), 3);
    assert_eq!(bg1_allocs.get(), 3);
    assert_eq!(replay_draws.get(), 8);
    assert_eq!(bound_bg1.borrow().len(), 8);
    let third_bg1_handle = *bound_bg1
        .borrow()
        .last()
        .expect("recovered draw must bind Group 1");
    assert_ne!(
        third_bg1_handle, second_bg1_handle,
        "recovered draw must bind the newly created Group 1 handle"
    );
    // Steady warm hit after recovery -> 0 new allocs, reuses `third_bg1_handle`!
    let recovered_warm = render_and_replay(
        &mut scene,
        &mut factory,
        &mut sess,
        &mut replayer,
        &mut sink,
        true,
    );
    assert!(recovered_warm);
    assert_eq!(wrap_rive_textures.borrow().len(), 3);
    assert_eq!(bg1_allocs.get(), 3);
    assert_eq!(replay_draws.get(), 9);
    assert_eq!(bound_bg1.borrow().len(), 9);
    assert_eq!(bound_bg1.borrow().last().copied(), Some(third_bg1_handle));
}

#[test]
fn scene3d_deferred_replay_multi_draw_dynamic_ubo_slab_zero_warm_allocs_and_distinct_offsets() {
    use nux_ore_metal::bind_group::validateSetBindGroup;
    use nux_ore_metal::bind_group_layout::validateBindGroupDesc;
    use nux_ore_metal::buffer::{Buffer, BufferApi, BufferUpdateError};
    use nux_ore_metal::context::{
        ActiveRenderPass, CanvasTextureInfo, Context, ContextApi, FrameDescriptor, ReplayCaps,
        ShaderTarget,
    };
    use nux_ore_metal::gpu_resource::{
        AnyResourceHandle, GPUResource, GpuResourcePayload, ResourceHandle,
    };
    use nux_ore_metal::ore_cmd::ore_deferred_resource::{
        DeferredBindGroup, DeferredBindGroupLayout, DeferredPipeline, DeferredSampler,
        DeferredShaderModule, DeferredTexture, DeferredTextureView,
    };
    use nux_ore_metal::render_pass::RenderPassApi;
    use nux_ore_metal::types::{
        BindGroupDesc, BindGroupLayoutDesc, BufferDesc, BufferUsage, Features, IndexFormat,
        PipelineDesc, RenderPassDesc, SamplerDesc, ShaderModuleDesc, TextureDesc, TextureFormat,
        TextureViewDesc, TextureViewDimension,
    };
    use nux_render_api::{
        ColorInt, DeferredCanvasHost, DeferredCanvasHostHandle, FillRule, ImageDecodeError,
        NullFactory, NullRenderer, OreContextHandle, PersistentFactoryContext, RawPath,
        RenderBuffer, RenderBufferFlags, RenderBufferType, RenderCanvas, RenderCanvasError,
        RenderCanvasFrame, RenderCanvasFrameMode, RenderCanvasHandle, RenderImage, RenderPaint,
        RenderPath, RenderShader, Renderer, SCENE3D_UBO_BYTE_SIZE, SCENE3D_UBO_RING_SLOTS,
    };
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::deferred_session::DeferredSession;
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;
    use std::any::Any;
    use std::cell::Cell;
    use std::collections::{HashMap, HashSet};
    use std::ffi::c_void;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[repr(C)]
    struct ReplayBackingBuffer {
        base: Buffer,
        id: u32,
        bytes: Rc<RefCell<Vec<u8>>>,
    }
    unsafe impl GpuResourcePayload for ReplayBackingBuffer {
        fn gpu_resource(&self) -> &GPUResource {
            self.base.gpu_resource()
        }
        fn gpu_resource_mut(&mut self) -> &mut GPUResource {
            self.base.gpu_resource_mut()
        }
    }
    impl BufferApi for ReplayBackingBuffer {
        fn size(&self) -> u32 {
            self.base.size()
        }
        fn usage(&self) -> BufferUsage {
            self.base.usage()
        }
        fn update(&self, data: &[u8], size: u32, offset: u32) -> Result<(), BufferUpdateError> {
            let end = offset
                .checked_add(size)
                .ok_or(BufferUpdateError::RangeOverflow)?;
            if end > self.base.size() {
                return Err(BufferUpdateError::RangeOutOfBounds);
            }
            let src = data
                .get(..size as usize)
                .ok_or(BufferUpdateError::SourceTooShort)?;
            let mut guard = self.bytes.borrow_mut();
            let dst = guard
                .get_mut(offset as usize..end as usize)
                .ok_or(BufferUpdateError::RangeOutOfBounds)?;
            dst.copy_from_slice(src);
            Ok(())
        }
    }

    #[derive(Clone)]
    struct Bg0SlabInfo {
        buf_id: u32,
        bytes: Rc<RefCell<Vec<u8>>>,
        base_offset: u32,
        bound_size: u32,
    }

    struct ReplayedDraw {
        buf_id: u32,
        dyn_offset: u32,
        ubo_bytes: Vec<u8>,
    }

    struct DummyActivePass;
    impl ActiveRenderPass for DummyActivePass {
        fn isFinished(&self) -> bool {
            false
        }
        fn finish(&self) {}
    }

    struct ValidatingReplayPass {
        bg0_map: Rc<RefCell<HashMap<usize, Bg0SlabInfo>>>,
        draws: Rc<RefCell<Vec<ReplayedDraw>>>,
        cur_bg0: Option<(Bg0SlabInfo, u32)>,
    }
    impl RenderPassApi for ValidatingReplayPass {
        fn asAny(&self) -> &dyn Any {
            self
        }
        fn asAnyMut(&mut self) -> &mut dyn Any {
            self
        }
        fn intoAny(self: Box<Self>) -> Box<dyn Any> {
            self
        }
        fn activeToken(&self) -> std::rc::Weak<dyn ActiveRenderPass> {
            std::rc::Weak::<DummyActivePass>::new()
        }
        fn setPipeline(&mut self, _: Option<&AnyResourceHandle>) {}
        fn setVertexBuffer(&mut self, _: u32, _: Option<&AnyResourceHandle>, _: u32) {}
        fn setIndexBuffer(&mut self, _: Option<&AnyResourceHandle>, _: IndexFormat, _: u32) {}
        fn setBindGroup(
            &mut self,
            group_index: u32,
            bg: Option<&AnyResourceHandle>,
            offsets: Option<&[u32]>,
            count: u32,
        ) {
            let bg = bg.expect("replayed bind group");
            let mut err = String::new();
            assert!(
                validateSetBindGroup(
                    group_index,
                    bg.bindGroupBase(),
                    offsets,
                    count,
                    256,
                    Some(&mut err),
                ),
                "replayed validateSetBindGroup failed: {err}"
            );
            if group_index == 0
                && let Some(info) = self.bg0_map.borrow().get(&bg.allocation_identity()).cloned()
            {
                assert_eq!(
                    count, 1,
                    "replayed Scene3D Group 0 must pass exactly 1 dynamic offset"
                );
                let off = *offsets
                    .and_then(|s| s.first())
                    .expect("replayed dynamic offsets");
                assert_eq!(
                    off.checked_rem(256),
                    Some(0),
                    "replayed dynamic offset must be 256B aligned"
                );
                self.cur_bg0 = Some((info, off));
            }
        }
        fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
        fn setStencilReference(&mut self, _: u32) {}
        fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {}
        fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
            let (info, off) = self.cur_bg0.as_ref().expect("replayed Group 0 bound");
            let start = info.base_offset.saturating_add(*off) as usize;
            let end = start.saturating_add(info.bound_size as usize);
            let guard = info.bytes.borrow();
            let ubo_bytes = guard
                .get(start..end)
                .expect("replayed UBO range in bounds")
                .to_vec();
            self.draws.borrow_mut().push(ReplayedDraw {
                buf_id: info.buf_id,
                dyn_offset: *off,
                ubo_bytes,
            });
        }
        fn finish(&mut self) {}
        fn validate(&self) {}
    }

    type ReplayBufferMap = Rc<RefCell<HashMap<u32, Rc<RefCell<Vec<u8>>>>>>;
    struct SlabReplaySpy {
        base: Context,
        next_id: u32,
        saw_dynamic_group0_layout: Rc<Cell<bool>>,
        slab_allocs: Rc<Cell<usize>>,
        bg0_allocs: Rc<Cell<usize>>,
        buffers_by_id: ReplayBufferMap,
        bg0_map: Rc<RefCell<HashMap<usize, Bg0SlabInfo>>>,
        draws: Rc<RefCell<Vec<ReplayedDraw>>>,
    }
    impl SlabReplaySpy {
        fn alloc(&mut self) -> u32 {
            let id = self.next_id;
            self.next_id = self.next_id.saturating_add(1);
            id
        }
    }
    #[allow(non_snake_case)]
    impl ContextApi for SlabReplaySpy {
        fn contextBase(&self) -> &Context {
            &self.base
        }
        fn isRecording(&self) -> bool {
            false
        }
        fn featuresKnown(&self) -> bool {
            true
        }
        fn features(&self) -> Features {
            self.base.features()
        }
        fn lastError(&self) -> String {
            self.base.lastError()
        }
        fn clearLastError(&self) {
            self.base.clearLastError();
        }
        fn setLastError(&self, m: &str) {
            self.base.setLastError(m);
        }
        fn makeBuffer(&mut self, desc: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
            let id = self.alloc();
            if desc.label == Some("nux.scene3d.ubo_slab") {
                self.slab_allocs.set(self.slab_allocs.get().saturating_add(1));
            }
            let mut data = vec![0u8; desc.size as usize];
            if let Some(src) = desc.data {
                let n = src.len().min(data.len());
                if let (Some(dst), Some(src_slice)) = (data.get_mut(..n), src.get(..n)) {
                    dst.copy_from_slice(src_slice);
                }
            }
            let bytes = Rc::new(RefCell::new(data));
            self.buffers_by_id
                .borrow_mut()
                .insert(id, Rc::clone(&bytes));
            Some(
                ResourceHandle::new_buffer(
                    None,
                    ReplayBackingBuffer {
                        base: nux_ore_metal::new_buffer_backend_base_without_manager(desc.size, desc.usage),
                        id,
                        bytes,
                    },
                )
                .erase(),
            )
        }
        fn makeTexture(&mut self, desc: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(
                ResourceHandle::new_texture(None, DeferredTexture::new(h, 1, None, None, desc))
                    .erase(),
            )
        }
        fn makeTextureViewImpl(&mut self, desc: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(
                ResourceHandle::new(
                    None,
                    DeferredTextureView::new(h, 1, None, None, desc.texture.cloned(), desc),
                )
                .erase(),
            )
        }
        fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            Some(ResourceHandle::new(None, DeferredSampler::new(h, 1, None, None)).erase())
        }
        fn makeShaderModule(&mut self, desc: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            let mut m = DeferredShaderModule::new(h, 1, None, None);
            if desc.bindingMapBytes.is_some() && desc.bindingMapSize > 0 {
                m.base.applyBindingMapFromDesc(desc);
            }
            Some(ResourceHandle::new(None, m).erase())
        }
        fn makeBindGroupLayout(
            &mut self,
            desc: &BindGroupLayoutDesc<'_>,
        ) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            let layout =
                ResourceHandle::new(None, DeferredBindGroupLayout::new(h, 1, None, None, desc))
                    .erase();
            if desc.groupIndex == 0
                && layout
                    .bindGroupLayoutBase()
                    .is_some_and(|b| b.hasDynamicOffset(0))
            {
                self.saw_dynamic_group0_layout.set(true);
            }
            Some(layout)
        }
        fn makePipeline(
            &mut self,
            desc: &PipelineDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<AnyResourceHandle> {
            let h = self.alloc();
            let p = DeferredPipeline::new(h, 1, None, None, desc)?;
            Some(ResourceHandle::new(None, p).erase())
        }
        fn makeBindGroup(&mut self, desc: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
            let mut err = String::new();
            assert!(
                validateBindGroupDesc(desc, Some(&mut err)),
                "replayed validateBindGroupDesc failed for {:?}: {err}",
                desc.label
            );
            let h = self.alloc();
            let bg = ResourceHandle::new(None, DeferredBindGroup::new(h, 1, None, None, desc))
                .erase();
            if desc.label == Some("nux.scene3d.bg0") {
                self.bg0_allocs.set(self.bg0_allocs.get().saturating_add(1));
                let ubo = desc.ubos.first().expect("bg0 UBO entry");
                assert_eq!(
                    ubo.size, SCENE3D_UBO_BYTE_SIZE as u32,
                    "replayed Scene3D Group 0 UBO entry must bind exact SCENE3D_UBO_BYTE_SIZE"
                );
                let backing = ubo
                    .buffer
                    .expect("bg0 UBO buffer")
                    .downcast_ref::<ReplayBackingBuffer>()
                    .expect("ReplayBackingBuffer");
                self.bg0_map.borrow_mut().insert(
                    bg.allocation_identity(),
                    Bg0SlabInfo {
                        buf_id: backing.id,
                        bytes: Rc::clone(&backing.bytes),
                        base_offset: ubo.offset,
                        bound_size: ubo.size,
                    },
                );
            }
            Some(bg)
        }
        fn beginRenderPass(
            &mut self,
            _: &RenderPassDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<Box<dyn RenderPassApi>> {
            Some(Box::new(ValidatingReplayPass {
                bg0_map: Rc::clone(&self.bg0_map),
                draws: Rc::clone(&self.draws),
                cur_bg0: None,
            }))
        }
        fn beginFrame(&mut self, _: &FrameDescriptor) {}
        fn endFrame(&mut self) {}
        fn waitForGPU(&mut self) {}
        unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
            let tex = self.makeTexture(&TextureDesc {
                width: 64,
                height: 64,
                depthOrArrayLayers: 1,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                numMipmaps: 1,
                sampleCount: 1,
                ..TextureDesc::default()
            })?;
            self.makeTextureViewImpl(&TextureViewDesc {
                texture: Some(&tex),
                dimension: TextureViewDimension::texture2D,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
                ..TextureViewDesc::default()
            })
        }
        unsafe fn wrapRiveTexture(
            &mut self,
            _: *mut c_void,
            w: u32,
            h: u32,
        ) -> Option<AnyResourceHandle> {
            let tex = self.makeTexture(&TextureDesc {
                width: w.max(1),
                height: h.max(1),
                depthOrArrayLayers: 1,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                numMipmaps: 1,
                sampleCount: 1,
                ..TextureDesc::default()
            })?;
            self.makeTextureViewImpl(&TextureViewDesc {
                texture: Some(&tex),
                dimension: TextureViewDimension::texture2D,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
                ..TextureViewDesc::default()
            })
        }
        fn shaderTarget(&self) -> ShaderTarget {
            ShaderTarget::wgsl
        }
    }

    struct DummyCanvas(u32, u32, Rc<dyn RenderImage>);
    impl RenderCanvas for DummyCanvas {
        fn width(&self) -> u32 {
            self.0
        }
        fn height(&self) -> u32 {
            self.1
        }
        fn is_backed(&self) -> bool {
            true
        }
        fn render_image(&self) -> Rc<dyn RenderImage> {
            Rc::clone(&self.2)
        }
        fn ore_texture_info(&self) -> Option<CanvasTextureInfo> {
            Some(CanvasTextureInfo {
                canvas: std::ptr::dangling_mut::<c_void>(),
                texture: 2usize as *mut c_void,
                width: self.0,
                height: self.1,
                owner: None,
            })
        }
        fn begin_frame_with_mode(
            &mut self,
            _: ColorInt,
            _: RenderCanvasFrameMode,
        ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
            Err(RenderCanvasError::unsupported())
        }
    }

    struct SessionCanvasHost {
        session: DeferredSession,
    }
    impl DeferredCanvasHost for SessionCanvasHost {
        fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Some(Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img)))))
        }
        fn content_canvas_image(
            &mut self,
            canvas: &RenderCanvasHandle,
        ) -> Option<Rc<dyn RenderImage>> {
            self.session.content_canvas_image(canvas)
        }
        fn begin_canvas_content(
            &mut self,
            canvas: RenderCanvasHandle,
            clear_color: ColorInt,
        ) -> Option<Box<dyn Renderer>> {
            self.session.begin_canvas_content(canvas, clear_color)
        }
        fn end_canvas_content(&mut self, canvas: &RenderCanvasHandle) {
            self.session.end_canvas_content(canvas);
        }
        fn supports_interleaved_ore(&self) -> bool {
            self.session.supports_interleaved_ore()
        }
        fn is_recording_canvas_content(&self) -> Option<bool> {
            self.session.is_recording_canvas_content()
        }
        fn deferred_frame_commit_token(
            &self,
        ) -> Option<Arc<nux_render_api::DeferredFrameCommitToken>> {
            self.session.deferred_frame_commit_token()
        }
        fn resume_canvas_content(
            &mut self,
            canvas: RenderCanvasHandle,
        ) -> Option<Box<dyn Renderer>> {
            self.session.resume_canvas_content(canvas)
        }
        fn flush_interleaved_ore(&mut self) {
            self.session.flush_interleaved_ore();
        }
        fn begin_independent_ore(&self) -> Option<u32> {
            self.session.begin_independent_ore()
        }
        fn hoist_independent_ore(
            &mut self,
            output_canvas: &RenderCanvasHandle,
            ore_begin: Option<u32>,
        ) {
            self.session.hoist_independent_ore(output_canvas, ore_begin);
        }
    }

    struct SessionFactory {
        session: DeferredSession,
        host: DeferredCanvasHostHandle,
    }
    impl Factory for SessionFactory {
        fn ore(&mut self) -> Option<OreContextHandle> {
            self.session.ore()
        }
        fn gpu_canvas_shader_profile(&self) -> nux_render_api::GpuCanvasShaderProfile {
            self.session.gpu_canvas_shader_profile()
        }
        fn make_render_canvas(
            &mut self,
            width: u32,
            height: u32,
        ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Ok(Box::new(DummyCanvas(width, height, img)))
        }
        fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
            Some(Rc::clone(&self.host))
        }
        fn make_render_buffer(
            &mut self,
            t: RenderBufferType,
            f: RenderBufferFlags,
            s: usize,
        ) -> Box<dyn RenderBuffer> {
            self.session.make_render_buffer(t, f, s)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            c: &[ColorInt],
            s: &[f32],
        ) -> Box<dyn RenderShader> {
            self.session.make_linear_gradient(sx, sy, ex, ey, c, s)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            r: f32,
            c: &[ColorInt],
            s: &[f32],
        ) -> Box<dyn RenderShader> {
            self.session.make_radial_gradient(cx, cy, r, c, s)
        }
        fn make_render_path(&mut self, p: RawPath, f: FillRule) -> Box<dyn RenderPath> {
            self.session.make_render_path(p, f)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.session.make_empty_render_path()
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.session.make_render_paint()
        }
        fn decode_image(&mut self, bytes: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.session.decode_image(bytes)
        }
    }

    struct ReplaySink {
        factory: PersistentFactory<NullFactory>,
        ore: OreContextHandle,
    }
    impl DeferredFrameSink for ReplaySink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory
                .persistent_context()
                .expect("replay factory context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            Some(Rc::clone(&self.ore))
        }
        fn begin_screen_frame(&mut self, _: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
        }
    }

    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: true,
        shaderTarget: ShaderTarget::wgsl,
        canvasTargetFormat: TextureFormat::rgba8unorm,
    };
    let mut session = DeferredSession::with_caps(caps);
    let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(SessionCanvasHost {
        session: session.clone(),
    }));
    let mut factory = SessionFactory {
        session: session.clone(),
        host,
    };

    let saw_dynamic_group0_layout = Rc::new(Cell::new(false));
    let slab_allocs = Rc::new(Cell::new(0usize));
    let bg0_allocs = Rc::new(Cell::new(0usize));
    let buffers_by_id = Rc::new(RefCell::new(HashMap::new()));
    let bg0_map = Rc::new(RefCell::new(HashMap::new()));
    let draws = Rc::new(RefCell::new(Vec::new()));
    let replay_ore: OreContextHandle = Rc::new(RefCell::new(SlabReplaySpy {
        base: nux_ore_metal::new_context_backend_base(Features::default(), None),
        next_id: 1,
        saw_dynamic_group0_layout: Rc::clone(&saw_dynamic_group0_layout),
        slab_allocs: Rc::clone(&slab_allocs),
        bg0_allocs: Rc::clone(&bg0_allocs),
        buffers_by_id: Rc::clone(&buffers_by_id),
        bg0_map: Rc::clone(&bg0_map),
        draws: Rc::clone(&draws),
    }));
    let mut sink = ReplaySink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: replay_ore,
    };
    let mut replayer = DeferredReplayer::default();

    const ENTITY_COUNT: usize = 220;
    let mut scene = Scene::with_size(256.0, 256.0);
    let s3d_script = format!(
        r#"
        return function(scene)
            local box = Mesh3D.box(0.2, 0.2, 0.2)
            local ents = {{}}
            for i = 1, {ENTITY_COUNT} do
                local e = scene:spawn(box)
                e:setPosition((i % 20) * 0.4 - 4.0, math.floor(i / 20) * 0.4 - 2.0, -5.0 - i * 0.01)
                e:setTint((i % 17) / 16.0, ((i * 7) % 19) / 18.0, ((i * 13) % 23) / 22.0, 1.0)
                ents[i] = e
            end
            local t = 0.0
            return {{
                advance = function(self, dt)
                    t = t + dt
                    for i = 1, {ENTITY_COUNT} do
                        ents[i]:setEuler(0.0, t + i * 0.03, 0.0)
                    end
                    return true
                end,
            }}
        end
    "#
    );
    scene.register_script_bytecode(30, "s3d_220_draws.luau", compile_luau(&s3d_script));

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
        .set_number(
            ObjectRef::Id(2),
            css_keys::WIDTH_KIND.saturating_add(1),
            256.0,
        )
        .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
        .set_number(
            ObjectRef::Id(2),
            css_keys::HEIGHT_KIND.saturating_add(1),
            256.0,
        )
        .create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 30);
    scene
        .apply_command_buffer(&b.finish())
        .expect("mount 220-draw scene3d");

    let mut prev_snapshots: Vec<(u32, Vec<u8>)> = Vec::new();
    for frame in 0..10usize {
        draws.borrow_mut().clear();
        let slabs_before = slab_allocs.get();
        let bg0_before = bg0_allocs.get();

        let _ = scene.step(0.016);
        {
            let mut renderer = session.make_screen_renderer(0);
            let _ = scene.draw(renderer.as_mut(), &mut factory);
        }
        let out_frame = take_frame(&mut session);
        replayer.replay_frame(&out_frame, &mut sink);
        assert!(
            out_frame.frame_commit_token.is_committed(),
            "frame {frame} must commit cleanly"
        );

        let frame_draws = draws.borrow();
        assert_eq!(
            frame_draws.len(),
            ENTITY_COUNT,
            "frame {frame} must replay all {ENTITY_COUNT} draws"
        );
        let distinct_offsets: HashSet<u32> = frame_draws.iter().map(|d| d.dyn_offset).collect();
        assert_eq!(
            distinct_offsets.len(),
            ENTITY_COUNT,
            "every draw must receive a distinct 256B-aligned dynamic offset"
        );
        let distinct_payloads: HashSet<&[u8]> =
            frame_draws.iter().map(|d| d.ubo_bytes.as_slice()).collect();
        assert_eq!(
            distinct_payloads.len(),
            ENTITY_COUNT,
            "every replayed draw must read its own distinct per-draw uniform payload"
        );

        if frame >= SCENE3D_UBO_RING_SLOTS {
            assert_eq!(
                slab_allocs.get(),
                slabs_before,
                "frame {frame} must perform 0 warm UBO slab allocations after ring warmup"
            );
            assert_eq!(
                bg0_allocs.get(),
                bg0_before,
                "frame {frame} must perform 0 warm Group 0 BindGroup allocations after ring warmup"
            );
        }

        let cur_buf_id = frame_draws
            .first()
            .expect("at least one replayed draw")
            .buf_id;
        assert!(
            frame_draws.iter().all(|d| d.buf_id == cur_buf_id),
            "all 220 draws (~169 KiB) must pack into a single <=1 MiB UBO slab chunk"
        );
        for &(prev_buf_id, ref prev_bytes) in prev_snapshots
            .iter()
            .rev()
            .take(SCENE3D_UBO_RING_SLOTS.saturating_sub(1))
        {
            assert_ne!(
                cur_buf_id, prev_buf_id,
                "frame {frame} must use a different replayed slab buffer than prior in-flight frames"
            );
            let live = buffers_by_id
                .borrow()
                .get(&prev_buf_id)
                .cloned()
                .expect("prior replayed slab buffer");
            assert_eq!(
                live.borrow().as_slice(),
                prev_bytes.as_slice(),
                "frame {frame} must not clobber in-flight frame's replayed UBO slab bytes"
            );
        }
        let cur_snap = buffers_by_id
            .borrow()
            .get(&cur_buf_id)
            .cloned()
            .expect("current replayed slab buffer")
            .borrow()
            .clone();
        prev_snapshots.push((cur_buf_id, cur_snap));
    }

    assert!(
        saw_dynamic_group0_layout.get(),
        "DeferredReplayer must replay Group 0 BindGroupLayout with hasDynamicOffset = true"
    );
    assert_eq!(
        slab_allocs.get(),
        SCENE3D_UBO_RING_SLOTS,
        "220 draws across 10 deferred frames must allocate exactly {SCENE3D_UBO_RING_SLOTS} UBO slabs total"
    );
    assert_eq!(
        bg0_allocs.get(),
        SCENE3D_UBO_RING_SLOTS,
        "220 draws across 10 deferred frames must allocate exactly {SCENE3D_UBO_RING_SLOTS} Group 0 BindGroups total"
    );

    // Phase 2: Abandoning a deferred frame during ring warmup (e.g. skipping replay of
    // Frame 1 so its `MakeBuffer` and `MakeBindGroup` commands never reach the GPU) MUST
    // evict those uncommitted slab chunks & BindGroups and rebuild them cleanly when the
    // ring wraps back to that slot (Frame 4+), with ZERO dropped passes!
    let mut session2 = DeferredSession::with_caps(caps);
    let host2: DeferredCanvasHostHandle = Rc::new(RefCell::new(SessionCanvasHost {
        session: session2.clone(),
    }));
    let mut factory2 = SessionFactory {
        session: session2.clone(),
        host: host2,
    };
    let saw_dyn2 = Rc::new(Cell::new(false));
    let slab_allocs2 = Rc::new(Cell::new(0usize));
    let bg0_allocs2 = Rc::new(Cell::new(0usize));
    let buffers_by_id2 = Rc::new(RefCell::new(HashMap::new()));
    let bg0_map2 = Rc::new(RefCell::new(HashMap::new()));
    let draws2 = Rc::new(RefCell::new(Vec::new()));
    let replay_ore2: OreContextHandle = Rc::new(RefCell::new(SlabReplaySpy {
        base: nux_ore_metal::new_context_backend_base(Features::default(), None),
        next_id: 1,
        saw_dynamic_group0_layout: Rc::clone(&saw_dyn2),
        slab_allocs: Rc::clone(&slab_allocs2),
        bg0_allocs: Rc::clone(&bg0_allocs2),
        buffers_by_id: Rc::clone(&buffers_by_id2),
        bg0_map: Rc::clone(&bg0_map2),
        draws: Rc::clone(&draws2),
    }));
    let mut sink2 = ReplaySink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: replay_ore2,
    };
    let mut replayer2 = DeferredReplayer::default();

    let mut scene2 = Scene::with_size(256.0, 256.0);
    scene2.register_script_bytecode(30, "s3d_220_draws.luau", compile_luau(&s3d_script));
    let mut b2 = NxcbBuilder::new();
    b2.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), css_keys::WIDTH_KIND, 1)
        .set_number(
            ObjectRef::Id(2),
            css_keys::WIDTH_KIND.saturating_add(1),
            256.0,
        )
        .set_unsigned(ObjectRef::Id(2), css_keys::HEIGHT_KIND, 1)
        .set_number(
            ObjectRef::Id(2),
            css_keys::HEIGHT_KIND.saturating_add(1),
            256.0,
        )
        .create(3, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_SCRIPT_ASSET_ID, 30);
    scene2
        .apply_command_buffer(&b2.finish())
        .expect("mount phase 2 220-draw scene3d");

    for frame in 0..8usize {
        draws2.borrow_mut().clear();
        let slabs_before = slab_allocs2.get();
        let bg0_before = bg0_allocs2.get();

        let _ = scene2.step(0.016);
        {
            let mut renderer = session2.make_screen_renderer(0);
            let _ = scene2.draw(renderer.as_mut(), &mut factory2);
        }
        if frame == 1 {
            // Second draw inside abandoned Frame 1 detaches the in-flight Scene3D
            // color target (emitting a fresh WrapCanvasView that never replays).
            // Frame 2 MUST detect the uncommitted view token and re-wrap it so
            // replay does not drop the render pass or fail to commit!
            let _ = scene2.step(0.016);
            {
                let mut renderer = session2.make_screen_renderer(0);
                let _ = scene2.draw(renderer.as_mut(), &mut factory2);
            }
        }
        let out_frame = take_frame(&mut session2);
        if frame == 1 {
            // Abandon Frame 1 during ring warmup: never replay it (commit token stays `false`).
            assert!(
                !out_frame.frame_commit_token.is_committed(),
                "abandoned frame 1 commit token must remain false"
            );
            continue;
        }
        replayer2.replay_frame(&out_frame, &mut sink2);
        assert!(
            out_frame.frame_commit_token.is_committed(),
            "replayed frame {frame} must commit cleanly"
        );
        let frame_draws = draws2.borrow();
        assert_eq!(
            frame_draws.len(),
            ENTITY_COUNT,
            "frame {frame} after abandoned frame 1 must replay all {ENTITY_COUNT} draws without dropping the pass"
        );
        // Once all 3 ring slots have committed (Frame 0 -> slot 0, Frame 2 -> slot 2,
        // Frame 4 -> rebuilt slot 1), Frames 5+ must hit 0 warm slab/BG allocations!
        if frame >= 5 {
            assert_eq!(
                slab_allocs2.get(),
                slabs_before,
                "frame {frame} must perform 0 warm slab allocs once abandoned slot 1 has been rebuilt"
            );
            assert_eq!(
                bg0_allocs2.get(),
                bg0_before,
                "frame {frame} must perform 0 warm bg0 allocs once abandoned slot 1 has been rebuilt"
            );
        }
    }
    assert_eq!(
        slab_allocs2.get(),
        SCENE3D_UBO_RING_SLOTS,
        "replayed session after abandoned frame 1 must allocate exactly {SCENE3D_UBO_RING_SLOTS} committed slabs"
    );
}
