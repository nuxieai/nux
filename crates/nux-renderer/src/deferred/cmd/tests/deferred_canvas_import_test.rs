//! tests/unit_tests/renderer/deferred_canvas_import_test.cpp through 0515bfec.
//! Image:view() records a sample view; the consumer performs the real wrap at
//! replay, after the canvas content that wrote the source, including when a
//! script writes and samples the same canvas in one frame.
use super::super::{deferred_replayer::*, deferred_session::DeferredSession};
use super::*;
use nux_ore_metal::{
    context::{
        CanvasImageInfo, CanvasTextureInfo, Context, ContextApi, FrameDescriptor, ShaderTarget,
    },
    gpu_resource::AnyResourceHandle,
    render_pass::RenderPassApi,
    types::*,
};
use std::{any::Any, ffi::c_void};

struct RecordingOreContext {
    base: Context,
    sample_wraps: Vec<usize>,
}

impl RecordingOreContext {
    fn new() -> Self {
        Self {
            base: nux_ore_metal::new_context_backend_base(Features::default(), None),
            sample_wraps: Vec::new(),
        }
    }
}

impl ContextApi for RecordingOreContext {
    fn contextBase(&self) -> &Context {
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
    fn makeBuffer(&mut self, _: &BufferDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeTexture(&mut self, _: &TextureDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeTextureViewImpl(&mut self, _: &TextureViewDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeSampler(&mut self, _: &SamplerDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeShaderModule(&mut self, _: &ShaderModuleDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makeBindGroupLayout(&mut self, _: &BindGroupLayoutDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn makePipeline(
        &mut self,
        _: &PipelineDesc<'_>,
        _: Option<&mut String>,
    ) -> Option<AnyResourceHandle> {
        None
    }
    fn makeBindGroup(&mut self, _: &BindGroupDesc<'_>) -> Option<AnyResourceHandle> {
        None
    }
    fn beginRenderPass(
        &mut self,
        _: &RenderPassDesc<'_>,
        _: Option<&mut String>,
    ) -> Option<Box<dyn RenderPassApi>> {
        None
    }
    fn beginFrame(&mut self, _: &FrameDescriptor) {}
    fn endFrame(&mut self) {}
    fn waitForGPU(&mut self) {}
    unsafe fn wrapCanvasTexture(&mut self, _: *mut c_void) -> Option<AnyResourceHandle> {
        None
    }
    unsafe fn wrapCanvasSampleView(
        &mut self,
        canvas: CanvasTextureInfo,
    ) -> Option<AnyResourceHandle> {
        let canvas = nux_render_api::canvas_texture_owner(&canvas).expect("recorded canvas owner");
        self.sample_wraps
            .push(Rc::as_ptr(&canvas) as *const () as usize);
        None
    }
    unsafe fn wrapRiveTexture(
        &mut self,
        _: *mut c_void,
        _: u32,
        _: u32,
    ) -> Option<AnyResourceHandle> {
        None
    }
    fn shaderTarget(&self) -> ShaderTarget {
        ShaderTarget::glsl
    }
}

struct ImportOrderSink {
    foreign_preps: Vec<usize>,
    open_screen: bool,
    ore_frame_ends: u32,
    ore_frame_afters: u32,
    replay_context: Option<PersistentFactoryContext>,
    factory: PersistentFactory<SerializingFactory>,
    ore: Rc<RefCell<RecordingOreContext>>,
    steps: Rc<RefCell<Vec<&'static str>>>,
    content_flushed: Vec<usize>,
    open_canvas: Option<usize>,
}

impl ImportOrderSink {
    fn new() -> Self {
        Self::with_steps(Rc::new(RefCell::new(Vec::new())))
    }

    fn with_steps(steps: Rc<RefCell<Vec<&'static str>>>) -> Self {
        Self {
            foreign_preps: Vec::new(),
            open_screen: true,
            ore_frame_ends: 0,
            ore_frame_afters: 0,
            replay_context: None,
            factory: PersistentFactory::new(SerializingFactory::new()),
            ore: Rc::new(RefCell::new(RecordingOreContext::new())),
            steps,
            content_flushed: Vec::new(),
            open_canvas: None,
        }
    }
}

impl DeferredFrameSink for ImportOrderSink {
    fn prep_foreign_image(&mut self, image: Rc<dyn RenderImage>) -> Option<Rc<dyn RenderImage>> {
        self.foreign_preps.push(image.image_identity());
        Some(image)
    }
    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        self.replay_context.clone()
    }
    fn factory(&mut self) -> PersistentFactoryContext {
        self.factory.persistent_context().unwrap()
    }
    fn ore_context(&mut self) -> Option<OreContextHandle> {
        Some(self.ore.clone())
    }
    fn begin_screen_frame(&mut self, _: u64) -> Option<RendererOwner> {
        self.open_screen.then(|| {
            Rc::new(RefCell::new(
                Box::new(self.factory.borrow().make_renderer()) as Box<dyn Renderer>,
            ))
        })
    }
    fn begin_ore_frame(&mut self) {
        self.steps.borrow_mut().push("ore");
    }
    fn end_ore_frame(&mut self) {
        self.ore_frame_ends += 1;
    }
    fn after_ore_frame(&mut self) {
        self.ore_frame_afters += 1;
    }
    fn begin_canvas_content(
        &mut self,
        canvas: RenderCanvasHandle,
        _: u32,
    ) -> Option<RendererOwner> {
        self.steps.borrow_mut().push("begin");
        self.open_canvas = Some(Rc::as_ptr(&canvas) as *const () as usize);
        Some(Rc::new(RefCell::new(Box::new(
            self.factory.borrow().make_renderer(),
        ))))
    }
    fn end_canvas_content(&mut self) {
        self.steps.borrow_mut().push("content");
        self.content_flushed.push(self.open_canvas.take().unwrap());
    }
}

fn record_canvas_write_and_sample(
    session: &mut DeferredSession,
    canvas: &RenderCanvasHandle,
    clear_color: u32,
) {
    let mut renderer = nux_render_api::DeferredCanvasHost::begin_canvas_content(
        session,
        canvas.clone(),
        clear_color,
    )
    .unwrap();
    let paint = session.make_render_paint();
    let path = session.make_empty_render_path();
    renderer.draw_path(path.as_ref(), paint.as_ref());
    nux_render_api::DeferredCanvasHost::end_canvas_content(session, canvas);
    assert!(session
        .ore_context
        .borrow_mut()
        .recordWrapCanvasImage(nux_render_api::canvas_texture_info(canvas))
        .is_some());
}

// A file asset without a recorder mint id or GPU texture, matching upstream's
// deliberately non-RiveRenderImage test double.
#[derive(Clone)]
struct FakeForeignImage(Rc<()>, nux_render_api::RenderImageSizeState);
impl RenderImage for FakeForeignImage {
    fn image_size_state(&self) -> &nux_render_api::RenderImageSizeState {
        &self.1
    }

    fn as_any(&self) -> &dyn Any {
        self
    }
    fn retain_image(&self) -> Rc<dyn RenderImage> {
        Rc::new(self.clone())
    }
    fn image_identity(&self) -> usize {
        Rc::as_ptr(&self.0) as usize
    }
    fn width(&self) -> u32 {
        self.1.visible_width(8)
    }
    fn height(&self) -> u32 {
        self.1.visible_height(8)
    }
}

#[test]
fn foreign_image_view_resolves_through_registry_not_canvas_table() {
    let mut session = DeferredSession::with_caps(Default::default());
    let image: Rc<dyn RenderImage> = Rc::new(FakeForeignImage(Rc::new(()), Default::default()));
    assert!(session
        .ore_context
        .borrow_mut()
        .recordWrapForeignImageView(CanvasImageInfo {
            identity: image.image_identity(),
            width: 8,
            height: 8,
            owner: Rc::new(image.clone()),
        })
        .is_some());
    session.close_open_range();
    let frame = snapshot_frame(&mut session);
    let mut sink = ImportOrderSink::new();
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    assert_eq!(sink.foreign_preps, [image.image_identity()]);
    assert!(sink.ore.borrow().sample_wraps.is_empty());
}

#[test]
fn canvas_sampled_without_opening_it_this_frame_still_resolves() {
    let mut session = DeferredSession::with_caps(Default::default());
    let canvas = fake_canvas();
    assert!(session
        .ore_context
        .borrow_mut()
        .recordWrapCanvasImage(nux_render_api::canvas_texture_info(&canvas))
        .is_some());
    session.close_open_range();
    let frame = snapshot_frame(&mut session);
    let mut sink = ImportOrderSink::new();
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    assert_eq!(
        sink.ore.borrow().sample_wraps,
        [Rc::as_ptr(&canvas) as *const () as usize]
    );
    assert!(sink.foreign_preps.is_empty());
}

#[test]
fn canvas_written_and_sampled_in_one_frame_wraps_after_its_content() {
    let mut session = DeferredSession::with_caps(Default::default());
    let canvas = fake_canvas();
    record_canvas_write_and_sample(&mut session, &canvas, 0xff000000);
    session.close_open_range();

    let frame = snapshot_frame(&mut session);
    let mut sink = ImportOrderSink::new();
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    let identity = Rc::as_ptr(&canvas) as *const () as usize;
    assert_eq!(sink.ore.borrow().sample_wraps, [identity]);
    assert_eq!(sink.content_flushed, [identity]);
    assert_eq!(&*sink.steps.borrow(), &["begin", "content", "ore"]);
}

struct EnsureOrderCanvas {
    image: Rc<dyn RenderImage>,
    backed: Rc<Cell<bool>>,
}

impl RenderCanvas for EnsureOrderCanvas {
    fn width(&self) -> u32 {
        8
    }
    fn height(&self) -> u32 {
        8
    }
    fn render_image(&self) -> Rc<dyn RenderImage> {
        self.image.clone()
    }
    fn is_backed(&self) -> bool {
        self.backed.get()
    }
    fn begin_frame_with_mode(
        &mut self,
        _: u32,
        _mode: nux_render_api::RenderCanvasFrameMode,
    ) -> Result<Box<dyn RenderCanvasFrame>, RenderCanvasError> {
        Err(RenderCanvasError::unsupported())
    }
}

struct EnsureFactory {
    serializing: SerializingFactory,
    steps: Rc<RefCell<Vec<&'static str>>>,
    backed: Rc<Cell<bool>>,
}
impl Factory for EnsureFactory {
    fn ensure_canvas_backing(&mut self, canvas: &RenderCanvasHandle) {
        assert!(!canvas.borrow().is_backed());
        self.steps.borrow_mut().push("ensure");
        self.backed.set(true);
    }
    fn make_render_buffer(
        &mut self,
        kind: RenderBufferType,
        flags: RenderBufferFlags,
        size: usize,
    ) -> Box<dyn RenderBuffer> {
        self.serializing.make_render_buffer(kind, flags, size)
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
        self.serializing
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
        self.serializing
            .make_radial_gradient(cx, cy, radius, colors, stops)
    }
    fn make_render_path(&mut self, path: RawPath, rule: FillRule) -> Box<dyn RenderPath> {
        self.serializing.make_render_path(path, rule)
    }
    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        self.serializing.make_empty_render_path()
    }
    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        self.serializing.make_render_paint()
    }
    fn decode_image(&mut self, bytes: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.serializing.decode_image(bytes)
    }
}

#[test]
fn first_canvas_content_ensures_backing_before_beginning_the_draw() {
    let steps = Rc::new(RefCell::new(Vec::new()));
    let backed = Rc::new(Cell::new(false));
    let canvas: RenderCanvasHandle = Rc::new(RefCell::new(Box::new(EnsureOrderCanvas {
        image: Rc::new(FakeCanvasImage(Rc::new(()), Default::default())),
        backed: backed.clone(),
    })));
    let mut session = DeferredSession::with_caps(Default::default());
    record_canvas_write_and_sample(&mut session, &canvas, 0xff000000);
    session.close_open_range();

    let frame = snapshot_frame(&mut session);
    let mut sink = ImportOrderSink::with_steps(steps.clone());
    sink.replay_context = PersistentFactory::new(EnsureFactory {
        serializing: SerializingFactory::new(),
        steps: steps.clone(),
        backed,
    })
    .persistent_context();
    assert!(!canvas.borrow().is_backed());
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    assert_eq!(&*steps.borrow(), &["ensure", "begin", "content", "ore"]);
}

#[test]
fn each_recorded_canvas_view_resolves_to_its_own_canvas() {
    let mut session = DeferredSession::with_caps(Default::default());
    let canvas_a = fake_canvas();
    let canvas_b = fake_canvas();
    record_canvas_write_and_sample(&mut session, &canvas_a, 0);
    record_canvas_write_and_sample(&mut session, &canvas_b, 0);
    session.close_open_range();

    let frame = snapshot_frame(&mut session);
    let mut sink = ImportOrderSink::new();
    DeferredReplayer::default().replay_frame(&frame, &mut sink);
    assert_eq!(
        sink.ore.borrow().sample_wraps,
        [
            Rc::as_ptr(&canvas_a) as *const () as usize,
            Rc::as_ptr(&canvas_b) as *const () as usize,
        ]
    );
}

#[test]
fn ore_replay_waits_for_a_successfully_opened_screen_frame() {
    let mut session = DeferredSession::with_caps(Default::default());
    let canvas = fake_canvas();
    record_canvas_write_and_sample(&mut session, &canvas, 0);
    session.close_open_range();

    let frame = snapshot_frame(&mut session);
    let mut sink = ImportOrderSink::new();
    sink.open_screen = false;
    DeferredReplayer::default().replay_frame(&frame, &mut sink);

    // Canvas content runs first, but no one-shot ORE import is consumed
    // unless the host admitted a screen frame. This sink also records begin.
    assert_eq!(&*sink.steps.borrow(), &["begin", "content"]);
    assert!(sink.ore.borrow().sample_wraps.is_empty());
    assert_eq!(sink.ore_frame_ends, 0);
    assert_eq!(sink.ore_frame_afters, 0);
}
