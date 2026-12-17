#![cfg(feature = "scripting")]

use std::cell::RefCell;
use std::rc::Rc;

use nux::engine::layout::CursorStyle;
use nux::engine::nxcb::NxcbBuilder;
use nux::engine::player::{
    EngineDriver, EngineDriverRound, EngineFile, EnginePointerEvent, EngineStepInput, EngineWriter,
};
use nux::engine::scene::TYPE_LAYOUT_COMPONENT;
use nux::engine::scene3d::{
    PROP_SCENE3D_EVENT_PAYLOAD_KIND, ScriptEventPayload, TYPE_SCENE3D_EVENT_SLOT,
};
use nux::engine::script::{
    PROP_COMPONENT_NAME, PROP_SCRIPTED_DRAWABLE_ASSET_ID, TYPE_SCRIPTED_DRAWABLE,
};
use nux::{EngineScriptBackend, EngineScriptHost};
use nux_render_api::{Factory, PersistentFactory, RecordingFactory};

const LAYOUT_CSS_STYLE: u16 = 61000;
const WIDTH_KIND: u16 = 61021;
const HEIGHT_KIND: u16 = 61024;

fn compile_luau_envelope(source: &[u8]) -> Vec<u8> {
    let mut output_size = 0;
    let output = nux_luau_compiler::functions::luau_compile::luau_compile(
        source.as_ptr().cast(),
        source.len(),
        std::ptr::null_mut(),
        &mut output_size,
    );
    assert!(!output.is_null());
    // SAFETY: `luau_compile` returns a buffer of `output_size` bytes.
    let bytecode = unsafe { std::slice::from_raw_parts(output.cast::<u8>(), output_size) };
    let mut envelope = Vec::with_capacity(bytecode.len() + 1);
    envelope.push(0);
    envelope.extend_from_slice(bytecode);
    envelope
}

#[test]
fn engine_script_backend_2d_canvas_context_emit_cursor_size_and_pixel_ratio() {
    let script_bytes = compile_luau_envelope(
        br#"
return function(factory_ctx)
    local ctx = factory_ctx
    local fw, fh = factory_ctx:size()
    assert(math.floor(fw) == 200 and math.floor(fh) == 100, "factory must see initial solved size")
    assert(math.floor(factory_ctx:pixelRatio()) == 2, "factory must see initial pixelRatio")
    local lastW, lastH = fw, fh
    return {
        init = function(self, context)
            ctx = context
            local w, h = context:size()
            lastW, lastH = w, h
            context:emit("ready", tostring(math.floor(w)) .. "x" .. tostring(math.floor(h)) .. "@" .. tostring(context:pixelRatio()))
            return true
        end,
        resize = function(self, size)
            lastW, lastH = size.x, size.y
            if ctx ~= nil then
                local w, h = ctx:size()
                ctx:emit("ready", tostring(math.floor(w)) .. "x" .. tostring(math.floor(h)) .. "@" .. tostring(ctx:pixelRatio()))
            end
        end,
        pointerDown = function(self, ev)
            ev:hit()
            if ctx ~= nil then
                ctx:setCursor("grabbing")
                ctx:emit("scrub", ev.x / math.max(1, lastW))
            end
        end,
        pointerUp = function(self, ev)
            if ctx ~= nil then
                ctx:setCursor(nil)
                ctx:emit("commit", true)
            end
        end,
        draw = function(self, renderer)
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(lastW, lastH))
            local paint = Paint.with({ style = "stroke", thickness = 2, color = Color.rgb(124, 92, 255) })
            renderer:drawPath(p, paint)
        end,
    }
end
"#,
    );

    let factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));
    {
        let mut f = factory.borrow_mut();
        host.borrow_mut()
            .register_script("panel.luau", &script_bytes, f.as_mut())
            .expect("register script");
    }
    let mut file = EngineFile::new_empty(200.0, 100.0).expect("file");
    file.register_script("panel.luau", script_bytes);
    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");
    player.set_pixel_ratio(2.0);

    let mut b = NxcbBuilder::new();
    b.create(
        1,
        TYPE_LAYOUT_COMPONENT,
        Some(nux::engine::ObjectRef::Loaded(0)),
        None,
    );
    b.create(
        2,
        LAYOUT_CSS_STYLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    b.set_unsigned(nux::engine::ObjectRef::Id(2), WIDTH_KIND, 1);
    b.set_number(nux::engine::ObjectRef::Id(2), WIDTH_KIND + 1, 200.0);
    b.set_unsigned(nux::engine::ObjectRef::Id(2), HEIGHT_KIND, 1);
    b.set_number(nux::engine::ObjectRef::Id(2), HEIGHT_KIND + 1, 100.0);
    b.create(
        3,
        TYPE_SCRIPTED_DRAWABLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    b.set_asset(
        nux::engine::ObjectRef::Id(3),
        PROP_SCRIPTED_DRAWABLE_ASSET_ID,
        "panel.luau",
    );
    b.create(
        4,
        TYPE_SCENE3D_EVENT_SLOT,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(nux::engine::ObjectRef::Id(4), PROP_COMPONENT_NAME, "ready");
    b.set_unsigned(
        nux::engine::ObjectRef::Id(4),
        PROP_SCENE3D_EVENT_PAYLOAD_KIND,
        3,
    );
    b.create(
        5,
        TYPE_SCENE3D_EVENT_SLOT,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(nux::engine::ObjectRef::Id(5), PROP_COMPONENT_NAME, "scrub");
    b.set_unsigned(
        nux::engine::ObjectRef::Id(5),
        PROP_SCENE3D_EVENT_PAYLOAD_KIND,
        1,
    );
    b.create(
        6,
        TYPE_SCENE3D_EVENT_SLOT,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(nux::engine::ObjectRef::Id(6), PROP_COMPONENT_NAME, "commit");
    b.set_unsigned(
        nux::engine::ObjectRef::Id(6),
        PROP_SCENE3D_EVENT_PAYLOAD_KIND,
        2,
    );

    let batch = b.finish();
    struct OneShot(Option<Vec<u8>>);
    impl EngineDriver for OneShot {
        fn drive(
            &mut self,
            _round: EngineDriverRound<'_>,
            scene: &mut EngineWriter<'_>,
        ) -> std::result::Result<(), String> {
            if let Some(raw) = self.0.take() {
                scene
                    .apply_command_buffer(&raw)
                    .map_err(|e| format!("{e:?}"))?;
            }
            Ok(())
        }
    }
    player.set_driver(Some(Box::new(OneShot(Some(batch)))));

    let s0 = player.step(&EngineStepInput::default()).expect("step 0");
    assert!(
        s0.script_events.iter().any(|ev| {
            ev.name == "ready" && ev.payload == ScriptEventPayload::String("200x100@2".to_owned())
        }),
        "expected ready 200x100@2 from nux-scripting init: {:?}",
        s0.script_events
    );

    assert!(player.set_pixel_ratio(3.0));
    let s1 = player.step(&EngineStepInput::default()).expect("step dpr");
    assert!(
        s1.script_events.iter().any(|ev| {
            ev.name == "ready" && ev.payload == ScriptEventPayload::String("200x100@3".to_owned())
        }),
        "expected ready 200x100@3 after DPR change: {:?}",
        s1.script_events
    );

    let s_down = player
        .step(&EngineStepInput {
            pointer_events: vec![EnginePointerEvent::Down {
                x: 100.0,
                y: 50.0,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("down");
    assert_eq!(s_down.active_cursor, CursorStyle::Grabbing);
    assert!(s_down.script_events.iter().any(|ev| {
        ev.name == "scrub"
            && matches!(ev.payload, ScriptEventPayload::Number(v) if (v - 0.5).abs() < 1e-3)
    }));

    let s_up = player
        .step(&EngineStepInput {
            pointer_events: vec![EnginePointerEvent::Up {
                x: 100.0,
                y: 50.0,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("up");
    assert_eq!(s_up.active_cursor, CursorStyle::Default);
    assert!(
        s_up.script_events
            .iter()
            .any(|ev| ev.name == "commit" && ev.payload == ScriptEventPayload::Bool(true))
    );
}
