//! Android's recorded producer and native Vulkan replay boundary.
use super::{ApiFailure, renderer_failure};
use crate::NuxStatus;
use nux::render_api::{
    BlendMode, ImageSampler, Mat2D, PersistentFactoryContext, RawPath, RenderCanvasFrame,
    RenderCanvasHandle,
};
use nux::{
    ColorInt, Factory, FillRule, GpuCanvasError, GpuCanvasShader, GpuCanvasShaderArtifact,
    GpuCanvasShaderLoad, GpuCanvasShaderProfile, ImageDecodeError, PersistentFactory, RenderBuffer,
    RenderBufferFlags, RenderBufferType, RenderGpuCanvasShader, RenderImage, RenderPaint,
    RenderPath, RenderShader, Renderer,
};
use nux_renderer::deferred::cmd::{
    deferred_replayer::{DeferredFrameSink, DeferredReplayer},
    deferred_session::{DeferredSession, ReplayCaps},
    render_replay::RendererOwner,
};
use nux_renderer::{NativeVulkanFactory, NativeVulkanFrame, RenderMode, RendererError};
use std::{cell::RefCell, rc::Rc, sync::Arc};

pub(crate) struct AndroidVulkanFactory {
    // The import factory is the source DeferredSession; its real render
    // context remains a separately borrowable owner used only by replay.
    pub(super) session: DeferredSession,
    pub(super) replayer: Rc<RefCell<DeferredReplayer>>,
    pub(super) destroy_drain: Rc<crate::DeferredDestroyDrain>,
    pub(super) native: PersistentFactory<NativeVulkanFactory>,
}

impl AndroidVulkanFactory {
    pub(super) fn new(inner: NativeVulkanFactory) -> Self {
        let mut native = PersistentFactory::new(inner);
        let caps = native
            .ore()
            .map(|ore| ReplayCaps::from(&*ore.borrow()))
            .unwrap_or_default();
        let mut session = DeferredSession::with_caps(caps);
        session.bind_render_context(native.persistent_context());
        session
            .ore_context
            .borrow_mut()
            .setTarget(native.borrow().ore_target_desc());
        let replayer = Rc::new(RefCell::new(DeferredReplayer::default()));
        let destroy_drain = crate::DeferredDestroyDrain::new_vulkan(
            session.clone(),
            Rc::clone(&replayer),
            native.clone(),
        );
        Self {
            session,
            replayer,
            destroy_drain,
            native,
        }
    }

    pub(super) fn destroy_drain_weak(&self) -> std::rc::Weak<crate::DeferredDestroyDrain> {
        Rc::downgrade(&self.destroy_drain)
    }

    pub(super) fn drain_pending_destroys(&self) {
        self.destroy_drain.drain();
    }

    pub(super) fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        self.native.borrow_mut().resize(width, height)?;
        self.session
            .ore_context
            .borrow_mut()
            .setTarget(self.native.borrow().ore_target_desc());
        Ok(())
    }

    pub(super) fn upload_rgba8_premul_srgb(
        &mut self,
        width: u32,
        height: u32,
        row_bytes: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, RendererError> {
        // Explicit host image uploads remain real retained foreign images.
        // DeferredRenderer registers them when a recorded draw references one.
        self.native
            .borrow_mut()
            .upload_canonical_rgba8_premul_srgb(width, height, row_bytes, pixels)
    }
}

impl AndroidVulkanFactory {
    /// # Safety
    /// See `NativeVulkanFactory::import_hardware_buffer`.
    #[cfg(target_os = "android")]
    pub(super) unsafe fn import_hardware_buffer(
        &mut self,
        textures: &mut nux_renderer::ExternalImageTextures,
        buffer: std::ptr::NonNull<std::ffi::c_void>,
        geometry: nux_renderer::VideoFrameGeometry,
        color: Option<nux_renderer::VideoColor>,
    ) -> Result<std::rc::Rc<dyn RenderImage>, RendererError> {
        unsafe {
            self.native
                .borrow_mut()
                .import_hardware_buffer(textures, buffer, geometry, color)
        }
    }
}

impl Factory for AndroidVulkanFactory {
    fn supports_layer_mask(&self) -> bool {
        Factory::supports_layer_mask(&self.session)
    }
    fn render_frame_id(&self) -> Option<u64> {
        Factory::render_frame_id(&self.session)
    }
    fn make_image_mesh_instances(
        &mut self,
        count: usize,
    ) -> nux::render_api::ImageMeshInstancesHandle {
        self.session.make_image_mesh_instances(count)
    }
    fn ore(&mut self) -> Option<nux::render_api::OreContextHandle> {
        self.session.ore()
    }
    fn render_context(&mut self) -> Option<nux::render_api::PersistentFactoryContext> {
        self.session.render_context()
    }
    fn deferred_canvas_host(&mut self) -> Option<nux::render_api::DeferredCanvasHostHandle> {
        self.session.deferred_canvas_host()
    }
    fn canvas_content_host(&mut self) -> Option<nux::render_api::DeferredCanvasHostHandle> {
        self.session.canvas_content_host()
    }
    fn make_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn nux::render_api::RenderCanvas>, nux::render_api::RenderCanvasError> {
        self.native.make_render_canvas(width, height)
    }
    fn make_deferred_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn nux::render_api::RenderCanvas>, nux::render_api::RenderCanvasError> {
        self.native.make_deferred_render_canvas(width, height)
    }
    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        self.session
            .make_render_buffer(buffer_type, flags, size_in_bytes)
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
        self.session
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
        self.session
            .make_radial_gradient(cx, cy, radius, colors, stops)
    }

    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.session.make_angular_gradient(colors, stops)
    }

    fn make_render_path(&mut self, raw_path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        self.session.make_render_path(raw_path, fill_rule)
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        self.session.make_empty_render_path()
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        self.session.make_render_paint()
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.session.decode_image(data)
    }

    fn make_gpu_canvas_shader(
        &mut self,
        shader: &GpuCanvasShader,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.session.make_gpu_canvas_shader(shader)
    }

    fn load_gpu_canvas_shader(&mut self, shader: &GpuCanvasShader) -> GpuCanvasShaderLoad {
        self.session.load_gpu_canvas_shader(shader)
    }

    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        self.session.gpu_canvas_shader_profile()
    }
    fn make_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.session.make_gpu_canvas_shader_artifact(shader)
    }
    fn load_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> GpuCanvasShaderLoad {
        self.session.load_gpu_canvas_shader_artifact(shader)
    }
    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.session.make_gpu_canvas_shader_occurrence(prepared)
    }
}

enum ReplayFrame {
    Screen(NativeVulkanFrame),
    Canvas(Box<dyn RenderCanvasFrame>),
}

impl ReplayFrame {
    fn renderer(&mut self) -> &mut dyn Renderer {
        match self {
            Self::Screen(frame) => frame,
            Self::Canvas(frame) => frame.renderer(),
        }
    }
}

// The replayer owns renderer projections independently of the sink. Each
// projection retains the same frame slot, never a borrowed native pointer.
struct ReplayFrameRenderer(Rc<RefCell<Option<ReplayFrame>>>);

impl Renderer for ReplayFrameRenderer {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux::render_api::LayerMaskMode,
    ) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().apply_layer_mask(mask, sampler, mode);
        }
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
        instances: Option<&nux::render_api::ImageMeshInstancesHandle>,
    ) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().draw_image_mesh_instanced(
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
    }
    fn save(&mut self) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().save();
        }
    }
    fn restore(&mut self) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().restore();
        }
    }
    fn transform(&mut self, transform: Mat2D) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().transform(transform);
        }
    }
    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().draw_path(path, paint);
        }
    }
    fn clip_path(&mut self, path: &dyn RenderPath) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().clip_path(path);
        }
    }
    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nux::render_api::StrokeParams) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().clip_stroke(path, params);
        }
    }
    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend: BlendMode,
        opacity: f32,
    ) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().draw_image(image, sampler, blend, opacity);
        }
    }

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().draw_image_with_additiveness(
                image,
                sampler,
                blend,
                opacity,
                additiveness,
            );
        }
    }
    fn draw_image_mesh(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uvs: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend: BlendMode,
        opacity: f32,
    ) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().draw_image_mesh(
                image,
                sampler,
                vertices,
                uvs,
                indices,
                vertex_count,
                index_count,
                blend,
                opacity,
            );
        }
    }

    fn draw_image_mesh_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uvs: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().draw_image_mesh_with_additiveness(
                image,
                sampler,
                vertices,
                uvs,
                indices,
                vertex_count,
                index_count,
                blend,
                opacity,
                additiveness,
            );
        }
    }
    fn modulate_opacity(&mut self, opacity: f32) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().modulate_opacity(opacity);
        }
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        if let Some(frame) = self.0.borrow_mut().as_mut() {
            frame.renderer().modulate_color(color, replace);
        }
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
}

// Replay GPU and offscreen content before opening the screen readback frame.
pub(super) struct AndroidVulkanFrameSink {
    native: PersistentFactory<NativeVulkanFactory>,
    persistent_context: PersistentFactoryContext,
    clear_color: ColorInt,
    screen: Rc<RefCell<Option<ReplayFrame>>>,
    canvas: Rc<RefCell<Option<ReplayFrame>>>,
    failure: Option<ApiFailure>,
}

impl AndroidVulkanFrameSink {
    pub(super) fn new(
        native: PersistentFactory<NativeVulkanFactory>,
        clear_color: ColorInt,
    ) -> Result<Self, ApiFailure> {
        let persistent_context = native.persistent_context().ok_or_else(|| {
            ApiFailure::new(
                NuxStatus::RuntimeError,
                "native Vulkan factory has no persistent context",
            )
        })?;
        Ok(Self {
            native,
            persistent_context,
            clear_color,
            screen: Rc::new(RefCell::new(None)),
            canvas: Rc::new(RefCell::new(None)),
            failure: None,
        })
    }

    fn take_screen(mut self) -> Result<nux_renderer::NativeVulkanFrame, ApiFailure> {
        // Empty artboards still produce a cleared frame.
        if self.failure.is_none() && self.screen.borrow().is_none() {
            self.begin_screen_frame(0);
        }
        if let Some(failure) = self.failure.take() {
            return Err(failure);
        }
        let frame = self.screen.borrow_mut().take();
        let Some(ReplayFrame::Screen(frame)) = frame else {
            return Err(ApiFailure::new(
                NuxStatus::RuntimeError,
                "replay did not open screen frame",
            ));
        };
        Ok(frame)
    }

    pub(super) fn finish(self) -> Result<Vec<u8>, ApiFailure> {
        self.take_screen()?.finish().map_err(renderer_failure)
    }

    #[cfg(target_os = "android")]
    pub(super) fn finish_and_present(
        self,
    ) -> Result<nux_renderer::NativeVulkanPresentation, ApiFailure> {
        self.take_screen()?
            .finish_and_present()
            .map_err(renderer_failure)
    }
}

impl DeferredFrameSink for AndroidVulkanFrameSink {
    fn target_render_target(&mut self) -> Option<nux_ore_metal::context::RenderTargetInfo> {
        self.native.borrow().ore_render_target()
    }

    fn set_target_preserved(&mut self, preserved: bool) {
        self.native.borrow().set_target_preserved(preserved);
    }
    fn frame_mode(&self) -> nux::render_api::RenderCanvasFrameMode {
        RenderMode::Msaa.canvas_frame_mode()
    }
    fn factory(&mut self) -> PersistentFactoryContext {
        self.persistent_context.clone()
    }

    fn render_context(&mut self) -> Option<PersistentFactoryContext> {
        self.native.persistent_context()
    }

    fn begin_screen_frame(&mut self, target: u64) -> Option<RendererOwner> {
        assert_eq!(target, 0);
        if self.failure.is_some() {
            return None;
        }
        if self.screen.borrow().is_none() {
            let frame = self
                .native
                .borrow()
                .begin_frame(self.clear_color, RenderMode::Msaa);
            match frame {
                Ok(frame) => *self.screen.borrow_mut() = Some(ReplayFrame::Screen(frame)),
                Err(error) => {
                    self.failure = Some(renderer_failure(error));
                    return None;
                }
            }
        }
        Some(Rc::new(RefCell::new(Box::new(ReplayFrameRenderer(
            self.screen.clone(),
        )))))
    }

    fn begin_ore_frame(&mut self) {
        if self.failure.is_some() {
            return;
        }
        if self.screen.borrow().is_none() {
            // Interleaved ORE segment before the screen frame opens: execute on
            // a standalone Vulkan command buffer so subsequent offscreen canvas
            // passes can open cleanly without nesting inside a screen frame.
            if let Err(error) = self.native.borrow().begin_standalone_ore_frame() {
                self.failure = Some(renderer_failure(error));
            }
        }
    }

    fn ore_frame_ready(&self) -> bool {
        self.failure.is_none()
    }

    fn replay_ok(&self) -> bool {
        self.failure.is_none()
    }

    fn end_ore_frame(&mut self) {
        if self.screen.borrow().is_none() {
            self.native.borrow().end_standalone_ore_frame();
        }
    }

    fn begin_canvas_content(
        &mut self,
        canvas: RenderCanvasHandle,
        clear_color: u32,
    ) -> Option<RendererOwner> {
        if self.failure.is_some() {
            return None;
        }
        let mode = self.canvas_mode(&canvas);
        let frame = canvas.borrow_mut().begin_frame_with_mode(clear_color, mode);
        match frame {
            Ok(frame) => *self.canvas.borrow_mut() = Some(ReplayFrame::Canvas(frame)),
            Err(error) => {
                self.failure = Some(ApiFailure::new(NuxStatus::RuntimeError, error.to_string()));
                return None;
            }
        }
        Some(Rc::new(RefCell::new(Box::new(ReplayFrameRenderer(
            self.canvas.clone(),
        )))))
    }

    fn begin_canvas_content_preserving(
        &mut self,
        canvas: RenderCanvasHandle,
    ) -> Option<RendererOwner> {
        if self.failure.is_some() {
            return None;
        }
        let mut mode = self.canvas_mode(&canvas);
        mode.preserve_render_target = true;
        let frame = canvas.borrow_mut().begin_frame_with_mode(0, mode);
        match frame {
            Ok(frame) => *self.canvas.borrow_mut() = Some(ReplayFrame::Canvas(frame)),
            Err(error) => {
                self.failure = Some(ApiFailure::new(NuxStatus::RuntimeError, error.to_string()));
                return None;
            }
        }
        Some(Rc::new(RefCell::new(Box::new(ReplayFrameRenderer(
            self.canvas.clone(),
        )))))
    }

    fn end_canvas_content(&mut self) {
        let frame = self.canvas.borrow_mut().take();
        if let Some(ReplayFrame::Canvas(frame)) = frame {
            let resources = self.canvas_flush_resources();
            // This host's hook returns default resources. An override must
            // retain and submit its same-context command buffer through completion.
            if let Err(error) = unsafe { frame.finish_with_resources(resources) } {
                self.failure.get_or_insert_with(|| {
                    ApiFailure::new(NuxStatus::RuntimeError, error.to_string())
                });
            }
        }
    }
}
