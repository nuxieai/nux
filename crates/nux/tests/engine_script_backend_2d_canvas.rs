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

#[test]
fn engine_script_backend_nested_component_canvas_preserves_dpr_and_no_refcell_panic() {
    let child_bytes = compile_luau_envelope(
        br#"
return function(ctx)
    assert(math.floor(ctx:pixelRatio()) == 2, "child canvas must inherit parent DPR 2")
    return {
        draw = function(self, renderer)
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(10, 10))
            renderer:drawPath(p, Paint.with({ style = "stroke", thickness = 1, color = Color.rgb(255, 255, 255) }))
        end,
    }
end
"#,
    );
    let outer_bytes = compile_luau_envelope(
        br#"
return function()
    local ctx = nil
    local inst = nil
    return {
        card = late(),
        init = function(self, context)
            ctx = context
            if self.card ~= nil then
                inst = self.card:instance()
            end
            context:emit("dpr", context:pixelRatio())
            return true
        end,
        pointerDown = function(self, ev)
            ev:hit()
            if ctx ~= nil then
                ctx:emit("dpr", ctx:pixelRatio())
            end
        end,
        draw = function(self, renderer)
            if inst ~= nil then
                inst:draw(renderer)
            end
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
            .register_script("child.luau", &child_bytes, f.as_mut())
            .expect("register child");
        host.borrow_mut()
            .register_script("outer.luau", &outer_bytes, f.as_mut())
            .expect("register outer");
    }

    let mut file = EngineFile::new_empty(200.0, 100.0).expect("file");
    file.register_script("child.luau", child_bytes);
    file.register_script("outer.luau", outer_bytes);

    let mut child_b = NxcbBuilder::new();
    child_b.create(
        1,
        TYPE_LAYOUT_COMPONENT,
        Some(nux::engine::ObjectRef::Loaded(0)),
        None,
    );
    child_b.create(
        2,
        LAYOUT_CSS_STYLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    child_b.set_unsigned(nux::engine::ObjectRef::Id(2), WIDTH_KIND, 1);
    child_b.set_number(nux::engine::ObjectRef::Id(2), WIDTH_KIND + 1, 80.0);
    child_b.set_unsigned(nux::engine::ObjectRef::Id(2), HEIGHT_KIND, 1);
    child_b.set_number(nux::engine::ObjectRef::Id(2), HEIGHT_KIND + 1, 40.0);
    child_b.create(
        3,
        TYPE_SCRIPTED_DRAWABLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    child_b.set_asset(
        nux::engine::ObjectRef::Id(3),
        PROP_SCRIPTED_DRAWABLE_ASSET_ID,
        "child.luau",
    );
    let card_idx = file
        .add_empty_artboard("Card", 80.0, 40.0)
        .expect("add card artboard");
    assert!(file.commit_artboard_batches(card_idx, vec![child_b.finish()]));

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
        "outer.luau",
    );
    b.create(
        4,
        nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(nux::engine::ObjectRef::Id(4), PROP_COMPONENT_NAME, "card");
    b.set_asset(
        nux::engine::ObjectRef::Id(4),
        nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
        "Card",
    );
    b.create(
        5,
        TYPE_SCENE3D_EVENT_SLOT,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(nux::engine::ObjectRef::Id(5), PROP_COMPONENT_NAME, "dpr");
    b.set_unsigned(
        nux::engine::ObjectRef::Id(5),
        PROP_SCENE3D_EVENT_PAYLOAD_KIND,
        1,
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
            ev.name == "dpr"
                && matches!(ev.payload, ScriptEventPayload::Number(v) if (v - 2.0).abs() < 1e-3)
        }),
        "outer init must succeed without RefCell panic and observe DPR 2: {:?}",
        s0.script_events
    );

    let s_down = player
        .step(&EngineStepInput {
            pointer_events: vec![EnginePointerEvent::Down {
                x: 20.0,
                y: 20.0,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("pointer down");
    assert!(
        s_down.script_events.iter().any(|ev| {
            ev.name == "dpr"
                && matches!(ev.payload, ScriptEventPayload::Number(v) if (v - 2.0).abs() < 1e-3)
        }),
        "outer pointerDown must remain responsive and observe DPR 2: {:?}",
        s_down.script_events
    );
}

#[test]
fn engine_script_backend_nested_component_instantiated_during_draw_does_not_reborrow_factory() {
    let child_bytes = compile_luau_envelope(
        br#"
return function(ctx)
    return {
        init = function(self, context)
            return true
        end,
        draw = function(self, renderer)
            local p = Path.new()
            p:moveTo(Vector.xy(0, 0))
            p:lineTo(Vector.xy(10, 10))
            renderer:drawPath(p, Paint.with({ style = "stroke", thickness = 1, color = Color.rgb(255, 255, 255) }))
        end,
    }
end
"#,
    );
    let outer_bytes = compile_luau_envelope(
        br#"
return function()
    local inst_plain = nil
    local inst_scripted = nil
    return {
        plain_card = late(),
        scripted_card = late(),
        draw = function(self, renderer)
            if inst_plain == nil and self.plain_card ~= nil then
                inst_plain = self.plain_card:instance()
            end
            if inst_scripted == nil and self.scripted_card ~= nil then
                inst_scripted = self.scripted_card:instance()
            end
            if inst_plain ~= nil then
                inst_plain:draw(renderer)
            end
            if inst_scripted ~= nil then
                inst_scripted:draw(renderer)
            end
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
            .register_script("child_draw.luau", &child_bytes, f.as_mut())
            .expect("register child");
        host.borrow_mut()
            .register_script("outer_draw.luau", &outer_bytes, f.as_mut())
            .expect("register outer");
    }

    let mut file = EngineFile::new_empty(200.0, 100.0).expect("file");
    file.register_script("child_draw.luau", child_bytes);
    file.register_script("outer_draw.luau", outer_bytes);

    let plain_idx = file
        .add_empty_artboard("PlainCard", 80.0, 40.0)
        .expect("add plain card");
    let mut plain_b = NxcbBuilder::new();
    plain_b.create(
        1,
        TYPE_LAYOUT_COMPONENT,
        Some(nux::engine::ObjectRef::Loaded(0)),
        None,
    );
    assert!(file.commit_artboard_batches(plain_idx, vec![plain_b.finish()]));

    let scripted_idx = file
        .add_empty_artboard("ScriptedCard", 80.0, 40.0)
        .expect("add scripted card");
    let mut scripted_b = NxcbBuilder::new();
    scripted_b.create(
        1,
        TYPE_LAYOUT_COMPONENT,
        Some(nux::engine::ObjectRef::Loaded(0)),
        None,
    );
    scripted_b.create(
        2,
        LAYOUT_CSS_STYLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    scripted_b.set_unsigned(nux::engine::ObjectRef::Id(2), WIDTH_KIND, 1);
    scripted_b.set_number(nux::engine::ObjectRef::Id(2), WIDTH_KIND + 1, 80.0);
    scripted_b.set_unsigned(nux::engine::ObjectRef::Id(2), HEIGHT_KIND, 1);
    scripted_b.set_number(nux::engine::ObjectRef::Id(2), HEIGHT_KIND + 1, 40.0);
    scripted_b.create(
        3,
        TYPE_SCRIPTED_DRAWABLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    scripted_b.set_asset(
        nux::engine::ObjectRef::Id(3),
        PROP_SCRIPTED_DRAWABLE_ASSET_ID,
        "child_draw.luau",
    );
    assert!(file.commit_artboard_batches(scripted_idx, vec![scripted_b.finish()]));

    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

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
        "outer_draw.luau",
    );
    b.create(
        4,
        nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(
        nux::engine::ObjectRef::Id(4),
        PROP_COMPONENT_NAME,
        "plain_card",
    );
    b.set_asset(
        nux::engine::ObjectRef::Id(4),
        nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
        "PlainCard",
    );
    b.create(
        5,
        nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(
        nux::engine::ObjectRef::Id(5),
        PROP_COMPONENT_NAME,
        "scripted_card",
    );
    b.set_asset(
        nux::engine::ObjectRef::Id(5),
        nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
        "ScriptedCard",
    );
    player
        .apply_command_buffer(&b.finish())
        .expect("mount outer");
    player.step(&EngineStepInput::default()).expect("step");

    // Hold a mutable borrow of `factory` across `player.draw`, matching
    // `EngineOccurrence::draw_with_renderer`, while `outer.draw` calls
    // `self.plain_card:instance()` and `self.scripted_card:instance()`.
    let mut recorder = RecordingFactory::new();
    let mut renderer = recorder.make_renderer();
    {
        let mut f = factory.borrow_mut();
        player.draw(&mut renderer, f.as_mut());
    }
    assert!(
        recorder.stream().contains("drawPath"),
        "nested scripted card instantiated during draw must render without factory RefCell panic: {}",
        recorder.stream()
    );
}

#[test]
fn settlement_input_change_settles_dirty_at_zero_dt_without_replaying_clean_settle() {
    let script_bytes = compile_luau_envelope(
        br#"
return function(context)
    local advances = 0
    return {
        progress = 0,
        pointerDown = function(self, ev)
            ev:hit()
            context:emit("activate", 0.5)
        end,
        advance = function(self, dt)
            advances = advances + 1
            if self.progress > 0 then
                context:emit("tick", advances * 100 + (dt == 0 and 0 or 1))
                return true
            end
            return false
        end,
        draw = function(self, renderer) end,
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
            .register_script("anim.luau", &script_bytes, f.as_mut())
            .expect("register anim");
    }
    let mut file = EngineFile::new_empty(100.0, 100.0).expect("file");
    file.register_script("anim.luau", script_bytes);
    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

    let mut init_b = NxcbBuilder::new();
    init_b.create(
        1,
        TYPE_LAYOUT_COMPONENT,
        Some(nux::engine::ObjectRef::Loaded(0)),
        None,
    );
    init_b.create(
        2,
        LAYOUT_CSS_STYLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    init_b.set_unsigned(nux::engine::ObjectRef::Id(2), WIDTH_KIND, 1);
    init_b.set_number(nux::engine::ObjectRef::Id(2), WIDTH_KIND + 1, 100.0);
    init_b.set_unsigned(nux::engine::ObjectRef::Id(2), HEIGHT_KIND, 1);
    init_b.set_number(nux::engine::ObjectRef::Id(2), HEIGHT_KIND + 1, 100.0);
    init_b.create(
        3,
        TYPE_SCRIPTED_DRAWABLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    init_b.set_asset(
        nux::engine::ObjectRef::Id(3),
        PROP_SCRIPTED_DRAWABLE_ASSET_ID,
        "anim.luau",
    );
    init_b.create(
        4,
        nux::engine::script::TYPE_SCRIPT_INPUT_NUMBER,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    init_b.set_text(
        nux::engine::ObjectRef::Id(4),
        PROP_COMPONENT_NAME,
        "progress",
    );
    init_b.set_number(
        nux::engine::ObjectRef::Id(4),
        nux::engine::script::PROP_CUSTOM_NUMBER_VALUE,
        0.0,
    );
    init_b.create(
        5,
        TYPE_SCENE3D_EVENT_SLOT,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    init_b.set_text(
        nux::engine::ObjectRef::Id(5),
        PROP_COMPONENT_NAME,
        "activate",
    );
    init_b.set_unsigned(
        nux::engine::ObjectRef::Id(5),
        PROP_SCENE3D_EVENT_PAYLOAD_KIND,
        1,
    );
    init_b.create(
        6,
        TYPE_SCENE3D_EVENT_SLOT,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    init_b.set_text(nux::engine::ObjectRef::Id(6), PROP_COMPONENT_NAME, "tick");
    init_b.set_unsigned(
        nux::engine::ObjectRef::Id(6),
        PROP_SCENE3D_EVENT_PAYLOAD_KIND,
        1,
    );
    let init_batch = init_b.finish();

    let mut update_b = NxcbBuilder::new();
    update_b.set_number(
        nux::engine::ObjectRef::Id(4),
        nux::engine::script::PROP_CUSTOM_NUMBER_VALUE,
        0.5,
    );
    let update_batch = update_b.finish();

    struct ActivateDriver {
        init: Option<Vec<u8>>,
        update: Vec<u8>,
    }
    impl EngineDriver for ActivateDriver {
        fn drive(
            &mut self,
            round: EngineDriverRound<'_>,
            scene: &mut EngineWriter<'_>,
        ) -> std::result::Result<(), String> {
            if let Some(raw) = self.init.take() {
                scene
                    .apply_command_buffer(&raw)
                    .map_err(|e| format!("{e:?}"))?;
                return Ok(());
            }
            if round.events.iter().any(|ev| {
                matches!(
                    ev,
                    nux::engine::player::EnginePlayerEvent::ScriptEvent(se) if se.name == "activate"
                )
            }) {
                scene
                    .apply_command_buffer(&self.update)
                    .map_err(|e| format!("{e:?}"))?;
            }
            Ok(())
        }
    }
    player.set_driver(Some(Box::new(ActivateDriver {
        init: Some(init_batch),
        update: update_batch,
    })));

    // Initial step installs script -> settle_dirty runs advance(0.0) once (advances=1),
    // sees progress == 0, returns false -> already settled idle on frame 0.
    let s0 = player.step(&EngineStepInput::default()).expect("step 0");
    assert!(
        !s0.owes_time,
        "newly instantiated idle script settles at dt=0 on frame 0"
    );
    assert!(!s0.script_events.iter().any(|ev| ev.name == "tick"));
    // Idle frame: progress == 0 -> advance(1/60) runs (advances=2), returns false -> stays idle.
    let s1 = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            ..EngineStepInput::default()
        })
        .expect("step 1");
    assert!(!s1.owes_time);

    // PointerDown emits `activate` -> primary advance(1/60) sees progress == 0 (advances=3),
    // then driver sets progress = 0.5 during settlement -> settle_dirty reconciles the mutated
    // canvas at dt=0.0 on the VERY SAME frame (advances=4, dt==0 -> payload 400) AND returns true
    // so the next frame is scheduled (`owes_time == true`).
    let s_down = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![EnginePointerEvent::Down {
                x: 50.0,
                y: 50.0,
                pointer_id: 1,
            }],
            ..EngineStepInput::default()
        })
        .expect("pointer down");
    assert!(
        s_down.owes_time,
        "settlement input mutation returning true must schedule next advance frame"
    );
    assert!(
        s_down
            .script_events
            .iter()
            .any(|ev| ev.name == "tick" && ev.payload == ScriptEventPayload::Number(400.0)),
        "dirty canvas must settle once at dt=0.0 during same-frame settlement: {:?}",
        s_down.script_events
    );

    // Clean settle-only step (no new mutations) must NOT replay advance(), while preserving owes_time!
    let s_settle = player.step_settle().expect("settle only");
    assert!(s_settle.owes_time);
    assert!(
        !s_settle.script_events.iter().any(|ev| ev.name == "tick"),
        "clean step_settle must not replay advance(): {:?}",
        s_settle.script_events
    );

    // Next real frame advances once with non-zero dt (advances=5, dt>0 -> payload 501)!
    let s_next = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            ..EngineStepInput::default()
        })
        .expect("next frame");
    assert!(s_next.owes_time);
    assert!(
        s_next
            .script_events
            .iter()
            .any(|ev| ev.name == "tick" && ev.payload == ScriptEventPayload::Number(501.0)),
        "expected next real frame advance(dt>0) payload 501: {:?}",
        s_next.script_events
    );
}

#[test]
fn pointer_modifiers_forward_shift_ctrl_alt_meta_into_luau_pointer_event() {
    use nux::engine::{POINTER_MOD_ALT, POINTER_MOD_CTRL, POINTER_MOD_META, POINTER_MOD_SHIFT};

    let script_bytes = compile_luau_envelope(
        br#"
return function(context)
    return {
        pointerDown = function(self, ev)
            ev:hit()
            local mask = ev.modifiers or 0
            local flags = (ev.shift and "S" or "")
                .. (ev.ctrl and "C" or "")
                .. (ev.alt and "A" or "")
                .. (ev.meta and "M" or "")
            context:emit("mods", flags .. ":" .. tostring(mask))
        end,
        pointerWheel = function(self, ev)
            ev:hit()
            local mask = ev.modifiers or 0
            local flags = (ev.shift and "S" or "")
                .. (ev.ctrl and "C" or "")
                .. (ev.alt and "A" or "")
                .. (ev.meta and "M" or "")
            context:emit("mods", "W:" .. flags .. ":" .. tostring(mask))
        end,
        draw = function(self, renderer) end,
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
            .register_script("mods.luau", &script_bytes, f.as_mut())
            .expect("register mods");
    }
    let mut file = EngineFile::new_empty(200.0, 120.0).expect("file");
    file.register_script("mods.luau", script_bytes);
    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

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
    b.set_number(nux::engine::ObjectRef::Id(2), HEIGHT_KIND + 1, 120.0);
    b.create(
        3,
        TYPE_SCRIPTED_DRAWABLE,
        Some(nux::engine::ObjectRef::Id(1)),
        None,
    );
    b.set_asset(
        nux::engine::ObjectRef::Id(3),
        PROP_SCRIPTED_DRAWABLE_ASSET_ID,
        "mods.luau",
    );
    b.create(
        4,
        TYPE_SCENE3D_EVENT_SLOT,
        Some(nux::engine::ObjectRef::Id(3)),
        None,
    );
    b.set_text(nux::engine::ObjectRef::Id(4), PROP_COMPONENT_NAME, "mods");
    b.set_unsigned(
        nux::engine::ObjectRef::Id(4),
        PROP_SCENE3D_EVENT_PAYLOAD_KIND,
        3,
    );
    let init_batch = b.finish();

    struct InitDriver(Option<Vec<u8>>);
    impl EngineDriver for InitDriver {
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
    player.set_driver(Some(Box::new(InitDriver(Some(init_batch)))));

    let _ = player
        .step(&EngineStepInput {
            dt: 0.0,
            ..EngineStepInput::default()
        })
        .expect("init");

    let combined = POINTER_MOD_SHIFT | POINTER_MOD_ALT | POINTER_MOD_META;
    let out = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![
                EnginePointerEvent::Modifiers(combined),
                EnginePointerEvent::Down {
                    x: 40.0,
                    y: 40.0,
                    pointer_id: 1,
                },
            ],
            ..EngineStepInput::default()
        })
        .expect("pointer down with modifiers");
    let emitted: Vec<String> = out
        .script_events
        .iter()
        .filter(|e| e.name == "mods")
        .filter_map(|e| match &e.payload {
            ScriptEventPayload::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(emitted, vec![format!("SAM:{combined}")]);

    let out_ctrl = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![
                EnginePointerEvent::Modifiers(POINTER_MOD_CTRL),
                EnginePointerEvent::Down {
                    x: 40.0,
                    y: 40.0,
                    pointer_id: 2,
                },
            ],
            ..EngineStepInput::default()
        })
        .expect("pointer down with ctrl");
    let emitted_ctrl: Vec<String> = out_ctrl
        .script_events
        .iter()
        .filter(|e| e.name == "mods")
        .filter_map(|e| match &e.payload {
            ScriptEventPayload::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(emitted_ctrl, vec![format!("C:{POINTER_MOD_CTRL}")]);

    let wheel_mods = POINTER_MOD_CTRL | POINTER_MOD_SHIFT;
    let out_wheel = player
        .step(&EngineStepInput {
            dt: 1.0 / 60.0,
            pointer_events: vec![
                EnginePointerEvent::Modifiers(wheel_mods),
                EnginePointerEvent::Wheel {
                    x: 40.0,
                    y: 40.0,
                    dx: 0.0,
                    dy: -12.0,
                },
            ],
            ..EngineStepInput::default()
        })
        .expect("wheel with modifiers");
    let emitted_wheel: Vec<String> = out_wheel
        .script_events
        .iter()
        .filter(|e| e.name == "mods")
        .filter_map(|e| match &e.payload {
            ScriptEventPayload::String(s) => Some(s.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(emitted_wheel, vec![format!("W:SC:{wheel_mods}")]);
}

#[test]
fn scene3d_script_registration_avoids_canvas_vm_boot_and_preserves_refusals() {
    use nux::engine::ObjectRef;
    use nux::engine::scene3d::{PROP_SCENE3D_SCRIPT_ASSET_ID, TYPE_SCENE3D};

    let pure_s3d = compile_luau_envelope(
        br#"
        return function(scene)
            local box = scene:spawn(Mesh3D.box(1, 1, 1))
            return {
                init = function(self)
                    box:setPosition(0, 1, 0)
                    scene:emit("pure_s3d_ok", 1)
                end,
            }
        end
        "#,
    );
    let module_scope_s3d = compile_luau_envelope(
        br#"
        local Q = Quat.fromAxisAngle(vector.create(0, 1, 0), 0.5)
        return function(scene)
            local _ = Q
            return {
                init = function(self)
                    scene:emit("module_s3d_ok", 2)
                end,
            }
        end
        "#,
    );
    let minimal_s3d = compile_luau_envelope(
        br#"
        return function(scene)
            return {
                init = function(self)
                    scene:emit("minimal_s3d_ok", 3)
                end,
            }
        end
        "#,
    );
    let throwing_s3d = compile_luau_envelope(br#"local _ = Quat; error("scene3d boom")"#);
    let throwing_canvas = compile_luau_envelope(br#"error("canvas boom")"#);
    let non_fn_module = compile_luau_envelope(br#"return 42"#);
    let bad_bytecode = vec![0u8, 0xff, 0xfe, 0xfd];
    let trunc_signed = vec![0x80u8, 0x01, 0x02];

    let factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));

    {
        let mut f = factory.borrow_mut();
        let mut h = host.borrow_mut();

        // Register all three Scene3D script styles — none should boot the `<canvas>` ScriptVm.
        h.register_script("pure.luau", &pure_s3d, f.as_mut())
            .expect("register pure Scene3D");
        h.register_script("mod_quat.luau", &module_scope_s3d, f.as_mut())
            .expect("register module-scope Quat Scene3D");
        h.register_script("minimal.luau", &minimal_s3d, f.as_mut())
            .expect("register minimal Scene3D");
        assert!(
            !h.has_canvas_vm(),
            "registering Scene3D scripts must not boot the <canvas> ScriptVm"
        );

        // Invalid bytecode and truncated signed envelopes must fail without booting
        // the `<canvas>` ScriptVm or clobbering existing registrations.
        assert!(
            h.register_script("bad.luau", &bad_bytecode, f.as_mut())
                .is_err()
        );
        assert!(
            h.register_script("trunc.luau", &trunc_signed, f.as_mut())
                .is_err()
        );
        assert!(
            !h.has_canvas_vm(),
            "invalid bytecode refusals must not boot the <canvas> ScriptVm"
        );
    }

    // Mount and run a `<scene3d>` node on an EnginePlayer backed by EngineScriptBackend;
    // `<canvas>` ScriptVm must remain unbooted end-to-end.
    let mut file = EngineFile::new_empty(200.0, 200.0).expect("empty file");
    let (sid, _) = file.register_script("pure.luau", pure_s3d);
    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");
    let mut b = NxcbBuilder::new();
    b.create(1, 409, Some(ObjectRef::Loaded(0)), None);
    b.create(2, TYPE_SCENE3D, Some(ObjectRef::Id(1)), None);
    b.set_unsigned(ObjectRef::Id(2), PROP_SCENE3D_SCRIPT_ASSET_ID, sid);
    player
        .apply_command_buffer(&b.finish())
        .expect("apply scene3d");
    let out = player
        .step(&EngineStepInput::default())
        .expect("step scene3d");
    assert!(
        out.script_events.iter().any(|e| e.name == "pure_s3d_ok"),
        "Scene3D script must execute cleanly"
    );
    assert!(
        !host.borrow().has_canvas_vm(),
        "running a Scene3D-only experience must never boot the <canvas> ScriptVm"
    );

    // Canvas factories that guard optional 3D globals (`if Quat ~= nil then ... end`)
    // must remain mountable on `<canvas>` (both pure factories and module-scope checks).
    let optional_3d_canvas = compile_luau_envelope(
        br#"
        return function(context)
            local mode = (Quat ~= nil) and "3d" or "2d"
            return {
                init = function(self)
                    context:emit("canvas_mode", mode)
                    return true
                end,
                draw = function(self, renderer) end,
            }
        end
        "#,
    );
    let module_optional_3d_canvas = compile_luau_envelope(
        br#"
        local has_3d = (Quat ~= nil)
        local p = Path.new()
        return function(context)
            local _ = p
            return {
                init = function(self)
                    context:emit("canvas_mod_mode", has_3d and "3d" or "2d")
                    return true
                end,
                draw = function(self, renderer) end,
            }
        end
        "#,
    );
    {
        let mut f = factory.borrow_mut();
        let mut h = host.borrow_mut();
        h.register_script("opt3d_canvas.luau", &optional_3d_canvas, f.as_mut())
            .expect("register pure canvas factory referencing optional Quat");
        assert!(
            !h.has_canvas_vm(),
            "pure canvas factory referencing Quat must stay lazy until a <canvas> mounts it"
        );
        h.register_script(
            "mod_opt3d_canvas.luau",
            &module_optional_3d_canvas,
            f.as_mut(),
        )
        .expect("register module-scope canvas script referencing optional Quat + Path");
        assert!(
            h.register_script("pure.luau", &throwing_s3d, f.as_mut())
                .is_err()
        );
        assert!(
            h.register_script("broken.luau", &throwing_canvas, f.as_mut())
                .is_err()
        );
        assert!(
            h.register_script("num.luau", &non_fn_module, f.as_mut())
                .is_err()
        );
    }

    // Mount both optional-3D canvas scripts on `<canvas>` nodes and confirm they run cleanly.
    let mut canvas_file = EngineFile::new_empty(200.0, 200.0).expect("canvas file");
    let (cid1, _) = canvas_file.register_script("opt3d_canvas.luau", optional_3d_canvas);
    let (cid2, _) = canvas_file.register_script("mod_opt3d_canvas.luau", module_optional_3d_canvas);
    let canvas_backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut canvas_player = canvas_file
        .instantiate_with_script_backend(0, Some(canvas_backend))
        .expect("instantiate canvas player");
    let mut cb = NxcbBuilder::new();
    cb.create(1, 409, Some(ObjectRef::Loaded(0)), None);
    cb.create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    cb.set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, cid1);
    cb.create(3, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(2)), None);
    cb.set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "canvas_mode");
    cb.set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 3);
    cb.create(4, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None);
    cb.set_unsigned(ObjectRef::Id(4), PROP_SCRIPTED_DRAWABLE_ASSET_ID, cid2);
    cb.create(5, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(4)), None);
    cb.set_text(ObjectRef::Id(5), PROP_COMPONENT_NAME, "canvas_mod_mode");
    cb.set_unsigned(ObjectRef::Id(5), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 3);
    canvas_player
        .apply_command_buffer(&cb.finish())
        .expect("apply canvas scripts");
    let canvas_out = canvas_player
        .step(&EngineStepInput::default())
        .expect("step canvas scripts");
    assert!(
        canvas_out.script_events.iter().any(|e| {
            e.name == "canvas_mode" && e.payload == ScriptEventPayload::String("2d".to_owned())
        }),
        "pure canvas factory referencing optional Quat must instantiate on <canvas>: {:?}",
        canvas_out.script_events
    );
    assert!(
        canvas_out.script_events.iter().any(|e| {
            e.name == "canvas_mod_mode" && e.payload == ScriptEventPayload::String("2d".to_owned())
        }),
        "module-scope canvas script referencing optional Quat + Path must instantiate on <canvas>: {:?}",
        canvas_out.script_events
    );

    // Non-persistent factories (e.g. bare CallbackFactory / RecordingFactory) must still
    // be refused immediately during deferred pure-factory registration without booting a VM.
    let mut bare_host = EngineScriptHost::new();
    let mut bare_factory = RecordingFactory::new();
    let pure_canvas = compile_luau_envelope(
        br#"return function(ctx) return { draw = function(self, r) end } end"#,
    );
    assert!(
        bare_host
            .register_script("bare.luau", &pure_canvas, &mut bare_factory)
            .is_err(),
        "deferred pure factory registration must reject factories without a PersistentFactory context"
    );
    assert!(
        !bare_host.has_canvas_vm(),
        "rejecting a non-persistent factory must not boot the <canvas> ScriptVm"
    );

    // Deferred pure-factory registration binds the host to factory A's persistent
    // render context; instantiating that script through a different persistent
    // factory B must fail without rebinding the host away from A.
    let factory_a: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let factory_b: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let mismatch_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    {
        let mut fa = factory_a.borrow_mut();
        mismatch_host
            .borrow_mut()
            .register_script("bound.luau", &pure_canvas, fa.as_mut())
            .expect("register with persistent factory A");
    }
    let mut backend_b = EngineScriptBackend::new(Rc::clone(&mismatch_host), Rc::clone(&factory_b));
    assert!(
        nux::engine::ExternalScriptBackend::instantiate(
            &mut backend_b,
            1,
            "bound.luau",
            &pure_canvas,
            nux::engine::ScriptProtocol::Drawable,
        )
        .is_err(),
        "deferred script registered with factory A must reject instantiation via factory B"
    );
    assert!(
        !mismatch_host.borrow().has_canvas_vm(),
        "rejected cross-context instantiation must not boot the <canvas> ScriptVm on factory B"
    );
    let mut backend_a = EngineScriptBackend::new(Rc::clone(&mismatch_host), Rc::clone(&factory_a));
    assert!(
        nux::engine::ExternalScriptBackend::instantiate(
            &mut backend_a,
            1,
            "bound.luau",
            &pure_canvas,
            nux::engine::ScriptProtocol::Drawable,
        )
        .is_ok(),
        "deferred script must still instantiate cleanly on its bound factory A"
    );

    // Module-scope side effects (e.g. `math.randomseed`) in a canvas module that only
    // checks `Quat` inside its returned factory must run in the shared `<canvas>` VM
    // rather than a disposable Scene3D probe VM.
    let seeded_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let seeded_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let seeder_script = compile_luau_envelope(
        br#"
        if Quat == nil then
            math.randomseed(42)
        end
        return function(ctx)
            local _has_quat = (Quat ~= nil)
            return { draw = function(self, r) end }
        end
        "#,
    );
    let expected_first_script = compile_luau_envelope(
        br#"
        local first = math.random(1, 1000000)
        math.randomseed(42)
        local expected = math.random(1, 1000000)
        assert(first == expected, "expected shared canvas VM math.randomseed(42) state")
        return function(ctx)
            return { draw = function(self, r) end }
        end
        "#,
    );
    {
        let mut f = seeded_factory.borrow_mut();
        let mut h = seeded_host.borrow_mut();
        h.register_script("seeder.luau", &seeder_script, f.as_mut())
            .expect("register seeder canvas script");
        assert!(
            h.has_canvas_vm(),
            "non-pure module whose main proto has no 3D globals must run in the shared canvas VM"
        );
        h.register_script("verify_seed.luau", &expected_first_script, f.as_mut())
            .expect("subsequent canvas registration must observe math.randomseed(42)");
    }

    // Replacing a live canvas script with a Scene3D-only module (`local q = Quat.identity()`)
    // must not enqueue it in `pending_scripts` or panic on a mutably-borrowed `factory`
    // if `EngineScriptBackend::instantiate` runs during a draw pass.
    let replace_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let replace_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let scene3d_only_module = compile_luau_envelope(
        br#"
        local q = Quat.identity()
        return function(scene)
            return { init = function(self) local _ = q end }
        end
        "#,
    );
    {
        let mut f = replace_factory.borrow_mut();
        let mut h = replace_host.borrow_mut();
        h.register_script("swap.luau", &pure_canvas, f.as_mut())
            .expect("register initial pure canvas script");
        h.register_script("swap.luau", &scene3d_only_module, f.as_mut())
            .expect("replace with Scene3D-only module");
    }
    let mut replace_backend =
        EngineScriptBackend::new(Rc::clone(&replace_host), Rc::clone(&replace_factory));
    // Hold an active mutable borrow on `replace_factory` (simulating `draw_with_renderer`)!
    let _active_draw_borrow = replace_factory.borrow_mut();
    assert!(
        nux::engine::ExternalScriptBackend::instantiate(
            &mut replace_backend,
            1,
            "swap.luau",
            &scene3d_only_module,
            nux::engine::ScriptProtocol::Drawable,
        )
        .is_err(),
        "Scene3D-only module must fail cleanly on <canvas> without panicking on borrowed factory"
    );
    drop(_active_draw_borrow);

    // Replacing the boxed factory inside the shared `Rc<RefCell<Box<dyn Factory>>>`
    // from persistent factory A to persistent factory B must reject already-compiled
    // instantiation and `init()` instead of bypassing verification via the cached context.
    let swap_factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let swap_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    let init_canvas = compile_luau_envelope(
        br#"
        return function(ctx)
            return {
                init = function(self, context) return true end,
                draw = function(self, r) end,
            }
        end
        "#,
    );
    {
        let mut f = swap_factory.borrow_mut();
        swap_host
            .borrow_mut()
            .register_script("ctx_swap.luau", &init_canvas, f.as_mut())
            .expect("register ctx_swap.luau");
    }
    let mut swap_backend =
        EngineScriptBackend::new(Rc::clone(&swap_host), Rc::clone(&swap_factory));
    // First instantiate under factory A so the program is already compiled.
    let mut inst_a = nux::engine::ExternalScriptBackend::instantiate(
        &mut swap_backend,
        2,
        "ctx_swap.luau",
        &init_canvas,
        nux::engine::ScriptProtocol::Drawable,
    )
    .expect("instantiate under factory A");
    // Swap the shared cell's boxed factory to a distinct persistent factory B.
    *swap_factory.borrow_mut() = Box::new(PersistentFactory::new(RecordingFactory::new()));
    assert!(
        nux::engine::ExternalScriptBackend::instantiate(
            &mut swap_backend,
            2,
            "ctx_swap.luau",
            &init_canvas,
            nux::engine::ScriptProtocol::Drawable,
        )
        .is_err(),
        "already-compiled instantiation must reject a swapped persistent factory B"
    );
    assert!(
        inst_a.init().is_err(),
        "init() must reject a swapped persistent factory B"
    );

    // Even when the swapped factory B is mutably borrowed outside draw, instantiation
    // must fail closed rather than reusing factory A's stale cached context.
    let mut deferred_backend =
        EngineScriptBackend::new(Rc::clone(&swap_host), Rc::clone(&swap_factory));
    {
        let _borrowed_b = swap_factory.borrow_mut();
        assert!(
            nux::engine::ExternalScriptBackend::instantiate(
                &mut deferred_backend,
                2,
                "ctx_swap.luau",
                &init_canvas,
                nux::engine::ScriptProtocol::Drawable,
            )
            .is_err(),
            "mutably borrowed swapped factory B outside draw must reject instantiation"
        );
    }
}

#[test]
fn external_canvas_script_backend_haptics_and_constant_parity() {
    use nux::engine::{EngineHapticCommandKind, ObjectRef};

    // Guard parity between nux-engine and nux-scripting haptic constants/presets.
    assert_eq!(
        nux::engine::HAPTIC_PRESET_NAMES,
        nux_scripting::SCRIPT_HAPTIC_PRESET_NAMES
    );
    assert_eq!(
        nux::engine::MAX_SCRIPT_HAPTIC_PULSES_PER_CALL,
        nux_scripting::MAX_SCRIPT_HAPTIC_PULSES_PER_CALL
    );
    assert_eq!(
        nux::engine::MAX_SCRIPT_HAPTIC_AT_MS,
        nux_scripting::MAX_SCRIPT_HAPTIC_AT_MS
    );
    assert_eq!(
        nux::engine::MIN_HAPTIC_DURATION_MS,
        nux_scripting::MIN_SCRIPT_HAPTIC_DURATION_MS
    );
    assert_eq!(
        nux::engine::MAX_HAPTIC_DURATION_MS,
        nux_scripting::MAX_SCRIPT_HAPTIC_DURATION_MS
    );

    let bytecode = compile_luau_envelope(
        br#"
        return function()
            return {
                step = 0,
                ctx = nil,
                init = function(self, context)
                    self.ctx = context
                    context:haptic("heavy", 0.9)
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    self.step += 1
                    if self.step == 1 then
                        -- Replace active play with stop + multi-pulse pattern via EngineScriptInstanceAdapter
                        self.ctx:stopHaptics()
                        self.ctx:haptic({
                            { at = 15, duration = 60, intensity = 0.7 },
                            { at = 120, duration = 40, intensity = 0.5 },
                        })
                    elseif self.step == 2 then
                        -- Runtime error after queuing a haptic must discard new play and emit Stop
                        self.ctx:haptic("buzz")
                        error("boom")
                    end
                    return true
                end,
                draw = function(self, renderer)
                    -- Draw-time haptic must be discarded
                    if self.ctx ~= nil then
                        self.ctx:haptic("error")
                    end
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
            .register_script("ext_haptic.luau", &bytecode, f.as_mut())
            .expect("register external haptic canvas script");
    }

    let mut file = EngineFile::new_empty(200.0, 200.0).expect("file");
    let (asset_id, _) = file.register_script("ext_haptic.luau", bytecode);
    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate player");

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, asset_id);
    player.apply_command_buffer(&b.finish()).expect("mount");

    let r0 = player.step(&EngineStepInput::default()).expect("step 0");
    assert_eq!(r0.haptic_commands.len(), 1, "{:?}", r0.haptic_commands);
    let owner_id = match &r0.haptic_commands[0].kind {
        EngineHapticCommandKind::Preset {
            owner_id,
            preset,
            intensity,
        } => {
            assert_eq!(*preset, "heavy");
            assert!((*intensity - 0.9).abs() < 1e-6);
            *owner_id
        }
        other => panic!("expected Preset on step 0, got {other:?}"),
    };

    // Draw frame -> draw-time `context:haptic("error")` must be discarded!
    let mut draw_factory = RecordingFactory::new();
    let mut draw_renderer = draw_factory.make_renderer();
    let _ = player.draw(&mut draw_renderer, &mut draw_factory);

    // Step 1 (dt = 0.010s, heavy preset is 35ms so still active): Stop + 2-pulse pattern!
    let r1 = player
        .step(&EngineStepInput {
            dt: 0.010,
            ..EngineStepInput::default()
        })
        .expect("step 1");
    assert_eq!(r1.haptic_commands.len(), 2, "{:?}", r1.haptic_commands);
    assert_eq!(
        r1.haptic_commands[0].kind,
        EngineHapticCommandKind::Stop { owner_id }
    );
    match &r1.haptic_commands[1].kind {
        EngineHapticCommandKind::Pulses {
            owner_id: pid,
            pulses,
        } => {
            assert_eq!(*pid, owner_id);
            assert_eq!(pulses.len(), 2);
            assert_eq!(pulses[0].delay_ms, 15);
            assert_eq!(pulses[0].duration_ms, 60);
            assert_eq!(pulses[1].delay_ms, 45);
            assert_eq!(pulses[1].duration_ms, 40);
        }
        other => panic!("expected Pulses on step 1, got {other:?}"),
    }

    // Step 2 (dt = 0.016s): advance errors after queuing "buzz" -> discards "buzz" and emits Stop!
    let r2 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 2");
    assert_eq!(r2.haptic_commands.len(), 1, "{:?}", r2.haptic_commands);
    assert_eq!(
        r2.haptic_commands[0].kind,
        EngineHapticCommandKind::Stop { owner_id }
    );
}

#[test]
fn nested_input_component_canvas_forwards_haptics_and_cancels_on_lifecycle() {
    use nux::engine::{EngineHapticCommandKind, ObjectRef};

    let child_bytes = compile_luau_envelope(
        br#"
        return function()
            return {
                ctx = nil,
                ticks = 0,
                init = function(self, context)
                    self.ctx = context
                    context:haptic("light", 0.6)
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    self.ticks += 1
                    if self.ticks == 1 then
                        -- Long 2000ms pattern forwarded to enclosing player
                        self.ctx:haptic({ at = 0, duration = 2000, intensity = 0.75 })
                    elseif self.ticks == 2 then
                        -- Preempt active 2000ms pattern with 1500ms pattern (no explicit stopHaptics)
                        self.ctx:haptic({ at = 0, duration = 1500, intensity = 0.5 })
                    end
                    return true
                end,
                draw = function(self, renderer) end,
            }
        end
        "#,
    );
    let outer_bytes = compile_luau_envelope(
        br#"
        return function()
            local inst = nil
            return {
                card = late(),
                ctx = nil,
                init = function(self, context)
                    self.ctx = context
                    context:haptic({ at = 0, duration = 2000, intensity = 0.9 })
                    if self.card ~= nil then
                        inst = self.card:instance()
                    end
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    if inst ~= nil then
                        inst:advance(dt)
                    end
                    return true
                end,
                draw = function(self, renderer)
                    if inst ~= nil then
                        inst:draw(renderer)
                    end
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
            .register_script("child_h.luau", &child_bytes, f.as_mut())
            .expect("register child");
        host.borrow_mut()
            .register_script("outer_h.luau", &outer_bytes, f.as_mut())
            .expect("register outer");
    }

    let mut file = EngineFile::new_empty(200.0, 100.0).expect("file");
    file.register_script("child_h.luau", child_bytes);
    file.register_script("outer_h.luau", outer_bytes);

    let mut child_b = NxcbBuilder::new();
    child_b
        .create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, 80.0)
        .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, 40.0)
        .create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(3),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "child_h.luau",
        );
    let card_idx = file
        .add_empty_artboard("HapticCard", 80.0, 40.0)
        .expect("add card artboard");
    assert!(file.commit_artboard_batches(card_idx, vec![child_b.finish()]));

    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, 200.0)
        .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, 100.0)
        .create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(3),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "outer_h.luau",
        )
        .create(
            4,
            nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(3)),
            None,
        )
        .set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "card")
        .set_asset(
            ObjectRef::Id(4),
            nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
            "HapticCard",
        );
    player.apply_command_buffer(&b.finish()).expect("mount");

    // Step 0: BOTH outer (2000ms Pulses) and nested child (`:instance()` -> "light" Preset) emit with DISTINCT owner IDs!
    let r0 = player.step(&EngineStepInput::default()).expect("step 0");
    assert_eq!(
        r0.haptic_commands.len(),
        2,
        "expected both outer and nested child haptics: {:?}",
        r0.haptic_commands
    );
    let mut outer_owner = 0u64;
    let mut child_owner = 0u64;
    for cmd in &r0.haptic_commands {
        match &cmd.kind {
            EngineHapticCommandKind::Pulses { owner_id, pulses } => {
                outer_owner = *owner_id;
                assert_eq!(pulses[0].duration_ms, 2000);
            }
            EngineHapticCommandKind::Preset {
                owner_id,
                preset,
                intensity,
            } => {
                child_owner = *owner_id;
                assert_eq!(*preset, "light");
                assert!((*intensity - 0.6).abs() < 1e-6);
            }
            other => panic!("unexpected step 0 cmd: {other:?}"),
        }
    }
    assert!(
        outer_owner >= 1 && child_owner >= 1 && outer_owner != child_owner,
        "nested child owner_id ({child_owner}) must be distinct from outer ({outer_owner})"
    );

    // Step 1 (dt = 20ms > 15ms light preset): child advance emits 2000ms Pulses (no Stop since light expired)!
    let r1 = player
        .step(&EngineStepInput {
            dt: 0.020,
            ..EngineStepInput::default()
        })
        .expect("step 1");
    assert_eq!(r1.haptic_commands.len(), 1, "{:?}", r1.haptic_commands);
    match &r1.haptic_commands[0].kind {
        EngineHapticCommandKind::Pulses { owner_id, pulses } => {
            assert_eq!(*owner_id, child_owner);
            assert_eq!(pulses[0].duration_ms, 2000);
        }
        other => panic!("expected child 2000ms Pulses, got {other:?}"),
    }

    // Step 2 (dt = 16ms): child preempts active 2000ms pattern with 1500ms pattern -> emits Stop + Pulses for child_owner!
    let r2 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 2");
    assert_eq!(r2.haptic_commands.len(), 2, "{:?}", r2.haptic_commands);
    assert_eq!(
        r2.haptic_commands[0].kind,
        EngineHapticCommandKind::Stop {
            owner_id: child_owner
        }
    );
    match &r2.haptic_commands[1].kind {
        EngineHapticCommandKind::Pulses { owner_id, pulses } => {
            assert_eq!(*owner_id, child_owner);
            assert_eq!(pulses[0].duration_ms, 1500);
        }
        other => panic!("expected child 1500ms Pulses, got {other:?}"),
    }

    // Step 3: dropping the outer node must emit Stop for BOTH outer_owner AND child_owner!
    let mut drop_b = NxcbBuilder::new();
    drop_b.drop_element(ObjectRef::Id(1));
    player
        .apply_command_buffer(&drop_b.finish())
        .expect("drop outer");
    let r3 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 3 drop");
    assert_eq!(r3.haptic_commands.len(), 2, "{:?}", r3.haptic_commands);
    assert!(
        r3.haptic_commands.iter().any(|c| {
            c.kind
                == EngineHapticCommandKind::Stop {
                    owner_id: outer_owner,
                }
        }),
        "missing outer Stop: {:?}",
        r3.haptic_commands
    );
    assert!(
        r3.haptic_commands.iter().any(|c| {
            c.kind
                == EngineHapticCommandKind::Stop {
                    owner_id: child_owner,
                }
        }),
        "missing nested child Stop: {:?}",
        r3.haptic_commands
    );
}

#[test]
fn nested_canvas_haptics_host_clock_stop_coalescing_and_enclosing_fault_abort() {
    use nux::engine::{EngineHapticCommandKind, ObjectRef};

    // Exercises:
    // 1. Nested child advances 20ms in step 0 (init plays 35ms "heavy", host publishes at t=0),
    //    then advances 20ms in step 1 (child clock 40ms > 35ms, host clock 20ms < 35ms) and calls
    //    stopHaptics() -> enclosing player MUST still emit Stop!
    // 2. Multiple `inst:advance` substeps in a single callback coalesce O(1) to latest play!
    // 3. Enclosing callback faulting (`error("boom")`) after `inst:advance` discards unpublished
    //    nested plays AND stops the active nested owner!
    let child_bytes = compile_luau_envelope(
        br#"
        return function()
            return {
                ctx = nil,
                substep = 0,
                init = function(self, context)
                    self.ctx = context
                    context:haptic("heavy") -- 35ms preset
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    self.substep += 1
                    if self.substep == 1 then
                        -- Step 0 init-time advance(0.020): child clock moves to 20ms while host stays at t=0.
                    elseif self.substep == 2 then
                        -- Step 1 advance(0.020): child clock moves to 40ms (> 35ms), host clock is 20ms (< 35ms)!
                        self.ctx:stopHaptics()
                    elseif self.substep == 3 then
                        -- Step 2: redundant stopHaptics after host already stopped -> zero Stop!
                        self.ctx:stopHaptics()
                    elseif self.substep >= 4 and self.substep <= 13 then
                        -- Step 3: 10 substeps in one enclosing callback -> must coalesce to ONLY final duration!
                        local dur = 500 + (self.substep - 3) * 10
                        self.ctx:haptic({ at = 0, duration = dur, intensity = 0.7 })
                    elseif self.substep == 14 then
                        -- Step 4: queued right before enclosing callback calls error("boom") -> must be discarded!
                        self.ctx:haptic("buzz")
                    end
                    return true
                end,
                draw = function(self, renderer) end,
            }
        end
        "#,
    );
    let outer_bytes = compile_luau_envelope(
        br#"
        return function()
            local inst = nil
            local frame = 0
            return {
                card = late(),
                init = function(self, context)
                    if self.card ~= nil then
                        inst = self.card:instance()
                        -- Advance child by 20ms during step 0 before host publishes init's 35ms preset!
                        inst:advance(0.020)
                    end
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    frame += 1
                    if frame == 1 or frame == 2 then
                        inst:advance(dt)
                    elseif frame == 3 then
                        for _ = 1, 10 do
                            inst:advance(0.001)
                        end
                    elseif frame == 4 then
                        inst:advance(dt)
                        error("enclosing callback boom")
                    end
                    return true
                end,
                draw = function(self, renderer) end,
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
            .register_script("child_clk.luau", &child_bytes, f.as_mut())
            .expect("register child");
        host.borrow_mut()
            .register_script("outer_clk.luau", &outer_bytes, f.as_mut())
            .expect("register outer");
    }

    let mut file = EngineFile::new_empty(200.0, 100.0).expect("file");
    file.register_script("child_clk.luau", child_bytes);
    file.register_script("outer_clk.luau", outer_bytes);

    let mut child_b = NxcbBuilder::new();
    child_b
        .create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(2),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "child_clk.luau",
        );
    let card_idx = file
        .add_empty_artboard("ClockCard", 80.0, 40.0)
        .expect("add card");
    assert!(file.commit_artboard_batches(card_idx, vec![child_b.finish()]));

    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(2),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "outer_clk.luau",
        )
        .create(
            3,
            nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(2)),
            None,
        )
        .set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "card")
        .set_asset(
            ObjectRef::Id(3),
            nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
            "ClockCard",
        );
    player.apply_command_buffer(&b.finish()).expect("mount");

    // Step 0: host publishes child's 35ms "heavy" preset at host t=0 (child clock already at 20ms).
    let r0 = player.step(&EngineStepInput::default()).expect("step 0");
    assert_eq!(r0.haptic_commands.len(), 1, "{:?}", r0.haptic_commands);
    let child_owner = match &r0.haptic_commands[0].kind {
        EngineHapticCommandKind::Preset {
            owner_id,
            preset: "heavy",
            ..
        } => *owner_id,
        other => panic!("expected child heavy preset, got {other:?}"),
    };

    // Step 1 (dt = 20ms): child clock reaches 40ms (> 35ms) and calls stopHaptics();
    // host clock is 20ms (< 35ms), so host MUST still receive Stop { child_owner }!
    let r1 = player
        .step(&EngineStepInput {
            dt: 0.020,
            ..EngineStepInput::default()
        })
        .expect("step 1");
    assert_eq!(
        r1.haptic_commands,
        vec![nux::engine::EngineHapticCommand {
            offset_ms: 0.0,
            kind: EngineHapticCommandKind::Stop {
                owner_id: child_owner
            },
        }],
        "nested stop must be filtered by enclosing player's clock, not child's local clock"
    );

    // Step 2 (dt = 20ms): redundant stopHaptics() when enclosing player has no active owner -> ZERO Stop!
    let r2 = player
        .step(&EngineStepInput {
            dt: 0.020,
            ..EngineStepInput::default()
        })
        .expect("step 2");
    assert!(
        r2.haptic_commands.is_empty(),
        "enclosing player must filter out Stop once owner is inactive: {:?}",
        r2.haptic_commands
    );

    // Step 3 (dt = 16ms): 10 nested substeps coalesce to a SINGLE Pulses command with final duration 600ms!
    let r3 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 3");
    assert_eq!(
        r3.haptic_commands.len(),
        1,
        "10 substeps must coalesce to 1 play command: {:?}",
        r3.haptic_commands
    );
    match &r3.haptic_commands[0].kind {
        EngineHapticCommandKind::Pulses { owner_id, pulses } => {
            assert_eq!(*owner_id, child_owner);
            assert_eq!(pulses.len(), 1);
            assert_eq!(pulses[0].duration_ms, 600);
        }
        other => panic!("expected coalesced 600ms Pulses, got {other:?}"),
    }

    // Step 4 (dt = 16ms): outer calls inst:advance (which queues "buzz") then error("boom")!
    // Must discard "buzz" AND emit Stop for active nested child_owner!
    let r4 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 4");
    assert_eq!(
        r4.haptic_commands,
        vec![nux::engine::EngineHapticCommand {
            offset_ms: 0.0,
            kind: EngineHapticCommandKind::Stop {
                owner_id: child_owner
            },
        }],
        "enclosing callback fault must discard unpublished nested play and stop active nested owner"
    );
}

#[test]
fn nested_canvas_preserves_play_order_independently_of_forwarded_stops() {
    use nux::engine::{EngineHapticCommandKind, ObjectRef};

    let child_a_bytes = compile_luau_envelope(
        br#"
        return function()
            return {
                ctx = nil,
                substep = 0,
                init = function(self, context)
                    self.ctx = context
                    context:haptic({ at = 0, duration = 500, intensity = 0.8 })
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    self.substep += 1
                    if self.substep == 1 then
                        self.ctx:stopHaptics()
                    elseif self.substep == 2 then
                        self.ctx:haptic("heavy")
                    end
                    return true
                end,
                draw = function(self, renderer) end,
            }
        end
        "#,
    );
    let child_b_bytes = compile_luau_envelope(
        br#"
        return function()
            return {
                ctx = nil,
                init = function(self, context)
                    self.ctx = context
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 then
                        return true
                    end
                    self.ctx:haptic("light")
                    return true
                end,
                draw = function(self, renderer) end,
            }
        end
        "#,
    );
    let outer_bytes = compile_luau_envelope(
        br#"
        return function()
            local a = nil
            local b = nil
            local done = false
            return {
                card_a = late(),
                card_b = late(),
                init = function(self, context)
                    a = self.card_a:instance()
                    b = self.card_b:instance()
                    return true
                end,
                advance = function(self, dt)
                    if dt <= 0 or done then
                        return true
                    end
                    done = true
                    -- Order: A stops, then B plays "light", then A plays "heavy".
                    -- Forwarded Stop for A must NOT cause A's "heavy" to sort before B's "light"!
                    a:advance(0.008)
                    b:advance(0.008)
                    a:advance(0.008)
                    return true
                end,
                draw = function(self, renderer) end,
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
            .register_script("ord_a.luau", &child_a_bytes, f.as_mut())
            .expect("register a");
        host.borrow_mut()
            .register_script("ord_b.luau", &child_b_bytes, f.as_mut())
            .expect("register b");
        host.borrow_mut()
            .register_script("ord_outer.luau", &outer_bytes, f.as_mut())
            .expect("register outer");
    }

    let mut file = EngineFile::new_empty(200.0, 100.0).expect("file");
    file.register_script("ord_a.luau", child_a_bytes);
    file.register_script("ord_b.luau", child_b_bytes);
    file.register_script("ord_outer.luau", outer_bytes);

    for (ab_name, script_name) in [("OrdA", "ord_a.luau"), ("OrdB", "ord_b.luau")] {
        let mut cb = NxcbBuilder::new();
        cb.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
            .set_asset(
                ObjectRef::Id(2),
                PROP_SCRIPTED_DRAWABLE_ASSET_ID,
                script_name,
            );
        let idx = file.add_empty_artboard(ab_name, 80.0, 40.0).expect("ab");
        assert!(file.commit_artboard_batches(idx, vec![cb.finish()]));
    }

    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(2),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "ord_outer.luau",
        )
        .create(
            3,
            nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(2)),
            None,
        )
        .set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "card_a")
        .set_asset(
            ObjectRef::Id(3),
            nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
            "OrdA",
        )
        .create(
            4,
            nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(2)),
            None,
        )
        .set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "card_b")
        .set_asset(
            ObjectRef::Id(4),
            nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
            "OrdB",
        );
    player.apply_command_buffer(&b.finish()).expect("mount");

    let r0 = player.step(&EngineStepInput::default()).expect("step 0");
    assert_eq!(r0.haptic_commands.len(), 1);
    let owner_a = match &r0.haptic_commands[0].kind {
        EngineHapticCommandKind::Pulses { owner_id, .. } => *owner_id,
        other => panic!("expected owner_a Pulses, got {other:?}"),
    };

    let r1 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step 1");
    assert_eq!(r1.haptic_commands.len(), 3, "{:?}", r1.haptic_commands);
    assert_eq!(
        r1.haptic_commands[0].kind,
        EngineHapticCommandKind::Stop { owner_id: owner_a }
    );
    assert!(
        matches!(
            r1.haptic_commands[1].kind,
            EngineHapticCommandKind::Preset {
                owner_id,
                preset: "light",
                ..
            } if owner_id != owner_a
        ),
        "B's light preset must precede A's heavy preset: {:?}",
        r1.haptic_commands
    );
    assert!(
        matches!(
            r1.haptic_commands[2].kind,
            EngineHapticCommandKind::Preset {
                owner_id,
                preset: "heavy",
                ..
            } if owner_id == owner_a
        ),
        "A's heavy preset must follow B's light preset: {:?}",
        r1.haptic_commands
    );
}

#[test]
fn engine_script_host_custom_image_decoder_services_decode_image_before_and_after_vm_boot() {
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use nux::engine::id::ObjectRef;
    use nux::{DecodedImageRgba, ScriptImageDecoder};

    struct StubDecoder {
        tag: Vec<u8>,
        pixel: [u8; 4],
        calls: Arc<AtomicUsize>,
    }

    impl ScriptImageDecoder for StubDecoder {
        fn decode_rgba(&self, encoded: &[u8]) -> Option<DecodedImageRgba> {
            self.calls.fetch_add(1, Ordering::AcqRel);
            (encoded == self.tag.as_slice()).then(|| DecodedImageRgba {
                width: 2,
                height: 1,
                pixels: [self.pixel, [1, 2, 3, 255]].concat(),
            })
        }
    }

    let script_bytes = compile_luau_envelope(
        br#"
return function()
    local ctx = nil
    local lastResult = "pending"
    return {
        init = function(self, context)
            ctx = context
            local b = buffer.create(8)
            buffer.writestring(b, 0, "PRE_BOOT")
            local p = context:decodeImage(b)
            p:andThen(
                function(img)
                    lastResult = tostring(img.width) .. "x" .. tostring(img.height) .. ":" .. tostring(buffer.readu8(img.data, 0))
                end,
                function(err)
                    lastResult = "err:" .. tostring(err)
                end
            )
            return true
        end,
        advance = function(self, dt)
            if ctx ~= nil and lastResult ~= "pending" then
                ctx:emit("decode_result", lastResult)
                lastResult = "pending"
            end
            return true
        end,
        draw = function() end,
    }
end
"#,
    );

    let script2_bytes = compile_luau_envelope(
        br#"
return function()
    local ctx = nil
    local lastResult = "pending"
    return {
        init = function(self, context)
            ctx = context
            local b = buffer.create(9)
            buffer.writestring(b, 0, "POST_BOOT")
            local p = context:decodeImage(b)
            p:andThen(
                function(img)
                    lastResult = tostring(img.width) .. "x" .. tostring(img.height) .. ":" .. tostring(buffer.readu8(img.data, 0))
                end,
                function(err)
                    lastResult = "err:" .. tostring(err)
                end
            )
            return true
        end,
        advance = function(self, dt)
            if ctx ~= nil and lastResult ~= "pending" then
                ctx:emit("decode_result_2", lastResult)
                lastResult = "pending"
            end
            return true
        end,
        draw = function() end,
    }
end
"#,
    );

    let factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(
        PersistentFactory::new(RecordingFactory::new()),
    )));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));

    // 1. Install custom decoder BEFORE the ScriptVm lazily boots.
    let calls_before = Arc::new(AtomicUsize::new(0));
    host.borrow().set_image_decoder(Some(Arc::new(StubDecoder {
        tag: b"PRE_BOOT".to_vec(),
        pixel: [77, 88, 99, 255],
        calls: Arc::clone(&calls_before),
    })));
    assert!(!host.borrow().has_canvas_vm());

    {
        let mut f = factory.borrow_mut();
        host.borrow_mut()
            .register_script("decode1.luau", &script_bytes, f.as_mut())
            .expect("register decode1");
        host.borrow_mut()
            .register_script("decode2.luau", &script2_bytes, f.as_mut())
            .expect("register decode2");
    }

    let mut file = EngineFile::new_empty(100.0, 100.0).expect("file");
    file.register_script("decode1.luau", script_bytes);
    file.register_script("decode2.luau", script2_bytes);

    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(2),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "decode1.luau",
        )
        .create(3, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(2)), None)
        .set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "decode_result")
        .set_unsigned(ObjectRef::Id(3), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 3);
    player.apply_command_buffer(&b.finish()).expect("mount");
    let _ = player.step(&EngineStepInput::default()).expect("init step");
    assert!(host.borrow().has_canvas_vm());
    assert!(host.borrow().has_pending_async_work());

    let start = Instant::now();
    while !host.borrow().poll_async_work().expect("poll_async_work") {
        assert!(
            start.elapsed() < Duration::from_secs(5),
            "decode1 timed out"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(calls_before.load(Ordering::Acquire), 1);

    let r1 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step after decode1");
    assert!(
        r1.script_events.iter().any(|e| {
            e.name == "decode_result"
                && e.payload == ScriptEventPayload::String("2x1:77".to_owned())
        }),
        "expected decode_result=2x1:77, got {:?}",
        r1.script_events
    );

    // 2. Swap custom decoder AFTER VM boot and verify subsequent decode uses the new one.
    let calls_after = Arc::new(AtomicUsize::new(0));
    host.borrow().set_image_decoder(Some(Arc::new(StubDecoder {
        tag: b"POST_BOOT".to_vec(),
        pixel: [42, 10, 20, 255],
        calls: Arc::clone(&calls_after),
    })));
    let mut b2 = NxcbBuilder::new();
    b2.create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(5, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(4)), None)
        .set_asset(
            ObjectRef::Id(5),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "decode2.luau",
        )
        .create(6, TYPE_SCENE3D_EVENT_SLOT, Some(ObjectRef::Id(5)), None)
        .set_text(ObjectRef::Id(6), PROP_COMPONENT_NAME, "decode_result_2")
        .set_unsigned(ObjectRef::Id(6), PROP_SCENE3D_EVENT_PAYLOAD_KIND, 3);
    player.apply_command_buffer(&b2.finish()).expect("mount 2");
    let _ = player
        .step(&EngineStepInput::default())
        .expect("init step 2");
    assert!(host.borrow().has_pending_async_work());

    let start2 = Instant::now();
    while !host.borrow().poll_async_work().expect("poll_async_work 2") {
        assert!(
            start2.elapsed() < Duration::from_secs(5),
            "decode2 timed out"
        );
        std::thread::sleep(Duration::from_millis(1));
    }
    assert_eq!(calls_after.load(Ordering::Acquire), 1);

    let r2 = player
        .step(&EngineStepInput {
            dt: 0.016,
            ..EngineStepInput::default()
        })
        .expect("step after decode2");
    assert!(
        r2.script_events.iter().any(|e| {
            e.name == "decode_result_2"
                && e.payload == ScriptEventPayload::String("2x1:42".to_owned())
        }),
        "expected decode_result_2=2x1:42, got {:?}",
        r2.script_events
    );
}

#[test]
fn engine_script_backend_drawable_layout_interpolator_and_condition() {
    use nux::engine::id::{ObjectRef, ScriptId};
    use nux::engine::scene::Scene;
    use nux::engine::script::{
        PROP_CUSTOM_BOOL_VALUE, PROP_CUSTOM_NUMBER_VALUE, PROP_SCRIPTED_INTERPOLATOR_ASSET_ID,
        PROP_SCRIPTED_TRANSITION_ASSET_ID, TYPE_SCRIPT_INPUT_BOOLEAN, TYPE_SCRIPT_INPUT_NUMBER,
        TYPE_SCRIPTED_INTERPOLATOR, TYPE_SCRIPTED_LAYOUT, TYPE_SCRIPTED_TRANSITION_CONDITION,
    };

    let drawable_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                size = 10,
                elapsed = 0,
                init = function(self)
                    self.elapsed = 1
                    self.path = Path.new()
                    self.path:moveTo(Vector.xy(0, 0))
                    self.path:lineTo(Vector.xy(self.size, 0))
                    self.path:lineTo(Vector.xy(self.size, self.size))
                    self.path:lineTo(Vector.xy(0, self.size))
                    self.path:close()
                    self.paint = Paint.with({ style = "fill", color = Color.rgb(0, 255, 0) })
                    return true
                end,
                advance = function(self, dt)
                    self.elapsed = self.elapsed + dt
                    return true
                end,
                draw = function(self, renderer)
                    renderer:drawPath(self.path, self.paint)
                end,
            }
        end
        "#,
    );
    let layout_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                lastW = 0,
                lastH = 0,
                measure = function(self, maxW, maxH)
                    return 120, 48
                end,
                resize = function(self, w, h)
                    self.lastW = w
                    self.lastH = h
                end,
            }
        end
        "#,
    );
    let vec_layout_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                lastW = 0,
                lastH = 0,
                measure = function(self, maxW, maxH)
                    return Vector.xy(80, 32)
                end,
                resize = function(self, w, h)
                    self.lastW = w
                    self.lastH = h
                end,
            }
        end
        "#,
    );
    let interp_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                interpolate = function(self, t)
                    return t * t
                end,
            }
        end
        "#,
    );
    let cond_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                ready = false,
                evaluate = function(self)
                    return self.ready
                end,
            }
        end
        "#,
    );

    let mut recording = PersistentFactory::new(RecordingFactory::new());
    let ctx = recording.persistent_context().expect("persistent context");
    let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));
    host.borrow_mut()
        .register_script("drawable.luau", &drawable_bc, &mut recording)
        .expect("register drawable");
    host.borrow_mut()
        .register_script("layout.luau", &layout_bc, &mut recording)
        .expect("register layout");
    host.borrow_mut()
        .register_script("vec_layout.luau", &vec_layout_bc, &mut recording)
        .expect("register vec_layout");
    host.borrow_mut()
        .register_script("interp.luau", &interp_bc, &mut recording)
        .expect("register interp");
    host.borrow_mut()
        .register_script("cond.luau", &cond_bc, &mut recording)
        .expect("register cond");

    let mut scene = Scene::with_size(300.0, 200.0);
    scene.scripts.set_external_backend(Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory_cell),
    )));
    scene.register_script_bytecode(1, "drawable.luau", drawable_bc);
    scene.register_script_bytecode(2, "layout.luau", layout_bc);
    scene.register_script_bytecode(3, "interp.luau", interp_bc);
    scene.register_script_bytecode(4, "cond.luau", cond_bc);
    scene.register_script_bytecode(5, "vec_layout.luau", vec_layout_bc);

    use nux::kernels::css_layout::keys as css_keys;

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1)
        .create(3, TYPE_SCRIPT_INPUT_NUMBER, Some(ObjectRef::Id(2)), None)
        .set_text(ObjectRef::Id(3), PROP_COMPONENT_NAME, "size")
        .set_number(ObjectRef::Id(3), PROP_CUSTOM_NUMBER_VALUE, 24.0)
        .create(4, TYPE_SCRIPTED_LAYOUT, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(4), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 2)
        .create(
            5,
            TYPE_SCRIPTED_INTERPOLATOR,
            Some(ObjectRef::Loaded(0)),
            None,
        )
        .set_unsigned(ObjectRef::Id(5), PROP_SCRIPTED_INTERPOLATOR_ASSET_ID, 3)
        .create(
            6,
            TYPE_SCRIPTED_TRANSITION_CONDITION,
            Some(ObjectRef::Loaded(0)),
            None,
        )
        .set_unsigned(ObjectRef::Id(6), PROP_SCRIPTED_TRANSITION_ASSET_ID, 4)
        .create(7, TYPE_SCRIPT_INPUT_BOOLEAN, Some(ObjectRef::Id(6)), None)
        .set_text(ObjectRef::Id(7), PROP_COMPONENT_NAME, "ready")
        .set_bool(ObjectRef::Id(7), PROP_CUSTOM_BOOL_VALUE, true)
        .create(8, TYPE_SCRIPTED_LAYOUT, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(8), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 5)
        .create(10, css_keys::LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(10), css_keys::DISPLAY, 1)
        .set_unsigned(ObjectRef::Id(10), css_keys::ALIGN_ITEMS, 4);
    scene.apply_command_buffer(&b.finish()).expect("scripts");

    let stats = scene.advance(0.5);
    assert!(stats.owes_time);
    assert_eq!(stats.script.scripts_advanced, 1);

    let draw_sid = ScriptId(
        scene
            .tree
            .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("draw")),
    );
    let elapsed = scene
        .scripts
        .read_self_number(draw_sid, "elapsed")
        .expect("elapsed");
    assert!((elapsed - 1.5).abs() < 1e-4, "init(1) + 0.5 = {elapsed}");

    let layout_rect = scene
        .layout_rect(ObjectRef::Id(4))
        .expect("scripted layout rect");
    assert!((layout_rect.width - 120.0).abs() < 1e-3);
    assert!((layout_rect.height - 48.0).abs() < 1e-3);

    let layout_sid = ScriptId(
        scene
            .tree
            .payload(scene.resolve_ref(ObjectRef::Id(4)).expect("layout")),
    );
    assert!(
        (scene
            .scripts
            .read_self_number(layout_sid, "lastW")
            .expect("lastW")
            - 120.0)
            .abs()
            < 1e-3
    );
    assert!(
        (scene
            .scripts
            .read_self_number(layout_sid, "lastH")
            .expect("lastH")
            - 48.0)
            .abs()
            < 1e-3
    );

    let vec_layout_rect = scene
        .layout_rect(ObjectRef::Id(8))
        .expect("vector scripted layout rect");
    assert!((vec_layout_rect.width - 80.0).abs() < 1e-3);
    assert!((vec_layout_rect.height - 32.0).abs() < 1e-3);
    let vec_layout_sid = ScriptId(
        scene
            .tree
            .payload(scene.resolve_ref(ObjectRef::Id(8)).expect("vec layout")),
    );
    assert!(
        (scene
            .scripts
            .read_self_number(vec_layout_sid, "lastW")
            .expect("vec lastW")
            - 80.0)
            .abs()
            < 1e-3
    );
    assert!(
        (scene
            .scripts
            .read_self_number(vec_layout_sid, "lastH")
            .expect("vec lastH")
            - 32.0)
            .abs()
            < 1e-3
    );

    let eased = scene
        .evaluate_script_interpolator(ObjectRef::Id(5), 0.5)
        .expect("interp");
    assert!((eased - 0.25).abs() < 1e-4);
    assert!(
        scene
            .evaluate_script_condition(ObjectRef::Id(6))
            .expect("cond")
    );

    let mut renderer = recording.borrow().make_renderer();
    let draw = scene.draw(&mut renderer, &mut recording);
    assert_eq!(draw.draw.scripts_drawn, 1);
    let stream = recording.borrow().canonical_recording().stream().to_owned();
    assert!(
        stream.contains("color=0xff00ff00"),
        "expected green scripted rect:\n{stream}"
    );
}

#[test]
fn engine_script_backend_interrupt_budget_halts_infinite_loop() {
    use nux::engine::id::{ObjectRef, ScriptId};
    use nux::engine::scene::Scene;
    use nux::engine::script::ScriptError;
    use nux::ScriptExecutionLimits;

    let loop_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                advance = function(self, dt)
                    while true do end
                end,
            }
        end
        "#,
    );
    let timeout_err_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                init = function(self)
                    error("request timeout")
                end,
            }
        end
        "#,
    );
    let mut recording = PersistentFactory::new(RecordingFactory::new());
    let ctx = recording.persistent_context().expect("persistent context");
    let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
    let host = Rc::new(RefCell::new(EngineScriptHost::new_with_execution_limits(
        ScriptExecutionLimits::new().with_max_interrupts_per_callback(8),
    )));
    host.borrow_mut()
        .register_script("hang.luau", &loop_bc, &mut recording)
        .expect("register hang");
    host.borrow_mut()
        .register_script("timeout_err.luau", &timeout_err_bc, &mut recording)
        .expect("register timeout_err");

    let mut scene = Scene::with_size(100.0, 100.0);
    scene.scripts.set_external_backend(Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory_cell),
    )));
    scene.register_script_bytecode(10, "hang.luau", loop_bc);
    scene.register_script_bytecode(11, "timeout_err.luau", timeout_err_bc);

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 10)
        .create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(3), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 11);
    scene.apply_command_buffer(&b.finish()).expect("hang");

    scene.advance(0.016);
    let sid = ScriptId(
        scene
            .tree
            .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("s")),
    );
    assert_eq!(
        scene.scripts.script(sid).and_then(|s| s.last_error.clone()),
        Some(ScriptError::BudgetExceeded)
    );
    let timeout_sid = ScriptId(
        scene
            .tree
            .payload(scene.resolve_ref(ObjectRef::Id(3)).expect("timeout_s")),
    );
    assert!(
        matches!(
            scene.scripts.script(timeout_sid).and_then(|s| s.last_error.as_ref()),
            Some(ScriptError::Runtime(msg)) if msg.contains("request timeout")
        ),
        "ordinary runtime error containing 'timeout' must not be misclassified as BudgetExceeded: {:?}",
        scene.scripts.script(timeout_sid).and_then(|s| s.last_error.as_ref())
    );
}

#[test]
fn engine_script_backend_stdlib_path_paint_artboard_input_and_awake_content_height() {
    use nux::engine::id::ObjectRef;
    use nux::engine::media::{PROP_IMAGE_ASSET_ID, TYPE_IMAGE};
    use nux::engine::script::{PROP_SCRIPT_INPUT_ARTBOARD_ID, TYPE_SCRIPT_INPUT_ARTBOARD};
    use nux::engine::shape::{
        PROP_PATH_HEIGHT, PROP_PATH_WIDTH, PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_RECTANGLE,
        TYPE_SHAPE, TYPE_SOLID_COLOR,
    };
    use nux_render_api::{RenderImage, RenderImageSizeState};

    struct StubImg {
        size: RenderImageSizeState,
        w: u32,
        h: u32,
    }
    impl StubImg {
        fn new(w: u32, h: u32) -> Rc<Self> {
            Rc::new(Self {
                size: RenderImageSizeState::default(),
                w,
                h,
            })
        }
    }
    impl RenderImage for StubImg {
        fn image_size_state(&self) -> &RenderImageSizeState {
            &self.size
        }
        fn as_any(&self) -> &dyn std::any::Any {
            self
        }
        fn retain_image(&self) -> Rc<dyn RenderImage> {
            Self::new(self.w, self.h)
        }
        fn image_identity(&self) -> usize {
            self as *const Self as usize
        }
        fn width(&self) -> u32 {
            self.w
        }
        fn height(&self) -> u32 {
            self.h
        }
    }

    let mut recording = PersistentFactory::new(RecordingFactory::new());
    let ctx = recording.persistent_context().expect("persistent context");
    let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));

    let mut file = EngineFile::new_empty(200.0, 120.0).expect("empty");
    assert_eq!(file.artboard(0).expect("ab0").state_machines.len(), 1);
    assert_eq!(file.artboard(0).expect("ab0").state_machines[0].name, "main");

    let card_idx = file.add_empty_artboard("Card", 80.0, 60.0).expect("card");
    let mut card_b = NxcbBuilder::new();
    card_b
        .create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SHAPE, Some(ObjectRef::Id(1)), None)
        .create(3, TYPE_RECTANGLE, Some(ObjectRef::Id(2)), None)
        .set_number(ObjectRef::Id(3), PROP_PATH_WIDTH, 80.0)
        .set_number(ObjectRef::Id(3), PROP_PATH_HEIGHT, 60.0)
        .create(4, TYPE_FILL, Some(ObjectRef::Id(2)), None)
        .create(5, TYPE_SOLID_COLOR, Some(ObjectRef::Id(4)), None)
        .set_color(ObjectRef::Id(5), PROP_SOLID_COLOR_VALUE, 0xff00aa44);
    assert!(file.commit_artboard_batches(card_idx, vec![card_b.finish()]));

    let script_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                scene = late(),
                inst = nil,
                init = function(self)
                    self.path = Path.new()
                    self.path:moveTo(Vector.xy(0, 0))
                    self.path:lineTo(Vector.xy(32, 0))
                    self.path:lineTo(Vector.xy(32, 24))
                    self.path:close()
                    self.paint = Paint.with({ style = "fill", color = Color.rgb(0, 200, 120) })
                    if self.scene ~= nil then
                        self.inst = self.scene:instance()
                        if self.inst ~= nil then
                            self.inst:advance(0)
                        end
                    end
                    return true
                end,
                draw = function(self, renderer)
                    renderer:drawPath(self.path, self.paint)
                    if self.inst ~= nil then
                        self.inst:draw(renderer)
                    end
                end,
            }
        end
        "#,
    );
    host.borrow_mut()
        .register_script("assets/host.luau", &script_bc, &mut recording)
        .expect("register host.luau");
    file.register_script("assets/host.luau", script_bc);
    file.register_image_placeholder("hero", 64.0, 32.0);

    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory_cell),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("main player");
    assert_eq!(player.awake_content_height(), None);

    let mut main_b = NxcbBuilder::new();
    main_b
        .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(11, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(10)), None)
        .set_unsigned(ObjectRef::Id(11), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(11), HEIGHT_KIND + 1, 140.0)
        .create(12, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(10)), None)
        .set_asset(
            ObjectRef::Id(12),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "assets/host.luau",
        )
        .create(
            13,
            TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(12)),
            None,
        )
        .set_text(ObjectRef::Id(13), PROP_COMPONENT_NAME, "scene")
        .set_asset(ObjectRef::Id(13), PROP_SCRIPT_INPUT_ARTBOARD_ID, "Card")
        .create(14, TYPE_IMAGE, Some(ObjectRef::Id(10)), None)
        .set_asset(ObjectRef::Id(14), PROP_IMAGE_ASSET_ID, "hero");
    player
        .scene
        .apply_command_buffer(&main_b.finish())
        .expect("apply main");
    player.step(&EngineStepInput::default()).expect("step");

    assert_eq!(player.awake_content_height(), Some(140.0));

    let mut renderer = recording.borrow().make_renderer();
    let _ = player.draw(&mut renderer, &mut recording);
    let stream = recording.borrow().canonical_recording().stream().to_owned();
    assert!(
        stream.contains("color=0xff00c878"),
        "expected Luau Path.new/Paint.with draw:\n{stream}"
    );
    assert!(
        stream.contains("color=0xff00aa44"),
        "expected committed Card artboard draw via self.scene:instance():\n{stream}"
    );

    file.register_image("hero", StubImg::new(64, 32));
    let mut r2 = recording.borrow().make_renderer();
    let draw2 = player.draw(&mut r2, &mut recording);
    assert_eq!(draw2.draw.images_drawn, 1);

    let mut clear_b = NxcbBuilder::new();
    clear_b.set_asset(ObjectRef::Id(14), PROP_IMAGE_ASSET_ID, "");
    player
        .scene
        .apply_command_buffer(&clear_b.finish())
        .expect("clear image");
    let mut r3 = recording.borrow().make_renderer();
    let draw3 = player.draw(&mut r3, &mut recording);
    assert_eq!(draw3.draw.images_drawn, 0);

    let mut sleep_b = NxcbBuilder::new();
    sleep_b.sleep(true, &[ObjectRef::Id(10)]);
    player
        .scene
        .apply_command_buffer(&sleep_b.finish())
        .expect("sleep");
    player.step(&EngineStepInput::default()).expect("step");
    assert_eq!(player.awake_content_height(), None);
}

#[test]
fn engine_script_host_rejects_missing_require_and_caps_probe_interrupts_without_double_exec() {
    use nux::engine::id::ObjectRef;
    use nux::engine::scene::Scene;
    use nux::ScriptExecutionLimits;
    use std::time::{Duration, Instant};

    let mut recording = PersistentFactory::new(RecordingFactory::new());
    let ctx = recording.persistent_context().expect("persistent context");
    let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
    let host = Rc::new(RefCell::new(EngineScriptHost::new_with_execution_limits(
        ScriptExecutionLimits::new().with_max_interrupts_per_callback(2_000),
    )));

    // 1. Broken `require("missing"); return 42` MUST be rejected (no validation bypass!).
    let broken_bc = compile_luau_envelope(br#"require("missing"); return 42"#);
    assert!(
        host.borrow_mut()
            .register_script("broken.luau", &broken_bc, &mut recording)
            .is_err(),
        "script with unresolved require + scalar return must be rejected"
    );

    // 2. Hostile infinite-loop module MUST be rejected quickly via interrupt cap (not 250ms wall spin).
    let hang_bc = compile_luau_envelope(br#"while true do end; return { process = function() end }"#);
    let t0 = Instant::now();
    assert!(
        host.borrow_mut()
            .register_script("hang_proc.luau", &hang_bc, &mut recording)
            .is_err(),
        "infinite-loop audio processor probe must be rejected"
    );
    assert!(
        t0.elapsed() < Duration::from_millis(150),
        "probe must fail via interrupt budget, not 250ms wall-clock spin (took {:?})",
        t0.elapsed()
    );

    // 3. Pure utility module registered before `<canvas>` VM boots stays zero-boot,
    //    AND is automatically replayed into `<canvas>` VM `_MODULES` when a `<canvas>`
    //    script with top-level `require(...)` boots the VM once!
    let util_bc = compile_luau_envelope(br#"return { gain = 0.42 }"#);
    let fresh_host = Rc::new(RefCell::new(EngineScriptHost::new()));
    fresh_host
        .borrow_mut()
        .register_script("audio/util.luau", &util_bc, &mut recording)
        .expect("utility table registers cleanly");
    assert!(
        !fresh_host.borrow().has_canvas_vm(),
        "registering a pure utility table must not boot the <canvas> ScriptVm"
    );

    // Non-pure `<canvas>` factory doing top-level `require("audio/util.luau")` and
    // incrementing a module-scope side-effect counter must execute ONCE (not twice!).
    let canvas_bc = compile_luau_envelope(
        br#"
        local util = require("audio/util.luau")
        local boot_count = 0
        boot_count += 1
        return function()
            return {
                val = util.gain + boot_count,
                draw = function(self, _r) end,
            }
        end
        "#,
    );
    fresh_host
        .borrow_mut()
        .register_script("scripts/consumer.luau", &canvas_bc, &mut recording)
        .expect("canvas script requiring pre-boot utility table must register cleanly");
    assert!(fresh_host.borrow().has_canvas_vm());

    let mut scene = Scene::with_size(120.0, 80.0);
    scene.scripts.set_external_backend(Box::new(EngineScriptBackend::new(
        Rc::clone(&fresh_host),
        Rc::clone(&factory_cell),
    )));
    scene.register_script_bytecode(1, "scripts/consumer.luau", canvas_bc);
    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), PROP_SCRIPTED_DRAWABLE_ASSET_ID, 1);
    scene.apply_command_buffer(&b.finish()).expect("apply");
    scene.advance(0.0);
    let sid = nux::engine::id::ScriptId(
        scene
            .tree
            .payload(scene.resolve_ref(ObjectRef::Id(2)).expect("script node")),
    );
    let val = scene
        .scripts
        .read_self_number(sid, "val")
        .expect("val readable");
    assert!((val - 1.42).abs() < 1e-6, "expected 1.42, got {val}");
}

#[test]
fn nested_input_component_audio_processors_stop_immediately_on_parent_unmount_and_failed_init() {
    use nux::engine::id::ObjectRef;
    use nux::engine::script::{PROP_SCRIPT_INPUT_ARTBOARD_ID, TYPE_SCRIPT_INPUT_ARTBOARD};

    let mut recording = PersistentFactory::new(RecordingFactory::new());
    let ctx = recording.persistent_context().expect("persistent context");
    let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));

    let proc_bc = compile_luau_envelope(
        br#"
        return {
            process = function(self, out, n)
                for i = 0, n * 2 - 1 do
                    buffer.writef32(out, i * 4, 0.3)
                end
            end,
        }
        "#,
    );
    let child_canvas_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                init = function(self)
                    self.proc = Audio.start("audio/tone.luau")
                    return true
                end,
                draw = function(self, _r) end,
            }
        end
        "#,
    );
    let parent_ok_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                card = late(),
                init = function(self)
                    -- Intentionally stash the instance in a local upvalue/self field
                    -- to prove teardown stops child audio without waiting for Luau GC.
                    self.inst = self.card:instance()
                    return true
                end,
                draw = function(self, _r) end,
            }
        end
        "#,
    );
    let parent_fail_bc = compile_luau_envelope(
        br#"
        return function()
            return {
                card = late(),
                init = function(self)
                    self.inst = self.card:instance()
                    return false
                end,
                draw = function(self, _r) end,
            }
        end
        "#,
    );

    {
        let mut h = host.borrow_mut();
        h.register_script("audio/tone.luau", &proc_bc, &mut recording)
            .expect("register tone");
        h.register_script("scripts/child.luau", &child_canvas_bc, &mut recording)
            .expect("register child");
        h.register_script("scripts/parent_ok.luau", &parent_ok_bc, &mut recording)
            .expect("register parent_ok");
        h.register_script("scripts/parent_fail.luau", &parent_fail_bc, &mut recording)
            .expect("register parent_fail");
    }

    let mut file = EngineFile::new_empty(200.0, 120.0).expect("empty");
    file.register_script("audio/tone.luau", proc_bc);
    file.register_script("scripts/child.luau", child_canvas_bc);
    file.register_script("scripts/parent_ok.luau", parent_ok_bc);
    file.register_script("scripts/parent_fail.luau", parent_fail_bc);

    let card_idx = file.add_empty_artboard("Card", 80.0, 60.0).expect("card");
    let mut card_b = NxcbBuilder::new();
    card_b
        .create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(2),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "scripts/child.luau",
        );
    assert!(file.commit_artboard_batches(card_idx, vec![card_b.finish()]));

    // Case A: Parent mounts nested component (starts 2 child lanes: template + `:instance()`),
    // then parent sleeps/unmounts -> active lane count drops immediately to 0!
    let backend = EngineScriptBackend::new(Rc::clone(&host), Rc::clone(&factory_cell));
    let mixer = backend.audio_mixer();
    mixer.set_offline(
        true,
        nux::AudioProcessorFormat {
            sample_rate: 48_000,
            channels: 2,
            max_frames: 256,
        },
    );
    let mut player = file
        .instantiate_with_script_backend(0, Some(Box::new(backend)))
        .expect("player");
    let mut main_b = NxcbBuilder::new();
    main_b
        .create(10, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(11, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(10)), None)
        .set_asset(
            ObjectRef::Id(11),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "scripts/parent_ok.luau",
        )
        .create(
            12,
            TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(11)),
            None,
        )
        .set_text(ObjectRef::Id(12), PROP_COMPONENT_NAME, "card")
        .set_asset(ObjectRef::Id(12), PROP_SCRIPT_INPUT_ARTBOARD_ID, "Card");
    player
        .scene
        .apply_command_buffer(&main_b.finish())
        .expect("apply");
    player.step(&EngineStepInput::default()).expect("step");
    assert!(
        mixer.active_lane_count() >= 1,
        "nested child processor must be active while parent is mounted"
    );
    let mut pcm = vec![0.0f32; 64 * 2];
    mixer.render_interleaved(&mut pcm, 64, 2, 48_000);
    assert!(pcm.iter().any(|&s| s.abs() > 0.1));

    // Unmount parent via drop_element -> child sub-scenes must dispose immediately without Luau GC!
    let mut drop_b = NxcbBuilder::new();
    drop_b.drop_element(ObjectRef::Id(10));
    player
        .scene
        .apply_command_buffer(&drop_b.finish())
        .expect("drop parent");
    player.step(&EngineStepInput::default()).expect("step");
    assert_eq!(
        mixer.active_lane_count(),
        0,
        "nested Input<Component> audio processors must stop immediately on parent unmount"
    );
    pcm.fill(1.0);
    mixer.render_interleaved(&mut pcm, 64, 2, 48_000);
    assert!(pcm.iter().all(|&s| s == 0.0));

    // Case B: Parent `init()` spawns `:instance()` and returns `false` -> child stops immediately!
    let backend2 = EngineScriptBackend::new(Rc::clone(&host), Rc::clone(&factory_cell));
    let mixer2 = backend2.audio_mixer();
    let mut player2 = file
        .instantiate_with_script_backend(0, Some(Box::new(backend2)))
        .expect("player2");
    let mut fail_b = NxcbBuilder::new();
    fail_b
        .create(20, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(21, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(20)), None)
        .set_asset(
            ObjectRef::Id(21),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "scripts/parent_fail.luau",
        )
        .create(
            22,
            TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(21)),
            None,
        )
        .set_text(ObjectRef::Id(22), PROP_COMPONENT_NAME, "card")
        .set_asset(ObjectRef::Id(22), PROP_SCRIPT_INPUT_ARTBOARD_ID, "Card");
    player2
        .scene
        .apply_command_buffer(&fail_b.finish())
        .expect("apply fail");
    player2.step(&EngineStepInput::default()).expect("step fail");
    assert_eq!(
        mixer2.active_lane_count(),
        0,
        "nested Input<Component> audio processors must stop immediately when parent init() fails"
    );
}

#[test]
fn scene3d_nodes_share_player_audio_budget_and_lane_cap_and_survive_sibling_unmount() {
    use nux::engine::id::ObjectRef;
    use nux::engine::scene3d::{PROP_SCENE3D_SCRIPT_ASSET_ID, TYPE_SCENE3D};
    use nux::ScriptExecutionLimits;

    let mut recording = PersistentFactory::new(RecordingFactory::new());
    let ctx = recording.persistent_context().expect("persistent context");
    let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
    // Tight 1 MiB memory limit -> shared audio budget is capped at 1 MiB across ALL <scene3d> nodes.
    let host = Rc::new(RefCell::new(EngineScriptHost::new_with_execution_limits(
        ScriptExecutionLimits::new().with_max_memory_bytes(1024 * 1024),
    )));

    let proc_bc = compile_luau_envelope(
        br#"
        return {
            process = function(self, out, n)
                for i = 0, n * 2 - 1 do
                    buffer.writef32(out, i * 4, 0.01)
                end
            end,
        }
        "#,
    );
    // Node 1 allocates 700 KiB from the shared budget and starts 40 processors.
    let s3d_one_bc = compile_luau_envelope(
        br#"
        return function(scene)
            return {
                init = function(self)
                    self.big = Audio.Region.create(700 * 1024)
                    self.procs = {}
                    for i = 1, 40 do
                        self.procs[i] = Audio.start("audio/pad.luau", { controls = false, meter = false })
                    end
                end,
            }
        end
        "#,
    );
    // Node 2 verifies:
    //  - allocating 500 KiB fails while Node 1 holds 700 KiB (shared 1 MiB budget!),
    //  - starting 40 more processors stops at the player-wide 64-lane cap (only 24 succeed!),
    //  - AFTER Node 1 unmounts, Node 2 can still allocate from the shared budget (not closed!).
    let s3d_two_bc = compile_luau_envelope(
        br#"
        return function(scene)
            return {
                init = function(self)
                    local ok_big = pcall(Audio.Region.create, 500 * 1024)
                    assert(not ok_big, "second scene3d node must share first node's 1 MiB audio budget")
                    self.procs = {}
                    local started = 0
                    for i = 1, 40 do
                        local ok, h = pcall(Audio.start, "audio/pad.luau", { controls = false, meter = false })
                        if not ok then break end
                        started += 1
                        self.procs[started] = h
                    end
                    assert(started == 24, "expected 24 lanes remaining under shared 64-lane cap, got " .. tostring(started))
                end,
                advance = function(self, dt)
                    if dt > 0.5 then
                        -- Invoked after Node 1 unmounts: shared budget must still be open and usable!
                        self.after_ring = Audio.Ring.create(1024)
                        assert(self.after_ring:send({ alive = true }))
                    end
                    return true
                end,
            }
        end
        "#,
    );

    {
        let mut h = host.borrow_mut();
        h.register_script("audio/pad.luau", &proc_bc, &mut recording)
            .expect("register pad");
        h.register_script("scripts/s3d_one.luau", &s3d_one_bc, &mut recording)
            .expect("register s3d_one");
        h.register_script("scripts/s3d_two.luau", &s3d_two_bc, &mut recording)
            .expect("register s3d_two");
    }

    let mut file = EngineFile::new_empty(200.0, 120.0).expect("empty");
    file.register_script("audio/pad.luau", proc_bc);
    file.register_script("scripts/s3d_one.luau", s3d_one_bc);
    file.register_script("scripts/s3d_two.luau", s3d_two_bc);

    let backend = EngineScriptBackend::new(Rc::clone(&host), Rc::clone(&factory_cell));
    let mixer = backend.audio_mixer();
    let mut player = file
        .instantiate_with_script_backend(0, Some(Box::new(backend)))
        .expect("player");

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
        .create(3, TYPE_SCENE3D, Some(ObjectRef::Id(2)), None)
        .set_asset(
            ObjectRef::Id(3),
            PROP_SCENE3D_SCRIPT_ASSET_ID,
            "scripts/s3d_one.luau",
        )
        .create(4, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
        .create(5, TYPE_SCENE3D, Some(ObjectRef::Id(4)), None)
        .set_asset(
            ObjectRef::Id(5),
            PROP_SCENE3D_SCRIPT_ASSET_ID,
            "scripts/s3d_two.luau",
        );
    player
        .scene
        .apply_command_buffer(&b.finish())
        .expect("apply scene3d pair");
    player.step(&EngineStepInput::default()).expect("step 1");
    let n1_idx = player.scene.resolve_ref(ObjectRef::Id(3)).expect("n1");
    let n2_idx = player.scene.resolve_ref(ObjectRef::Id(5)).expect("n2");
    let n1_err = player
        .scene
        .scene3d
        .entry(nux::engine::id::Scene3dId(player.scene.tree.payload(n1_idx)))
        .and_then(|e| e.last_error.clone());
    let n2_err = player
        .scene
        .scene3d
        .entry(nux::engine::id::Scene3dId(player.scene.tree.payload(n2_idx)))
        .and_then(|e| e.last_error.clone());
    assert_eq!(n1_err, None, "node 1 error");
    assert_eq!(n2_err, None, "node 2 error");
    assert_eq!(mixer.active_lane_count(), 64);

    // Unmount Node 1's layout wrapper (ID 2): its 40 lanes stop,
    // Node 2's 24 lanes remain active, and Node 2 can still allocate from the shared budget!
    let mut drop_one = NxcbBuilder::new();
    drop_one.drop_element(ObjectRef::Id(2));
    player
        .scene
        .apply_command_buffer(&drop_one.finish())
        .expect("drop node 1");
    player
        .step(&EngineStepInput {
            dt: 1.0,
            ..EngineStepInput::default()
        })
        .expect("step after node 1 unmount");
    assert_eq!(mixer.active_lane_count(), 24);
    let node2_idx = player
        .scene
        .resolve_ref(ObjectRef::Id(5))
        .expect("node 2 exists");
    let node2_sid = nux::engine::id::Scene3dId(player.scene.tree.payload(node2_idx));
    assert_eq!(
        player
            .scene
            .scene3d
            .entry(node2_sid)
            .and_then(|e| e.last_error.clone()),
        None,
        "sibling scene3d node must continue allocating from shared budget after node 1 unmounts"
    );

    drop(player);
    assert_eq!(mixer.active_lane_count(), 0);
}

#[test]
fn late_audio_processor_installer_register_module_syncs_into_already_booted_canvas_vm() {
    use nux::engine::id::ObjectRef;
    use nux::engine::script::ExternalScriptBackend;

    let mut recording = PersistentFactory::new(RecordingFactory::new());
    let ctx = recording.persistent_context().expect("persistent context");
    let factory_cell: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(ctx)));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));

    // Boot `<canvas>` VM BEFORE registering the late audio processor module.
    let canvas_bc = compile_luau_envelope(
        br#"
        local _boot = tostring(1)
        return function()
            return {
                init = function(self)
                    self.h = Audio.start("audio/late.luau")
                    return true
                end,
                draw = function(self, _r) end,
            }
        end
        "#,
    );
    host.borrow_mut()
        .register_script("scripts/late_user.luau", &canvas_bc, &mut recording)
        .expect("register canvas");
    assert!(host.borrow().has_canvas_vm());

    let backend = EngineScriptBackend::new(Rc::clone(&host), Rc::clone(&factory_cell));
    let mixer = backend.audio_mixer();
    mixer.set_offline(
        true,
        nux::AudioProcessorFormat {
            sample_rate: 48_000,
            channels: 2,
            max_frames: 128,
        },
    );
    // Register audio processor module ONLY through ExternalAudioProcessorInstaller AFTER canvas VM booted.
    let installer = backend
        .audio_processor_installer()
        .expect("audio processor installer");
    let late_proc_envelope = compile_luau_envelope(
        br#"
        return {
            process = function(self, out, n)
                for i = 0, n * 2 - 1 do
                    buffer.writef32(out, i * 4, 0.35)
                end
            end,
        }
        "#,
    );
    installer.register_module("audio/late.luau", &late_proc_envelope[1..]);

    let mut file = EngineFile::new_empty(100.0, 100.0).expect("empty");
    file.register_script("scripts/late_user.luau", canvas_bc);
    let mut player = file
        .instantiate_with_script_backend(0, Some(Box::new(backend)))
        .expect("player");
    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(2),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "scripts/late_user.luau",
        );
    player
        .scene
        .apply_command_buffer(&b.finish())
        .expect("apply");
    player.step(&EngineStepInput::default()).expect("step");
    assert_eq!(mixer.active_lane_count(), 1);
    let mut pcm = vec![0.0f32; 64 * 2];
    mixer.render_interleaved(&mut pcm, 64, 2, 48_000);
    assert!(
        pcm.iter().all(|&s| (s - 0.35).abs() < 1e-6),
        "already-booted canvas VM must see module registered via ExternalAudioProcessorInstaller"
    );
}

#[test]
fn engine_player_cross_frame_path_reuse_and_nested_component_same_frame_safety() {
    use nux::engine::id::ObjectRef;
    use nux_render_api::{
        BlendMode, ColorInt, FillRule, ImageDecodeError, ImageSampler, Mat2D, RawPath,
        RenderBuffer, RenderBufferFlags, RenderBufferType, RenderImage, RenderPaint, RenderPath,
        RenderShader, Renderer,
    };
    use std::any::Any;
    use std::cell::Cell;

    /// Simulates native `RiveRenderPath::m_rawPathMutationLockCount`: drawing a
    /// path locks it until the renderer flushes the submission, and calling
    /// `rewind()` while locked panics (exact `rive_render_path_cpp.rs` invariant).
    struct LockingPath {
        lock_count: Rc<Cell<u32>>,
        rewinds: Rc<Cell<usize>>,
    }

    impl RenderPath for LockingPath {
        fn as_any(&self) -> &dyn Any {
            self
        }
        fn as_any_mut(&mut self) -> &mut dyn Any {
            self
        }
        fn rewind(&mut self) {
            assert_eq!(
                self.lock_count.get(),
                0,
                "RenderPath::rewind() called while path is still locked by an in-flight submission!"
            );
            self.rewinds.set(self.rewinds.get().saturating_add(1));
        }
        fn fill_rule(&mut self, _: FillRule) {}
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn cubic_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
        fn add_render_path(&mut self, _: &dyn RenderPath, _: Mat2D) {}
        fn add_render_path_self(&mut self, _: Mat2D) {}
        fn add_raw_path(&mut self, _: nux_render_api::RawPathRef<'_>) {}
    }

    struct LockingRenderer {
        locked_paths: Rc<RefCell<Vec<Rc<Cell<u32>>>>>,
    }

    impl Renderer for LockingRenderer {
        fn save(&mut self) {}
        fn restore(&mut self) {}
        fn transform(&mut self, _: Mat2D) {}
        fn modulate_opacity(&mut self, _: f32) {}
        fn draw_path(&mut self, path: &dyn RenderPath, _: &dyn RenderPaint) {
            if let Some(lp) = path.as_any().downcast_ref::<LockingPath>() {
                lp.lock_count.set(lp.lock_count.get().saturating_add(1));
                self.locked_paths
                    .borrow_mut()
                    .push(Rc::clone(&lp.lock_count));
            }
        }
        fn clip_path(&mut self, path: &dyn RenderPath) {
            if let Some(lp) = path.as_any().downcast_ref::<LockingPath>() {
                lp.lock_count.set(lp.lock_count.get().saturating_add(1));
                self.locked_paths
                    .borrow_mut()
                    .push(Rc::clone(&lp.lock_count));
            }
        }
        fn draw_image(&mut self, _: Option<&dyn RenderImage>, _: ImageSampler, _: BlendMode, _: f32) {}
        fn draw_image_mesh(
            &mut self,
            _: Option<&dyn RenderImage>,
            _: ImageSampler,
            _: Option<&dyn RenderBuffer>,
            _: Option<&dyn RenderBuffer>,
            _: Option<&dyn RenderBuffer>,
            _: u32,
            _: u32,
            _: BlendMode,
            _: f32,
        ) {
        }
    }

    struct LockingSubmissionFactory {
        inner: nux_render_api::NullFactory,
        submission_frame_id: Cell<u64>,
        empty_paths_created: Cell<usize>,
        paints_created: Cell<usize>,
        rewinds: Rc<Cell<usize>>,
        locked_paths: Rc<RefCell<Vec<Rc<Cell<u32>>>>>,
    }

    impl LockingSubmissionFactory {
        fn new() -> Self {
            Self {
                inner: nux_render_api::NullFactory::new(),
                submission_frame_id: Cell::new(1),
                empty_paths_created: Cell::new(0),
                paints_created: Cell::new(0),
                rewinds: Rc::new(Cell::new(0)),
                locked_paths: Rc::new(RefCell::new(Vec::new())),
            }
        }
        fn make_renderer(&self) -> LockingRenderer {
            LockingRenderer {
                locked_paths: Rc::clone(&self.locked_paths),
            }
        }
        /// Simulates `RenderContext::flush()` releasing all queued draws and
        /// advancing the submission frame boundary.
        fn flush_submission(&self) {
            for lock in self.locked_paths.borrow_mut().drain(..) {
                lock.set(lock.get().saturating_sub(1));
            }
            self.submission_frame_id
                .set(self.submission_frame_id.get().wrapping_add(1));
        }
    }

    impl Factory for LockingSubmissionFactory {
        fn render_frame_id(&self) -> Option<u64> {
            Some(self.submission_frame_id.get())
        }
        fn make_render_buffer(
            &mut self,
            kind: RenderBufferType,
            flags: RenderBufferFlags,
            size: usize,
        ) -> Box<dyn RenderBuffer> {
            self.inner.make_render_buffer(kind, flags, size)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_linear_gradient(sx, sy, ex, ey, colors, stops)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            radius: f32,
            colors: &[ColorInt],
            stops: &[f32],
        ) -> Box<dyn RenderShader> {
            self.inner
                .make_radial_gradient(cx, cy, radius, colors, stops)
        }
        fn make_render_path(&mut self, path: RawPath, fill: FillRule) -> Box<dyn RenderPath> {
            self.inner.make_render_path(path, fill)
        }
        fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
            self.empty_paths_created
                .set(self.empty_paths_created.get().saturating_add(1));
            Box::new(LockingPath {
                lock_count: Rc::new(Cell::new(0)),
                rewinds: Rc::clone(&self.rewinds),
            })
        }
        fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
            self.paints_created
                .set(self.paints_created.get().saturating_add(1));
            self.inner.make_render_paint()
        }
        fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
            self.inner.decode_image(data)
        }
    }

    let child_bytes = compile_luau_envelope(
        br#"
return function()
    local cp = Path.new()
    return {
        draw = function(self, renderer)
            cp:reset()
            cp:moveTo(Vector.xy(0, 0))
            cp:lineTo(Vector.xy(5, 5))
            cp:close()
            renderer:drawPath(cp, Paint.with({ style = "fill", color = 0xff00ff00 }))
        end,
    }
end
"#,
    );
    let outer_bytes = compile_luau_envelope(
        br#"
return function()
    local inst = nil
    local p = Path.new()
    local frame = 0
    return {
        card = late(),
        init = function(self)
            if self.card ~= nil then
                inst = self.card:instance()
            end
            return true
        end,
        draw = function(self, renderer)
            frame += 1
            -- First draw on `p`
            p:reset()
            p:moveTo(Vector.xy(frame, 0))
            p:lineTo(Vector.xy(frame + 10, 0))
            p:close()
            renderer:drawPath(p, Paint.with({ style = "stroke", thickness = 2, color = 0xffff0000 }))
            if frame == 1 then
                -- Draw nested component inside the same frame: MUST NOT advance render_frame_id!
                if inst ~= nil then
                    inst:draw(renderer)
                end
                -- Same-frame reset + draw on `p` after nested draw must still allocate a fresh RenderPath!
                p:reset()
                p:moveTo(Vector.xy(80, 80))
                p:lineTo(Vector.xy(90, 80))
                p:close()
                renderer:drawPath(p, Paint.with({ style = "stroke", thickness = 2, color = 0xffff0000 }))
            end
        end,
    }
end
"#,
    );

    let locking = PersistentFactory::new(LockingSubmissionFactory::new());
    let factory_ctx = locking.persistent_context().expect("persistent context");
    let factory: Rc<RefCell<Box<dyn Factory>>> = Rc::new(RefCell::new(Box::new(factory_ctx)));
    let host = Rc::new(RefCell::new(EngineScriptHost::new()));
    {
        let mut f = factory.borrow_mut();
        host.borrow_mut()
            .register_script("child.luau", &child_bytes, f.as_mut())
            .expect("register child");
        host.borrow_mut()
            .register_script("outer.luau", &outer_bytes, f.as_mut())
            .expect("register outer");
    }

    let mut file = EngineFile::new_empty(200.0, 100.0).expect("file");
    file.register_script("child.luau", child_bytes);
    file.register_script("outer.luau", outer_bytes);

    let mut child_b = NxcbBuilder::new();
    child_b
        .create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, 50.0)
        .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, 50.0)
        .create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(3),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "child.luau",
        );
    let card_idx = file.add_empty_artboard("Card", 50.0, 50.0).expect("card");
    assert!(file.commit_artboard_batches(card_idx, vec![child_b.finish()]));

    let backend = Box::new(EngineScriptBackend::new(
        Rc::clone(&host),
        Rc::clone(&factory),
    ));
    let mut player = file
        .instantiate_with_script_backend(0, Some(backend))
        .expect("instantiate");

    let mut b = NxcbBuilder::new();
    b.create(1, TYPE_LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
        .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
        .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, 200.0)
        .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, 100.0)
        .create(3, TYPE_SCRIPTED_DRAWABLE, Some(ObjectRef::Id(1)), None)
        .set_asset(
            ObjectRef::Id(3),
            PROP_SCRIPTED_DRAWABLE_ASSET_ID,
            "outer.luau",
        )
        .create(
            4,
            nux::engine::script::TYPE_SCRIPT_INPUT_ARTBOARD,
            Some(ObjectRef::Id(3)),
            None,
        )
        .set_text(ObjectRef::Id(4), PROP_COMPONENT_NAME, "card")
        .set_asset(
            ObjectRef::Id(4),
            nux::engine::script::PROP_SCRIPT_INPUT_ARTBOARD_ID,
            "Card",
        );
    player
        .scene
        .apply_command_buffer(&b.finish())
        .expect("apply");
    player.step(&EngineStepInput::default()).expect("step");

    // Submission 1: call player.draw() TWICE before flush_submission()!
    // - Draw 1: outer#1 (new) -> nested child (new) -> outer#2 same-frame reset (new)
    // - Draw 2 (still in Submission 1 before flush!): MUST allocate a fresh path instead
    //   of rewinding Draw 1's locked path (would panic inside LockingPath::rewind!).
    let mut r1 = locking.borrow().make_renderer();
    {
        let mut f = factory.borrow_mut();
        player.draw(&mut r1, f.as_mut());
        player.draw(&mut r1, f.as_mut());
    }
    assert_eq!(
        locking.borrow().empty_paths_created.get(),
        4,
        "Submission 1 must allocate 4 paths (outer#1, child, outer#2, plus 2nd player.draw() while still in flight)"
    );
    assert_eq!(
        locking.borrow().rewinds.get(),
        0,
        "Submission 1 must emit zero rewinds while paths are locked in flight"
    );
    assert_eq!(
        locking.borrow().paints_created.get(),
        2,
        "Submission 1 Paint.with must deduplicate repeated stroke paints into 1 + 1 child fill = 2"
    );

    // Flush Submission 1, then draw Submissions 2 & 3: cross-frame Path:reset() must safely
    // rewind & reuse the unlocked backend path (0 new makeEmptyRenderPath, 0 new makeRenderPaint!).
    locking.borrow().flush_submission();
    for _ in 0..2 {
        let mut r = locking.borrow().make_renderer();
        {
            let mut f = factory.borrow_mut();
            player.draw(&mut r, f.as_mut());
        }
        locking.borrow().flush_submission();
    }
    assert_eq!(
        locking.borrow().empty_paths_created.get(),
        4,
        "Submissions 2-3 must reuse outer's backend path via rewind() (0 new makeEmptyRenderPath)"
    );
    assert_eq!(
        locking.borrow().rewinds.get(),
        2,
        "Submissions 2-3 must each rewind outer's backend path once after submission flush"
    );
    assert_eq!(
        locking.borrow().paints_created.get(),
        2,
        "Submissions 2-3 must hit Paint.with cache (0 new makeRenderPaint)"
    );
}
