//! Metal branch of tests/gm/ore_gm_helper.hpp, plus the owned Rust GM host.
use crate::deferred::cmd::{deferred_replayer::DeferredFrameSink, render_replay::RendererOwner};
use crate::{
    native_metal::{
        NativeMetalContextOptions, NativeMetalFactory, NativeMetalFrame, NativeMetalTestingWindow,
        ShaderCompilationMode,
    },
    RenderMode,
};
use nux_ore_metal::context::FrameDescriptor;
pub(super) use nux_ore_metal::{
    context::ContextApi, gpu_resource::AnyResourceHandle, render_pass::RenderPassApi, types::*,
};
pub(super) use nux_render_api::*;
use sha2::{Digest, Sha256};
pub(super) use std::{cell::RefCell, rc::Rc};

pub(super) const SIZE: u32 = 256;
pub(super) fn fixture(relative: &str) -> Vec<u8> {
    let path = std::path::Path::new(
        option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")),
    )
    .join("../../fixtures")
    .join(relative);
    std::fs::read(&path)
        .unwrap_or_else(|e| panic!("{}: {e}; run tools/fetch-test-assets.sh", path.display()))
}
pub(super) fn assert_pixels_equal(name: &str, variant: usize, a: &[u8], b: &[u8]) {
    if a != b {
        let save = |suffix: &str, pixels: &[u8]| {
            // A short readback is itself a parity failure. Save each valid
            // image independently, as GMRunner::runParityGM does upstream.
            if pixels.len() != SIZE as usize * SIZE as usize * 4 {
                return;
            }
            let image =
                pixel_compare::RgbaImage::new(SIZE, SIZE, pixels.to_vec()).expect("GM dimensions");
            let path = std::env::temp_dir().join(format!("nuxie-{name}{suffix}.png"));
            if let Err(error) = image.write_png(&path) {
                eprintln!("could not save GM diagnostic {}: {error}", path.display());
            } else {
                eprintln!("GM parity diagnostic: {}", path.display());
            }
        };
        save("_immediate", a);
        save(&format!("_variant{variant}"), b);
    }
    assert_eq!(a.len(), SIZE as usize * SIZE as usize * 4);
    assert_eq!(b.len(), a.len());
    // Upstream gmmain.cpp: parityMaxChannelDiff = atomic ? 8 : 0.
    // This host explicitly selects RasterOrdering, never atomic or fallback.
    assert_eq!(
        a.iter().zip(b).position(|(a, b)| a != b),
        None,
        "non-atomic GM parity differs"
    );
}

pub(super) fn assert_cpp_gm_pixels(name: &str, pixels: Vec<u8>) {
    assert_cpp_gm_pixels_with_size(name, SIZE, SIZE, pixels);
}

pub(super) fn assert_cpp_gm_pixels_with_size(name: &str, width: u32, height: u32, pixels: Vec<u8>) {
    let actual = pixel_compare::RgbaImage::new(width, height, pixels).expect("GM dimensions");
    let path = std::path::Path::new(
        option_env!("BAZEL_CARGO_MANIFEST_DIR").unwrap_or(env!("CARGO_MANIFEST_DIR")),
    )
    .join(format!(
        "../../fixtures/renderer/reference/metal/gm/{name}.png"
    ));
    let expected = pixel_compare::RgbaImage::read_png(path).expect("pinned C++ GM capture");
    assert_matches_metal_reference(name, &expected, &actual);
}

/// A live Metal frame against its checked-in Metal reference. The references
/// were captured on one Apple GPU and the frame may be drawn on another, so
/// this is the shared cross-GPU rule (`GpuTolerance::GPU_EDGES`, UNIV-6384),
/// not an exact match. Comparisons within one run stay exact.
pub(super) fn assert_matches_metal_reference(
    name: &str,
    expected: &pixel_compare::RgbaImage,
    actual: &pixel_compare::RgbaImage,
) {
    let report =
        pixel_compare::compare_gpu(expected, actual, pixel_compare::GpuTolerance::GPU_EDGES)
            .expect("same GM dimensions");
    if !report.within_tolerance {
        let diagnostic = std::env::temp_dir().join(format!("nuxie-{name}-actual.png"));
        actual.write_png(&diagnostic).expect("GM diagnostic PNG");
        eprintln!("actual GM pixels: {}", diagnostic.display());
    }
    assert!(report.within_tolerance, "{name}: {report}");
}

enum Frame {
    Screen(NativeMetalFrame),
    Canvas(Box<dyn RenderCanvasFrame>),
}
impl Frame {
    fn renderer(&mut self) -> &mut dyn Renderer {
        match self {
            Self::Screen(f) => f,
            Self::Canvas(f) => f.renderer(),
        }
    }
}
struct FrameRenderer(Rc<RefCell<Option<Frame>>>);
impl Renderer for FrameRenderer {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .apply_layer_mask(mask, sampler, mode);
    }
    fn draw_image_mesh_instanced(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        instances: Option<&nux_render_api::ImageMeshInstancesHandle>,
    ) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .draw_image_mesh_instanced(
                image,
                sampler,
                vertices,
                uv_coords,
                indices,
                vertex_count,
                index_count,
                instances,
            );
    }
    fn save(&mut self) {
        self.0.borrow_mut().as_mut().unwrap().renderer().save();
    }
    fn restore(&mut self) {
        self.0.borrow_mut().as_mut().unwrap().renderer().restore();
    }
    fn transform(&mut self, m: Mat2D) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .transform(m);
    }
    fn draw_path(&mut self, p: &dyn RenderPath, paint: &dyn RenderPaint) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .draw_path(p, paint);
    }
    fn clip_path(&mut self, p: &dyn RenderPath) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .clip_path(p);
    }
    fn clip_stroke(&mut self, p: &dyn RenderPath, params: &StrokeParams) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .clip_stroke(p, params);
    }
    fn draw_image(&mut self, i: Option<&dyn RenderImage>, s: ImageSampler, b: BlendMode, o: f32) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .draw_image(i, s, b, o);
    }

    fn draw_image_with_additiveness(
        &mut self,
        i: Option<&dyn RenderImage>,
        s: ImageSampler,
        b: BlendMode,
        o: f32,
        additiveness: f32,
    ) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .draw_image_with_additiveness(i, s, b, o, additiveness);
    }
    fn draw_image_mesh(
        &mut self,
        i: Option<&dyn RenderImage>,
        s: ImageSampler,
        v: Option<&dyn RenderBuffer>,
        u: Option<&dyn RenderBuffer>,
        idx: Option<&dyn RenderBuffer>,
        vc: u32,
        ic: u32,
        b: BlendMode,
        o: f32,
    ) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .draw_image_mesh(i, s, v, u, idx, vc, ic, b, o);
    }

    fn draw_image_mesh_with_additiveness(
        &mut self,
        i: Option<&dyn RenderImage>,
        s: ImageSampler,
        v: Option<&dyn RenderBuffer>,
        u: Option<&dyn RenderBuffer>,
        idx: Option<&dyn RenderBuffer>,
        vc: u32,
        ic: u32,
        b: BlendMode,
        o: f32,
        additiveness: f32,
    ) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .draw_image_mesh_with_additiveness(i, s, v, u, idx, vc, ic, b, o, additiveness);
    }
    fn modulate_opacity(&mut self, o: f32) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .modulate_opacity(o);
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        self.0
            .borrow_mut()
            .as_mut()
            .unwrap()
            .renderer()
            .modulate_color(color, replace);
    }
    fn current_transform(&self) -> Option<Mat2D> {
        // A query must never panic on a slot another call is using.
        self.0
            .try_borrow_mut()
            .ok()?
            .as_mut()
            .and_then(|frame| frame.renderer().current_transform())
    }
    fn current_modulated_opacity(&self) -> Option<f32> {
        self.0
            .try_borrow_mut()
            .ok()?
            .as_mut()
            .and_then(|frame| frame.renderer().current_modulated_opacity())
    }
    fn has_active_clip(&self) -> Option<bool> {
        self.0
            .try_borrow_mut()
            .ok()?
            .as_mut()
            .and_then(|frame| frame.renderer().has_active_clip())
    }
}

pub(super) struct GmHost {
    pub factory: PersistentFactory<NativeMetalFactory>,
    pub ore: OreContextHandle,
    screen: Rc<RefCell<Option<Frame>>>,
    canvas: Rc<RefCell<Option<Frame>>>,
    active_canvas: Option<RenderCanvasHandle>,
    window: NativeMetalTestingWindow,
    clear: u32,
    screen_initialized: bool,
    target_preserved: bool,
    // Offscreen frames opened while replaying, i.e. how many times content
    // was actually rasterized into a canvas (a4dbc3ff TestingWindowFrameSink).
    canvas_frames: usize,
    frame_mode_override: Option<RenderCanvasFrameMode>,
}
impl GmHost {
    pub fn new(clear: u32) -> Self {
        Self::with_screen(clear, true)
    }
    pub fn with_screen(clear: u32, open: bool) -> Self {
        Self::with_size(clear, open, SIZE, SIZE)
    }
    pub fn with_size(clear: u32, open: bool, width: u32, height: u32) -> Self {
        Self::with_mode(clear, open, width, height, RenderMode::RasterOrdering)
    }
    pub fn with_mode(clear: u32, open: bool, width: u32, height: u32, mode: RenderMode) -> Self {
        let mut native_factory = NativeMetalFactory::new_with_mode_and_context_options(
            width,
            height,
            mode,
            NativeMetalContextOptions {
                // gmmain.cpp and goldens.cpp choose this before the Metal
                // window is created, so paired captures use the same shaders.
                shader_compilation_mode: ShaderCompilationMode::AlwaysSynchronous,
                ..NativeMetalContextOptions::default()
            },
        )
        .expect("live Metal GM factory");
        // Upstream gmmain.cpp and goldens.cpp disable time-budgeted
        // triangulation for every comparison frame.
        native_factory.use_deterministic_validation_thresholds();
        let window = native_factory.testing_window().expect("GM Metal window");
        let mut factory = PersistentFactory::new(native_factory);
        let ore = factory.ore().expect("live Metal ORE context");
        let frame = open.then(|| {
            Frame::Screen(
                factory
                    .borrow()
                    .begin_frame(clear)
                    .expect("GM screen frame"),
            )
        });
        Self {
            factory,
            ore,
            screen: Rc::new(RefCell::new(frame)),
            canvas: Rc::new(RefCell::new(None)),
            active_canvas: None,
            window,
            clear,
            screen_initialized: open,
            target_preserved: false,
            canvas_frames: 0,
            frame_mode_override: None,
        }
    }
    pub fn set_frame_mode(&mut self, mode: RenderCanvasFrameMode) {
        assert!(!self.screen_initialized);
        self.factory.borrow().testing_set_frame_mode(mode);
        self.frame_mode_override = Some(mode);
    }
    /// GM FrameOptions::doClear = false: the ORE pass supplies the background.
    pub fn open_preserving_screen(&mut self) {
        assert!(!self.screen_initialized);
        let frame = self
            .factory
            .borrow()
            .begin_frame_preserving()
            .expect("GM preserving frame");
        *self.screen.borrow_mut() = Some(Frame::Screen(frame));
        self.screen_initialized = true;
    }
    pub fn canvas_frames(&self) -> usize {
        self.canvas_frames
    }
    pub fn screen(&self) -> RendererOwner {
        Rc::new(RefCell::new(Box::new(FrameRenderer(self.screen.clone()))))
    }
    pub fn canvas(&mut self, w: u32, h: u32) -> RenderCanvasHandle {
        Rc::new(RefCell::new(
            self.factory.make_render_canvas(w, h).expect("GM canvas"),
        ))
    }
    pub fn deferred_canvas(&mut self, w: u32, h: u32) -> RenderCanvasHandle {
        Rc::new(RefCell::new(
            self.factory
                .make_deferred_render_canvas(w, h)
                .expect("GM deferred canvas"),
        ))
    }
    // testing_window_metal_texture.mm::beginOreFrame uses beginFrame({});
    // Metal allocates its own command buffer on the shared renderer queue.
    pub fn begin_ore(&self) {
        self.ore
            .borrow_mut()
            .beginFrame(&FrameDescriptor::new(0, 0));
    }
    pub fn end_ore(&self) {
        self.ore.borrow_mut().endFrame();
    }
    pub fn finish(mut self) -> Vec<u8> {
        self.finish_frame()
    }
    pub fn finish_frame(&mut self) -> Vec<u8> {
        let frame = self
            .screen
            .borrow_mut()
            .take()
            .expect("GM screen was drawn");
        self.screen_initialized = false;
        match frame {
            Frame::Screen(frame) => frame
                .finish_testing_window(&mut self.window)
                .expect("GM Metal readback"),
            Frame::Canvas(_) => unreachable!(),
        }
    }

    fn flush_screen(&mut self) {
        let frame = self.screen.borrow_mut().take();
        if let Some(Frame::Screen(frame)) = frame {
            frame
                .flush_testing_window(&mut self.window)
                .expect("GM screen flush");
        }
    }
}
impl DeferredFrameSink for GmHost {
    fn frame_mode(&self) -> nux_render_api::RenderCanvasFrameMode {
        self.frame_mode_override
            .unwrap_or_else(|| self.factory.borrow().render_mode().canvas_frame_mode())
    }
    fn factory(&mut self) -> PersistentFactoryContext {
        self.factory.persistent_context().unwrap()
    }
    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        self.factory.persistent_context()
    }
    fn target_render_target(&mut self) -> Option<nux_ore_metal::context::RenderTargetInfo> {
        self.factory.borrow().ore_render_target()
    }
    fn set_target_preserved(&mut self, preserved: bool) {
        self.target_preserved = preserved;
    }
    fn begin_screen_frame(&mut self, target: u64) -> Option<RendererOwner> {
        assert_eq!(target, 0);
        // TestingWindowFrameSink flushes any open main bracket and resumes that same
        // target with preserve. Only the first bracket performs its clear.
        self.flush_screen();
        let frame = if self.screen_initialized || self.target_preserved {
            self.factory.borrow().begin_frame_preserving()
        } else {
            self.factory.borrow().begin_frame(self.clear)
        };
        *self.screen.borrow_mut() = Some(Frame::Screen(frame.expect("GM screen frame")));
        self.screen_initialized = true;
        Some(self.screen())
    }
    fn begin_ore_frame(&mut self) {
        self.begin_ore();
    }
    fn end_ore_frame(&mut self) {
        self.end_ore();
    }
    fn begin_canvas_content(
        &mut self,
        canvas: RenderCanvasHandle,
        clear: u32,
    ) -> Option<RendererOwner> {
        self.flush_screen();
        assert!(self.canvas.borrow().is_none());
        self.canvas_frames += 1;
        let mode = self.canvas_mode(&canvas);
        *self.canvas.borrow_mut() = Some(Frame::Canvas(
            canvas
                .borrow_mut()
                .begin_frame_with_mode(clear, mode)
                .expect("GM canvas frame"),
        ));
        self.active_canvas = Some(canvas);
        Some(Rc::new(RefCell::new(Box::new(FrameRenderer(
            self.canvas.clone(),
        )))))
    }
    fn end_canvas_content(&mut self) {
        let Some(canvas) = self.active_canvas.as_ref() else {
            return;
        };
        self.window
            .flush_canvas(canvas)
            .expect("GM window canvas flush");
        self.canvas.borrow_mut().take();
        self.active_canvas = None;
    }
}

#[test]
fn canvas_first_window_flush_is_lazy_and_survives_screen_begin() {
    let expected = GmHost::new(0xff203040).finish();
    let mut host = GmHost::with_screen(0xff203040, false);
    assert_eq!(host.window.pending_command_identity(), None);
    // Multiple canvas flushes must each commit; otherwise the second one
    // blocks forever on the render-context buffer ring.
    for _ in 0..3 {
        let canvas = host.canvas(32, 32);
        host.begin_canvas_content(canvas, 0xff00ff00).unwrap();
        host.end_canvas_content();
        assert!(host.window.pending_command_identity().is_some());
    }
    let pending = host.window.pending_command_identity();
    host.begin_screen_frame(0).unwrap();
    assert_eq!(host.window.pending_command_identity(), pending);
    let actual = host.finish_frame();
    assert_eq!(host.window.pending_command_identity(), None);
    assert_pixels_equal("canvas_first_window_flush", 1, &expected, &actual);
}

#[test]
fn screen_canvas_screen_brackets_preserve_main_pixels() {
    let render = |interrupt: bool| {
        let mut host = GmHost::new(0xff203040);
        let mut raw = RawPath::new();
        raw.add_rect(Aabb::new(16.0, 24.0, 64.0, 80.0));
        let path = host.factory.make_render_path(raw, FillRule::NonZero);
        let mut paint = host.factory.make_render_paint();
        paint.color(0xffc04020);
        host.screen()
            .borrow_mut()
            .draw_path(path.as_ref(), paint.as_ref());
        if interrupt {
            let canvas = host.canvas(32, 32);
            host.begin_canvas_content(canvas, 0xff00ff00).unwrap();
            host.end_canvas_content();
            host.begin_screen_frame(0).unwrap();
        }
        host.finish()
    };
    assert_pixels_equal(
        "screen_canvas_screen_brackets_preserve_main_pixels",
        1,
        &render(false),
        &render(true),
    );
}

pub(super) fn wrap_canvas(
    ctx: &mut dyn ContextApi,
    canvas: &RenderCanvasHandle,
) -> AnyResourceHandle {
    // The retained typed canvas owns both native pointers throughout wrapping.
    unsafe { ctx.wrapCanvasTextureInfo(nux_render_api::canvas_texture_info(canvas)) }
        .expect("GM target view")
}
pub(super) fn target_format(view: &AnyResourceHandle) -> TextureFormat {
    view.textureViewBase().unwrap().texture().format().unwrap()
}
pub(super) fn triangle_bytes() -> Vec<u8> {
    [
        [0.0f32, 0.6, 1.0, 0.2, 0.2, 1.0],
        [-0.6, -0.6, 0.2, 1.0, 0.2, 1.0],
        [0.6, -0.6, 0.2, 0.2, 1.0, 1.0],
    ]
    .into_iter()
    .flatten()
    .flat_map(f32::to_ne_bytes)
    .collect()
}
pub(super) fn vertex_buffer(ctx: &mut dyn ContextApi, label: &str) -> AnyResourceHandle {
    try_vertex_buffer(ctx, label).expect("GM vertex buffer")
}
pub(super) fn try_vertex_buffer(
    ctx: &mut dyn ContextApi,
    label: &str,
) -> Option<AnyResourceHandle> {
    let bytes = triangle_bytes();
    ctx.makeBuffer(&BufferDesc {
        usage: BufferUsage::vertex,
        size: bytes.len() as u32,
        data: Some(&bytes),
        immutable: false,
        label: Some(label),
    })
}
pub(super) const K_DEPTH_SAMPLE_WITNESS: u32 = 13;

pub(super) fn shader(ctx: &mut dyn ContextApi, id: u32) -> AnyResourceHandle {
    try_shader(ctx, id).unwrap_or_else(|| panic!("GM shader: {}", ctx.lastError()))
}
pub(super) fn try_shader(ctx: &mut dyn ContextApi, id: u32) -> Option<AnyResourceHandle> {
    use nux_render_api::shader_asset::RstbIndex;
    let header = fixture("gm/ore_gm_shaders.rstb.hpp");
    assert_eq!(
        format!("{:x}", Sha256::digest(&header)),
        "bacf4171d4bb287416440747585d9cc22cc7ad8717d8e29ab2fecc684b85e619"
    );
    let header = String::from_utf8(header).unwrap();
    let data = header
        .split("kShaderData")
        .nth(1)
        .unwrap()
        .split_once('{')
        .unwrap()
        .1
        .split_once('}')
        .unwrap()
        .0;
    let bytes: Vec<u8> = data
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| u8::from_str_radix(s.trim_start_matches("0x"), 16).unwrap())
        .collect();
    // Exact kShaderOffsets in the e3b9461b source header; not the older .rstb.
    const OFFSETS: [usize; 17] = [
        0, 5058, 10075, 17597, 29646, 37479, 44210, 49931, 55986, 61707, 69844, 78289, 83882,
        92467, 99060, 111257, 120623,
    ];
    let mut envelope = vec![0];
    envelope.extend_from_slice(&bytes[OFFSETS[id as usize]..OFFSETS[id as usize + 1]]);
    let asset = RstbIndex::parse(&envelope).expect("valid RSTB shader fixture");
    let blob = asset.variant(2).unwrap_or(&[]);
    let binding_map = asset.variant(10).unwrap_or(&[]);
    assert!(!blob.is_empty() && !binding_map.is_empty());
    let mut views = Vec::new();
    let mut code = None;
    let mut size = 0;
    assert!(
        nux_ore_metal::rstb_entry_container::parseWholeModuleContainer(
            Some(blob),
            blob.len() as u32,
            &mut views,
            Some(&mut code),
            Some(&mut size)
        )
    );
    let pair_bytes = asset
        .texture_sampler_pairs()
        .iter()
        .flat_map(|pair| {
            [
                pair.texture_group,
                pair.texture_binding,
                pair.sampler_group,
                pair.sampler_binding,
            ]
        })
        .collect::<Vec<_>>();
    ctx.makeShaderModule(&ShaderModuleDesc {
        code,
        codeSize: size,
        bindingMapBytes: Some(binding_map),
        bindingMapSize: binding_map.len() as u32,
        texSamplerPairBytes: (!pair_bytes.is_empty()).then_some(pair_bytes.as_slice()),
        texSamplerPairSize: pair_bytes.len() as u32,
        shaderAssetId: 0x80000000 + id,
        ..Default::default()
    })
}
pub(super) fn triangle_pipeline(
    ctx: &mut dyn ContextApi,
    module: &AnyResourceHandle,
    format: TextureFormat,
    label: &str,
) -> AnyResourceHandle {
    triangle_pipeline_with_stride(ctx, module, format, label, 24)
}
pub(super) fn triangle_pipeline_with_stride(
    ctx: &mut dyn ContextApi,
    module: &AnyResourceHandle,
    format: TextureFormat,
    label: &str,
    stride: u32,
) -> AnyResourceHandle {
    try_triangle_pipeline_with_stride(ctx, module, format, label, stride)
        .unwrap_or_else(|| panic!("GM pipeline: {}", ctx.lastError()))
}
pub(super) fn try_triangle_pipeline_with_stride(
    ctx: &mut dyn ContextApi,
    module: &AnyResourceHandle,
    format: TextureFormat,
    label: &str,
    stride: u32,
) -> Option<AnyResourceHandle> {
    let attrs = [
        VertexAttribute {
            offset: 0,
            shaderSlot: 0,
            format: VertexFormat::float2,
            ..Default::default()
        },
        VertexAttribute {
            offset: 8,
            shaderSlot: 1,
            format: VertexFormat::float4,
            ..Default::default()
        },
    ];
    let layouts = [VertexBufferLayout {
        stride,
        stepMode: VertexStepMode::vertex,
        attributes: Some(&attrs),
        attributeCount: 2,
    }];
    let mut desc = PipelineDesc {
        vertexModule: Some(module),
        fragmentModule: Some(module),
        vertexBuffers: Some(&layouts),
        vertexBufferCount: 1,
        label: Some(label),
        ..Default::default()
    };
    desc.colorTargets[0].format = format;
    ctx.makePipeline(&desc, None)
}
pub(super) fn pass_desc<'a>(
    view: &'a AnyResourceHandle,
    label: Option<&'a str>,
    color: [f32; 4],
) -> RenderPassDesc<'a> {
    let mut desc = RenderPassDesc {
        label,
        ..Default::default()
    };
    desc.colorAttachments[0] = ColorAttachment {
        view: Some(view),
        loadOp: LoadOp::clear,
        storeOp: StoreOp::store,
        clearColor: ClearColor {
            r: color[0],
            g: color[1],
            b: color[2],
            a: color[3],
        },
        ..Default::default()
    };
    desc
}
pub(super) fn triangle_pass(
    pass: &mut dyn RenderPassApi,
    pipeline: &AnyResourceHandle,
    vb: &AnyResourceHandle,
) {
    pass.setPipeline(Some(pipeline));
    pass.setVertexBuffer(0, Some(vb), 0);
    pass.setViewport(0.0, 0.0, 256.0, 256.0, 0.0, 1.0);
    pass.draw(3, 1, 0, 0);
    pass.finish();
}
pub(super) fn draw_canvas(
    renderer: &mut dyn Renderer,
    canvas: &RenderCanvasHandle,
    x: f32,
    y: f32,
) {
    renderer.save();
    renderer.translate(x, y);
    renderer.draw_image(
        Some(canvas.borrow().render_image().as_ref()),
        ImageSampler {
            filter: ImageFilter::Nearest,
            ..Default::default()
        },
        BlendMode::SrcOver,
        1.0,
    );
    renderer.restore();
}
// The triangle GMs do not apply even an identity transform around this draw.
pub(super) fn draw_canvas_at_origin(renderer: &mut dyn Renderer, canvas: &RenderCanvasHandle) {
    renderer.save();
    renderer.draw_image(
        Some(canvas.borrow().render_image().as_ref()),
        ImageSampler {
            filter: ImageFilter::Nearest,
            ..Default::default()
        },
        BlendMode::SrcOver,
        1.0,
    );
    renderer.restore();
}
pub(super) fn layout_from_shader(
    ctx: &mut dyn ContextApi,
    shader: &AnyResourceHandle,
    group: u32,
) -> AnyResourceHandle {
    nux_ore_metal::bind_group_layout::makeBindGroupLayoutFromShader(
        ctx,
        shader.shaderModuleBase(),
        group,
        &[],
    )
    .expect("GM reflected layout")
}
