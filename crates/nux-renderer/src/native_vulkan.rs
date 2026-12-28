//! Public product seam for the exact native Vulkan translation.

use nux_render_api::{
    BlendMode, ColorInt, Factory, FillRule, GpuCanvasError, GpuCanvasPipelineShaders,
    GpuCanvasPlan, GpuCanvasShader, GpuCanvasShaderArtifact, GpuCanvasShaderProfile,
    ImageDecodeError, ImageSampler, Mat2D, RawPath, RenderBuffer, RenderBufferFlags,
    RenderBufferType, RenderCanvas, RenderCanvasError, RenderGpuCanvasShader, RenderImage,
    RenderPaint, RenderPath, RenderShader, Renderer,
};
use std::sync::Arc;

use crate::exact_source_adapter::{ExactSourceFactoryCore, ExactSourceFrameCore};
use crate::mechanical_port::vulkan::VulkanProductBackend;
use crate::{RenderMode, RendererError};

/// Result of submitting a frame to an attached Android surface.
#[cfg(target_os = "android")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeVulkanPresentation {
    /// Submission owns GPU resources until a later admission poll completes.
    Submitted,
    Presented,
    /// The frame was presented, but the caller must reattach with fresh geometry.
    Suboptimal,
    /// No swapchain image was available; this frame completed offscreen.
    Unavailable,
    /// No frame was delivered; the surface was retired and must be reattached.
    Reattach,
}

/// Admission before recording a frame for an Android surface.
#[cfg(any(target_os = "android", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NativeVulkanSurfaceAdmission {
    Submitted,
    Presented,
    Suboptimal,
    Ready,
    Unavailable,
    Reattach,
}

/// An exact-source Vulkan renderer factory with CPU export and Android surfaces.
pub struct NativeVulkanFactory {
    core: ExactSourceFactoryCore<VulkanProductBackend>,
    adapter_name: String,
}

impl NativeVulkanFactory {
    pub fn ore_target_desc(&self) -> nux_ore_metal::context::TargetDesc {
        self.core.ore_target_desc()
    }

    pub fn ore_render_target(&self) -> Option<nux_ore_metal::context::RenderTargetInfo> {
        self.core.ore_render_target()
    }

    pub fn set_target_preserved(&self, preserved: bool) {
        self.core.set_target_preserved(preserved);
    }
    pub fn new(width: u32, height: u32) -> Result<Self, RendererError> {
        Self::new_with_pipeline_cache(width, height, &[])
    }

    /// Seed pipeline compilation with cache bytes exported by an earlier run.
    /// Data from a different Vulkan device or driver is discarded.
    pub fn new_with_pipeline_cache(
        width: u32,
        height: u32,
        data: &[u8],
    ) -> Result<Self, RendererError> {
        let backend = VulkanProductBackend::new_with_pipeline_cache(width, height, data)?;
        let adapter_name = backend.adapter_name().to_owned();
        Ok(Self {
            core: ExactSourceFactoryCore::new(backend),
            adapter_name,
        })
    }

    /// Whether the driver accepted nonempty compatible initial cache data.
    pub fn pipeline_cache_seeded(&self) -> bool {
        self.core
            .with_backend_mut(VulkanProductBackend::pipeline_cache_seeded)
    }

    pub fn pipeline_cache_data_size(&self) -> usize {
        self.core
            .with_backend_mut(VulkanProductBackend::pipeline_cache_data_size)
    }

    /// Status-preserving pipeline cache size query, distinguishing an
    /// unavailable cache (`Ok(0)`) from a Vulkan driver failure (`Err`).
    pub fn try_pipeline_cache_data_size(&self) -> Result<usize, RendererError> {
        self.core
            .with_backend_mut(VulkanProductBackend::try_pipeline_cache_data_size)
    }

    /// Status-preserving bounded pipeline cache read, never allocating more
    /// than `capacity` bytes. Returns `Ok(Ok(bytes))` when the complete cache
    /// fits within `capacity`, `Ok(Err(required_len))` when the cache exceeds
    /// `capacity`, and `Err((last_size, error))` on a Vulkan driver failure or
    /// exhausted `VK_INCOMPLETE` retries while still within `capacity`.
    pub fn try_pipeline_cache_data_up_to(
        &self,
        capacity: usize,
    ) -> Result<Result<Vec<u8>, usize>, (usize, RendererError)> {
        self.core
            .with_backend_mut(|backend| backend.try_pipeline_cache_data_up_to(capacity))
    }

    /// Export cache bytes, first merging compatible bytes another writer saved.
    /// A failed compatible merge returns empty bytes; callers must not replace
    /// their existing persisted cache with that failed result.
    pub fn pipeline_cache_data(&self, merge_with: &[u8]) -> Vec<u8> {
        self.core
            .with_backend_mut(|backend| backend.pipeline_cache_data(merge_with))
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    /// Recreates only the extent-dependent target resources, preserving this
    /// factory's device, exact-source context, and render-resource domain.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        self.core.resize(width, height)
    }

    /// Attach a window while preserving this factory's imported resource domain.
    /// The native surface retains the window until detach or factory destruction.
    ///
    /// # Safety
    /// `window` must be a live ANativeWindow with no other graphics producer.
    /// Calls and rendering must be serialized on the owning native lane.
    /// Set `native_premultiplied_alpha` only when native composition guarantees it.
    #[cfg(target_os = "android")]
    pub unsafe fn attach_android_surface(
        &mut self,
        window: std::ptr::NonNull<std::ffi::c_void>,
        width: u32,
        height: u32,
        native_premultiplied_alpha: bool,
    ) -> Result<(), RendererError> {
        self.core.with_backend_mut(|backend| unsafe {
            backend.attach_android_surface(
                window,
                ash::vk::Extent2D { width, height },
                native_premultiplied_alpha,
            )
        })
    }

    /// Reserve a ready swapchain image without recording or blocking on fences.
    /// Repeated calls retain the same reservation until it is submitted.
    #[cfg(target_os = "android")]
    pub fn prepare_surface_frame(&self) -> Result<NativeVulkanSurfaceAdmission, RendererError> {
        self.core
            .with_backend_mut(VulkanProductBackend::prepare_surface_frame)
    }

    /// Drain and discard an outstanding surface completion before CPU export.
    #[cfg(target_os = "android")]
    pub fn drain_surface_frame(&self) -> Result<(), RendererError> {
        self.core
            .with_backend_mut(VulkanProductBackend::drain_surface_frame)
    }

    /// Reclaims retired Vulkan allocations from `GPUResourceManager` purgatory
    /// when no frame or surface submission is in flight.
    pub fn reclaim_completed_resources(&self) {
        self.core
            .with_backend_mut(VulkanProductBackend::reclaim_completed_resources);
    }

    /// Number of retired Vulkan resources currently queued in `GPUResourceManager`
    /// purgatory awaiting a safe frame advance.
    pub fn purgatory_len(&self) -> usize {
        self.core
            .with_backend_mut(VulkanProductBackend::purgatory_len)
    }

    /// Actual retained target extent, including surface-driven attachment resize.
    #[cfg(target_os = "android")]
    pub fn pixel_extent(&self) -> (u32, u32) {
        self.core.with_backend_mut(|backend| backend.pixel_extent())
    }

    #[cfg(target_os = "android")]
    pub fn detach_android_surface(&mut self) -> Result<(), RendererError> {
        self.core
            .with_backend_mut(VulkanProductBackend::detach_android_surface)
    }

    pub fn begin_frame(
        &self,
        clear_color: u32,
        mode: RenderMode,
    ) -> Result<NativeVulkanFrame, RendererError> {
        self.core
            .begin_frame(clear_color, mode)
            .map(|core| NativeVulkanFrame { core })
    }

    /// Opens a standalone Vulkan ORE frame when no main screen frame is active
    /// (for interleaved ORE segments between offscreen canvas passes).
    pub fn begin_standalone_ore_frame(&self) -> Result<(), RendererError> {
        self.core
            .with_backend_mut(VulkanProductBackend::begin_standalone_ore_frame)
    }

    /// Ends and submits a standalone Vulkan ORE frame opened by
    /// [`Self::begin_standalone_ore_frame`].
    pub fn end_standalone_ore_frame(&self) {
        self.core
            .with_backend_mut(VulkanProductBackend::end_standalone_ore_frame);
    }

    /// Convert a decoded video frame held in an AHardwareBuffer into one of
    /// `textures` and return it as an image the ordinary image paint draws.
    /// The buffer is imported with no copy and converted from YUV to RGBA with
    /// its own matrix and range in one draw on the GPU, which completes before
    /// this returns, so the caller may release the buffer right after.
    ///
    /// `geometry` says where the picture sits in the buffer, how it turns and
    /// the size it displays at, which is the image's extent. `color` is the
    /// matrix and range the decoder tags its output with; `None` falls back to
    /// the driver's suggestion, which some drivers get wrong.
    ///
    /// # Safety
    /// `buffer` is a live AHardwareBuffer with GPU sampled-image usage whose
    /// producer has finished writing it (its acquire fence has signalled).
    /// Calls are serialized with rendering on the native lane.
    #[cfg(target_os = "android")]
    pub unsafe fn import_hardware_buffer(
        &self,
        textures: &mut crate::ExternalImageTextures,
        buffer: std::ptr::NonNull<std::ffi::c_void>,
        geometry: crate::VideoFrameGeometry,
        color: Option<crate::VideoColor>,
    ) -> Result<std::rc::Rc<dyn RenderImage>, RendererError> {
        use crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImageHandle;
        use crate::mechanical_port::vulkan::hardware_buffer::hardware_buffer_size;
        use crate::video_frame_geometry::FrameRegion;
        let buffer_size = unsafe { hardware_buffer_size(buffer) }.ok_or(
            RendererError::Unsupported("AHardwareBuffer_describe (Android 8)"),
        )?;
        let region = FrameRegion::resolve(geometry, buffer_size)
            .map_err(RendererError::InvalidImageUpload)?;
        let (width, height) = region.display_extent();
        self.core
            .check_texture_extent("video frame", width, height)?;
        let image = textures.0.next(
            |image| {
                self.core.owns_image(image) && (image.width(), image.height()) == (width, height)
            },
            RiveRenderImageHandle::is_sole_owner,
            || {
                let texture = self
                    .core
                    .with_backend_mut(|backend| backend.make_frame_texture(width, height))?;
                // SAFETY: the backend returned a live texture of this device.
                unsafe { self.core.adopt_texture(texture) }
            },
        )?;
        self.core.with_backend_mut(|backend| unsafe {
            backend.convert_hardware_buffer(buffer, region, color, &image)
        })?;
        Ok(image as std::rc::Rc<dyn RenderImage>)
    }

    /// Uploads tightly packed, premultiplied RGBA8 through the exact Vulkan
    /// image-texture constructor.
    pub fn upload_canonical_rgba8_premul_srgb(
        &self,
        width: u32,
        height: u32,
        row_bytes: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, RendererError> {
        self.core
            .upload_rgba8_premul_srgb(width, height, row_bytes, pixels)
    }

    #[cfg(test)]
    fn fail_next_finish_for_test(&self) {
        self.core
            .with_backend_mut_for_test(VulkanProductBackend::fail_next_finish_for_test);
    }
}

impl Factory for NativeVulkanFactory {
    fn supports_layer_mask(&self) -> bool {
        self.core.supports_layer_mask()
    }
    fn render_frame_id(&self) -> Option<u64> {
        self.core.render_frame_id()
    }
    fn max_texture_size(&self) -> u32 {
        self.core.max_texture_size()
    }
    fn is_render_context(&self) -> bool {
        true
    }
    fn ore(&mut self) -> Option<nux_render_api::OreContextHandle> {
        self.core.ore()
    }
    fn gpu_canvas_shader_profile(&self) -> GpuCanvasShaderProfile {
        self.core.gpu_canvas_shader_profile()
    }

    fn make_gpu_canvas_shader(
        &mut self,
        shader: &GpuCanvasShader,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.core.make_gpu_canvas_shader(shader)
    }

    fn make_gpu_canvas_shader_artifact(
        &mut self,
        artifact: &GpuCanvasShaderArtifact,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.core.make_gpu_canvas_shader_artifact(artifact)
    }

    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        self.core.make_gpu_canvas_shader_occurrence(prepared)
    }

    fn make_gpu_canvas_image_view(
        &mut self,
        image: std::rc::Rc<dyn RenderImage>,
    ) -> Result<std::rc::Rc<dyn RenderImage>, GpuCanvasError> {
        self.core.make_gpu_canvas_image_view(image)
    }

    fn make_gpu_canvas_image_with_pipelines(
        &mut self,
        pipelines: &[GpuCanvasPipelineShaders],
        plan: &GpuCanvasPlan,
    ) -> Result<Box<dyn RenderImage>, GpuCanvasError> {
        self.core
            .make_gpu_canvas_image_with_pipelines(pipelines, plan)
    }

    fn make_render_buffer(
        &mut self,
        buffer_type: RenderBufferType,
        flags: RenderBufferFlags,
        size_in_bytes: usize,
    ) -> Box<dyn RenderBuffer> {
        self.core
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
        self.core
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
        self.core
            .make_radial_gradient(cx, cy, radius, colors, stops)
    }

    fn make_angular_gradient(
        &mut self,
        colors: &[ColorInt],
        stops: &[f32],
    ) -> Box<dyn RenderShader> {
        self.core.make_angular_gradient(colors, stops)
    }

    fn make_render_path(&mut self, path: RawPath, fill_rule: FillRule) -> Box<dyn RenderPath> {
        self.core.make_render_path(path, fill_rule)
    }

    fn make_empty_render_path(&mut self) -> Box<dyn RenderPath> {
        self.core.make_empty_render_path()
    }

    fn make_render_paint(&mut self) -> Box<dyn RenderPaint> {
        self.core.make_render_paint()
    }

    fn decode_image(&mut self, data: &[u8]) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.core.decode_image(data)
    }

    fn supports_decoded_rgba8_upload(&self) -> bool {
        self.core.supports_decoded_rgba8_upload()
    }

    fn upload_decoded_rgba8_image(
        &mut self,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn RenderImage>, ImageDecodeError> {
        self.core
            .upload_decoded_rgba8_image(width, height, pixels)
    }

    fn make_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        self.core.make_render_canvas(width, height)
    }
    fn make_deferred_render_canvas(
        &mut self,
        width: u32,
        height: u32,
    ) -> Result<Box<dyn RenderCanvas>, RenderCanvasError> {
        self.core.make_deferred_render_canvas(width, height)
    }
    fn ensure_canvas_backing(&mut self, canvas: &nux_render_api::RenderCanvasHandle) {
        self.core.ensure_canvas_backing(canvas);
    }
}

/// One active exact-source Vulkan frame.
pub struct NativeVulkanFrame {
    core: ExactSourceFrameCore<VulkanProductBackend>,
}

impl NativeVulkanFrame {
    /// Render and present without CPU pixel readback. Render-target dimensions
    /// must match the attached surface's extent. Errors retain normal frame-abort
    /// cleanup; acquisition/presentation errors retire the attached surface.
    #[cfg(target_os = "android")]
    pub fn finish_and_present(self) -> Result<NativeVulkanPresentation, RendererError> {
        self.core
            .finish_with(VulkanProductBackend::finish_surface_frame)
    }

    /// Submit the frame while retaining its pixels on the GPU.
    /// This does not present to a window; surface presentation owns that step.
    pub fn finish_without_readback(self) -> Result<(), RendererError> {
        self.core.finish_without_readback()
    }

    pub fn finish(self) -> Result<Vec<u8>, RendererError> {
        self.core.finish()
    }
}

impl Renderer for NativeVulkanFrame {
    fn apply_layer_mask(
        &mut self,
        mask: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        mode: nux_render_api::LayerMaskMode,
    ) {
        self.core.apply_layer_mask(mask, sampler, mode);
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
        self.core.draw_image_mesh_instanced(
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
        self.core.save();
    }

    fn restore(&mut self) {
        self.core.restore();
    }

    fn transform(&mut self, transform: Mat2D) {
        self.core.transform(transform);
    }

    fn draw_path(&mut self, path: &dyn RenderPath, paint: &dyn RenderPaint) {
        self.core.draw_path(path, paint);
    }

    fn clip_path(&mut self, path: &dyn RenderPath) {
        self.core.clip_path(path);
    }

    fn clip_stroke(&mut self, path: &dyn RenderPath, params: &nux_render_api::StrokeParams) {
        self.core.clip_stroke(path, params);
    }

    fn draw_image(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        self.core.draw_image(image, sampler, blend_mode, opacity);
    }

    fn draw_image_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        self.core
            .draw_image_with_additiveness(image, sampler, blend_mode, opacity, additiveness);
    }

    fn draw_image_mesh(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
    ) {
        self.core.draw_image_mesh(
            image,
            sampler,
            vertices,
            uv_coords,
            indices,
            vertex_count,
            index_count,
            blend_mode,
            opacity,
        );
    }

    fn draw_image_mesh_with_additiveness(
        &mut self,
        image: Option<&dyn RenderImage>,
        sampler: ImageSampler,
        vertices: Option<&dyn RenderBuffer>,
        uv_coords: Option<&dyn RenderBuffer>,
        indices: Option<&dyn RenderBuffer>,
        vertex_count: u32,
        index_count: u32,
        blend_mode: BlendMode,
        opacity: f32,
        additiveness: f32,
    ) {
        self.core.draw_image_mesh_with_additiveness(
            image,
            sampler,
            vertices,
            uv_coords,
            indices,
            vertex_count,
            index_count,
            blend_mode,
            opacity,
            additiveness,
        );
    }

    fn modulate_opacity(&mut self, opacity: f32) {
        self.core.modulate_opacity(opacity);
    }
    fn modulate_color(&mut self, color: u32, replace: bool) {
        self.core.modulate_color(color, replace);
    }

    fn current_transform(&self) -> Option<Mat2D> {
        self.core.current_transform()
    }

    fn current_modulated_opacity(&self) -> Option<f32> {
        self.core.current_modulated_opacity()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Mutex;

    static LIVE_VULKAN_TEST_LOCK: Mutex<()> = Mutex::new(());

    fn lock_live_vulkan_test() -> std::sync::MutexGuard<'static, ()> {
        LIVE_VULKAN_TEST_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    #[test]
    #[ignore = "requires configured Vulkan test host"]
    fn deferred_canvas_is_backed_by_replay_factory_without_replacing_image() {
        let _live_vulkan_test = lock_live_vulkan_test();
        let mut producer = NativeVulkanFactory::new(2, 2).expect("producer Vulkan device");
        let canvas: nux_render_api::RenderCanvasHandle = std::rc::Rc::new(std::cell::RefCell::new(
            producer
                .make_deferred_render_canvas(4, 4)
                .expect("device-free canvas shell"),
        ));
        let image = canvas.borrow().render_image();
        assert!(!canvas.borrow().is_backed());
        assert!(!image.as_any().downcast_ref::<crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImageHandle>().unwrap().has_source_texture());
        drop(producer);

        let mut replay = NativeVulkanFactory::new(2, 2).expect("replay Vulkan device");
        replay.ensure_canvas_backing(&canvas);
        assert!(canvas.borrow().is_backed());
        assert!(std::rc::Rc::ptr_eq(&image, &canvas.borrow().render_image()));
        assert!(image.as_any().downcast_ref::<crate::mechanical_port::source::renderer::include::rive::renderer::rive_render_image_hpp::RiveRenderImageHandle>().unwrap().has_source_texture());
        let target = {
            let canvas = canvas.borrow();
            let shell = (&**canvas as &dyn std::any::Any)
                .downcast_ref::<crate::exact_source_adapter::ExactSourceRenderCanvas>()
                .unwrap();
            unsafe { (&mut *shell.source_ptr()).renderTarget() }
        };
        let mut another_device = NativeVulkanFactory::new(2, 2).expect("another Vulkan device");
        another_device.ensure_canvas_backing(&canvas);
        let unchanged_target = {
            let canvas = canvas.borrow();
            let shell = (&**canvas as &dyn std::any::Any)
                .downcast_ref::<crate::exact_source_adapter::ExactSourceRenderCanvas>()
                .unwrap();
            unsafe { (&mut *shell.source_ptr()).renderTarget() }
        };
        assert_eq!(target, unchanged_target);
        canvas
            .borrow_mut()
            .begin_frame(0xff102030)
            .expect("replay-backed canvas frame")
            .finish()
            .expect("replay-backed canvas finish");
    }

    #[test]
    fn resize_preserves_factory_and_changes_the_readback_extent() {
        let _live_vulkan_test = lock_live_vulkan_test();
        let Ok(mut factory) = NativeVulkanFactory::new(2, 2) else {
            return;
        };

        factory.resize(3, 2).expect("resize Vulkan target");
        let pixels = factory
            .begin_frame(0xff102030, RenderMode::Msaa)
            .expect("begin resized frame")
            .finish()
            .expect("finish resized frame");

        assert_eq!(pixels.len(), 3 * 2 * 4);
        assert_eq!(&pixels[..4], &[16, 32, 48, 255]);
    }

    #[test]
    fn failed_finish_leaves_the_renderer_reusable() {
        let _live_vulkan_test = lock_live_vulkan_test();
        let Ok(factory) = NativeVulkanFactory::new(2, 2) else {
            return;
        };

        factory.fail_next_finish_for_test();
        let failure = factory
            .begin_frame(0xff102030, RenderMode::Msaa)
            .expect("begin frame whose finish will fail")
            .finish();
        assert!(failure.is_err(), "finish failure was not injected");

        let pixels = factory
            .begin_frame(0xff405060, RenderMode::Msaa)
            .expect("begin frame after failed finish")
            .finish()
            .expect("finish frame after failed finish");
        assert_eq!(&pixels[..4], &[64, 80, 96, 255]);
    }

    /// Android's mode, read through MoltenVK. It fails without a device: the
    /// probes beside it return early, which this one must not.
    #[test]
    #[ignore = "requires configured Vulkan test host"]
    fn a_scoped_opaque_paint_blends_on_an_msaa_frame() {
        use crate::scoped_fade_frame::{CLEAR, SIZE, draw, make_picture, wrong_reads};
        let _live_vulkan_test = lock_live_vulkan_test();
        let mut factory = NativeVulkanFactory::new(SIZE, SIZE).expect("MoltenVK Vulkan device");
        let (version, dynamic_state) = factory
            .core
            .with_backend_mut(|backend| backend.device_report_for_test());
        eprintln!(
            "VULKAN-DEVICE: {}, Vulkan {}.{}.{}, pipeline dynamic state: {dynamic_state}",
            factory.adapter_name(),
            ash::vk::api_version_major(version),
            ash::vk::api_version_minor(version),
            ash::vk::api_version_patch(version),
        );
        let picture = make_picture(&mut factory, RenderMode::Msaa.canvas_frame_mode());
        let mut frame = factory
            .begin_frame(CLEAR, RenderMode::Msaa)
            .expect("begin frame");
        draw(&mut factory, &mut frame, picture.render_image().as_ref());
        let pixels = frame.finish().expect("render and readback");
        let wrong = wrong_reads(&pixels, "Msaa", true);
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// UNIV-5966: Android's MSAA frames lost every stroke while fills drew.
    /// A 4px centered stroke and a 6px inside stroke (a CSS border) in
    /// Android's mode, read beside the same draw in atomic mode (the iPhone's
    /// frame shape) as the oracle. Fails without a device, like its neighbor.
    #[test]
    #[ignore = "requires configured Vulkan test host"]
    fn a_stroke_and_an_inside_border_draw_on_an_msaa_frame() {
        use nux_render_api::{RenderPaintStyle, StrokePosition};
        const SIZE: u32 = 128;
        const CLEAR: u32 = 0xff20_2020;
        const STROKE: u32 = 0xff20_c040;
        const BORDER: u32 = 0xff30_60e0;
        let _live_vulkan_test = lock_live_vulkan_test();
        let mut factory = NativeVulkanFactory::new(SIZE, SIZE).expect("Vulkan device");
        let render = |factory: &mut NativeVulkanFactory, mode: RenderMode| {
            let mut frame = factory.begin_frame(CLEAR, mode).expect("begin frame");
            for (left, color, thickness, position) in [
                (16.0, STROKE, 4.0, StrokePosition::Center),
                (72.0, BORDER, 6.0, StrokePosition::Inside),
            ] {
                let mut path = RawPath::new();
                path.move_to(left, 16.0);
                path.line_to(left + 40.0, 16.0);
                path.line_to(left + 40.0, 56.0);
                path.line_to(left, 56.0);
                path.close();
                let mut render_path = factory.make_render_path(path, FillRule::NonZero);
                let mut paint = factory.make_render_paint();
                paint.color(color);
                paint.style(RenderPaintStyle::Stroke);
                paint.thickness(thickness);
                paint.stroke_position(position);
                frame.draw_path(render_path.as_mut(), paint.as_mut());
            }
            frame.finish().expect("render and readback")
        };
        let msaa = render(&mut factory, RenderMode::Msaa);
        let atomic = render(&mut factory, RenderMode::ClockwiseAtomic);
        let rgba = |color: u32| {
            [
                (color >> 16) as u8,
                (color >> 8) as u8,
                color as u8,
                (color >> 24) as u8,
            ]
        };
        let at = |pixels: &[u8], x: u32, y: u32| {
            let i = ((y * SIZE + x) * 4) as usize;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        let near = |a: [u8; 4], b: [u8; 4], tolerance: u8| {
            a.iter().zip(b).all(|(a, b)| a.abs_diff(b) <= tolerance)
        };
        let mut wrong = Vec::new();
        // (x, y, what the pixel shows): on each stroke's line, inside the
        // border's band, and clear inside and outside both shapes.
        for (x, y, expected) in [
            (36, 16, STROKE),
            (16, 36, STROKE),
            (56, 36, STROKE),
            (36, 56, STROKE),
            (36, 36, CLEAR),
            (36, 11, CLEAR),
            (92, 18, BORDER),
            (74, 36, BORDER),
            (110, 36, BORDER),
            (92, 54, BORDER),
            (92, 36, CLEAR),
            (92, 13, CLEAR),
            (69, 36, CLEAR),
        ] {
            let (m, a) = (at(&msaa, x, y), at(&atomic, x, y));
            eprintln!("STROKE-PIXEL ({x}, {y}): msaa {m:02x?}, atomic {a:02x?}");
            if !near(a, rgba(expected), 2) {
                wrong.push(format!(
                    "atomic oracle ({x}, {y}): {a:02x?}, expected {:02x?}",
                    rgba(expected)
                ));
            }
            if !near(m, a, 8) {
                wrong.push(format!("msaa ({x}, {y}): {m:02x?}, atomic {a:02x?}"));
            }
        }
        assert!(wrong.is_empty(), "{}", wrong.join("\n"));
    }

    /// An image mesh whose triangle list is empty draws nothing and leaves
    /// the device sound: a script that sorts a grid's triangles into two
    /// lists draws both, and one is empty whenever nothing is lifted. Its
    /// index buffer is zero bytes long, which has no Vulkan buffer behind
    /// it. The mesh beside it, two triangles over the left half, still
    /// draws its picture (UNIV-7146). Runs wherever a Vulkan device loads;
    /// on a Mac, point `NUXIE_MOLTENVK_LIBRARY` at `libMoltenVK.dylib`.
    #[test]
    fn an_image_mesh_with_no_triangles_draws_nothing_beside_one_that_draws() {
        const SIZE: u32 = 64;
        const CLEAR: u32 = 0xff20_2020;
        let _live_vulkan_test = lock_live_vulkan_test();
        let Ok(mut factory) = NativeVulkanFactory::new(SIZE, SIZE) else {
            return;
        };
        // One opaque green texel, premultiplied RGBA.
        let image = factory
            .upload_canonical_rgba8_premul_srgb(1, 1, 4, &[0, 255, 0, 255])
            .expect("upload the picture");
        let mut buffer = |kind: RenderBufferType, bytes: &[u8]| {
            let mut buffer = factory.make_render_buffer(
                kind,
                RenderBufferFlags::MappedOnceAtInitialization,
                bytes.len(),
            );
            buffer.map_mut().copy_from_slice(bytes);
            buffer.unmap();
            buffer
        };
        let floats = |values: &[f32]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_ne_bytes())
                .collect()
        };
        let indices = |values: &[u16]| -> Vec<u8> {
            values
                .iter()
                .flat_map(|value| value.to_ne_bytes())
                .collect()
        };
        // The left half of the surface.
        let vertices = buffer(
            RenderBufferType::Vertex,
            &floats(&[0.0, 0.0, 32.0, 0.0, 32.0, 64.0, 0.0, 64.0]),
        );
        let uvs = buffer(
            RenderBufferType::Vertex,
            &floats(&[0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0, 1.0]),
        );
        let quad = buffer(RenderBufferType::Index, &indices(&[0, 1, 2, 0, 2, 3]));
        let none = buffer(RenderBufferType::Index, &[]);
        let no_vertices = buffer(RenderBufferType::Vertex, &[]);
        let mut frame = factory
            .begin_frame(CLEAR, RenderMode::Msaa)
            .expect("begin frame");
        for (vertices, uvs, triangles, vertex_count, index_count) in [
            (&vertices, &uvs, &none, 4, 0),
            (&vertices, &uvs, &quad, 4, 6),
            (&no_vertices, &no_vertices, &none, 0, 0),
        ] {
            frame.draw_image_mesh(
                Some(image.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                Some(vertices.as_ref()),
                Some(uvs.as_ref()),
                Some(triangles.as_ref()),
                vertex_count,
                index_count,
                BlendMode::SrcOver,
                1.0,
            );
        }
        // The same script shades what it lifted with a gradient over a path
        // of those triangles, which is empty too.
        let mut empty = factory.make_render_path(RawPath::new(), FillRule::NonZero);
        let gradient = factory.make_linear_gradient(
            0.0,
            0.0,
            64.0,
            0.0,
            &[0xffff_0000, 0xff00_00ff],
            &[0.0, 1.0],
        );
        let mut paint = factory.make_render_paint();
        paint.shader(Some(gradient.as_ref()));
        frame.draw_path(empty.as_mut(), paint.as_mut());
        let pixels = frame.finish().expect("render and readback");
        let at = |x: u32, y: u32| {
            let i = ((y * SIZE + x) * 4) as usize;
            [pixels[i], pixels[i + 1], pixels[i + 2], pixels[i + 3]]
        };
        assert_eq!(at(16, 32), [0, 255, 0, 255], "the mesh's picture");
        assert_eq!(at(48, 32), [0x20, 0x20, 0x20, 0xff], "beside the mesh");
    }

    #[test]
    fn direct_rect_draw_probe() {
        let _live_vulkan_test = lock_live_vulkan_test();
        let Ok(mut factory) = NativeVulkanFactory::new(200, 200) else {
            return;
        };
        let mut frame = factory
            .begin_frame(0xFFFF00FF, RenderMode::Msaa)
            .expect("begin");
        let mut path = RawPath::new();
        path.move_to(50.0, 50.0);
        path.line_to(150.0, 50.0);
        path.line_to(150.0, 150.0);
        path.line_to(50.0, 150.0);
        path.close();
        let mut render_path = factory.make_render_path(path, FillRule::NonZero);
        let mut paint = factory.make_render_paint();
        paint.color(0xFF00FF00);
        paint.blend_mode(BlendMode::SrcOver);
        frame.draw_path(render_path.as_mut(), paint.as_mut());
        let pixels = frame.finish().expect("finish");
        let mut colors = std::collections::HashSet::new();
        for px in pixels.chunks_exact(4) {
            colors.insert([px[0], px[1], px[2], px[3]]);
        }
        let center = &pixels[((100 * 200 + 100) * 4)..((100 * 200 + 100) * 4 + 4)];
        eprintln!(
            "PROBE-DIRECT: {} colors, center={:02x?}",
            colors.len(),
            center
        );
        assert!(colors.len() >= 2, "nothing drawn at all");
        assert_ne!(
            center,
            [0xFFu8, 0x00, 0xFF, 0xFF],
            "center is still the clear color: rect not drawn"
        );
    }

    #[test]
    fn artboard_like_draw_probe() {
        let _live_vulkan_test = lock_live_vulkan_test();
        let Ok(mut factory) = NativeVulkanFactory::new(200, 200) else {
            return;
        };
        let mut frame = factory
            .begin_frame(0xFFFF00FF, RenderMode::Msaa)
            .expect("begin");
        // Mimic the artboard sequence: fit transform, save, clip to the
        // artboard bounds, background, then a nested-transform shape.
        frame.transform(Mat2D([2.0, 0.0, 0.0, 2.0, 0.0, 50.0]));
        frame.save();
        let mut clip = RawPath::new();
        clip.move_to(0.0, 0.0);
        clip.line_to(100.0, 0.0);
        clip.line_to(100.0, 50.0);
        clip.line_to(0.0, 50.0);
        clip.close();
        let mut clip_path = factory.make_render_path(clip, FillRule::NonZero);
        frame.clip_path(clip_path.as_mut());
        // Background.
        let mut bg = RawPath::new();
        bg.move_to(0.0, 0.0);
        bg.line_to(100.0, 0.0);
        bg.line_to(100.0, 50.0);
        bg.line_to(0.0, 50.0);
        bg.close();
        let mut bg_path = factory.make_render_path(bg, FillRule::NonZero);
        let mut bg_paint = factory.make_render_paint();
        bg_paint.color(0xFF000000);
        frame.draw_path(bg_path.as_mut(), bg_paint.as_mut());
        // Nested-transform shape (the panel analog).
        frame.save();
        frame.transform(Mat2D([1.0, 0.0, 0.0, 1.0, 10.0, 10.0]));
        let mut rect = RawPath::new();
        rect.move_to(0.0, 0.0);
        rect.line_to(60.0, 0.0);
        rect.line_to(60.0, 20.0);
        rect.line_to(0.0, 20.0);
        rect.close();
        let mut rect_path = factory.make_render_path(rect, FillRule::NonZero);
        let mut rect_paint = factory.make_render_paint();
        rect_paint.color(0xFF808080);
        frame.draw_path(rect_path.as_mut(), rect_paint.as_mut());
        frame.restore();
        frame.restore();
        let pixels = frame.finish().expect("finish");
        // Panel analog center: artboard (30,20) -> device (60, 90).
        let panel = &pixels[((90 * 200 + 60) * 4)..((90 * 200 + 60) * 4 + 4)];
        // Background sample away from panel: artboard (80,45) -> device (160, 140).
        let bg_px = &pixels[((140 * 200 + 160) * 4)..((140 * 200 + 160) * 4 + 4)];
        eprintln!("PROBE-ARTLIKE: panel={panel:02x?} bg={bg_px:02x?}");
        assert_eq!(bg_px, [0x00u8, 0x00, 0x00, 0xFF], "background missing");
        assert_eq!(
            panel,
            [0x80u8, 0x80, 0x80, 0xFF],
            "clipped nested shape missing"
        );
    }

    #[test]
    fn three_overlapping_solid_paths_land_in_one_frame() {
        let _live_vulkan_test = lock_live_vulkan_test();
        let Ok(mut factory) = NativeVulkanFactory::new(200, 200) else {
            return;
        };
        let mut paths_and_paints = Vec::new();
        for ([left, top, right, bottom], color) in [
            ([10.0, 10.0, 190.0, 190.0], 0xffff0000),
            ([40.0, 30.0, 160.0, 130.0], 0xff00ff00),
            ([70.0, 50.0, 130.0, 90.0], 0xff0000ff),
        ] {
            let mut path = RawPath::new();
            path.move_to(left, top);
            path.line_to(right, top);
            path.line_to(right, bottom);
            path.line_to(left, bottom);
            path.close();
            let render_path = factory.make_render_path(path, FillRule::NonZero);
            let mut paint = factory.make_render_paint();
            paint.color(color);
            paths_and_paints.push((render_path, paint));
        }

        let mut frame = factory
            .begin_frame(0xffff00ff, RenderMode::Msaa)
            .expect("begin");
        for (path, paint) in &mut paths_and_paints {
            frame.draw_path(path.as_mut(), paint.as_mut());
        }
        let pixels = frame.finish().expect("finish");
        let pixel = |x: usize, y: usize| &pixels[(y * 200 + x) * 4..][..4];

        assert_eq!(pixel(20, 20), [0xff, 0x00, 0x00, 0xff]);
        assert_eq!(pixel(50, 40), [0x00, 0xff, 0x00, 0xff]);
        assert_eq!(pixel(80, 60), [0x00, 0x00, 0xff, 0xff]);
    }
}
