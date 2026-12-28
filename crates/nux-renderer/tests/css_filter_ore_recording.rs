use std::cell::RefCell;
use std::rc::Rc;

use nux_ore_metal::context::{ContextApi, ReplayCaps, ShaderTarget};
use nux_ore_metal::types::{Features, TextureFormat};
use nux_render_api::{
    BackdropFilterSpec, ColorInt, ColorMatrix5x4, CssFilterSpec, DeferredCanvasHost,
    DeferredCanvasHostHandle, DropShadowSpec, Factory, FilterGpuCache, FilterSurfaceState,
    NullFactory, OreContextHandle, RenderCanvas, RenderCanvasError, RenderCanvasFrame,
    RenderCanvasFrameMode, RenderCanvasHandle, RenderImage, Renderer,
};
use nux_renderer::deferred::cmd::deferred_session::DeferredSession;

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

struct DummyHost;
impl DeferredCanvasHost for DummyHost {
    fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
        let img: Rc<dyn RenderImage> =
            Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
        Some(Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img)))))
    }
    fn content_canvas_image(&mut self, canvas: &RenderCanvasHandle) -> Option<Rc<dyn RenderImage>> {
        Some(canvas.borrow().render_image())
    }
    fn begin_canvas_content(
        &mut self,
        _: RenderCanvasHandle,
        _: ColorInt,
    ) -> Option<Box<dyn Renderer>> {
        None
    }
    fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
}

struct FilterTestFactory {
    session: DeferredSession,
    host: DeferredCanvasHostHandle,
}

impl Factory for FilterTestFactory {
    fn ore(&mut self) -> Option<OreContextHandle> {
        self.session.ore()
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

#[test]
fn css_filter_runner_records_all_passes_cleanly_across_all_four_backends() {
    for target in [
        ShaderTarget::wgsl,
        ShaderTarget::glsl,
        ShaderTarget::msl,
        ShaderTarget::spirv,
    ] {
        let caps = ReplayCaps {
            features: Features::default(),
            featuresKnown: true,
            shaderTarget: target,
            canvasTargetFormat: TextureFormat::rgba8unorm,
        };
        let session = DeferredSession::with_caps(caps);
        let ore = session.ore_context.clone();
        let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(DummyHost));
        let source_canvas = host
            .borrow_mut()
            .make_content_canvas(160, 120)
            .expect("source content canvas");
        let mut factory = FilterTestFactory { session, host };
        let mut cache = FilterGpuCache::new();
        let mut state = FilterSurfaceState::default();

        // 1. Blur-only pass (downsampling + separable Gaussian H/V).
        let blur_spec = CssFilterSpec {
            blur_px: 12.0,
            color_matrix: ColorMatrix5x4::IDENTITY,
            drop_shadow: None,
            min_decimation_k: 0,
        };
        let out = cache
            .execute_element_filter(&mut factory, &mut state, &source_canvas, None, &blur_spec)
            .unwrap_or_else(|e| panic!("target {target:?} blur failed: {e}"));
        assert!(out.is_some(), "target {target:?} blur returned None");
        assert!(
            ore.borrow().lastError().is_empty(),
            "target {target:?} blur ORE error: {}",
            ore.borrow().lastError()
        );

        // 2. Single-pass color matrix only.
        let cm_spec = CssFilterSpec {
            blur_px: 0.0,
            color_matrix: ColorMatrix5x4::then(
                ColorMatrix5x4::brightness(1.2),
                ColorMatrix5x4::saturate(1.6),
            ),
            drop_shadow: None,
            min_decimation_k: 0,
        };
        let out = cache
            .execute_element_filter(&mut factory, &mut state, &source_canvas, None, &cm_spec)
            .unwrap_or_else(|e| panic!("target {target:?} color_matrix failed: {e}"));
        assert!(
            out.is_some(),
            "target {target:?} color_matrix returned None"
        );
        assert!(
            ore.borrow().lastError().is_empty(),
            "target {target:?} color_matrix ORE error: {}",
            ore.borrow().lastError()
        );

        // 3. Drop-shadow-only pass (small shadow blur k == 0).
        let ds_spec = CssFilterSpec {
            blur_px: 0.0,
            color_matrix: ColorMatrix5x4::IDENTITY,
            drop_shadow: Some(DropShadowSpec {
                offset_x_px: 4.0,
                offset_y_px: 6.0,
                blur_px: 3.0,
                color: 0x8000_0000,
            }),
            min_decimation_k: 0,
        };
        let out = cache
            .execute_element_filter(&mut factory, &mut state, &source_canvas, None, &ds_spec)
            .unwrap_or_else(|e| panic!("target {target:?} drop_shadow failed: {e}"));
        assert!(out.is_some(), "target {target:?} drop_shadow returned None");
        assert!(
            ore.borrow().lastError().is_empty(),
            "target {target:?} drop_shadow ORE error: {}",
            ore.borrow().lastError()
        );

        // 4. Combined drop-shadow (k == 0) + element blur + fused color matrix
        // (exercises separate `shadow_tmp` intermediate without aliasing `ping_b`).
        let combined_spec = CssFilterSpec {
            blur_px: 8.0,
            color_matrix: ColorMatrix5x4::contrast(1.15),
            drop_shadow: Some(DropShadowSpec {
                offset_x_px: 2.0,
                offset_y_px: 4.0,
                blur_px: 2.0,
                color: 0xA010_2030,
            }),
            min_decimation_k: 0,
        };
        let out = cache
            .execute_element_filter(
                &mut factory,
                &mut state,
                &source_canvas,
                None,
                &combined_spec,
            )
            .unwrap_or_else(|e| panic!("target {target:?} combined failed: {e}"));
        assert!(out.is_some(), "target {target:?} combined returned None");
        assert!(
            ore.borrow().lastError().is_empty(),
            "target {target:?} combined ORE error: {}",
            ore.borrow().lastError()
        );

        // 5. Backdrop filter pass with ROI and Android-style min_decimation_k = 2.
        let mut backdrop_state = FilterSurfaceState::default();
        let backdrop_spec = BackdropFilterSpec {
            blur_px: 20.0,
            color_matrix: ColorMatrix5x4::saturate(1.8),
            roi_uv: [0.1, 0.2, 0.5, 0.4],
            min_decimation_k: 2,
        };
        let out = cache
            .execute_backdrop_filter(
                &mut factory,
                &mut backdrop_state,
                &source_canvas,
                80,
                48,
                &backdrop_spec,
            )
            .unwrap_or_else(|e| panic!("target {target:?} backdrop failed: {e}"));
        assert!(out.is_some(), "target {target:?} backdrop returned None");
        assert!(
            ore.borrow().lastError().is_empty(),
            "target {target:?} backdrop ORE error: {}",
            ore.borrow().lastError()
        );
    }
}

#[test]
fn interleaved_ore_and_resume_canvas_replay_in_chronological_order() {
    use nux_ore_metal::types::{BufferDesc, BufferUsage};
    use nux_render_api::{PersistentFactory, PersistentFactoryContext, RecordingFactory};
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::deferred_session::SegmentTarget;
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;

    let mut session = DeferredSession::with_caps(ReplayCaps::default());
    let img: Rc<dyn RenderImage> =
        Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
    let canvas: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(DummyCanvas(64, 64, img))));
    let screen = session.screen_renderer(0);
    let draw_unit_path = |session: &mut DeferredSession, r: &mut dyn Renderer| {
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(10.0, 0.0);
        raw.line_to(10.0, 10.0);
        raw.close();
        let path = session.make_render_path(raw, nux_render_api::FillRule::NonZero);
        let paint = session.make_render_paint();
        r.draw_path(path.as_ref(), paint.as_ref());
    };

    // 1. Begin canvas content (clear) with an actual draw command.
    {
        let mut r = session
            .begin_canvas_content(canvas.clone(), 0xFF11_2233)
            .expect("canvas begin");
        draw_unit_path(&mut session, r.as_mut());
    }
    session.end_canvas_content(&canvas);

    // 2. Record an ORE buffer creation command and flush an interleaved ORE boundary.
    {
        let mut ore = session.ore_context.borrow_mut();
        let _ = ore.makeBuffer(&BufferDesc {
            size: 64,
            usage: BufferUsage::uniform,
            data: None,
            immutable: false,
            label: None,
        });
    }
    session.flush_interleaved_ore();

    // 3. Resume the same canvas preserving pixels (`LoadAction::preserveRenderTarget`) with a draw.
    {
        let mut r = session
            .resume_canvas_content(canvas.clone())
            .expect("canvas resume");
        draw_unit_path(&mut session, r.as_mut());
    }
    session.end_canvas_content(&canvas);

    // 4. Composite onto the screen renderer.
    {
        let mut sr = screen.borrow_mut();
        sr.save();
        sr.restore();
    }

    let frame = take_frame(&mut session);
    assert_eq!(frame.segments.len(), 4);
    assert_eq!(frame.segments[0].target, SegmentTarget::Canvas);
    assert!(frame.segments[0].starts_frame);
    assert!(!frame.segments[0].preserve_contents);
    assert_eq!(frame.segments[1].target, SegmentTarget::Ore);
    assert_eq!(frame.segments[2].target, SegmentTarget::Canvas);
    assert!(!frame.segments[2].starts_frame);
    assert!(frame.segments[2].preserve_contents);
    assert_eq!(frame.segments[3].target, SegmentTarget::Screen);

    struct OrderTraceSink {
        factory: PersistentFactory<RecordingFactory>,
        events: Rc<RefCell<Vec<&'static str>>>,
        ore: OreContextHandle,
    }
    impl DeferredFrameSink for OrderTraceSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory
                .persistent_context()
                .expect("recording persistent context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            Some(Rc::clone(&self.ore))
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_screen");
            let r = RecordingFactory::new().make_renderer();
            Some(Rc::new(RefCell::new(Box::new(r) as Box<dyn Renderer>)))
        }
        fn begin_ore_frame(&mut self) {
            self.events.borrow_mut().push("begin_ore");
        }
        fn end_ore_frame(&mut self) {
            self.events.borrow_mut().push("end_ore");
        }
        fn begin_canvas_content(
            &mut self,
            _canvas: RenderCanvasHandle,
            _clear_color: u32,
        ) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_canvas_clear");
            let r = RecordingFactory::new().make_renderer();
            Some(Rc::new(RefCell::new(Box::new(r) as Box<dyn Renderer>)))
        }
        fn begin_canvas_content_preserving(
            &mut self,
            _canvas: RenderCanvasHandle,
        ) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_canvas_preserve");
            let r = RecordingFactory::new().make_renderer();
            Some(Rc::new(RefCell::new(Box::new(r) as Box<dyn Renderer>)))
        }
        fn end_canvas_content(&mut self) {
            self.events.borrow_mut().push("end_canvas");
        }
    }

    let events = Rc::new(RefCell::new(Vec::new()));
    let replay_ore = DeferredSession::with_caps(ReplayCaps::default())
        .ore_context
        .clone();
    let mut sink = OrderTraceSink {
        factory: PersistentFactory::new(RecordingFactory::new()),
        events: Rc::clone(&events),
        ore: replay_ore,
    };
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    assert_eq!(
        events.borrow().as_slice(),
        &[
            "begin_canvas_clear",
            "end_canvas",
            "begin_ore",
            "end_ore",
            "begin_canvas_preserve",
            "end_canvas",
            "begin_screen",
        ]
    );
}

#[test]
fn interleaved_replay_defers_screen_until_offscreen_completes_and_restores_interrupted_transform() {
    use nux_ore_metal::types::{BufferDesc, BufferUsage};
    use nux_render_api::{Mat2D, PersistentFactory, PersistentFactoryContext, RecordingFactory};
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;

    let mut session = DeferredSession::with_caps(ReplayCaps::default());
    let img_a: Rc<dyn RenderImage> = Rc::from(NullFactory::new().decode_image(&[]).expect("img a"));
    let img_b: Rc<dyn RenderImage> = Rc::from(NullFactory::new().decode_image(&[]).expect("img b"));
    let outer: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(DummyCanvas(128, 128, img_a))));
    let inner: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(DummyCanvas(64, 64, img_b))));
    let screen = session.screen_renderer(0);

    // 0. Native CAPI entry points record `screen.save()` BEFORE scene draw opens offscreen canvases.
    screen.borrow_mut().save();
    let make_draw = |session: &mut DeferredSession| {
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(12.0, 0.0);
        raw.line_to(12.0, 12.0);
        raw.close();
        (
            session.make_render_path(raw, nux_render_api::FillRule::NonZero),
            session.make_render_paint(),
        )
    };
    let (path, paint) = make_draw(&mut session);

    // 1. Open outer canvas, install a 2x capture transform, and paint content before interruption.
    let mut outer_r = session
        .begin_canvas_content(outer.clone(), 0)
        .expect("outer begin");
    outer_r.transform(Mat2D([2.0, 0.0, 0.0, 2.0, 10.0, 20.0]));
    outer_r.draw_path(path.as_ref(), paint.as_ref());

    // 2. Open nested inner canvas, draw, close it.
    {
        let mut inner_r = session
            .begin_canvas_content(inner.clone(), 0)
            .expect("inner begin");
        inner_r.draw_path(path.as_ref(), paint.as_ref());
    }
    session.end_canvas_content(&inner);

    // 3. Record inner ORE filter pass and flush interleaved ORE boundary while outer is still open.
    {
        let mut ore = session.ore_context.borrow_mut();
        let _ = ore.makeBuffer(&BufferDesc {
            size: 64,
            usage: BufferUsage::uniform,
            data: None,
            immutable: false,
            label: None,
        });
    }
    session.flush_interleaved_ore();

    // 4. Composite onto outer canvas (must see the restored 2x capture transform on replay!).
    outer_r.draw_path(path.as_ref(), paint.as_ref());
    drop(outer_r);
    session.end_canvas_content(&outer);

    // 5. Finish screen draw.
    screen.borrow_mut().restore();

    let frame = take_frame(&mut session);

    struct InspectSink {
        factory: PersistentFactory<RecordingFactory>,
        events: Rc<RefCell<Vec<&'static str>>>,
        preserve_transforms: Rc<RefCell<Vec<Mat2D>>>,
        ore: OreContextHandle,
    }
    struct TrackingRenderer {
        inner: nux_render_api::RecordingRenderer,
        log: Rc<RefCell<Vec<Mat2D>>>,
    }
    impl Renderer for TrackingRenderer {
        fn save(&mut self) {
            self.inner.save();
        }
        fn restore(&mut self) {
            self.inner.restore();
        }
        fn transform(&mut self, m: Mat2D) {
            self.log.borrow_mut().push(m);
            self.inner.transform(m);
        }
        fn draw_path(
            &mut self,
            p: &dyn nux_render_api::RenderPath,
            paint: &dyn nux_render_api::RenderPaint,
        ) {
            self.inner.draw_path(p, paint);
        }
        fn clip_path(&mut self, p: &dyn nux_render_api::RenderPath) {
            self.inner.clip_path(p);
        }
        fn draw_image(
            &mut self,
            i: Option<&dyn RenderImage>,
            s: nux_render_api::ImageSampler,
            b: nux_render_api::BlendMode,
            o: f32,
        ) {
            self.inner.draw_image(i, s, b, o);
        }
        fn draw_image_mesh(
            &mut self,
            i: Option<&dyn RenderImage>,
            s: nux_render_api::ImageSampler,
            v: Option<&dyn nux_render_api::RenderBuffer>,
            uv: Option<&dyn nux_render_api::RenderBuffer>,
            idx: Option<&dyn nux_render_api::RenderBuffer>,
            vc: u32,
            ic: u32,
            b: nux_render_api::BlendMode,
            o: f32,
        ) {
            self.inner.draw_image_mesh(i, s, v, uv, idx, vc, ic, b, o);
        }
        fn modulate_opacity(&mut self, o: f32) {
            self.inner.modulate_opacity(o);
        }
    }
    impl DeferredFrameSink for InspectSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory
                .persistent_context()
                .expect("recording persistent context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            Some(Rc::clone(&self.ore))
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_screen");
            let r = RecordingFactory::new().make_renderer();
            Some(Rc::new(RefCell::new(Box::new(r) as Box<dyn Renderer>)))
        }
        fn begin_ore_frame(&mut self) {
            self.events.borrow_mut().push("begin_ore");
        }
        fn end_ore_frame(&mut self) {
            self.events.borrow_mut().push("end_ore");
        }
        fn begin_canvas_content(
            &mut self,
            _canvas: RenderCanvasHandle,
            _clear_color: u32,
        ) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_canvas_clear");
            let r = RecordingFactory::new().make_renderer();
            Some(Rc::new(RefCell::new(Box::new(r) as Box<dyn Renderer>)))
        }
        fn begin_canvas_content_preserving(
            &mut self,
            _canvas: RenderCanvasHandle,
        ) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_canvas_preserve");
            let r = TrackingRenderer {
                inner: RecordingFactory::new().make_renderer(),
                log: Rc::clone(&self.preserve_transforms),
            };
            Some(Rc::new(RefCell::new(Box::new(r) as Box<dyn Renderer>)))
        }
        fn end_canvas_content(&mut self) {
            self.events.borrow_mut().push("end_canvas");
        }
    }

    let events = Rc::new(RefCell::new(Vec::new()));
    let preserve_transforms = Rc::new(RefCell::new(Vec::new()));
    let replay_ore = DeferredSession::with_caps(ReplayCaps::default())
        .ore_context
        .clone();
    let mut sink = InspectSink {
        factory: PersistentFactory::new(RecordingFactory::new()),
        events: Rc::clone(&events),
        preserve_transforms: Rc::clone(&preserve_transforms),
        ore: replay_ore,
    };
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    assert_eq!(
        events.borrow().as_slice(),
        &[
            "begin_canvas_clear",
            "end_canvas",
            "begin_canvas_clear",
            "end_canvas",
            "begin_ore",
            "end_ore",
            "begin_canvas_preserve",
            "end_canvas",
            "begin_screen",
        ],
        "screen frame must open strictly AFTER all offscreen canvas and interleaved ORE segments"
    );
    assert_eq!(
        preserve_transforms.borrow().as_slice(),
        &[Mat2D([2.0, 0.0, 0.0, 2.0, 10.0, 20.0])],
        "resumed interrupted outer canvas must restore its recorded capture transform"
    );
}

#[test]
fn independent_ore_hoisting_eliminates_open_canvas_splits_and_merges_batch() {
    use nux_ore_metal::types::{BufferDesc, BufferUsage};
    use nux_render_api::{
        BlendMode, ImageSampler, PersistentFactory, PersistentFactoryContext, RecordingFactory,
    };
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::deferred_session::SegmentTarget;
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;

    let mut session = DeferredSession::with_caps(ReplayCaps::default());
    let make_canvas = |w: u32, h: u32| -> RenderCanvasHandle {
        let img: Rc<dyn RenderImage> =
            Rc::from(NullFactory::new().decode_image(&[]).expect("null img"));
        Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img))))
    };
    let outer = make_canvas(256, 256);
    let sh1 = make_canvas(64, 64);
    let sh2 = make_canvas(64, 64);
    let sh3 = make_canvas(64, 64);
    let screen = session.screen_renderer(0);
    let mut raw = nux_render_api::RawPath::default();
    raw.move_to(0.0, 0.0);
    raw.line_to(10.0, 0.0);
    raw.line_to(10.0, 10.0);
    raw.close();
    let path = session.make_render_path(raw, nux_render_api::FillRule::NonZero);
    let paint = session.make_render_paint();

    // Open an offscreen canvas and interleave vector draws with 3 independent ORE producers.
    let mut outer_r = session
        .begin_canvas_content(outer.clone(), 0)
        .expect("outer begin");
    outer_r.draw_path(path.as_ref(), paint.as_ref());
    for producer_canvas in [&sh1, &sh2, &sh3] {
        let ore_begin = session.begin_independent_ore();
        {
            let mut ore = session.ore_context.borrow_mut();
            let _ = ore.makeBuffer(&BufferDesc {
                size: 64,
                usage: BufferUsage::uniform,
                data: None,
                immutable: false,
                label: None,
            });
        }
        session.hoist_independent_ore(producer_canvas, ore_begin);
        let img = producer_canvas.borrow().render_image();
        outer_r.draw_image(
            Some(img.as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        outer_r.draw_path(path.as_ref(), paint.as_ref());
    }
    drop(outer_r);
    session.end_canvas_content(&outer);
    screen.borrow_mut().draw_image(
        Some(outer.borrow().render_image().as_ref()),
        ImageSampler::LINEAR_CLAMP,
        BlendMode::SrcOver,
        1.0,
    );

    let frame = take_frame(&mut session);
    let ore_segs: Vec<_> = frame
        .segments
        .iter()
        .filter(|s| s.target == SegmentTarget::Ore)
        .collect();
    let canvas_segs: Vec<_> = frame
        .segments
        .iter()
        .filter(|s| s.target == SegmentTarget::Canvas)
        .collect();
    assert_eq!(
        ore_segs.len(),
        1,
        "all 3 independent ORE producers must merge into 1 pre-canvas ORE segment"
    );
    assert_eq!(
        canvas_segs.len(),
        1,
        "open offscreen canvas must NOT split on independent ORE producers"
    );
    assert!(canvas_segs[0].starts_frame && !canvas_segs[0].preserve_contents);

    struct TraceSink {
        factory: PersistentFactory<RecordingFactory>,
        events: Rc<RefCell<Vec<&'static str>>>,
        ore: OreContextHandle,
    }
    impl DeferredFrameSink for TraceSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().unwrap()
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            Some(Rc::clone(&self.ore))
        }
        fn begin_screen_frame(&mut self, _: u64) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_screen");
            Some(Rc::new(RefCell::new(
                Box::new(RecordingFactory::new().make_renderer()) as Box<dyn Renderer>,
            )))
        }
        fn begin_ore_frame(&mut self) {
            self.events.borrow_mut().push("begin_ore");
        }
        fn end_ore_frame(&mut self) {
            self.events.borrow_mut().push("end_ore");
        }
        fn begin_canvas_content(
            &mut self,
            _: RenderCanvasHandle,
            _: u32,
        ) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_canvas_clear");
            Some(Rc::new(RefCell::new(
                Box::new(RecordingFactory::new().make_renderer()) as Box<dyn Renderer>,
            )))
        }
        fn begin_canvas_content_preserving(&mut self, _: RenderCanvasHandle) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_canvas_preserve");
            Some(Rc::new(RefCell::new(
                Box::new(RecordingFactory::new().make_renderer()) as Box<dyn Renderer>,
            )))
        }
        fn end_canvas_content(&mut self) {
            self.events.borrow_mut().push("end_canvas");
        }
    }

    let events = Rc::new(RefCell::new(Vec::new()));
    let replay_ore = DeferredSession::with_caps(ReplayCaps::default())
        .ore_context
        .clone();
    let mut sink = TraceSink {
        factory: PersistentFactory::new(RecordingFactory::new()),
        events: Rc::clone(&events),
        ore: replay_ore,
    };
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    assert_eq!(
        events.borrow().as_slice(),
        &[
            "begin_ore",
            "end_ore",
            "begin_canvas_clear",
            "end_canvas",
            "begin_screen",
        ]
    );
}

#[test]
fn independent_ore_commutes_across_canvases_and_respects_war_and_raw_hazards() {
    use nux_ore_metal::types::{BufferDesc, BufferUsage};
    use nux_render_api::{BlendMode, ImageSampler};
    use nux_renderer::deferred::cmd::deferred_replayer::take_frame;
    use nux_renderer::deferred::cmd::deferred_session::SegmentTarget;

    let make_canvas = |w: u32, h: u32| -> RenderCanvasHandle {
        let img: Rc<dyn RenderImage> =
            Rc::from(NullFactory::new().decode_image(&[]).expect("null img"));
        Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img))))
    };
    let record_ore_buf = |session: &mut DeferredSession| {
        let mut ore = session.ore_context.borrow_mut();
        let _ = ore.makeBuffer(&BufferDesc {
            size: 64,
            usage: BufferUsage::uniform,
            data: None,
            immutable: false,
            label: None,
        });
    };

    // A. Independent producer inside `inner` commutes past `outer` to merge into the earlier ORE batch.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(256, 256);
        let inner = make_canvas(128, 128);
        let sh1 = make_canvas(64, 64);
        let sh2 = make_canvas(64, 64);

        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        let b1 = session.begin_independent_ore();
        record_ore_buf(&mut session);
        session.hoist_independent_ore(&sh1, b1);
        outer_r.draw_image(
            Some(sh1.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        {
            let mut inner_r = session.begin_canvas_content(inner.clone(), 0).unwrap();
            let b2 = session.begin_independent_ore();
            record_ore_buf(&mut session);
            session.hoist_independent_ore(&sh2, b2);
            inner_r.draw_image(
                Some(sh2.borrow().render_image().as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
        }
        session.end_canvas_content(&inner);
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let ore_count = frame
            .segments
            .iter()
            .filter(|s| s.target == SegmentTarget::Ore)
            .count();
        assert_eq!(
            ore_count, 1,
            "independent ORE in inner canvas must commute past outer canvas and merge into 1 ORE batch"
        );
        assert_eq!(frame.segments[0].target, SegmentTarget::Ore);
    }

    // B. WAR hazard in the same canvas segment (overwriting `sh1` after `outer` already sampled `sh1`)
    //    must fall back to `flush_interleaved_ore` so both draws see their respective frames.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(256, 256);
        let sh1 = make_canvas(64, 64);
        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();

        let b1 = session.begin_independent_ore();
        record_ore_buf(&mut session);
        session.hoist_independent_ore(&sh1, b1);
        outer_r.draw_image(
            Some(sh1.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );

        let b2 = session.begin_independent_ore();
        record_ore_buf(&mut session);
        session.hoist_independent_ore(&sh1, b2);
        outer_r.draw_image(
            Some(sh1.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let ore_count = frame
            .segments
            .iter()
            .filter(|s| s.target == SegmentTarget::Ore)
            .count();
        let preserve_count = frame
            .segments
            .iter()
            .filter(|s| s.target == SegmentTarget::Canvas && s.preserve_contents)
            .count();
        assert_eq!(ore_count, 2, "WAR hazard must emit a second chronological ORE slice");
        assert_eq!(
            preserve_count, 1,
            "WAR hazard must split and preserve the open canvas before the second write"
        );
    }

    // C. Cross-canvas WAR hazard: `outer` already sampled `sh2`, so `inner` rewriting `sh2`
    //    must NOT commute ahead of `outer`.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(256, 256);
        let inner = make_canvas(128, 128);
        let sh1 = make_canvas(64, 64);
        let sh2 = make_canvas(64, 64);

        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        let b1 = session.begin_independent_ore();
        record_ore_buf(&mut session);
        session.hoist_independent_ore(&sh1, b1);
        outer_r.draw_image(
            Some(sh2.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        {
            let mut inner_r = session.begin_canvas_content(inner.clone(), 0).unwrap();
            let b2 = session.begin_independent_ore();
            record_ore_buf(&mut session);
            session.hoist_independent_ore(&sh2, b2);
            inner_r.draw_image(
                Some(sh2.borrow().render_image().as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
        }
        session.end_canvas_content(&inner);
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let targets: Vec<_> = frame.segments.iter().map(|s| s.target).collect();
        // Expect Ore(sh1) -> Canvas(outer reading old sh2) -> Ore(sh2) -> Canvas(inner reading new sh2) -> Canvas(outer empty)
        let first_outer = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Canvas && s.starts_frame)
            .unwrap();
        let second_ore = frame
            .segments
            .iter()
            .rposition(|s| s.target == SegmentTarget::Ore)
            .unwrap();
        assert!(
            second_ore > first_outer,
            "second ORE writing sh2 must remain AFTER outer canvas that sampled old sh2; segments={targets:?}"
        );
    }

    // D. RAW hazard defense-in-depth: if the ORE slice wraps the currently open canvas
    //    via `recordWrapCanvasImage`, `hoist_independent_ore` must fall back to splitting.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(256, 256);
        let sh_out = make_canvas(64, 64);
        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        let b = session.begin_independent_ore();
        {
            let info = nux_render_api::canvas_texture_info(&outer);
            let _ = session.ore_context.borrow_mut().recordWrapCanvasImage(info);
        }
        session.hoist_independent_ore(&sh_out, b);
        outer_r.draw_image(
            Some(sh_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let first_canvas = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Canvas && s.starts_frame)
            .unwrap();
        let ore_pos = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Ore)
            .unwrap();
        assert!(
            first_canvas < ore_pos,
            "ORE pass referencing the open canvas must NOT hoist ahead of that canvas"
        );
    }
}

#[test]
fn drawless_canvas_clear_defers_safely_and_skips_noop_preserve_splits() {
    use nux_ore_metal::types::{BufferDesc, BufferUsage};
    use nux_render_api::{Mat2D, PersistentFactory, PersistentFactoryContext, RecordingFactory};
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;

    let make_canvas = |w: u32, h: u32| -> RenderCanvasHandle {
        let img: Rc<dyn RenderImage> =
            Rc::from(NullFactory::new().decode_image(&[]).expect("null img"));
        Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img))))
    };
    let make_draw = |session: &mut DeferredSession| {
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        (
            session.make_render_path(raw, nux_render_api::FillRule::NonZero),
            session.make_render_paint(),
        )
    };

    struct InspectSink {
        factory: PersistentFactory<RecordingFactory>,
        events: Rc<RefCell<Vec<String>>>,
        clear_transforms: Rc<RefCell<Vec<Mat2D>>>,
        ore: OreContextHandle,
    }
    struct LogRenderer {
        inner: nux_render_api::RecordingRenderer,
        log: Rc<RefCell<Vec<Mat2D>>>,
    }
    impl Renderer for LogRenderer {
        fn save(&mut self) {
            self.inner.save();
        }
        fn restore(&mut self) {
            self.inner.restore();
        }
        fn transform(&mut self, m: Mat2D) {
            self.log.borrow_mut().push(m);
            self.inner.transform(m);
        }
        fn draw_path(
            &mut self,
            p: &dyn nux_render_api::RenderPath,
            paint: &dyn nux_render_api::RenderPaint,
        ) {
            self.inner.draw_path(p, paint);
        }
        fn clip_path(&mut self, p: &dyn nux_render_api::RenderPath) {
            self.inner.clip_path(p);
        }
        fn draw_image(
            &mut self,
            i: Option<&dyn RenderImage>,
            s: nux_render_api::ImageSampler,
            b: nux_render_api::BlendMode,
            o: f32,
        ) {
            self.inner.draw_image(i, s, b, o);
        }
        fn draw_image_mesh(
            &mut self,
            i: Option<&dyn RenderImage>,
            s: nux_render_api::ImageSampler,
            v: Option<&dyn nux_render_api::RenderBuffer>,
            uv: Option<&dyn nux_render_api::RenderBuffer>,
            idx: Option<&dyn nux_render_api::RenderBuffer>,
            vc: u32,
            ic: u32,
            b: nux_render_api::BlendMode,
            o: f32,
        ) {
            self.inner.draw_image_mesh(i, s, v, uv, idx, vc, ic, b, o);
        }
        fn modulate_opacity(&mut self, o: f32) {
            self.inner.modulate_opacity(o);
        }
    }
    impl DeferredFrameSink for InspectSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory.persistent_context().unwrap()
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            Some(Rc::clone(&self.ore))
        }
        fn begin_screen_frame(&mut self, _: u64) -> Option<RendererOwner> {
            self.events.borrow_mut().push("begin_screen".to_owned());
            Some(Rc::new(RefCell::new(
                Box::new(RecordingFactory::new().make_renderer()) as Box<dyn Renderer>,
            )))
        }
        fn begin_ore_frame(&mut self) {
            self.events.borrow_mut().push("begin_ore".to_owned());
        }
        fn end_ore_frame(&mut self) {
            self.events.borrow_mut().push("end_ore".to_owned());
        }
        fn begin_canvas_content(
            &mut self,
            _: RenderCanvasHandle,
            clear_color: u32,
        ) -> Option<RendererOwner> {
            self.events
                .borrow_mut()
                .push(format!("clear:{clear_color:#010x}"));
            Some(Rc::new(RefCell::new(Box::new(LogRenderer {
                inner: RecordingFactory::new().make_renderer(),
                log: Rc::clone(&self.clear_transforms),
            }) as Box<dyn Renderer>)))
        }
        fn begin_canvas_content_preserving(&mut self, _: RenderCanvasHandle) -> Option<RendererOwner> {
            self.events.borrow_mut().push("preserve".to_owned());
            Some(Rc::new(RefCell::new(
                Box::new(RecordingFactory::new().make_renderer()) as Box<dyn Renderer>,
            )))
        }
        fn end_canvas_content(&mut self) {
            self.events.borrow_mut().push("end_canvas".to_owned());
        }
    }

    struct ReplayStubOre {
        base: nux_ore_metal::context::Context,
    }
    impl ReplayStubOre {
        fn new() -> OreContextHandle {
            Rc::new(RefCell::new(Self {
                base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            }))
        }
    }
    impl ContextApi for ReplayStubOre {
        fn contextBase(&self) -> &nux_ore_metal::context::Context {
            &self.base
        }
        fn features(&self) -> Features {
            Features::default()
        }
        fn lastError(&self) -> String {
            String::new()
        }
        fn clearLastError(&self) {}
        fn setLastError(&self, _: &str) {}
        unsafe fn wrapRiveTexture(
            &mut self,
            _: *mut std::ffi::c_void,
            _: u32,
            _: u32,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makeBuffer(
            &mut self,
            _: &nux_ore_metal::types::BufferDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makeTexture(
            &mut self,
            _: &nux_ore_metal::types::TextureDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makeTextureViewImpl(
            &mut self,
            _: &nux_ore_metal::types::TextureViewDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makeSampler(
            &mut self,
            _: &nux_ore_metal::types::SamplerDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makeShaderModule(
            &mut self,
            _: &nux_ore_metal::types::ShaderModuleDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makeBindGroupLayout(
            &mut self,
            _: &nux_ore_metal::types::BindGroupLayoutDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makePipeline(
            &mut self,
            _: &nux_ore_metal::types::PipelineDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn makeBindGroup(
            &mut self,
            _: &nux_ore_metal::types::BindGroupDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn beginRenderPass(
            &mut self,
            _: &nux_ore_metal::types::RenderPassDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<Box<dyn nux_ore_metal::render_pass::RenderPassApi>> {
            None
        }
        fn beginFrame(&mut self, _: &nux_ore_metal::context::FrameDescriptor) {}
        fn endFrame(&mut self) {}
        fn waitForGPU(&mut self) {}
        unsafe fn wrapCanvasTexture(
            &mut self,
            _: *mut std::ffi::c_void,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        unsafe fn wrapCanvasSampleView(
            &mut self,
            _: nux_ore_metal::context::CanvasTextureInfo,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        unsafe fn wrapCanvasTextureInfo(
            &mut self,
            _: nux_ore_metal::context::CanvasTextureInfo,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            None
        }
        fn shaderTarget(&self) -> ShaderTarget {
            ShaderTarget::msl
        }
    }

    // A. Outer opens with transform (0 draws) -> inner draws -> ORE runs (not touching outer)
    //    -> outer draws. Outer's empty clear defers so outer runs 1 Clear (with exact clear_color
    //    and restored transform!) and 0 Preserves.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(128, 128);
        let inner = make_canvas(64, 64);
        let (path, paint) = make_draw(&mut session);
        let screen = session.screen_renderer(0);
        screen.borrow_mut().save();

        let mut outer_r = session.begin_canvas_content(outer.clone(), 0xFF11_2233).unwrap();
        outer_r.transform(Mat2D([3.0, 0.0, 0.0, 3.0, 5.0, 7.0]));
        {
            let mut inner_r = session.begin_canvas_content(inner.clone(), 0).unwrap();
            inner_r.draw_path(path.as_ref(), paint.as_ref());
        }
        session.end_canvas_content(&inner);
        {
            let mut ore = session.ore_context.borrow_mut();
            let _ = ore.makeBuffer(&BufferDesc {
                size: 64,
                usage: BufferUsage::uniform,
                data: None,
                immutable: false,
                label: None,
            });
        }
        session.flush_interleaved_ore();
        outer_r.draw_path(path.as_ref(), paint.as_ref());
        drop(outer_r);
        session.end_canvas_content(&outer);
        screen.borrow_mut().restore();

        let frame = take_frame(&mut session);
        let events = Rc::new(RefCell::new(Vec::new()));
        let clear_transforms = Rc::new(RefCell::new(Vec::new()));
        let mut sink = InspectSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            events: Rc::clone(&events),
            clear_transforms: Rc::clone(&clear_transforms),
            ore: ReplayStubOre::new(),
        };
        DeferredReplayer::default().replay_frame(&frame, &mut sink);
        assert_eq!(
            events.borrow().as_slice(),
            &[
                "clear:0x00000000",
                "end_canvas",
                "begin_ore",
                "end_ore",
                "clear:0xff112233",
                "end_canvas",
                "begin_screen",
            ],
            "drawless outer open must defer clear until its first draw, eliminating preserve"
        );
        assert_eq!(
            clear_transforms.borrow().as_slice(),
            &[Mat2D([3.0, 0.0, 0.0, 3.0, 5.0, 7.0])],
            "deferred clear must restore recorded capture transform"
        );
    }

    // B. Safety: empty canvas BEFORE an ORE pass that SAMPLES that canvas (e.g. backdrop-filter
    //    on an empty SceneTex) MUST still clear before ORE reads it.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let scene = make_canvas(128, 128);
        let (path, paint) = make_draw(&mut session);
        let screen = session.screen_renderer(0);
        screen.borrow_mut().save();

        {
            let mut r = session.begin_canvas_content(scene.clone(), 0xFFAA_BBCC).unwrap();
            r.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        }
        session.end_canvas_content(&scene);
        {
            let info = nux_render_api::canvas_texture_info(&scene);
            let _ = session.ore_context.borrow_mut().recordWrapCanvasImage(info);
        }
        session.flush_interleaved_ore();
        {
            let mut r = session.resume_canvas_content(scene.clone()).unwrap();
            r.draw_path(path.as_ref(), paint.as_ref());
        }
        session.end_canvas_content(&scene);
        screen.borrow_mut().restore();

        let frame = take_frame(&mut session);
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut sink = InspectSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            events: Rc::clone(&events),
            clear_transforms: Rc::new(RefCell::new(Vec::new())),
            ore: ReplayStubOre::new(),
        };
        DeferredReplayer::default().replay_frame(&frame, &mut sink);
        assert_eq!(
            events.borrow().as_slice(),
            &[
                "clear:0xffaabbcc",
                "end_canvas",
                "begin_ore",
                "end_ore",
                "preserve",
                "end_canvas",
                "begin_screen",
            ],
            "canvas sampled by ORE must still clear before ORE even when it has 0 draws"
        );
    }

    // C. Drawless middle `resume_canvas_content` (e.g. `draw_into_backdrop_root` with transform
    //    only before an immediate backdrop split) skips the no-op preserve pass completely.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let shared = make_canvas(128, 128);
        let (path, paint) = make_draw(&mut session);
        let screen = session.screen_renderer(0);
        screen.borrow_mut().save();

        {
            let mut r = session.begin_canvas_content(shared.clone(), 0).unwrap();
            r.draw_path(path.as_ref(), paint.as_ref());
        }
        session.end_canvas_content(&shared);
        // Upper layer resumes shared canvas, installs transform only (0 draws), then backdrop splits!
        {
            let mut r = session.resume_canvas_content(shared.clone()).unwrap();
            r.transform(Mat2D([2.0, 0.0, 0.0, 2.0, 0.0, 0.0]));
        }
        session.end_canvas_content(&shared);
        {
            let info = nux_render_api::canvas_texture_info(&shared);
            let _ = session.ore_context.borrow_mut().recordWrapCanvasImage(info);
        }
        session.flush_interleaved_ore();
        {
            let mut r = session.resume_canvas_content(shared.clone()).unwrap();
            r.draw_path(path.as_ref(), paint.as_ref());
        }
        session.end_canvas_content(&shared);
        screen.borrow_mut().restore();

        let frame = take_frame(&mut session);
        let events = Rc::new(RefCell::new(Vec::new()));
        let mut sink = InspectSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            events: Rc::clone(&events),
            clear_transforms: Rc::new(RefCell::new(Vec::new())),
            ore: ReplayStubOre::new(),
        };
        DeferredReplayer::default().replay_frame(&frame, &mut sink);
        assert_eq!(
            events.borrow().as_slice(),
            &[
                "clear:0x00000000",
                "end_canvas",
                "begin_ore",
                "end_ore",
                "preserve",
                "end_canvas",
                "begin_screen",
            ],
            "drawless middle resume_canvas_content must not trigger a redundant preserve pass"
        );
    }

    // D. Cross-frame persistent ORE handle safety: if Frame 0 keeps a wrapped view of `scene`
    //    alive across frames, Frame 1 must NOT defer `scene`'s drawless clear past an ORE pass.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let mut replayer = DeferredReplayer::default();
        let scene = make_canvas(128, 128);
        let (path, paint) = make_draw(&mut session);

        // Frame 0: wrap `scene` and keep the DeferredTextureView alive into Frame 1!
        let retained_view = {
            let info = nux_render_api::canvas_texture_info(&scene);
            unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                .expect("wrapped view")
        };
        session.flush_interleaved_ore();
        let frame0 = take_frame(&mut session);
        let events0 = Rc::new(RefCell::new(Vec::new()));
        let mut sink0 = InspectSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            events: Rc::clone(&events0),
            clear_transforms: Rc::new(RefCell::new(Vec::new())),
            ore: ReplayStubOre::new(),
        };
        replayer.replay_frame(&frame0, &mut sink0);

        // Frame 1: `scene` opens with 0 draws -> ORE runs a render pass using retained_view -> `scene` draws.
        {
            let mut r = session.begin_canvas_content(scene.clone(), 0xFF33_4455).unwrap();
            r.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        }
        session.end_canvas_content(&scene);
        {
            let mut ore = session.ore_context.borrow_mut();
            let mut desc = nux_ore_metal::types::RenderPassDesc::default();
            desc.colorCount = 1;
            desc.colorAttachments[0].view = Some(&retained_view);
            if let Some(mut pass) = ore.beginRenderPass(&desc, None) {
                pass.finish();
            }
        }
        session.flush_interleaved_ore();
        {
            let mut r = session.resume_canvas_content(scene.clone()).unwrap();
            r.draw_path(path.as_ref(), paint.as_ref());
        }
        session.end_canvas_content(&scene);
        drop(retained_view);

        let frame1 = take_frame(&mut session);
        let events1 = Rc::new(RefCell::new(Vec::new()));
        let mut sink1 = InspectSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            events: Rc::clone(&events1),
            clear_transforms: Rc::new(RefCell::new(Vec::new())),
            ore: ReplayStubOre::new(),
        };
        replayer.replay_frame(&frame1, &mut sink1);
        assert_eq!(
            events1.borrow().as_slice(),
            &[
                "clear:0xff334455",
                "end_canvas",
                "begin_ore",
                "end_ore",
                "preserve",
                "end_canvas",
                "begin_screen",
            ],
            "cross-frame persistent ORE canvas handle must prevent deferring clear past ORE render pass"
        );
    }

    // E. Bind-group-retained canvas view safety (even AFTER original wrapped view is destroyed!):
    //    Frame 0 wraps `scene`, binds it into `bg`, and drops the view handle so Frame 1 drains
    //    `destroyResource(view)` before Frame 1 draws. `bg` still retains the GPU view in Metal;
    //    Frame 1 must NOT defer `scene`'s drawless clear past an ORE pass calling `setBindGroup(bg)`.
    {
        use nux_ore_metal::types::{
            BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingKind, RenderPassDesc,
            StageVisibility, TexEntry,
        };
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let mut replayer = DeferredReplayer::default();
        let scene = make_canvas(128, 128);
        let scratch = make_canvas(64, 64);
        let (path, paint) = make_draw(&mut session);

        let (retained_bg, retained_layout, scratch_view) = {
            let scene_view = {
                let info = nux_render_api::canvas_texture_info(&scene);
                unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                    .expect("wrapped scene view")
            };
            let scratch_view = {
                let info = nux_render_api::canvas_texture_info(&scratch);
                unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                    .expect("wrapped scratch view")
            };
            let mut ore = session.ore_context.borrow_mut();
            let entry = BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..Default::default()
            };
            let layout = ore
                .makeBindGroupLayout(&BindGroupLayoutDesc {
                    groupIndex: 0,
                    entries: Some(&[entry]),
                    entryCount: 1,
                    label: None,
                })
                .expect("bgl");
            let tex = [TexEntry {
                slot: 0,
                view: Some(&scene_view),
            }];
            let bg = ore
                .makeBindGroup(&BindGroupDesc {
                    layout: Some(&layout),
                    textures: &tex,
                    textureCount: 1,
                    ..Default::default()
                })
                .expect("bg");
            // Drop `scene_view` immediately while retaining `bg`!
            drop(scene_view);
            (bg, layout, scratch_view)
        };
        session.flush_interleaved_ore();
        let frame0 = take_frame(&mut session);
        let events0 = Rc::new(RefCell::new(Vec::new()));
        let mut sink0 = InspectSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            events: Rc::clone(&events0),
            clear_transforms: Rc::new(RefCell::new(Vec::new())),
            ore: ReplayStubOre::new(),
        };
        replayer.replay_frame(&frame0, &mut sink0);

        // Frame 1: `reset_frame()` has queued `destroyResource(scene_view)` at byte 0 of Frame 1!
        // Open `scene` drawless -> ORE runs render pass targeting `scratch` with `setBindGroup(retained_bg)`
        // -> `scene` draws. Even though `scene_view` was destroyed, `retained_bg` still samples `scene`!
        {
            let mut r = session.begin_canvas_content(scene.clone(), 0xFF77_8899).unwrap();
            r.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]));
        }
        session.end_canvas_content(&scene);
        {
            let mut ore = session.ore_context.borrow_mut();
            let mut desc = RenderPassDesc::default();
            desc.colorCount = 1;
            desc.colorAttachments[0].view = Some(&scratch_view);
            if let Some(mut pass) = ore.beginRenderPass(&desc, None) {
                pass.setBindGroup(0, Some(&retained_bg), None, 0);
                pass.finish();
            }
        }
        session.flush_interleaved_ore();
        {
            let mut r = session.resume_canvas_content(scene.clone()).unwrap();
            r.draw_path(path.as_ref(), paint.as_ref());
        }
        session.end_canvas_content(&scene);
        drop((retained_bg, retained_layout, scratch_view));

        let frame1 = take_frame(&mut session);
        let events1 = Rc::new(RefCell::new(Vec::new()));
        let mut sink1 = InspectSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            events: Rc::clone(&events1),
            clear_transforms: Rc::new(RefCell::new(Vec::new())),
            ore: ReplayStubOre::new(),
        };
        replayer.replay_frame(&frame1, &mut sink1);
        assert_eq!(
            events1.borrow().as_slice(),
            &[
                "clear:0xff778899",
                "end_canvas",
                "begin_ore",
                "end_ore",
                "preserve",
                "end_canvas",
                "begin_screen",
            ],
            "bind group retaining a canvas view after the original view handle is destroyed must block drawless clear deferral"
        );
    }
}

#[test]
fn hoist_rejects_unrelated_unflushed_mid_canvas_ore_and_retained_bind_group_cross_canvas_hazards() {
    use nux_ore_metal::types::{
        BindGroupDesc, BindGroupLayoutDesc, BindGroupLayoutEntry, BindingKind, BufferDesc,
        BufferUsage, RenderPassDesc, StageVisibility, TexEntry,
    };
    use nux_render_api::{BlendMode, ImageSampler};
    use nux_renderer::deferred::cmd::deferred_replayer::take_frame;
    use nux_renderer::deferred::cmd::deferred_session::SegmentTarget;

    let make_canvas = |w: u32, h: u32| -> RenderCanvasHandle {
        let img: Rc<dyn RenderImage> =
            Rc::from(NullFactory::new().decode_image(&[]).expect("null img"));
        Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img))))
    };

    // 1. Finding 1 regression: Open canvas `outer` samples `canvas_x`, then an unrelated
    //    unflushed ORE pass clears `canvas_x` via a retained view (created in Frame 0), then
    //    an independent producer `canvas_y` calls `hoist_independent_ore`.
    //    Because `[active_ore_start .. ore_begin]` contains non-destroy commands, hoisting
    //    MUST fall back to chronological `flush_interleaved_ore` so `outer` samples original
    //    `canvas_x` BEFORE the clear runs!
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(128, 128);
        let canvas_x = make_canvas(64, 64);
        let canvas_y = make_canvas(64, 64);

        // Frame 0: retain a colorView for `canvas_x`.
        let retained_x_view = {
            let info = nux_render_api::canvas_texture_info(&canvas_x);
            unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                .expect("wrapped canvas_x view")
        };
        let _frame0 = take_frame(&mut session);

        // Frame 1: open `outer`, sample `canvas_x`, record unflushed clear of `canvas_x`,
        // then record independent producer `canvas_y`.
        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        outer_r.draw_image(
            Some(canvas_x.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        // Unflushed mid-canvas pass clearing `canvas_x` via `retained_x_view` (no new wrapCanvasView!).
        {
            let mut ore = session.ore_context.borrow_mut();
            let mut desc = RenderPassDesc::default();
            desc.colorCount = 1;
            desc.colorAttachments[0].view = Some(&retained_x_view);
            if let Some(mut pass) = ore.beginRenderPass(&desc, None) {
                pass.finish();
            }
        }
        // Independent producer `canvas_y`:
        let ore_begin = session.begin_independent_ore();
        {
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
        }
        session.hoist_independent_ore(&canvas_y, ore_begin);
        outer_r.draw_image(
            Some(canvas_y.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);
        drop(retained_x_view);

        let frame1 = take_frame(&mut session);
        let first_outer = frame1
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Canvas && s.starts_frame)
            .expect("initial outer canvas segment");
        let ore_pos = frame1
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Ore)
            .expect("ore segment");
        assert!(
            first_outer < ore_pos,
            "unrelated unflushed mid-canvas ORE prefix must NOT be hoisted ahead of the open canvas; segments={:?}",
            frame1.segments
        );
    }

    // 2. Finding 2 regression: Frame 0 wraps `canvas_a` and binds it into `bg_a`, then drops
    //    `view_a`. Frame 1 runs an earlier ORE batch, draws `canvas_a`, opens `canvas_b`, and
    //    records an ORE pass inside `canvas_b` that calls `setBindGroup(bg_a)` (no new
    //    wrapCanvasView/makeBindGroup). Cross-canvas commutation MUST NOT move that pass ahead
    //    of `canvas_a`!
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let canvas_a = make_canvas(64, 64);
        let canvas_b = make_canvas(64, 64);
        let prod_out = make_canvas(64, 64);
        let pre_out = make_canvas(64, 64);

        let (bg_a, bgl_a, prod_view) = {
            let view_a = {
                let info = nux_render_api::canvas_texture_info(&canvas_a);
                unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                    .expect("view_a")
            };
            let prod_view = {
                let info = nux_render_api::canvas_texture_info(&prod_out);
                unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                    .expect("prod_view")
            };
            let mut ore = session.ore_context.borrow_mut();
            let entry = BindGroupLayoutEntry {
                binding: 0,
                kind: BindingKind::sampledTexture,
                visibility: StageVisibility {
                    mask: StageVisibility::kFragment,
                },
                ..Default::default()
            };
            let bgl = ore
                .makeBindGroupLayout(&BindGroupLayoutDesc {
                    groupIndex: 0,
                    entries: Some(&[entry]),
                    entryCount: 1,
                    label: None,
                })
                .expect("bgl");
            let tex = [TexEntry {
                slot: 0,
                view: Some(&view_a),
            }];
            let bg = ore
                .makeBindGroup(&BindGroupDesc {
                    layout: Some(&bgl),
                    textures: &tex,
                    textureCount: 1,
                    ..Default::default()
                })
                .expect("bg_a");
            drop(view_a);
            (bg, bgl, prod_view)
        };
        let _frame0 = take_frame(&mut session);

        // Frame 1:
        // (i) Canvas A opens, hoists an unrelated `pre_out` pass (creating `prev_ore_idx`),
        //     and closes Canvas A.
        let mut a_r = session.begin_canvas_content(canvas_a.clone(), 0).unwrap();
        let b0 = session.begin_independent_ore();
        {
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
        }
        session.hoist_independent_ore(&pre_out, b0);
        a_r.draw_image(
            Some(pre_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(a_r);
        session.end_canvas_content(&canvas_a);

        // (ii) Canvas B opens; producer inside B uses `bg_a` (sampling Canvas A via retained bind group!).
        let mut b_r = session.begin_canvas_content(canvas_b.clone(), 0).unwrap();
        let b1 = session.begin_independent_ore();
        {
            let mut ore = session.ore_context.borrow_mut();
            let mut desc = RenderPassDesc::default();
            desc.colorCount = 1;
            desc.colorAttachments[0].view = Some(&prod_view);
            if let Some(mut pass) = ore.beginRenderPass(&desc, None) {
                pass.setBindGroup(0, Some(&bg_a), None, 0);
                pass.finish();
            }
        }
        session.hoist_independent_ore(&prod_out, b1);
        b_r.draw_image(
            Some(prod_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(b_r);
        session.end_canvas_content(&canvas_b);
        drop((bg_a, bgl_a, prod_view));

        let frame1 = take_frame(&mut session);
        let ore_positions: Vec<usize> = frame1
            .segments
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (s.target == SegmentTarget::Ore).then_some(i))
            .collect();
        let canvas_positions: Vec<usize> = frame1
            .segments
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (s.target == SegmentTarget::Canvas).then_some(i))
            .collect();
        assert_eq!(
            ore_positions.len(),
            2,
            "producer sampling Canvas A via retained bind group must NOT commute ahead of Canvas A; segments={:?}",
            frame1.segments
        );
        assert!(
            canvas_positions[0] < ore_positions[1] && ore_positions[1] < canvas_positions[1],
            "second ORE pass must stay strictly AFTER Canvas A and BEFORE Canvas B; segments={:?}",
            frame1.segments
        );
    }

    // 3. Finding 4 regression: Incremental sampled-canvas tracking handles hundreds of
    //    independent producers without rescanning and still catches a WAR conflict accurately.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(256, 256);
        let war_target = make_canvas(32, 32);
        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();

        let mut targets = Vec::with_capacity(400);
        for i in 0..400 {
            let t = make_canvas(16, 16);
            let ore_begin = session.begin_independent_ore();
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
            session.hoist_independent_ore(&t, ore_begin);
            outer_r.draw_image(
                Some(t.borrow().render_image().as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            if i == 200 {
                outer_r.draw_image(
                    Some(war_target.borrow().render_image().as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    BlendMode::SrcOver,
                    1.0,
                );
            }
            targets.push(t);
        }
        // Now overwrite `war_target` (which was sampled at i == 200): MUST trigger WAR flush!
        let war_begin = session.begin_independent_ore();
        let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
            size: 16,
            usage: BufferUsage::uniform,
            immutable: false,
            data: None,
            label: None,
        });
        session.hoist_independent_ore(&war_target, war_begin);
        outer_r.draw_image(
            Some(war_target.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let ore_count = frame
            .segments
            .iter()
            .filter(|s| s.target == SegmentTarget::Ore)
            .count();
        let preserve_count = frame
            .segments
            .iter()
            .filter(|s| s.target == SegmentTarget::Canvas && s.preserve_contents)
            .count();
        assert_eq!(
            ore_count, 2,
            "400 independent producers should merge into 1 hoisted ORE slice plus 1 WAR-flushed slice"
        );
        assert_eq!(
            preserve_count, 1,
            "only the WAR-conflicting producer should split the open canvas"
        );
    }
}

#[test]
fn hoist_and_defer_handle_nested_ore_passes_pending_prefix_retained_paints_and_real_handles() {
    use nux_ore_metal::types::{
        BufferDesc, BufferUsage, RenderPassDesc,
    };
    use nux_render_api::{
        BlendMode, ImageSampler, Mat2D, PersistentFactory, PersistentFactoryContext,
        RecordingFactory,
    };
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::deferred_session::SegmentTarget;
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;

    let make_canvas = |w: u32, h: u32| -> RenderCanvasHandle {
        let img: Rc<dyn RenderImage> =
            Rc::from(NullFactory::new().decode_image(&[]).expect("null img"));
        Rc::new(RefCell::new(Box::new(DummyCanvas(w, h, img))))
    };

    // 1. Round 2 Finding 1 regression: Enclosing ORE pass + nested pass (`hoistNestedRenderPass`)
    //    must NEVER panic or split an unfinished pass when `begin_independent_ore` /
    //    `hoist_independent_ore` are invoked while `hasOpenRenderPasses()` is true!
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(128, 128);
        let nested_out = make_canvas(64, 64);
        let later_out = make_canvas(64, 64);

        let outer_view = {
            let info = nux_render_api::canvas_texture_info(&outer);
            unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                .expect("outer_view")
        };
        let nested_view = {
            let info = nux_render_api::canvas_texture_info(&nested_out);
            unsafe { session.ore_context.borrow_mut().wrapCanvasTextureInfo(info) }
                .expect("nested_view")
        };

        // Open an enclosing ORE render pass FIRST.
        let mut enclosing_pass = {
            let mut desc = RenderPassDesc::default();
            desc.colorCount = 1;
            desc.colorAttachments[0].view = Some(&outer_view);
            session
                .ore_context
                .borrow_mut()
                .beginRenderPass(&desc, None)
                .expect("enclosing pass")
        };

        // Open an offscreen canvas while the enclosing pass is open (`active_ore_start == None`).
        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        let nested_begin = session.begin_independent_ore();
        assert_eq!(
            nested_begin, None,
            "begin_independent_ore must return None while an enclosing ORE pass is open"
        );
        // Open and finish a nested pass -> triggers `hoistNestedRenderPass`!
        {
            let mut desc = RenderPassDesc::default();
            desc.colorCount = 1;
            desc.colorAttachments[0].view = Some(&nested_view);
            let mut inner = session
                .ore_context
                .borrow_mut()
                .beginRenderPass(&desc, None)
                .expect("nested pass");
            inner.finish();
        }
        // Calling hoist while enclosing pass is still open MUST flush ONLY the completed
        // nested pass prefix (which `hoistNestedRenderPass` moved ahead of `enclosing_pass`)
        // so `outer_r.draw_image(nested_out)` observes `nested_out` BEFORE `enclosing_pass`
        // finishes, WITHOUT splitting the unfinished enclosing pass!
        session.hoist_independent_ore(&nested_out, nested_begin);
        let ore_segs_mid: Vec<_> = session
            .recorded_segments()
            .into_iter()
            .filter(|s| s.target == SegmentTarget::Ore)
            .collect();
        assert_eq!(
            ore_segs_mid.len(),
            1,
            "completed nested pass must be synchronized before canvas draw even while enclosing pass is open"
        );
        // Verify the flushed ORE slice has balanced beginRenderPass/finish (did NOT split enclosing pass!).
        {
            use nux_ore_metal::ore_cmd::{
                ore_command_buffer::OreCommandReader,
                ore_commands::{CommandType, ore_payload_size_of},
            };
            let stream = session.ore_context.borrow().stream();
            let stream = stream.borrow();
            let bytes = stream.command_bytes();
            let slice = &bytes[ore_segs_mid[0].begin as usize..ore_segs_mid[0].end as usize];
            let mut reader = OreCommandReader::new(slice, &[]);
            let mut depth = 0i32;
            let mut passes = 0usize;
            while let Some(kind) = reader.next::<CommandType>() {
                if kind == CommandType::beginRenderPass {
                    depth += 1;
                    passes += 1;
                } else if kind == CommandType::finish {
                    depth -= 1;
                }
                reader.skip(ore_payload_size_of(kind));
            }
            assert_eq!(passes, 1, "exactly the completed nested pass should be in the flushed slice");
            assert_eq!(depth, 0, "flushed ORE slice must not split the unfinished enclosing pass");
            assert!(
                (ore_segs_mid[0].end as usize) < bytes.len(),
                "unfinished enclosing pass bytes must remain after the flushed prefix"
            );
        }
        // Composite `nested_out` into `outer` BEFORE `enclosing_pass.finish()`!
        outer_r.draw_image(
            Some(nested_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        enclosing_pass.finish();

        // Now that the enclosing pass is closed, a subsequent producer in the same canvas
        // (whose `active_ore_start` was `None`) safely falls back to `flush_interleaved_ore`
        // without slicing at any shifted offset!
        let later_begin = session.begin_independent_ore();
        assert!(later_begin.is_some());
        {
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
        }
        session.hoist_independent_ore(&later_out, later_begin);
        outer_r.draw_image(
            Some(later_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);
        drop((outer_view, nested_view));
        let frame = take_frame(&mut session);
        assert!(
            frame
                .segments
                .iter()
                .any(|s| s.target == SegmentTarget::Ore),
            "post-enclosing pass flush should emit a valid ORE segment without panicking"
        );
    }

    // 2. Round 2 Finding 2 regression: Unflushed pending ORE pass recorded BEFORE canvas A opens
    //    that samples canvas A must NOT be hoisted ahead of canvas A when an independent producer B
    //    runs inside A!
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let canvas_a = make_canvas(128, 128);
        let canvas_b = make_canvas(64, 64);

        // Unflushed ORE pass sampling `canvas_a` recorded BEFORE `canvas_a` opens.
        {
            let info = nux_render_api::canvas_texture_info(&canvas_a);
            let _ = session.ore_context.borrow_mut().recordWrapCanvasImage(info);
        }

        let mut a_r = session.begin_canvas_content(canvas_a.clone(), 0).unwrap();
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        let path = session.make_render_path(raw, nux_render_api::FillRule::NonZero);
        let paint = session.make_render_paint();
        a_r.draw_path(path.as_ref(), paint.as_ref());

        // Independent producer B inside A:
        let ore_begin = session.begin_independent_ore();
        {
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
        }
        session.hoist_independent_ore(&canvas_b, ore_begin);
        a_r.draw_image(
            Some(canvas_b.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(a_r);
        session.end_canvas_content(&canvas_a);

        let frame = take_frame(&mut session);
        let first_a = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Canvas && s.starts_frame)
            .expect("canvas A clear segment");
        let ore_pos = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Ore)
            .expect("ore segment");
        assert!(
            first_a < ore_pos,
            "pending pre-canvas ORE prefix sampling canvas A must NOT be hoisted ahead of A; segments={:?}",
            frame.segments
        );
    }

    // 3. Round 2 Finding 3 regression: Retained `DeferredRenderPaint` whose `modulated_image`
    //    bound `canvas_a` in Frame 0 is drawn into `canvas_b` in Frame 1 (where `canvas_b` takes
    //    per-frame ID 0 and `canvas_a` gets a different ID!) WITHOUT calling `modulated_image`
    //    again. A subsequent ORE write to `canvas_a` MUST detect the WAR hazard!
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let canvas_a = make_canvas(64, 64);
        let canvas_b = make_canvas(64, 64);
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        let path = session.make_render_path(raw, nux_render_api::FillRule::NonZero);
        let mut paint = session.make_render_paint();

        // Frame 0: bind `canvas_a` onto `paint` (gets per-frame foreign ID 0).
        paint.modulated_image(
            Some(canvas_a.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            Mat2D::IDENTITY,
        );
        let _frame0 = take_frame(&mut session);

        // Frame 1: `canvas_b` registers FIRST (takes per-frame ID 0!), then draws `path` with
        // retained `paint` (sampling `canvas_a`!). Then ORE writes a new version of `canvas_a`.
        let mut b_r = session.begin_canvas_content(canvas_b.clone(), 0).unwrap();
        b_r.draw_path(path.as_ref(), paint.as_ref());
        let ore_begin = session.begin_independent_ore();
        {
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
        }
        session.hoist_independent_ore(&canvas_a, ore_begin);
        b_r.draw_image(
            Some(canvas_a.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(b_r);
        session.end_canvas_content(&canvas_b);

        let frame1 = take_frame(&mut session);
        let first_b = frame1
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Canvas && s.starts_frame)
            .expect("canvas B initial segment");
        let ore_pos = frame1
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Ore)
            .expect("ore segment");
        assert!(
            first_b < ore_pos,
            "retained cross-frame paint sampling canvas A must trigger WAR flush instead of hoisting A ahead of B; segments={:?}",
            frame1.segments
        );
    }

    // 4. Round 2 Finding 5 regression: Hundreds of non-resuming drawless canvases with a trailing
    //    ORE marker replay cleanly without deferring any clear (O(N) fast path).
    {
        struct CountingSink {
            factory: PersistentFactory<RecordingFactory>,
            clears: usize,
            preserves: usize,
        }
        impl DeferredFrameSink for CountingSink {
            fn factory(&mut self) -> PersistentFactoryContext {
                self.factory.persistent_context().expect("ctx")
            }
            fn render_context(&mut self) -> Option<PersistentFactoryContext> {
                self.factory.persistent_context()
            }
            fn begin_screen_frame(&mut self, _: u64) -> Option<RendererOwner> {
                Some(Rc::new(RefCell::new(
                    Box::new(self.factory.borrow().make_renderer()) as Box<dyn Renderer>,
                )))
            }
            fn begin_canvas_content(&mut self, _: RenderCanvasHandle, _: u32) -> Option<RendererOwner> {
                self.clears += 1;
                Some(Rc::new(RefCell::new(
                    Box::new(self.factory.borrow().make_renderer()) as Box<dyn Renderer>,
                )))
            }
            fn begin_canvas_content_preserving(&mut self, _: RenderCanvasHandle) -> Option<RendererOwner> {
                self.preserves += 1;
                Some(Rc::new(RefCell::new(
                    Box::new(self.factory.borrow().make_renderer()) as Box<dyn Renderer>,
                )))
            }
        }
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let mut canvases = Vec::with_capacity(200);
        for _ in 0..200 {
            let c = make_canvas(16, 16);
            {
                let _r = session.begin_canvas_content(c.clone(), 0xFF00_0000).unwrap();
            }
            session.end_canvas_content(&c);
            canvases.push(c);
        }
        {
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
        }
        session.flush_interleaved_ore();
        let frame = take_frame(&mut session);
        let mut sink = CountingSink {
            factory: PersistentFactory::new(RecordingFactory::new()),
            clears: 0,
            preserves: 0,
        };
        DeferredReplayer::default().replay_frame(&frame, &mut sink);
        assert_eq!(sink.clears, 200);
        assert_eq!(sink.preserves, 0);
    }

    // 5. Round 2 Finding 4 regression: An ORE slice referencing an imported `REAL_RESOURCE_FLAG`
    //    bind group handle must be treated as an unknown dependency, blocking hoisting ahead of
    //    an open offscreen canvas.
    {
        use nux_ore_metal::ore_cmd::{
            ore_commands::{CommandType, SetBindGroupCmd},
            ore_handle::REAL_RESOURCE_FLAG,
        };
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(128, 128);
        let sh_out = make_canvas(64, 64);

        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        let path = session.make_render_path(raw, nux_render_api::FillRule::NonZero);
        let paint = session.make_render_paint();
        outer_r.draw_path(path.as_ref(), paint.as_ref());

        let ore_begin = session.begin_independent_ore();
        {
            let stream = session.ore_context.borrow().stream();
            stream.borrow_mut().append(
                CommandType::setBindGroup,
                &SetBindGroupCmd {
                    groupIndex: 0,
                    bindGroup: REAL_RESOURCE_FLAG | 1,
                    ..Default::default()
                },
            );
        }
        session.hoist_independent_ore(&sh_out, ore_begin);
        outer_r.draw_image(
            Some(sh_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let first_outer = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Canvas && s.starts_frame)
            .expect("outer clear segment");
        let ore_pos = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Ore)
            .expect("ore segment");
        assert!(
            first_outer < ore_pos,
            "imported REAL_RESOURCE_FLAG handle must conservatively block hoisting ahead of open canvas; segments={:?}",
            frame.segments
        );
    }

    // 6. Round 3 Finding 2 regression: When `canvas_stack` is non-empty and a retained screen
    //    renderer temporarily switches routing to Screen, an independent producer recorded
    //    before the open canvas next draws MUST establish an explicit ORE boundary before the
    //    resumed canvas segment.
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(128, 128);
        let sh_out = make_canvas(64, 64);
        let screen = session.screen_renderer(0);
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        let path = session.make_render_path(raw, nux_render_api::FillRule::NonZero);
        let paint = session.make_render_paint();

        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        outer_r.draw_path(path.as_ref(), paint.as_ref());
        // Retained screen renderer draws -> switches active route to Screen while `outer` is still on `canvas_stack`!
        screen.borrow_mut().draw_path(path.as_ref(), paint.as_ref());
        // Independent producer runs while active route is Screen, BEFORE `outer_r` composites it:
        let ore_begin = session.begin_independent_ore();
        {
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
        }
        session.hoist_independent_ore(&sh_out, ore_begin);
        // `outer_r` composites `sh_out` -> routes back to `outer` canvas!
        outer_r.draw_image(
            Some(sh_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let ore_pos = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Ore)
            .expect("producer must emit an explicit ORE segment while canvas_stack is non-empty");
        let last_canvas = frame
            .segments
            .iter()
            .rposition(|s| s.target == SegmentTarget::Canvas)
            .expect("resumed canvas segment");
        assert!(
            ore_pos < last_canvas,
            "ORE producer must execute BEFORE the resumed canvas segment that composites it; segments={:?}",
            frame.segments
        );
    }

    // 7. Round 3 Finding 3 regression: `makeTextureView` derived from an imported
    //    `REAL_RESOURCE_FLAG` texture must propagate `UnknownCanvas` to bind groups/passes
    //    that consume that local view handle.
    {
        use nux_ore_metal::ore_cmd::{
            ore_commands::{BeginRenderPassCmd, ColorAttachmentPOD, CommandType, MakeResourcePOD},
            ore_handle::REAL_RESOURCE_FLAG,
            ore_resource_commands::TextureViewDescPOD,
        };
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let outer = make_canvas(128, 128);
        let sh_out = make_canvas(64, 64);

        let mut outer_r = session.begin_canvas_content(outer.clone(), 0).unwrap();
        let mut raw = nux_render_api::RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        let path = session.make_render_path(raw, nux_render_api::FillRule::NonZero);
        let paint = session.make_render_paint();
        outer_r.draw_path(path.as_ref(), paint.as_ref());

        let ore_begin = session.begin_independent_ore();
        {
            let stream = session.ore_context.borrow().stream();
            let mut s = stream.borrow_mut();
            let local_view_id = 999u32;
            s.appendOpcode(CommandType::makeTextureView);
            s.appendPayload(&MakeResourcePOD {
                id: local_view_id,
                generation: 1,
            });
            s.appendPayload(&TextureViewDescPOD {
                texture: REAL_RESOURCE_FLAG | 7,
                ..Default::default()
            });
            let mut pass = BeginRenderPassCmd {
                colorCount: 1,
                ..Default::default()
            };
            pass.colors[0] = ColorAttachmentPOD {
                view: local_view_id,
                ..Default::default()
            };
            s.append(CommandType::beginRenderPass, &pass);
            s.appendOpcode(CommandType::finish);
        }
        session.hoist_independent_ore(&sh_out, ore_begin);
        outer_r.draw_image(
            Some(sh_out.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(outer_r);
        session.end_canvas_content(&outer);

        let frame = take_frame(&mut session);
        let first_outer = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Canvas && s.starts_frame)
            .expect("outer clear segment");
        let ore_pos = frame
            .segments
            .iter()
            .position(|s| s.target == SegmentTarget::Ore)
            .expect("ore segment");
        assert!(
            first_outer < ore_pos,
            "makeTextureView of imported REAL_RESOURCE_FLAG texture must conservatively block hoisting; segments={:?}",
            frame.segments
        );
    }

    // 8. Round 3 Finding 4 regression: Retained cross-frame `DeferredRenderPaint` drawn
    //    BEFORE and AFTER a mutation (`ResourceNewVersion`) when another canvas occupies
    //    Frame 0's old foreign slot must keep binding the original canvas image on replay!
    {
        use nux_render_api::{
            FillRule, RawPath, RenderBuffer, RenderPaint, RenderPath, RenderPaintStyle,
            RenderShader, StrokeCap, StrokeJoin, StrokePosition,
        };
        struct InspectPaint {
            bound_img: Option<usize>,
        }
        impl RenderPaint for InspectPaint {
            fn style(&mut self, _: RenderPaintStyle) {}
            fn color(&mut self, _: u32) {}
            fn thickness(&mut self, _: f32) {}
            fn join(&mut self, _: StrokeJoin) {}
            fn cap(&mut self, _: StrokeCap) {}
            fn stroke_position(&mut self, _: StrokePosition) {}
            fn feather(&mut self, _: f32) {}
            fn additiveness(&mut self, _: f32) {}
            fn blend_mode(&mut self, _: BlendMode) {}
            fn shader(&mut self, _: Option<&dyn RenderShader>) {}
            fn shader_transform(&mut self, _: Mat2D) {}
            fn modulated_image(
                &mut self,
                image: Option<&dyn RenderImage>,
                _: ImageSampler,
                _: Mat2D,
            ) {
                self.bound_img = image.map(|img| img.image_identity());
            }
            fn invalidate_stroke(&mut self) {}
            fn as_any(&self) -> &dyn std::any::Any {
                self
            }
        }
        struct InspectFactory(NullFactory);
        impl Factory for InspectFactory {
            fn make_render_buffer(
                &mut self,
                t: nux_render_api::RenderBufferType,
                f: nux_render_api::RenderBufferFlags,
                s: usize,
            ) -> Box<dyn RenderBuffer> {
                self.0.make_render_buffer(t, f, s)
            }
            fn make_linear_gradient(
                &mut self,
                sx: f32,
                sy: f32,
                ex: f32,
                ey: f32,
                c: &[u32],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.0.make_linear_gradient(sx, sy, ex, ey, c, s)
            }
            fn make_radial_gradient(
                &mut self,
                cx: f32,
                cy: f32,
                r: f32,
                c: &[u32],
                s: &[f32],
            ) -> Box<dyn RenderShader> {
                self.0.make_radial_gradient(cx, cy, r, c, s)
            }
            fn make_render_path(&mut self, r: RawPath, f: FillRule) -> Box<dyn RenderPath> {
                self.0.make_render_path(r, f)
            }
            fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
                self.0.make_empty_render_path()
            }
            fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
                Box::new(InspectPaint { bound_img: None })
            }
            fn decode_image(
                &mut self,
                b: &[u8],
            ) -> Result<Box<dyn RenderImage>, nux_render_api::ImageDecodeError> {
                self.0.decode_image(b)
            }
        }
        struct CapturePaintImagesSink {
            factory: PersistentFactory<InspectFactory>,
            bound_identities: Rc<RefCell<Vec<usize>>>,
        }
        struct PaintInspectRenderer(Rc<RefCell<Vec<usize>>>);
        impl Renderer for PaintInspectRenderer {
            fn save(&mut self) {}
            fn restore(&mut self) {}
            fn transform(&mut self, _: Mat2D) {}
            fn clip_path(&mut self, _: &dyn RenderPath) {}
            fn modulate_opacity(&mut self, _: f32) {}
            fn draw_path(&mut self, _: &dyn RenderPath, paint: &dyn RenderPaint) {
                if let Some(insp) = paint.as_any().downcast_ref::<InspectPaint>() {
                    if let Some(id) = insp.bound_img {
                        self.0.borrow_mut().push(id);
                    }
                }
            }
            fn draw_image(
                &mut self,
                _: Option<&dyn RenderImage>,
                _: ImageSampler,
                _: BlendMode,
                _: f32,
            ) {
            }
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
        impl DeferredFrameSink for CapturePaintImagesSink {
            fn factory(&mut self) -> PersistentFactoryContext {
                self.factory.persistent_context().expect("ctx")
            }
            fn render_context(&mut self) -> Option<PersistentFactoryContext> {
                self.factory.persistent_context()
            }
            fn begin_screen_frame(&mut self, _: u64) -> Option<RendererOwner> {
                Some(Rc::new(RefCell::new(
                    Box::new(PaintInspectRenderer(Rc::clone(&self.bound_identities)))
                        as Box<dyn Renderer>,
                )))
            }
            fn begin_canvas_content(&mut self, _: RenderCanvasHandle, _: u32) -> Option<RendererOwner> {
                Some(Rc::new(RefCell::new(
                    Box::new(PaintInspectRenderer(Rc::clone(&self.bound_identities)))
                        as Box<dyn Renderer>,
                )))
            }
            fn begin_canvas_content_preserving(&mut self, _: RenderCanvasHandle) -> Option<RendererOwner> {
                Some(Rc::new(RefCell::new(
                    Box::new(PaintInspectRenderer(Rc::clone(&self.bound_identities)))
                        as Box<dyn Renderer>,
                )))
            }
        }

        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let mut replayer = DeferredReplayer::default();
        let canvas_a = make_canvas(64, 64);
        let canvas_b = make_canvas(64, 64);
        let canvas_c = make_canvas(64, 64);
        let img_a_id = canvas_a.borrow().render_image().image_identity();

        let mut raw = RawPath::default();
        raw.move_to(0.0, 0.0);
        raw.line_to(16.0, 0.0);
        raw.line_to(16.0, 16.0);
        raw.close();
        let path = session.make_render_path(raw, FillRule::NonZero);
        let mut paint = session.make_render_paint();

        // Frame 0: register `canvas_b` (slot 0), `canvas_c` (slot 1), then bind `canvas_a` (slot 2!).
        let _ = session.canvases().borrow_mut().image_draw_id(canvas_b.borrow().render_image().as_ref());
        let _ = session.canvases().borrow_mut().image_draw_id(canvas_c.borrow().render_image().as_ref());
        paint.modulated_image(
            Some(canvas_a.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            Mat2D::IDENTITY,
        );
        let frame0 = take_frame(&mut session);
        let bound = Rc::new(RefCell::new(Vec::new()));
        let mut sink0 = CapturePaintImagesSink {
            factory: PersistentFactory::new(InspectFactory(NullFactory::new())),
            bound_identities: Rc::clone(&bound),
        };
        replayer.replay_frame(&frame0, &mut sink0);

        // Frame 1: `canvas_b` takes slot 0 -> draw with retained `paint` (`canvas_a` re-registers
        // at slot 1) -> `canvas_c` takes slot 2 (Frame 0's old slot for `canvas_a`!) -> mutate
        // `paint.color(...)` (triggers `ResourceNewVersion`) -> draw again!
        let mut b_r = session.begin_canvas_content(canvas_b.clone(), 0).unwrap();
        b_r.draw_path(path.as_ref(), paint.as_ref());
        let _ = session.canvases().borrow_mut().image_draw_id(canvas_c.borrow().render_image().as_ref());
        paint.color(0xFF11_2233);
        b_r.draw_path(path.as_ref(), paint.as_ref());
        drop(b_r);
        session.end_canvas_content(&canvas_b);

        let frame1 = take_frame(&mut session);
        bound.borrow_mut().clear();
        replayer.replay_frame(&frame1, &mut sink0);
        assert_eq!(
            bound.borrow().as_slice(),
            &[img_a_id, img_a_id],
            "both pre-mutation and post-mutation draws of a retained paint must bind original canvas A (not slot-2 occupant canvas C)"
        );
    }

    // 9. Round 3 Finding 5 regression: 200 sibling offscreen canvases each hoisting an
    //    independent producer commute into ONE ORE slice in O(1) per sibling, and a 201st
    //    producer reading one of them still stops commuting!
    {
        let mut session = DeferredSession::with_caps(ReplayCaps::default());
        let mut siblings = Vec::with_capacity(200);
        let mut outputs = Vec::with_capacity(200);
        for _ in 0..200 {
            let cap = make_canvas(32, 32);
            let out = make_canvas(16, 16);
            let mut r = session.begin_canvas_content(cap.clone(), 0).unwrap();
            let b = session.begin_independent_ore();
            let _ = session.ore_context.borrow_mut().makeBuffer(&BufferDesc {
                size: 16,
                usage: BufferUsage::uniform,
                immutable: false,
                data: None,
                label: None,
            });
            session.hoist_independent_ore(&out, b);
            r.draw_image(
                Some(out.borrow().render_image().as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            drop(r);
            session.end_canvas_content(&cap);
            siblings.push(cap);
            outputs.push(out);
        }
        // 201st sibling reads sibling[100] via wrapCanvasView -> must NOT commute before sibling[100]!
        let cap_last = make_canvas(32, 32);
        let out_last = make_canvas(16, 16);
        let mut r = session.begin_canvas_content(cap_last.clone(), 0).unwrap();
        let b = session.begin_independent_ore();
        {
            let info = nux_render_api::canvas_texture_info(&siblings[100]);
            let _ = session.ore_context.borrow_mut().recordWrapCanvasImage(info);
        }
        session.hoist_independent_ore(&out_last, b);
        r.draw_image(
            Some(out_last.borrow().render_image().as_ref()),
            ImageSampler::LINEAR_CLAMP,
            BlendMode::SrcOver,
            1.0,
        );
        drop(r);
        session.end_canvas_content(&cap_last);

        let frame = take_frame(&mut session);
        let ore_positions: Vec<usize> = frame
            .segments
            .iter()
            .enumerate()
            .filter_map(|(i, s)| (s.target == SegmentTarget::Ore).then_some(i))
            .collect();
        assert_eq!(
            ore_positions,
            vec![0, 201],
            "all 200 independent siblings must commute into segment 0, and the dependent 201st producer must stay at segment 201"
        );
    }
}

#[test]
fn bucketed_filter_runner_eliminates_per_frame_texture_thrash_and_reclaims_unused_scratch() {
    use nux_ore_metal::cmd::command_stream::WirePod;
    use nux_ore_metal::ore_cmd::ore_commands::{CommandType, ore_payload_size_of};
    use nux_renderer::deferred::cmd::deferred_replayer::take_frame;
    use std::cell::Cell;

    struct CountingFactory {
        session: DeferredSession,
        host: DeferredCanvasHostHandle,
        canvas_allocs: Rc<Cell<usize>>,
    }
    impl Factory for CountingFactory {
        fn ore(&mut self) -> Option<OreContextHandle> {
            self.session.ore()
        }
        fn make_render_canvas(
            &mut self,
            width: u32,
            height: u32,
        ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
            self.canvas_allocs.set(self.canvas_allocs.get() + 1);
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

    let count_ore_ops = |session: &mut DeferredSession| -> (usize, usize, usize) {
        let frame = take_frame(session);
        let bytes = &frame.ore_commands;
        let mut make_tex = 0usize;
        let mut set_vp = 0usize;
        let mut set_scissor = 0usize;
        let mut off = 0usize;
        while off + 4 <= bytes.len() {
            let cmd = CommandType::decode(&bytes[off..off + 4]);
            off += 4 + ore_payload_size_of(cmd);
            match cmd {
                CommandType::makeTexture => make_tex += 1,
                CommandType::setViewport => set_vp += 1,
                CommandType::setScissorRect => set_scissor += 1,
                _ => {}
            }
        }
        (make_tex, set_vp, set_scissor)
    };

    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: true,
        shaderTarget: ShaderTarget::msl,
        canvasTargetFormat: TextureFormat::rgba8unorm,
    };
    let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(DummyHost));
    let canvas_allocs = Rc::new(Cell::new(0usize));
    let mut factory = CountingFactory {
        session: DeferredSession::with_caps(caps),
        host: Rc::clone(&host),
        canvas_allocs: Rc::clone(&canvas_allocs),
    };
    let mut cache = FilterGpuCache::new();
    let mut elem_state = FilterSurfaceState::default();

    // 1. Element filter `blur(2px @3x = 6px, k=1)` growing +1px/frame across 30 frames
    //    (`1230..1260 x 855`, matching `rubber-stamp-passport` `Covers` closing transition),
    //    fed from a bucketed 1344x960 capture canvas!
    let bucketed_source = host
        .borrow_mut()
        .make_content_canvas(1344, 960)
        .expect("bucketed source canvas");
    let blur_spec = CssFilterSpec {
        blur_px: 6.0,
        color_matrix: ColorMatrix5x4::IDENTITY,
        drop_shadow: None,
        min_decimation_k: 0,
    };
    let mut total_ore_tex_allocs = 0usize;
    let mut total_vp = 0usize;
    let mut total_scissor = 0usize;
    for step in 0..30u32 {
        let active_w = 1230 + step;
        let out = cache
            .execute_element_filter(
                &mut factory,
                &mut elem_state,
                &bucketed_source,
                Some((active_w, 855)),
                &blur_spec,
            )
            .expect("element blur step")
            .expect("element blur output");
        assert_eq!((out.active_width, out.active_height), (active_w, 855));
        assert_eq!(elem_state.output_active_dimensions(), Some((active_w, 855)));
        let (mt, vp, sc) = count_ore_ops(&mut factory.session);
        total_ore_tex_allocs += mt;
        total_vp += vp;
        total_scissor += sc;
    }
    assert!(
        canvas_allocs.get() <= 2,
        "expected <= 2 element output canvas allocations across 30 +1px resize frames, got {}",
        canvas_allocs.get()
    );
    assert!(
        total_ore_tex_allocs <= 4,
        "expected <= 4 ORE blur scratch texture allocations (2 initial + 2 bucketed growth), got {total_ore_tex_allocs}"
    );
    assert!(
        total_vp > 0 && total_vp == total_scissor,
        "every sub-viewport filter pass must pair setViewport ({total_vp}) with setScissorRect ({total_scissor})"
    );
    // Switching to color-matrix-only reclaims unused blur scratch textures cleanly.
    let bytes_with_blur = elem_state.retained_bytes() + cache.scratch_retained_bytes();
    let cm_only = CssFilterSpec {
        blur_px: 0.0,
        color_matrix: ColorMatrix5x4::saturate(0.9),
        drop_shadow: None,
        min_decimation_k: 0,
    };
    let _ = cache
        .execute_element_filter(
            &mut factory,
            &mut elem_state,
            &bucketed_source,
            Some((1259, 855)),
            &cm_only,
        )
        .expect("cm-only pass");
    assert!(
        elem_state.retained_bytes() + cache.scratch_retained_bytes() < bytes_with_blur,
        "switching from blur to color-matrix-only must reclaim unused downsample/ping scratch textures"
    );

    // 2. Backdrop filter `blur(16px @3x = 48px, k=4)` oscillating across 35 frames
    //    (`(376,240) <-> (336,205) -> (408,266)`, matching `woolgathering` sheet animation).
    canvas_allocs.set(0);
    let _ = count_ore_ops(&mut factory.session);
    let scene_canvas = host
        .borrow_mut()
        .make_content_canvas(1320, 2868)
        .expect("scene canvas");
    let mut backdrop_state = FilterSurfaceState::default();
    let mut bd_ore_tex_allocs = 0usize;
    let sizes = [
        (376u32, 240u32),
        (360, 224),
        (336, 205),
        (352, 220),
        (384, 248),
        (408, 266),
        (392, 252),
    ];
    for frame in 0..35usize {
        let (ow, oh) = sizes[frame % sizes.len()];
        let spec = BackdropFilterSpec {
            blur_px: 48.0,
            color_matrix: ColorMatrix5x4::saturate(1.6),
            roi_uv: [0.1, 0.2, ow as f32 / 1320.0, oh as f32 / 2868.0],
            min_decimation_k: 0,
        };
        let out = cache
            .execute_backdrop_filter(
                &mut factory,
                &mut backdrop_state,
                &scene_canvas,
                ow,
                oh,
                &spec,
            )
            .expect("backdrop step")
            .expect("backdrop output");
        assert_eq!(
            (out.active_width, out.active_height),
            ((ow >> 4).max(1), (oh >> 4).max(1))
        );
        let (mt, _, _) = count_ore_ops(&mut factory.session);
        bd_ore_tex_allocs += mt;
    }
    assert!(
        canvas_allocs.get() <= 2,
        "expected <= 2 backdrop output canvas allocations across 35 oscillating frames, got {}",
        canvas_allocs.get()
    );
    assert!(
        bd_ore_tex_allocs <= 10,
        "expected <= 10 ORE mip-pyramid allocations (5 initial + 5 bucketed growth), got {bd_ore_tex_allocs}"
    );

    // 3. Aggregate 64 MiB budget must hold against ACTUAL backing allocations
    //    (source backing + output backing): growing a color-matrix-only filter
    //    from 2000x2000 to 2800x2800 (exact pair = 62.72 MB <= 64 MiB, whereas
    //    bucketed 3520x3520 output would reach 80.92 MB) must fall back to exact.
    let mut budget_state = FilterSurfaceState::default();
    let src_2000 = host
        .borrow_mut()
        .make_content_canvas(2000, 2000)
        .expect("2000x2000 source");
    let src_2800 = host
        .borrow_mut()
        .make_content_canvas(2800, 2800)
        .expect("2800x2800 source");
    let _ = cache
        .execute_element_filter(&mut factory, &mut budget_state, &src_2000, None, &cm_only)
        .expect("2000x2000 cm-only")
        .expect("2000x2000 output");
    let _ = cache
        .execute_element_filter(&mut factory, &mut budget_state, &src_2800, None, &cm_only)
        .expect("2800x2800 cm-only")
        .expect("2800x2800 output");
    let src_2800_bytes = 2800u64 * 2800 * 4;
    assert_eq!(
        budget_state.output_backing_dimensions(),
        Some((2800, 2800)),
        "output must fall back to exact 2800x2800 instead of exceeding 64 MiB with bucketed headroom"
    );
    assert!(
        src_2800_bytes + budget_state.retained_bytes()
            <= nux_render_api::MAX_SHADER_AGGREGATE_TARGET_BYTES,
        "source + retained filter bytes ({}) exceeded 64 MiB cap",
        src_2800_bytes + budget_state.retained_bytes()
    );

    // 4. Combined blurred drop-shadow (2px, k=0) + element blur (16px, k=3)
    //    sharing `ping_a` must update shrink history once per frame from the max
    //    working dimensions so resizing 1600x1600 -> 100x100 reclaims oversized
    //    `ping_a` and `output` after settling instead of pinning 10+ MB forever.
    let mut combined_state = FilterSurfaceState::default();
    let combined_spec = CssFilterSpec {
        blur_px: 16.0,
        color_matrix: ColorMatrix5x4::IDENTITY,
        drop_shadow: Some(DropShadowSpec {
            offset_x_px: 4.0,
            offset_y_px: 4.0,
            blur_px: 2.0,
            color: 0xFF00_0000,
        }),
        min_decimation_k: 0,
    };
    let src_1600 = host
        .borrow_mut()
        .make_content_canvas(1600, 1600)
        .expect("1600x1600 source");
    let src_100 = host
        .borrow_mut()
        .make_content_canvas(100, 100)
        .expect("100x100 source");
    let _ = cache
        .execute_element_filter(
            &mut factory,
            &mut combined_state,
            &src_1600,
            None,
            &combined_spec,
        )
        .expect("1600x1600 combined")
        .expect("1600x1600 output");
    for _ in 0..8 {
        let _ = cache
            .execute_element_filter(
                &mut factory,
                &mut combined_state,
                &src_100,
                None,
                &combined_spec,
            )
            .expect("100x100 combined")
            .expect("100x100 output");
        let _ = count_ore_ops(&mut factory.session);
    }
    assert_eq!(
        combined_state.output_backing_dimensions(),
        Some((100, 100)),
        "combined filter output must shrink from 1600x1600 to 100x100 after settling"
    );
    assert!(
        combined_state.retained_bytes() + cache.scratch_retained_bytes() < 256 * 1024,
        "combined filter shared ping_a/scratch must shrink after settling, still retaining {} bytes",
        combined_state.retained_bytes() + cache.scratch_retained_bytes()
    );
}

#[test]
fn filter_surface_state_static_cache_helpers_reclaim_scratch_and_detect_settled_oversized_backing() {
    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: false,
        shaderTarget: ShaderTarget::msl,
        canvasTargetFormat: TextureFormat::bgra8unorm,
    };
    let mut session = DeferredSession::with_caps(caps);
    let ore = session.ore().expect("recording ore");
    let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(DummyHost));
    let mut factory = FilterTestFactory {
        session,
        host: Rc::clone(&host),
    };
    let mut cache = FilterGpuCache::new();
    let mut state = FilterSurfaceState::default();

    // 1. Blurred + drop-shadowed static target allocates output + intermediate scratch.
    let blur_shadow_spec = CssFilterSpec {
        blur_px: 12.0,
        color_matrix: ColorMatrix5x4::saturate(0.9),
        drop_shadow: Some(DropShadowSpec {
            offset_x_px: 0.0,
            offset_y_px: 6.0,
            blur_px: 12.0,
            color: 0x8000_0000,
        }),
        min_decimation_k: 0,
    };
    let src_exact = host
        .borrow_mut()
        .make_content_canvas(320, 240)
        .expect("source canvas");
    let out = cache
        .execute_element_filter(&mut factory, &mut state, &src_exact, None, &blur_shadow_spec)
        .expect("blur+shadow pass")
        .expect("blur+shadow output");
    assert!(state.matches_ore_context(&ore));
    assert!(state.output_canvas().is_some_and(|c| Rc::ptr_eq(c, &out.canvas)));
    assert!(cache.has_scratch(), "blur+shadow must allocate shared intermediate scratch");
    assert!(
        !state.should_shrink_settled_output(100),
        "exact-sized backing must never request settle shrink"
    );
    let bytes_with_scratch = state.retained_bytes() + cache.scratch_retained_bytes();
    cache.release_scratch();
    assert!(!cache.has_scratch(), "release_scratch must drop shared intermediate scratch");
    assert!(
        state.output_canvas().is_some_and(|c| Rc::ptr_eq(c, &out.canvas)),
        "release_scratch must keep retained output canvas intact"
    );
    assert_eq!(
        state.retained_bytes() + cache.scratch_retained_bytes(),
        320u64 * 240 * 4,
        "output-only retained bytes must drop from {bytes_with_scratch} to exact output bytes"
    );

    // 2. Oversized post-resize backing (>2x bytes & >=256 KiB excess) reports
    //    `should_shrink_settled_output` at `fast_shrink_frames` (4), while small
    //    oversized backing waits until `settle_shrink_frames` (30).
    let src_big = host
        .borrow_mut()
        .make_content_canvas(1024, 1024)
        .expect("big source");
    let src_small = host
        .borrow_mut()
        .make_content_canvas(128, 128)
        .expect("small source");
    let cm_only = CssFilterSpec {
        blur_px: 0.0,
        color_matrix: ColorMatrix5x4::saturate(0.9),
        drop_shadow: None,
        min_decimation_k: 0,
    };
    let mut big_state = FilterSurfaceState::default();
    let _ = cache
        .execute_element_filter(&mut factory, &mut big_state, &src_big, None, &cm_only)
        .expect("big")
        .expect("big out");
    let _ = cache
        .execute_element_filter(&mut factory, &mut big_state, &src_small, None, &cm_only)
        .expect("small in big backing")
        .expect("small out");
    assert_eq!(big_state.output_backing_dimensions(), Some((1024, 1024)));
    assert_eq!(big_state.output_active_dimensions(), Some((128, 128)));
    assert!(!big_state.should_shrink_settled_output(3));
    assert!(big_state.should_shrink_settled_output(4));

    // Small excess (<256 KiB): 128x128 backing with 100x100 active -> settles at 30.
    let src_100 = host
        .borrow_mut()
        .make_content_canvas(100, 100)
        .expect("100 source");
    let mut small_state = FilterSurfaceState::default();
    let _ = cache
        .execute_element_filter(&mut factory, &mut small_state, &src_small, None, &cm_only)
        .expect("128")
        .expect("128 out");
    let _ = cache
        .execute_element_filter(&mut factory, &mut small_state, &src_100, None, &cm_only)
        .expect("100 in 128 backing")
        .expect("100 out");
    assert_eq!(small_state.output_backing_dimensions(), Some((128, 128)));
    assert_eq!(small_state.output_active_dimensions(), Some((100, 100)));
    assert!(!small_state.should_shrink_settled_output(29));
    assert!(small_state.should_shrink_settled_output(30));

    // Distinct ORE context never matches `matches_ore_context`.
    let mut other_session = DeferredSession::with_caps(caps);
    let other_ore = other_session.ore().expect("other ore");
    assert!(!state.matches_ore_context(&other_ore));
}

#[test]
fn deferred_frame_commit_token_tracks_ore_replay_success_and_failure() {
    use nux_render_api::{NullRenderer, PersistentFactory, PersistentFactoryContext};
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;

    struct ToggleOreSink {
        factory: PersistentFactory<NullFactory>,
        ore: OreContextHandle,
        ore_ready: bool,
        replay_ok: bool,
    }
    impl DeferredFrameSink for ToggleOreSink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory
                .persistent_context()
                .expect("persistent context")
        }
        fn render_context(&mut self) -> Option<PersistentFactoryContext> {
            self.factory.persistent_context()
        }
        fn ore_context(&mut self) -> Option<OreContextHandle> {
            Some(Rc::clone(&self.ore))
        }
        fn begin_screen_frame(&mut self, _target: u64) -> Option<RendererOwner> {
            Some(Rc::new(RefCell::new(Box::new(NullRenderer))))
        }
        fn ore_frame_ready(&self) -> bool {
            self.ore_ready
        }
        fn replay_ok(&self) -> bool {
            self.replay_ok
        }
    }

    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: false,
        shaderTarget: ShaderTarget::msl,
        canvasTargetFormat: TextureFormat::bgra8unorm,
    };
    let mut session = DeferredSession::with_caps(caps);
    let record_pixel_filter = |session: &mut DeferredSession| {
        let tok = session
            .deferred_frame_commit_token()
            .expect("DeferredSession must expose frame commit token");
        assert!(
            !tok.is_committed(),
            "token must start uncommitted before replay"
        );
        assert!(
            tok.is_in_flight(),
            "token must start in-flight before replay"
        );
        // Record a minimal non-empty ORE pass and a screen segment.
        let mut r = session.make_screen_renderer(0);
        r.save();
        r.restore();
        drop(r);
        let ore = session.ore().expect("recording ore");
        let _ = ore.borrow_mut().makeSampler(&nux_ore_metal::types::SamplerDesc::default());
        session.flush_interleaved_ore();
        let frame = take_frame(session);
        assert!(std::sync::Arc::ptr_eq(&tok, &frame.frame_commit_token));
        frame
    };

    let mut replayer = DeferredReplayer::default();
    let replay_ore = DeferredSession::with_caps(caps).ore().expect("replay ore");

    // 1. Abandoned frame (never replayed) stays uncommitted (`false`) and
    //    transitions to abandoned (`!is_in_flight()`) as soon as `DeferredFrame` drops.
    let abandoned = record_pixel_filter(&mut session);
    assert!(!abandoned.frame_commit_token.is_committed());
    assert!(abandoned.frame_commit_token.is_in_flight());
    let abandoned_tok = std::sync::Arc::clone(&abandoned.frame_commit_token);
    drop(abandoned);
    assert!(
        abandoned_tok.is_abandoned() && !abandoned_tok.is_in_flight() && !abandoned_tok.is_committed(),
        "dropping an unreplayed DeferredFrame must immediately mark token abandoned even with external strong refs"
    );

    // 2. Failed ORE frame acquisition (`ore_frame_ready() == false`) stays uncommitted and unpins.
    let failed_ore = record_pixel_filter(&mut session);
    let mut bad_ore_sink = ToggleOreSink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: Rc::clone(&replay_ore),
        ore_ready: false,
        replay_ok: true,
    };
    replayer.replay_frame(&failed_ore, &mut bad_ore_sink);
    assert!(
        !failed_ore.frame_commit_token.is_committed()
            && !failed_ore.frame_commit_token.is_in_flight(),
        "skipped ORE replay must leave frame_commit_token uncommitted and not in-flight"
    );

    // 3. Sink reporting replay error (`replay_ok() == false`) stays uncommitted and unpins.
    let failed_sink = record_pixel_filter(&mut session);
    let mut bad_sink = ToggleOreSink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: Rc::clone(&replay_ore),
        ore_ready: true,
        replay_ok: false,
    };
    replayer.replay_frame(&failed_sink, &mut bad_sink);
    assert!(
        !failed_sink.frame_commit_token.is_committed()
            && !failed_sink.frame_commit_token.is_in_flight(),
        "sink failure must leave frame_commit_token uncommitted and not in-flight"
    );

    // 4. Clean replay transitions `frame_commit_token` to committed (`!is_in_flight()`)!
    let good = record_pixel_filter(&mut session);
    let mut ok_sink = ToggleOreSink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: Rc::clone(&replay_ore),
        ore_ready: true,
        replay_ok: true,
    };
    replayer.replay_frame(&good, &mut ok_sink);
    assert!(
        good.frame_commit_token.is_committed() && !good.frame_commit_token.is_in_flight(),
        "clean replay must commit frame_commit_token"
    );

    // 5. Inline `replay_session` also commits the session's current frame token!
    let inline_tok = session
        .deferred_frame_commit_token()
        .expect("DeferredSession commit token");
    {
        let mut r = session.make_screen_renderer(0);
        r.save();
        r.restore();
    }
    let ore = session.ore().expect("recording ore");
    let _ = ore
        .borrow_mut()
        .makeSampler(&nux_ore_metal::types::SamplerDesc::default());
    session.flush_interleaved_ore();
    replayer.replay_session(&mut session, &mut ok_sink);
    assert!(
        inline_tok.is_committed() && !inline_tok.is_in_flight(),
        "inline replay_session must commit session frame_commit_token"
    );
    session.reset_frame();
    // Resetting an uncommitted session frame without `take_frame` must also mark it abandoned.
    let reset_tok = session
        .deferred_frame_commit_token()
        .expect("DeferredSession commit token");
    assert!(reset_tok.is_in_flight());
    session.reset_frame();
    assert!(
        reset_tok.is_abandoned() && !reset_tok.is_in_flight() && !reset_tok.is_committed(),
        "reset_frame without snapshot_frame must mark the prior frame token abandoned"
    );

    // 5b. Multiple snapshots from an unreset session keep the token in-flight
    //     until EVERY snapshot finishes (a failed first replay must NOT release
    //     canvases still needed by a second snapshot awaiting replay!).
    {
        use nux_renderer::deferred::cmd::deferred_replayer::snapshot_frame;
        let mut r = session.make_screen_renderer(0);
        r.save();
        r.restore();
        drop(r);
        let ore = session.ore().expect("recording ore");
        let _ = ore
            .borrow_mut()
            .makeSampler(&nux_ore_metal::types::SamplerDesc::default());
        session.flush_interleaved_ore();
        let snap1 = snapshot_frame(&mut session);
        let snap2 = snapshot_frame(&mut session);
        session.reset_frame();
        assert!(snap1.frame_commit_token.is_in_flight());
        // Replay snap1 with a failing sink: snap2 is STILL awaiting replay, so
        // the shared token MUST remain `is_in_flight() == true`!
        replayer.replay_frame(&snap1, &mut bad_sink);
        assert!(
            !snap1.frame_commit_token.is_committed(),
            "failed first snapshot must not commit token"
        );
        assert!(
            snap1.frame_commit_token.is_in_flight(),
            "failed first snapshot must NOT clear in-flight lease while snap2 still awaits replay"
        );
        // Once snap2 replays cleanly, the token commits AND leaves in-flight!
        replayer.replay_frame(&snap2, &mut ok_sink);
        assert!(
            snap2.frame_commit_token.is_committed() && !snap2.frame_commit_token.is_in_flight(),
            "completing the final snapshot must commit and clear in-flight status"
        );

        // Reverse order: shorter snapA succeeds first, then longer snapB (with
        // additional commands recorded before reset) FAILS -> shared token MUST
        // be invalidated (`!is_committed()`) while still keeping in-flight leases
        // active for any remaining snapC until snapC retires!
        let mut r2 = session.make_screen_renderer(0);
        r2.save();
        r2.restore();
        drop(r2);
        let ore2 = session.ore().expect("recording ore");
        let _ = ore2
            .borrow_mut()
            .makeSampler(&nux_ore_metal::types::SamplerDesc::default());
        session.flush_interleaved_ore();
        let snap_a = snapshot_frame(&mut session);
        let _ = ore2
            .borrow_mut()
            .makeSampler(&nux_ore_metal::types::SamplerDesc::default());
        session.flush_interleaved_ore();
        let snap_b = snapshot_frame(&mut session);
        let snap_c = snapshot_frame(&mut session);
        session.reset_frame();
        replayer.replay_frame(&snap_a, &mut ok_sink);
        assert!(snap_a.frame_commit_token.is_committed());
        assert!(snap_a.frame_commit_token.is_in_flight());
        replayer.replay_frame(&snap_b, &mut bad_sink);
        assert!(
            !snap_b.frame_commit_token.is_committed() && snap_b.frame_commit_token.is_abandoned(),
            "a later failed replay on a shared token must invalidate earlier commitment"
        );
        assert!(
            snap_b.frame_commit_token.is_in_flight(),
            "failing snap_b must still keep leases in-flight while snap_c awaits replay"
        );
        drop(snap_c);
        assert!(
            !snap_b.frame_commit_token.is_committed() && !snap_b.frame_commit_token.is_in_flight(),
            "dropping final snap_c must clear in-flight status without reviving commitment"
        );
    }

    // 5c. Dropping the last `DeferredSession` while a caller still retains
    //     `make_screen_renderer` / `screen_renderer` (which hold `SessionRouting`)
    //     MUST immediately retire the recording guard (unpinning canvases) while
    //     preserving any actual `DeferredFrame` snapshot guard!
    {
        use nux_renderer::deferred::cmd::deferred_replayer::snapshot_frame;
        // Case A: retained renderers, NO snapshot -> dropping session marks abandoned!
        let ephem_a = DeferredSession::with_caps(caps);
        let kept_box_r = ephem_a.make_screen_renderer(0);
        let kept_shared_r = ephem_a.screen_renderer(1);
        let tok_a = ephem_a
            .deferred_frame_commit_token()
            .expect("ephem_a token");
        assert!(tok_a.is_in_flight());
        drop(ephem_a);
        assert!(
            tok_a.is_abandoned() && !tok_a.is_in_flight(),
            "dropping last DeferredSession must mark token abandoned even while retained screen renderers stay alive"
        );
        drop((kept_box_r, kept_shared_r));

        // Case B: retained renderers + live snapshot -> dropping session keeps token
        //         in-flight until the snapshot itself replays or drops!
        let mut ephem_b = DeferredSession::with_caps(caps);
        let kept_r_b = ephem_b.make_screen_renderer(0);
        let snap_b = snapshot_frame(&mut ephem_b);
        let tok_b = std::sync::Arc::clone(&snap_b.frame_commit_token);
        drop(ephem_b);
        assert!(
            tok_b.is_in_flight(),
            "live snapshot must remain in-flight after session drops"
        );
        drop(snap_b);
        assert!(
            tok_b.is_abandoned() && !tok_b.is_in_flight(),
            "dropping final snapshot must immediately mark token abandoned even while renderer stays alive"
        );
        drop(kept_r_b);
    }

    // 6. Real FilterGpuCache + DeferredSession + DeferredReplayer:
    //    - Abandoning cold Frame 0 leaves `frame_commit_token == false`.
    //    - Replaying Frame 1 WITHOUT clearing `FilterGpuCache` hits missing
    //      pipeline/view handles inside `replayOreStream` -> `frame_commit_token == false`!
    //    - Clearing `FilterGpuCache`, `FilterSurfaceState`, and interned ORE
    //      bind group layouts (matching `FilterTable::reconcile_deferred_pipelines`)
    //      makes Frame 2 self-contained so `DeferredReplayer` executes every pass
    //      cleanly and commits `frame_commit_token == true`!
    struct ReplayActivePass;
    #[allow(non_snake_case)]
    impl nux_ore_metal::context::ActiveRenderPass for ReplayActivePass {
        fn isFinished(&self) -> bool {
            false
        }
        fn finish(&self) {}
    }
    struct ReplayRenderPass {
        draws: Rc<std::cell::Cell<usize>>,
    }
    #[allow(non_snake_case)]
    impl nux_ore_metal::render_pass::RenderPassApi for ReplayRenderPass {
        fn asAny(&self) -> &dyn std::any::Any {
            self
        }
        fn asAnyMut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn intoAny(self: Box<Self>) -> Box<dyn std::any::Any> {
            self
        }
        fn activeToken(&self) -> std::rc::Weak<dyn nux_ore_metal::context::ActiveRenderPass> {
            std::rc::Weak::<ReplayActivePass>::new()
        }
        fn setPipeline(&mut self, _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>) {}
        fn setBindGroup(
            &mut self,
            _: u32,
            _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>,
            _: Option<&[u32]>,
            _: u32,
        ) {
        }
        fn setVertexBuffer(
            &mut self,
            _: u32,
            _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>,
            _: u32,
        ) {
        }
        fn setIndexBuffer(
            &mut self,
            _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>,
            _: nux_ore_metal::types::IndexFormat,
            _: u32,
        ) {
        }
        fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
        fn setStencilReference(&mut self, _: u32) {}
        fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {
            self.draws.set(self.draws.get() + 1);
        }
        fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
            self.draws.set(self.draws.get() + 1);
        }
        fn finish(&mut self) {}
        fn validate(&self) {}
    }
    struct StubReplayOreContext {
        base: nux_ore_metal::context::Context,
        next_handle: u32,
        draws: Rc<std::cell::Cell<usize>>,
    }
    impl StubReplayOreContext {
        fn new(draws: Rc<std::cell::Cell<usize>>) -> Self {
            Self {
                base: nux_ore_metal::new_context_backend_base(Features::default(), None),
                next_handle: 1,
                draws,
            }
        }
        fn alloc(&mut self) -> u32 {
            let h = self.next_handle;
            self.next_handle += 1;
            h
        }
    }
    #[allow(non_snake_case)]
    impl nux_ore_metal::context::ContextApi for StubReplayOreContext {
        fn contextBase(&self) -> &nux_ore_metal::context::Context {
            &self.base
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
        fn setLastError(&self, message: &str) {
            self.base.setLastError(message);
        }
        fn makeBuffer(
            &mut self,
            desc: &nux_ore_metal::types::BufferDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new_buffer(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredBuffer::new(
                        h, 1, None, None, desc.size, desc.usage,
                    ),
                )
                .erase(),
            )
        }
        fn makeTexture(
            &mut self,
            desc: &nux_ore_metal::types::TextureDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new_texture(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredTexture::new(
                        h, 1, None, None, desc,
                    ),
                )
                .erase(),
            )
        }
        fn makeTextureViewImpl(
            &mut self,
            desc: &nux_ore_metal::types::TextureViewDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredTextureView::new(
                        h,
                        1,
                        None,
                        None,
                        desc.texture.cloned(),
                        desc,
                    ),
                )
                .erase(),
            )
        }
        fn makeSampler(
            &mut self,
            _: &nux_ore_metal::types::SamplerDesc,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredSampler::new(
                        h, 1, None, None,
                    ),
                )
                .erase(),
            )
        }
        fn makeShaderModule(
            &mut self,
            desc: &nux_ore_metal::types::ShaderModuleDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            let mut m =
                nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredShaderModule::new(
                    h, 1, None, None,
                );
            m.base.applyBindingMapFromDesc(desc);
            Some(nux_ore_metal::gpu_resource::ResourceHandle::new(None, m).erase())
        }
        fn makeBindGroupLayout(
            &mut self,
            desc: &nux_ore_metal::types::BindGroupLayoutDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredBindGroupLayout::new(
                        h, 1, None, None, desc,
                    ),
                )
                .erase(),
            )
        }
        fn makePipeline(
            &mut self,
            desc: &nux_ore_metal::types::PipelineDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            let p = nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredPipeline::new(
                h, 1, None, None, desc,
            )?;
            Some(nux_ore_metal::gpu_resource::ResourceHandle::new(None, p).erase())
        }
        fn makeBindGroup(
            &mut self,
            desc: &nux_ore_metal::types::BindGroupDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredBindGroup::new(
                        h, 1, None, None, desc,
                    ),
                )
                .erase(),
            )
        }
        fn isRecording(&self) -> bool {
            false
        }
        fn beginRenderPass(
            &mut self,
            _: &nux_ore_metal::types::RenderPassDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<Box<dyn nux_ore_metal::render_pass::RenderPassApi>> {
            Some(Box::new(ReplayRenderPass {
                draws: Rc::clone(&self.draws),
            }))
        }
        fn beginFrame(&mut self, _: &nux_ore_metal::context::FrameDescriptor) {}
        fn endFrame(&mut self) {}
        fn waitForGPU(&mut self) {}
        unsafe fn wrapCanvasTexture(
            &mut self,
            _: *mut std::ffi::c_void,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let tex = self.makeTexture(&nux_ore_metal::types::TextureDesc {
                width: 64,
                height: 64,
                depthOrArrayLayers: 1,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                numMipmaps: 1,
                sampleCount: 1,
                ..nux_ore_metal::types::TextureDesc::default()
            })?;
            self.makeTextureViewImpl(&nux_ore_metal::types::TextureViewDesc {
                texture: Some(&tex),
                dimension: nux_ore_metal::types::TextureViewDimension::texture2D,
                aspect: nux_ore_metal::types::TextureAspect::all,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
            })
        }
        unsafe fn wrapRiveTexture(
            &mut self,
            _: *mut std::ffi::c_void,
            w: u32,
            h: u32,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let tex = self.makeTexture(&nux_ore_metal::types::TextureDesc {
                width: w.max(1),
                height: h.max(1),
                depthOrArrayLayers: 1,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                numMipmaps: 1,
                sampleCount: 1,
                ..nux_ore_metal::types::TextureDesc::default()
            })?;
            self.makeTextureViewImpl(&nux_ore_metal::types::TextureViewDesc {
                texture: Some(&tex),
                dimension: nux_ore_metal::types::TextureViewDimension::texture2D,
                aspect: nux_ore_metal::types::TextureAspect::all,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
            })
        }
        fn shaderTarget(&self) -> ShaderTarget {
            ShaderTarget::msl
        }
    }

    struct OreBackedCanvas(u32, u32, Rc<dyn RenderImage>);
    impl RenderCanvas for OreBackedCanvas {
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
        fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
            Some(nux_ore_metal::context::CanvasTextureInfo {
                canvas: 1usize as *mut std::ffi::c_void,
                texture: 2usize as *mut std::ffi::c_void,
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
    struct OreBackedHost;
    impl DeferredCanvasHost for OreBackedHost {
        fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Some(Rc::new(RefCell::new(Box::new(OreBackedCanvas(w, h, img)))))
        }
        fn content_canvas_image(
            &mut self,
            canvas: &RenderCanvasHandle,
        ) -> Option<Rc<dyn RenderImage>> {
            Some(canvas.borrow().render_image())
        }
        fn begin_canvas_content(
            &mut self,
            _: RenderCanvasHandle,
            _: ColorInt,
        ) -> Option<Box<dyn Renderer>> {
            Some(Box::new(NullRenderer))
        }
        fn end_canvas_content(&mut self, _: &RenderCanvasHandle) {}
    }
    struct OreBackedFactory {
        session: DeferredSession,
        host: DeferredCanvasHostHandle,
    }
    impl Factory for OreBackedFactory {
        fn ore(&mut self) -> Option<OreContextHandle> {
            self.session.ore()
        }
        fn make_render_canvas(
            &mut self,
            width: u32,
            height: u32,
        ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
            let img: Rc<dyn RenderImage> =
                Rc::from(NullFactory::new().decode_image(&[]).expect("null image"));
            Ok(Box::new(OreBackedCanvas(width, height, img)))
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

    let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(OreBackedHost));
    let mut filter_factory = OreBackedFactory {
        session: DeferredSession::with_caps(caps),
        host: Rc::clone(&host),
    };
    let mut cache = FilterGpuCache::new();
    let mut state = FilterSurfaceState::default();
    let src_canvas = host
        .borrow_mut()
        .make_content_canvas(64, 64)
        .expect("source canvas");
    let cm_spec = CssFilterSpec {
        blur_px: 0.0,
        color_matrix: ColorMatrix5x4::saturate(0.8),
        drop_shadow: None,
        min_decimation_k: 0,
    };

    // Cold Frame 0 recorded and ABANDONED (never replayed!).
    let _ = cache
        .execute_element_filter(&mut filter_factory, &mut state, &src_canvas, None, &cm_spec)
        .expect("cold f0")
        .expect("cold f0 out");
    filter_factory.session.flush_interleaved_ore();
    let abandoned_cold = take_frame(&mut filter_factory.session);
    assert!(!abandoned_cold.frame_commit_token.is_committed());

    // Without clearing `cache` + interned layouts, Frame 1 references pipelines/layouts
    // from the abandoned cold frame -> `replayOreStream` drops pass draws and leaves
    // `frame_commit_token == false`!
    let broken_draws = Rc::new(std::cell::Cell::new(0usize));
    let mut broken_replayer = DeferredReplayer::default();
    let broken_ore: OreContextHandle = Rc::new(RefCell::new(StubReplayOreContext::new(Rc::clone(
        &broken_draws,
    ))));
    let mut broken_sink = ToggleOreSink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: Rc::clone(&broken_ore),
        ore_ready: true,
        replay_ok: true,
    };
    let _ = cache
        .execute_element_filter(&mut filter_factory, &mut state, &src_canvas, None, &cm_spec)
        .expect("broken f1")
        .expect("broken f1 out");
    filter_factory.session.flush_interleaved_ore();
    let broken_f1 = take_frame(&mut filter_factory.session);
    broken_replayer.replay_frame(&broken_f1, &mut broken_sink);
    assert_eq!(broken_draws.get(), 0, "missing pipeline must drop ORE draw");
    assert!(
        !broken_f1.frame_commit_token.is_committed(),
        "dropped ORE pass draw from missing pipeline must NOT commit frame_commit_token"
    );

    // Clearing `cache`, `state`, and interned ORE bind group layouts (as
    // `FilterTable::reconcile_deferred_pipelines` does) makes Frame 2 completely
    // self-contained so replay executes the draw cleanly and commits `true`!
    cache.clear();
    state.clear();
    filter_factory
        .session
        .ore()
        .expect("recording ore")
        .borrow()
        .clearInternedBindGroupLayouts();
    let ok_draws = Rc::new(std::cell::Cell::new(0usize));
    let mut ok_replayer = DeferredReplayer::default();
    let ok_ore: OreContextHandle = Rc::new(RefCell::new(StubReplayOreContext::new(Rc::clone(
        &ok_draws,
    ))));
    let mut recovered_sink = ToggleOreSink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: Rc::clone(&ok_ore),
        ore_ready: true,
        replay_ok: true,
    };
    let _ = cache
        .execute_element_filter(&mut filter_factory, &mut state, &src_canvas, None, &cm_spec)
        .expect("recovered f2")
        .expect("recovered f2 out");
    filter_factory.session.flush_interleaved_ore();
    let recovered_f2 = take_frame(&mut filter_factory.session);
    ok_replayer.replay_frame(&recovered_f2, &mut recovered_sink);
    assert!(ok_draws.get() > 0, "recovered frame must execute ORE draw");
    assert!(
        recovered_f2.frame_commit_token.is_committed(),
        "recovered self-contained frame must commit frame_commit_token"
    );

    // 7. Render-resource sparse recovery + unresolved ClipPath rejection:
    //    - Abandoning a frame that allocated multiple temporary clip paths
    //      recycles their IDs in LIFO order on retry; sparse `Resident::set`
    //      lets the retry frame commit cleanly without panicking or dropping clips.
    //    - Replaying a frame whose `ClipPath` references a path from an abandoned
    //      frame increments `dropped_draws` and leaves `frame_commit_token == false`.
    let mut clip_session = DeferredSession::with_caps(caps);
    let mut clip_replayer = DeferredReplayer::default();
    let clip_ore: OreContextHandle = Rc::new(RefCell::new(StubReplayOreContext::new(Rc::new(
        std::cell::Cell::new(0),
    ))));
    let mut clip_sink = ToggleOreSink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: Rc::clone(&clip_ore),
        ore_ready: true,
        replay_ok: true,
    };
    let make_rect_path = |s: &mut DeferredSession| {
        let mut raw = nux_render_api::RawPath::default();
        raw.add_rect(nux_render_api::Aabb::new(0.0, 0.0, 32.0, 32.0));
        s.make_render_path(raw, nux_render_api::FillRule::NonZero)
    };
    // Frame A (abandoned): allocates 2 temporary paths (ids 0, 1) and 1 persistent path (id 2).
    let persistent_abandoned_path = {
        let _tmp0 = make_rect_path(&mut clip_session);
        let _tmp1 = make_rect_path(&mut clip_session);
        let kept = make_rect_path(&mut clip_session);
        let mut r = clip_session.make_screen_renderer(0);
        r.clip_path(_tmp0.as_ref());
        r.clip_path(_tmp1.as_ref());
        r.clip_path(kept.as_ref());
        drop(r);
        let abandoned_clips = take_frame(&mut clip_session);
        assert!(!abandoned_clips.frame_commit_token.is_committed());
        kept
    };
    // Frame B: references `persistent_abandoned_path` (whose MakePath was in abandoned Frame A)
    // -> `ClipPath` cannot resolve it, increments `dropped_draws`, and refuses commit!
    {
        let mut r = clip_session.make_screen_renderer(0);
        r.clip_path(persistent_abandoned_path.as_ref());
        drop(r);
        let unresolved_clip = take_frame(&mut clip_session);
        clip_replayer.replay_frame(&unresolved_clip, &mut clip_sink);
        assert!(
            clip_replayer.dropped_draws() > 0,
            "unresolved ClipPath must increment dropped_draws"
        );
        assert!(
            !unresolved_clip.frame_commit_token.is_committed(),
            "frame with unresolved ClipPath must NOT commit frame_commit_token"
        );
    }
    drop(persistent_abandoned_path);
    // Frame C: allocates a fresh clip path using a LIFO-recycled non-zero ID (`id > 0`) on
    // a sparse `Resident` table -> succeeds cleanly with 0 dropped draws and commits `true`!
    {
        let fresh_path = make_rect_path(&mut clip_session);
        let mut r = clip_session.make_screen_renderer(0);
        r.clip_path(fresh_path.as_ref());
        drop(r);
        let sparse_clip_ok = take_frame(&mut clip_session);
        clip_replayer.replay_frame(&sparse_clip_ok, &mut clip_sink);
        assert_eq!(
            clip_replayer.dropped_draws(),
            0,
            "sparse LIFO-recycled clip path must resolve cleanly"
        );
        assert!(
            sparse_clip_ok.frame_commit_token.is_committed(),
            "retry with sparse recycled clip path must commit frame_commit_token"
        );
    }
}

#[test]
fn deferred_session_filter_and_shader_hook_bind_groups_cache_and_recover() {
    use nux_ore_metal::ore_cmd::ore_command_buffer::OreCommandReader;
    use nux_ore_metal::ore_cmd::ore_commands::{CommandType, ore_payload_size_of};
    use nux_render_api::{
        NUX_INTERFACE_SECTION, NullRenderer, NuxFrameUniforms, PersistentFactory,
        PersistentFactoryContext, ShaderGeometryKind, ShaderHookDrawGeometry, ShaderHookGpuCache,
        ShaderHookKind, ShaderHookPassParams, ShaderHookSurfaceState, ShaderInterface,
        ShaderReadFlags, encode_shader_interface,
    };
    use nux_renderer::deferred::cmd::deferred_replayer::{
        DeferredFrameSink, DeferredReplayer, take_frame,
    };
    use nux_renderer::deferred::cmd::render_replay::RendererOwner;
    use std::cell::Cell;
    use std::sync::atomic::Ordering;

    struct ActivePassStub;
    #[allow(non_snake_case)]
    impl nux_ore_metal::context::ActiveRenderPass for ActivePassStub {
        fn isFinished(&self) -> bool {
            false
        }
        fn finish(&self) {}
    }

    struct CountingReplayPass {
        draws: Rc<Cell<usize>>,
    }
    #[allow(non_snake_case)]
    impl nux_ore_metal::render_pass::RenderPassApi for CountingReplayPass {
        fn asAny(&self) -> &dyn std::any::Any {
            self
        }
        fn asAnyMut(&mut self) -> &mut dyn std::any::Any {
            self
        }
        fn intoAny(self: Box<Self>) -> Box<dyn std::any::Any> {
            self
        }
        fn activeToken(&self) -> std::rc::Weak<dyn nux_ore_metal::context::ActiveRenderPass> {
            std::rc::Weak::<ActivePassStub>::new()
        }
        fn setPipeline(&mut self, _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>) {}
        fn setBindGroup(
            &mut self,
            _: u32,
            _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>,
            _: Option<&[u32]>,
            _: u32,
        ) {
        }
        fn setVertexBuffer(
            &mut self,
            _: u32,
            _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>,
            _: u32,
        ) {
        }
        fn setIndexBuffer(
            &mut self,
            _: Option<&nux_ore_metal::gpu_resource::AnyResourceHandle>,
            _: nux_ore_metal::types::IndexFormat,
            _: u32,
        ) {
        }
        fn setViewport(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn setScissorRect(&mut self, _: u32, _: u32, _: u32, _: u32) {}
        fn setStencilReference(&mut self, _: u32) {}
        fn setBlendColor(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn draw(&mut self, _: u32, _: u32, _: u32, _: u32) {
            self.draws.set(self.draws.get() + 1);
        }
        fn drawIndexed(&mut self, _: u32, _: u32, _: u32, _: i32, _: u32) {
            self.draws.set(self.draws.get() + 1);
        }
        fn finish(&mut self) {}
        fn validate(&self) {}
    }

    #[derive(Default)]
    struct ReplayCounts {
        make_bind_group: usize,
        wrap_canvas_sample: usize,
        draws: Rc<Cell<usize>>,
        next_id: u32,
    }

    struct CountingReplayOre {
        base: nux_ore_metal::context::Context,
        counts: Rc<RefCell<ReplayCounts>>,
    }
    impl CountingReplayOre {
        fn alloc(&self) -> u32 {
            let mut c = self.counts.borrow_mut();
            c.next_id += 1;
            c.next_id
        }
        fn make_view(&mut self, w: u32, h: u32) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let tex = self.makeTexture(&nux_ore_metal::types::TextureDesc {
                width: w.max(1),
                height: h.max(1),
                depthOrArrayLayers: 1,
                format: TextureFormat::rgba8unorm,
                renderTarget: true,
                numMipmaps: 1,
                sampleCount: 1,
                ..nux_ore_metal::types::TextureDesc::default()
            })?;
            self.makeTextureViewImpl(&nux_ore_metal::types::TextureViewDesc {
                texture: Some(&tex),
                dimension: nux_ore_metal::types::TextureViewDimension::texture2D,
                aspect: nux_ore_metal::types::TextureAspect::all,
                baseMipLevel: 0,
                mipCount: 1,
                baseLayer: 0,
                layerCount: 1,
            })
        }
    }
    #[allow(non_snake_case)]
    impl nux_ore_metal::context::ContextApi for CountingReplayOre {
        fn contextBase(&self) -> &nux_ore_metal::context::Context {
            &self.base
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
        fn setLastError(&self, msg: &str) {
            self.base.setLastError(msg);
        }
        fn isRecording(&self) -> bool {
            false
        }
        fn makeBuffer(
            &mut self,
            desc: &nux_ore_metal::types::BufferDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredBuffer::new(
                        h, 1, None, None, desc.size, desc.usage,
                    ),
                )
                .erase(),
            )
        }
        fn makeTexture(
            &mut self,
            desc: &nux_ore_metal::types::TextureDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new_texture(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredTexture::new(
                        h, 1, None, None, desc,
                    ),
                )
                .erase(),
            )
        }
        fn makeTextureViewImpl(
            &mut self,
            desc: &nux_ore_metal::types::TextureViewDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredTextureView::new(
                        h,
                        1,
                        None,
                        None,
                        desc.texture.cloned(),
                        desc,
                    ),
                )
                .erase(),
            )
        }
        fn makeSampler(
            &mut self,
            _: &nux_ore_metal::types::SamplerDesc,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredSampler::new(
                        h, 1, None, None,
                    ),
                )
                .erase(),
            )
        }
        fn makeShaderModule(
            &mut self,
            desc: &nux_ore_metal::types::ShaderModuleDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            let mut m =
                nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredShaderModule::new(
                    h, 1, None, None,
                );
            m.base.applyBindingMapFromDesc(desc);
            Some(nux_ore_metal::gpu_resource::ResourceHandle::new(None, m).erase())
        }
        fn makeBindGroupLayout(
            &mut self,
            desc: &nux_ore_metal::types::BindGroupLayoutDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredBindGroupLayout::new(
                        h, 1, None, None, desc,
                    ),
                )
                .erase(),
            )
        }
        fn makePipeline(
            &mut self,
            desc: &nux_ore_metal::types::PipelineDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            let h = self.alloc();
            let p = nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredPipeline::new(
                h, 1, None, None, desc,
            )?;
            Some(nux_ore_metal::gpu_resource::ResourceHandle::new(None, p).erase())
        }
        fn makeBindGroup(
            &mut self,
            desc: &nux_ore_metal::types::BindGroupDesc<'_>,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            self.counts.borrow_mut().make_bind_group += 1;
            let h = self.alloc();
            Some(
                nux_ore_metal::gpu_resource::ResourceHandle::new(
                    None,
                    nux_ore_metal::ore_cmd::ore_deferred_resource::DeferredBindGroup::new(
                        h, 1, None, None, desc,
                    ),
                )
                .erase(),
            )
        }
        fn beginRenderPass(
            &mut self,
            _: &nux_ore_metal::types::RenderPassDesc<'_>,
            _: Option<&mut String>,
        ) -> Option<Box<dyn nux_ore_metal::render_pass::RenderPassApi>> {
            Some(Box::new(CountingReplayPass {
                draws: Rc::clone(&self.counts.borrow().draws),
            }))
        }
        fn beginFrame(&mut self, _: &nux_ore_metal::context::FrameDescriptor) {}
        fn endFrame(&mut self) {}
        fn waitForGPU(&mut self) {}
        unsafe fn wrapCanvasSampleView(
            &mut self,
            canvas: nux_ore_metal::context::CanvasTextureInfo,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            self.counts.borrow_mut().wrap_canvas_sample += 1;
            self.make_view(canvas.width, canvas.height)
        }
        unsafe fn wrapCanvasTextureInfo(
            &mut self,
            canvas: nux_ore_metal::context::CanvasTextureInfo,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            self.make_view(canvas.width, canvas.height)
        }
        unsafe fn wrapCanvasTexture(
            &mut self,
            _: *mut std::ffi::c_void,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            self.make_view(64, 64)
        }
        unsafe fn wrapRiveTexture(
            &mut self,
            _: *mut std::ffi::c_void,
            w: u32,
            h: u32,
        ) -> Option<nux_ore_metal::gpu_resource::AnyResourceHandle> {
            self.make_view(w, h)
        }
        fn shaderTarget(&self) -> ShaderTarget {
            ShaderTarget::wgsl
        }
    }

    struct ReplayBackedCanvas(u32, u32, Rc<dyn RenderImage>);
    impl RenderCanvas for ReplayBackedCanvas {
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
        fn ore_texture_info(&self) -> Option<nux_ore_metal::context::CanvasTextureInfo> {
            Some(nux_ore_metal::context::CanvasTextureInfo {
                canvas: std::ptr::from_ref(self) as *mut std::ffi::c_void,
                texture: std::ptr::from_ref(self) as *mut std::ffi::c_void,
                width: self.0,
                height: self.1,
                owner: None,
            })
        }
        fn begin_frame_with_mode(
            &mut self,
            _: nux_render_api::ColorInt,
            _: nux_render_api::RenderCanvasFrameMode,
        ) -> Result<Box<dyn nux_render_api::RenderCanvasFrame>, nux_render_api::RenderCanvasError>
        {
            Err(nux_render_api::RenderCanvasError::unsupported())
        }
    }

    struct SessionBackedFactory {
        session: DeferredSession,
        host: DeferredCanvasHostHandle,
    }
    struct SessionTokenHost(DeferredSession);
    impl DeferredCanvasHost for SessionTokenHost {
        fn make_content_canvas(&mut self, w: u32, h: u32) -> Option<RenderCanvasHandle> {
            let img: Rc<dyn RenderImage> = Rc::from(NullFactory::new().decode_image(&[]).ok()?);
            Some(Rc::new(RefCell::new(Box::new(ReplayBackedCanvas(w, h, img)))))
        }
        fn content_canvas_image(
            &mut self,
            canvas: &RenderCanvasHandle,
        ) -> Option<Rc<dyn RenderImage>> {
            Some(canvas.borrow().render_image())
        }
        fn begin_canvas_content(
            &mut self,
            canvas: RenderCanvasHandle,
            clear: nux_render_api::ColorInt,
        ) -> Option<Box<dyn nux_render_api::Renderer>> {
            self.0.begin_canvas_content(canvas, clear)
        }
        fn end_canvas_content(&mut self, canvas: &RenderCanvasHandle) {
            self.0.end_canvas_content(canvas);
        }
        fn deferred_frame_commit_token(
            &self,
        ) -> Option<std::sync::Arc<nux_render_api::DeferredFrameCommitToken>> {
            self.0.deferred_frame_commit_token()
        }
    }
    impl Factory for SessionBackedFactory {
        fn ore(&mut self) -> Option<OreContextHandle> {
            self.session.ore()
        }
        fn canvas_content_host(&mut self) -> Option<DeferredCanvasHostHandle> {
            Some(Rc::clone(&self.host))
        }
        fn deferred_canvas_host(&mut self) -> Option<DeferredCanvasHostHandle> {
            Some(Rc::clone(&self.host))
        }
        fn make_deferred_render_canvas(
            &mut self,
            w: u32,
            h: u32,
        ) -> Result<Box<dyn RenderCanvas>, nux_render_api::RenderCanvasError> {
            let img: Rc<dyn RenderImage> = Rc::from(
                NullFactory::new()
                    .decode_image(&[])
                    .map_err(|_| nux_render_api::RenderCanvasError::unsupported())?,
            );
            Ok(Box::new(ReplayBackedCanvas(w, h, img)))
        }
        fn make_render_buffer(
            &mut self,
            t: nux_render_api::RenderBufferType,
            f: nux_render_api::RenderBufferFlags,
            s: usize,
        ) -> Box<dyn nux_render_api::RenderBuffer> {
            self.session.make_render_buffer(t, f, s)
        }
        fn make_linear_gradient(
            &mut self,
            sx: f32,
            sy: f32,
            ex: f32,
            ey: f32,
            c: &[nux_render_api::ColorInt],
            st: &[f32],
        ) -> Box<dyn nux_render_api::RenderShader> {
            self.session.make_linear_gradient(sx, sy, ex, ey, c, st)
        }
        fn make_radial_gradient(
            &mut self,
            cx: f32,
            cy: f32,
            r: f32,
            c: &[nux_render_api::ColorInt],
            st: &[f32],
        ) -> Box<dyn nux_render_api::RenderShader> {
            self.session.make_radial_gradient(cx, cy, r, c, st)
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

    struct Sink {
        factory: PersistentFactory<NullFactory>,
        ore: OreContextHandle,
    }
    impl DeferredFrameSink for Sink {
        fn factory(&mut self) -> PersistentFactoryContext {
            self.factory
                .persistent_context()
                .expect("persistent context")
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

    fn count_wire_ops(ore_commands: &[u8], ore_blobs: &[u8]) -> (usize, usize, usize) {
        let mut reader = OreCommandReader::new(ore_commands, ore_blobs);
        let (mut bgs, mut wraps, mut destroys) = (0usize, 0usize, 0usize);
        while let Some(kind) = reader.next::<CommandType>() {
            match kind {
                CommandType::makeBindGroup => bgs += 1,
                CommandType::wrapCanvasView => wraps += 1,
                CommandType::destroyResource => destroys += 1,
                _ => {}
            }
            reader.skip(ore_payload_size_of(kind));
        }
        (bgs, wraps, destroys)
    }

    let caps = ReplayCaps {
        features: Features::default(),
        featuresKnown: true,
        shaderTarget: ShaderTarget::wgsl,
        canvasTargetFormat: TextureFormat::rgba8unorm,
    };
    let session = DeferredSession::with_caps(caps);
    let host: DeferredCanvasHostHandle = Rc::new(RefCell::new(SessionTokenHost(session.clone())));
    let mut factory = SessionBackedFactory {
        session,
        host: Rc::clone(&host),
    };
    let replay_counts = Rc::new(RefCell::new(ReplayCounts::default()));
    let replay_ore: OreContextHandle = Rc::new(RefCell::new(CountingReplayOre {
        base: nux_ore_metal::new_context_backend_base(Features::default(), None),
        counts: Rc::clone(&replay_counts),
    }));
    let mut replayer = DeferredReplayer::default();
    let mut sink = Sink {
        factory: PersistentFactory::new(NullFactory::new()),
        ore: Rc::clone(&replay_ore),
    };

    // --- Part A: Real DeferredSession + DeferredReplayer FilterGpuCache ---
    let mut filter_cache = FilterGpuCache::new();
    let mut filter_state = FilterSurfaceState::default();
    let src_pooled = host
        .borrow_mut()
        .make_content_canvas(128, 128)
        .expect("pooled src");
    let blur_spec = CssFilterSpec {
        blur_px: 12.0,
        color_matrix: ColorMatrix5x4::saturate(1.3),
        drop_shadow: Some(DropShadowSpec {
            offset_x_px: 2.0,
            offset_y_px: 3.0,
            blur_px: 5.0,
            color: 0x8000_0000,
        }),
        min_decimation_k: 0,
    };

    // Frame 0 (cold): records & replays WrapCanvasView + MakeBindGroup, commits true.
    let _ = filter_cache
        .execute_element_filter(&mut factory, &mut filter_state, &src_pooled, None, &blur_spec)
        .expect("filter f0")
        .expect("filter f0 out");
    factory.session.flush_interleaved_ore();
    let f0 = take_frame(&mut factory.session);
    assert_eq!(
        Rc::strong_count(&src_pooled),
        2, // `src_pooled` + `f0.content_canvases`
        "FilterSurfaceState must not add strong Rc to pooled canvas"
    );
    let (wire_bgs_f0, wire_wraps_f0, _) = count_wire_ops(&f0.ore_commands, &f0.ore_blobs);
    assert!(wire_bgs_f0 >= 4);
    assert!(wire_wraps_f0 >= 2);
    replayer.replay_frame(&f0, &mut sink);
    assert!(f0.frame_commit_token.is_committed());
    drop(f0);
    assert_eq!(
        Rc::strong_count(&src_pooled),
        1,
        "after frame drop, pooled canvas strong_count must be 1 for OffscreenTargetPool reuse"
    );

    // Warm Frames 1..3 with the same pooled source canvas: 0 wire MakeBindGroup,
    // 0 wire WrapCanvasView, 0 replay makeBindGroup, draws > 0 every frame!
    let replay_bgs_after_f0 = replay_counts.borrow().make_bind_group;
    let replay_wraps_after_f0 = replay_counts.borrow().wrap_canvas_sample;
    for _ in 0..3 {
        let draws_before = replay_counts.borrow().draws.get();
        let _ = filter_cache
            .execute_element_filter(&mut factory, &mut filter_state, &src_pooled, None, &blur_spec)
            .expect("filter warm")
            .expect("filter warm out");
        factory.session.flush_interleaved_ore();
        let fw = take_frame(&mut factory.session);
        let (wb, ww, _) = count_wire_ops(&fw.ore_commands, &fw.ore_blobs);
        assert_eq!(wb, 0, "warm deferred FilterRunner frame must emit 0 MakeBindGroup");
        assert_eq!(ww, 0, "warm deferred FilterRunner frame must emit 0 WrapCanvasView");
        replayer.replay_frame(&fw, &mut sink);
        assert!(fw.frame_commit_token.is_committed());
        assert!(replay_counts.borrow().draws.get() > draws_before);
        drop(fw);
        assert_eq!(Rc::strong_count(&src_pooled), 1);
    }
    assert_eq!(replay_counts.borrow().make_bind_group, replay_bgs_after_f0);
    assert_eq!(
        replay_counts.borrow().wrap_canvas_sample,
        replay_wraps_after_f0
    );

    // Abandoned frame with a new canvas -> next frame cleanly rebuilds and commits true!
    let src_resized = host
        .borrow_mut()
        .make_content_canvas(256, 256)
        .expect("resized src");
    let _ = filter_cache
        .execute_element_filter(&mut factory, &mut filter_state, &src_resized, None, &blur_spec)
        .expect("abandoned resized")
        .expect("out");
    factory.session.flush_interleaved_ore();
    let abandoned = take_frame(&mut factory.session);
    assert!(!abandoned.frame_commit_token.is_committed());
    drop(abandoned);

    let draws_before_recover = replay_counts.borrow().draws.get();
    let _ = filter_cache
        .execute_element_filter(&mut factory, &mut filter_state, &src_resized, None, &blur_spec)
        .expect("recovered resized")
        .expect("out");
    factory.session.flush_interleaved_ore();
    let recovered = take_frame(&mut factory.session);
    let (wb_rec, ww_rec, _) = count_wire_ops(&recovered.ore_commands, &recovered.ore_blobs);
    assert!(wb_rec >= 4, "recovery after abandoned resize must re-emit MakeBindGroup");
    assert!(ww_rec >= 2, "recovery after abandoned resize must re-emit WrapCanvasView");
    replayer.replay_frame(&recovered, &mut sink);
    assert!(
        recovered.frame_commit_token.is_committed(),
        "recovered deferred filter frame must commit cleanly with 0 unresolved handles"
    );
    assert!(replay_counts.borrow().draws.get() > draws_before_recover);
    drop(recovered);

    // Dropping old canvas + warm frame on `src_resized` emits DestroyResource for old
    // entries and hits cache with 0 MakeBindGroup / 0 WrapCanvasView!
    drop(src_pooled);
    let _ = filter_cache
        .execute_element_filter(&mut factory, &mut filter_state, &src_resized, None, &blur_spec)
        .expect("warm resized")
        .expect("out");
    factory.session.flush_interleaved_ore();
    let f_warm2 = take_frame(&mut factory.session);
    let (wb2, ww2, _) = count_wire_ops(&f_warm2.ore_commands, &f_warm2.ore_blobs);
    assert_eq!(wb2, 0);
    assert_eq!(ww2, 0);
    replayer.replay_frame(&f_warm2, &mut sink);
    assert!(f_warm2.frame_commit_token.is_committed());
    drop(f_warm2);

    // --- Part B: Real DeferredSession + DeferredReplayer ShaderHookGpuCache ---
    let hook_iface = ShaderInterface {
        hook_kind: ShaderHookKind::LayerEffect,
        geometry: ShaderGeometryKind::Quad,
        reads: ShaderReadFlags {
            uses_layer: true,
            uses_prev: false,
            ..ShaderReadFlags::default()
        },
        ubo_size: 16,
        fields: Vec::new(),
        textures: Vec::new(),
        passes: Vec::new(),
        material_flags: nux_render_api::Material3dFlags::default(),
    };
    let hook_rstb = {
        let nxif = encode_shader_interface(&hook_iface).unwrap();
        let mut wgsl = vec![2u8];
        for (stage, name) in [(0u8, b"vs_main" as &[u8]), (1u8, b"fs_main" as &[u8])] {
            wgsl.push(stage);
            wgsl.extend_from_slice(&(name.len() as u16).to_le_bytes());
            wgsl.extend_from_slice(name);
            wgsl.extend_from_slice(&(name.len() as u16).to_le_bytes());
            wgsl.extend_from_slice(name);
        }
        let src = b"// deferred shader hook bg test";
        wgsl.extend_from_slice(&(src.len() as u32).to_le_bytes());
        wgsl.extend_from_slice(src);
        let bmap_entries: &[(u8, u32, u8, u8, u16, u16)] = &[
            (0, 0, 0, 3, 0, 0),
            (0, 1, 3, 2, u16::MAX, 1),
            (0, 2, 5, 2, u16::MAX, 2),
            (1, 0, 0, 3, 0, 0),
        ];
        let mut bmap = Vec::with_capacity(12 + bmap_entries.len() * 18);
        bmap.extend_from_slice(&[3u8, 2, 18, 0]);
        bmap.extend_from_slice(&(bmap_entries.len() as u32).to_le_bytes());
        bmap.extend_from_slice(&[0u8, 0, 0, 0]);
        for &(g, b, k, v, nvs, nfs) in bmap_entries {
            let space = match k {
                3 => 1u8,
                5 => 2u8,
                _ => 0u8,
            };
            let (vdim, stype) = if k == 3 { (2u8, 1u8) } else { (0u8, 0u8) };
            bmap.push(g);
            bmap.push(b as u8);
            bmap.push(k);
            bmap.push(v);
            bmap.push(space);
            bmap.extend_from_slice(&nvs.to_le_bytes());
            bmap.extend_from_slice(&nfs.to_le_bytes());
            bmap.extend_from_slice(&u16::MAX.to_le_bytes());
            bmap.push(vdim);
            bmap.push(stype);
            bmap.push(0);
            bmap.extend_from_slice(&0u32.to_le_bytes());
        }
        use nux_render_api::shader_asset::{
            RSTB_MAGIC, RSTB_VERSION, WGSL_BINDING_MAP_TARGET, WGSL_SOURCE_TARGET,
        };
        let variants: &[(u8, &[u8])] = &[
            (WGSL_SOURCE_TARGET, &wgsl),
            (WGSL_BINDING_MAP_TARGET, &bmap),
        ];
        let sections: &[(u8, &[u8])] = &[(NUX_INTERFACE_SECTION, &nxif)];
        let mut out = vec![0u8];
        out.extend_from_slice(&RSTB_MAGIC.to_le_bytes());
        out.extend_from_slice(&RSTB_VERSION.to_le_bytes());
        out.push(variants.len() as u8);
        out.push(sections.len() as u8);
        let mut off = 0u32;
        for &(t, blob) in variants {
            out.push(t);
            out.extend_from_slice(&off.to_le_bytes());
            out.extend_from_slice(&(blob.len() as u32).to_le_bytes());
            off += blob.len() as u32;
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

    let mut hook_cache = ShaderHookGpuCache::new();
    let mut hook_state = ShaderHookSurfaceState::default();
    let layer_pooled = host
        .borrow_mut()
        .make_content_canvas(128, 128)
        .expect("pooled layer");
    let ubo = [0u8; 16];
    let params = ShaderHookPassParams {
        asset_id: 42,
        artifact_bytes: &hook_rstb,
        provenance: None,
        interface: &hook_iface,
        frame: NuxFrameUniforms::default(),
        inputs_ubo: &ubo,
        geometry: ShaderHookDrawGeometry::Quad,
        paint_vertices: None,
        width: 128,
        height: 128,
        has_feedback: false,
        depth: false,
        layer_canvas: Some(&layer_pooled),
        user_textures: &[],
        scissor_rect: None,
        allow_capacity_reuse: false,
        allow_user_texture_cache: true,
    };

    // Cold Frame 0 -> commits true.
    let _ = hook_cache
        .execute_pass(&mut factory, &mut hook_state, &params)
        .expect("hook f0")
        .expect("hook out");
    factory.session.flush_interleaved_ore();
    let hf0 = take_frame(&mut factory.session);
    replayer.replay_frame(&hf0, &mut sink);
    assert!(hf0.frame_commit_token.is_committed());
    drop(hf0);
    assert_eq!(Rc::strong_count(&layer_pooled), 1);

    // Warm Frames 1..3: 0 wire MakeBindGroup, 0 wire WrapCanvasView, 0 replay makeBindGroup!
    let hook_replay_bgs = replay_counts.borrow().make_bind_group;
    let hook_replay_wraps = replay_counts.borrow().wrap_canvas_sample;
    for _ in 0..3 {
        let draws_before = replay_counts.borrow().draws.get();
        let _ = hook_cache
            .execute_pass(&mut factory, &mut hook_state, &params)
            .expect("hook warm")
            .expect("hook out");
        factory.session.flush_interleaved_ore();
        let hfw = take_frame(&mut factory.session);
        let (wb, ww, _) = count_wire_ops(&hfw.ore_commands, &hfw.ore_blobs);
        assert_eq!(wb, 0, "warm deferred ShaderHook LayerEffect must emit 0 MakeBindGroup");
        assert_eq!(ww, 0, "warm deferred ShaderHook LayerEffect must emit 0 WrapCanvasView");
        replayer.replay_frame(&hfw, &mut sink);
        assert!(hfw.frame_commit_token.is_committed());
        assert!(replay_counts.borrow().draws.get() > draws_before);
        drop(hfw);
        assert_eq!(Rc::strong_count(&layer_pooled), 1);
    }
    assert_eq!(replay_counts.borrow().make_bind_group, hook_replay_bgs);
    assert_eq!(replay_counts.borrow().wrap_canvas_sample, hook_replay_wraps);

    // Evicting pooled canvases while both `filter_state` and `hook_state` remain culled/idle
    // (never re-executed or cleared) MUST immediately enqueue DestroyResource commands upon
    // `sweep_dead_canvas_bind_groups`, releasing OreResident views/bind groups on next replay!
    let _ = factory.session.take_pending_destroys();
    drop(src_resized);
    drop(layer_pooled);
    let ore_handle = factory.ore().expect("session ore handle");
    nux_render_api::sweep_dead_canvas_bind_groups(&ore_handle);
    let swept = factory.session.take_pending_destroys();
    let (_, _, swept_destroys) = count_wire_ops(&swept.ore_commands, &[]);
    assert!(
        swept_destroys >= 4,
        "sweeping dead pooled canvases on culled filter+hook surfaces must immediately enqueue DestroyResource commands (got {swept_destroys})"
    );

    // Teardown drops all remaining cached resources cleanly and emits DestroyResource commands.
    filter_state.clear();
    hook_state.release_targets();
    let pending = factory.session.take_pending_destroys();
    let (_, _, destroyed) = count_wire_ops(&pending.ore_commands, &[]);
    assert!(
        destroyed > 0,
        "clearing FilterSurfaceState and ShaderHookSurfaceState must enqueue ORE DestroyResource commands"
    );
}
