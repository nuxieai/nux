//! Narrow Apple/Metal extension for the portable C ABI.
//!
//! This module owns renderer and presentation mechanics only. The caller owns
//! `CAMetalLayer` configuration, drawable acquisition, frame scheduling, and
//! every product concept layered above a runtime-native player.

use super::NuxFile;
use super::{
    DeferredOwnerLease, HandleKind, NuxCapiResult, NuxPlayer, NuxStatus, RendererDomain,
    RendererDomainBinding, RendererDomainCacheKey, enter_handle, enter_occurrence, ffi_guard,
    ffi_guard_with_handle_result, ffi_guard_with_result, publish_result, register_handle,
    remove_handle, struct_size_supports, write_caller_struct,
};
use dispatch2::{DispatchQueue, DispatchQueueGlobalPriority, GlobalQueueIdentifier};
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
    deferred_replayer::{DeferredFrameSink, DeferredReplayer, take_frame},
    deferred_session::{DeferredSession, ReplayCaps},
    render_replay::RendererOwner,
};
use nux_renderer::{
    NativeMetalDrawableFrame, NativeMetalExecutionInventory, NativeMetalFactory,
    NativeMetalReadback, RenderMode, RendererError,
};
use objc2::rc::Retained;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLBuffer, MTLDevice};
use objc2_quartz_core::CAMetalDrawable;
use std::cell::RefCell;
use std::ffi::c_void;
use std::ptr;
use std::ptr::NonNull;
use std::rc::Rc;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use std::thread;

/// Construct an empty CSS-mode file in this renderer's retained Metal factory
/// domain, with one default artboard ("main") and one default state machine
/// ("main") and without importing `.riv` scene bytes.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_file_new_empty_metal(
    renderer: *mut NuxRenderer,
    width: f32,
    height: f32,
    out_file: *mut *mut NuxFile,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_file, out_result, HandleKind::File, || {
        if out_file.is_null() || out_result.is_null() {
            if !out_result.is_null() {
                publish_result(
                    out_result,
                    NuxStatus::NullArgument,
                    "an output pointer is null",
                );
            }
            return NuxStatus::NullArgument;
        }
        let _renderer_call = match enter_handle(renderer, HandleKind::Renderer) {
            Ok(guard) => guard,
            Err(status) => {
                publish_result(out_result, status, "renderer handle is unavailable");
                return status;
            }
        };
        let Some(renderer) = (unsafe { renderer.as_ref() }) else {
            publish_result(out_result, NuxStatus::NullArgument, "renderer is null");
            return NuxStatus::NullArgument;
        };
        let state = match renderer.state.try_borrow() {
            Ok(state) => state,
            Err(_) => {
                publish_result(out_result, NuxStatus::ReentrantCall, "renderer is active");
                return NuxStatus::ReentrantCall;
            }
        };
        if !state.attached {
            publish_result(
                out_result,
                NuxStatus::InvalidArgument,
                "renderer is detached",
            );
            return NuxStatus::InvalidArgument;
        }
        let factory = state.factory.clone();
        let destroy_drain = state.factory.borrow().destroy_drain_weak();
        let generation = renderer.domain.generation.load(Ordering::Relaxed);
        drop(state);
        match super::create_empty_file_with_factory(
            width,
            height,
            Box::new(factory),
            RendererDomainBinding::Metal {
                domain: Arc::clone(&renderer.domain),
                generation,
                owner_lease: DeferredOwnerLease::new(destroy_drain),
            },
        ) {
            Ok(file) => {
                let handle = Box::into_raw(Box::new(file));
                register_handle(handle, HandleKind::File, thread::current().id());
                unsafe {
                    *out_file = handle;
                }
                publish_result(out_result, NuxStatus::Ok, "");
                NuxStatus::Ok
            }
            Err(status) => {
                publish_result(
                    out_result,
                    status,
                    "empty Metal file dimensions are invalid",
                );
                status
            }
        }
    })
}

/// Rust-only product seam registering caller-authenticated enveloped RSTB
/// shader bytes with trusted native Metal MSL provenance on `file`.
/// Intentionally absent from the product-neutral C ABI.
#[cfg(feature = "apple-authored-msl")]
#[doc(hidden)]
pub unsafe fn nux_file_register_shader_with_trusted_native_shaders(
    file: *mut NuxFile,
    name: super::NuxStringView,
    bytes: *const u8,
    len: usize,
) -> NuxStatus {
    super::ffi_guard(NuxStatus::RuntimeError, || unsafe {
        super::register_shader_with_authority_unguarded(file, name, bytes, len, true)
    })
}

pub type NuxRendererDisposition = u32;
pub const NUX_RENDERER_DISPOSITION_NONE: NuxRendererDisposition = 0;
pub const NUX_RENDERER_DISPOSITION_PRESENTED: NuxRendererDisposition = 1;
pub const NUX_RENDERER_DISPOSITION_SKIPPED_ZERO_SIZE: NuxRendererDisposition = 2;
pub const NUX_RENDERER_DISPOSITION_SKIPPED_TIMEOUT: NuxRendererDisposition = 3;
pub const NUX_RENDERER_DISPOSITION_SKIPPED_OCCLUDED: NuxRendererDisposition = 4;
pub const NUX_RENDERER_DISPOSITION_RECONFIGURED: NuxRendererDisposition = 5;
pub const NUX_RENDERER_DISPOSITION_RECREATED: NuxRendererDisposition = 6;
pub const NUX_RENDERER_DISPOSITION_DEVICE_LOST: NuxRendererDisposition = 7;
pub const NUX_RENDERER_DISPOSITION_OUT_OF_MEMORY: NuxRendererDisposition = 8;

pub type NuxRendererHealth = u32;
pub const NUX_RENDERER_HEALTH_HEALTHY: NuxRendererHealth = 0;
pub const NUX_RENDERER_HEALTH_DEVICE_LOST: NuxRendererHealth = 1;
pub const NUX_RENDERER_HEALTH_OUT_OF_MEMORY: NuxRendererHealth = 2;
pub const NUX_RENDERER_HEALTH_FAILED: NuxRendererHealth = 3;

pub type NuxRendererFit = u32;
/// Preserve authored artboard coordinates without applying a viewport fit.
pub const NUX_RENDERER_FIT_NONE: NuxRendererFit = 0;
/// Uniformly scale and center the authored artboard inside the renderer surface.
pub const NUX_RENDERER_FIT_CONTAIN_CENTER: NuxRendererFit = 1;
/// Draw with Rive's centered layout fit at `layout_scale_factor`.
/// Set the player's layout size to the surface size divided by that scale,
/// then step by zero before the first draw and after each size change.
pub const NUX_RENDERER_FIT_LAYOUT: NuxRendererFit = 2;

pub type NuxMetalDrawableState = u32;
pub const NUX_METAL_DRAWABLE_STATE_AVAILABLE: NuxMetalDrawableState = 0;
pub const NUX_METAL_DRAWABLE_STATE_TIMEOUT: NuxMetalDrawableState = 1;
pub const NUX_METAL_DRAWABLE_STATE_OCCLUDED: NuxMetalDrawableState = 2;

/// Called exactly once after Metal finishes using a submitted drawable, or
/// after the operation is skipped or rejected. Once a readable non-null pair
/// is supplied, every return path calls it exactly once, including errors.
/// The caller must not release the context again when the call returns an error.
/// Invocation is always deferred
/// to a system dispatch queue and never occurs inline on the calling stack.
type RendererCompletionCallback = unsafe extern "C" fn(context: *mut c_void);

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxMetalRenderOperation {
    /// Use `sizeof(NuxMetalRenderOperation)`: 72 bytes or more includes layout.
    /// The 64-byte prefix omits layout; sizes 65 through 71 are refused.
    /// Legacy prefixes through the fit field remain supported.
    pub struct_size: u32,
    /// Swift-reported drawable availability; Rust never queries UI state.
    pub drawable_state: NuxMetalDrawableState,
    /// Synchronously borrowed live `id<CAMetalDrawable>` when AVAILABLE.
    pub drawable: *mut c_void,
    /// Premultiplied ARGB clear color.
    pub clear_color: u32,
    /// Caller-owned context consumed by `completion_callback`.
    pub completion_context: *mut c_void,
    /// Both completion fields must be null or non-null together. A readable
    /// non-null pair transfers the context to this callback exactly once on
    /// every return path, including errors; never release it again on error.
    pub completion_callback: Option<unsafe extern "C" fn(context: *mut c_void)>,
    /// Optional viewport-fit policy. Older struct prefixes default to NONE.
    pub fit: NuxRendererFit,
    /// Optional borrowed id<MTLBuffer> in shared storage on the drawable's device.
    /// Captures BGRA8 pixels before presentation; older prefixes disable capture.
    /// Requires a BGRA8Unorm drawable with framebufferOnly disabled.
    /// The caller must not access/reuse the buffer until completion (or return
    /// when no completion callback is provided). Skipped frames leave it intact.
    pub readback_buffer: *mut c_void,
    /// Destination row stride, a multiple of 256 and at least drawable.width * 4.
    /// The buffer must hold this stride times drawable.height bytes.
    pub readback_bytes_per_row: usize,
    /// Points-to-pixels scale for Rive's layout fit; finite and positive.
    /// Set the player's layout size first, then step by zero before drawing.
    pub layout_scale_factor: f32,
}

pub const NUX_METAL_RENDER_OPERATION_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxMetalRenderOperation, completion_callback)
        + std::mem::size_of::<Option<unsafe extern "C" fn(context: *mut c_void)>>();

impl Default for NuxMetalRenderOperation {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            drawable_state: NUX_METAL_DRAWABLE_STATE_TIMEOUT,
            drawable: ptr::null_mut(),
            clear_color: 0,
            completion_context: ptr::null_mut(),
            completion_callback: None,
            fit: NUX_RENDERER_FIT_NONE,
            readback_buffer: ptr::null_mut(),
            readback_bytes_per_row: 0,
            layout_scale_factor: 0.0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxRendererOutcome {
    /// Must be initialized to `sizeof(NuxRendererOutcome)`.
    pub struct_size: u32,
    pub disposition: NuxRendererDisposition,
    pub health: NuxRendererHealth,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub draw_calls: u64,
    pub logical_flushes: u64,
    pub atomic_strategy_partitions: u64,
}

pub const NUX_RENDERER_OUTCOME_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxRendererOutcome, atomic_strategy_partitions)
        + std::mem::size_of::<u64>();

impl Default for NuxRendererOutcome {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            disposition: NUX_RENDERER_DISPOSITION_NONE,
            health: NUX_RENDERER_HEALTH_HEALTHY,
            pixel_width: 0,
            pixel_height: 0,
            draw_calls: 0,
            logical_flushes: 0,
            atomic_strategy_partitions: 0,
        }
    }
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxRendererInfo {
    /// Must be initialized to `sizeof(NuxRendererInfo)`.
    pub struct_size: u32,
    pub pixel_width: u32,
    pub pixel_height: u32,
    pub attached: bool,
    pub health: NuxRendererHealth,
    /// Changes whenever reattach replaces native renderer resources.
    pub generation: u64,
}

pub const NUX_RENDERER_INFO_V3_MIN_SIZE: usize =
    std::mem::offset_of!(NuxRendererInfo, generation) + std::mem::size_of::<u64>();

impl Default for NuxRendererInfo {
    fn default() -> Self {
        Self {
            struct_size: u32::try_from(std::mem::size_of::<Self>()).unwrap_or(u32::MAX),
            pixel_width: 0,
            pixel_height: 0,
            attached: false,
            health: NUX_RENDERER_HEALTH_HEALTHY,
            generation: 0,
        }
    }
}

pub(crate) struct RendererState {
    factory: PersistentFactory<AppleMetalFactory>,
    pixel_width: u32,
    pixel_height: u32,
    attached: bool,
}

pub(crate) struct AppleMetalFactory {
    // The import factory is the source DeferredSession; its real render
    // context remains a separately borrowable owner used only by replay.
    session: DeferredSession,
    replayer: Rc<RefCell<DeferredReplayer>>,
    destroy_drain: Rc<crate::DeferredDestroyDrain>,
    native: PersistentFactory<NativeMetalFactory>,
}

impl AppleMetalFactory {
    fn declare_target(&self, width: u32, height: u32) {
        let target = if width == 0 || height == 0 {
            nux_ore_metal::context::TargetDesc::default()
        } else {
            nux_ore_metal::context::TargetDesc::color8(width, height, true)
        };
        self.session.ore_context.borrow_mut().setTarget(target);
    }
    fn new(inner: NativeMetalFactory) -> Result<Self, ApiFailure> {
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
        let destroy_drain =
            crate::DeferredDestroyDrain::new(session.clone(), Rc::clone(&replayer));
        Ok(Self {
            session,
            replayer,
            destroy_drain,
            native,
        })
    }

    fn destroy_drain_weak(&self) -> std::rc::Weak<crate::DeferredDestroyDrain> {
        Rc::downgrade(&self.destroy_drain)
    }

    fn drain_pending_destroys(&self) {
        self.destroy_drain.drain();
    }

    fn retained_metal_device(&self) -> Retained<ProtocolObject<dyn MTLDevice>> {
        self.native.borrow().retained_metal_device()
    }

    fn resize(&mut self, width: u32, height: u32) -> Result<(), RendererError> {
        self.native.borrow_mut().resize(width, height)
    }

    fn wait_for_gpu(&self) -> Result<(), RendererError> {
        self.native.borrow().wait_for_gpu()
    }

    fn has_async_gpu_error(&self) -> bool {
        self.native.borrow().has_async_gpu_error()
    }

    fn upload_rgba8_premul_srgb(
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
            .upload_rgba8_premul_srgb(width, height, row_bytes, pixels)
    }

    /// # Safety
    /// `pixel_buffer` must be a valid `CVPixelBufferRef` for this call.
    unsafe fn import_pixel_buffer(
        &mut self,
        pixel_buffer: std::ptr::NonNull<c_void>,
    ) -> Result<Box<dyn RenderImage>, RendererError> {
        unsafe { self.native.borrow_mut().import_pixel_buffer(pixel_buffer) }
    }
}

impl Factory for AppleMetalFactory {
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
        #[cfg(feature = "apple-authored-msl")]
        {
            self.session.gpu_canvas_shader_profile()
        }
        #[cfg(not(feature = "apple-authored-msl"))]
        {
            GpuCanvasShaderProfile::WebGpu
        }
    }

    fn make_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        #[cfg(feature = "apple-authored-msl")]
        {
            self.session.make_gpu_canvas_shader_artifact(shader)
        }
        #[cfg(not(feature = "apple-authored-msl"))]
        {
            match shader {
                GpuCanvasShaderArtifact::WebGpu(shader) => {
                    self.session.make_gpu_canvas_shader(shader)
                }
                _ => Err(GpuCanvasError::unsupported()),
            }
        }
    }

    fn load_gpu_canvas_shader_artifact(
        &mut self,
        shader: &GpuCanvasShaderArtifact,
    ) -> GpuCanvasShaderLoad {
        GpuCanvasShaderLoad::Ready(self.make_gpu_canvas_shader_artifact(shader))
    }

    fn make_gpu_canvas_shader_occurrence(
        &mut self,
        prepared: &Arc<dyn RenderGpuCanvasShader>,
    ) -> Result<Arc<dyn RenderGpuCanvasShader>, GpuCanvasError> {
        #[cfg(feature = "apple-authored-msl")]
        {
            self.session.make_gpu_canvas_shader_occurrence(prepared)
        }
        #[cfg(not(feature = "apple-authored-msl"))]
        {
            let _ = prepared;
            Err(GpuCanvasError::unsupported())
        }
    }
}

enum ReplayFrame {
    Screen(NativeMetalDrawableFrame),
    Canvas(Box<dyn RenderCanvasFrame>),
}

impl ReplayFrame {
    fn renderer(&mut self) -> &mut dyn Renderer {
        match self {
            Self::Screen(frame) => &mut **frame,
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

// Coalesces ORE shader passes, PushIsolation offscreen canvases, the final
// screen draw, optional pixel readback, and CAMetalDrawable presentation onto
// a single per-frame MTLCommandBuffer owned by MechanicalRenderContext's frame
// batch. Drop guarantees any armed batch is retired cleanly on error or unwind.
struct AppleMetalFrameSink<'a> {
    native: PersistentFactory<NativeMetalFactory>,
    persistent_context: PersistentFactoryContext,
    drawable: &'a ProtocolObject<dyn CAMetalDrawable>,
    readback: Option<NativeMetalReadback>,
    clear_color: ColorInt,
    screen: Rc<RefCell<Option<ReplayFrame>>>,
    canvas: Rc<RefCell<Option<ReplayFrame>>>,
    ore_frame_open: bool,
    target_preserved: bool,
    failure: Option<ApiFailure>,
}

impl<'a> AppleMetalFrameSink<'a> {
    fn new(
        native: PersistentFactory<NativeMetalFactory>,
        drawable: &'a ProtocolObject<dyn CAMetalDrawable>,
        clear_color: ColorInt,
        readback: Option<NativeMetalReadback>,
    ) -> Result<Self, ApiFailure> {
        let persistent_context = native.persistent_context().ok_or_else(|| {
            ApiFailure::new(
                NuxStatus::RuntimeError,
                "native Metal factory has no persistent context",
            )
        })?;
        native.borrow().begin_frame_command_batch();
        Ok(Self {
            native,
            persistent_context,
            drawable,
            readback,
            clear_color,
            screen: Rc::new(RefCell::new(None)),
            canvas: Rc::new(RefCell::new(None)),
            ore_frame_open: false,
            target_preserved: false,
            failure: None,
        })
    }

    fn finish(
        mut self,
        completion: &mut PendingCompletion,
        on_async_failure: Option<Arc<dyn Fn() + Send + Sync>>,
    ) -> Result<NativeMetalExecutionInventory, ApiFailure> {
        // Ensure any open ORE pass is closed and captured before presenting.
        self.end_ore_frame();
        // An empty/inert artboard still clears and presents the acquired
        // drawable, even when the replayer had no screen commands to visit.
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
                "replay did not open presentation frame",
            ));
        };
        let (on_present_complete, on_async_failure) = if self.readback.is_none() {
            (completion.take_deferred_callback(), on_async_failure)
        } else {
            (None, None)
        };
        frame
            .finish_with_readback_and_callbacks(
                self.readback.as_ref(),
                on_present_complete,
                on_async_failure,
            )
            .map_err(renderer_failure)
    }
}

impl Drop for AppleMetalFrameSink<'_> {
    fn drop(&mut self) {
        if self.ore_frame_open {
            self.ore_frame_open = false;
            if let Ok(native) = self.native.try_borrow() {
                native.end_batch_ore_frame();
            }
        }
        if let Ok(mut canvas) = self.canvas.try_borrow_mut() {
            let _ = canvas.take();
        }
        if let Ok(mut screen) = self.screen.try_borrow_mut() {
            let _ = screen.take();
        }
        if let Ok(native) = self.native.try_borrow() {
            native.abort_frame_command_batch();
        }
    }
}

impl DeferredFrameSink for AppleMetalFrameSink<'_> {
    fn target_render_target(&mut self) -> Option<nux_ore_metal::context::RenderTargetInfo> {
        Some(NativeMetalFactory::ore_texture_target(
            self.drawable.texture(),
        ))
    }

    fn set_target_preserved(&mut self, preserved: bool) {
        self.target_preserved = preserved;
    }
    fn frame_mode(&self) -> nux::render_api::RenderCanvasFrameMode {
        self.native.borrow().render_mode().canvas_frame_mode()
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
            let native = self.native.borrow();
            let frame = if self.target_preserved {
                native.begin_drawable_frame_preserving(self.drawable, self.clear_color)
            } else {
                native.begin_drawable_frame(self.drawable, self.clear_color)
            };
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
        match self.native.borrow().begin_batch_ore_frame() {
            Ok(ready) => self.ore_frame_open = ready,
            Err(error) => {
                self.ore_frame_open = false;
                self.failure = Some(renderer_failure(error));
            }
        }
    }

    fn ore_frame_ready(&self) -> bool {
        self.failure.is_none() && self.ore_frame_open
    }

    fn replay_ok(&self) -> bool {
        self.failure.is_none()
    }

    fn end_ore_frame(&mut self) {
        if self.ore_frame_open {
            self.ore_frame_open = false;
            self.native.borrow().end_batch_ore_frame();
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

impl RendererState {
    /// Internal upload seam for UNIV-1824: canonical RGBA8 premultiplied-sRGB
    /// pixels enter through the renderer factory, never as a Swift MTLTexture.
    fn health(&self) -> NuxRendererHealth {
        if self.factory.borrow().has_async_gpu_error() {
            NUX_RENDERER_HEALTH_FAILED
        } else {
            NUX_RENDERER_HEALTH_HEALTHY
        }
    }

    #[allow(dead_code, reason = "consumed by the follow-up image-provider C API")]
    pub(crate) fn upload_rgba8_premul_srgb(
        &mut self,
        width: u32,
        height: u32,
        row_bytes: u32,
        pixels: &[u8],
    ) -> Result<Box<dyn nux::RenderImage>, RendererError> {
        self.factory
            .borrow_mut()
            .upload_rgba8_premul_srgb(width, height, row_bytes, pixels)
    }

    /// # Safety
    /// `pixel_buffer` must be a valid `CVPixelBufferRef` for this call.
    pub(crate) unsafe fn import_pixel_buffer(
        &mut self,
        pixel_buffer: std::ptr::NonNull<c_void>,
    ) -> Result<Box<dyn nux::RenderImage>, RendererError> {
        unsafe { self.factory.borrow_mut().import_pixel_buffer(pixel_buffer) }
    }
}

/// Product-neutral native renderer. The handle owns one exact Metal domain and
/// is affine to its creator thread like the other portable C handles.
pub struct NuxRenderer {
    pub(crate) state: RefCell<RendererState>,
    domain: Arc<RendererDomain>,
}

impl NuxRenderer {
    /// Internal invalidation hook for renderer-owned provider resources.
    #[allow(dead_code, reason = "consumed by the follow-up image-provider C API")]
    pub(crate) fn domain_cache_key(&self) -> RendererDomainCacheKey {
        self.domain.cache_key()
    }
}

static NEXT_RENDERER_DOMAIN_ID: AtomicU64 = AtomicU64::new(1);

fn allocate_renderer_domain() -> Result<Arc<RendererDomain>, ApiFailure> {
    let id = NEXT_RENDERER_DOMAIN_ID
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |id| id.checked_add(1))
        .map_err(|_| {
            ApiFailure::new(
                NuxStatus::RuntimeError,
                "renderer domain identity space is exhausted",
            )
        })?;
    Ok(Arc::new(RendererDomain {
        id,
        generation: AtomicU64::new(1),
    }))
}

#[derive(Debug)]
struct ApiFailure {
    status: NuxStatus,
    message: String,
}

impl ApiFailure {
    fn new(status: NuxStatus, message: impl Into<String>) -> Self {
        Self {
            status,
            message: message.into(),
        }
    }
}

fn renderer_failure(error: RendererError) -> ApiFailure {
    let status = if matches!(
        error,
        RendererError::InvalidDrawable(_) | RendererError::InvalidTextureExtent { .. }
    ) {
        NuxStatus::InvalidArgument
    } else {
        NuxStatus::RuntimeError
    };
    ApiFailure::new(status, error.to_string())
}

fn with_result(
    out_result: *mut *mut NuxCapiResult,
    body: impl FnOnce() -> Result<(), ApiFailure>,
) -> NuxStatus {
    ffi_guard_with_result(out_result, || {
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        match body() {
            Ok(()) => {
                publish_result(out_result, NuxStatus::Ok, "");
                NuxStatus::Ok
            }
            Err(failure) => {
                publish_result(out_result, failure.status, failure.message);
                failure.status
            }
        }
    })
}

/// Hot-path variant: diagnostics are optional and allocated only on failure.
/// A supplied result slot is cleared before any operation work begins.
fn with_optional_failure_result(
    out_result: *mut *mut NuxCapiResult,
    body: impl FnOnce() -> Result<(), ApiFailure>,
) -> NuxStatus {
    ffi_guard_with_result(out_result, || match body() {
        Ok(()) => NuxStatus::Ok,
        Err(failure) => {
            if !out_result.is_null() {
                publish_result(out_result, failure.status, &failure.message);
            }
            failure.status
        }
    })
}

fn with_owned_pointer_result<T>(
    out_owned: *mut *mut c_void,
    out_result: *mut *mut NuxCapiResult,
    body: impl FnOnce() -> Result<T, ApiFailure>,
    into_raw: impl FnOnce(T) -> *mut c_void,
) -> NuxStatus {
    if unsafe { reject_aliased_outputs(out_owned, out_result) } {
        return NuxStatus::InvalidArgument;
    }
    if !out_owned.is_null() {
        unsafe { *out_owned = ptr::null_mut() };
    }
    ffi_guard_with_result(out_result, || {
        if out_owned.is_null() || out_result.is_null() {
            if !out_result.is_null() {
                publish_result(
                    out_result,
                    NuxStatus::NullArgument,
                    "an output pointer is null",
                );
            }
            return NuxStatus::NullArgument;
        }
        match body() {
            Ok(owned) => {
                // Publish the fallible diagnostic first. If it panics, `owned`
                // unwinds as RAII and no +1 pointer has crossed the boundary.
                publish_result(out_result, NuxStatus::Ok, "");
                unsafe { *out_owned = into_raw(owned) };
                NuxStatus::Ok
            }
            Err(failure) => {
                publish_result(out_result, failure.status, &failure.message);
                failure.status
            }
        }
    })
}

fn outputs_alias<T, U>(left: *const T, right: *const U) -> bool {
    !left.is_null() && !right.is_null() && left.cast::<c_void>() == right.cast::<c_void>()
}

unsafe fn reject_aliased_outputs<T>(output: *mut T, out_result: *mut *mut NuxCapiResult) -> bool {
    if !outputs_alias(output, out_result) {
        return false;
    }
    // The shared storage cannot simultaneously contain either typed output.
    // Both representations begin with at least a pointer-sized writable slot,
    // so clear it once and publish neither.
    unsafe { *out_result = ptr::null_mut() };
    true
}

fn validate_output<T>(out: *mut T, minimum_size: usize) -> Result<(), ApiFailure> {
    if out.is_null() {
        return Err(ApiFailure::new(
            NuxStatus::NullArgument,
            "renderer output pointer is null",
        ));
    }
    let caller_size = unsafe { out.cast::<u32>().read() };
    if !struct_size_supports(caller_size, minimum_size) {
        return Err(ApiFailure::new(
            NuxStatus::InvalidStructSize,
            "renderer output struct_size is too small",
        ));
    }
    Ok(())
}

unsafe fn read_operation(
    operation: *const NuxMetalRenderOperation,
) -> Result<NuxMetalRenderOperation, ApiFailure> {
    if operation.is_null() {
        return Err(ApiFailure::new(
            NuxStatus::NullArgument,
            "render operation is null",
        ));
    }
    let caller_size = unsafe { operation.cast::<u32>().read() };
    if !struct_size_supports(caller_size, NUX_METAL_RENDER_OPERATION_V3_MIN_SIZE) {
        return Err(ApiFailure::new(
            NuxStatus::InvalidStructSize,
            "render operation struct_size is too small",
        ));
    }
    let mut value = NuxMetalRenderOperation::default();
    let read_len = usize::try_from(caller_size)
        .unwrap_or(usize::MAX)
        .min(std::mem::size_of::<NuxMetalRenderOperation>());
    unsafe {
        ptr::copy_nonoverlapping(
            operation.cast::<u8>(),
            (&mut value as *mut NuxMetalRenderOperation).cast::<u8>(),
            read_len,
        );
    }
    Ok(value)
}

fn validate_operation_extensions(operation: &NuxMetalRenderOperation) -> Result<(), ApiFailure> {
    let caller_size = operation.struct_size;
    let capture_offset = std::mem::offset_of!(NuxMetalRenderOperation, readback_buffer);
    let capture_end = std::mem::offset_of!(NuxMetalRenderOperation, readback_bytes_per_row)
        .saturating_add(std::mem::size_of::<usize>());
    let full_size = std::mem::size_of::<NuxMetalRenderOperation>();
    if caller_size as usize > capture_offset && (caller_size as usize) < capture_end {
        return Err(ApiFailure::new(
            NuxStatus::InvalidStructSize,
            "render operation contains an incomplete readback extension",
        ));
    }
    if caller_size as usize > capture_end && (caller_size as usize) < full_size {
        return Err(ApiFailure::new(
            NuxStatus::InvalidStructSize,
            "render operation contains an incomplete layout extension",
        ));
    }
    Ok(())
}

fn validate_operation_fit(operation: &NuxMetalRenderOperation) -> Result<(), ApiFailure> {
    match operation.fit {
        NUX_RENDERER_FIT_NONE | NUX_RENDERER_FIT_CONTAIN_CENTER => {}
        NUX_RENDERER_FIT_LAYOUT => {
            if !operation.layout_scale_factor.is_finite() || operation.layout_scale_factor <= 0.0 {
                return Err(ApiFailure::new(
                    NuxStatus::InvalidArgument,
                    "layout scale must be finite and positive",
                ));
            }
        }
        _ => {
            return Err(ApiFailure::new(
                NuxStatus::InvalidArgument,
                "render operation fit is unsupported",
            ));
        }
    }
    Ok(())
}

fn centered_contain_transform(
    bounds: (f32, f32, f32, f32),
    viewport: (u32, u32),
) -> Result<Mat2D, ApiFailure> {
    let (x, y, width, height) = bounds;
    let (viewport_width, viewport_height) = viewport;
    if !x.is_finite()
        || !y.is_finite()
        || !width.is_finite()
        || !height.is_finite()
        || width <= 0.0
        || height <= 0.0
        || viewport_width == 0
        || viewport_height == 0
    {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "artboard bounds and renderer dimensions must be finite and positive",
        ));
    }
    let scale = (viewport_width as f32 / width).min(viewport_height as f32 / height);
    if !scale.is_finite() || scale <= 0.0 {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "artboard fit scale must be finite and positive",
        ));
    }
    let offset_x = (viewport_width as f32 - width * scale) * 0.5 - x * scale;
    let offset_y = (viewport_height as f32 - height * scale) * 0.5 - y * scale;
    if !offset_x.is_finite() || !offset_y.is_finite() {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "artboard fit translation must be finite",
        ));
    }
    Ok(Mat2D([scale, 0.0, 0.0, scale, offset_x, offset_y]))
}

fn validate_completion_fields(
    context: *mut c_void,
    callback: Option<RendererCompletionCallback>,
) -> Result<(), ApiFailure> {
    if callback.is_some() == context.is_null() {
        return Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "completion callback and context must be supplied together",
        ));
    }
    Ok(())
}

fn defer_completion(callback: RendererCompletionCallback, context_identity: usize) {
    DispatchQueue::global_queue(GlobalQueueIdentifier::Priority(
        DispatchQueueGlobalPriority::Default,
    ))
    .exec_async(move || unsafe {
        callback(ptr::with_exposed_provenance_mut(context_identity));
    });
}

struct PendingCompletion {
    callback: Option<RendererCompletionCallback>,
    context_identity: usize,
}

impl PendingCompletion {
    fn new(operation: &NuxMetalRenderOperation) -> Result<Self, ApiFailure> {
        validate_completion_fields(operation.completion_context, operation.completion_callback)?;
        Ok(Self {
            callback: operation.completion_callback,
            context_identity: operation.completion_context.expose_provenance(),
        })
    }

    /// Transfers one-shot deferred completion ownership into an asynchronous
    /// Metal presentation command-buffer callback. Dropping the returned
    /// closure without calling it still defers the callback exactly once.
    fn take_deferred_callback(&mut self) -> Option<Box<dyn FnOnce() + Send>> {
        let callback = self.callback.take()?;
        let owned = Self {
            callback: Some(callback),
            context_identity: self.context_identity,
        };
        Some(Box::new(move || {
            drop(owned);
        }))
    }
}

impl Drop for PendingCompletion {
    fn drop(&mut self) {
        if let Some(callback) = self.callback.take() {
            defer_completion(callback, self.context_identity);
        }
    }
}

fn validate_drawable(
    state: NuxMetalDrawableState,
    drawable: *mut c_void,
) -> Result<bool, ApiFailure> {
    match state {
        NUX_METAL_DRAWABLE_STATE_AVAILABLE if !drawable.is_null() => Ok(true),
        NUX_METAL_DRAWABLE_STATE_TIMEOUT | NUX_METAL_DRAWABLE_STATE_OCCLUDED
            if drawable.is_null() =>
        {
            Ok(false)
        }
        NUX_METAL_DRAWABLE_STATE_AVAILABLE => Err(ApiFailure::new(
            NuxStatus::NullArgument,
            "AVAILABLE requires a non-null CAMetalDrawable",
        )),
        NUX_METAL_DRAWABLE_STATE_TIMEOUT | NUX_METAL_DRAWABLE_STATE_OCCLUDED => {
            Err(ApiFailure::new(
                NuxStatus::InvalidArgument,
                "TIMEOUT and OCCLUDED require a null drawable",
            ))
        }
        _ => Err(ApiFailure::new(
            NuxStatus::InvalidArgument,
            "drawable_state is invalid",
        )),
    }
}

fn outcome(
    state: &RendererState,
    disposition: NuxRendererDisposition,
    inventory: Option<NativeMetalExecutionInventory>,
) -> NuxRendererOutcome {
    let (draw_calls, logical_flushes, atomic_strategy_partitions) =
        inventory.map_or((0, 0, 0), |inventory| {
            (
                u64::try_from(inventory.draw_calls).unwrap_or(u64::MAX),
                u64::try_from(inventory.logical_flushes).unwrap_or(u64::MAX),
                if inventory.mode == RenderMode::ClockwiseAtomic {
                    u64::try_from(inventory.atomic_draw_groups).unwrap_or(u64::MAX)
                } else {
                    0
                },
            )
        });
    NuxRendererOutcome {
        struct_size: u32::try_from(std::mem::size_of::<NuxRendererOutcome>()).unwrap_or(u32::MAX),
        disposition,
        health: state.health(),
        pixel_width: state.pixel_width,
        pixel_height: state.pixel_height,
        draw_calls,
        logical_flushes,
        atomic_strategy_partitions,
    }
}

fn write_outcome(
    out: *mut NuxRendererOutcome,
    value: &NuxRendererOutcome,
) -> Result<(), ApiFailure> {
    unsafe { write_caller_struct(out, value, NUX_RENDERER_OUTCOME_V3_MIN_SIZE) }
        .map_err(|status| ApiFailure::new(status, "renderer outcome could not be written"))
}

/// Creates a Metal renderer without touching UIKit, AppKit, or CAMetalLayer.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_new_metal(
    pixel_width: u32,
    pixel_height: u32,
    out_renderer: *mut *mut NuxRenderer,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    ffi_guard_with_handle_result(out_renderer, out_result, HandleKind::Renderer, || {
        if !out_renderer.is_null() {
            unsafe { *out_renderer = ptr::null_mut() };
        }
        if out_result.is_null() {
            return NuxStatus::NullArgument;
        }
        unsafe { *out_result = ptr::null_mut() };
        if out_renderer.is_null() {
            publish_result(out_result, NuxStatus::NullArgument, "out_renderer is null");
            return NuxStatus::NullArgument;
        }
        let domain = match allocate_renderer_domain() {
            Ok(domain) => domain,
            Err(failure) => {
                publish_result(out_result, failure.status, failure.message);
                return failure.status;
            }
        };
        let factory = match NativeMetalFactory::new(pixel_width.max(1), pixel_height.max(1)) {
            Ok(factory) => factory,
            Err(error) => {
                let failure = renderer_failure(error);
                publish_result(out_result, failure.status, failure.message);
                return failure.status;
            }
        };
        let factory = match AppleMetalFactory::new(factory) {
            Ok(factory) => factory,
            Err(failure) => {
                publish_result(out_result, failure.status, failure.message);
                return failure.status;
            }
        };
        factory.declare_target(pixel_width, pixel_height);
        let renderer = Box::into_raw(Box::new(NuxRenderer {
            state: RefCell::new(RendererState {
                factory: PersistentFactory::new(factory),
                pixel_width,
                pixel_height,
                attached: true,
            }),
            domain,
        }));
        unsafe { *out_renderer = renderer };
        register_handle(renderer, HandleKind::Renderer, thread::current().id());
        publish_result(out_result, NuxStatus::Ok, "");
        NuxStatus::Ok
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_free(renderer: *mut NuxRenderer) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        if renderer.is_null() {
            return NuxStatus::Ok;
        }
        if let Err(status) = remove_handle(renderer, HandleKind::Renderer) {
            return status;
        }
        unsafe { drop(Box::from_raw(renderer)) };
        NuxStatus::Ok
    })
}

/// Copies the renderer's MTLDevice with Objective-C +1 ownership.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_copy_metal_device(
    renderer: *const NuxRenderer,
    out_device: *mut *mut c_void,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    with_owned_pointer_result(
        out_device,
        out_result,
        || {
            let _renderer_call = enter_handle(renderer, HandleKind::Renderer)
                .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
            let renderer = unsafe { renderer.as_ref() }
                .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
            let state = renderer
                .state
                .try_borrow()
                .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
            Ok(state.factory.borrow().retained_metal_device())
        },
        |device: Retained<ProtocolObject<dyn MTLDevice>>| Retained::into_raw(device).cast(),
    )
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_info(
    renderer: *const NuxRenderer,
    out_info: *mut NuxRendererInfo,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    if unsafe { reject_aliased_outputs(out_info, out_result) } {
        return NuxStatus::InvalidArgument;
    }
    with_result(out_result, || {
        validate_output(out_info, NUX_RENDERER_INFO_V3_MIN_SIZE)?;
        let _renderer_call = enter_handle(renderer, HandleKind::Renderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let state = renderer
            .state
            .try_borrow()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        let value = NuxRendererInfo {
            struct_size: u32::try_from(std::mem::size_of::<NuxRendererInfo>()).unwrap_or(u32::MAX),
            pixel_width: state.pixel_width,
            pixel_height: state.pixel_height,
            attached: state.attached,
            health: state.health(),
            generation: renderer.domain.generation.load(Ordering::Relaxed),
        };
        unsafe { write_caller_struct(out_info, &value, NUX_RENDERER_INFO_V3_MIN_SIZE) }
            .map_err(|status| ApiFailure::new(status, "renderer info could not be written"))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_resize(
    renderer: *mut NuxRenderer,
    pixel_width: u32,
    pixel_height: u32,
    out_outcome: *mut NuxRendererOutcome,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    if unsafe { reject_aliased_outputs(out_outcome, out_result) } {
        return NuxStatus::InvalidArgument;
    }
    with_result(out_result, || {
        validate_output(out_outcome, NUX_RENDERER_OUTCOME_V3_MIN_SIZE)?;
        let _renderer_call = enter_handle(renderer, HandleKind::Renderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let mut state = renderer
            .state
            .try_borrow_mut()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        if pixel_width != 0 && pixel_height != 0 {
            state
                .factory
                .borrow_mut()
                .resize(pixel_width, pixel_height)
                .map_err(renderer_failure)?;
        } else {
            state
                .factory
                .borrow()
                .wait_for_gpu()
                .map_err(renderer_failure)?;
            state.factory.borrow().drain_pending_destroys();
        }
        state.pixel_width = pixel_width;
        state.pixel_height = pixel_height;
        let (target_width, target_height) = if state.attached {
            (pixel_width, pixel_height)
        } else {
            (0, 0)
        };
        state
            .factory
            .borrow()
            .declare_target(target_width, target_height);
        let disposition = if pixel_width == 0 || pixel_height == 0 {
            NUX_RENDERER_DISPOSITION_SKIPPED_ZERO_SIZE
        } else {
            NUX_RENDERER_DISPOSITION_RECONFIGURED
        };
        write_outcome(out_outcome, &outcome(&state, disposition, None))
    })
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_detach(
    renderer: *mut NuxRenderer,
    out_outcome: *mut NuxRendererOutcome,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    if unsafe { reject_aliased_outputs(out_outcome, out_result) } {
        return NuxStatus::InvalidArgument;
    }
    with_result(out_result, || {
        validate_output(out_outcome, NUX_RENDERER_OUTCOME_V3_MIN_SIZE)?;
        let _renderer_call = enter_handle(renderer, HandleKind::Renderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let mut state = renderer
            .state
            .try_borrow_mut()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        let wait_result = state.factory.borrow().wait_for_gpu();
        state.factory.borrow().drain_pending_destroys();
        state.attached = false;
        state.factory.borrow().declare_target(0, 0);
        wait_result.map_err(renderer_failure)?;
        write_outcome(
            out_outcome,
            &outcome(&state, NUX_RENDERER_DISPOSITION_NONE, None),
        )
    })
}

/// Reattaches with a fresh native device domain. Players bound to an older
/// generation return HANDLE_MISMATCH until reset explicitly.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_reattach(
    renderer: *mut NuxRenderer,
    pixel_width: u32,
    pixel_height: u32,
    out_outcome: *mut NuxRendererOutcome,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    if unsafe { reject_aliased_outputs(out_outcome, out_result) } {
        return NuxStatus::InvalidArgument;
    }
    with_result(out_result, || {
        validate_output(out_outcome, NUX_RENDERER_OUTCOME_V3_MIN_SIZE)?;
        let _renderer_call = enter_handle(renderer, HandleKind::Renderer)
            .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
        let renderer = unsafe { renderer.as_ref() }
            .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
        let mut state = renderer
            .state
            .try_borrow_mut()
            .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
        if state.attached {
            return Err(ApiFailure::new(
                NuxStatus::InvalidArgument,
                "renderer must be detached before reattach",
            ));
        }
        let factory = AppleMetalFactory::new(
            NativeMetalFactory::new(pixel_width.max(1), pixel_height.max(1))
                .map_err(renderer_failure)?,
        )?;
        let next_generation = renderer
            .domain
            .generation
            .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |generation| {
                generation.checked_add(1)
            })
            .map_err(|_| {
                ApiFailure::new(
                    NuxStatus::RuntimeError,
                    "renderer generation space is exhausted",
                )
            })?
            .saturating_add(1);
        debug_assert_ne!(next_generation, 0);
        *state.factory.borrow_mut() = factory;
        state.pixel_width = pixel_width;
        state.pixel_height = pixel_height;
        state.attached = true;
        state
            .factory
            .borrow()
            .declare_target(pixel_width, pixel_height);
        let disposition = if pixel_width == 0 || pixel_height == 0 {
            NUX_RENDERER_DISPOSITION_SKIPPED_ZERO_SIZE
        } else {
            NUX_RENDERER_DISPOSITION_RECREATED
        };
        write_outcome(out_outcome, &outcome(&state, disposition, None))
    })
}

/// Renders the player's retained artboard into a caller-acquired
/// CAMetalDrawable and schedules presentation. The drawable is borrowed only
/// until this synchronous function returns. Once the operation supplies a
/// readable non-null completion callback and context pair, completion is called
/// exactly once on every path, including failure. Do not release that context
/// again on an error return. This includes rejection of calls made from
/// platform callbacks. Invocation is deferred, never inline.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_renderer_render_player(
    renderer: *mut NuxRenderer,
    player: *mut NuxPlayer,
    operation: *const NuxMetalRenderOperation,
    out_outcome: *mut NuxRendererOutcome,
    out_result: *mut *mut NuxCapiResult,
) -> NuxStatus {
    if super::platform_callback_active() || super::fonts::fallback_hook_active() {
        // The common firewall rejects reentry before its body runs. Consume
        // only the readable completion pair here, without touching handles.
        let _ = std::panic::catch_unwind(|| {
            if let Ok(operation) = unsafe { read_operation(operation) } {
                let _completion = PendingCompletion::new(&operation);
            }
        });
    }
    ffi_guard_with_result(out_result, || {
        let operation = match unsafe { read_operation(operation) } {
            Ok(operation) => operation,
            Err(failure) => return with_optional_failure_result(out_result, || Err(failure)),
        };
        let mut completion = match PendingCompletion::new(&operation) {
            Ok(completion) => completion,
            Err(failure) => return with_optional_failure_result(out_result, || Err(failure)),
        };
        if let Err(failure) = validate_operation_extensions(&operation) {
            return with_optional_failure_result(out_result, || Err(failure));
        }
        if let Err(failure) = validate_operation_fit(&operation) {
            return with_optional_failure_result(out_result, || Err(failure));
        }
        if unsafe { reject_aliased_outputs(out_outcome, out_result) } {
            return NuxStatus::InvalidArgument;
        }
        if operation.readback_buffer.is_null() != (operation.readback_bytes_per_row == 0) {
            return with_optional_failure_result(out_result, || {
                Err(ApiFailure::new(
                    NuxStatus::InvalidArgument,
                    "readback buffer and row stride must be provided together",
                ))
            });
        }
        let drawable_available =
            match validate_drawable(operation.drawable_state, operation.drawable) {
                Ok(available) => available,
                Err(failure) => {
                    return with_optional_failure_result(out_result, || Err(failure));
                }
            };
        with_optional_failure_result(out_result, || {
            validate_output(out_outcome, NUX_RENDERER_OUTCOME_V3_MIN_SIZE)?;
            let _renderer_call = enter_handle(renderer, HandleKind::Renderer)
                .map_err(|status| ApiFailure::new(status, "renderer handle is unavailable"))?;
            let _player_call = enter_handle(player, HandleKind::Player)
                .map_err(|status| ApiFailure::new(status, "player handle is unavailable"))?;
            let renderer_ref = unsafe { renderer.as_ref() }
                .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "renderer is null"))?;
            let player = unsafe { player.as_ref() }
                .ok_or_else(|| ApiFailure::new(NuxStatus::NullArgument, "player is null"))?;
            let _occurrence_call = enter_occurrence(&player.artboard)
                .map_err(|status| ApiFailure::new(status, "player occurrence is unavailable"))?;
            let state = renderer_ref
                .state
                .try_borrow_mut()
                .map_err(|_| ApiFailure::new(NuxStatus::ReentrantCall, "renderer is active"))?;
            if !state.attached {
                return Err(ApiFailure::new(
                    NuxStatus::InvalidArgument,
                    "renderer is not attached",
                ));
            }
            if state.pixel_width == 0 || state.pixel_height == 0 {
                return write_outcome(
                    out_outcome,
                    &outcome(&state, NUX_RENDERER_DISPOSITION_SKIPPED_ZERO_SIZE, None),
                );
            }
            if !drawable_available {
                let disposition = if operation.drawable_state == NUX_METAL_DRAWABLE_STATE_OCCLUDED {
                    NUX_RENDERER_DISPOSITION_SKIPPED_OCCLUDED
                } else {
                    NUX_RENDERER_DISPOSITION_SKIPPED_TIMEOUT
                };
                return write_outcome(out_outcome, &outcome(&state, disposition, None));
            }

            let generation = renderer_ref.domain.generation.load(Ordering::Relaxed);
            match &player.artboard.renderer_domain {
                RendererDomainBinding::Metal {
                    domain: bound_domain,
                    generation: bound_generation,
                    ..
                } if bound_domain.id == renderer_ref.domain.id
                    && Arc::ptr_eq(bound_domain, &renderer_ref.domain)
                    && *bound_generation == generation => {}
                _ => {
                    return Err(ApiFailure::new(
                        NuxStatus::HandleMismatch,
                        "player was not imported through this Metal renderer generation",
                    ));
                }
            }
            player
                .artboard
                .refresh_renderer_domain_invalidation()
                .and_then(|()| player.artboard.refresh_bound_view_model_invalidation())
                .map_err(|status| ApiFailure::new(status, "player render revision overflowed"))?;
            let rendered_revision = player.artboard.render_revision.get();
            let drawable = unsafe {
                NonNull::new(operation.drawable)
                    .ok_or_else(|| {
                        ApiFailure::new(
                            NuxStatus::NullArgument,
                            "AVAILABLE requires a non-null CAMetalDrawable",
                        )
                    })?
                    .cast::<ProtocolObject<dyn CAMetalDrawable>>()
                    .as_ref()
            };
            let readback = if operation.readback_buffer.is_null() {
                None
            } else {
                // The optional Objective-C buffer is borrowed under the same
                // synchronous call contract as the supplied drawable.
                let buffer = unsafe {
                    &*operation
                        .readback_buffer
                        .cast::<ProtocolObject<dyn MTLBuffer>>()
                };
                Some(
                    NativeMetalReadback::new(
                        &drawable.texture(),
                        buffer,
                        operation.readback_bytes_per_row,
                    )
                    .map_err(renderer_failure)?,
                )
            };
            // Snapshot the retained routing owners, then release the import
            // factory borrow before script callbacks allocate into it.
            let (mut session, replayer, native) = {
                let factory = state.factory.borrow();
                (
                    factory.session.clone(),
                    factory.replayer.clone(),
                    factory.native.clone(),
                )
            };
            native
                .borrow()
                .validate_drawable_texture(&drawable.texture())
                .map_err(renderer_failure)?;
            if let Some(error) = native.borrow().take_pending_async_gpu_error() {
                return Err(renderer_failure(error));
            }
            session
                .ore_context
                .borrow_mut()
                .setTarget(nux_ore_metal::context::TargetDesc::color8(
                    state.pixel_width,
                    state.pixel_height,
                    true,
                ));
            if let Some(engine_cell) = player.artboard.engine.as_ref() {
                let mut engine = engine_cell.try_borrow_mut().map_err(|_| {
                    ApiFailure::new(NuxStatus::ReentrantCall, "player occurrence is active")
                })?;
                let (w, h) = engine.player.layout_size();
                let bounds = (0.0, 0.0, w, h);
                let transform = if operation.fit == NUX_RENDERER_FIT_CONTAIN_CENTER {
                    Some(centered_contain_transform(
                        bounds,
                        (state.pixel_width, state.pixel_height),
                    )?)
                } else if operation.fit == NUX_RENDERER_FIT_LAYOUT {
                    Some(
                        super::renderer_layout::layout_transform(
                            bounds,
                            (state.pixel_width, state.pixel_height),
                            operation.layout_scale_factor,
                        )
                        .map_err(|message| ApiFailure::new(NuxStatus::InvalidArgument, message))?,
                    )
                } else {
                    None
                };
                let pixel_ratio = transform
                    .map(|t| t.0[0].hypot(t.0[1]).max(t.0[2].hypot(t.0[3])))
                    .filter(|s| s.is_finite() && *s > 0.0)
                    .unwrap_or(1.0);
                // Sync the effective surface pixel ratio before drawing so offscreen
                // targets and `context:pixelRatio()` observe it immediately, while
                // any pending script `resize` callback runs on the next `nux_player_step`
                // (which advances `render_revision` itself). Do not invalidate the
                // occurrence after `acknowledge_presented`, or immediate post-present
                // semantic captures fail with `HandleMismatch`.
                let _ = engine.player.set_pixel_ratio(pixel_ratio);
                let screen_mat = transform.map_or(nux::render_api::Mat2D([1.0, 0.0, 0.0, 1.0, 0.0, 0.0]), |t| t);
                engine.player.set_screen_target_context(Some(
                    nux::engine::ScreenTargetContext {
                        transform: screen_mat.0,
                        width_px: state.pixel_width,
                        height_px: state.pixel_height,
                        clear_color: operation.clear_color,
                    },
                ));
                session.record_ore_replay_marker();
                let mut recording = session.make_screen_renderer(0);
                recording.save();
                if let Some(transform) = transform {
                    recording.transform(transform);
                }
                engine.draw_with_renderer(recording.as_mut());
                engine.player.set_screen_target_context(None);
                recording.restore();
                drop(recording);
                drop(engine);
            } else {
                return Err(ApiFailure::new(
                    NuxStatus::RuntimeError,
                    "player occurrence has no nux-engine artboard",
                ));
            }
            // Source takeFrame snapshots every retained resource before
            // resetting the producer. The consumer's resident tables persist
            // across presentations in this exact renderer generation.
            let frame = take_frame(&mut session);
            let frame_commit_token = Arc::clone(&frame.frame_commit_token);
            let mut sink =
                AppleMetalFrameSink::new(native, drawable, operation.clear_color, readback)?;
            replayer.borrow_mut().replay_frame(&frame, &mut sink);
            let failed_revision_slot = Arc::clone(&player.artboard.failed_async_present_revision);
            let async_commit_token = Arc::clone(&frame_commit_token);
            let on_async_failure: Arc<dyn Fn() + Send + Sync> = Arc::new(move || {
                async_commit_token.mark_abandoned();
                super::ArtboardOccurrence::record_async_present_failure(
                    &failed_revision_slot,
                    rendered_revision,
                );
            });
            let inventory = match sink.finish(&mut completion, Some(on_async_failure)) {
                Ok(inventory) => inventory,
                Err(error) => {
                    frame_commit_token.mark_abandoned();
                    return Err(error);
                }
            };
            player
                .artboard
                .acknowledge_presented(rendered_revision)
                .map_err(|status| {
                    ApiFailure::new(
                        status,
                        "presented player revision no longer matches the rendered occurrence",
                    )
                })?;
            write_outcome(
                out_outcome,
                &outcome(&state, NUX_RENDERER_DISPOSITION_PRESENTED, Some(inventory)),
            )
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nux_capi_result_free;
    #[cfg(feature = "apple-authored-msl")]
    use nux::GpuCanvasShaderProfile;
    use std::cell::Cell;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicUsize};
    use std::time::{Duration, Instant};

    thread_local! {
        static IN_RENDER_CALL: Cell<bool> = const { Cell::new(false) };
    }

    struct CompletionProbe {
        calls: AtomicUsize,
        inline: AtomicBool,
    }

    unsafe extern "C" fn probing_completion(context: *mut c_void) {
        let probe = unsafe { &*context.cast::<CompletionProbe>() };
        IN_RENDER_CALL.with(|active| {
            if active.get() {
                probe.inline.store(true, Ordering::Release);
            }
        });
        probe.calls.fetch_add(1, Ordering::Release);
    }

    fn operation_with_probe(probe: *mut CompletionProbe) -> NuxMetalRenderOperation {
        NuxMetalRenderOperation {
            completion_context: probe.cast(),
            completion_callback: Some(probing_completion),
            ..NuxMetalRenderOperation::default()
        }
    }

    fn wait_for_completion(probe: &CompletionProbe) {
        let deadline = Instant::now()
            .checked_add(Duration::from_secs(2))
            .expect("two-second completion deadline fits in Instant");
        while probe.calls.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
            std::thread::yield_now();
        }
        assert_eq!(probe.calls.load(Ordering::Acquire), 1);
        assert!(!probe.inline.load(Ordering::Acquire));
    }

    fn call_with_probe(
        mut operation: NuxMetalRenderOperation,
        outcome: *mut NuxRendererOutcome,
        result: *mut *mut NuxCapiResult,
    ) -> NuxStatus {
        IN_RENDER_CALL.with(|active| active.set(true));
        let status = unsafe {
            nux_renderer_render_player(
                ptr::null_mut(),
                ptr::null_mut(),
                &raw mut operation,
                outcome,
                result,
            )
        };
        IN_RENDER_CALL.with(|active| active.set(false));
        status
    }

    unsafe extern "C" fn completion(_: *mut c_void) {}

    #[cfg(feature = "apple-authored-msl")]
    #[test]
    fn apple_renderer_routes_shader_assets_through_its_persistent_metal_domain() {
        let factory =
            AppleMetalFactory::new(NativeMetalFactory::new(8, 8).expect("native Metal factory"))
                .expect("authored-MSL renderer factory");
        let state = RendererState {
            factory: PersistentFactory::new(factory),
            pixel_width: 8,
            pixel_height: 8,
            attached: true,
        };
        let wrapped = state.factory.clone();

        assert_eq!(
            wrapped.gpu_canvas_shader_profile(),
            GpuCanvasShaderProfile::TrustedAppleMetal,
        );
        let context = wrapped
            .persistent_context()
            .expect("asset wrapper preserves the renderer's persistent context");
        context.with_factory(|factory| {
            assert_eq!(
                factory.gpu_canvas_shader_profile(),
                GpuCanvasShaderProfile::TrustedAppleMetal,
            );
        });
    }

    #[test]
    fn completion_context_and_callback_are_an_owned_pair() {
        assert!(validate_completion_fields(ptr::null_mut(), None).is_ok());
        assert!(validate_completion_fields(ptr::dangling_mut(), Some(completion)).is_ok());
        assert!(validate_completion_fields(ptr::null_mut(), Some(completion)).is_err());
        assert!(validate_completion_fields(ptr::dangling_mut(), None).is_err());
    }

    #[test]
    fn drawable_availability_is_explicit_and_pointer_consistent() {
        assert!(matches!(
            validate_drawable(NUX_METAL_DRAWABLE_STATE_AVAILABLE, ptr::dangling_mut()),
            Ok(true)
        ));
        assert!(matches!(
            validate_drawable(NUX_METAL_DRAWABLE_STATE_TIMEOUT, ptr::null_mut()),
            Ok(false)
        ));
        assert!(matches!(
            validate_drawable(NUX_METAL_DRAWABLE_STATE_OCCLUDED, ptr::null_mut()),
            Ok(false)
        ));
        assert!(validate_drawable(NUX_METAL_DRAWABLE_STATE_AVAILABLE, ptr::null_mut()).is_err());
        assert!(validate_drawable(NUX_METAL_DRAWABLE_STATE_TIMEOUT, ptr::dangling_mut()).is_err());
        assert!(validate_drawable(u32::MAX, ptr::null_mut()).is_err());
    }

    #[test]
    fn renderer_outcomes_are_stable_fixed_width_values() {
        assert_eq!(NUX_RENDERER_DISPOSITION_PRESENTED, 1);
        assert_eq!(NUX_RENDERER_DISPOSITION_SKIPPED_TIMEOUT, 3);
        assert_eq!(NUX_RENDERER_DISPOSITION_SKIPPED_OCCLUDED, 4);
        assert_eq!(NUX_RENDERER_DISPOSITION_RECREATED, 6);
        assert_eq!(NUX_RENDERER_DISPOSITION_OUT_OF_MEMORY, 8);
        assert_eq!(std::mem::size_of::<NuxRendererDisposition>(), 4);
        assert_eq!(std::mem::size_of::<NuxRendererHealth>(), 4);
    }

    #[test]
    fn layout_fit_uses_points_to_pixels_and_artboard_origin() {
        use crate::renderer_layout::layout_transform;
        for (bounds, viewport, scale, expected) in [
            (
                (0.0, 0.0, 393.0, 852.0),
                (1179, 2556),
                3.0,
                [3.0, 0.0, 0.0, 3.0, 0.0, 0.0],
            ),
            (
                (0.0, 0.0, 375.0, 667.0),
                (750, 1334),
                2.0,
                [2.0, 0.0, 0.0, 2.0, 0.0, 0.0],
            ),
            (
                (10.0, 20.0, 393.0, 852.0),
                (1179, 2556),
                3.0,
                [3.0, 0.0, 0.0, 3.0, -30.0, -60.0],
            ),
        ] {
            assert_eq!(
                layout_transform(bounds, viewport, scale).unwrap(),
                Mat2D(expected)
            );
        }
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            assert!(layout_transform((0.0, 0.0, 393.0, 852.0), (1179, 2556), scale).is_err());
        }
        assert!(layout_transform((0.0, 0.0, f32::MAX, f32::MAX), (1, 1), f32::MAX).is_err());
    }

    #[test]
    fn centered_contain_fit_scales_and_letterboxes_authored_bounds() {
        assert_eq!(NUX_RENDERER_FIT_NONE, 0);
        assert_eq!(NUX_RENDERER_FIT_CONTAIN_CENTER, 1);
        assert_eq!(std::mem::size_of::<NuxRendererFit>(), 4);

        assert_eq!(
            centered_contain_transform((0.0, 0.0, 100.0, 50.0), (300, 300))
                .expect("landscape bounds fit"),
            Mat2D([3.0, 0.0, 0.0, 3.0, 0.0, 75.0])
        );
        assert_eq!(
            centered_contain_transform((0.0, 0.0, 100.0, 200.0), (300, 300))
                .expect("portrait bounds fit"),
            Mat2D([1.5, 0.0, 0.0, 1.5, 75.0, 0.0])
        );
        assert_eq!(
            centered_contain_transform((10.0, -5.0, 100.0, 50.0), (300, 300))
                .expect("offset bounds fit"),
            Mat2D([3.0, 0.0, 0.0, 3.0, -30.0, 90.0])
        );
        for bounds in [(0.0, 0.0, 0.0, 50.0), (0.0, 0.0, 100.0, f32::NAN)] {
            assert!(centered_contain_transform(bounds, (300, 300)).is_err());
        }
        assert!(centered_contain_transform((0.0, 0.0, 100.0, 50.0), (0, 300)).is_err());
    }

    #[test]
    fn legacy_render_operation_prefix_defaults_to_raw_coordinates() {
        #[repr(C)]
        struct LegacyRenderOperation {
            struct_size: u32,
            drawable_state: NuxMetalDrawableState,
            drawable: *mut c_void,
            clear_color: u32,
            completion_context: *mut c_void,
            completion_callback: Option<RendererCompletionCallback>,
        }

        let legacy = LegacyRenderOperation {
            struct_size: u32::try_from(std::mem::size_of::<LegacyRenderOperation>())
                .expect("legacy operation size fits u32"),
            drawable_state: NUX_METAL_DRAWABLE_STATE_TIMEOUT,
            drawable: ptr::null_mut(),
            clear_color: 0,
            completion_context: ptr::null_mut(),
            completion_callback: None,
        };
        let operation =
            unsafe { read_operation((&raw const legacy).cast::<NuxMetalRenderOperation>()) }
                .expect("legacy operation prefix remains accepted");
        assert_eq!(operation.fit, NUX_RENDERER_FIT_NONE);
        assert!(operation.readback_buffer.is_null());
        assert_eq!(operation.readback_bytes_per_row, 0);

        let invalid = NuxMetalRenderOperation {
            fit: u32::MAX,
            ..NuxMetalRenderOperation::default()
        };
        assert!(validate_operation_fit(&invalid).is_err());
    }

    #[test]
    fn readback_extension_requires_its_complete_prefix() {
        let offset = std::mem::offset_of!(NuxMetalRenderOperation, readback_buffer);
        let size = std::mem::offset_of!(NuxMetalRenderOperation, readback_bytes_per_row)
            + std::mem::size_of::<usize>();
        let mut operation = NuxMetalRenderOperation {
            fit: NUX_RENDERER_FIT_CONTAIN_CENTER,
            readback_buffer: ptr::dangling_mut(),
            readback_bytes_per_row: 256,
            ..NuxMetalRenderOperation::default()
        };
        operation.struct_size = u32::try_from(offset).unwrap();
        let legacy = unsafe { read_operation(&operation) }.expect("old fit prefix");
        assert_eq!(legacy.fit, NUX_RENDERER_FIT_CONTAIN_CENTER);
        assert!(legacy.readback_buffer.is_null());
        assert_eq!(legacy.readback_bytes_per_row, 0);
        for partial in (offset + 1)..size {
            operation.struct_size = u32::try_from(partial).unwrap();
            let error =
                validate_operation_extensions(&unsafe { read_operation(&operation) }.unwrap())
                    .expect_err("partial capture prefix");
            assert_eq!(error.status, NuxStatus::InvalidStructSize);
        }
        operation.struct_size = u32::try_from(size).unwrap();
        let complete = unsafe { read_operation(&operation) }.expect("full capture prefix");
        assert_eq!(complete.readback_buffer, operation.readback_buffer);
        assert_eq!(complete.readback_bytes_per_row, 256);
    }

    #[test]
    fn layout_operation_requires_a_complete_extension_and_positive_scale() {
        let mut operation = NuxMetalRenderOperation {
            struct_size: 64,
            fit: NUX_RENDERER_FIT_CONTAIN_CENTER,
            layout_scale_factor: 2.0,
            ..NuxMetalRenderOperation::default()
        };
        let prefix = unsafe { read_operation(&operation) }.unwrap();
        assert_eq!(prefix.layout_scale_factor, 0.0);
        operation.fit = NUX_RENDERER_FIT_LAYOUT;
        assert_eq!(
            validate_operation_fit(&unsafe { read_operation(&operation) }.unwrap())
                .unwrap_err()
                .status,
            NuxStatus::InvalidArgument
        );
        for partial in 65..72 {
            operation.struct_size = partial;
            assert_eq!(
                validate_operation_extensions(&unsafe { read_operation(&operation) }.unwrap())
                    .unwrap_err()
                    .status,
                NuxStatus::InvalidStructSize
            );
        }
        operation.struct_size = 72;
        assert_eq!(
            unsafe { read_operation(&operation) }
                .unwrap()
                .layout_scale_factor,
            2.0
        );
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            operation.layout_scale_factor = scale;
            assert_eq!(
                validate_operation_fit(&unsafe { read_operation(&operation) }.unwrap())
                    .unwrap_err()
                    .status,
                NuxStatus::InvalidArgument
            );
        }
    }

    #[test]
    fn invalid_layout_scale_releases_accepted_completion_once() {
        for scale in [0.0, -1.0, f32::NAN, f32::INFINITY] {
            let probe = Box::into_raw(Box::new(CompletionProbe {
                calls: AtomicUsize::new(0),
                inline: AtomicBool::new(false),
            }));
            let mut operation = operation_with_probe(probe);
            operation.fit = NUX_RENDERER_FIT_LAYOUT;
            operation.layout_scale_factor = scale;
            let mut outcome = NuxRendererOutcome::default();
            assert_eq!(
                call_with_probe(operation, &raw mut outcome, ptr::null_mut()),
                NuxStatus::InvalidArgument
            );
            wait_for_completion(unsafe { &*probe });
            drop(unsafe { Box::from_raw(probe) });
        }
    }

    #[test]
    fn callback_reentry_releases_readable_completion_once() {
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut outcome = NuxRendererOutcome::default();
        let mut result = ptr::dangling_mut();
        let status = crate::with_platform_callback(|| {
            call_with_probe(
                operation_with_probe(probe),
                &raw mut outcome,
                &raw mut result,
            )
        });
        assert_eq!(status, NuxStatus::ReentrantCall);
        assert!(result.is_null());
        wait_for_completion(unsafe { &*probe });
        drop(unsafe { Box::from_raw(probe) });
    }

    #[test]
    fn font_hook_reentry_releases_readable_completion_once() {
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut outcome = NuxRendererOutcome::default();
        let mut result = ptr::dangling_mut();
        let status = crate::fonts::with_fallback_hook_for_test(|| {
            call_with_probe(
                operation_with_probe(probe),
                &raw mut outcome,
                &raw mut result,
            )
        });
        assert_eq!(status, NuxStatus::ReentrantCall);
        assert!(result.is_null());
        wait_for_completion(unsafe { &*probe });
        drop(unsafe { Box::from_raw(probe) });
    }

    #[test]
    fn unsupported_fit_releases_readable_completion_once() {
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut operation = operation_with_probe(probe);
        operation.fit = u32::MAX;
        let mut outcome = NuxRendererOutcome::default();
        assert_eq!(
            call_with_probe(operation, &raw mut outcome, ptr::null_mut()),
            NuxStatus::InvalidArgument
        );
        wait_for_completion(unsafe { &*probe });
        drop(unsafe { Box::from_raw(probe) });
    }

    #[test]
    fn incomplete_extensions_release_readable_completion_once() {
        for size in [56, 68] {
            let probe = Box::into_raw(Box::new(CompletionProbe {
                calls: AtomicUsize::new(0),
                inline: AtomicBool::new(false),
            }));
            let mut operation = operation_with_probe(probe);
            operation.struct_size = size;
            let mut outcome = NuxRendererOutcome::default();
            assert_eq!(
                call_with_probe(operation, &raw mut outcome, ptr::null_mut()),
                NuxStatus::InvalidStructSize
            );
            wait_for_completion(unsafe { &*probe });
            drop(unsafe { Box::from_raw(probe) });
        }
    }

    #[test]
    fn malformed_readback_still_releases_accepted_completion_once() {
        for (buffer, stride) in [(ptr::null_mut(), 256), (ptr::dangling_mut(), 0)] {
            let probe = Box::into_raw(Box::new(CompletionProbe {
                calls: AtomicUsize::new(0),
                inline: AtomicBool::new(false),
            }));
            let mut operation = operation_with_probe(probe);
            operation.readback_buffer = buffer;
            operation.readback_bytes_per_row = stride;
            let mut outcome = NuxRendererOutcome::default();
            assert_eq!(
                call_with_probe(operation, &raw mut outcome, ptr::null_mut()),
                NuxStatus::InvalidArgument
            );
            wait_for_completion(unsafe { &*probe });
            unsafe { drop(Box::from_raw(probe)) };
        }
    }

    #[test]
    fn valid_completion_is_deferred_once_on_validation_failures() {
        // A null optional result slot must not prevent completion ownership.
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut outcome = NuxRendererOutcome::default();
        let status = call_with_probe(
            operation_with_probe(probe),
            &raw mut outcome,
            ptr::null_mut(),
        );
        assert_eq!(status, NuxStatus::NullArgument);
        wait_for_completion(unsafe { &*probe });
        unsafe { drop(Box::from_raw(probe)) };

        // An invalid drawable pair is rejected after acquiring completion.
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut operation = operation_with_probe(probe);
        operation.drawable_state = NUX_METAL_DRAWABLE_STATE_AVAILABLE;
        let status = call_with_probe(operation, &raw mut outcome, ptr::null_mut());
        assert_eq!(status, NuxStatus::NullArgument);
        wait_for_completion(unsafe { &*probe });
        unsafe { drop(Box::from_raw(probe)) };

        // Aliased slots are cleared and cannot receive either output type.
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut shared = ptr::dangling_mut::<NuxCapiResult>();
        let shared_slot = &raw mut shared;
        let status = call_with_probe(
            operation_with_probe(probe),
            shared_slot.cast::<NuxRendererOutcome>(),
            shared_slot,
        );
        assert_eq!(status, NuxStatus::InvalidArgument);
        assert!(shared.is_null());
        wait_for_completion(unsafe { &*probe });
        unsafe { drop(Box::from_raw(probe)) };

        // Invalid handles publish a bounded failure only when requested.
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut result = ptr::dangling_mut();
        let status = call_with_probe(
            operation_with_probe(probe),
            &raw mut outcome,
            &raw mut result,
        );
        assert_eq!(status, NuxStatus::NullArgument);
        assert!(!result.is_null());
        wait_for_completion(unsafe { &*probe });
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        unsafe { drop(Box::from_raw(probe)) };
    }

    #[test]
    fn short_operation_prefix_cannot_transfer_an_unread_completion() {
        let probe = Box::into_raw(Box::new(CompletionProbe {
            calls: AtomicUsize::new(0),
            inline: AtomicBool::new(false),
        }));
        let mut operation = operation_with_probe(probe);
        operation.struct_size = u32::try_from(std::mem::size_of::<u32>())
            .expect("u32 size fits in the ABI struct-size field");
        let mut outcome = NuxRendererOutcome::default();
        let status = call_with_probe(operation, &raw mut outcome, ptr::null_mut());
        assert_eq!(status, NuxStatus::InvalidStructSize);
        std::thread::sleep(Duration::from_millis(20));
        assert_eq!(unsafe { &*probe }.calls.load(Ordering::Acquire), 0);
        unsafe { drop(Box::from_raw(probe)) };
    }

    #[test]
    fn control_and_hot_path_result_firewalls_replace_partial_publications() {
        fn assert_generic_runtime_failure(result: *mut NuxCapiResult) {
            assert!(!result.is_null());
            let mut result_status = NuxStatus::Ok;
            assert_eq!(
                unsafe { crate::nux_capi_result_status(result, &raw mut result_status) },
                NuxStatus::Ok
            );
            assert_eq!(result_status, NuxStatus::RuntimeError);
            assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        }

        let mut control_result = ptr::null_mut();
        let control_result_slot = &raw mut control_result;
        let status = with_result(control_result_slot, || -> Result<(), ApiFailure> {
            publish_result(control_result_slot, NuxStatus::Ok, "partial control result");
            panic!("injected panic after control result publication");
        });
        assert_eq!(status, NuxStatus::RuntimeError);
        assert_generic_runtime_failure(control_result);

        let mut hot_result = ptr::null_mut();
        let hot_result_slot = &raw mut hot_result;
        let status = with_optional_failure_result(hot_result_slot, || -> Result<(), ApiFailure> {
            publish_result(
                hot_result_slot,
                NuxStatus::InvalidArgument,
                "partial hot result",
            );
            panic!("injected panic after hot result publication");
        });
        assert_eq!(status, NuxStatus::RuntimeError);
        assert_generic_runtime_failure(hot_result);
    }

    #[test]
    fn owned_pointer_and_renderer_create_roll_back_after_result_publication_panics() {
        struct DropProbe(Arc<AtomicUsize>);
        impl Drop for DropProbe {
            fn drop(&mut self) {
                self.0.fetch_add(1, Ordering::Release);
            }
        }

        let drops = Arc::new(AtomicUsize::new(0));
        let mut owned = ptr::dangling_mut::<c_void>();
        let mut result = ptr::null_mut();
        crate::panic_after_next_result_publication();
        let status = with_owned_pointer_result(
            &raw mut owned,
            &raw mut result,
            || Ok::<_, ApiFailure>(DropProbe(Arc::clone(&drops))),
            |_owned| ptr::dangling_mut(),
        );
        assert_eq!(status, NuxStatus::RuntimeError);
        assert!(owned.is_null());
        assert_eq!(drops.load(Ordering::Acquire), 1);
        let mut result_status = NuxStatus::Ok;
        assert_eq!(
            unsafe { crate::nux_capi_result_status(result, &raw mut result_status) },
            NuxStatus::Ok
        );
        assert_eq!(result_status, NuxStatus::RuntimeError);
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);

        let mut renderer = ptr::null_mut();
        result = ptr::null_mut();
        crate::panic_after_next_result_publication();
        let status = unsafe { nux_renderer_new_metal(1, 1, &raw mut renderer, &raw mut result) };
        assert_eq!(status, NuxStatus::RuntimeError);
        assert!(renderer.is_null());
        assert_eq!(
            unsafe { crate::nux_capi_result_status(result, &raw mut result_status) },
            NuxStatus::Ok
        );
        assert_eq!(result_status, NuxStatus::RuntimeError);
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
    }

    #[test]
    fn resize_and_wait_for_gpu_reject_actively_borrowed_ore_without_panicking() {
        let Ok(mut factory) = NativeMetalFactory::new(8, 8) else {
            return;
        };
        let Some(ore) = factory.ore() else {
            return;
        };
        {
            let _borrow = ore.borrow_mut();
            assert!(
                factory.wait_for_gpu().is_err(),
                "wait_for_gpu must return Err instead of panicking when ORE is borrowed"
            );
            assert!(
                factory.resize(16, 16).is_err(),
                "resize must return Err instead of panicking when ORE is borrowed"
            );
        }
        assert!(factory.wait_for_gpu().is_ok());
        assert!(factory.resize(16, 16).is_ok());
    }

    #[test]
    fn finish_present_invokes_plain_callback_on_early_pre_commit_failure() {
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::MTLPixelFormat;
        use objc2_quartz_core::CAMetalLayer;

        let Ok(factory) = NativeMetalFactory::new(8, 8) else {
            return;
        };
        autoreleasepool(|_| {
            let layer = CAMetalLayer::new();
            layer.setDevice(Some(&factory.retained_metal_device()));
            layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
            layer.setDrawableSize(CGSize::new(8.0, 8.0));
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            let frame = factory
                .begin_drawable_frame(&drawable, 0)
                .expect("open drawable frame");
            // Drop the queue so `finish_present` fails before committing.
            factory.set_metal_command_queue(None);
            let called = Arc::new(AtomicBool::new(false));
            let called_for_cb = Arc::clone(&called);
            let result = frame.finish_with_readback_and_completion(
                None,
                Some(Box::new(move || {
                    called_for_cb.store(true, Ordering::Release);
                })),
            );
            assert!(result.is_err(), "cleared queue must fail finish_present");
            assert!(
                called.load(Ordering::Acquire),
                "plain completion callback must still fire on early pre-commit failure"
            );
        });
    }

    #[test]
    fn mutable_render_buffer_wraps_across_pipelined_frames_without_hazard() {
        use nux::render_api::{
            BlendMode, Factory, ImageSampler, RenderBufferFlags, RenderBufferType, Renderer,
        };
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::MTLPixelFormat;
        use objc2_quartz_core::CAMetalLayer;

        let Ok(mut factory) = NativeMetalFactory::new(16, 16) else {
            return;
        };
        let image = factory
            .upload_rgba8_premul_srgb(1, 1, 4, &[255, 64, 32, 255])
            .expect("upload 1x1 mesh texture");
        let mut vertices = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::None,
            3 * 2 * std::mem::size_of::<f32>(),
        );
        let mut uvs = factory.make_render_buffer(
            RenderBufferType::Vertex,
            RenderBufferFlags::MappedOnceAtInitialization,
            3 * 2 * std::mem::size_of::<f32>(),
        );
        let uv_data: [f32; 6] = [0.0, 0.0, 1.0, 0.0, 0.0, 1.0];
        for (dst, src) in uvs.map_mut().chunks_exact_mut(4).zip(uv_data) {
            dst.copy_from_slice(&src.to_ne_bytes());
        }
        uvs.unmap();
        let mut indices = factory.make_render_buffer(
            RenderBufferType::Index,
            RenderBufferFlags::MappedOnceAtInitialization,
            3 * std::mem::size_of::<u16>(),
        );
        for (dst, src) in indices.map_mut().chunks_exact_mut(2).zip([0_u16, 1, 2]) {
            dst.copy_from_slice(&src.to_ne_bytes());
        }
        indices.unmap();

        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setDrawableSize(CGSize::new(16.0, 16.0));
        layer.setMaximumDrawableCount(3);

        let completed = Arc::new(AtomicUsize::new(0));
        let mut submitted = 0_usize;
        for frame_index in 0..6_usize {
            let offset = frame_index as f32;
            let verts: [f32; 6] = [offset, offset, offset + 8.0, offset, offset, offset + 8.0];
            // On frame 3 (first wrap back to slot 0), map inside
            // `with_ore_context` while `MechanicalRenderContext` is mutably
            // borrowed to verify slot synchronization is never bypassed.
            let write_vertices = |vertices: &mut dyn nux::render_api::RenderBuffer| {
                for (dst, src) in vertices.map_mut().chunks_exact_mut(4).zip(verts) {
                    dst.copy_from_slice(&src.to_ne_bytes());
                }
                vertices.unmap();
            };
            if frame_index == 3 {
                let mut mapped_in_ore = false;
                let _ = factory.with_ore_context(|_| {
                    write_vertices(vertices.as_mut());
                    mapped_in_ore = true;
                });
                if !mapped_in_ore {
                    write_vertices(vertices.as_mut());
                }
            } else {
                write_vertices(vertices.as_mut());
            }
            let presented = autoreleasepool(|_| {
                let Some(drawable) = layer.nextDrawable() else {
                    return false;
                };
                let mut frame = factory
                    .begin_drawable_frame(&drawable, 0xff000000)
                    .expect("open drawable frame");
                frame.draw_image_mesh(
                    Some(image.as_ref()),
                    ImageSampler::LINEAR_CLAMP,
                    Some(vertices.as_ref()),
                    Some(uvs.as_ref()),
                    Some(indices.as_ref()),
                    3,
                    3,
                    BlendMode::SrcOver,
                    1.0,
                );
                let completed_for_cb = Arc::clone(&completed);
                frame
                    .finish_with_readback_and_completion(
                        None,
                        Some(Box::new(move || {
                            completed_for_cb.fetch_add(1, Ordering::Release);
                        })),
                    )
                    .expect("pipelined mesh present");
                true
            });
            if !presented {
                break;
            }
            submitted += 1;
        }
        factory
            .wait_for_gpu()
            .expect("drain all pipelined mesh frames");
        if submitted > 0 {
            assert_eq!(submitted, 6);
        }
        assert!(!factory.has_async_gpu_error());
        assert_eq!(completed.load(Ordering::Acquire), submitted);
    }

    #[test]
    fn queue_replacement_drains_and_panicking_callback_never_strands_wait_for_gpu() {
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLDevice, MTLPixelFormat};
        use objc2_quartz_core::CAMetalLayer;

        let Ok(factory) = NativeMetalFactory::new(8, 8) else {
            return;
        };
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setDrawableSize(CGSize::new(8.0, 8.0));

        // 1. Submit an async present on queue A, then replace with queue B:
        //    queue replacement must drain queue A's outstanding submission.
        let completed_a = Arc::new(AtomicBool::new(false));
        let completed_a_cb = Arc::clone(&completed_a);
        let submitted = autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return false;
            };
            let frame = factory
                .begin_drawable_frame(&drawable, 0xff112233)
                .expect("open drawable frame");
            frame
                .finish_with_readback_and_completion(
                    None,
                    Some(Box::new(move || {
                        completed_a_cb.store(true, Ordering::Release);
                    })),
                )
                .expect("pipelined present on queue A");
            true
        });
        if !submitted {
            return;
        }
        let replacement_queue = factory
            .retained_metal_device()
            .newCommandQueue()
            .expect("replacement Metal queue");
        factory.set_metal_command_queue(Some(replacement_queue));
        assert!(
            completed_a.load(Ordering::Acquire),
            "set_metal_command_queue must drain prior-queue submissions before switching"
        );

        // 2. A panicking presentation callback on Metal's completion thread
        //    must be contained, invoke `on_async_failure`, and surface via
        //    `wait_for_gpu()` / `has_async_gpu_error()` without hanging.
        let failure_notified = Arc::new(AtomicBool::new(false));
        let failure_notified_cb = Arc::clone(&failure_notified);
        autoreleasepool(|_| {
            let drawable = layer.nextDrawable().expect("drawable for panic test");
            let frame = factory
                .begin_drawable_frame(&drawable, 0xff445566)
                .expect("open drawable frame");
            frame
                .finish_with_readback_and_callbacks(
                    None,
                    Some(Box::new(|| {
                        panic!("simulated presentation callback panic");
                    })),
                    Some(Arc::new(move || {
                        failure_notified_cb.store(true, Ordering::Release);
                    })),
                )
                .expect("async present committed");
        });
        assert!(
            factory.wait_for_gpu().is_err(),
            "panicking completion callback must surface as a wait_for_gpu error"
        );
        assert!(factory.has_async_gpu_error());
        assert!(failure_notified.load(Ordering::Acquire));

        // 3. Reconciling a recorded async presentation failure re-opens render
        //    demand for that revision without clobbering a newer presented one.
        let failed_slot = AtomicU64::new(0);
        crate::ArtboardOccurrence::record_async_present_failure(&failed_slot, 3);
        crate::ArtboardOccurrence::record_async_present_failure(&failed_slot, 2);
        assert_eq!(failed_slot.load(Ordering::Acquire), 3);

        // 4. Verify ORE async error propagation and queue-replacement parity
        //    on `NativeMetalFactory` (replacing or clearing the queue updates
        //    ORE `ContextMetal` as well as `RenderContextMetal`).
        let Ok(ore_factory) = NativeMetalFactory::new(8, 8) else {
            return;
        };
        let mut hook_checked = false;
        let _ = ore_factory.with_ore_context(|ore| {
            assert!(!ore.has_async_gpu_error());
            ore.beginFrame(&nux::render_api::OreFrameDescriptor::new(0, 1));
            assert!(ore.end_frame_with_completion().is_some());
            hook_checked = true;
        });
        assert!(hook_checked);
        let ore_replacement = ore_factory
            .retained_metal_device()
            .newCommandQueue()
            .expect("ORE replacement queue");
        ore_factory.set_metal_command_queue(Some(ore_replacement));
        let _ = ore_factory.with_ore_context(|ore| {
            assert_eq!(ore.in_flight_frames(), 0, "queue switch must drain ORE");
            ore.beginFrame(&nux::render_api::OreFrameDescriptor::new(0, 2));
            assert!(ore.end_frame_with_completion().is_some());
        });
        ore_factory.set_metal_command_queue(None);
        let _ = ore_factory.with_ore_context(|ore| {
            assert_eq!(ore.in_flight_frames(), 0, "clearing queue must drain ORE");
            ore.beginFrame(&nux::render_api::OreFrameDescriptor::new(0, 3));
            assert!(
                ore.end_frame_with_completion().is_none(),
                "clearing queue must also clear ORE command queue"
            );
        });
        assert!(!ore_factory.has_async_gpu_error());
    }

    #[test]
    fn rapid_pipelined_frames_with_push_isolation_and_ore_have_zero_races_and_single_cb() {
        use nux::render_api::{
            BlendMode, Factory, FillRule, ImageSampler, RawPath, RenderCanvas, RenderPaintStyle,
            Renderer,
        };
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
        use objc2_quartz_core::CAMetalLayer;
        use std::sync::{Condvar, Mutex};

        let Ok(mut factory) = NativeMetalFactory::new(32, 32) else {
            return;
        };
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(32.0, 32.0));
        layer.setMaximumDrawableCount(3);

        // 3 offscreen PushIsolation canvases per frame + ORE slice + Screen = 4 Rive flushes/frame.
        let mut canvases: Vec<_> = (0..3)
            .map(|_| factory.make_metal_render_canvas(32, 32).expect("canvas"))
            .collect();
        let mut raw = RawPath::new();
        raw.move_to(0.0, 0.0);
        raw.line_to(32.0, 0.0);
        raw.line_to(32.0, 32.0);
        raw.line_to(0.0, 32.0);
        raw.close();
        let rect = factory.make_render_path(raw, FillRule::NonZero);

        // Mirror `NuxMachineInFlightFrameGate(maxInFlight: 3)`.
        struct Gate {
            in_flight: Mutex<usize>,
            cvar: Condvar,
        }
        let gate = Arc::new(Gate {
            in_flight: Mutex::new(0),
            cvar: Condvar::new(),
        });
        let completed = Arc::new(AtomicUsize::new(0));
        const TOTAL_FRAMES: usize = 20;

        let mut submitted = 0_usize;
        for frame_idx in 0..TOTAL_FRAMES {
            // Acquire 3-deep in-flight slot before taking nextDrawable().
            {
                let mut count = gate.in_flight.lock().expect("gate lock");
                while *count >= 3 {
                    count = gate.cvar.wait(count).expect("gate wait");
                }
                *count += 1;
            }
            let r = ((frame_idx * 11 + 20) & 0xff) as u32;
            let g = ((frame_idx * 7 + 80) & 0xff) as u32;
            let b = ((frame_idx * 5 + 140) & 0xff) as u32;
            let color = 0xff00_0000 | (r << 16) | (g << 8) | b;
            let mut paint = factory.make_render_paint();
            paint.style(RenderPaintStyle::Fill);
            paint.color(color);

            let presented = autoreleasepool(|_| {
                let Some(drawable) = layer.nextDrawable() else {
                    let mut count = gate.in_flight.lock().expect("gate lock");
                    *count -= 1;
                    gate.cvar.notify_all();
                    return false;
                };
                factory.begin_frame_command_batch();
                if factory.begin_batch_ore_frame().expect("ORE frame") {
                    factory.end_batch_ore_frame();
                }
                for canvas in &mut canvases {
                    let mut cf = canvas.begin_frame(0x0000_0000).expect("canvas frame");
                    cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
                    cf.finish().expect("batched canvas finish");
                }
                let mut screen = factory
                    .begin_drawable_frame(&drawable, 0xff00_0000)
                    .expect("screen frame");
                for canvas in &canvases {
                    let img = canvas.render_image();
                    screen.draw_image(
                        Some(img.as_ref()),
                        ImageSampler::LINEAR_CLAMP,
                        BlendMode::SrcOver,
                        1.0,
                    );
                }
                let gate_cb = Arc::clone(&gate);
                let completed_cb = Arc::clone(&completed);
                screen
                    .finish_with_readback_and_completion(
                        None,
                        Some(Box::new(move || {
                            completed_cb.fetch_add(1, Ordering::Release);
                            let mut count = gate_cb.in_flight.lock().expect("gate lock");
                            *count -= 1;
                            gate_cb.cvar.notify_all();
                        })),
                    )
                    .expect("rapid pipelined present");
                assert_eq!(
                    factory.last_frame_command_buffer_count(),
                    1,
                    "frame {frame_idx} must coalesce ORE + 3 PushIsolation canvases + Screen + Present into 1 CB"
                );
                true
            });
            if !presented {
                break;
            }
            submitted += 1;
        }

        factory.wait_for_gpu().expect("drain all 20 rapid frames");
        if submitted > 0 {
            assert_eq!(submitted, TOTAL_FRAMES);
        }
        assert_eq!(completed.load(Ordering::Acquire), submitted);
        assert!(!factory.has_async_gpu_error());

        // Final readback frame verifying exact composited pixel color after 20 rapid pipelined frames.
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            let stride = 256_usize;
            let readback_buf = factory
                .retained_metal_device()
                .newBufferWithLength_options(stride * 32, MTLResourceOptions::StorageModeShared)
                .expect("readback buffer");
            let readback = NativeMetalReadback::new(&drawable.texture(), &readback_buf, stride)
                .expect("valid readback");
            let mut paint = factory.make_render_paint();
            paint.style(RenderPaintStyle::Fill);
            paint.color(0xff30_90e0);
            factory.begin_frame_command_batch();
            if factory.begin_batch_ore_frame().expect("ORE final") {
                factory.end_batch_ore_frame();
            }
            for canvas in &mut canvases {
                let mut cf = canvas.begin_frame(0x0000_0000).expect("canvas final");
                cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
                cf.finish().expect("batched canvas final");
            }
            let mut screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen final");
            let img = canvases[2].render_image();
            screen.draw_image(
                Some(img.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen
                .finish_with_readback(Some(&readback))
                .expect("final readback present");
            assert_eq!(factory.last_frame_command_buffer_count(), 1);
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    readback_buf.contents().as_ptr().cast::<u8>(),
                    stride * 32,
                )
            };
            // BGRA8 for ARGB 0xff30_90e0 -> [0xe0, 0x90, 0x30, 0xff]
            let px = &bytes[16 * stride + 16 * 4..16 * stride + 16 * 4 + 4];
            assert!((px[0] as i32 - 0xe0).abs() <= 2, "B mismatch: {px:?}");
            assert!((px[1] as i32 - 0x90).abs() <= 2, "G mismatch: {px:?}");
            assert!((px[2] as i32 - 0x30).abs() <= 2, "R mismatch: {px:?}");
            assert_eq!(px[3], 0xff, "A mismatch: {px:?}");
        });
    }

    #[test]
    fn multi_slice_ore_pipelined_frames_zero_mid_frame_stalls_and_single_cb() {
        use nux::render_api::{
            BlendMode, Factory, FillRule, ImageSampler, RawPath, RenderCanvas, RenderPaintStyle,
            Renderer,
        };
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::{MTLBuffer, MTLDevice, MTLPixelFormat, MTLResourceOptions};
        use objc2_quartz_core::CAMetalLayer;
        use std::sync::{Condvar, Mutex};

        let Ok(mut factory) = NativeMetalFactory::new(32, 32) else {
            return;
        };
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&factory.retained_metal_device()));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(32.0, 32.0));
        layer.setMaximumDrawableCount(3);

        let mut canvases: Vec<_> = (0..3)
            .map(|_| factory.make_metal_render_canvas(32, 32).expect("canvas"))
            .collect();
        let mut raw = RawPath::new();
        raw.move_to(0.0, 0.0);
        raw.line_to(32.0, 0.0);
        raw.line_to(32.0, 32.0);
        raw.line_to(0.0, 32.0);
        raw.close();
        let rect = factory.make_render_path(raw, FillRule::NonZero);

        // Mirror `NuxMachineInFlightFrameGate(maxInFlight: 3)` with 6 ORE slices
        // interleaved with 3 offscreen canvases every display frame.
        struct Gate {
            in_flight: Mutex<usize>,
            cvar: Condvar,
        }
        let gate = Arc::new(Gate {
            in_flight: Mutex::new(0),
            cvar: Condvar::new(),
        });
        let completed = Arc::new(AtomicUsize::new(0));
        const TOTAL_FRAMES: usize = 12;
        const SLICES_PER_FRAME: usize = 6;

        let initial_serial = factory
            .with_ore_context(|ore| ore.currentSerial())
            .unwrap_or(0);
        let initial_waits = factory
            .with_ore_context(|ore| ore.slot_wait_count())
            .unwrap_or(0);

        let mut submitted = 0_usize;
        for frame_idx in 0..TOTAL_FRAMES {
            {
                let mut count = gate.in_flight.lock().expect("gate lock");
                while *count >= 3 {
                    count = gate.cvar.wait(count).expect("gate wait");
                }
                *count += 1;
            }
            let color = 0xff00_0000
                | (((frame_idx * 17 + 30) & 0xff) as u32) << 16
                | (((frame_idx * 11 + 90) & 0xff) as u32) << 8
                | (((frame_idx * 7 + 150) & 0xff) as u32);
            let mut paint = factory.make_render_paint();
            paint.style(RenderPaintStyle::Fill);
            paint.color(color);

            let presented = autoreleasepool(|_| {
                let Some(drawable) = layer.nextDrawable() else {
                    let mut count = gate.in_flight.lock().expect("gate lock");
                    *count -= 1;
                    gate.cvar.notify_all();
                    return false;
                };
                factory.begin_frame_command_batch();
                for slice_idx in 0..SLICES_PER_FRAME {
                    if slice_idx < canvases.len() {
                        let mut cf = canvases[slice_idx]
                            .begin_frame(0x0000_0000)
                            .expect("canvas frame");
                        cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
                        cf.finish().expect("batched canvas finish");
                    }
                    if factory.begin_batch_ore_frame().expect("ORE slice") {
                        factory.end_batch_ore_frame();
                    }
                }
                let mut screen = factory
                    .begin_drawable_frame(&drawable, 0xff00_0000)
                    .expect("screen frame");
                for canvas in &canvases {
                    let img = canvas.render_image();
                    screen.draw_image(
                        Some(img.as_ref()),
                        ImageSampler::LINEAR_CLAMP,
                        BlendMode::SrcOver,
                        1.0,
                    );
                }
                let gate_cb = Arc::clone(&gate);
                let completed_cb = Arc::clone(&completed);
                screen
                    .finish_with_readback_and_completion(
                        None,
                        Some(Box::new(move || {
                            completed_cb.fetch_add(1, Ordering::Release);
                            let mut count = gate_cb.in_flight.lock().expect("gate lock");
                            *count -= 1;
                            gate_cb.cvar.notify_all();
                        })),
                    )
                    .expect("multi-slice pipelined present");
                assert_eq!(
                    factory.last_frame_command_buffer_count(),
                    1,
                    "frame {frame_idx} with {SLICES_PER_FRAME} ORE slices + 3 canvases must coalesce into 1 CB"
                );
                true
            });
            if !presented {
                break;
            }
            submitted += 1;
        }

        factory.wait_for_gpu().expect("drain all multi-slice frames");
        if submitted > 0 {
            assert_eq!(submitted, TOTAL_FRAMES);
            let (final_serial, final_waits, peak_in_flight) = factory
                .with_ore_context(|ore| {
                    (
                        ore.currentSerial(),
                        ore.slot_wait_count(),
                        ore.peak_in_flight_frames(),
                    )
                })
                .expect("ORE stats");
            assert_eq!(
                final_serial,
                initial_serial + submitted as u64,
                "each 6-slice frame must consume exactly 1 ORE serial (not 6)"
            );
            assert!(
                peak_in_flight <= 3,
                "ORE peak in-flight frames must stay <= 3, got {peak_in_flight}"
            );
            assert_eq!(
                final_waits, initial_waits,
                "3-deep host-gated 6-slice frames must have 0 mid-frame ORE wait_for_slot() stalls"
            );
        }
        assert_eq!(completed.load(Ordering::Acquire), submitted);
        assert!(!factory.has_async_gpu_error());

        // Final readback verifying pixel correctness after 12 multi-slice pipelined frames.
        autoreleasepool(|_| {
            let Some(drawable) = layer.nextDrawable() else {
                return;
            };
            let stride = 256_usize;
            let readback_buf = factory
                .retained_metal_device()
                .newBufferWithLength_options(stride * 32, MTLResourceOptions::StorageModeShared)
                .expect("readback buffer");
            let readback = NativeMetalReadback::new(&drawable.texture(), &readback_buf, stride)
                .expect("readback");
            let mut paint = factory.make_render_paint();
            paint.style(RenderPaintStyle::Fill);
            paint.color(0xff40_a0d0);
            factory.begin_frame_command_batch();
            for slice_idx in 0..SLICES_PER_FRAME {
                if slice_idx < canvases.len() {
                    let mut cf = canvases[slice_idx]
                        .begin_frame(0x0000_0000)
                        .expect("canvas");
                    cf.renderer().draw_path(rect.as_ref(), paint.as_ref());
                    cf.finish().expect("canvas finish");
                }
                if factory.begin_batch_ore_frame().expect("ORE slice") {
                    factory.end_batch_ore_frame();
                }
            }
            let mut screen = factory
                .begin_drawable_frame(&drawable, 0xff00_0000)
                .expect("screen");
            let img = canvases[2].render_image();
            screen.draw_image(
                Some(img.as_ref()),
                ImageSampler::LINEAR_CLAMP,
                BlendMode::SrcOver,
                1.0,
            );
            screen
                .finish_with_readback(Some(&readback))
                .expect("final readback");
            assert_eq!(factory.last_frame_command_buffer_count(), 1);
            let bytes = unsafe {
                std::slice::from_raw_parts(
                    readback_buf.contents().as_ptr().cast::<u8>(),
                    stride * 32,
                )
            };
            // BGRA8 for ARGB 0xff40_a0d0 -> [0xd0, 0xa0, 0x40, 0xff]
            let px = &bytes[16 * stride + 16 * 4..16 * stride + 16 * 4 + 4];
            assert!((px[0] as i32 - 0xd0).abs() <= 2, "B mismatch: {px:?}");
            assert!((px[1] as i32 - 0xa0).abs() <= 2, "G mismatch: {px:?}");
            assert!((px[2] as i32 - 0x40).abs() <= 2, "R mismatch: {px:?}");
            assert_eq!(px[3], 0xff, "A mismatch: {px:?}");
        });
    }

    #[test]
    fn sequential_files_drain_pending_destroys_and_image_cache_on_teardown() {
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::MTLPixelFormat;
        use objc2_quartz_core::CAMetalLayer;

        let mut renderer = ptr::null_mut();
        let mut result = ptr::null_mut();
        let status = unsafe { nux_renderer_new_metal(32, 32, &raw mut renderer, &raw mut result) };
        if !result.is_null() {
            assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        }
        if status != NuxStatus::Ok {
            return;
        }

        let layer = CAMetalLayer::new();
        {
            let device = unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .retained_metal_device();
            layer.setDevice(Some(&device));
        }
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(32.0, 32.0));
        layer.setMaximumDrawableCount(3);

        let png_bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/renderer/image_paint/batdude.png"
        ));
        let mut png_variant = png_bytes.to_vec();
        png_variant.push(0);

        let render_once = |player: *mut NuxPlayer| -> bool {
            autoreleasepool(|_| {
                let Some(drawable) = layer.nextDrawable() else {
                    return false;
                };
                let drawable_ptr = (objc2::rc::Retained::as_ptr(&drawable)
                    as *mut ProtocolObject<dyn CAMetalDrawable>)
                    .cast::<c_void>();
                let operation = NuxMetalRenderOperation {
                    drawable_state: NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                    drawable: drawable_ptr,
                    clear_color: 0xff00_0000,
                    ..NuxMetalRenderOperation::default()
                };
                let mut outcome = NuxRendererOutcome::default();
                let mut render_result = ptr::null_mut();
                let render_status = unsafe {
                    nux_renderer_render_player(
                        renderer,
                        player,
                        &raw const operation,
                        &raw mut outcome,
                        &raw mut render_result,
                    )
                };
                if !render_result.is_null() {
                    assert_eq!(
                        unsafe { nux_capi_result_free(render_result) },
                        NuxStatus::Ok
                    );
                }
                assert_eq!(render_status, NuxStatus::Ok);
                assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
                true
            })
        };

        let census = || {
            unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .replayer
                .borrow()
                .gpu_census()
        };
        let image_cache_len = || {
            unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .session
                .live_image_cache_len()
        };
        let stream_bytes = || {
            unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .session
                .stream_bytes()
        };
        let has_pending_destroys = || {
            let mut session = unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .session
                .clone();
            !session.take_pending_destroys().empty()
        };

        // 1. Sequential open -> image import (including duplicate & invalid error path)
        //    -> render -> close cycles on one shared NuxRenderer must drain to 0.
        for cycle in 0..3 {
            let mut file = ptr::null_mut();
            let mut file_result = ptr::null_mut();
            assert_eq!(
                unsafe {
                    nux_file_new_empty_metal(
                        renderer,
                        32.0,
                        32.0,
                        &raw mut file,
                        &raw mut file_result,
                    )
                },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { nux_capi_result_free(file_result) }, NuxStatus::Ok);

            let img_bytes = if cycle % 2 == 0 {
                png_bytes.as_slice()
            } else {
                png_variant.as_slice()
            };
            let hero_name = crate::NuxStringView {
                data: b"hero".as_ptr().cast(),
                len: 4,
            };
            let dup_name = crate::NuxStringView {
                data: b"hero_dup".as_ptr().cast(),
                len: 8,
            };
            let bad_name = crate::NuxStringView {
                data: b"bad".as_ptr().cast(),
                len: 3,
            };
            assert_eq!(
                unsafe {
                    crate::nux_file_register_image(
                        file,
                        hero_name,
                        img_bytes.as_ptr(),
                        img_bytes.len(),
                        0.0,
                        0.0,
                    )
                },
                NuxStatus::Ok
            );
            assert_eq!(
                unsafe {
                    crate::nux_file_register_image(
                        file,
                        dup_name,
                        img_bytes.as_ptr(),
                        img_bytes.len(),
                        0.0,
                        0.0,
                    )
                },
                NuxStatus::Ok
            );
            assert_eq!(image_cache_len(), 1);

            // Repeated failed image imports must not leak dead cache entries OR
            // retain invalid image payloads in the deferred command/blob stream.
            let invalid = vec![0xABu8; 32 * 1024];
            let stream_before_invalid = stream_bytes();
            for _ in 0..3 {
                assert_eq!(
                    unsafe {
                        crate::nux_file_register_image(
                            file,
                            bad_name,
                            invalid.as_ptr(),
                            invalid.len(),
                            0.0,
                            0.0,
                        )
                    },
                    NuxStatus::ImportError
                );
            }
            assert_eq!(image_cache_len(), 1);
            assert_eq!(
                stream_bytes(),
                stream_before_invalid,
                "failed image imports must not append bytes to the deferred stream"
            );

            let mut artboard = ptr::null_mut();
            assert_eq!(
                unsafe { crate::nux_artboard_instance_new(file, 0, &raw mut artboard) },
                NuxStatus::Ok
            );
            let mut player = ptr::null_mut();
            assert_eq!(
                unsafe { crate::nux_player_new_default(artboard, &raw mut player) },
                NuxStatus::Ok
            );

            let presented = render_once(player);
            if presented {
                assert_eq!(
                    census().images,
                    1,
                    "rendered file must materialize its image in DeferredReplayer"
                );
            }

            assert_eq!(unsafe { crate::nux_player_free(player) }, NuxStatus::Ok);
            assert_eq!(
                unsafe { crate::nux_artboard_instance_free(artboard) },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { crate::nux_file_free(file) }, NuxStatus::Ok);

            assert_eq!(
                census().live_objects(),
                0,
                "cycle {cycle}: teardown must drain all resident objects without a next frame"
            );
            assert_eq!(
                image_cache_len(),
                0,
                "cycle {cycle}: teardown must leave 0 retained image cache entries"
            );
            assert!(
                !has_pending_destroys(),
                "cycle {cycle}: teardown must leave 0 pending destroys"
            );
            if !presented {
                assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
                return;
            }
        }

        // 2. Coexisting files on the shared renderer: freeing File A must drain
        //    File A's image immediately while keeping File B's live image intact.
        let mut file_a = ptr::null_mut();
        let mut file_b = ptr::null_mut();
        let mut res_a = ptr::null_mut();
        let mut res_b = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty_metal(renderer, 32.0, 32.0, &raw mut file_a, &raw mut res_a) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_capi_result_free(res_a) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { nux_file_new_empty_metal(renderer, 32.0, 32.0, &raw mut file_b, &raw mut res_b) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_capi_result_free(res_b) }, NuxStatus::Ok);

        let name_a = crate::NuxStringView {
            data: b"img_a".as_ptr().cast(),
            len: 5,
        };
        let name_b = crate::NuxStringView {
            data: b"img_b".as_ptr().cast(),
            len: 5,
        };
        assert_eq!(
            unsafe {
                crate::nux_file_register_image(
                    file_a,
                    name_a,
                    png_bytes.as_ptr(),
                    png_bytes.len(),
                    0.0,
                    0.0,
                )
            },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe {
                crate::nux_file_register_image(
                    file_b,
                    name_b,
                    png_variant.as_ptr(),
                    png_variant.len(),
                    0.0,
                    0.0,
                )
            },
            NuxStatus::Ok
        );
        let mut ab_a = ptr::null_mut();
        let mut pl_a = ptr::null_mut();
        assert_eq!(
            unsafe { crate::nux_artboard_instance_new(file_a, 0, &raw mut ab_a) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { crate::nux_player_new_default(ab_a, &raw mut pl_a) },
            NuxStatus::Ok
        );
        let presented_pair = render_once(pl_a);
        if presented_pair {
            assert_eq!(census().images, 2);
        }
        assert_eq!(image_cache_len(), 2);

        assert_eq!(unsafe { crate::nux_player_free(pl_a) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { crate::nux_artboard_instance_free(ab_a) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { crate::nux_file_free(file_a) }, NuxStatus::Ok);

        if presented_pair {
            assert_eq!(
                census().images,
                1,
                "closing file A must destroy file A's image while preserving file B's live image"
            );
        }
        assert_eq!(image_cache_len(), 1);

        assert_eq!(unsafe { crate::nux_file_free(file_b) }, NuxStatus::Ok);
        assert_eq!(census().live_objects(), 0);
        assert_eq!(image_cache_len(), 0);

        // 3. Detach cleanly drains and waits without error.
        let mut detach_outcome = NuxRendererOutcome::default();
        let mut detach_result = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_renderer_detach(renderer, &raw mut detach_outcome, &raw mut detach_result)
            },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { nux_capi_result_free(detach_result) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    }

    #[test]
    fn teardown_drain_preserves_unreplayed_ore_pipeline_shader_dependency() {
        use nux_ore_metal::context::ContextApi;
        use nux_ore_metal::types::{PipelineDesc, ShaderModuleDesc};
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::MTLPixelFormat;
        use objc2_quartz_core::CAMetalLayer;

        let mut renderer = ptr::null_mut();
        let mut result = ptr::null_mut();
        let status = unsafe { nux_renderer_new_metal(32, 32, &raw mut renderer, &raw mut result) };
        if !result.is_null() {
            assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        }
        if status != NuxStatus::Ok {
            return;
        }

        let layer = CAMetalLayer::new();
        {
            let device = unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .retained_metal_device();
            layer.setDevice(Some(&device));
        }
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(false);
        layer.setDrawableSize(CGSize::new(32.0, 32.0));
        layer.setMaximumDrawableCount(3);

        let mut file_a = ptr::null_mut();
        let mut file_b = ptr::null_mut();
        let mut res_a = ptr::null_mut();
        let mut res_b = ptr::null_mut();
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(renderer, 32.0, 32.0, &raw mut file_a, &raw mut res_a)
            },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_capi_result_free(res_a) }, NuxStatus::Ok);
        assert_eq!(
            unsafe {
                nux_file_new_empty_metal(renderer, 32.0, 32.0, &raw mut file_b, &raw mut res_b)
            },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_capi_result_free(res_b) }, NuxStatus::Ok);

        let mut ab_b = ptr::null_mut();
        let mut pl_b = ptr::null_mut();
        assert_eq!(
            unsafe { crate::nux_artboard_instance_new(file_b, 0, &raw mut ab_b) },
            NuxStatus::Ok
        );
        assert_eq!(
            unsafe { crate::nux_player_new_default(ab_b, &raw mut pl_b) },
            NuxStatus::Ok
        );

        let render_once = |player: *mut NuxPlayer| -> bool {
            autoreleasepool(|_| {
                let Some(drawable) = layer.nextDrawable() else {
                    return false;
                };
                let drawable_ptr = (objc2::rc::Retained::as_ptr(&drawable)
                    as *mut ProtocolObject<dyn CAMetalDrawable>)
                    .cast::<c_void>();
                let operation = NuxMetalRenderOperation {
                    drawable_state: NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                    drawable: drawable_ptr,
                    clear_color: 0xff00_0000,
                    ..NuxMetalRenderOperation::default()
                };
                let mut outcome = NuxRendererOutcome::default();
                let mut render_result = ptr::null_mut();
                let render_status = unsafe {
                    nux_renderer_render_player(
                        renderer,
                        player,
                        &raw const operation,
                        &raw mut outcome,
                        &raw mut render_result,
                    )
                };
                if !render_result.is_null() {
                    assert_eq!(
                        unsafe { nux_capi_result_free(render_result) },
                        NuxStatus::Ok
                    );
                }
                assert_eq!(render_status, NuxStatus::Ok);
                true
            })
        };

        // 1. Materialize a real Metal ORE ShaderModule in Frame 1.
        let msl = br#"
#include <metal_stdlib>
using namespace metal;
vertex float4 vs_main(uint vertex_id [[vertex_id]]) {
    return float4(vertex_id == 0 ? -1.0 : 1.0, -1.0, 0.0, 1.0);
}
fragment float4 fs_main() { return float4(1.0); }
"#;
        let empty_binding_map = [3, 2, 14, 0, 0, 0, 0, 0, 9, 0, 0, 0];
        let shader_module = {
            let state = unsafe { &*renderer }.state.borrow();
            let factory = state.factory.borrow();
            let mut ore = factory.session.ore_context.borrow_mut();
            ore.makeShaderModule(&ShaderModuleDesc {
                code: Some(msl),
                codeSize: msl.len() as u32,
                bindingMapBytes: Some(&empty_binding_map),
                bindingMapSize: empty_binding_map.len() as u32,
                ..ShaderModuleDesc::default()
            })
            .expect("record deferred shader module")
        };
        if !render_once(pl_b) {
            drop(shader_module);
            assert_eq!(unsafe { crate::nux_player_free(pl_b) }, NuxStatus::Ok);
            assert_eq!(
                unsafe { crate::nux_artboard_instance_free(ab_b) },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { crate::nux_file_free(file_a) }, NuxStatus::Ok);
            assert_eq!(unsafe { crate::nux_file_free(file_b) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
            return;
        }
        assert_eq!(
            unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .replayer
                .borrow()
                .gpu_census()
                .ore_other,
            1
        );

        // 2. Record `makePipeline` referencing the resident ShaderModule, then
        //    release `shader_module` BEFORE Frame 2 replays.
        let pipeline = {
            let state = unsafe { &*renderer }.state.borrow();
            let factory = state.factory.borrow();
            let mut ore = factory.session.ore_context.borrow_mut();
            ore.makePipeline(
                &PipelineDesc {
                    vertexModule: Some(&shader_module),
                    fragmentModule: Some(&shader_module),
                    ..PipelineDesc::default()
                },
                None,
            )
            .expect("record deferred pipeline")
        };
        drop(shader_module);

        // 3. Free an unrelated file (`file_a`) while `makePipeline` is still
        //    unreplayed. Teardown drain must NOT destroy `shader_module` ahead
        //    of `makePipeline`.
        assert_eq!(unsafe { crate::nux_file_free(file_a) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .replayer
                .borrow()
                .gpu_census()
                .ore_other,
            1,
            "resident shader module must stay alive while unreplayed makePipeline references it"
        );

        // 4. Frame 2 must materialize the pipeline cleanly with zero
        //    `skipUnresolvedMake` failures, and then tearing down `pipeline`
        //    and `file_b` must drain every ORE object back to 0.
        if render_once(pl_b) {
            let state = unsafe { &*renderer }.state.borrow();
            let factory = state.factory.borrow();
            let replayer = factory.replayer.borrow();
            assert!(
                replayer.ore.failureNotes.is_empty(),
                "unreplayed makePipeline failed during Frame 2: {:?}",
                replayer.ore.failureNotes
            );
            assert!(
                replayer.gpu_census().ore_other >= 1,
                "pipeline must materialize cleanly on Frame 2"
            );
        }

        drop(pipeline);
        assert_eq!(unsafe { crate::nux_player_free(pl_b) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { crate::nux_artboard_instance_free(ab_b) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { crate::nux_file_free(file_b) }, NuxStatus::Ok);
        assert_eq!(
            unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .replayer
                .borrow()
                .gpu_census()
                .live_objects(),
            0
        );
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    }

    #[test]
    fn unrendered_files_with_registered_images_discard_abandoned_recordings_on_teardown() {
        let mut renderer = ptr::null_mut();
        let mut result = ptr::null_mut();
        let status = unsafe { nux_renderer_new_metal(16, 16, &raw mut renderer, &raw mut result) };
        if !result.is_null() {
            assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        }
        if status != NuxStatus::Ok {
            return;
        }

        let png_bytes = include_bytes!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/../../fixtures/renderer/image_paint/batdude.png"
        ));
        let image_name = crate::NuxStringView {
            data: b"abandoned.png".as_ptr().cast(),
            len: 13,
        };

        for cycle in 0..3 {
            let mut file = ptr::null_mut();
            let mut file_result = ptr::null_mut();
            assert_eq!(
                unsafe {
                    nux_file_new_empty_metal(
                        renderer,
                        16.0,
                        16.0,
                        &raw mut file,
                        &raw mut file_result,
                    )
                },
                NuxStatus::Ok
            );
            assert_eq!(unsafe { nux_capi_result_free(file_result) }, NuxStatus::Ok);

            assert_eq!(
                unsafe {
                    crate::nux_file_register_image(
                        file,
                        image_name,
                        png_bytes.as_ptr(),
                        png_bytes.len(),
                        0.0,
                        0.0,
                    )
                },
                NuxStatus::Ok
            );

            // Image decode recorded into the session before any render frame.
            let stream_before = unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .session
                .stream_bytes();
            assert!(
                stream_before >= png_bytes.len() as u64,
                "cycle {cycle}: registered image must record its blob before close"
            );

            // Close without ever rendering a frame.
            assert_eq!(unsafe { crate::nux_file_free(file) }, NuxStatus::Ok);

            let (stream_after, cache_len, live_objects, pending_empty) = {
                let state = unsafe { &*renderer }.state.borrow();
                let factory = state.factory.borrow();
                let stream_after = factory.session.stream_bytes();
                let cache_len = factory.session.live_image_cache_len();
                let live_objects = factory.replayer.borrow().gpu_census().live_objects();
                let mut session = factory.session.clone();
                let pending_empty = session.take_pending_destroys().empty();
                (stream_after, cache_len, live_objects, pending_empty)
            };
            assert_eq!(
                stream_after, 0,
                "cycle {cycle}: closing last unrendered file must discard abandoned image blobs"
            );
            assert_eq!(
                cache_len, 0,
                "cycle {cycle}: closing last unrendered file must prune dead image cache entries"
            );
            assert_eq!(
                live_objects, 0,
                "cycle {cycle}: closing last unrendered file must leave 0 resident GPU objects"
            );
            assert!(
                pending_empty,
                "cycle {cycle}: closing last unrendered file must leave 0 pending destroys"
            );
        }

        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    }

    #[cfg(feature = "apple-authored-msl")]
    #[test]
    fn live_metal_pooled_filter_shader_and_pulsing_opacity_incur_zero_warm_gpu_allocs_and_clean_teardown()
    {
        use nux::engine::{NxcbBuilder, ObjectRef};
        use nux_ore_metal::context::ContextApi;
        use nux_ore_metal::ore_cmd::ore_make_replay::OreKind;
        use objc2::rc::autoreleasepool;
        use objc2_core_foundation::CGSize;
        use objc2_metal::MTLPixelFormat;
        use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};
        use primer_folder::{ShaderGeometryKind, ShaderHookKind, compile_hook_shader_asset};
        use std::collections::BTreeSet;

        const W: u32 = 256;
        const H: u32 = 256;
        const LAYOUT_COMPONENT: u16 = 409;
        const LAYOUT_CSS_STYLE: u16 = 61000;
        const DISPLAY: u16 = 61000;
        const POSITION: u16 = 61002;
        const WIDTH_KIND: u16 = 61021;
        const HEIGHT_KIND: u16 = 61024;
        const INSET_TOP_KIND: u16 = 61051;
        const INSET_LEFT_KIND: u16 = 61060;
        const PROP_OPACITY: u16 = 18;
        const FILL: u16 = 20;
        const SOLID_COLOR: u16 = 18;
        const SOLID_COLOR_VALUE: u16 = 37;
        const TYPE_BOX_FILTER: u16 = 61006;
        const PROP_FILTER_BLUR: u16 = 61120;
        const PROP_FILTER_DROP_SHADOW_OFFSET_Y: u16 = 61129;
        const PROP_FILTER_DROP_SHADOW_BLUR: u16 = 61130;
        const PROP_FILTER_DROP_SHADOW_COLOR: u16 = 61131;
        const TYPE_SHADER_EFFECT: u16 = 63001;
        const PROP_SHADER_EFFECT_ASSET_ID: u16 = 63010;

        const INVERT_WGSL: &str = r#"
@fragment
fn fs_main(in: NuxVert) -> @location(0) vec4<f32> {
    let c = textureSample(nux_layer, nux_sampler, in.uv);
    return vec4<f32>((1.0 - c.rgb) * c.a, c.a);
}
"#;
        let invert_rstb = compile_hook_shader_asset(
            INVERT_WGSL,
            ShaderHookKind::LayerEffect,
            ShaderGeometryKind::Quad,
        )
        .expect("compile invert.wgsl");

        let mut renderer = ptr::null_mut();
        let mut result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_new_metal(W, H, &raw mut renderer, &raw mut result) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);

        let mut device_ptr = ptr::null_mut();
        result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_renderer_copy_metal_device(renderer, &raw mut device_ptr, &raw mut result) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        let device: Retained<ProtocolObject<dyn MTLDevice>> =
            unsafe { Retained::from_raw(device_ptr.cast()).expect("MTLDevice") };
        let layer = CAMetalLayer::new();
        layer.setDevice(Some(&device));
        layer.setPixelFormat(MTLPixelFormat::BGRA8Unorm);
        layer.setFramebufferOnly(true);
        layer.setDrawableSize(CGSize::new(W.into(), H.into()));
        layer.setMaximumDrawableCount(3);
        layer.setAllowsNextDrawableTimeout(true);

        let apply_batch = |player: *mut NuxPlayer, bytes: Vec<u8>| {
            struct ApplyOnce {
                bytes: Vec<u8>,
                applied: bool,
            }
            unsafe extern "C" fn drive(
                ctx: *mut c_void,
                round: *const crate::NuxPlayerDriverRound,
                writer: *mut crate::NuxSceneWriter,
            ) -> NuxStatus {
                let st = unsafe { &mut *ctx.cast::<ApplyOnce>() };
                if unsafe { (*round).index } != 0 || st.applied {
                    return NuxStatus::Ok;
                }
                st.applied = true;
                let mut root: crate::NuxSceneObject = unsafe { std::mem::zeroed() };
                root.struct_size = std::mem::size_of::<crate::NuxSceneObject>() as u32;
                root.object_kind = crate::NUX_SCENE_COMMAND_OBJECT_LOADED;
                root.local_id = 0;
                let mut outcome: crate::NuxSceneCommandOutcome = unsafe { std::mem::zeroed() };
                outcome.struct_size = std::mem::size_of::<crate::NuxSceneCommandOutcome>() as u32;
                let s = unsafe {
                    crate::nux_scene_writer_apply_commands(
                        writer,
                        &root,
                        st.bytes.as_ptr(),
                        st.bytes.len(),
                        &mut outcome,
                    )
                };
                assert_eq!(s, NuxStatus::Ok);
                assert_eq!(outcome.refusal, crate::NUX_SCENE_COMMAND_REFUSAL_NONE);
                NuxStatus::Ok
            }
            let mut st = ApplyOnce {
                bytes,
                applied: false,
            };
            let driver = crate::NuxPlayerDriver {
                struct_size: std::mem::size_of::<crate::NuxPlayerDriver>() as u32,
                context: ptr::from_mut(&mut st).cast(),
                drive: Some(drive),
                release: None,
            };
            assert_eq!(unsafe { crate::nux_player_driver_set(player, &driver) }, NuxStatus::Ok);
            let step = crate::NuxPlayerStep {
                elapsed_seconds: 1.0 / 60.0,
                ..crate::NuxPlayerStep::default()
            };
            let mut step_res = ptr::null_mut();
            assert_eq!(unsafe { crate::nux_player_step(player, &step, &raw mut step_res) }, NuxStatus::Ok);
            assert_eq!(unsafe { crate::nux_player_step_result_free(step_res) }, NuxStatus::Ok);
            assert_eq!(unsafe { crate::nux_player_driver_clear(player) }, NuxStatus::Ok);
            assert!(st.applied);
        };

        let render_once = |player: *mut NuxPlayer| -> bool {
            autoreleasepool(|_| {
                let Some(drawable) = layer.nextDrawable() else {
                    return false;
                };
                let drawable_ptr = (Retained::as_ptr(&drawable)
                    as *mut ProtocolObject<dyn CAMetalDrawable>)
                    .cast::<c_void>();
                let op = NuxMetalRenderOperation {
                    drawable_state: NUX_METAL_DRAWABLE_STATE_AVAILABLE,
                    drawable: drawable_ptr,
                    clear_color: 0xff10_141c,
                    ..NuxMetalRenderOperation::default()
                };
                let mut outcome = NuxRendererOutcome::default();
                let mut render_result = ptr::null_mut();
                let st = unsafe {
                    nux_renderer_render_player(
                        renderer,
                        player,
                        &raw const op,
                        &raw mut outcome,
                        &raw mut render_result,
                    )
                };
                if !render_result.is_null() {
                    assert_eq!(unsafe { nux_capi_result_free(render_result) }, NuxStatus::Ok);
                }
                assert_eq!(st, NuxStatus::Ok);
                assert_eq!(outcome.disposition, NUX_RENDERER_DISPOSITION_PRESENTED);
                true
            })
        };

        // Snapshot all live ORE (slot, generation, kind_discriminant) in `DeferredReplayer::ore`.
        // Any newly allocated ORE texture, view wrap, or BindGroup creates a brand-new
        // `(slot, generation)` entry not present in the warm baseline snapshot.
        let ore_resource_snapshot = || -> BTreeSet<(usize, u32, u8)> {
            let state = unsafe { &*renderer }.state.borrow();
            let factory = state.factory.borrow();
            let replayer = factory.replayer.borrow();
            replayer
                .ore
                .objects
                .iter()
                .enumerate()
                .filter_map(|(idx, obj)| {
                    obj.as_ref()?;
                    let kind_tag = match replayer.ore.kinds[idx] {
                        OreKind::texture => 1u8,
                        OreKind::textureView => 2u8,
                        OreKind::bindGroup => 3u8,
                        OreKind::buffer => 4u8,
                        _ => 9u8,
                    };
                    Some((idx, replayer.ore.generations[idx], kind_tag))
                })
                .collect()
        };
        let census = || {
            unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .replayer
                .borrow()
                .gpu_census()
        };
        let has_pending_destroys = || {
            let mut session = unsafe { &*renderer }
                .state
                .borrow()
                .factory
                .borrow()
                .session
                .clone();
            !session.take_pending_destroys().empty()
        };

        let mut file = ptr::null_mut();
        result = ptr::null_mut();
        assert_eq!(
            unsafe { nux_file_new_empty_metal(renderer, W as f32, H as f32, &raw mut file, &raw mut result) },
            NuxStatus::Ok
        );
        assert_eq!(unsafe { nux_capi_result_free(result) }, NuxStatus::Ok);
        let shader_name = "shaders/invert.wgsl";
        assert_eq!(
            unsafe {
                crate::nux_file_register_shader_with_trusted_native_shaders(
                    file,
                    crate::NuxStringView {
                        data: shader_name.as_ptr().cast(),
                        len: shader_name.len(),
                    },
                    invert_rstb.as_ptr(),
                    invert_rstb.len(),
                )
            },
            NuxStatus::Ok
        );
        let mut artboard = ptr::null_mut();
        let mut player = ptr::null_mut();
        assert_eq!(unsafe { crate::nux_artboard_instance_new(file, 0, &raw mut artboard) }, NuxStatus::Ok);
        assert_eq!(unsafe { crate::nux_player_new_static(artboard, &raw mut player) }, NuxStatus::Ok);

        // Build scene with:
        // - 4 blurred + drop-shadowed cards (sharing 1 FilterScratchPool + pooled outputs)
        // - 1 ShaderEffect (`invert.wgsl`) card (transient pooled output)
        // - 2 conditional branches (id=200 awake, id=220 asleep) with identical 64x64 blur
        // - 1 pulsing opacity isolation card (id=300, two overlapping fills)
        let mut b = NxcbBuilder::new();
        b.create(1, LAYOUT_COMPONENT, Some(ObjectRef::Loaded(0)), None)
            .create(2, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(1)), None)
            .set_unsigned(ObjectRef::Id(2), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(2), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(2), WIDTH_KIND + 1, W as f32)
            .set_unsigned(ObjectRef::Id(2), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(2), HEIGHT_KIND + 1, H as f32);
        for i in 0..4u64 {
            let base = 10 + i * 10;
            let x = 8.0 + (i % 2) as f32 * 64.0;
            let y = 8.0 + (i / 2) as f32 * 64.0;
            b.create(base, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
                .create(base + 1, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(base)), None)
                .set_unsigned(ObjectRef::Id(base + 1), DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(base + 1), POSITION, 2)
                .set_unsigned(ObjectRef::Id(base + 1), INSET_LEFT_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), INSET_LEFT_KIND + 1, x)
                .set_unsigned(ObjectRef::Id(base + 1), INSET_TOP_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), INSET_TOP_KIND + 1, y)
                .set_unsigned(ObjectRef::Id(base + 1), WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), WIDTH_KIND + 1, 48.0)
                .set_unsigned(ObjectRef::Id(base + 1), HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), HEIGHT_KIND + 1, 48.0)
                .create(base + 2, FILL, Some(ObjectRef::Id(base)), None)
                .create(base + 3, SOLID_COLOR, Some(ObjectRef::Id(base + 2)), None)
                .set_color(ObjectRef::Id(base + 3), SOLID_COLOR_VALUE, 0xFF30_90F0)
                .create(base + 4, TYPE_BOX_FILTER, Some(ObjectRef::Id(base)), None)
                .set_number(ObjectRef::Id(base + 4), PROP_FILTER_BLUR, 4.0)
                .set_number(ObjectRef::Id(base + 4), PROP_FILTER_DROP_SHADOW_OFFSET_Y, 3.0)
                .set_number(ObjectRef::Id(base + 4), PROP_FILTER_DROP_SHADOW_BLUR, 5.0)
                .set_color(ObjectRef::Id(base + 4), PROP_FILTER_DROP_SHADOW_COLOR, 0x9000_0000)
                // Painted child keeps each card a multi-element transient filtered subtree.
                .create(base + 5, LAYOUT_COMPONENT, Some(ObjectRef::Id(base)), None)
                .create(base + 6, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(base + 5)), None)
                .set_unsigned(ObjectRef::Id(base + 6), DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(base + 6), WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(base + 6), WIDTH_KIND + 1, 16.0)
                .set_unsigned(ObjectRef::Id(base + 6), HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(base + 6), HEIGHT_KIND + 1, 16.0)
                .create(base + 7, FILL, Some(ObjectRef::Id(base + 5)), None)
                .create(base + 8, SOLID_COLOR, Some(ObjectRef::Id(base + 7)), None)
                .set_color(ObjectRef::Id(base + 8), SOLID_COLOR_VALUE, 0xFF60_B0FF);
        }
        // ShaderEffect card
        b.create(100, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .create(101, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(100)), None)
            .set_unsigned(ObjectRef::Id(101), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(101), POSITION, 2)
            .set_unsigned(ObjectRef::Id(101), INSET_LEFT_KIND, 1)
            .set_number(ObjectRef::Id(101), INSET_LEFT_KIND + 1, 144.0)
            .set_unsigned(ObjectRef::Id(101), INSET_TOP_KIND, 1)
            .set_number(ObjectRef::Id(101), INSET_TOP_KIND + 1, 8.0)
            .set_unsigned(ObjectRef::Id(101), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(101), WIDTH_KIND + 1, 64.0)
            .set_unsigned(ObjectRef::Id(101), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(101), HEIGHT_KIND + 1, 64.0)
            .create(102, FILL, Some(ObjectRef::Id(100)), None)
            .create(103, SOLID_COLOR, Some(ObjectRef::Id(102)), None)
            .set_color(ObjectRef::Id(103), SOLID_COLOR_VALUE, 0xFFE0_4080)
            .create(104, TYPE_SHADER_EFFECT, Some(ObjectRef::Id(100)), None)
            .set_asset(ObjectRef::Id(104), PROP_SHADER_EFFECT_ASSET_ID, shader_name);
        // Conditional branches A (200) and B (220)
        for (base, color) in [(200u64, 0xFF40_E080u32), (220u64, 0xFFE0_B030u32)] {
            b.create(base, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
                .create(base + 1, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(base)), None)
                .set_unsigned(ObjectRef::Id(base + 1), DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(base + 1), POSITION, 2)
                .set_unsigned(ObjectRef::Id(base + 1), INSET_LEFT_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), INSET_LEFT_KIND + 1, 144.0)
                .set_unsigned(ObjectRef::Id(base + 1), INSET_TOP_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), INSET_TOP_KIND + 1, 88.0)
                .set_unsigned(ObjectRef::Id(base + 1), WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), WIDTH_KIND + 1, 56.0)
                .set_unsigned(ObjectRef::Id(base + 1), HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(base + 1), HEIGHT_KIND + 1, 56.0)
                .create(base + 2, FILL, Some(ObjectRef::Id(base)), None)
                .create(base + 3, SOLID_COLOR, Some(ObjectRef::Id(base + 2)), None)
                .set_color(ObjectRef::Id(base + 3), SOLID_COLOR_VALUE, color)
                .create(base + 4, TYPE_BOX_FILTER, Some(ObjectRef::Id(base)), None)
                .set_number(ObjectRef::Id(base + 4), PROP_FILTER_BLUR, 3.0)
                .create(base + 5, LAYOUT_COMPONENT, Some(ObjectRef::Id(base)), None)
                .create(base + 6, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(base + 5)), None)
                .set_unsigned(ObjectRef::Id(base + 6), DISPLAY, 1)
                .set_unsigned(ObjectRef::Id(base + 6), WIDTH_KIND, 1)
                .set_number(ObjectRef::Id(base + 6), WIDTH_KIND + 1, 16.0)
                .set_unsigned(ObjectRef::Id(base + 6), HEIGHT_KIND, 1)
                .set_number(ObjectRef::Id(base + 6), HEIGHT_KIND + 1, 16.0)
                .create(base + 7, FILL, Some(ObjectRef::Id(base + 5)), None)
                .create(base + 8, SOLID_COLOR, Some(ObjectRef::Id(base + 7)), None)
                .set_color(ObjectRef::Id(base + 8), SOLID_COLOR_VALUE, 0xFFFF_FFFF);
        }
        b.sleep(true, &[ObjectRef::Id(220)]);
        // Pulsing opacity isolation card (two fills -> forces PushIsolation when opacity < 1)
        b.create(300, LAYOUT_COMPONENT, Some(ObjectRef::Id(1)), None)
            .set_number(ObjectRef::Id(300), PROP_OPACITY, 0.5)
            .create(301, LAYOUT_CSS_STYLE, Some(ObjectRef::Id(300)), None)
            .set_unsigned(ObjectRef::Id(301), DISPLAY, 1)
            .set_unsigned(ObjectRef::Id(301), POSITION, 2)
            .set_unsigned(ObjectRef::Id(301), INSET_LEFT_KIND, 1)
            .set_number(ObjectRef::Id(301), INSET_LEFT_KIND + 1, 16.0)
            .set_unsigned(ObjectRef::Id(301), INSET_TOP_KIND, 1)
            .set_number(ObjectRef::Id(301), INSET_TOP_KIND + 1, 156.0)
            .set_unsigned(ObjectRef::Id(301), WIDTH_KIND, 1)
            .set_number(ObjectRef::Id(301), WIDTH_KIND + 1, 80.0)
            .set_unsigned(ObjectRef::Id(301), HEIGHT_KIND, 1)
            .set_number(ObjectRef::Id(301), HEIGHT_KIND + 1, 64.0)
            .create(302, FILL, Some(ObjectRef::Id(300)), None)
            .create(303, SOLID_COLOR, Some(ObjectRef::Id(302)), None)
            .set_color(ObjectRef::Id(303), SOLID_COLOR_VALUE, 0xFFFF_4040)
            .create(304, FILL, Some(ObjectRef::Id(300)), None)
            .create(305, SOLID_COLOR, Some(ObjectRef::Id(304)), None)
            .set_color(ObjectRef::Id(305), SOLID_COLOR_VALUE, 0xFF40_40FF);
        apply_batch(player, b.finish());

        // Warmup Frame 0 (branch A) and Frame 1 (branch B) so both conditional surfaces warm BGs.
        if !render_once(player) {
            assert_eq!(unsafe { crate::nux_player_free(player) }, NuxStatus::Ok);
            assert_eq!(unsafe { crate::nux_artboard_instance_free(artboard) }, NuxStatus::Ok);
            assert_eq!(unsafe { crate::nux_file_free(file) }, NuxStatus::Ok);
            assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
            return;
        }
        let mut sw_ab = NxcbBuilder::new();
        sw_ab
            .sleep(true, &[ObjectRef::Id(200)])
            .sleep(false, &[ObjectRef::Id(220)]);
        apply_batch(player, sw_ab.finish());
        assert!(render_once(player));
        let mut sw_ba = NxcbBuilder::new();
        sw_ba
            .sleep(true, &[ObjectRef::Id(220)])
            .sleep(false, &[ObjectRef::Id(200)]);
        apply_batch(player, sw_ba.finish());
        assert!(render_once(player));

        // Capture warm GPU baseline on live Apple Metal!
        let warm_ore_before = ore_resource_snapshot();
        let warm_census_before = census();
        let (
            warm_capture_pool_count,
            warm_capture_pool_bytes,
            warm_output_pool_count,
            warm_output_pool_bytes,
            warm_filter_bytes,
        ) = {
            let p = unsafe { &*player };
            let eng = p.artboard.engine.as_ref().expect("engine").borrow();
            (
                eng.player.scene.draw_order.target_pool().retained_count(),
                eng.player.scene.draw_order.target_pool().total_bytes(),
                eng.player.scene.draw_order.output_pool().retained_count(),
                eng.player.scene.draw_order.output_pool().total_bytes(),
                eng.player.scene.filters.total_retained_gpu_bytes(),
            )
        };
        assert!(
            warm_capture_pool_count >= 4,
            "filters, shader effect, and opacity must use target_pool; got {warm_capture_pool_count}"
        );
        assert!(
            warm_output_pool_count >= 3,
            "transient filter and shader effect outputs must use output_pool; got {warm_output_pool_count}"
        );

        // 1. Run 8 warm frames alternating conditional branches A <-> B:
        //    MUST incur 0 new ORE textures, 0 new ORE BindGroups, 0 new ORE texture views,
        //    and 0 new pooled RenderCanvases!
        for frame in 0..8usize {
            let mut toggle = NxcbBuilder::new();
            if frame % 2 == 0 {
                toggle
                    .sleep(true, &[ObjectRef::Id(200)])
                    .sleep(false, &[ObjectRef::Id(220)]);
            } else {
                toggle
                    .sleep(true, &[ObjectRef::Id(220)])
                    .sleep(false, &[ObjectRef::Id(200)]);
            }
            apply_batch(player, toggle.finish());
            assert!(render_once(player));
        }
        let warm_ore_after = ore_resource_snapshot();
        let new_ore_entries: Vec<_> = warm_ore_after.difference(&warm_ore_before).collect();
        assert!(
            new_ore_entries.is_empty(),
            "warm filter/shader/conditional-branch frames must allocate 0 new ORE textures/views/BindGroups on Metal; new={new_ore_entries:?}"
        );
        assert_eq!(
            census().ore_texture_bytes,
            warm_census_before.ore_texture_bytes,
            "warm ORE texture VRAM must remain strictly flat"
        );
        {
            let p = unsafe { &*player };
            let eng = p.artboard.engine.as_ref().expect("engine").borrow();
            assert_eq!(
                eng.player.scene.draw_order.target_pool().retained_count(),
                warm_capture_pool_count
            );
            assert_eq!(
                eng.player.scene.draw_order.target_pool().total_bytes(),
                warm_capture_pool_bytes
            );
            assert_eq!(
                eng.player.scene.draw_order.output_pool().retained_count(),
                warm_output_pool_count
            );
            assert_eq!(
                eng.player.scene.draw_order.output_pool().total_bytes(),
                warm_output_pool_bytes
            );
            assert_eq!(
                eng.player.scene.filters.total_retained_gpu_bytes(),
                warm_filter_bytes
            );
        }

        // 2. Pulsing opacity isolation pauses at opacity=1.0 for 75 REAL Metal frames
        //    (> old IDLE_EVICT_FRAMES=60), then resumes opacity=0.5 -> MUST reuse its
        //    warm pooled canvas with 0 ORE/canvas reallocs!
        let mut pause_op = NxcbBuilder::new();
        pause_op.set_number(ObjectRef::Id(300), PROP_OPACITY, 1.0);
        apply_batch(player, pause_op.finish());
        for _ in 0..75 {
            assert!(render_once(player));
        }
        let mut resume_op = NxcbBuilder::new();
        resume_op.set_number(ObjectRef::Id(300), PROP_OPACITY, 0.5);
        apply_batch(player, resume_op.finish());
        assert!(render_once(player));
        let post_pulse_ore = ore_resource_snapshot();
        let new_post_pulse: Vec<_> = post_pulse_ore.difference(&warm_ore_before).collect();
        assert!(
            new_post_pulse.is_empty(),
            "resuming after 75 idle frames (>60) must incur 0 ORE reallocs; new={new_post_pulse:?}"
        );
        {
            let p = unsafe { &*player };
            let eng = p.artboard.engine.as_ref().expect("engine").borrow();
            assert_eq!(
                eng.player.scene.draw_order.target_pool().retained_count(),
                warm_capture_pool_count,
                "pulsing isolation target must stay warm across 75 idle frames without eviction/reallocation"
            );
            assert_eq!(
                eng.player.scene.draw_order.target_pool().total_bytes(),
                warm_capture_pool_bytes,
                "pulsing isolation pool bytes must stay strictly constant"
            );
            assert_eq!(
                eng.player.scene.draw_order.output_pool().retained_count(),
                warm_output_pool_count,
                "output pool count must stay strictly constant across 75 idle frames"
            );
            assert_eq!(
                eng.player.scene.draw_order.output_pool().total_bytes(),
                warm_output_pool_bytes,
                "output pool bytes must stay strictly constant across 75 idle frames"
            );
        }

        // 3. Production teardown drains 100% of per-scene canvases, filter scratch,
        //    UBOs, and BindGroups immediately, leaving only OreContext-shared pipelines;
        //    calling `clearSharedCaches()` drains the remaining shared cache to 0 (#1968).
        assert_eq!(unsafe { crate::nux_player_free(player) }, NuxStatus::Ok);
        assert_eq!(unsafe { crate::nux_artboard_instance_free(artboard) }, NuxStatus::Ok);
        assert_eq!(unsafe { crate::nux_file_free(file) }, NuxStatus::Ok);
        let after_free_census = census();
        let live_bgs_after_free = ore_resource_snapshot()
            .into_iter()
            .filter(|&(_, _, tag)| tag == 3)
            .count();
        assert_eq!(after_free_census.images, 0, "teardown must leave 0 resident images");
        assert_eq!(after_free_census.ore_buffers, 0, "teardown must leave 0 resident ORE UBOs");
        assert_eq!(live_bgs_after_free, 0, "teardown must leave 0 resident ORE BindGroups");
        assert!(
            after_free_census.ore_texture_bytes <= 4,
            "teardown must release all filter scratch & canvas textures (only optional 1x1 shared fallback <= 4B); got {}B",
            after_free_census.ore_texture_bytes
        );
        assert!(
            !has_pending_destroys(),
            "production teardown must leave 0 pending destroys"
        );
        {
            let state = unsafe { &*renderer }.state.borrow();
            let factory = state.factory.borrow();
            {
                let ore = factory.session.ore_context.borrow();
                ore.contextBase().clearSharedCaches();
                ore.clearInternedBindGroupLayouts();
            }
            let mut session = factory.session.clone();
            let pending = session.take_pending_destroys();
            if !pending.empty() {
                factory
                    .replayer
                    .borrow_mut()
                    .replay_destroys(&pending.commands, &pending.ore_commands);
            }
        }
        assert_eq!(
            census().live_objects(),
            0,
            "clearSharedCaches() after teardown must leave 0 stranded Metal/ORE GPU objects"
        );
        assert_eq!(unsafe { nux_renderer_free(renderer) }, NuxStatus::Ok);
    }
}

/// Run `present` for one video of a player imported through this renderer's
/// exact Metal domain; any other renderer domain fails.
fn with_metal_video(
    renderer: *const NuxRenderer,
    player: *const NuxPlayer,
    component_id: usize,
    present: impl FnOnce(
        &mut RendererState,
        super::video::VideoTarget<'_>,
        &super::ArtboardOccurrence,
    ) -> Result<(), NuxStatus>,
) -> NuxStatus {
    ffi_guard(NuxStatus::RuntimeError, || {
        super::video::status((|| {
            let _renderer = enter_handle(renderer, HandleKind::Renderer)?;
            let renderer = unsafe { &*renderer };
            super::video::with_video_target(player, component_id, |video, occurrence| {
                match &occurrence.renderer_domain {
                    RendererDomainBinding::Metal {
                        domain, generation, ..
                    } if Arc::ptr_eq(domain, &renderer.domain)
                            && *generation
                                == renderer.domain.generation.load(Ordering::Relaxed) => {}
                    _ => return Err(NuxStatus::HandleMismatch),
                }
                let mut state = renderer
                    .state
                    .try_borrow_mut()
                    .map_err(|_| NuxStatus::ReentrantCall)?;
                present(&mut state, video, occurrence)
            })
        })())
    })
}

/// Upload a video frame through the exact renderer domain used to import the
/// player. Old decoder generations are ignored; wrong renderer domains fail.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_present_metal(
    renderer: *const NuxRenderer,
    player: *const NuxPlayer,
    component_id: usize,
    frame: *const super::NuxVideoFrame,
) -> NuxStatus {
    with_metal_video(
        renderer,
        player,
        component_id,
        |state, video, occurrence| unsafe {
            super::video::present_frame_target(video, occurrence, frame, |w, h, row, pixels| {
                state
                    .upload_rgba8_premul_srgb(w, h, row, pixels)
                    .map_err(|_| NuxStatus::RuntimeError)
            })
        },
    )
}

/// A decoded video frame held in a Core Video pixel buffer.
#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct NuxVideoPixelBufferFrame {
    /// Must be initialized to `sizeof(NuxVideoPixelBufferFrame)`.
    pub struct_size: u32,
    pub generation: u64,
    pub presentation_seconds: f64,
    /// Borrowed `CVPixelBufferRef`: 32BGRA and IOSurface-backed, as
    /// AVFoundation provides when `kCVPixelBufferMetalCompatibilityKey` is
    /// requested. Its bytes are read like `NuxVideoFrame` pixels, top row
    /// first. The renderer samples the buffer in place and retains it while
    /// the frame is in use, so the caller may release it after the call.
    pub pixel_buffer: *mut c_void,
}

/// Present a video frame without copying its pixels: the renderer draws the
/// pixel buffer's IOSurface directly. Generation and renderer-domain rules
/// match `nux_player_video_present_metal`; the same 64 MiB frame limit applies
/// to width * height * 4.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn nux_player_video_present_metal_pixel_buffer(
    renderer: *const NuxRenderer,
    player: *const NuxPlayer,
    component_id: usize,
    frame: *const NuxVideoPixelBufferFrame,
) -> NuxStatus {
    with_metal_video(
        renderer,
        player,
        component_id,
        |state, video, occurrence| {
            let frame = unsafe { frame.as_ref() }.ok_or(NuxStatus::NullArgument)?;
            if frame.struct_size as usize != std::mem::size_of::<NuxVideoPixelBufferFrame>() {
                return Err(NuxStatus::InvalidStructSize);
            }
            let pixel_buffer =
                std::ptr::NonNull::new(frame.pixel_buffer).ok_or(NuxStatus::NullArgument)?;
            super::video::present_image_target(
                video,
                occurrence,
                frame.generation,
                frame.presentation_seconds,
                || {
                    let image =
                        unsafe { state.import_pixel_buffer(pixel_buffer) }.map_err(|error| {
                            match error {
                                RendererError::InvalidImageUpload(_)
                                | RendererError::InvalidTextureExtent { .. } => {
                                    NuxStatus::InvalidArgument
                                }
                                _ => NuxStatus::RuntimeError,
                            }
                        })?;
                    let bytes = u64::from(image.width())
                        .saturating_mul(u64::from(image.height()))
                        .saturating_mul(4);
                    if bytes > 64 * 1024 * 1024 {
                        return Err(NuxStatus::LimitExceeded);
                    }
                    Ok(Rc::from(image))
                },
            )
        },
    )
}
