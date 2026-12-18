use std::cell::{Cell, RefCell};
use std::rc::Rc;

use nux_engine::filter::{PROP_BACKDROP_BLUR, PROP_BACKDROP_SATURATE, TYPE_BOX_FILTER};
use nux_engine::id::ObjectRef;
use nux_engine::nxcb::NxcbBuilder;
use nux_engine::scene::{Scene, TYPE_LAYOUT_COMPONENT};
use nux_engine::shape::{PROP_SOLID_COLOR_VALUE, TYPE_FILL, TYPE_SOLID_COLOR};
use nux_engine::transform::PROP_OPACITY;
use nux_engine::{MAX_BACKDROP_NESTING_DEPTH, MAX_BACKDROP_SPLITS_PER_FRAME};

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
