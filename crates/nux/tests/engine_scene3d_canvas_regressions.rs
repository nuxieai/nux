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
