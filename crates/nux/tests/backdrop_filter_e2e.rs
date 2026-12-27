use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nux_engine::filter::{PROP_BACKDROP_BLUR, PROP_BACKDROP_SATURATE, TYPE_BOX_FILTER};
use nux_engine::id::ObjectRef;
use nux_engine::nxcb::NxcbBuilder;
use nux_engine::scene::{PROP_OPACITY, Scene, TYPE_LAYOUT_COMPONENT};
use nux_engine::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
use nux_engine::{
    BackdropRootDrawError, ExternalBackdropRoot, MAX_BACKDROP_NESTING_DEPTH,
    MAX_BACKDROP_SPLITS_PER_FRAME,
};

mod css_keys {
    pub const LAYOUT_CSS_STYLE: u16 = 61000;
    pub const DISPLAY: u16 = 61000;
    pub const POSITION: u16 = 61002;
    pub const WIDTH_KIND: u16 = 61021;
    pub const HEIGHT_KIND: u16 = 61024;
    pub const INSET_TOP_KIND: u16 = 61051;
}
use nux_ore_metal::context::{ContextApi, ReplayCaps, ShaderTarget};
use nux_ore_metal::types::{Features, TextureFormat};
use nux_render_api::{
    ColorInt, DeferredCanvasHost, DeferredCanvasHostHandle, Factory, NullFactory, OreContextHandle,
    RenderCanvas, RenderCanvasError, RenderCanvasFrame, RenderCanvasFrameMode, RenderCanvasHandle,
    RenderImage, Renderer,
};
use nux_renderer::deferred::cmd::deferred_replayer::take_frame;
use nux_renderer::deferred::cmd::deferred_session::{DeferredSession, SegmentTarget};

struct DummyCanvas(u32, u32, Rc<dyn RenderImage>);
impl RenderCanvas for DummyCanvas {
    fn is_backed(&self) -> bool {
        true
    }
    fn width(&self) -> u32 {
        self.0
    }
    fn height(&self) -> u32 {
        self.1
    }
    fn render_image(&self) -> Rc<dyn RenderImage> {
        Rc::clone(&self.2)
    }
    fn begin_frame_with_mode(
        &mut self,
        _: ColorInt,
        _: RenderCanvasFrameMode,
    ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
        Err(RenderCanvasError::unsupported())
    }
}

struct SessionHost {
    session: DeferredSession,
    allocs: Rc<Cell<usize>>,
}

impl DeferredCanvasHost for SessionHost {
    fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
        self.allocs.set(self.allocs.get() + 1);
        let img: Rc<dyn RenderImage> =
            Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
        Some(Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img)))))
    }
    fn content_canvas_image(&mut self, canvas: &RenderCanvasHandle) -> Option<Rc<dyn RenderImage>> {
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
    fn resume_canvas_content(&mut self, canvas: RenderCanvasHandle) -> Option<Box<dyn Renderer>> {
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
        ty: nux_render_api::RenderBufferType,
        flags: nux_render_api::RenderBufferFlags,
        size: usize,
    ) -> Box<dyn nux_render_api::RenderBuffer> {
        self.session.make_render_buffer(ty, flags, size)
    }
    fn make_linear_gradient(
        &mut self,
        sx: f32,
        sy: f32,
        ex: f32,
        ey: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn nux_render_api::RenderShader> {
        self.session
            .make_linear_gradient(sx, sy, ex, ey, colors, stops)
    }
    fn make_radial_gradient(
        &mut self,
        cx: f32,
        cy: f32,
        r: f32,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn nux_render_api::RenderShader> {
        self.session.make_radial_gradient(cx, cy, r, colors, stops)
    }
    fn make_render_path(
        &mut self,
        raw: nux_render_api::RawPath,
        rule: nux_render_api::FillRule,
    ) -> Box<dyn nux_render_api::RenderPath> {
        self.session.make_render_path(raw, rule)
    }
    fn make_empty_render_path(&mut self) -> Box<dyn nux_render_api::RenderPath> {
        self.session.make_empty_render_path()
    }
    fn make_render_paint(&mut self) -> Box<dyn nux_render_api::RenderPaint> {
        self.session.make_render_paint()
    }
    fn decode_image(
        &mut self,
        data: &[u8],
    ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
        self.session.decode_image(data)
    }
}

fn add_box(
    b: &mut NxcbBuilder,
    base_id: u64,
    parent: ObjectRef,
    after: Option<ObjectRef>,
    left: f32,
    top: f32,
    w: f32,
    h: f32,
    color: Option<u32>,
    backdrop_blur: Option<f32>,
) {
    b.create(base_id, TYPE_LAYOUT_COMPONENT, Some(parent), after)
        .create(
            base_id + 1,
            css_keys::LAYOUT_CSS_STYLE,
            Some(ObjectRef::Id(base_id)),
            None,
        )
        .set_unsigned(ObjectRef::Id(base_id + 1), css_keys::DISPLAY, 1)
        .set_unsigned(ObjectRef::Id(base_id + 1), css_keys::POSITION, 2)
        .set_unsigned(ObjectRef::Id(base_id + 1), css_keys::INSET_TOP_KIND, 1)
        .set_number(
            ObjectRef::Id(base_id + 1),
            css_keys::INSET_TOP_KIND + 1,
            top,
        )
        .set_unsigned(ObjectRef::Id(base_id + 1), css_keys::INSET_TOP_KIND + 9, 1)
        .set_number(
            ObjectRef::Id(base_id + 1),
            css_keys::INSET_TOP_KIND + 10,
            left,
        )
        .set_unsigned(ObjectRef::Id(base_id + 1), css_keys::WIDTH_KIND, 1)
        .set_number(ObjectRef::Id(base_id + 1), css_keys::WIDTH_KIND + 1, w)
        .set_unsigned(ObjectRef::Id(base_id + 1), css_keys::HEIGHT_KIND, 1)
        .set_number(ObjectRef::Id(base_id + 1), css_keys::HEIGHT_KIND + 1, h);
    if let Some(c) = color {
        b.create(base_id + 2, TYPE_FILL, Some(ObjectRef::Id(base_id)), None)
            .create(
                base_id + 3,
                TYPE_SOLID_COLOR,
                Some(ObjectRef::Id(base_id + 2)),
                None,
            )
            .set_color(ObjectRef::Id(base_id + 3), PROP_SOLID_COLOR_VALUE, c);
    }
    if let Some(blur) = backdrop_blur {
        b.create(
            base_id + 4,
            TYPE_BOX_FILTER,
            Some(ObjectRef::Id(base_id)),
            None,
        )
        .set_number(ObjectRef::Id(base_id + 4), PROP_BACKDROP_BLUR, blur)
        .set_number(ObjectRef::Id(base_id + 4), PROP_BACKDROP_SATURATE, 1.8);
    }
}

fn make_session_factory(
    target: ShaderTarget,
) -> (DeferredSession, SessionFactory, Rc<Cell<usize>>) {
    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: true,
        shaderTarget: target,
        canvasTargetFormat: TextureFormat::rgba8unorm,
    };
    let session = DeferredSession::with_caps(caps);
    let allocs = Rc::new(Cell::new(0usize));
    let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(SessionHost {
        session: session.clone(),
        allocs: Rc::clone(&allocs),
    }));
    let factory = SessionFactory {
        session: session.clone(),
        host,
    };
    (session, factory, allocs)
}

#[test]
fn phase3_backdrop_filter_scene_tex_coalescing_budget_and_reduce_transparency() {
    // 1. No backdrop-filter: zero SceneTex allocation, zero splits.
    let mut plain = Scene::with_size(400.0, 400.0);
    let mut b = NxcbBuilder::new();
    add_box(
        &mut b,
        10,
        ObjectRef::Loaded(0),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        Some(0xFF20_3040),
        None,
    );
    plain.apply_command_buffer(&b.finish()).unwrap();
    plain.advance(0.0);
    let (session, mut factory, allocs) = make_session_factory(ShaderTarget::msl);
    let screen = session.screen_renderer(0);
    let stats = plain.draw(screen.borrow_mut().as_mut(), &mut factory);
    assert_eq!(
        allocs.get(),
        0,
        "no SceneTex allocation without backdrop-filter"
    );
    assert_eq!(stats.draw.backdrop_splits, 0);
    assert_eq!(stats.draw.backdrop_filters_applied, 0);

    // 2. Two non-overlapping sibling glass cards seated AFTER background coalesce into ONE split!
    let mut coalesced = Scene::with_size(400.0, 400.0);
    let mut b = NxcbBuilder::new();
    add_box(
        &mut b,
        10,
        ObjectRef::Loaded(0),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        Some(0xFF20_3040),
        None,
    );
    add_box(
        &mut b,
        20,
        ObjectRef::Loaded(0),
        Some(ObjectRef::Id(10)),
        10.0,
        10.0,
        100.0,
        80.0,
        Some(0x40FF_FFFF),
        Some(12.0),
    );
    add_box(
        &mut b,
        30,
        ObjectRef::Loaded(0),
        Some(ObjectRef::Id(20)),
        220.0,
        10.0,
        100.0,
        80.0,
        None, // Unpainted transparent glass box must still emit BoxPaint and apply backdrop-filter
        Some(12.0),
    );
    coalesced.apply_command_buffer(&b.finish()).unwrap();
    coalesced.advance(0.0);
    let (mut session, mut factory, allocs) = make_session_factory(ShaderTarget::msl);
    let screen = session.screen_renderer(0);
    let stats = coalesced.draw(screen.borrow_mut().as_mut(), &mut factory);
    assert_eq!(allocs.get(), 1, "exactly one pooled SceneTex allocated");
    assert_eq!(
        stats.draw.backdrop_splits, 1,
        "two non-overlapping sibling glass cards must coalesce into 1 split"
    );
    assert_eq!(
        stats.draw.backdrop_filters_applied, 2,
        "both filled and unpainted transparent glass boxes must apply backdrop-filter"
    );
    assert!(session.ore_context.borrow().lastError().is_empty());
    let frame = take_frame(&mut session);
    let first_canvas_idx = frame
        .segments
        .iter()
        .position(|s| s.target == SegmentTarget::Canvas && !s.preserve_contents)
        .expect("initial SceneTex background canvas segment");
    let first_ore_idx = frame
        .segments
        .iter()
        .position(|s| s.target == SegmentTarget::Ore)
        .expect("interleaved ORE segment must be emitted");
    assert!(
        first_canvas_idx < first_ore_idx,
        "background SceneTex draw must precede first ORE backdrop split"
    );
    assert!(
        frame
            .segments
            .iter()
            .any(|s| s.target == SegmentTarget::Canvas && s.preserve_contents),
        "resumed SceneTex segment must preserve contents"
    );

    // 3. prefers-reduced-transparency bypasses all backdrop splits and SceneTex allocation!
    assert!(coalesced.set_reduce_transparency(true));
    let (session_rt, mut factory_rt, allocs_rt) = make_session_factory(ShaderTarget::msl);
    let screen_rt = session_rt.screen_renderer(0);
    let stats_rt = coalesced.draw(screen_rt.borrow_mut().as_mut(), &mut factory_rt);
    assert_eq!(
        allocs_rt.get(),
        0,
        "reduce_transparency must avoid allocating SceneTex"
    );
    assert_eq!(stats_rt.draw.backdrop_splits, 0);
    assert_eq!(stats_rt.draw.backdrop_filters_applied, 0);

    // 4. Five overlapping glass cards (+ 1 zero-opacity card that must NOT burn budget)
    // hit MAX_BACKDROP_SPLITS_PER_FRAME (= 4) gracefully on Android Vulkan SPIR-V (`min_decimation_k = 2`).
    let mut stacked = Scene::with_size(400.0, 400.0);
    let mut b = NxcbBuilder::new();
    add_box(
        &mut b,
        10,
        ObjectRef::Loaded(0),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        Some(0xFF10_2030),
        None,
    );
    add_box(
        &mut b,
        15,
        ObjectRef::Loaded(0),
        Some(ObjectRef::Id(10)),
        20.0,
        20.0,
        120.0,
        120.0,
        Some(0x30FF_FFFF),
        Some(16.0),
    );
    b.set_number(ObjectRef::Id(15), PROP_OPACITY, 0.0);
    let mut prev = 15u64;
    for i in 0..5u64 {
        let id = 20 + i * 10;
        add_box(
            &mut b,
            id,
            ObjectRef::Loaded(0),
            Some(ObjectRef::Id(prev)),
            40.0 + i as f32 * 8.0,
            40.0 + i as f32 * 8.0,
            120.0,
            120.0,
            Some(0x30FF_FFFF),
            Some(16.0),
        );
        prev = id;
    }
    stacked.apply_command_buffer(&b.finish()).unwrap();
    stacked.advance(0.0);
    let (session_vk, mut factory_vk, _) = make_session_factory(ShaderTarget::spirv);
    let screen_vk = session_vk.screen_renderer(0);
    let stats_vk = stacked.draw(screen_vk.borrow_mut().as_mut(), &mut factory_vk);
    assert_eq!(
        stats_vk.draw.backdrop_splits, MAX_BACKDROP_SPLITS_PER_FRAME,
        "overlapping backdrop splits must be capped at MAX_BACKDROP_SPLITS_PER_FRAME"
    );
    assert_eq!(
        stats_vk.draw.backdrop_filters_applied,
        MAX_BACKDROP_SPLITS_PER_FRAME
    );
    assert!(session_vk.ore_context.borrow().lastError().is_empty());

    // 5. Four nested backdrop-filter boxes enforce MAX_BACKDROP_NESTING_DEPTH (= 2).
    let mut nested = Scene::with_size(400.0, 400.0);
    let mut b = NxcbBuilder::new();
    add_box(
        &mut b,
        10,
        ObjectRef::Loaded(0),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        Some(0xFF10_2030),
        None,
    );
    add_box(
        &mut b,
        20,
        ObjectRef::Loaded(0),
        Some(ObjectRef::Id(10)),
        20.0,
        20.0,
        300.0,
        300.0,
        Some(0x40FF_FFFF),
        Some(12.0),
    );
    add_box(
        &mut b,
        30,
        ObjectRef::Id(20),
        None,
        20.0,
        20.0,
        240.0,
        240.0,
        Some(0x40FF_FFFF),
        Some(10.0),
    );
    add_box(
        &mut b,
        40,
        ObjectRef::Id(30),
        None,
        20.0,
        20.0,
        180.0,
        180.0,
        Some(0x40FF_FFFF),
        Some(8.0),
    );
    add_box(
        &mut b,
        50,
        ObjectRef::Id(40),
        None,
        20.0,
        20.0,
        120.0,
        120.0,
        Some(0x40FF_FFFF),
        Some(6.0),
    );
    nested.apply_command_buffer(&b.finish()).unwrap();
    nested.advance(0.0);
    let (session_nest, mut factory_nest, _) = make_session_factory(ShaderTarget::msl);
    let screen_nest = session_nest.screen_renderer(0);
    let stats_nest = nested.draw(screen_nest.borrow_mut().as_mut(), &mut factory_nest);
    assert_eq!(
        stats_nest.draw.backdrop_filters_applied,
        usize::from(MAX_BACKDROP_NESTING_DEPTH),
        "nested backdrop-filter boxes must enforce MAX_BACKDROP_NESTING_DEPTH"
    );
    assert!(session_nest.ore_context.borrow().lastError().is_empty());
}

#[test]
fn cross_player_external_backdrop_root_blurs_lower_layer_and_handles_reduce_transparency_and_fallbacks()
{
    // Lower layer (Experience): opaque colored background, no backdrop-filter of its own.
    let mut lower = Scene::with_size(400.0, 400.0);
    let mut b_lower = NxcbBuilder::new();
    add_box(
        &mut b_lower,
        10,
        ObjectRef::Loaded(0),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        Some(0xFFCC_2244),
        None,
    );
    lower.apply_command_buffer(&b_lower.finish()).unwrap();
    lower.advance(0.0);
    assert!(!lower.has_active_backdrop_filter());

    // Upper layer (System UI sheet): frosted-glass card centered over the lower layer.
    let mut upper = Scene::with_size(400.0, 400.0);
    let mut b_upper = NxcbBuilder::new();
    add_box(
        &mut b_upper,
        20,
        ObjectRef::Loaded(0),
        None,
        60.0,
        100.0,
        280.0,
        200.0,
        Some(0x66FF_FFFF),
        Some(20.0),
    );
    upper.apply_command_buffer(&b_upper.finish()).unwrap();
    upper.advance(0.0);
    assert!(upper.has_active_backdrop_filter());

    // 1. Host allocates one shared offscreen canvas, renders `lower` into it, then
    //    resumes it via `draw_into_backdrop_root` for `upper` (zero extra SceneTex allocs).
    let (mut session, mut factory, allocs) = make_session_factory(ShaderTarget::msl);
    let shared_canvas = factory
        .host
        .borrow_mut()
        .make_content_canvas(400, 400)
        .expect("host shared canvas");
    assert_eq!(allocs.get(), 1);
    {
        let mut lower_renderer = factory
            .host
            .borrow_mut()
            .begin_canvas_content(shared_canvas.clone(), 0x0000_0000)
            .expect("begin lower canvas");
        let lower_stats = lower.draw(lower_renderer.as_mut(), &mut factory);
        assert_eq!(lower_stats.draw.backdrop_splits, 0);
        drop(lower_renderer);
        factory.host.borrow_mut().end_canvas_content(&shared_canvas);
    }

    let ext = ExternalBackdropRoot::for_viewport(
        Rc::clone(&factory.host),
        shared_canvas.clone(),
        400.0,
        400.0,
    )
    .expect("valid viewport backdrop root");
    let upper_stats = upper
        .draw_into_backdrop_root(ext, &mut factory)
        .expect("borrowed backdrop draw succeeds");
    assert_eq!(
        allocs.get(),
        1,
        "upper layer must reuse host shared canvas instead of allocating a second SceneTex"
    );
    assert_eq!(upper_stats.draw.backdrop_splits, 1);
    assert_eq!(upper_stats.draw.backdrop_filters_applied, 1);
    assert!(session.ore_context.borrow().lastError().is_empty());

    // Verify exact segment choreography: lower canvas write -> resumed upper canvas ->
    // ORE backdrop blur sampling shared_canvas -> resumed upper canvas with blurred card.
    let frame = take_frame(&mut session);
    let lower_seg = frame
        .segments
        .iter()
        .position(|s| s.target == SegmentTarget::Canvas && !s.preserve_contents)
        .expect("initial lower-layer canvas segment");
    let ore_seg = frame
        .segments
        .iter()
        .position(|s| s.target == SegmentTarget::Ore)
        .expect("ORE backdrop blur segment");
    let resumed_after_ore = frame
        .segments
        .iter()
        .enumerate()
        .any(|(idx, s)| idx > ore_seg && s.target == SegmentTarget::Canvas && s.preserve_contents);
    assert!(
        lower_seg < ore_seg,
        "lower layer pixels must be written into shared canvas before ORE blur samples it"
    );
    assert!(
        resumed_after_ore,
        "shared canvas must resume with preserve_contents after ORE blur to paint upper card"
    );

    // 2. Reduce Transparency disables blur splits while still compositing `upper` onto
    //    the borrowed canvas cleanly (zero extra SceneTex allocations).
    assert!(upper.set_reduce_transparency(true));
    assert!(!upper.has_active_backdrop_filter());
    let (mut session_rt, mut factory_rt, allocs_rt) = make_session_factory(ShaderTarget::msl);
    let shared_rt = factory_rt
        .host
        .borrow_mut()
        .make_content_canvas(400, 400)
        .expect("rt shared canvas");
    let ext_rt = ExternalBackdropRoot::for_viewport(
        Rc::clone(&factory_rt.host),
        shared_rt,
        400.0,
        400.0,
    )
    .expect("valid rt backdrop root");
    let rt_stats = upper
        .draw_into_backdrop_root(ext_rt, &mut factory_rt)
        .expect("reduce_transparency still draws into borrowed canvas");
    assert_eq!(allocs_rt.get(), 1);
    assert_eq!(rt_stats.draw.backdrop_splits, 0);
    assert_eq!(rt_stats.draw.backdrop_filters_applied, 0);
    let rt_frame = take_frame(&mut session_rt);
    assert!(
        rt_frame
            .segments
            .iter()
            .any(|s| s.target == SegmentTarget::Canvas && s.preserve_contents),
        "reduce_transparency must still draw upper layer into resumed shared canvas"
    );
    assert!(
        !rt_frame.segments.iter().any(|s| s.target == SegmentTarget::Ore),
        "reduce_transparency must not invoke ORE blur passes"
    );

    // 3. Invalid dimensions fail cleanly without touching the host.
    assert!(
        ExternalBackdropRoot::for_viewport(
            Rc::clone(&factory_rt.host),
            factory_rt
                .host
                .borrow_mut()
                .make_content_canvas(400, 400)
                .unwrap(),
            0.0,
            400.0,
        )
        .is_none()
    );

    // 4. Host that cannot resume canvas content returns `None` without double-ending.
    struct NonResumableHost {
        end_calls: Rc<Cell<usize>>,
    }
    impl DeferredCanvasHost for NonResumableHost {
        fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Some(Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img)))))
        }
        fn content_canvas_image(&mut self, _: &RenderCanvasHandle) -> Option<Rc<dyn RenderImage>> {
            None
        }
        fn begin_canvas_content(
            &mut self,
            _: RenderCanvasHandle,
            _: ColorInt,
        ) -> Option<Box<dyn Renderer>> {
            None
        }
        fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {
            self.end_calls.set(self.end_calls.get() + 1);
        }
        fn resume_canvas_content(&mut self, _: RenderCanvasHandle) -> Option<Box<dyn Renderer>> {
            None
        }
    }
    let end_calls = Rc::new(Cell::new(0usize));
    let non_resumable: DeferredCanvasHostHandle = Rc::new(RefCell::new(NonResumableHost {
        end_calls: Rc::clone(&end_calls),
    }));
    let stub_canvas = non_resumable
        .borrow_mut()
        .make_content_canvas(400, 400)
        .unwrap();
    let ext_none = ExternalBackdropRoot::for_viewport(non_resumable, stub_canvas, 400.0, 400.0)
        .expect("valid dimensions");
    assert_eq!(
        upper.draw_into_backdrop_root(ext_none, &mut factory_rt),
        Err(BackdropRootDrawError::NotStarted),
        "non-resumable host must return NotStarted so caller can fall back safely"
    );
    assert_eq!(
        end_calls.get(),
        0,
        "failed resume must not call end_canvas_content"
    );

    // 5. Singular (non-invertible) capture_xform is rejected before resuming.
    let mut upper_blur = Scene::with_size(400.0, 400.0);
    let mut b_blur = NxcbBuilder::new();
    add_box(
        &mut b_blur,
        20,
        ObjectRef::Loaded(0),
        None,
        60.0,
        100.0,
        280.0,
        200.0,
        Some(0x66FF_FFFF),
        Some(20.0),
    );
    add_box(
        &mut b_blur,
        30,
        ObjectRef::Loaded(0),
        Some(ObjectRef::Id(20)),
        80.0,
        120.0,
        200.0,
        160.0,
        Some(0x44FF_FFFF),
        Some(16.0),
    );
    upper_blur.apply_command_buffer(&b_blur.finish()).unwrap();
    upper_blur.advance(0.0);

    let (session_sing, mut factory_sing, _) = make_session_factory(ShaderTarget::msl);
    let sing_canvas = factory_sing
        .host
        .borrow_mut()
        .make_content_canvas(400, 400)
        .unwrap();
    let singular_ext = ExternalBackdropRoot {
        host: Rc::clone(&factory_sing.host),
        canvas: sing_canvas,
        width: 400.0,
        height: 400.0,
        capture_xform: nux::Mat2D::new(0.0, 0.0, 0.0, 0.0, 0.0, 0.0),
        scale_x: 1.0,
        scale_y: 1.0,
    };
    assert_eq!(
        upper_blur.draw_into_backdrop_root(singular_ext, &mut factory_sing),
        Err(BackdropRootDrawError::NotStarted),
        "singular capture_xform must be rejected with NotStarted before resuming canvas"
    );
    drop(session_sing);

    // 6. Host that succeeds on initial resume but fails on the mid-frame resume after a
    //    blur split must propagate `None` and never double-call `end_canvas_content`.
    struct FailSecondResumeHost {
        inner: DeferredSession,
        resumes: Rc<Cell<usize>>,
        ends: Rc<Cell<usize>>,
    }
    impl DeferredCanvasHost for FailSecondResumeHost {
        fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Some(Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img)))))
        }
        fn content_canvas_image(&mut self, canvas: &RenderCanvasHandle) -> Option<Rc<dyn RenderImage>> {
            self.inner.content_canvas_image(canvas)
        }
        fn begin_canvas_content(
            &mut self,
            canvas: RenderCanvasHandle,
            clear_color: ColorInt,
        ) -> Option<Box<dyn Renderer>> {
            self.inner.begin_canvas_content(canvas, clear_color)
        }
        fn end_canvas_content(&mut self, canvas: &RenderCanvasHandle) {
            self.ends.set(self.ends.get() + 1);
            self.inner.end_canvas_content(canvas);
        }
        fn supports_interleaved_ore(&self) -> bool {
            self.inner.supports_interleaved_ore()
        }
        fn resume_canvas_content(&mut self, canvas: RenderCanvasHandle) -> Option<Box<dyn Renderer>> {
            let n = self.resumes.get() + 1;
            self.resumes.set(n);
            if n == 1 {
                self.inner.resume_canvas_content(canvas)
            } else {
                None
            }
        }
        fn flush_interleaved_ore(&mut self) {
            self.inner.flush_interleaved_ore();
        }
        fn begin_independent_ore(&self) -> Option<u32> {
            self.inner.begin_independent_ore()
        }
        fn hoist_independent_ore(
            &mut self,
            output_canvas: &RenderCanvasHandle,
            ore_begin: Option<u32>,
        ) {
            self.inner.hoist_independent_ore(output_canvas, ore_begin);
        }
    }
    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: true,
        shaderTarget: ShaderTarget::msl,
        canvasTargetFormat: TextureFormat::rgba8unorm,
    };
    let fail_session = DeferredSession::with_caps(caps);
    let resumes = Rc::new(Cell::new(0usize));
    let ends = Rc::new(Cell::new(0usize));
    let fail_host: DeferredCanvasHostHandle = Rc::new(RefCell::new(FailSecondResumeHost {
        inner: fail_session.clone(),
        resumes: Rc::clone(&resumes),
        ends: Rc::clone(&ends),
    }));
    let mut fail_factory = SessionFactory {
        session: fail_session,
        host: Rc::clone(&fail_host),
    };
    let fail_canvas = fail_host.borrow_mut().make_content_canvas(400, 400).unwrap();
    let fail_ext = ExternalBackdropRoot::for_viewport(fail_host, fail_canvas, 400.0, 400.0)
        .expect("valid dimensions");
    assert_eq!(
        upper_blur.draw_into_backdrop_root(fail_ext, &mut fail_factory),
        Err(BackdropRootDrawError::InterruptedMidFrame),
        "mid-frame failed resume must return InterruptedMidFrame instead of silently discarding content"
    );
    assert_eq!(resumes.get(), 2, "must attempt initial resume and post-split resume");
    assert_eq!(
        ends.get(),
        1,
        "end_canvas_content must be called exactly once even with multiple overlapping glass boxes"
    );

    // 7. Mid-frame resume failure inside a NESTED backdrop capture (opacity isolation)
    //    must also propagate `InterruptedMidFrame` to the borrowed root and unwind cleanly.
    let mut nested_upper = Scene::with_size(400.0, 400.0);
    let mut b_nested = NxcbBuilder::new();
    add_box(
        &mut b_nested,
        20,
        ObjectRef::Loaded(0),
        None,
        40.0,
        40.0,
        300.0,
        300.0,
        Some(0xCC22_3344),
        None,
    );
    b_nested.set_number(ObjectRef::Id(20), PROP_OPACITY, 0.8);
    add_box(
        &mut b_nested,
        30,
        ObjectRef::Id(20),
        None,
        20.0,
        20.0,
        200.0,
        160.0,
        Some(0x55FF_FFFF),
        Some(14.0),
    );
    nested_upper
        .apply_command_buffer(&b_nested.finish())
        .unwrap();
    nested_upper.advance(0.0);

    let caps_n = ReplayCaps {
        features: Features::default(),
        featuresKnown: true,
        shaderTarget: ShaderTarget::msl,
        canvasTargetFormat: TextureFormat::rgba8unorm,
    };
    let fail_session_n = DeferredSession::with_caps(caps_n);
    let resumes_n = Rc::new(Cell::new(0usize));
    let ends_n = Rc::new(Cell::new(0usize));
    let fail_host_n: DeferredCanvasHostHandle = Rc::new(RefCell::new(FailSecondResumeHost {
        inner: fail_session_n.clone(),
        resumes: Rc::clone(&resumes_n),
        ends: Rc::clone(&ends_n),
    }));
    let mut fail_factory_n = SessionFactory {
        session: fail_session_n,
        host: Rc::clone(&fail_host_n),
    };
    let fail_canvas_n = fail_host_n
        .borrow_mut()
        .make_content_canvas(400, 400)
        .unwrap();
    let fail_ext_n = ExternalBackdropRoot::for_viewport(fail_host_n, fail_canvas_n, 400.0, 400.0)
        .expect("valid dimensions");
    assert_eq!(
        nested_upper.draw_into_backdrop_root(fail_ext_n, &mut fail_factory_n),
        Err(BackdropRootDrawError::InterruptedMidFrame),
        "nested capture resume failure must propagate InterruptedMidFrame to borrowed root"
    );
    assert_eq!(
        resumes_n.get(),
        2,
        "must fail on nested capture's post-split resume"
    );
    assert_eq!(
        ends_n.get(),
        2,
        "both nested capture and borrowed root must each close end_canvas_content exactly once"
    );
}

#[test]
fn independent_shaders_inside_offscreen_captures_hoist_without_splitting_canvas() {
    use nux_engine::shader::{
        PROP_SHADER_DRAWABLE_ASSET_ID, PROP_SHADER_EFFECT_ASSET_ID, PROP_SHADER_EFFECT_ENABLED,
        TYPE_SHADER_DRAWABLE, TYPE_SHADER_EFFECT,
    };
    use nux_render_api::shader_asset::{
        NUX_INTERFACE_SECTION, RSTB_MAGIC, RSTB_VERSION, WGSL_BINDING_MAP_TARGET,
        WGSL_SOURCE_TARGET,
    };
    use nux_render_api::{
        Material3dFlags, ShaderGeometryKind, ShaderHookKind, ShaderInterface, ShaderReadFlags,
        encode_shader_interface,
    };

    // Build minimal valid RSTB v4 + NXIF shader artifacts (WGSL source + binding map) so
    // `DeferredSession` records real ORE render passes for every shader node.
    let make_rstb = |hook_kind: ShaderHookKind, uses_layer: bool| -> Vec<u8> {
        let iface = ShaderInterface {
            hook_kind,
            geometry: ShaderGeometryKind::Quad,
            reads: ShaderReadFlags {
                uses_layer,
                ..ShaderReadFlags::default()
            },
            ubo_size: 0,
            fields: Vec::new(),
            textures: Vec::new(),
            passes: Vec::new(),
            material_flags: Material3dFlags::default(),
        };
        let nxif = encode_shader_interface(&iface).expect("encode NXIF");
        let wgsl_src = b"@vertex fn vs_main() -> @builtin(position) vec4<f32> { return vec4<f32>(0.0); } @fragment fn fs_main() -> @location(0) vec4<f32> { return vec4<f32>(1.0); }";
        let mut wgsl_blob = vec![2u8]; // 2 entries: vs_main + fs_main
        for (stage, name) in [(0u8, b"vs_main" as &[u8]), (1u8, b"fs_main" as &[u8])] {
            wgsl_blob.push(stage);
            wgsl_blob.extend_from_slice(&(name.len() as u16).to_le_bytes());
            wgsl_blob.extend_from_slice(name);
            wgsl_blob.extend_from_slice(&(name.len() as u16).to_le_bytes());
            wgsl_blob.extend_from_slice(name);
        }
        wgsl_blob.extend_from_slice(&(wgsl_src.len() as u32).to_le_bytes());
        wgsl_blob.extend_from_slice(wgsl_src);
        let bmap: Vec<u8> = vec![3, 2, 18, 0, 0, 0, 0, 0, 9, 0, 0, 0];

        let variants: &[(u8, &[u8])] = &[
            (WGSL_SOURCE_TARGET, &wgsl_blob),
            (WGSL_BINDING_MAP_TARGET, &bmap),
        ];
        let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, &nxif)];
        let mut out = vec![0x00u8]; // unsigned envelope
        out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
        out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
        out.push(variants.len() as u8);
        out.push(sections.len() as u8);
        let mut offset = 0u32;
        for &(target, blob) in variants {
            out.push(target);
            out.extend_from_slice(&offset.to_le_bytes());
            out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
            offset = offset.wrapping_add(blob.len() as u32);
        }
        for &(tag, payload) in sections {
            out.push(tag);
            out.extend_from_slice(&(payload.len() as u16).to_le_bytes());
            out.extend_from_slice(payload);
        }
        for &(_, blob) in variants {
            out.extend_from_slice(blob);
        }
        out
    };

    // Scene 1: 4 independent <shader> nodes interleaved with vector boxes inside a
    // `PushShaderEffect` (mirroring `rubber-stamp-passport`'s `leaf.wgsl` `Cc(20)`).
    let mut scene = Scene::with_size(400.0, 400.0);
    scene
        .register_shader_asset(1, "shaders/paper.wgsl", make_rstb(ShaderHookKind::Surface, false))
        .expect("register surface shader");
    scene
        .register_shader_asset(2, "shaders/leaf.wgsl", make_rstb(ShaderHookKind::LayerEffect, true))
        .expect("register effect shader");

    let mut b = NxcbBuilder::new();
    add_box(
        &mut b,
        10,
        ObjectRef::Loaded(0),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        Some(0xFF10_2030),
        None,
    );
    b.create(15, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(10)), None)
        .set_unsigned(ObjectRef::Id(15), PROP_SHADER_EFFECT_ASSET_ID, 2)
        .set_bool(ObjectRef::Id(15), PROP_SHADER_EFFECT_ENABLED, true);
    let mut prev_child: Option<ObjectRef> = None;
    for i in 0..4u64 {
        let base = 100 + i * 20;
        add_box(
            &mut b,
            base,
            ObjectRef::Id(10),
            prev_child,
            10.0 + i as f32 * 80.0,
            10.0,
            60.0,
            60.0,
            Some(0xFF33_4455),
            None,
        );
        b.create(base + 10, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(base)), None)
            .set_unsigned(
                ObjectRef::Id(base + 10),
                PROP_SHADER_DRAWABLE_ASSET_ID,
                1,
            );
        prev_child = Some(ObjectRef::Id(base));
    }
    scene.apply_command_buffer(&b.finish()).unwrap();
    scene.advance(0.0);

    let (mut session, mut factory, _allocs) = make_session_factory(ShaderTarget::wgsl);
    let screen = session.screen_renderer(0);
    let stats = scene.draw(screen.borrow_mut().as_mut(), &mut factory);
    assert_eq!(stats.draw.shaders_drawn, 4);
    assert_eq!(stats.draw.shader_effects_applied, 1);

    let frame = take_frame(&mut session);
    let ore_segs = frame
        .segments
        .iter()
        .filter(|s| s.target == SegmentTarget::Ore)
        .count();
    let canvas_segs: Vec<_> = frame
        .segments
        .iter()
        .filter(|s| s.target == SegmentTarget::Canvas)
        .collect();
    let preserve_segs = canvas_segs
        .iter()
        .filter(|s| s.preserve_contents)
        .count();
    assert_eq!(
        ore_segs, 1,
        "all 4 independent shaders inside PushShaderEffect must hoist into 1 pre-canvas ORE slice"
    );
    assert_eq!(
        canvas_segs.len(),
        1,
        "PushShaderEffect capture canvas must NOT split across 4 independent shaders"
    );
    assert_eq!(
        preserve_segs, 0,
        "0 preserve_contents splits expected for independent shaders inside PushShaderEffect"
    );

    // Scene 2: `SceneTex` (via backdrop-filter) + independent shader + nested PushShaderEffect
    // containing another independent shader (mirroring `woolgathering`).
    let mut wool = Scene::with_size(400.0, 400.0);
    wool.register_shader_asset(1, "shaders/sky.wgsl", make_rstb(ShaderHookKind::Surface, false))
        .expect("register sky");
    wool.register_shader_asset(2, "shaders/lens.wgsl", make_rstb(ShaderHookKind::LayerEffect, true))
        .expect("register lens");

    let mut bw = NxcbBuilder::new();
    // Background fill + independent sky shader inside SceneTex.
    add_box(
        &mut bw,
        10,
        ObjectRef::Loaded(0),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        Some(0xFFA4_B9D4),
        None,
    );
    bw.create(15, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(10)), None)
        .set_unsigned(ObjectRef::Id(15), PROP_SHADER_DRAWABLE_ASSET_ID, 1);
    // Nested PushShaderEffect (`lens`) wrapping an independent shader inside it.
    add_box(
        &mut bw,
        30,
        ObjectRef::Loaded(0),
        Some(ObjectRef::Id(10)),
        0.0,
        0.0,
        400.0,
        400.0,
        None,
        None,
    );
    bw.create(35, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(30)), None)
        .set_unsigned(ObjectRef::Id(35), PROP_SHADER_EFFECT_ASSET_ID, 2)
        .set_bool(ObjectRef::Id(35), PROP_SHADER_EFFECT_ENABLED, true);
    add_box(
        &mut bw,
        40,
        ObjectRef::Id(30),
        None,
        0.0,
        0.0,
        400.0,
        400.0,
        None,
        None,
    );
    bw.create(45, TYPE_SHADER_DRAWABLE, Some(ObjectRef::Id(40)), None)
        .set_unsigned(ObjectRef::Id(45), PROP_SHADER_DRAWABLE_ASSET_ID, 1);
    // Single backdrop-filter button on top.
    add_box(
        &mut bw,
        60,
        ObjectRef::Loaded(0),
        Some(ObjectRef::Id(30)),
        320.0,
        320.0,
        44.0,
        44.0,
        Some(0x661A_2713),
        Some(8.0),
    );
    wool.apply_command_buffer(&bw.finish()).unwrap();
    wool.advance(0.0);

    let (mut session_w, mut factory_w, _) = make_session_factory(ShaderTarget::wgsl);
    let screen_w = session_w.screen_renderer(0);
    let stats_w = wool.draw(screen_w.borrow_mut().as_mut(), &mut factory_w);
    assert_eq!(stats_w.draw.shaders_drawn, 2);
    assert_eq!(stats_w.draw.shader_effects_applied, 1);
    assert_eq!(stats_w.draw.backdrop_splits, 1);

    let frame_w = take_frame(&mut session_w);
    let ore_w = frame_w
        .segments
        .iter()
        .filter(|s| s.target == SegmentTarget::Ore)
        .count();
    let preserve_w = frame_w
        .segments
        .iter()
        .filter(|s| s.target == SegmentTarget::Canvas && s.preserve_contents)
        .count();
    // Expect 3 ORE slices total:
    //   1) hoisted [sky + inner surface shader] merged BEFORE SceneTex opens
    //   2) dependent `lens` shader-effect reading nested capture
    //   3) dependent `backdrop-filter` blur reading SceneTex
    assert_eq!(
        ore_w, 3,
        "sky and nested surface shader must hoist & merge into 1 pre-canvas ORE slice, leaving 3 total ORE slices (hoisted + lens + backdrop)"
    );
    // Expect only 2 preserve_contents resumptions on SceneTex (after lens + after backdrop),
    // with ZERO splits on the nested lens capture canvas and ZERO splits for sky!
    assert_eq!(
        preserve_w, 2,
        "only post-lens and post-backdrop SceneTex resumptions should preserve contents"
    );
}
